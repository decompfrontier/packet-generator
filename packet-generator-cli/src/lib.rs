use itertools::Itertools;
use miette::{Context, IntoDiagnostic};
use packet_generator::{
    kdl_parser::{ParserOpts, ParsingWarnings, UnparsedKdl, schema::RawDocument},
    vfs::VfsPath,
};

/// Reads KDL in a directory for the CLI.
///
/// # Errors
///
/// Errors if we cannot read the files from the filesystem.
pub fn read_all_kdls_from_directory(
    input: &VfsPath,
    parser_opts: &ParserOpts,
) -> Result<(RawDocument, ParsingWarnings), miette::Report> {
    let files_to_read = glob::glob(&format!("{}/**/*.kdl", input.display()))
        .into_diagnostic()
        .wrap_err_with(|| format!("error creating glob pattern for '{}'", input.display()))?;

    let paths = files_to_read
        .process_results(|maybe_paths| {
            maybe_paths
                .map(|p| -> Result<_, miette::Report> {
                    let kdl_document_content = std::fs::read_to_string(&p)
                        .into_diagnostic()
                        .wrap_err("cannot read file")?;

                    Ok(UnparsedKdl::new_owned(kdl_document_content, p))
                })
                .collect::<Result<Vec<_>, _>>()
        })
        .into_diagnostic()
        .wrap_err("cannot read globs")??;

    Ok(packet_generator::kdl_parser::raw_parse_kdl(
        &paths,
        parser_opts,
    )?)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic_in_result_fn, reason = "Sir, this is a test")]
    use packet_generator::{
        intermediate::schema::Definition,
        vfs::{DefaultFS, Vfs},
    };

    use super::*;
    use std::{env::current_dir, path::PathBuf};

    #[test]
    fn read_directory_works() -> Result<(), miette::Report> {
        let parser_opts = {
            let cwd = current_dir().map_err(|e| miette::miette!(e))?;
            let vfs = DefaultFS::new(cwd);
            ParserOpts::new(vfs)
        };

        let vfs = parser_opts.vfs();

        let assets_dir = vfs
            .normalize_path(PathBuf::from_iter(&[
                env!("CARGO_MANIFEST_DIR"),
                "tests",
                "assets",
            ]))
            .map_err(|e| miette::miette!(e))?;

        dbg!(&assets_dir);

        let (document, warnings) = read_all_kdls_from_directory(&assets_dir, &parser_opts)?;

        if warnings.are_there_any() {
            warnings.print_warnings_if_any();
            miette::bail!("There were warnings");
        }

        let document = document.finalize()?;

        let definitions = packet_generator::kdl_parser::document_to_definitions(document)?;

        dbg!(&definitions);

        let (foo, _) = definitions.find("Foo").wrap_err("Cannot find Foo")?;
        let (bar, _) = definitions.find("Bar").wrap_err("Cannot find Bar")?;
        let (baz, _) = definitions.find("Baz").wrap_err("Cannot find Baz")?;

        assert_eq!(foo.name(), "Foo");
        if let Definition::Json(j) = foo {
            assert_eq!(j.field_count(), 1);
            assert_ne!(j.find_field_by_name("bar"), None);
        } else {
            miette::bail!("Foo is not a JSON!");
        }

        assert_eq!(bar.name(), "Bar");
        if let Definition::Json(j) = bar {
            assert_eq!(j.field_count(), 1);
            assert_ne!(j.find_field_by_name("baz"), None);
        } else {
            miette::bail!("Bar is not a JSON!");
        }

        assert_eq!(baz.name(), "Baz");
        if let Definition::StringEnum(j) = baz {
            assert_eq!(j.variants.len(), 1);
            assert_ne!(j.find_variant_by_name("test"), None);
        } else {
            miette::bail!("Baz is not a string enum!");
        }

        Ok(())
    }
}
