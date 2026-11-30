//! Schema of the KDL files.

use std::{fmt::Display, num::NonZeroUsize, str::FromStr, sync::Arc};

mod validator;

use miette::SourceSpan;

use crate::kdl_parser::{Diagnostic, Diagnostics, Document, SourceInfo};

#[derive(Debug, Default)]
pub struct RawDocument {
    pub json_definitions: Vec<JsonDefinition>,

    pub http_definitions: Vec<HTTPDefinition>,

    pub enum_definitions: Vec<EnumDefinition>,
}

impl RawDocument {
    /// Validates a [`RawDocument`] to make it usable for the intermediate
    /// representation.
    /// Destroys the current document in the process.
    ///
    /// # Errors
    ///
    /// Returns `Err` if after this post-processing the [`Document`] is still
    /// not valid.
    pub fn finalize(self) -> Result<Document, Diagnostics> {
        validator::validate(self).map_err(Diagnostics::from)
    }

    /// Extends this [`RawDocument`] with another one.
    ///
    /// Does not check for uniqueness of definitions.
    pub(crate) fn extend(&mut self, other: Self) {
        self.json_definitions.extend(other.json_definitions);
        self.enum_definitions.extend(other.enum_definitions);
        self.http_definitions.extend(other.http_definitions);
    }
}

#[derive(Debug)]
pub enum EnumDefinition {
    StringEnum(StringEnumDefinition),

    IntEnum(IntEnumDefinition),
}

#[derive(Debug)]
pub struct StringEnumDefinition {
    pub index: usize,

    pub source_info: Arc<SourceInfo>,

    pub span: SourceSpan,

    pub name: String,

    pub doc: String,

    pub variants: Vec<StringEnumInner>,
}

#[derive(Debug)]
pub struct StringEnumInner {
    pub index: usize,

    pub source_info: Arc<SourceInfo>,
    pub span: SourceSpan,

    pub name: String,

    pub doc: String,

    pub value: String,
}

impl TryFrom<StringEnumDefinition> for crate::intermediate::schema::StringEnum {
    type Error = Diagnostic;

    fn try_from(value: StringEnumDefinition) -> Result<Self, Self::Error> {
        use crate::intermediate::schema::StringEnumVariant;

        let mut ret = Self::new(value.name, value.index, value.doc);

        for variant in value.variants {
            let name: Arc<str> = variant.name.clone().into();
            let doc = variant.doc;
            let val = variant.value;
            if !ret.add_variant(StringEnumVariant {
                name,
                doc,
                value: val,
                index: variant.index,
            }) {
                let diag = Diagnostic::error(
                    variant.source_info,
                    variant.span,
                    format!("found duplicate str-enum variant `{}`", variant.name),
                );
                return Err(diag);
            }
        }

        Ok(ret)
    }
}

#[derive(Debug)]
pub struct IntEnumDefinition {
    pub index: usize,

    pub source_info: Arc<SourceInfo>,
    pub span: SourceSpan,

    pub name: String,

    pub start: i128,

    pub doc: String,

    pub variants: Vec<IntEnumInner>,
}

#[derive(Debug)]
pub struct IntEnumInner {
    pub index: usize,

    pub source_info: Arc<SourceInfo>,

    pub span: SourceSpan,

    pub name: String,

    pub doc: String,

    pub value: Option<i128>,
}

impl TryFrom<IntEnumDefinition> for crate::intermediate::schema::IntEnum {
    type Error = Diagnostic;

    fn try_from(value: IntEnumDefinition) -> Result<Self, Self::Error> {
        use crate::intermediate::schema::IntEnumVariant;

        let mut ret = Self::new(value.name, value.index, value.doc, value.start);

        for variant in value.variants {
            let name: Arc<str> = variant.name.clone().into();
            let value = variant.value;
            let doc = variant.doc;
            if !ret.add_variant(IntEnumVariant {
                index: variant.index,
                name,
                doc,
                value,
            }) {
                let diag = Diagnostic::error(
                    variant.source_info,
                    variant.span,
                    format!("found duplicate int-enum variant `{}`", variant.name),
                );
                return Err(diag);
            }
        }

        Ok(ret)
    }
}

#[derive(Debug)]
pub struct HTTPDefinition {
    pub name: String,

    pub fields: Vec<HTTPProperty>,
}

#[derive(Debug)]
pub struct HTTPProperty {
    pub name: String,

    pub r#type: DataType,

    pub r#encoding: Option<NumberEncoding>,

    pub key: String,

    pub doc: String,

    pub escape: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum DefinitionEncoding {
    Native,
    String,
}

impl Display for DefinitionEncoding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Native => write!(f, "native"),
            Self::String => write!(f, "str"),
        }
    }
}

impl From<DefinitionEncoding> for crate::intermediate::schema::DefinitionEncoding {
    fn from(value: DefinitionEncoding) -> Self {
        match value {
            DefinitionEncoding::Native => Self::Native,
            DefinitionEncoding::String => Self::String,
        }
    }
}

#[derive(Debug)]
pub struct JsonDefinition {
    pub index: usize,

    pub source_info: Arc<SourceInfo>,

    pub span: SourceSpan,

    pub name: String,

    pub doc: String,

    pub hash: Option<String>,

    pub fields: Vec<JsonField>,

    pub examples: Vec<JsonExample>,
}

#[derive(Debug)]
pub struct JsonExample {
    pub name: Option<String>,
    pub content: String,
    pub should_fail: bool,
    pub span: SourceSpan,
}

#[derive(Debug, Clone, Copy)]
pub enum ArraySeparator {
    /// Array separated by ','
    ///
    /// ## Example
    ///
    /// [i32] = "1,3,4,5,6"
    Comma,

    /// Array separated by '@'
    ///
    /// ## Example
    ///
    /// [i32] = "1@3@4@5@6"
    At,

    /// Array separated by '|'
    ///
    /// ## Example
    ///
    /// [i32] = "1|3|4|5|6"
    Pipe,

    /// Array separated by ':'
    ///
    /// ## Example
    ///
    /// [i32] = "1:3:4:5:6"
    Colon,
}

impl FromStr for ArraySeparator {
    type Err = &'static str;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "," => Ok(Self::Comma),
            "@" => Ok(Self::At),
            ":" => Ok(Self::Colon),
            "|" => Ok(Self::Pipe),
            _ => Err(
                "expected to find one of `,` (comma), `@` (at), `|` (pipe), or `:` (colon) as array separator",
            ),
        }
    }
}

impl Display for ArraySeparator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Comma => write!(f, ","),
            Self::At => write!(f, "@"),
            Self::Pipe => write!(f, "|"),
            Self::Colon => write!(f, ":"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub enum ArraySize {
    #[default]
    /// Array of unbounded elements.
    Dynamic,

    /// Array of exactly N elements.
    Fixed(NonZeroUsize),
}

impl Display for ArraySize {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Dynamic => write!(f, "size(n)"),
            Self::Fixed(size) => write!(f, "size({size})"),
        }
    }
}

impl From<ArraySize> for crate::intermediate::schema::ArraySize {
    fn from(value: ArraySize) -> Self {
        match value {
            ArraySize::Dynamic => Self::Dynamic,
            ArraySize::Fixed(n) => Self::Fixed(n),
        }
    }
}

#[derive(Debug, Clone)]
pub enum DataType {
    I32 {
        encoding: NumberEncoding,
    },

    U32 {
        encoding: NumberEncoding,
    },

    I64 {
        encoding: NumberEncoding,
    },

    U64 {
        encoding: NumberEncoding,
    },

    F32 {
        encoding: NumberEncoding,
    },

    // NOTE(anri, 2026-01-11): a string-encoded 64-bit float does not exist yet.
    F64,

    Bool {
        encoding: BoolEncoding,
    },

    /// Date time formatted as '2026-11-01 03:43:04'.
    Datetime,

    /// UNIX timestamp.
    DatetimeUnix,

    String,

    /// An array represented as a native array type.
    Array {
        size: ArraySize,
        inner: Arc<Self>,
    },

    /// An array typically represented as a string separated by a separator.
    StringArray {
        inner: Arc<Self>,
        separator: ArraySeparator,
        size: ArraySize,
    },

    /// Dictionary from one type to another.
    Map {
        key: Arc<Self>,
        value: Arc<Self>,
    },

    // Tuple(Vec<DataType>),
    Custom {
        name: String,
        encoding: DefinitionEncoding,
    },
}

impl Display for DataType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::I32 { encoding: _ } => write!(f, "i32"),
            Self::U32 { encoding: _ } => write!(f, "u32"),
            Self::I64 { encoding: _ } => write!(f, "i64"),
            Self::U64 { encoding: _ } => write!(f, "u64"),
            Self::F32 { encoding: _ } => write!(f, "f32"),
            Self::F64 => write!(f, "f64"),
            Self::Bool { encoding: _ } => write!(f, "bool"),
            Self::Datetime => write!(f, "datetime"),
            Self::DatetimeUnix => write!(f, "datetime-unix"),
            Self::String => write!(f, "string"),
            Self::Array { size, inner } => write!(f, "[{inner}]::{size}"),
            Self::StringArray {
                inner,
                separator,
                size,
            } => write!(f, "[{inner}{separator}]::{size}"),
            Self::Map { key, value } => write!(f, "{key} => {value}"),
            Self::Custom { name, encoding } => write!(f, "{name}::{encoding}"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum NumberEncoding {
    String,
    Int,
}

impl FromStr for NumberEncoding {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "str" | "string" => Ok(Self::String),
            "int" => Ok(Self::Int),
            _ => Err(format!("unknown encoding type `{s}`")),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum BoolEncoding {
    String,
    Int,
    Bool,
}

impl FromStr for BoolEncoding {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "str" => Ok(Self::String),
            "int" => Ok(Self::Int),
            _ => Err(format!("unknown encoding type `{s}`")),
        }
    }
}

#[derive(Debug)]
pub struct JsonField {
    pub index: usize,

    pub source_info: Arc<SourceInfo>,

    pub span: SourceSpan,

    pub name: String,

    pub r#type: DataType,

    pub key: String,

    pub doc: String,

    pub escape: bool,

    pub optional: bool,
}
