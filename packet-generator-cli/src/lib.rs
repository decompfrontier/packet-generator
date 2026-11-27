use miette::{Context, IntoDiagnostic};
use packet_generator::kdl_parser::{Parser, RawParse};

use vfs::{DiskFS, VfsPathRef};

/// Reads KDL in a directory for the CLI.
///
/// The specific `subdirectory` can be provided, otherwise it's the VFS root.
///
/// # Errors
///
/// Errors if we cannot read the files from the filesystem.
pub fn read_all_kdls_from_directory(
    root_label: impl AsRef<str>,
    subdirectory: Option<VfsPathRef<'_, DiskFS>>,
    parser: &Parser<DiskFS>,
) -> Result<RawParse, miette::Report> {
    let vfs = parser.vfs();

    let files_to_read = vfs
        .glob_in_directory(root_label, subdirectory, "**/*.kdl")
        .into_diagnostic()
        .wrap_err("cannot glob files in filesystem")?;

    Ok(parser.parse(files_to_read.iter().map(|file| file.as_path_ref())))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::panic_in_result_fn, reason = "Sir, this is a test")]
    use packet_generator::intermediate::schema::Definition;

    use vfs::{DiskFS, DiskFSRoot, Vfs};

    use super::*;
    use std::{env::current_dir, path::PathBuf};

    #[test]
    fn read_directory_works() -> Result<(), miette::Report> {
        let parser = {
            let cwd = current_dir().map_err(|e| miette::miette!(e))?;
            let root = DiskFSRoot::new("project-dir", cwd).into_diagnostic()?;
            let vfs = DiskFS::new([root]).into_diagnostic()?;
            Parser::new(vfs)
        };

        let vfs = parser.vfs();

        let assets_dir = vfs
            .normalize_path(PathBuf::from_iter(&["tests", "assets"]))
            .map_err(|e| miette::miette!(e))?;

        dbg!(&assets_dir);

        let report =
            read_all_kdls_from_directory("project-dir", Some(assets_dir.as_path_ref()), &parser)?;

        if report.has_fatal_errors() {
            miette::bail!("There were errors");
        }

        if report.has_warnings() {
            miette::bail!("There were warnings");
        }

        let (document, diagnostics) = report.finalize().map_err(miette::Report::new)?;
        diagnostics.print();

        let definitions = document.into_registry()
            .map_err(miette::Report::new)?;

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
