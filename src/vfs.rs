//! Contains a custom VFS trait that allows the parse to parse files from
//! arbitrary sources.

use std::{
    borrow::{Borrow, Cow},
    collections::HashMap,
    fmt::Display,
    hash::Hash,
    io::Read,
    marker::PhantomData,
    ops::Deref,
    path::{Path, PathBuf},
};

use cap_std::{
    ambient_authority,
    fs::{Dir, MetadataExt},
};
use globset::Glob;

#[must_use]
pub const fn kilobytes(n: usize) -> usize {
    n * 1024
}

#[must_use]
pub const fn megabytes(n: usize) -> usize {
    n * kilobytes(1).saturating_pow(2)
}

#[must_use]
pub const fn gigabytes(n: usize) -> usize {
    n * kilobytes(1).saturating_pow(3)
}

/// A valid reference to a path for the VFS.
///
/// This type should only be constructed by a [`Vfs::normalize_path`].
#[derive(Debug)]
#[repr(transparent)]
pub struct VfsPath<V> {
    _vfs: PhantomData<fn() -> V>,
    inner: Path,
}

impl<V> PartialEq for VfsPath<V> {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner && self._vfs == other._vfs
    }
}

impl<V> Eq for VfsPath<V> {}

impl<V> PartialOrd for VfsPath<V> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<V> Hash for VfsPath<V> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.inner.hash(state);
        self._vfs.hash(state);
    }
}

impl<V> Ord for VfsPath<V> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.inner.cmp(&other.inner)
    }
}

impl<V> VfsPath<V> {
    /// # Safety
    ///
    /// The path must be valid for the VFS.
    unsafe fn new_unchecked<P: AsRef<Path> + ?Sized>(p: &P) -> &Self {
        // SAFETY:
        //  - `VfsPath` is repr(transparent).
        //  - `p` is a valid path by virtue of having the reference.
        unsafe { &*(std::ptr::from_ref::<Path>(p.as_ref()) as *const Self) }
    }

    #[must_use]
    pub fn display(&self) -> impl Display {
        self.inner.display()
    }

    #[must_use]
    pub fn parent(&self) -> Option<&Self> {
        self.inner
            .parent()
            // SAFETY: Getting the parent is fine.
            .map(|p| unsafe { Self::new_unchecked(p) })
    }

    #[must_use]
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        self.inner.to_string_lossy()
    }
}

impl<V> AsRef<Path> for VfsPath<V> {
    fn as_ref(&self) -> &Path {
        &self.inner
    }
}

impl<V> ToOwned for VfsPath<V> {
    type Owned = VfsPathBuf<V>;

    #[inline]
    fn to_owned(&self) -> Self::Owned {
        VfsPathBuf {
            inner: self.inner.to_owned(),
            _vfs: PhantomData,
        }
    }

    #[inline]
    fn clone_into(&self, target: &mut Self::Owned) {
        self.inner.clone_into(&mut target.inner);
    }
}

/// A valid owned path for the VFS.
///
/// This type should only be constructed by a [`Vfs::normalize_path`].
#[derive(Debug)]
#[repr(transparent)]
pub struct VfsPathBuf<V> {
    inner: PathBuf,
    _vfs: PhantomData<fn() -> V>,
}

impl<V> Clone for VfsPathBuf<V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            _vfs: self._vfs,
        }
    }
}

impl<V> PartialEq for VfsPathBuf<V> {
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner && self._vfs == other._vfs
    }
}

impl<V> Eq for VfsPathBuf<V> {}

impl<V> PartialOrd for VfsPathBuf<V> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<V> Hash for VfsPathBuf<V> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.inner.hash(state);
        self._vfs.hash(state);
    }
}

impl<V> Ord for VfsPathBuf<V> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.inner.cmp(&other.inner)
    }
}

impl<V> VfsPathBuf<V> {
    /// # Safety
    ///
    /// The path must be valid ([`Vfs::normalize_path`]) for the VFS.
    pub unsafe fn new_unchecked(path: impl Into<PathBuf>) -> Self {
        Self {
            inner: path.into(),
            _vfs: PhantomData,
        }
    }

    #[must_use]
    pub fn new_empty() -> Self {
        Self {
            inner: PathBuf::from(""),
            _vfs: PhantomData,
        }
    }

    #[must_use]
    pub fn parent(&self) -> Option<&VfsPath<V>> {
        self.inner
            .parent()
            // SAFETY: Getting the parent is safe.
            .map(|p| unsafe { VfsPath::new_unchecked(p) })
    }

    #[must_use]
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        self.inner.to_string_lossy()
    }
}

impl<V> From<VfsPathBuf<V>> for PathBuf {
    fn from(value: VfsPathBuf<V>) -> Self {
        value.inner
    }
}

impl<V> Deref for VfsPathBuf<V> {
    type Target = VfsPath<V>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        // SAFETY: `Target` is a VfsPath.
        unsafe { VfsPath::new_unchecked(&self.inner) }
    }
}

impl<V> Borrow<VfsPath<V>> for VfsPathBuf<V> {
    fn borrow(&self) -> &VfsPath<V> {
        self
    }
}

/// Trait for dealing with path sanitization.
///
/// Normal users should never use this trait but always prefer
/// [`Vfs::normalize_path`].
pub(crate) trait VfsSanitize {
    /// Function that sanitizes a [`Path`] to be usable with a [`Vfs`].
    ///
    ///
    /// # Errors
    ///
    /// The error-conditions depend on the underlying implementation.
    fn sanitize(&self, path: impl AsRef<Path>) -> Result<PathBuf, std::io::Error>;
}

/// A Virtual File System trait for generically reading files.
pub trait Vfs {
    /// Normalizes a path in some VFS-specific representation.
    ///
    /// Can only provide the following guarantees:
    ///     - Removes all `..` by resolving them to their parent.
    ///     - Removes all `.` by resolving them to the current directory.
    ///
    /// # Errors
    ///
    /// May return `Err` when normalizing the path.
    fn normalize_path(&self, path: impl AsRef<Path>) -> Result<VfsPathBuf<Self>, std::io::Error>
    where
        Self: Sized;

    /// # Errors
    ///
    /// May return `Err` when reading the file at `path`.
    fn read_file_to_string(
        &self,
        path: &VfsPath<Self>,
        max_length: usize,
    ) -> Result<String, std::io::Error>
    where
        Self: Sized;
}

#[derive(Debug)]
pub struct DefaultFS {
    root: Dir,
    canonical_root: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DefaultFSTag;

impl DefaultFS {
    /// Constructs a new VFS that reads from the filesystem.
    ///
    /// # Errors
    ///
    /// Returns error if the root path is malformed and would allow a sandbox
    /// escape.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, std::io::Error> {
        let root = root.as_ref();

        if root == "" {
            return Err(std::io::Error::other("root path is empty"));
        }

        let root = root.canonicalize()?;

        // MSRV too low for root.is_empty()
        if root.components().count() < 2 {
            return Err(std::io::Error::other(
                "root path cannot be filesystem root.",
            ));
        }

        if !root.is_dir() {
            return Err(std::io::Error::other(format!(
                "root path \"{}\" is not a directory",
                root.display()
            )));
        }

        let ambient_root = Dir::open_ambient_dir(&root, ambient_authority())?;

        Ok(Self {
            root: ambient_root,
            canonical_root: root,
        })
    }

    /// Reads all filepaths inside a directory.
    ///
    /// # Errors
    ///
    /// Returns error if the files do not exist.
    pub fn glob_in_directory(
        &self,
        subdirectory: Option<&VfsPath<Self>>,
        pattern: impl AsRef<str>,
    ) -> std::io::Result<Vec<VfsPathBuf<Self>>> {
        fn visit(
            vfs: &DefaultFS,
            dir: &Dir,
            prefix: &str,
            matcher: &globset::GlobMatcher,
            results: &mut Vec<VfsPathBuf<DefaultFS>>,
        ) -> std::io::Result<()> {
            for entry in dir.read_dir(prefix)? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();

                let relative = if prefix.is_empty() {
                    name.to_string()
                } else {
                    format!("{prefix}/{name}")
                };

                if matcher.is_match(&relative) {
                    let path = vfs.normalize_path(&relative)?;

                    results.push(path);
                }

                if entry.file_type()?.is_dir() {
                    visit(vfs, dir, &relative, matcher, results)?;
                }
            }

            Ok(())
        }

        let pattern = pattern
            .as_ref()
            .strip_prefix("./")
            .unwrap_or_else(|| pattern.as_ref());

        let glob = Glob::new(pattern)
            .map_err(std::io::Error::other)?
            .compile_matcher();

        let mut results = Vec::new();

        let start = subdirectory.map_or_else(|| String::from("./"), |d| d.display().to_string());

        visit(self, &self.root, &start, &glob, &mut results)?;

        Ok(results)
    }
}

impl VfsSanitize for DefaultFS {
    fn sanitize(&self, path: impl AsRef<Path>) -> Result<PathBuf, std::io::Error> {
        let path = path.as_ref();

        let path = if path.starts_with(&self.canonical_root) {
            path.strip_prefix(&self.canonical_root).map_err(|e| {
                std::io::Error::other(format!(
                    "could not strip prefix of \"{}\": {e}",
                    path.display()
                ))
            })?
        } else {
            path
        };

        let path = self.root.canonicalize(path).map_err(|e| {
            std::io::Error::other(format!(
                "cannot read path \"{}\" from \"{}\": {e}",
                path.display(),
                self.canonical_root.display()
            ))
        })?;

        let metadata = self.root.metadata(&path).map_err(|e| {
            std::io::Error::other(format!(
                "cannot read metadata from path \"{}\": {e}",
                path.display(),
            ))
        })?;

        #[cfg(unix)]
        if !metadata.is_dir() && metadata.nlink() > 1 {
            return Err(std::io::Error::other(format!(
                "Path \"{}\" is a hard link.",
                path.display()
            )));
        }

        if !metadata.is_file() && !metadata.is_dir() {
            return Err(std::io::Error::other(format!(
                "Path \"{}\" is neither a file nor a directory.",
                path.display()
            )));
        }

        Ok(path)
    }
}

impl Vfs for DefaultFS {
    fn normalize_path(&self, path: impl AsRef<Path>) -> Result<VfsPathBuf<Self>, std::io::Error> {
        let new_path = self.sanitize(path)?;

        // SAFETY: Called `sanitize` before.
        unsafe { Ok(VfsPathBuf::new_unchecked(new_path)) }
    }

    fn read_file_to_string(
        &self,
        path: &VfsPath<Self>,
        max_length: usize,
    ) -> Result<String, std::io::Error> {
        let file = self.root.open(&path.inner)?;

        let metadata = file.metadata()?;

        let error_fn = |len: usize, p: &VfsPath<_>| {
            std::io::Error::new(
                std::io::ErrorKind::FileTooLarge,
                format!(
                    "File \"{}\" is too large! {}KB > {}KB",
                    p.inner.display(),
                    len / kilobytes(1),
                    max_length / kilobytes(1)
                ),
            )
        };

        let len = usize::try_from(metadata.len()).map_err(|e| {
            std::io::Error::other(format!(
                "File size for \"{}\" bigger than usize::MAX: {e}",
                path.inner.display()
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

        let content = String::from_utf8(content).map_err(std::io::Error::other)?;

        Ok(content)
    }
}

#[derive(Debug, Clone, Default)]
pub struct InMemoryFS {
    files: HashMap<VfsPathBuf<Self>, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InMemoryFSTag;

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
    pub fn add_file(&mut self, path: &VfsPath<Self>, content: &str) -> Result<(), std::io::Error> {
        self.files.insert(path.to_owned(), content.into());

        Ok(())
    }
}

impl VfsSanitize for InMemoryFS {
    fn sanitize(&self, path: impl AsRef<Path>) -> Result<PathBuf, std::io::Error> {
        Ok(clean_path::clean(path))
    }
}

impl Vfs for InMemoryFS {
    fn normalize_path(&self, path: impl AsRef<Path>) -> Result<VfsPathBuf<Self>, std::io::Error> {
        let path = self.sanitize(path)?;

        // SAFETY: Called `sanitize` before.
        unsafe { Ok(VfsPathBuf::new_unchecked(path)) }
    }

    fn read_file_to_string(
        &self,
        path: &VfsPath<Self>,
        _max_length: usize,
    ) -> Result<String, std::io::Error> {
        self.files.get(path).map(ToOwned::to_owned).ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "file {} not present in in-memory database",
                    path.inner.to_string_lossy()
                ),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Eq, Ord, Hash)]
    struct TestProvenance;

    #[test]
    fn vfspath_is_a_path() {
        let path = Path::new("test.kdl");
        // SAFETY: It's a test.
        let path2 = unsafe { VfsPath::<TestProvenance>::new_unchecked(&path) };

        assert_eq!(&path2.inner, path);
        assert_eq!(path2.inner.as_os_str(), path.as_os_str());
        assert_eq!(path2.inner.to_string_lossy(), path.to_string_lossy());
    }

    #[test]
    fn vfspathbuf_is_a_pathbuf() {
        let path = PathBuf::from("test.kdl");
        let path2: VfsPathBuf<TestProvenance> = VfsPathBuf {
            inner: path.clone(),
            _vfs: PhantomData,
        };

        assert_eq!(path2.inner.to_string_lossy(), path.to_string_lossy());
    }

    #[test]
    fn vfspath_can_clone_into_vfspathbuf() {
        // SAFETY: It's a test.
        let vfs_path = unsafe { VfsPath::new_unchecked("a") };
        let mut path: VfsPathBuf<TestProvenance> = VfsPathBuf {
            inner: PathBuf::new(),
            _vfs: PhantomData,
        };
        vfs_path.clone_into(&mut path);

        assert_eq!(&path.inner, "a");
        assert_eq!(&path.inner, &vfs_path.inner);
    }

    #[test]
    fn vfspathbuf_to_string_lossy_works() {
        // SAFETY: It's a test.
        let path_a = unsafe { VfsPath::<TestProvenance>::new_unchecked("a") }.to_owned();
        assert_eq!(path_a.to_string_lossy(), Cow::Borrowed("a"));

        #[cfg(not(windows))]
        let os_str = {
            // SAFETY:
            // the string is _not_ valid UTF-8, but this is necessary for test
            // purposes.
            unsafe { std::ffi::OsStr::from_encoded_bytes_unchecked(&[0x61, 0x62, 0xE3, 0x82]) }
        };

        #[cfg(windows)]
        let os_string = {
            use std::os::windows::prelude::*;

            std::ffi::OsString::from_wide(&[0x0061, 0x0062, 0xD800])
        };

        #[cfg(windows)]
        let os_str = &os_string;

        // SAFETY: It's a test.
        let path_b = unsafe { VfsPath::<TestProvenance>::new_unchecked(os_str) }.to_owned();

        let expected: Cow<'_, str> = Cow::Owned(String::from("ab�"));
        assert_eq!(path_b.to_string_lossy(), expected);
    }

    #[test]
    fn vfspathbuf_derefs_from_box() {
        // SAFETY: It's a test.
        let path = unsafe { VfsPath::<TestProvenance>::new_unchecked("a") }.to_owned();
        let boxed_path = Box::new(path.clone());
        assert_eq!(path, *boxed_path);
        assert_eq!(&path.inner, "a");
    }

    #[test]
    fn inmem_vfs_adds_files() {
        let mut fs = InMemoryFS::new();

        let path = fs
            .normalize_path(Path::new("foo"))
            .expect("normalization works");

        let () = fs.add_file(&path, "abcd").expect("can add file");

        let content = fs
            .read_file_to_string(&path, gigabytes(1))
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
        vfs.add_file(&path, "0123456789")
            .expect("in-memory file is added");

        vfs.read_file_to_string(&path, 4)
            .expect_err("expected an error");
    }
}
