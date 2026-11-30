use std::{
    cmp::Ordering,
    collections::HashSet,
    hash::Hash,
    io::{Error, ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{VfsPathRef, VfsRoot};

use super::{AccessMode, Vfs, VfsPathBuf, kilobytes};

use cap_std::{
    ambient_authority,
    fs::{Dir, MetadataExt},
};
use globset::Glob;

fn sanitize_root(root: impl AsRef<Path>) -> Result<PathBuf, Error> {
    let root = root.as_ref();

    // MSRV too low for root.is_empty()
    if root.components().count() < 1 {
        return Err(Error::other("root path is empty"));
    }

    let root = root.canonicalize()?;

    // MSRV too low for root.is_empty()
    if root.components().count() < 2 {
        return Err(Error::other("root path cannot be filesystem root."));
    }

    if !root.is_dir() {
        return Err(Error::other(format!(
            "root path \"{}\" is not a directory",
            root.display()
        )));
    }

    Ok(root)
}

#[derive(Debug, Clone)]
pub struct Root {
    access: AccessMode,
    canonical: PathBuf,
    label: Arc<str>,
    dir: Arc<Dir>,
}

impl Root {
    /// Constructs a new allowed root.
    ///
    /// # Errors
    ///
    /// Returns an error if the path is empty, not a directory, or points at
    /// the filesystem root.
    pub fn new(label: impl AsRef<str>, root: impl AsRef<Path>) -> Result<Self, Error> {
        let label = label.as_ref();

        if label.is_empty() {
            return Err(Error::other("root label is empty"));
        }

        let root = sanitize_root(root)?;

        let ambient_root = Dir::open_ambient_dir(&root, ambient_authority())?;

        Ok(Self {
            dir: Arc::new(ambient_root),
            canonical: root,
            access: AccessMode::ReadWrite,
            label: Arc::from(label),
        })
    }
}

impl VfsRoot for Root {
    fn label(&self) -> &str {
        &self.label
    }

    fn canonical(&self) -> &Path {
        &self.canonical
    }
}

impl PartialEq for Root {
    fn eq(&self, other: &Self) -> bool {
        self.access == other.access
            && self.canonical == other.canonical
            && self.label == other.label
    }
}

impl Eq for Root {}

impl Hash for Root {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.access.hash(state);
        self.canonical.hash(state);
        self.label.hash(state);
    }
}

impl PartialOrd for Root {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Root {
    fn cmp(&self, other: &Self) -> Ordering {
        self.access
            .cmp(&other.access)
            .then_with(|| self.canonical.cmp(&other.canonical))
            .then_with(|| self.label.cmp(&other.label))
    }
}

#[derive(Debug, Clone)]
pub struct DiskFS {
    roots: Vec<Arc<Root>>,
}

impl DiskFS {
    /// Constructs a new VFS that reads from the filesystem.
    ///
    /// # Errors
    ///
    /// Returns error if no root is provided, or if roots have duplicate
    /// labels or canonical paths.
    pub fn new<I: IntoIterator<Item = Root>>(roots: I) -> Result<Self, Error> {
        let roots = roots.into_iter().map(Arc::new).collect::<Vec<_>>();

        if roots.is_empty() {
            return Err(Error::other("at least one root is required"));
        }

        let mut labels = HashSet::new();
        for root in &roots {
            if !labels.insert(Arc::clone(&root.label)) {
                return Err(Error::other(format!(
                    "duplicate root label \"{}\"",
                    root.label
                )));
            }
        }

        let mut canonical_paths = HashSet::new();
        for root in &roots {
            if !canonical_paths.insert(root.canonical.clone()) {
                return Err(Error::other(format!(
                    "duplicate root path \"{}\"",
                    root.canonical.display()
                )));
            }
        }

        Ok(Self { roots })
    }

    /// Reads all filepaths inside a directory.
    ///
    /// # Errors
    ///
    /// Returns error if the files do not exist.
    pub fn glob_in_directory(
        &self,
        root_label: impl AsRef<str>,
        subdirectory: Option<VfsPathRef<'_, Self>>,
        pattern: impl AsRef<str>,
    ) -> std::io::Result<Vec<VfsPathBuf<Self>>> {
        fn visit(
            root: &Arc<Root>,
            prefix: &str,
            matcher: &globset::GlobMatcher,
            results: &mut Vec<VfsPathBuf<DiskFS>>,
        ) -> std::io::Result<()> {
            let read_prefix = if prefix.is_empty() { "." } else { prefix };

            for entry in root.dir.read_dir(read_prefix)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();

                let relative = if prefix.is_empty() {
                    name.to_string()
                } else {
                    format!("{prefix}/{name}")
                };

                if matcher.is_match(&relative) {
                    let path = DiskFS::normalize_in_root(root, &relative)?;

                    results.push(path);
                }

                if entry.file_type()?.is_dir() {
                    visit(root, &relative, matcher, results)?;
                }
            }

            Ok(())
        }

        let root_label = root_label.as_ref();
        let root = self.find_root_by_label(root_label)?;

        #[expect(clippy::collapsible_if, reason = "Rust 1.87 compatibility.")]
        if let Some(dir) = subdirectory {
            if !Arc::ptr_eq(dir.root_arc(), root) {
                return Err(Error::other(format!(
                    "subdirectory \"{}\" does not belong to root \"{root_label}\"",
                    dir.display_root_qualified()
                )));
            }
        }

        let pattern = pattern
            .as_ref()
            .strip_prefix("./")
            .unwrap_or_else(|| pattern.as_ref());

        let glob = Glob::new(pattern).map_err(Error::other)?.compile_matcher();

        let mut results = Vec::new();

        let start = subdirectory.map_or_else(String::new, |dir| {
            let relative = dir.relative_path();

            if relative == Path::new(".") {
                String::new()
            } else {
                relative.to_string_lossy().into_owned()
            }
        });

        visit(root, &start, &glob, &mut results)?;

        Ok(results)
    }

    fn find_best_matching_root(&self, path: impl AsRef<Path>) -> Option<&Arc<Root>> {
        let path = path.as_ref();
        self.roots
            .iter()
            .filter(|root| path.starts_with(&root.canonical))
            .max_by_key(|root| root.canonical.components().count())
    }

    fn find_root_by_label(&self, label: &str) -> Result<&Arc<Root>, Error> {
        self.roots
            .iter()
            .find(|root| *root.label == *label)
            .ok_or_else(|| Error::other(format!("could not find root with label \"{label}\"")))
    }

    fn normalize_in_root(
        root: &Arc<Root>,
        path: impl AsRef<Path>,
    ) -> Result<VfsPathBuf<Self>, Error> {
        let path = path.as_ref();

        let canonical = root.dir.canonicalize(path).map_err(|e| {
            Error::other(format!(
                "cannot read path \"{}\" from root \"{}\": {e}",
                path.display(),
                root.label
            ))
        })?;

        let metadata = root.dir.metadata(&canonical).map_err(|e| {
            Error::other(format!(
                "cannot read metadata from path \"{}\": {e}",
                canonical.display()
            ))
        })?;

        #[cfg(unix)]
        if !metadata.is_dir() && metadata.nlink() > 1 {
            return Err(Error::other(format!(
                "Path \"{}\" is a hard link.",
                canonical.display()
            )));
        }

        if !metadata.is_file() && !metadata.is_dir() {
            return Err(Error::other(format!(
                "Path \"{}\" is neither a file nor a directory.",
                canonical.display()
            )));
        }

        // SAFETY: `canonical` was validated against `root`.
        Ok(unsafe { VfsPathBuf::new_unchecked(canonical, Arc::clone(root)) })
    }

    fn normalize(&self, path: impl AsRef<Path>) -> Result<VfsPathBuf<Self>, Error> {
        let path = path.as_ref();

        if path.is_absolute() {
            let outside = || {
                Error::other(format!(
                    "path \"{}\" is outside all known roots",
                    path.display()
                ))
            };

            let lexical = clean_path::clean(path);

            let (root, relative) = if let Some(root) = self.find_best_matching_root(&lexical) {
                let relative = lexical
                    .strip_prefix(&root.canonical)
                    .map_err(|e| {
                        Error::other(format!(
                            "could not strip prefix of \"{}\": {e}",
                            lexical.display()
                        ))
                    })?
                    .to_path_buf();

                (root, relative)
            } else if let Ok(canonical) = path.canonicalize() {
                // The lexical path may go through a symlinked root directory.
                let root = self
                    .find_best_matching_root(&canonical)
                    .ok_or_else(outside)?;

                let relative = canonical
                    .strip_prefix(&root.canonical)
                    .map_err(|e| {
                        Error::other(format!(
                            "could not strip prefix of \"{}\": {e}",
                            canonical.display()
                        ))
                    })?
                    .to_path_buf();

                (root, relative)
            } else {
                return Err(outside());
            };

            let relative = if relative.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                relative
            };

            return Self::normalize_in_root(root, relative);
        }

        let mut matches = Vec::new();
        let mut last_err = None;

        for root in &self.roots {
            match Self::normalize_in_root(root, path) {
                Ok(path) => matches.push(path),
                Err(e) => last_err = Some(e),
            }
        }

        match matches.len() {
            0 => Err(last_err.unwrap_or_else(|| {
                Error::other(format!(
                    "path \"{}\" does not exist in any known root",
                    path.display()
                ))
            })),
            1 => matches
                .into_iter()
                .next()
                .ok_or_else(|| Error::other("normalized path disappeared")),
            _ => Err(Error::other(format!(
                "path \"{}\" is ambiguous: it exists in multiple roots",
                path.display()
            ))),
        }
    }
}

impl Vfs for DiskFS {
    type Root = Root;

    fn normalize_path(&self, path: impl AsRef<Path>) -> Result<VfsPathBuf<Self>, Error> {
        self.normalize(path)
    }

    fn normalize_path_in_root(
        &self,
        root: &Arc<Self::Root>,
        path: impl AsRef<Path>,
    ) -> Result<VfsPathBuf<Self>, Error> {
        Self::normalize_in_root(root, path)
    }

    fn read_file_to_string(
        &self,
        path: &VfsPathRef<'_, Self>,
        max_length: usize,
    ) -> Result<String, Error> {
        let file = path.root_arc().dir.open(path.relative_path())?;

        let metadata = file.metadata()?;

        let error_fn = |len: usize, p: &VfsPathRef<'_, _>| {
            Error::new(
                ErrorKind::FileTooLarge,
                format!(
                    "File \"{}\" is too large! {}KB > {}KB",
                    p.display_relative(),
                    len / kilobytes(1),
                    max_length / kilobytes(1)
                ),
            )
        };

        let len = usize::try_from(metadata.len()).map_err(|e| {
            Error::other(format!(
                "File size for \"{}\" bigger than usize::MAX: {e}",
                path.display_relative()
            ))
        })?;

        if len > max_length {
            return Err(error_fn(len, path));
        }

        let mut content = Vec::new();

        file.take((max_length as u64).saturating_add(1))
            .read_to_end(&mut content)?;

        if content.len() > max_length {
            return Err(error_fn(len, path));
        }

        let content = String::from_utf8(content).map_err(Error::other)?;

        Ok(content)
    }

    // fn list_roots(&self) -> impl Iterator<Item = &Arc<Root>> {
    //     self.roots.iter().map_into()
    // }
}
