use std::{fmt::Display, str::FromStr};

use bpaf::Bpaf;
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

    /// Generate multiple header files instead of one `.hpp` with every
    /// definition.
    #[bpaf(long("multiple-headers"))]
    pub multiple_headers: bool,

    /// Generate the files with a specific namespace.
    #[bpaf(long("namespace"), argument("A::B::C"))]
    pub namespace: Option<String>,
}
