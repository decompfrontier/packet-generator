//! Contains a custom VFS trait that allows the parse to parse files from
//! arbitrary sources.

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt::{Debug, Display},
    hash::Hash,
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::Arc,
};

mod disk;
mod memory;

pub use disk::{DiskFS, Root as DiskFSRoot};
pub use memory::InMemoryFS;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AccessMode {
    ReadOnly,
    ReadWrite,
}

/// A valid reference to a path for the VFS.
///
/// This type should only be constructed by a [`Vfs::normalize_path`].
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(transparent)]
struct VfsPath {
    inner: Path,
}

impl VfsPath {
    /// # Safety
    ///
    /// The path must be valid for the given VFS.
    pub unsafe fn new_unchecked<P: AsRef<Path> + ?Sized>(p: &P) -> &Self {
        // SAFETY:
        //  - `VfsPath` is repr(transparent).
        //  - `p` is a valid path by virtue of having the reference.
        unsafe { &*(std::ptr::from_ref::<Path>(p.as_ref()) as *const Self) }
    }
}

/// A valid owned path for the VFS.
///
/// This type should only be constructed by a [`Vfs::normalize_path`].
pub struct VfsPathBuf<V: Vfs> {
    inner: PathBuf,
    root: Arc<V::Root>,
    _vfs: PhantomData<fn() -> V>,
}

impl<V: Vfs> Debug for VfsPathBuf<V>
where
    V::Root: Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VfsPathBuf")
            .field("inner", &self.inner)
            .field("root", &self.root)
            .finish()
    }
}

impl<V: Vfs> Clone for VfsPathBuf<V> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            root: Arc::clone(&self.root),
            _vfs: self._vfs,
        }
    }
}

impl<V: Vfs> PartialEq for VfsPathBuf<V>
where
    V::Root: Eq,
{
    fn eq(&self, other: &Self) -> bool {
        self.inner == other.inner && self.root == other.root && self._vfs == other._vfs
    }
}

impl<V: Vfs> Eq for VfsPathBuf<V> where V::Root: Eq {}

impl<V: Vfs> PartialOrd for VfsPathBuf<V>
where
    V::Root: Ord,
{
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<V: Vfs> Hash for VfsPathBuf<V>
where
    V::Root: Hash,
{
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.inner.hash(state);
        self.root.hash(state);
        self._vfs.hash(state);
    }
}

impl<V: Vfs> Ord for VfsPathBuf<V>
where
    V::Root: Ord,
{
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.root
            .cmp(&other.root)
            .then_with(|| self.inner.cmp(&other.inner))
    }
}

impl<V: Vfs> VfsPathBuf<V> {
    /// # Safety
    ///
    /// The path must be valid ([`Vfs::normalize_path`]) for the VFS.
    pub unsafe fn new_unchecked(path: impl Into<PathBuf>, root: Arc<V::Root>) -> Self {
        Self {
            inner: path.into(),
            root,
            _vfs: PhantomData,
        }
    }

    #[must_use]
    pub fn display(&self) -> impl Display {
        format!("{}:{}", self.root.label(), self.inner.display())
    }

    #[must_use]
    pub fn as_path_ref(&self) -> VfsPathRef<'_, V> {
        VfsPathRef {
            // SAFETY: This path was validated when the VfsPathBuf was
            // constructed.
            path: unsafe { VfsPath::new_unchecked(&self.inner) },
            root: &self.root,
            _vfs: PhantomData,
        }
    }

    #[must_use]
    pub fn parent(&self) -> Option<VfsPathRef<'_, V>> {
        self.inner.parent().map(|p| VfsPathRef {
            // SAFETY: Getting the parent is safe.
            path: unsafe { VfsPath::new_unchecked(p) },
            root: &self.root,
            _vfs: PhantomData,
        })
    }

    #[must_use]
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        self.inner.to_string_lossy()
    }

    #[must_use]
    pub fn root_qualified_to_string_lossy(&self) -> String {
        format!("{}:{}", self.root.label(), self.inner.to_string_lossy())
    }
}

pub struct VfsPathRef<'a, V: Vfs> {
    path: &'a VfsPath,
    root: &'a Arc<V::Root>,
    _vfs: PhantomData<fn() -> V>,
}

impl<V: Vfs> Debug for VfsPathRef<'_, V>
where
    V::Root: Debug,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VfsPathRef")
            .field("path", &self.path)
            .field("root", &self.root)
            .finish()
    }
}

impl<V: Vfs> Clone for VfsPathRef<'_, V> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<V: Vfs> Copy for VfsPathRef<'_, V> {}

impl<V: Vfs> VfsPathRef<'_, V> {
    #[must_use]
    pub fn to_owned(&self) -> VfsPathBuf<V> {
        VfsPathBuf {
            inner: self.path.inner.to_owned(),
            root: Arc::clone(self.root),
            _vfs: PhantomData,
        }
    }

    #[must_use]
    pub fn parent(self) -> Option<Self> {
        let parent = self.path.inner.parent()?;

        Some(Self {
            // SAFETY: Parent should be inside VFS.
            path: unsafe { VfsPath::new_unchecked(parent) },
            root: self.root,
            _vfs: PhantomData,
        })
    }

    #[must_use]
    pub fn display_relative(&self) -> impl Display {
        self.path.inner.display()
    }

    #[must_use]
    pub fn display_root_qualified(&self) -> impl Display {
        format!("{}:{}", self.root.label(), self.path.inner.display())
    }

    #[must_use]
    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        self.path.inner.to_string_lossy()
    }

    #[must_use]
    pub fn root_qualified_to_string_lossy(&self) -> String {
        format!(
            "{}:{}",
            self.root.label(),
            self.path.inner.to_string_lossy()
        )
    }

    #[must_use]
    pub fn root(&self) -> &V::Root {
        self.root
    }

    #[must_use]
    pub const fn root_arc(&self) -> &Arc<V::Root> {
        self.root
    }

    #[must_use]
    pub const fn relative_path(&self) -> &Path {
        &self.path.inner
    }

    /// Joins `other` onto this path and normalizes it.
    ///
    /// Relative paths stay in the root of `self`; absolute paths may select
    /// any configured root.
    ///
    /// # Errors
    ///
    /// Returns an error if the joined path cannot be normalized, or if it
    /// escapes the root.
    pub fn join(&self, other: impl AsRef<Path>, vfs: &V) -> Result<VfsPathBuf<V>, std::io::Error> {
        let other = other.as_ref();

        let result = if other.is_absolute() {
            // Absolute imports are allowed to select any configured root.
            vfs.normalize_path(other)
        } else {
            // Relative imports must stay in the root of the importing file.
            vfs.normalize_path_in_root(self.root, self.path.inner.join(other))
        };

        result.map_err(|e| {
            std::io::Error::other(format!(
                "failed to normalize path when joining \"{}\" with \"{}\": {e}",
                self.display_relative(),
                other.display()
            ))
        })
    }
}

pub trait VfsRoot {
    /// Human-readable label used in diagnostics.
    fn label(&self) -> &str;

    /// Canonical path of the root as opened.
    fn canonical(&self) -> &Path;
}

/// A Virtual File System trait for generically reading files.
pub trait Vfs: Sync {
    type Root: VfsRoot + Send + Sync;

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

    /// Normalizes a path relative to a specific root.
    ///
    /// Unlike [`Vfs::normalize_path`], relative paths are resolved against
    /// `root`, not against the process current directory.
    ///
    /// # Errors
    ///
    /// May return `Err` when normalizing the path, or when the path escapes
    /// `root`.
    fn normalize_path_in_root(
        &self,
        root: &Arc<Self::Root>,
        path: impl AsRef<Path>,
    ) -> Result<VfsPathBuf<Self>, std::io::Error>
    where
        Self: Sized,
    {
        let _ = root;
        self.normalize_path(path)
    }

    /// # Errors
    ///
    /// May return `Err` when reading the file at `path`.
    fn read_file_to_string(
        &self,
        path: &VfsPathRef<'_, Self>,
        max_length: usize,
    ) -> Result<String, std::io::Error>
    where
        Self: Sized;
}

#[cfg(test)]
mod tests {
    use std::{
        path::{Path, PathBuf},
        sync::LazyLock,
    };

    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    struct TestRoot;

    impl VfsRoot for TestRoot {
        fn label(&self) -> &'static str {
            "test"
        }

        fn canonical(&self) -> &Path {
            static TEST_PATH: LazyLock<PathBuf> = LazyLock::new(|| PathBuf::from("/foo/bar"));

            &TEST_PATH
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Eq, Ord, Hash)]
    struct TestProvenance;

    impl Vfs for TestProvenance {
        type Root = TestRoot;

        fn normalize_path(&self, path: impl AsRef<Path>) -> Result<VfsPathBuf<Self>, std::io::Error>
        where
            Self: Sized,
        {
            // SAFETY: It's a test.
            Ok(unsafe { VfsPathBuf::new_unchecked(path.as_ref(), Arc::new(TestRoot)) })
        }

        fn read_file_to_string(
            &self,
            _path: &VfsPathRef<'_, Self>,
            _max_length: usize,
        ) -> Result<String, std::io::Error>
        where
            Self: Sized,
        {
            Ok(String::from("hello"))
        }
    }

    #[test]
    fn vfspath_is_a_path() {
        let path = Path::new("test.kdl");
        // SAFETY: It's a test.
        let path2 = unsafe { VfsPath::new_unchecked(&path) };

        assert_eq!(&path2.inner, path);
        assert_eq!(path2.inner.as_os_str(), path.as_os_str());
        assert_eq!(path2.inner.to_string_lossy(), path.to_string_lossy());
    }

    #[test]
    fn vfspathbuf_is_a_pathbuf() {
        let path = PathBuf::from("test.kdl");
        let path2: VfsPathBuf<TestProvenance> = VfsPathBuf {
            inner: path.clone(),
            root: Arc::new(TestRoot),
            _vfs: PhantomData,
        };

        assert_eq!(path2.inner.to_string_lossy(), path.to_string_lossy());
    }

    // #[test]
    // fn vfspath_can_clone_into_vfspathbuf() {
    //     // SAFETY: It's a test.
    //     let vfs_path = unsafe { VfsPath::new_unchecked("a") };
    //     let mut path: VfsPathBuf<TestProvenance> = VfsPathBuf {
    //         inner: PathBuf::new(),
    //         root: Arc::new(()),
    //         _vfs: PhantomData,
    //     };
    //     vfs_path.clone_into(&mut path);
    //
    //     assert_eq!(&path.inner, "a");
    //     assert_eq!(&path.inner, &vfs_path.inner);
    // }

    #[test]
    fn vfspathbuf_to_string_lossy_works() {
        // SAFETY: It's a test.
        let path_a = unsafe { VfsPath::new_unchecked("a") }.to_owned();
        assert_eq!(path_a.inner.to_string_lossy(), Cow::Borrowed("a"));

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
        let path_b = unsafe { VfsPath::new_unchecked(os_str) }.to_owned();

        let expected: Cow<'_, str> = Cow::Owned(String::from("ab�"));
        assert_eq!(path_b.inner.to_string_lossy(), expected);
    }

    #[test]
    fn vfspathbuf_derefs_from_box() {
        // SAFETY: It's a test.
        let path = unsafe { VfsPath::new_unchecked("a") }.to_owned();
        let boxed_path = Box::new(path);
        assert_eq!(path, *boxed_path);
        assert_eq!(&path.inner, "a");
    }
}
