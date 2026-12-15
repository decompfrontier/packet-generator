#![forbid(clippy::unwrap_used, clippy::unwrap_in_result)]

#[cfg(feature = "mimalloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::{env::current_dir, path::PathBuf};

use miette::{Context, IntoDiagnostic, miette};
use packet_generator::generators::cpp::FileMode;
use packet_generator::generators::write_sources;
use packet_generator::kdl_parser::{Diagnostics, Document, Parser, RawParse};
use packet_generator::{
    generators::{self, Generator, cpp::CxxGenerator},
    intermediate::DefinitionRegistry,
};
use vfs::{DiskFS, DiskFSRoot, Vfs};

use packet_generator_cli::read_all_kdls_from_directory;

use crate::cli::cxx::CxxSerializer;

mod cli;

fn finalize_raw(raw: RawParse) -> Result<(Document, Diagnostics), miette::Report> {
    match raw {
        RawParse::Done { .. } => match raw.finalize() {
            Ok(result) => Ok(result),
            Err(error) => {
                error.diagnostics.print();
                Err(miette!("schema validation failed"))
            }
        },

        RawParse::Fatal(diagnostics) => {
            diagnostics.print();

            Err(miette!("failed to parse schema"))
        }
    }
}

fn into_definitions(document: Document) -> Result<DefinitionRegistry, miette::Report> {
    match document.into_registry() {
        Ok(definitions) => Ok(definitions),
        Err(error) => {
            error.diagnostics.print();
            Err(miette!("could not build the definition registry"))
        }
    }
}

fn main() -> Result<(), miette::Report> {
    let args = cli::parse_args();

    let mut roots: Vec<_> = args
        .parser_roots
        .iter()
        .map(|(name, path)| -> Result<_, _> { DiskFSRoot::new(name, path) })
        .collect::<Result<_, _>>()
        .into_diagnostic()?;

    if roots.is_empty() {
        let cwd = current_dir().map_err(|e| miette::miette!(e))?;
        roots.push(DiskFSRoot::new("cwd", cwd).into_diagnostic()?);
    }

    let parser_opts = {
        let vfs = DiskFS::new(roots).into_diagnostic()?;
        Parser::new(vfs)
    };

    match args.command {
        cli::Command::DumpRepresentation { input } => {
            let vfs = parser_opts.vfs();

            let path = vfs.normalize_path(&input).into_diagnostic()?;

            let disk_path = PathBuf::from(&input);

            let raw_parse = if disk_path.is_dir() {
                read_all_kdls_from_directory("cwd", Some(path.as_path_ref()), &parser_opts)?
            } else {
                parser_opts.parse([path.as_path_ref()])
            };

            let (doc, diagnostics) = finalize_raw(raw_parse)?;
            diagnostics.print();

            let definitions = into_definitions(doc)?;

            println!("Registry: {:#?}", definitions);
        }

        cli::Command::Generate {
            input,
            language,
            output_directory,
            base_filename,
        } => {
            let output_directory = match output_directory.map(PathBuf::from) {
                Some(v) => v,
                None => current_dir().map_err(|e| miette::miette!(e))?,
            };

            let vfs = parser_opts.vfs();

            let path = vfs.normalize_path(&input).into_diagnostic()?;

            let disk_path = PathBuf::from(&input);

            let raw_parse = if disk_path.is_dir() {
                read_all_kdls_from_directory("cwd", Some(path.as_path_ref()), &parser_opts)?
            } else {
                parser_opts.parse([path.as_path_ref()])
            };

            let (doc, diagnostics) = finalize_raw(raw_parse)?;
            diagnostics.print();

            let definitions = into_definitions(doc)?;

            let generator = match language {
                cli::ProgrammingLanguage::Cxx(options) => {
                    let json_library = match options.serializer {
                        CxxSerializer::Glaze => generators::cpp::JSONLibrary::Glaze,

                        CxxSerializer::Simdjson => {
                            return Err(miette::miette!(
                                "Simdjson generator for C++ is not implemented!"
                            ));
                        }
                    };

                    let cxx_generator = CxxGenerator::new(
                        json_library,
                        Some(generators::cpp::TestingLibrary::GoogleTest),
                    )
                    .with_field_order(options.order.into());

                    let cxx_generator = if let Some(layout) = options.platform {
                        cxx_generator.with_layout(layout.into())
                    } else {
                        cxx_generator
                    };

                    let cxx_generator = if let Some(namespace) = options.namespace {
                        cxx_generator.with_namespace(namespace)
                    } else {
                        cxx_generator
                    };

                    let cxx_generator = if options.multiple_headers {
                        cxx_generator.with_file_mode(FileMode::MultipleHeaders)
                    } else {
                        cxx_generator.with_file_mode(FileMode::SingleHeader)
                    };

                    Box::new(cxx_generator)
                }

                cli::ProgrammingLanguage::Rust(_serializer) => {
                    return Err(miette::miette!(
                        "Rust generator is currently not implemented!"
                    ));
                }

                cli::ProgrammingLanguage::CSharp(_serializer) => {
                    return Err(miette::miette!(
                        "C# generator is currently not implemented!"
                    ));
                }
            };

            let base_filename = match base_filename.as_ref() {
                Some(base_filename) => base_filename,
                None => disk_path
                    .file_stem()
                    .ok_or_else(|| {
                        miette!(
                            "could not obtain file name from path `{}`",
                            disk_path.display()
                        )
                    })?
                    .to_str()
                    .ok_or_else(|| {
                        miette!(
                            "file name `{}` is not a valid UTF-8 string",
                            disk_path.display()
                        )
                    })?,
            };

            let sources = generator
                .generate(&definitions, base_filename)
                .into_diagnostic()
                .wrap_err("could not generate sources")?;

            write_sources(&output_directory, &sources)?;
        }

        cli::Command::Version {} => {
            let version = env!("CARGO_PKG_VERSION");
            print!("packet-generator v{version}");

            #[cfg(feature = "mimalloc")]
            {
                print!(" [+mimalloc]");
            }

            #[cfg(feature = "parallel")]
            {
                print!(" [+parallel]");
            }

            println!();
        }
    }

    Ok(())
}
