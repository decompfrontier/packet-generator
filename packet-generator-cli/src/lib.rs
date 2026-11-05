use miette::{Context, IntoDiagnostic};
use packet_generator::{
    kdl_parser::{ParserOpts, ParsingWarnings, UnparsedKdl, schema::RawDocument},
    vfs::{DefaultFS, VfsPath},
};

/// Reads KDL in a directory for the CLI.
///
/// The specific `subdirectory` can be provided, otherwise it's the VFS root.
///
/// # Errors
///
/// Errors if we cannot read the files from the filesystem.
pub fn read_all_kdls_from_directory(
    subdirectory: Option<&VfsPath<DefaultFS>>,
    parser_opts: &ParserOpts<DefaultFS>,
) -> Result<(RawDocument, ParsingWarnings), miette::Report> {
    let vfs = parser_opts.vfs();

    let files_to_read = vfs
        .glob_in_directory(subdirectory, "**/*.kdl")
        .into_diagnostic()
        .wrap_err("cannot glob files in filesystem")?;

    let files_to_read = files_to_read
        .iter()
        .map(|f| UnparsedKdl::new(f))
        .collect::<Vec<_>>();

    Ok(packet_generator::kdl_parser::raw_parse_kdl(
        &files_to_read,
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
            let vfs = DefaultFS::new(cwd).into_diagnostic()?;
            ParserOpts::new(vfs)
        };

        let vfs = parser_opts.vfs();

        let assets_dir = vfs
            .normalize_path(PathBuf::from_iter(&["tests", "assets"]))
            .map_err(|e| miette::miette!(e))?;

        dbg!(&assets_dir);

        let (document, warnings) = read_all_kdls_from_directory(Some(&assets_dir), &parser_opts)?;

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
