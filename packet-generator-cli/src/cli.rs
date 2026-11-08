#![expect(dead_code, reason = "The generators are not implemented yet.")]

use std::path::PathBuf;

use bpaf::{Bpaf, Parser, long};

/// The tool can generate bindings for one of the following programming
/// languages. Make sure to select the one you care about.
#[derive(Debug, Clone, Bpaf)]
pub enum CxxSerializer {
    /// Serialize in JSON with Glaze
    Glaze,

    /// Serialize in JSON with simdjson
    Simdjson,
}

#[derive(Debug, Clone, Bpaf)]
#[bpaf(adjacent)]
pub struct CxxOptions {
    cxx: (),

    #[bpaf(external(cxx_serializer))]
    pub serializer: CxxSerializer,
}

/// The tool can generate bindings for one of the following programming
/// languages. Make sure to select the one you care about.
#[derive(Debug, Clone, Bpaf)]
pub enum RustSerializer {
    /// Serialize in JSON with Glaze
    Serde,
}

#[derive(Debug, Clone, Bpaf)]
#[bpaf(adjacent)]
pub struct RustOptions {
    rust: (),

    #[bpaf(external(rust_serializer))]
    pub serializer: RustSerializer,
}

/// The tool can generate bindings for one of the following programming
/// languages.
///
/// Make sure to select the one you care about.
#[derive(Debug, Clone, Bpaf)]
pub enum ProgrammingLanguage {
    Cxx(#[bpaf(external(cxx_options))] CxxOptions),

    /// Rust
    Rust(#[bpaf(external(rust_options))] RustOptions),
}

#[derive(Debug, Clone, Bpaf)]
pub enum Command {
    /// Parses a KDL file and dumps its representation, without generating
    /// anything else.
    #[bpaf(command("dump"))]
    DumpRepresentation {
        /// KDL definition file to parse.
        /// May also be a directory.
        ///
        /// Example: mst/unit.kdl
        #[bpaf(positional("INPUT"))]
        input: String,
    },

    /// Parses a KDL file and generates the boilerplate code for a language.
    #[bpaf(command("generate"))]
    Generate {
        /// KDL definition file to parse.
        ///
        /// Example: mst/unit.kdl
        #[bpaf(short, long)]
        input: String,

        /// The directory where to generate implementations for the definitions
        /// provided in FILENAME.
        #[bpaf(short, long)]
        output_directory: Option<String>,

        /// The language for which the tool should generate bindings for.
        #[bpaf(external(programming_language))]
        language: ProgrammingLanguage,
    },

    /// Prints version information.
    #[bpaf(command("version"))]
    Version {},
}

fn parse_roots(s: impl AsRef<str>) -> Result<(String, PathBuf), &'static str> {
    let (key, value) = s.as_ref().split_once('=').ok_or("expected NAME=VALUE")?;
    Ok((key.to_string(), PathBuf::from(value)))
}

fn add_root() -> impl Parser<Vec<(String, PathBuf)>> {
    long("with-root")
        .short('r')
        .help(
            "\
Root path from which the parser can read/write files.

This option should be set with care, since it can allow an attacker
 to (possibly) read arbitrary files via malicious KDLs.
 By default, this is the current working directory, so
 `packet-generator` would not access files outside of it.

Specifying this option once removes the current directory from the
 list of paths, that is it has to be added again on its own.
 Multiple roots can be specified at the same time; the parser will try to
 understand on its own how to resolve which file.

Cannot be set to the root drive (/, C:\\, ...).

[NAME] is flavor text to disambiguate two files with same filename.",
        )
        .argument::<String>("NAME=VALUE")
        .parse(parse_roots)
        .many()
}

#[derive(Debug, Clone, Bpaf)]
#[bpaf(options)]
pub struct CliArgs {
    #[bpaf(external(add_root))]
    pub parser_roots: Vec<(String, PathBuf)>,

    #[bpaf(external)]
    pub command: Command,
}

pub fn parse_args() -> CliArgs {
    cli_args().run()
}
