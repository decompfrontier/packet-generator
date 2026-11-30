use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

use kdl::{KdlDocument, KdlNode};
use miette::{Severity, SourceSpan};
use petgraph::algo::tarjan_scc;
use petgraph::graph::DiGraph;

use vfs::{Vfs, VfsPathBuf, VfsPathRef};

use crate::kdl_parser::RawParse;
use crate::kdl_parser::{
    Diagnostic, Diagnostics, Parser, ParsingError, SourceInfo,
    schema::{EnumDefinition, RawDocument},
};

use super::{ErrorContext, IMPORT_NODE_NAME, KdlNodeUtilsExt, parse_all_definitions};

/// A file that has been parsed, but for which the dependencies are not resolved
/// yet.
struct ParsedFile<V: Vfs> {
    document: Option<RawDocument>,
    imports: Vec<Import<V>>,
    diagnostics: Diagnostics,
    source_info: Arc<SourceInfo>,
}

/// An import.
///
/// # Example
///
/// ```kdl
/// import "foo.kdl"
/// ```
struct Import<V: Vfs> {
    target: VfsPathBuf<V>,
    span: SourceSpan,
}

impl<V: Vfs> Parser<V>
where
    V::Root: Eq + Hash,
{
    /// Parses every root path and follows `import`s.
    pub fn parse<'a, I>(&self, roots: I) -> RawParse
    where
        I: IntoIterator<Item = VfsPathRef<'a, V>>,
        V::Root: 'a,
    {
        let roots = dedup_preserving_order(roots);
        let mut diagnostics = Diagnostics::new();

        if roots.is_empty() {
            diagnostics.push(Diagnostic::error(
                Arc::new(SourceInfo::new(String::new(), String::new())),
                SourceSpan::from((0, 0)),
                "no input documents were provided",
            ));
            return RawParse::Fatal(diagnostics);
        }

        let files = self.load_files(&roots);
        detect_cycles(&files, &mut diagnostics);
        let document = merge_documents(files, &mut diagnostics);
        check_duplicate_definitions(&document, &mut diagnostics);
        diagnostics.sort_and_dedup();

        if diagnostics.has_errors() {
            RawParse::Fatal(diagnostics)
        } else {
            RawParse::Done {
                document,
                warnings: diagnostics,
            }
        }
    }

    fn load_files(&self, roots: &[VfsPathBuf<V>]) -> HashMap<VfsPathBuf<V>, ParsedFile<V>> {
        let mut parsed_files = HashMap::new();
        let mut files_to_parse: Vec<VfsPathBuf<V>> = roots.to_vec();

        while !files_to_parse.is_empty() {
            let batch = self.parse_wave(&files_to_parse);
            let wave_set: HashSet<VfsPathBuf<V>> = files_to_parse.iter().cloned().collect();

            let mut next = Vec::new();
            let mut next_seen = HashSet::new();

            for (_, file) in &batch {
                for import in &file.imports {
                    if !parsed_files.contains_key(&import.target)
                        && !wave_set.contains(&import.target)
                        && next_seen.insert(import.target.clone())
                    {
                        next.push(import.target.clone());
                    }
                }
            }

            parsed_files.extend(batch);
            files_to_parse = next
                .into_iter()
                .filter(|path| !parsed_files.contains_key(path))
                .collect();
        }

        parsed_files
    }

    /// How many files a wave must contain before spawning rayon work.
    /// Below this, coordination overhead is larger than the parse time.
    #[cfg(feature = "parallel")]
    const PARALLEL_THRESHOLD: usize = 4;

    fn parse_wave_sequential(&self, wave: &[VfsPathBuf<V>]) -> Vec<(VfsPathBuf<V>, ParsedFile<V>)> {
        wave.iter()
            .map(|path| (path.clone(), self.load_file(path)))
            .collect()
    }

    #[cfg(feature = "parallel")]
    fn parse_wave(&self, wave: &[VfsPathBuf<V>]) -> Vec<(VfsPathBuf<V>, ParsedFile<V>)> {
        use rayon::prelude::*;

        if wave.len() < Self::PARALLEL_THRESHOLD {
            return self.parse_wave_sequential(wave);
        }

        wave.par_iter()
            .map(|path| (path.clone(), self.load_file(path)))
            .collect()
    }

    #[cfg(not(feature = "parallel"))]
    fn parse_wave(&self, wave: &[VfsPathBuf<V>]) -> Vec<(VfsPathBuf<V>, ParsedFile<V>)> {
        self.parse_wave_sequential(wave)
    }

    fn load_file(&self, path: &VfsPathBuf<V>) -> ParsedFile<V> {
        let path_ref = path.as_path_ref();
        let mut diagnostics = Diagnostics::new();

        let empty_source = Arc::new(SourceInfo::new(
            path.root_qualified_to_string_lossy(),
            String::new(),
        ));

        let content = match self.vfs.read_file_to_string(&path_ref, self.max_file_size) {
            Ok(content) => content,
            Err(error) => {
                diagnostics.push(Diagnostic::error(
                    Arc::clone(&empty_source),
                    SourceSpan::from((0, 0)),
                    format!("could not read file: {error}"),
                ));
                return ParsedFile {
                    document: None,
                    imports: vec![],
                    diagnostics,
                    source_info: empty_source,
                };
            }
        };

        let source_info = Arc::new(SourceInfo::new(
            path.root_qualified_to_string_lossy(),
            &content,
        ));

        let kdl = match KdlDocument::parse_v2(&content) {
            Ok(kdl) => kdl,
            Err(error) => {
                if error.diagnostics.is_empty() {
                    diagnostics.push(Diagnostic::error(
                        Arc::clone(&source_info),
                        SourceSpan::from((0, 0)),
                        error.to_string(),
                    ));
                } else {
                    diagnostics.extend(error.diagnostics.iter().map(|diagnostic| {
                        Diagnostic::from_kdl(diagnostic, Arc::clone(&source_info))
                    }));
                }

                return ParsedFile {
                    document: None,
                    imports: vec![],
                    diagnostics,
                    source_info,
                };
            }
        };

        let children = kdl.nodes();

        if children.is_empty() {
            let mut diagnostic =
                Diagnostic::warning(Arc::clone(&source_info), kdl.span(), "the file is empty");
            diagnostic.help = Some("add some definitions".to_owned());
            diagnostics.push(diagnostic);

            return ParsedFile {
                document: Some(RawDocument::default()),
                imports: vec![],
                diagnostics,
                source_info,
            };
        }

        let imports = extract_imports(
            children,
            &source_info,
            path.parent(),
            &self.vfs,
            &mut diagnostics,
        );

        let mut document = RawDocument::default();
        let definitions_valid = match parse_all_definitions(&mut document, children, &source_info) {
            Ok(definition_diagnostics) => {
                let valid = !definition_diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.severity == Severity::Error);
                diagnostics.extend(definition_diagnostics);
                valid
            }
            Err(error) => {
                diagnostics.extend(error.into_diagnostics(Arc::clone(&source_info), kdl.span()));
                false
            }
        };

        ParsedFile {
            document: definitions_valid.then_some(document),
            imports,
            diagnostics,
            source_info,
        }
    }
}

fn dedup_preserving_order<'a, V: Vfs>(
    roots: impl IntoIterator<Item = VfsPathRef<'a, V>>,
) -> Vec<VfsPathBuf<V>>
where
    V::Root: Eq + Hash + 'a,
{
    let mut seen = HashSet::new();

    roots
        .into_iter()
        .map(|path| path.to_owned())
        .filter(|path| seen.insert(path.clone()))
        .collect()
}

fn extract_imports<V: Vfs>(
    nodes: &[KdlNode],
    source_info: &Arc<SourceInfo>,
    current_directory: Option<VfsPathRef<'_, V>>,
    vfs: &V,
    diagnostics: &mut Diagnostics,
) -> Vec<Import<V>>
where
    V::Root: Eq + Hash,
{
    let mut imports = Vec::new();
    let mut seen = HashSet::new();

    for node in nodes {
        if node.name().value() != IMPORT_NODE_NAME {
            continue;
        }

        let resolved = node
            .extract_argument_string(
                0,
                ErrorContext {
                    source_info: Arc::clone(source_info),
                    context: "document definition".into(),
                    not_found_help: Some("".into()),
                    wrong_type_help: Some("".into()),
                },
            )
            .and_then(|import_path| match current_directory {
                Some(directory) => directory.join(import_path, vfs).map_err(ParsingError::from),
                None => vfs.normalize_path(import_path).map_err(ParsingError::from),
            });

        match resolved {
            Ok(target) => {
                if seen.insert(target.clone()) {
                    imports.push(Import {
                        target,
                        span: node.span(),
                    });
                } else {
                    diagnostics.push(Diagnostic::warning(
                        Arc::clone(source_info),
                        node.span(),
                        format!("duplicate import of \"{}\"", target.display()),
                    ));
                }
            }
            Err(error) => {
                diagnostics.extend(error.into_diagnostics(Arc::clone(source_info), node.span()));
            }
        }
    }

    imports
}

fn detect_cycles<V: Vfs>(
    files: &HashMap<VfsPathBuf<V>, ParsedFile<V>>,
    diagnostics: &mut Diagnostics,
) where
    V::Root: Eq + Hash,
{
    let mut paths: Vec<VfsPathBuf<V>> = files.keys().cloned().collect();
    paths.sort_by_cached_key(VfsPathBuf::root_qualified_to_string_lossy);

    let mut graph = DiGraph::<(), ()>::new();
    let mut indices = HashMap::with_capacity(paths.len());

    for path in &paths {
        let node = graph.add_node(());
        indices.insert(path.clone(), node);
    }

    for path in &paths {
        let Some(&from) = indices.get(path) else {
            continue;
        };
        let Some(file) = files.get(path) else {
            continue;
        };

        for import in &file.imports {
            if let Some(&to) = indices.get(&import.target) {
                graph.add_edge(from, to, ());
            }
        }
    }

    for scc in tarjan_scc(&graph) {
        let is_cycle = scc.len() > 1
            || scc
                .iter()
                .any(|&node| graph.neighbors(node).any(|neighbor| neighbor == node));

        if !is_cycle {
            continue;
        }

        let members: HashSet<_> = scc.iter().copied().collect();

        let mut names: Vec<String> = scc
            .iter()
            .map(|node| paths[node.index()].root_qualified_to_string_lossy())
            .collect();
        names.sort();

        // Attach the warning to the first import edge inside the cycle.
        let mut site = None;

        for path in &paths {
            let Some(&from) = indices.get(path) else {
                continue;
            };
            if !members.contains(&from) {
                continue;
            }

            let Some(file) = files.get(path) else {
                continue;
            };

            for import in &file.imports {
                if let Some(&to) = indices.get(&import.target) {
                    if members.contains(&to) {
                        site = Some((Arc::clone(&file.source_info), import.span));
                        break;
                    }
                }
            }

            if site.is_some() {
                break;
            }
        }

        let Some((source_info, span)) = site else {
            continue;
        };

        let mut diagnostic = Diagnostic::warning(
            source_info,
            span,
            format!("import cycle between: {}", names.join(", ")),
        );
        diagnostic.label = Some("this import closes the cycle".to_owned());
        diagnostic.help =
            Some("recursive definitions are supported (each file is parsed once) but counter-intuitive; please avoid them.".to_owned());
        diagnostics.push(diagnostic);
    }
}

fn merge_documents<V: Vfs>(
    files: HashMap<VfsPathBuf<V>, ParsedFile<V>>,
    diagnostics: &mut Diagnostics,
) -> RawDocument
where
    V::Root: Eq + Hash,
{
    let mut entries: Vec<_> = files.into_iter().collect();
    entries.sort_by_cached_key(|(path, _)| path.root_qualified_to_string_lossy());

    let mut document = RawDocument::default();

    for (_, file) in entries {
        diagnostics.extend(file.diagnostics);

        if let Some(file_document) = file.document {
            document.extend(file_document);
        }
    }

    document
}

fn check_duplicate_definitions(document: &RawDocument, diagnostics: &mut Diagnostics) {
    let mut seen: HashMap<String, (Arc<SourceInfo>, SourceSpan)> = HashMap::new();

    let mut check_definition_name = |name: &str,
                                     source_info: &Arc<SourceInfo>,
                                     span: SourceSpan| {
        if let Some((first_source, first_span)) = seen.get(name) {
            let mut diagnostic = Diagnostic::error(
                Arc::clone(source_info),
                span,
                format!("duplicate definition `{name}`"),
            );
            diagnostic.label = Some("duplicate definition".to_owned());
            diagnostic.help = Some("definition names must be unique across the schema".to_owned());
            diagnostic.related = vec![Diagnostic {
                message: format!("`{name}` was first defined here"),
                severity: Severity::Advice,
                source_info: Arc::clone(first_source),
                span: *first_span,
                help: None,
                label: Some("first definition".to_owned()),
                related: vec![],
            }];
            diagnostics.push(diagnostic);
        } else {
            seen.insert(name.to_owned(), (Arc::clone(source_info), span));
        }
    };

    for definition in &document.json_definitions {
        check_definition_name(&definition.name, &definition.source_info, definition.span);
    }

    for definition in &document.enum_definitions {
        let (name, source_info, span) = match definition {
            EnumDefinition::StringEnum(definition) => {
                (&definition.name, &definition.source_info, definition.span)
            }
            EnumDefinition::IntEnum(definition) => {
                (&definition.name, &definition.source_info, definition.span)
            }
        };

        check_definition_name(name, source_info, span);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic_in_result_fn, reason = "Sir, this is a test")]

    use super::*;
    use vfs::InMemoryFS;

    fn build_parser(files: &[(&str, &str)]) -> Result<Parser<InMemoryFS>, std::io::Error> {
        let mut fs = InMemoryFS::new();

        for (name, content) in files {
            let path = fs.normalize_path(name)?;
            fs.add_file(&path.as_path_ref(), content)?;
        }

        Ok(Parser::new(fs))
    }

    fn parse_root(parser: &Parser<InMemoryFS>, root: &str) -> RawParse {
        let path = parser
            .vfs()
            .normalize_path(root)
            .ok()
            .unwrap_or_else(|| panic!("test root `{root}` is valid"));

        parser.parse([path.as_path_ref()])
    }

    #[test]
    fn diamond_imports_are_silent() -> Result<(), std::io::Error> {
        let parser = build_parser(&[
            (
                "root.kdl",
                r#"
                import "a.kdl"
                import "b.kdl"

                json Root {
                    doc "Root"
                }
                "#,
            ),
            (
                "a.kdl",
                r#"
                import "shared.kdl"

                json A {
                    doc "A"
                }
                "#,
            ),
            (
                "b.kdl",
                r#"
                import "shared.kdl"

                json B {
                    doc "B"
                }
                "#,
            ),
            (
                "shared.kdl",
                r#"
                json Shared {
                    doc "Shared"
                }
                "#,
            ),
        ])?;

        let report = parse_root(&parser, "root.kdl");

        match report {
            RawParse::Done { warnings, .. } => {
                assert!(warnings.is_empty(), "{:?}", warnings);
            }

            RawParse::Fatal(diagnostics) => {
                assert!(diagnostics.is_empty(), "{:?}", diagnostics);
            }
        }

        Ok(())
    }

    #[test]
    fn cycles_warn_once() -> Result<(), std::io::Error> {
        let parser = build_parser(&[
            (
                "root.kdl",
                r#"
                import "a.kdl"

                json Root {
                    doc "Root"
                }
                "#,
            ),
            (
                "a.kdl",
                r#"
                import "b.kdl"

                json A {
                    doc "A"
                }
                "#,
            ),
            (
                "b.kdl",
                r#"
                import "a.kdl"

                json B {
                    doc "B"
                }
                "#,
            ),
        ])?;

        match parse_root(&parser, "root.kdl") {
            RawParse::Done { warnings, .. } => {
                let cycle_count = warnings
                    .iter()
                    .filter(|diagnostic| diagnostic.message.contains("import cycle"))
                    .count();

                assert_eq!(cycle_count, 1, "{:?}", warnings);
            }

            RawParse::Fatal(diagnostics) => {
                assert!(diagnostics.is_empty(), "{:?}", diagnostics);
            }
        }

        Ok(())
    }

    #[test]
    fn every_file_is_reported() -> Result<(), std::io::Error> {
        let parser = build_parser(&[
            (
                "root.kdl",
                r#"
                import "a.kdl"
                import "b.kdl"

                json Root {
                    doc "Root"
                }
                "#,
            ),
            (
                "a.kdl",
                r#"
                json A {
                    field value type="str" {
                        key "value"
                        doc "value"
                    }
                }
                "#,
            ),
            (
                "b.kdl",
                r#"
                json B {
                    field value type="str" {
                        key "value"
                        doc "value"
                    }
                }
                "#,
            ),
        ])?;

        match parse_root(&parser, "root.kdl") {
            RawParse::Done { .. } => unreachable!("document should not be parsed."),
            RawParse::Fatal(diagnostics) => {
                assert!(diagnostics.error_count() >= 2, "{:?}", diagnostics);
            }
        }

        Ok(())
    }

    #[test]
    fn duplicate_definitions_are_errors() -> Result<(), std::io::Error> {
        let parser = build_parser(&[
            (
                "root.kdl",
                r#"
                import "a.kdl"
                import "b.kdl"
                "#,
            ),
            (
                "a.kdl",
                r#"
                json Duplicate {
                    doc "First"
                }
                "#,
            ),
            (
                "b.kdl",
                r#"
                json Duplicate {
                    doc "Second"
                }
                "#,
            ),
        ])?;

        match parse_root(&parser, "root.kdl") {
            RawParse::Done { .. } => panic!("duplicate definitions should be errors."),
            RawParse::Fatal(diagnostics) => {
                assert!(
                    diagnostics
                        .iter()
                        .any(|diagnostic| diagnostic.message.contains("duplicate definition")),
                    "{:?}",
                    diagnostics
                );
            }
        }

        Ok(())
    }

    #[test]
    fn unrecognized_nodes_are_warnings() -> Result<(), std::io::Error> {
        let parser = build_parser(&[(
            "root.kdl",
            r#"
            json Root {
                doc "Root"
            }

            not-a-definition "value"
            "#,
        )])?;

        match parse_root(&parser, "root.kdl") {
            RawParse::Done { warnings, .. } => {
                assert!(
                    warnings
                        .iter()
                        .any(|diagnostic| diagnostic.message.contains("unrecognized node")),
                    "{:?}",
                    warnings
                );
            }

            RawParse::Fatal(diagnostics) => {
                unreachable!("{:?}", diagnostics)
            }
        }

        Ok(())
    }
}
