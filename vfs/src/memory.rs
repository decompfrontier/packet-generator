use super::*;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Root;

impl VfsRoot for Root {
    fn label(&self) -> &'static str {
        "memory"
    }

    fn canonical(&self) -> &Path {
        Path::new("")
    }
}

#[derive(Debug, Clone, Default)]
pub struct InMemoryFS {
    files: HashMap<VfsPathBuf<Self>, String>,
}

impl InMemoryFS {
    #[must_use]
    pub fn new() -> Self {
        Self {
            files: HashMap::new(),
        }
    }

    /// Inserts a file in the in-memory filesystem.
    ///
    /// # Errors
    ///
    /// Returns `Err` if path normalization failed.
    pub fn add_file(
        &mut self,
        path: &VfsPathRef<'_, Self>,
        content: &str,
    ) -> Result<(), std::io::Error> {
        self.files.insert(path.to_owned(), content.into());

        Ok(())
    }
}

impl Vfs for InMemoryFS {
    type Root = Root;

    fn normalize_path(&self, path: impl AsRef<Path>) -> Result<VfsPathBuf<Self>, std::io::Error> {
        let path = clean_path::clean(path);

        // SAFETY: Called `sanitize` before.
        unsafe { Ok(VfsPathBuf::new_unchecked(path, Arc::new(Root))) }
    }

    fn read_file_to_string(
        &self,
        path: &VfsPathRef<'_, Self>,
        _max_length: usize,
    ) -> Result<String, std::io::Error> {
        self.files
            .get(&path.to_owned())
            .map(ToOwned::to_owned)
            .ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!(
                        "file {} not present in in-memory database",
                        path.to_string_lossy()
                    ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inmem_vfs_adds_files() {
        let mut fs = InMemoryFS::new();

        let path = fs
            .normalize_path(Path::new("foo"))
            .expect("normalization works");

        let () = fs
            .add_file(&path.as_path_ref(), "abcd")
            .expect("can add file");

        let content = fs
            .read_file_to_string(&path.as_path_ref(), gigabytes(1))
            .expect("can read file");

        assert_eq!(content, "abcd");
    }

    #[test]
    fn inmem_vfs_normalizes() {
        let path = Path::new("foo.kdl");
        let vfs = InMemoryFS::new();
        assert_eq!(
            *path,
            vfs.normalize_path(path)
                .expect("cannot error: path is UTF-8")
                .inner
        );

        let path = PathBuf::from_iter(["test", "foo.kdl"]);
        assert_eq!(
            path,
            vfs.normalize_path(&path)
                .expect("cannot error: path is UTF-8")
                .inner
        );

        assert_eq!(
            *Path::new("foo.kdl"),
            vfs.normalize_path(PathBuf::from_iter(["test", "..", "foo.kdl"]))
                .expect("cannot error: path is UTF-8")
                .inner
        );

        assert_eq!(
            PathBuf::from_iter(["foo", "bar", "quox", "a..kdl"]),
            vfs.normalize_path(PathBuf::from_iter([
                ".", "foo", "bax", "..", "bar", ".", "ooo", "..", "quox", "a..kdl"
            ]))
            .expect("cannot error: path is UTF-8")
            .inner
        );
    }

    #[test]
    #[ignore = "known issue: InMemoryFS ignores max_length"]
    fn inmem_vfs_respects_max_length() {
        let mut vfs = InMemoryFS::new();
        let path = vfs
            .normalize_path("foo.kdl")
            .expect("in-memory path normalizes");
        vfs.add_file(&path.as_path_ref(), "0123456789")
            .expect("in-memory file is added");

        vfs.read_file_to_string(&path.as_path_ref(), 4)
            .expect_err("expected an error");
    }
}
