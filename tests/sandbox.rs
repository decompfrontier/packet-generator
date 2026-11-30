//! Regression tests for the findings of the security review.
//!
//! Filesystem tests use `target/<test-name>` scratch directories, following the
//! pattern of `tests/e2e.rs`.
//!
//! Tests marked `#[ignore = "known issue: ..."]` assert the *desired* secure
//! behavior but currently fail. The safe ones can be run with:
//!
//! ```text
//! cargo test --test sandbox -- --ignored \
//!     --skip nested_kdl_blocks_do_not_overflow \
//!     --skip nested_block_comments_do_not_overflow \
//!     --skip import_chain_does_not_overflow \
//!     --skip fifo_is_rejected \
//!     --skip dev_zero_is_rejected
//! ```
//!
//! The skipped tests deliberately exercise stack exhaustion, blocking FIFOs,
//! or unbounded device reads. Run those individually under `timeout` (and,
//! for `dev_zero_is_rejected`, a memory limit). They will abort or hang the
//! test process on the current code.

#![allow(
    clippy::expect_used,
    clippy::needless_borrows_for_generic_args,
    clippy::redundant_pattern_matching,
    reason = "Sir, this is a test file"
)]

use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::symlink;

use packet_generator::{
    generators::{GeneratedSource, GenerationError, Generator, cpp::CxxGenerator, write_sources},
    intermediate::DefinitionRegistry,
    kdl_parser::{Diagnostics, Parser, ParsingError},
};

use vfs::{DiskFS, Vfs};

use vfs::DiskFSRoot;

const PROJECT_DIR: &str = env!("CARGO_MANIFEST_DIR");

fn project_path(name: &str) -> PathBuf {
    PathBuf::from_iter([PROJECT_DIR, "target", name])
}

/// Creates a clean scratch directory under `target/`.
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
    let root = DiskFSRoot::new("default", root).expect("root is a valid directory");
    Parser::new(DiskFS::new([root]).expect("can build vfs"))
}

fn parse_file(root: &Path, file: &str) -> Result<(DefinitionRegistry, Diagnostics), ParsingError> {
    let opts = parser_opts(root);
    let path = opts.vfs().normalize_path(file)?;
    packet_generator::parse_kdl([path.as_path_ref()], &opts).map_err(|e| {
        ParsingError::Diagnostics {
            diagnostics: e.diagnostics,
        }
    })
}

/// Parses and generates, returning `None` if either step rejects the input.
fn generate_if_parses(root: &Path, file: &str) -> Option<Vec<GeneratedSource>> {
    let (registry, _) = parse_file(root, file).ok()?;
    CxxGenerator::default().generate(&registry, "main").ok()
}

fn try_parse_and_generate(
    root: &Path,
    file: &str,
) -> Result<Result<Vec<GeneratedSource>, GenerationError>, ParsingError> {
    let (registry, _) = parse_file(root, file)?;
    Ok(CxxGenerator::default().generate(&registry, "main"))
}

// ---------------------------------------------------------------------------
// Root construction (fixed in `vfs: prevent users from mixing VfsPaths`)
// ---------------------------------------------------------------------------

#[test]
fn default_fs_rejects_empty_root() {
    DiskFSRoot::new("foo", "").expect_err("expected an error");
}

#[test]
fn default_fs_rejects_nonexistent_root() {
    DiskFSRoot::new("foo", project_path("sandbox-does-not-exist")).expect_err("expected an error");
}

#[test]
fn default_fs_rejects_file_root() {
    let base = scratch("sandbox-root-file");
    let file = base.join("root.txt");
    write(&file, "not a directory");
    DiskFSRoot::new("foo", &file).expect_err("expected an error");
}

#[cfg(unix)]
#[test]
fn default_fs_rejects_filesystem_root() {
    DiskFSRoot::new("foo", "/").expect_err("expected an error");
}

#[test]
fn default_fs_canonicalizes_relative_root() {
    let root = DiskFSRoot::new("foo", ".").expect("the current directory is a valid root");
    let vfs = DiskFS::new([root]).expect("can build vfs");
    vfs.normalize_path("Cargo.toml")
        .expect("Cargo.toml is inside the current directory");
}

#[cfg(unix)]
#[test]
fn default_fs_canonicalizes_symlink_root() {
    let real = scratch("sandbox-root-symlink-real");
    let link = project_path("sandbox-root-symlink-link");
    println!("real: {} \t link: {}", real.display(), link.display());
    _ = fs::remove_file(&link);
    symlink(&real, &link).expect("create symlink root");

    let file = PathBuf::from("inside.kdl");
    println!("file: {}", file.display());
    write(&real.join(&file), "json Foo { doc \"x\" }\n");

    let root = DiskFSRoot::new("default", &link).expect("a symlink to a directory is a valid root");
    let vfs = DiskFS::new([root]).expect("can build vfs");
    vfs.normalize_path(&file)
        .expect("the file is inside the canonical root");

    _ = fs::remove_file(&link);
}

// ---------------------------------------------------------------------------
// Sandbox: reads inside the root are allowed, outside reads are rejected
// ---------------------------------------------------------------------------

#[test]
fn sandbox_allows_import_inside_root() {
    let base = scratch("sandbox-inside");
    write(
        &base.join("sub").join("inside.kdl"),
        "json Inside { doc \"x\" }\n",
    );
    write(
        &base.join("main.kdl"),
        "import \"sub/inside.kdl\"\njson Foo { doc \"x\" }\n",
    );

    parse_file(&base, "main.kdl").expect("expected success");
}

#[test]
fn sandbox_rejects_absolute_import_outside_root() {
    let base = scratch("sandbox-absolute");
    let outside = scratch("sandbox-absolute-outside");
    let secret = outside.join("secret.kdl");
    write(&secret, "json Secret { doc \"x\" }\n");

    let import = secret.to_string_lossy().replace('\\', "/");
    write(
        &base.join("main.kdl"),
        &format!("import \"{import}\"\njson Foo {{ doc \"x\" }}\n"),
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[test]
fn sandbox_rejects_parent_relative_import_outside_root() {
    let base = scratch("sandbox-parent");
    let outside = scratch("sandbox-parent-outside");
    write(&outside.join("secret.kdl"), "json Secret { doc \"x\" }\n");

    write(
        &base.join("main.kdl"),
        "import \"../sandbox-parent-outside/secret.kdl\"\njson Foo { doc \"x\" }\n",
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[cfg(unix)]
#[test]
fn sandbox_rejects_symlink_file_outside_root() {
    let base = scratch("sandbox-symlink-file");
    let outside = scratch("sandbox-symlink-file-outside");
    let secret = outside.join("secret.kdl");
    write(&secret, "json Secret { doc \"x\" }\n");
    symlink(&secret, base.join("link.kdl")).expect("create file symlink");

    write(
        &base.join("main.kdl"),
        "import \"link.kdl\"\njson Foo { doc \"x\" }\n",
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[cfg(unix)]
#[test]
fn sandbox_rejects_symlink_directory_outside_root() {
    let base = scratch("sandbox-symlink-dir");
    let outside = scratch("sandbox-symlink-dir-outside");
    write(&outside.join("secret.kdl"), "json Secret { doc \"x\" }\n");
    symlink(&outside, base.join("linkdir")).expect("create directory symlink");

    write(
        &base.join("main.kdl"),
        "import \"linkdir/secret.kdl\"\njson Foo { doc \"x\" }\n",
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[cfg(unix)]
#[test]
fn sandbox_allows_symlink_directory_inside_root() {
    let base = scratch("sandbox-symlink-inside");
    write(
        &base.join("sub").join("inside.kdl"),
        "json Inside { doc \"x\" }\n",
    );
    symlink("sub", base.join("linkdir")).expect("create directory symlink");

    write(
        &base.join("main.kdl"),
        "import \"linkdir/inside.kdl\"\njson Foo { doc \"x\" }\n",
    );

    parse_file(&base, "main.kdl").expect("expected success");
}

#[test]
fn top_level_file_outside_root_is_rejected() {
    let base = scratch("sandbox-top-level");
    let outside = scratch("sandbox-top-level-outside");
    let file = outside.join("main.kdl");
    write(&file, "json Foo { doc \"x\" }\n");

    let opts = parser_opts(&base);
    opts.vfs()
        .normalize_path(&file)
        .expect_err("expected an error");
}

#[cfg(unix)]
#[test]
fn default_fs_rejects_symlink_paths() {
    let base = scratch("sandbox-vfs-symlink");
    let target = base.join("target.kdl");
    write(&target, "json Foo { doc \"x\" }\n");
    symlink(&target, base.join("link.kdl")).expect("create symlink");

    let root = DiskFSRoot::new("default", &base).expect("valid root");
    let vfs = DiskFS::new([root]).expect("valid vfs");
    vfs.normalize_path(base.join("link.kdl"))
        .expect_err("expected an error");
}

#[cfg(unix)]
#[test]
// #[ignore = "known issue: TOCTOU between normalize_path and
// read_file_to_string"]
fn read_file_to_string_rechecks_the_root() {
    let base = scratch("sandbox-toctou");
    let inside = base.join("main.kdl");
    let outside = scratch("sandbox-toctou-outside").join("secret.kdl");
    write(&inside, "json Inside { doc \"x\" }\n");
    write(&outside, "json Secret { doc \"x\" }\n");

    let root = DiskFSRoot::new("default", &base).expect("valid root");
    let vfs = DiskFS::new([root]).expect("valid vfs");
    let path = vfs
        .normalize_path("main.kdl")
        .expect("the inside path normalizes");

    // Simulate an attacker swapping the file after normalization. The read
    // must not follow the new symlink outside the root.
    fs::remove_file(&inside).expect("remove the inside file");
    symlink(&outside, &inside).expect("replace the inside file with a symlink");

    if let Ok(content) = vfs.read_file_to_string(&path.as_path_ref(), usize::MAX) {
        assert!(
            !content.contains("Secret"),
            "read a file outside the root after a TOCTOU swap"
        );
    }
}

#[test]
fn root_check_does_not_leak_file_existence() {
    let base = scratch("sandbox-existence-oracle");
    let outside = scratch("sandbox-existence-oracle-outside");
    let existing = outside.join("exists.kdl");
    let missing = outside.join("missing.kdl");
    write(&existing, "json Secret { doc \"x\" }\n");

    let root = DiskFSRoot::new("default", &base).expect("valid root");
    let vfs = DiskFS::new([root]).expect("valid vfs");
    let existing_err = vfs
        .normalize_path(&existing)
        .expect_err("outside path is rejected")
        .kind();
    let missing_err = vfs
        .normalize_path(&missing)
        .expect_err("outside path is rejected")
        .kind();

    assert_eq!(
        existing_err, missing_err,
        "the rejection must not reveal whether an outside path exists"
    );
}

// ---------------------------------------------------------------------------
// File size limit
// ---------------------------------------------------------------------------

#[test]
fn default_fs_enforces_max_length() {
    let base = scratch("sandbox-max-length");
    let file = PathBuf::from("big.kdl");
    write(&base.join(&file), "0123456789");

    let root = DiskFSRoot::new("default", &base).expect("valid root");
    let vfs = DiskFS::new([root]).expect("valid root");
    let path = vfs.normalize_path(&file).expect("file is inside the root");

    vfs.read_file_to_string(&path.as_path_ref(), 4)
        .expect_err("expected an error");
}

// ---------------------------------------------------------------------------
// Duplicate imports (fixed)
// ---------------------------------------------------------------------------

#[test]
fn duplicate_import_is_parsed_once() {
    let base = scratch("sandbox-duplicate-import");
    write(&base.join("inc.kdl"), "json Inc { doc \"x\" }\n");
    write(
        &base.join("main.kdl"),
        "import \"inc.kdl\"\nimport \"inc.kdl\"\njson Foo { doc \"x\" }\n",
    );

    let (registry, _) = parse_file(&base, "main.kdl").expect("KDL parses");
    let count = registry
        .all_definitions()
        .filter(|&idx| registry.get(idx).name() == "Inc")
        .count();

    assert_eq!(count, 1, "duplicate imports must not duplicate definitions");
}

// ---------------------------------------------------------------------------
// Type recursion depth (fixed)
// ---------------------------------------------------------------------------

fn nested_array_type(depth: usize) -> String {
    format!("{}i32::int{}", "[".repeat(depth), "]".repeat(depth))
}

fn write_deep_type_kdl(path: impl AsRef<Path>, depth: usize) {
    let ty = nested_array_type(depth);
    write(
        path,
        &format!(
            "json Foo {{\n    doc \"x\"\n    field a type=\"{ty}\" {{\n        key \"a\"\n        doc \"d\"\n    }}\n}}\n"
        ),
    );
}

#[test]
fn deep_type_nesting_is_rejected() {
    let base = scratch("sandbox-deep-type");
    write_deep_type_kdl(base.join("main.kdl"), 128);
    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[test]
fn type_nesting_under_limit_is_accepted() {
    let base = scratch("sandbox-deep-type-ok");
    write_deep_type_kdl(base.join("main.kdl"), 127);
    parse_file(&base, "main.kdl").expect("expected success");
}

// ---------------------------------------------------------------------------
// Known issues: generated C++ must not be injectable
// ---------------------------------------------------------------------------

#[test]
#[ignore = "known issue: C++ code injection via field key"]
fn field_key_cannot_inject_cpp() {
    let base = scratch("sandbox-inject-key");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "x"
    field bar type="str" {
        key "k\", []{ return 1; }(), \""
        doc "d"
    }
}
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        for source in sources {
            assert!(
                !source.content.contains("return 1"),
                "the field key was interpolated into C++"
            );
        }
    }
}

#[test]
#[ignore = "known issue: C++ code injection via string enum value"]
fn string_enum_value_cannot_inject_cpp() {
    let base = scratch("sandbox-inject-value");
    write(
        &base.join("main.kdl"),
        r#"str-enum Evil {
    doc "x"
    variant pwn {
        doc "d"
        value "\"; static int pwned = 1; constexpr const auto x = \""
    }
}
json Foo { doc "x" }
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        for source in sources {
            assert!(
                !source.content.contains("pwned"),
                "the string enum value was interpolated into C++"
            );
        }
    }
}

#[test]
#[ignore = "known issue: doc comments can escape with a trailing backslash"]
fn doc_trailing_backslash_is_escaped() {
    let base = scratch("sandbox-doc-backslash");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "ends with a backslash \\"
    field a type="str" {
        key "a"
        doc "d"
    }
}
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        for source in sources {
            assert!(
                !source
                    .content
                    .lines()
                    .any(|line| line.trim_start().starts_with("///") && line.ends_with('\\')),
                "a doc comment ends with a line-splicing backslash"
            );
        }
    }
}

#[test]
#[ignore = "known issue: control characters are emitted into generated comments"]
fn generated_comments_have_no_control_characters() {
    let base = scratch("sandbox-doc-control-chars");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "normal \u{1B}[31mRED\u{1B}[0m"
    field a type="str" {
        key "a"
        doc "d"
    }
}
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        for source in sources {
            assert!(
                !source.content.contains('\u{1b}'),
                "generated code contains a raw ESC character"
            );
            assert!(
                !source.content.contains('\r'),
                "generated code contains a raw carriage return"
            );
        }
    }
}

#[test]
#[ignore = "known issue: control characters are not sanitized in diagnostics"]
fn diagnostics_have_no_control_characters() {
    let base = scratch("sandbox-ansi-diagnostic");
    // The field is missing its `key` child, so this is a hard error (not a
    // warning), and the error message embeds the field name with a raw ESC.
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "x"
    field "bad\u{1B}[31mFIELD\u{1B}[0m" type="str" {
        doc "d"
    }
}
"#,
    );

    let err = parse_file(&base, "main.kdl").expect_err("the field is missing a key");
    let report = format!("{:?}", miette::Report::new(err));

    assert!(
        !report.contains('\u{1b}'),
        "the diagnostic contains a raw ANSI escape"
    );
}

// ---------------------------------------------------------------------------
// Known issues: panics instead of recoverable generation errors
// ---------------------------------------------------------------------------

#[test]
#[ignore = "known issue: panics on string-encoded definitions"]
fn string_encoded_definition_returns_error() {
    let base = scratch("sandbox-panic-string-encoded");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "x"
    field bar type="Baz::str" {
        key "k"
        doc "d"
    }
}
str-enum Baz {
    doc "x"
    variant v {
        doc "d"
        value "a"
    }
}
"#,
    );

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        try_parse_and_generate(&base, "main.kdl")
    }));

    assert!(matches!(result, Ok(_)), "generation must not panic");
}

#[test]
#[ignore = "known issue: panics on fixed-size string arrays"]
fn fixed_string_array_returns_error() {
    let base = scratch("sandbox-panic-fixed-string-array");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "x"
    field bar type="[str]::{sep(comma), size(3)}" {
        key "k"
        doc "d"
    }
}
"#,
    );

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        try_parse_and_generate(&base, "main.kdl")
    }));

    assert!(matches!(result, Ok(_)), "generation must not panic");
}

// ---------------------------------------------------------------------------
// Known issues: duplicate / shadowed definitions
// ---------------------------------------------------------------------------

#[test]
#[ignore = "known issue: duplicate JSON names are silently dropped"]
fn duplicate_json_names_are_rejected() {
    let base = scratch("sandbox-duplicate-json");
    write(
        &base.join("main.kdl"),
        "json Foo { doc \"x\" }\njson Foo { doc \"x\" }\n",
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[test]
#[ignore = "known issue: an enum can silently shadow a JSON definition"]
fn enum_shadowing_json_is_rejected() {
    let base = scratch("sandbox-enum-shadow");
    write(
        &base.join("main.kdl"),
        r#"str-enum Type {
    doc "x"
    variant v {
        doc "d"
        value "a"
    }
}
json Type { doc "x" }
"#,
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[test]
#[ignore = "known issue: duplicate enum names emit duplicate C++ definitions"]
fn duplicate_enum_names_are_rejected() {
    let base = scratch("sandbox-duplicate-enum");
    write(
        &base.join("main.kdl"),
        r#"str-enum E {
    doc "x"
    variant a {
        doc "d"
        value "1"
    }
}
str-enum E {
    doc "x"
    variant b {
        doc "d"
        value "2"
    }
}
json Foo { doc "x" }
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        assert_eq!(
            sources[0].content.matches("namespace E {").count(),
            1,
            "duplicate enum definitions were emitted"
        );
    }
}

#[test]
#[ignore = "known issue: duplicate enum variants emit duplicate C++ identifiers"]
fn duplicate_enum_variants_are_rejected() {
    let base = scratch("sandbox-duplicate-variant");
    write(
        &base.join("main.kdl"),
        r#"str-enum E {
    doc "x"
    variant a {
        doc "d"
        value "1"
    }
    variant a {
        doc "d"
        value "2"
    }
}
json Foo { doc "x" }
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        assert_eq!(
            sources[0].content.matches("constexpr const auto A").count(),
            1,
            "duplicate enum variants were emitted"
        );
    }
}

#[test]
#[ignore = "known issue: duplicate field keys emit duplicate Glaze keys"]
fn duplicate_field_keys_are_rejected() {
    let base = scratch("sandbox-duplicate-key");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "x"
    field a type="str" {
        key "same"
        doc "d"
    }
    field b type="str" {
        key "same"
        doc "d"
    }
}
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        assert_eq!(
            sources[0].content.matches("\"same\"").count(),
            1,
            "duplicate Glaze keys were emitted"
        );
    }
}

#[test]
#[ignore = "known issue: formatted identifiers are not checked for collisions"]
fn formatted_identifier_collisions_are_rejected() {
    let base = scratch("sandbox-identifier-collision");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "x"
    field foo type="str" {
        key "a"
        doc "d"
    }
    field Foo type="str" {
        key "b"
        doc "d"
    }
}
json foo { doc "x" }
"#,
    );

    if let Some(sources) = generate_if_parses(&base, "main.kdl") {
        let content = &sources[0].content;
        assert_eq!(
            content.matches("struct Foo;").count(),
            1,
            "two definitions formatted to the same C++ struct"
        );
        assert_eq!(
            content.matches("std::string foo;").count(),
            1,
            "two fields formatted to the same C++ member"
        );
    }
}

// ---------------------------------------------------------------------------
// Known issues: warnings are fatal, encodings/modifiers are ignored
// ---------------------------------------------------------------------------

#[test]
#[ignore = "known issue: warnings are treated as fatal errors"]
fn unknown_node_is_a_warning() {
    let base = scratch("sandbox-warning-node");
    write(
        &base.join("main.kdl"),
        "unknown-node \"x\"\njson Foo { doc \"x\" }\n",
    );

    let (_, diagnostics) =
        parse_file(&base, "main.kdl").expect("unknown nodes should not abort parsing");
    assert_eq!(diagnostics.error_count(), 1);
}

#[test]
#[ignore = "known issue: unknown modifiers are silently ignored"]
fn unknown_modifier_is_rejected() {
    let base = scratch("sandbox-unknown-modifier");
    write(
        &base.join("main.kdl"),
        r#"json Foo {
    doc "x"
    field a type="str::bogus" {
        key "a"
        doc "d"
    }
}
"#,
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

// ---------------------------------------------------------------------------
// Known issues: write_sources trusts the generated filename
// ---------------------------------------------------------------------------

#[test]
#[ignore = "known issue: write_sources allows `..` to escape the base directory"]
fn write_sources_rejects_parent_traversal() {
    let base = scratch("sandbox-write-parent");
    let escaped = project_path("sandbox-write-parent-escaped.hpp");
    _ = fs::remove_file(&escaped);

    let source = GeneratedSource {
        filename: PathBuf::from("../sandbox-write-parent-escaped.hpp"),
        content: String::from("pwned"),
    };
    _ = write_sources(&base, &[source]);

    assert!(
        !escaped.exists(),
        "write_sources wrote outside its base directory"
    );
    _ = fs::remove_file(&escaped);
}

#[test]
#[ignore = "known issue: write_sources allows absolute filenames to escape the base"]
fn write_sources_rejects_absolute_filename() {
    let base = scratch("sandbox-write-absolute");
    let escaped = project_path("sandbox-write-absolute-escaped.hpp");
    _ = fs::remove_file(&escaped);

    let source = GeneratedSource {
        filename: escaped.clone(),
        content: String::from("pwned"),
    };
    _ = write_sources(&base, &[source]);

    assert!(
        !escaped.exists(),
        "write_sources wrote to an absolute path outside its base"
    );
    _ = fs::remove_file(&escaped);
}

#[cfg(unix)]
#[test]
#[ignore = "known issue: write_sources follows symlinks in the output path"]
fn write_sources_does_not_follow_symlink() {
    let base = scratch("sandbox-write-symlink");
    let victim = project_path("sandbox-write-victim.txt");
    write(&victim, "original");
    symlink(&victim, base.join("out.hpp")).expect("create output symlink");

    let source = GeneratedSource {
        filename: PathBuf::from("out.hpp"),
        content: String::from("pwned"),
    };
    _ = write_sources(&base, &[source]);

    assert_eq!(
        fs::read_to_string(&victim).expect("read victim"),
        "original",
        "write_sources followed a symlink and overwrote the target"
    );
}

// ---------------------------------------------------------------------------
// Known issues: hard links and special files
// ---------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn hard_link_inside_root_cannot_escape() {
    let base = scratch("sandbox-hardlink");
    let outside = scratch("sandbox-hardlink-outside");
    let secret = outside.join("secret.kdl");
    write(&secret, "json Secret { doc \"x\" }\n");
    fs::hard_link(&secret, base.join("hardlink.kdl")).expect("create hard link");

    write(
        &base.join("main.kdl"),
        "import \"hardlink.kdl\"\njson Foo { doc \"x\" }\n",
    );

    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[cfg_attr(not(all(unix, not(target_os = "macos"))), ignore = "cannot use FIFO")]
#[test]
fn fifo_is_rejected() {
    let base = scratch("sandbox-fifo");
    let fifo = base.join("fifo.kdl");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo is available");
    assert!(status.success());

    write(
        &base.join("main.kdl"),
        "import \"fifo.kdl\"\njson Foo { doc \"x\" }\n",
    );

    // This currently opens the FIFO and blocks until a writer appears.
    parse_file(&base, "main.kdl").expect_err("expected an error");
}

#[cfg(target_os = "linux")]
#[test]
fn dev_zero_is_rejected() {
    let root = DiskFSRoot::new("dev", "/dev").expect("/dev is a valid root");
    let vfs = DiskFS::new([root]).expect("can build vfs");
    vfs.normalize_path("zero")
        .expect_err("must not construct character device");
}

// ---------------------------------------------------------------------------
// Known issues: parser recursion is unbounded
// ---------------------------------------------------------------------------

#[test]
#[ignore = "known issue: nested KDL blocks overflow the stack; aborts the test process"]
fn nested_kdl_blocks_do_not_overflow() {
    let base = scratch("sandbox-kdl-nesting");
    let depth: usize = 5_000;
    let mut kdl = String::new();
    for i in 0..depth {
        kdl.push_str("node");
        if i + 1 < depth {
            kdl.push_str(" { ");
        }
    }
    kdl.push('\n');
    for _ in 0..depth.saturating_sub(1) {
        kdl.push('}');
    }
    kdl.push('\n');
    write(&base.join("main.kdl"), &kdl);

    // Any result is acceptable as long as the process survives.
    _ = parse_file(&base, "main.kdl");
}

#[test]
#[ignore = "known issue: nested block comments overflow the stack; aborts the test process"]
fn nested_block_comments_do_not_overflow() {
    let base = scratch("sandbox-comment-nesting");
    let depth = 20_000;
    let kdl = format!(
        "{}{}\njson Foo {{ doc \"x\" }}\n",
        "/*".repeat(depth),
        "*/".repeat(depth)
    );
    write(&base.join("main.kdl"), &kdl);

    // Any result is acceptable as long as the process survives.
    _ = parse_file(&base, "main.kdl");
}

#[test]
#[ignore = "known issue: import chains overflow the stack; aborts the test process"]
fn import_chain_does_not_overflow() {
    let base = scratch("sandbox-import-chain");
    let depth = 20_000;
    for i in 0..depth {
        let content = if i + 1 < depth {
            format!("import \"f{}.kdl\"\n", i + 1)
        } else {
            String::from("json End { doc \"x\" }\n")
        };
        write(base.join(format!("f{i}.kdl")), &content);
    }

    // Any result is acceptable as long as the process survives.
    _ = parse_file(&base, "f0.kdl");
}
