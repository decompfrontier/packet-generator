#![expect(dead_code, reason = "The generators are not implemented yet.")]

use std::{fmt::Display, path::PathBuf, str::FromStr};

use bpaf::{Bpaf, Parser, long};
use packet_generator::generators::cpp::{FieldOrder, TargetLayout};

#[derive(Debug, Clone, Default, Bpaf)]
pub enum CxxFieldOrder {
    /// Order fields exactly as in the order in the KDLs.
    #[default]
    Source,

    /// Order fields aligned to x86-64 SYSV ABI.
    /// Makes the total struct size smaller in memory.
    Aligned,
}

impl From<CxxFieldOrder> for FieldOrder {
    fn from(value: CxxFieldOrder) -> Self {
        match value {
            CxxFieldOrder::Source => Self::Source,
            CxxFieldOrder::Aligned => Self::Aligned,
        }
    }
}

impl Display for CxxFieldOrder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Source => write!(f, "source"),
            Self::Aligned => write!(f, "aligned"),
        }
    }
}

impl FromStr for CxxFieldOrder {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "source" => Ok(Self::Source),
            "aligned" => Ok(Self::Aligned),
            _ => Err("expected `source` or `aligned`"),
        }
    }
}

#[derive(Debug, Clone, Bpaf)]
pub enum CxxTargetPlatform {
    SysVX32,
    SysVX64,
    WinX32,
    WinX64,
    AndroidArmhf,
    AndroidAarch64,
    DarwinAarch64,
}

impl FromStr for CxxTargetPlatform {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "sysv-x32" => Ok(Self::SysVX32),
            "sysv-x64" => Ok(Self::SysVX64),
            "win-x32" => Ok(Self::WinX32),
            "win-x64" => Ok(Self::WinX64),
            "android-armhf" => Ok(Self::AndroidArmhf),
            "android-aarch64" => Ok(Self::AndroidAarch64),
            "darwin-aarch64" => Ok(Self::DarwinAarch64),
            _ => Err(
                "expected one of `sysv-x32`, `sysv-x64`, `win-x32`, `win-x64`, `android-armhf`, `android-aarch64`, `darwin-aarch64`.",
            ),
        }
    }
}

impl From<CxxTargetPlatform> for TargetLayout {
    fn from(value: CxxTargetPlatform) -> Self {
        match value {
            CxxTargetPlatform::SysVX32 => Self::SYSV_X32,
            CxxTargetPlatform::SysVX64 => Self::SYSV_X64,
            CxxTargetPlatform::WinX32 => Self::WIN_X32,
            CxxTargetPlatform::WinX64 => Self::WIN_X64,
            CxxTargetPlatform::AndroidArmhf => Self::ARMHF,
            CxxTargetPlatform::AndroidAarch64 | CxxTargetPlatform::DarwinAarch64 => Self::AARCH64,
        }
    }
}

/// Which serialization library to use for C++.
#[derive(Debug, Clone, Bpaf)]
pub enum CxxSerializer {
    /// Serialize in JSON with Glaze
    Glaze,

    /// Serialize in JSON with simdjson
    #[bpaf(skip)]
    Simdjson,
}

#[derive(Debug, Clone, Bpaf)]
#[bpaf(adjacent)]
pub struct CxxOptions {
    cxx: (),

    #[bpaf(external(cxx_serializer))]
    pub serializer: CxxSerializer,

    #[bpaf(
        long("field-order"),
        argument("ORDER"),
        fallback(CxxFieldOrder::Source),
        help(
            "\
How the fields of C++ structs should be ordered, specify either `source` or `aligned`.

`source`: the order will follow the exact declaration order inside the KDLs.

`aligned`: the C++ generator will re-order the fields from largest to smallest,
as to optimize the memory layout of the struct."
        ),
        display_fallback
    )]
    pub order: CxxFieldOrder,

    #[bpaf(
        long("target-platform"),
        argument("PLATFORM"),
        help(
            "\
            Specifies the target platform for which to generate the code.
            By default, not specifying this option implies using the platform
            for which `packet-generator` is currently compiled for.

            Accepted values:
                `sysv-x32`, `sysv-x64`

                `win-x32`, `win-x64`

                `android-armhf`, `android-aarch64`

                `darwin-aarch64`"
        )
    )]
    pub platform: Option<CxxTargetPlatform>,

    /// Generate the files with a specific namespace.
    #[bpaf(long("namespace"), argument("A::B::C"))]
    pub namespace: Option<String>,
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
    #[bpaf(skip)]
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
        /// KDL definition file or directory to parse.
        ///
        /// Example: mst/unit.kdl
        #[bpaf(short, long, argument("PATH"))]
        input: String,

        /// The directory where to generate implementations for the definitions
        /// provided in FILENAME.
        #[bpaf(short, long, argument("DIR"))]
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_invariants() {
        cli_args().check_invariants(false);
    }
}
