#![allow(
    clippy::expect_used,
    clippy::needless_borrows_for_generic_args,
    reason = "Sir, this is a test file"
)]

use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::symlink;

use packet_generator::kdl_parser::Parser;
use packet_generator_cli::read_all_kdls_from_directory;
use vfs::{DiskFS, DiskFSRoot, Vfs};

fn project_path(name: &str) -> PathBuf {
    PathBuf::from_iter([env!("CARGO_MANIFEST_DIR"), "..", "target", name])
}

fn scratch(name: &str) -> PathBuf {
    let dir = project_path(name);
    if dir.exists() {
        fs::remove_dir_all(&dir).expect("remove old scratch directory");
    }
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn write(path: impl AsRef<Path>, content: &str) {
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent directories");
    }
    fs::write(path, content).expect("write file");
}

fn parser_opts(root: &Path) -> Parser<DiskFS> {
    let root = DiskFSRoot::new("default", root).expect("root is valid");
    Parser::new(DiskFS::new([root]).expect("root is a valid directory"))
}

#[test]
fn directory_input_reads_normal_files() {
    let base = scratch("sandbox-cli-normal");
    write(&base.join("normal.kdl"), "json Normal { doc \"x\" }\n");

    let opts = parser_opts(&base);
    let dir = opts
        .vfs()
        .normalize_path(".")
        .expect("directory is inside the root");

    let raw_parse = read_all_kdls_from_directory("default", Some(dir.as_path_ref()), &opts)
        .expect("directory is readable");

    let raw_document = raw_parse.raw_document().expect("should have definitions");

    assert_eq!(raw_document.json_definitions.len(), 1);
}

#[test]
fn glob_metacharacters_do_not_break_directory_input() {
    let base = scratch("sandbox-cli-glob");
    let dir = base.join("g[x]");
    write(&dir.join("inside.kdl"), "json Inside { doc \"x\" }\n");

    let opts = parser_opts(&base);
    let dir = opts
        .vfs()
        .normalize_path("g[x]")
        .expect("directory is inside the root");

    let raw_parse = read_all_kdls_from_directory("default", Some(dir.as_path_ref()), &opts)
        .expect("a literal directory name must not be interpreted by glob");

    let document = raw_parse.raw_document().expect("should work");

    assert_eq!(document.json_definitions.len(), 1);
}

#[cfg(unix)]
#[test]
fn directory_input_rejects_symlink_outside_root() {
    let base = scratch("sandbox-cli-symlink-out");
    let outside = scratch("sandbox-cli-symlink-out-outside");
    write(&outside.join("secret.kdl"), "json Secret { doc \"x\" }\n");
    symlink(&outside, base.join("leak")).expect("create directory symlink");

    let opts = parser_opts(&base);

    let raw_parse = read_all_kdls_from_directory("default", None, &opts).expect("should parse");

    assert_eq!(raw_parse.fatal_error_count(), 1);
}

#[cfg(unix)]
#[test]
fn directory_input_allows_symlink_inside_root() {
    let base = scratch("sandbox-cli-symlink-in");
    write(
        &base.join("sub").join("inside.kdl"),
        "json Inside { doc \"x\" }\n",
    );
    symlink(base.join("sub"), base.join("linkdir")).expect("create directory symlink");

    let opts = parser_opts(&base);

    let raw_parse = read_all_kdls_from_directory("default", None, &opts)
        .expect("inside-root symlinks are allowed");

    let document = raw_parse.raw_document().expect("should work");

    assert_eq!(document.json_definitions.len(), 1);
}
