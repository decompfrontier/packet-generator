use std::borrow::Cow;
use std::fmt::Write;
use std::path::PathBuf;

mod glaze;
mod gtest;
mod symbols;

use atomicow::CowArc;
use const_format::formatcp;
use itertools::Itertools;

#[cfg(feature = "parallel")]
use rayon::slice::ParallelSliceMut;

use crate::generators::{GeneratedSource, GenerationError, Generator};
use symbols::SymbolTable;

use crate::intermediate::{DefinitionRegistry, schema::*};

/// The JSON library to use for serialization and deserialization.
#[derive(Debug, Clone, Copy)]
pub enum JSONLibrary {
    Glaze,
    // Simdjson
}

/// Specifies if the C++ generator must generate one header with all definitions
/// or multiple different headers.
#[derive(Debug, Clone, Copy)]
pub enum FileMode {
    /// Generates a single header.
    SingleHeader,

    /// Generates multiple headers.
    MultipleHeaders,
}

/// The testing library to use for generating end-to-end roundtrip tests.
#[derive(Debug, Clone, Copy)]
pub enum TestingLibrary {
    GoogleTest,
    // Catch
}

#[derive(Debug, Clone, Copy, Default)]
pub enum FieldOrder {
    #[default]
    Source,

    Aligned,
}

/// The target platform layout to use.
///
/// Currently used for [`FieldOrder::Aligned`], but may be used for other stuff.
#[derive(Debug, Clone, Copy)]
pub struct TargetLayout {
    pub pointer_size: usize,
}

impl TargetLayout {
    pub const SYSV_X32: Self = Self { pointer_size: 4 };
    pub const SYSV_X64: Self = Self { pointer_size: 8 };

    pub const WIN_X32: Self = Self { pointer_size: 4 };
    pub const WIN_X64: Self = Self { pointer_size: 8 };

    pub const ANDROID_X32: Self = Self { pointer_size: 4 };
    pub const ANDROID_X64: Self = Self { pointer_size: 8 };

    pub const ARMHF: Self = Self { pointer_size: 4 };
    pub const AARCH64: Self = Self { pointer_size: 8 };
}

impl Default for TargetLayout {
    /// Returns the default platform used when compiling `packet-generator`.
    fn default() -> Self {
        #[cfg(all(windows, target_arch = "x86"))]
        {
            Self::WIN_X32
        }

        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            Self::WIN_X64
        }

        #[cfg(all(target_os = "android", target_arch = "x86"))]
        {
            Self::ANDROID_X32
        }

        #[cfg(all(target_os = "android", target_arch = "x86_64"))]
        {
            Self::ANDROID_X64
        }

        #[cfg(all(target_arch = "arm", target_os = "android"))]
        {
            Self::ARMHF
        }

        #[cfg(all(
            target_arch = "aarch64",
            any(target_os = "ios", target_os = "android", target_os = "macos")
        ))]
        {
            Self::AARCH64
        }

        #[cfg(all(unix, target_arch = "x86"))]
        {
            Self::SYSV_X32
        }

        #[cfg(all(unix, target_arch = "x86_64"))]
        {
            Self::SYSV_X64
        }
    }
}

const AUTOGENERATION_NOTICE: &str = "
// This file is auto-generated from a KDL specification by `packet-generator`.
// Please do not modify this, but instead change the original definitions.";

const HEADER: &str = formatcp!(
    r#"
#pragma once

#include <pkgen_helpers.hpp>

{AUTOGENERATION_NOTICE}

"#
);

const TAB: &str = "    ";

fn split_documentation(doc: &str, indent_level: usize) -> String {
    super::utils::split_documentation(doc, TAB, "///", indent_level)
}

#[derive(Debug)]
pub struct CxxGenerator {
    json_library: JSONLibrary,
    testing_library: Option<TestingLibrary>,
    namespace: Option<String>,
    field_order: FieldOrder,
    layout: TargetLayout,
    file_mode: FileMode,
    _private: (),
}

impl Default for CxxGenerator {
    fn default() -> Self {
        Self::new(JSONLibrary::Glaze, None)
    }
}

impl CxxGenerator {
    #[must_use]
    pub fn new(json_library: JSONLibrary, testing_library: Option<TestingLibrary>) -> Self {
        Self {
            json_library,
            testing_library,
            namespace: None,
            field_order: FieldOrder::Source,
            layout: TargetLayout::default(),
            file_mode: FileMode::MultipleHeaders,
            _private: (),
        }
    }

    #[must_use]
    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = Some(namespace.into());
        self
    }

    #[must_use]
    pub const fn with_field_order(mut self, order: FieldOrder) -> Self {
        self.field_order = order;
        self
    }

    #[must_use]
    pub const fn with_layout(mut self, layout: TargetLayout) -> Self {
        self.layout = layout;
        self
    }

    #[must_use]
    pub const fn with_file_mode(mut self, file_mode: FileMode) -> Self {
        self.file_mode = file_mode;
        self
    }

    fn append_namespaced(&self, content: &mut String, string: &str) {
        if let Some(ref namespace_name) = self.namespace {
            let _ignored = writeln!(content, "namespace {namespace_name} {{");
        }

        content.push_str(string);

        if let Some(ref namespace_name) = self.namespace {
            let _ignored = writeln!(content, "}} // {namespace_name}");
        }
    }
}

#[derive(Debug, Clone)]
struct DefinitionOutput {
    body: String,
    extra: Option<String>,
}

fn generate_definition(
    generator: &CxxGenerator,
    registry: &DefinitionRegistry,
    symbols: &SymbolTable,
    definition: DefinitionRef,
) -> Result<DefinitionOutput, GenerationError> {
    let def = registry.get(definition);

    let body = match def {
        Definition::Json(json) => {
            generate_json_cxx(registry, symbols, json, definition, generator.field_order)?
        }

        Definition::IntEnum(int_enum) => generate_int_enum_cxx(symbols, int_enum, definition)?,

        Definition::StringEnum(str_enum) => generate_str_enum_cxx(symbols, str_enum, definition)?,
    };

    let extra = match (generator.json_library, def) {
        (JSONLibrary::Glaze, Definition::Json(json)) => Some(glaze::generate_json_cxx(
            registry, definition, json, symbols,
        )?),
        (_, _) => None,
    };

    Ok(DefinitionOutput { body, extra })
}

fn generate_forward_declarations<'a>(
    registry: &'a DefinitionRegistry,
    sorted_definitions: impl Iterator<Item = &'a DefinitionRef>,
    symbols: &SymbolTable,
) -> impl Iterator<Item = String> {
    sorted_definitions.filter_map(|&def| match registry.get(def) {
        Definition::Json(_) => {
            let name = symbols.query(def);

            Some(format!("struct {};", name.raw()))
        }

        Definition::IntEnum(_) => {
            let name = symbols.query(def);

            Some(format!("enum class {};", name.raw()))
        }

        Definition::StringEnum(_) => None,
    })
}

fn generate_tests<'a>(
    generator: &CxxGenerator,
    registry: &'a DefinitionRegistry,
    symbols: &SymbolTable,
    sorted_definitions: impl Iterator<Item = &'a DefinitionRef>,
    initial_filename: &str,
) -> Result<Vec<GeneratedSource>, GenerationError> {
    match (generator.json_library, generator.testing_library) {
        (JSONLibrary::Glaze, Some(TestingLibrary::GoogleTest)) => match generator.file_mode {
            FileMode::SingleHeader => generate_single_header_tests(
                registry,
                symbols,
                sorted_definitions,
                initial_filename,
            ),

            FileMode::MultipleHeaders => generate_multiple_header_tests(
                registry,
                symbols,
                sorted_definitions,
                initial_filename,
            ),
        },

        (JSONLibrary::Glaze, None) => Ok(vec![]),
    }
}

fn generate_single_header_tests<'a>(
    registry: &'a DefinitionRegistry,
    symbols: &SymbolTable,
    sorted_definitions: impl Iterator<Item = &'a DefinitionRef>,
    initial_filename: &str,
) -> Result<Vec<GeneratedSource>, GenerationError> {
    let Some(content) = gtest::generate_glaze_test_file(
        registry,
        sorted_definitions,
        symbols,
        &[format!("{initial_filename}.hpp")],
    )?
    else {
        return Ok(vec![]);
    };

    Ok(vec![GeneratedSource {
        filename: PathBuf::from(format!("{initial_filename}_test.cpp")),
        content,
    }])
}

fn generate_multiple_header_tests<'a>(
    registry: &'a DefinitionRegistry,
    symbols: &SymbolTable,
    sorted_definitions: impl Iterator<Item = &'a DefinitionRef>,
    initial_filename: &str,
) -> Result<Vec<GeneratedSource>, GenerationError> {
    let mut sources = Vec::new();

    for &definition in sorted_definitions {
        let symbol = symbols.query(definition);

        let Some(content) = gtest::generate_glaze_test_file(
            registry,
            std::iter::once(&definition),
            symbols,
            &[symbol.header_filename()],
        )?
        else {
            continue;
        };

        sources.push(GeneratedSource {
            filename: PathBuf::from_iter([
                initial_filename.to_owned(),
                format!("{}_test.cpp", symbol.raw()),
            ]),
            content,
        });
    }

    Ok(sources)
}

fn generate_single_header_file(
    generator: &CxxGenerator,
    registry: &DefinitionRegistry,
    symbols: &SymbolTable,
    sorted_definitions: &[DefinitionRef],
    initial_filename: &str,
) -> Result<Vec<GeneratedSource>, GenerationError> {
    let mut content = String::from(HEADER);

    let outputs = sorted_definitions
        .iter()
        .map(|&definition| generate_definition(generator, registry, symbols, definition))
        .collect::<Result<Vec<_>, _>>()?;

    let declarations =
        generate_forward_declarations(registry, sorted_definitions.iter(), symbols).join("\n\n");

    let body = outputs
        .iter()
        .map(|output| output.body.as_str())
        .join("\n\n\n");

    generator.append_namespaced(&mut content, &format!("{declarations}\n\n{body}"));
    content.push_str("\n\n");

    match generator.json_library {
        JSONLibrary::Glaze => glaze::append_metadata_section(
            &mut content,
            outputs.iter().filter_map(|output| output.extra.as_deref()),
        ),
    }

    let sources = vec![GeneratedSource {
        filename: PathBuf::from(format!("{}.hpp", initial_filename)),
        content,
    }];

    Ok(sources)
}

fn generate_multiple_header_files(
    generator: &CxxGenerator,
    registry: &DefinitionRegistry,
    symbols: &SymbolTable,
    sorted_definitions: &[DefinitionRef],
    initial_filename: &str,
) -> Result<Vec<GeneratedSource>, GenerationError> {
    sorted_definitions
        .iter()
        .map(|&definition| -> Result<GeneratedSource, _> {
            let output = generate_definition(generator, registry, symbols, definition)?;
            let symbol = symbols.query(definition);

            let mut content = String::from(HEADER);

            for header in registry
                .dependencies_of(definition)
                .map(|dependency| symbols.query(dependency).header_filename())
                .sorted()
            {
                let _ignored = writeln!(content, "#include \"{header}\"");
            }

            generator.append_namespaced(&mut content, &output.body);
            content.push_str("\n\n");

            match generator.json_library {
                JSONLibrary::Glaze => {
                    glaze::append_metadata_section(
                        &mut content,
                        output.extra.iter().map(std::convert::AsRef::as_ref),
                    );
                }
            }

            Ok(GeneratedSource {
                filename: PathBuf::from_iter([
                    String::from(initial_filename),
                    symbol.header_filename(),
                ]),
                content,
            })
        })
        .collect()
}

impl Generator for CxxGenerator {
    fn generate(
        &self,
        registry: &DefinitionRegistry,
        initial_filename: &str,
    ) -> Result<Vec<GeneratedSource>, GenerationError> {
        let sorted_definitions = registry
            .sorted_definitions()
            .map_err(|x| GenerationError::CycleFound(x.0))?;

        let symbols = symbols::SymbolTable::new(
            registry,
            &sorted_definitions,
            self.namespace.as_deref(),
            self.layout,
        );

        let mut sources = match self.file_mode {
            FileMode::SingleHeader => generate_single_header_file(
                self,
                registry,
                &symbols,
                &sorted_definitions,
                initial_filename,
            ),

            FileMode::MultipleHeaders => generate_multiple_header_files(
                self,
                registry,
                &symbols,
                &sorted_definitions,
                initial_filename,
            ),
        }?;

        // Include tests.
        sources.extend(generate_tests(
            self,
            registry,
            &symbols,
            sorted_definitions.iter(),
            initial_filename,
        )?);

        Ok(sources)
    }

    fn json_name<'a>(&'a self, definition: &'a Json) -> CowArc<'a, str> {
        CowArc::Owned(symbols::struct_format(&definition.name).into())
    }

    fn json_field_name<'a>(&'a self, definition: &'a JsonField) -> CowArc<'a, str> {
        CowArc::Owned(symbols::struct_field_format(&definition.name).into())
    }

    fn int_enum_name<'a>(&'a self, definition: &'a IntEnum) -> CowArc<'a, str> {
        CowArc::Owned(symbols::enum_format(&definition.name).into())
    }

    fn int_enum_variant_name<'a>(&'a self, definition: &'a IntEnumVariant) -> CowArc<'a, str> {
        CowArc::Owned(symbols::enum_variant_format(&definition.name).into())
    }

    fn string_enum_name<'a>(&'a self, definition: &'a StringEnum) -> CowArc<'a, str> {
        CowArc::Owned(symbols::enum_format(&definition.name).into())
    }

    fn string_enum_variant_name<'a>(
        &'a self,
        definition: &'a StringEnumVariant,
    ) -> CowArc<'a, str> {
        CowArc::Owned(symbols::enum_variant_format(&definition.name).into())
    }
}

/// Converts a `DataType` to types recognized by C++.
fn convert_datatype<'a>(
    datatype: &DataType,
    registry: &DefinitionRegistry,
    symbols: &'a SymbolTable,
) -> Result<Cow<'a, str>, GenerationError> {
    match datatype {
        DataType::I32 { .. } => Ok(Cow::Borrowed("int32_t")),

        DataType::U32 { .. } => Ok(Cow::Borrowed("uint32_t")),

        DataType::I64 { .. } => Ok(Cow::Borrowed("int64_t")),

        DataType::U64 { .. } => Ok(Cow::Borrowed("uint64_t")),

        // Custom `float`/`double` to support C++20 floating point.
        DataType::F32 { .. } => Ok(Cow::Borrowed("pkg::float32")),
        // DataType::F64 => Ok(Cow::Borrowed("pkg::float64")),
        DataType::F64 => todo!("We don't know if f64 is 80-bit or not."),

        DataType::Bool { .. } => Ok(Cow::Borrowed("bool")),

        DataType::String => Ok(Cow::Borrowed("std::string")),

        DataType::Datetime | DataType::DatetimeUnix => Ok(Cow::Borrowed("pkg::chrono_time")),

        DataType::Map { key, value } => {
            let key = convert_datatype(key, registry, symbols)?;
            let value = convert_datatype(value, registry, symbols)?;

            Ok(Cow::Owned(format!("std::unordered_map<{key}, {value}>")))
        }

        DataType::Array {
            inner_type,
            size: ArraySize::Dynamic,
        } => {
            let inner = convert_datatype(inner_type, registry, symbols)?;

            Ok(Cow::Owned(format!("std::vector<{inner}>")))
        }

        DataType::Array {
            inner_type,
            size: ArraySize::Fixed(size),
        } => {
            let inner = convert_datatype(inner_type, registry, symbols)?;

            match size.get() {
                1 => Ok(inner),
                n => Ok(Cow::Owned(format!("std::array<{inner}, {n}>"))),
            }
        }

        DataType::StringArray {
            inner_type,
            separator: _,
            size: ArraySize::Dynamic,
        } => {
            let inner = convert_datatype(inner_type, registry, symbols)?;

            Ok(Cow::Owned(format!("pkg::string_list<{inner}>")))
        }

        DataType::StringArray {
            inner_type: _,
            separator: _,
            size: ArraySize::Fixed(_),
        } => {
            // TODO(Arves): Implement this.
            todo!("Fixed array size for string arrays are not implemented yet.");
        }

        DataType::Definition {
            definition: weak,
            encoding: DefinitionEncoding::Native,
        } => {
            let sym = symbols.query(*weak);

            Ok(sym.type_name().into())
        }

        DataType::Definition {
            definition: _,
            encoding: DefinitionEncoding::String,
        } => {
            // TODO(anri): Handle JSON string encoding
            todo!("String-encoded JSONs are not implemented yet.");
        }

        DataType::Unknown { name: other, .. } => match registry.find(other) {
            Some((_definition, idx)) => {
                let sym = symbols.query(idx);

                Ok(sym.type_name().into())
            }

            None => Err(GenerationError::TypeNotFound {
                name: other.clone(),
                queried_from: datatype.clone(),
            }),
        },
    }
}

fn generate_json_cxx(
    registry: &DefinitionRegistry,
    symbols: &SymbolTable,
    json: &Json,
    def: DefinitionRef,
    field_order: FieldOrder,
) -> Result<String, GenerationError> {
    let mut fields: Vec<_> = json.fields_any_order().collect();

    if matches!(field_order, FieldOrder::Aligned) {
        #[cfg(feature = "parallel")]
        fields.par_sort_unstable_by(|a, b| {
            symbols
                .alignment_of(&b.type_)
                .cmp(&symbols.alignment_of(&a.type_))
                .then_with(|| a.index.cmp(&b.index))
        });

        #[cfg(not(feature = "parallel"))]
        fields.sort_unstable_by(|a, b| {
            symbols
                .alignment_of(&b.type_)
                .cmp(&symbols.alignment_of(&a.type_))
                .then_with(|| a.index.cmp(&b.index))
        });
    }

    let fields: String = fields
        .into_iter()
        .map(|field| -> Result<String, GenerationError> {
            let mut datatype = convert_datatype(&field.type_, registry, symbols)?;

            if field.optional {
                datatype = Cow::Owned(format!("std::optional<{datatype}>"));
            }

            let name = symbols.query_field(def, field.index);

            let doc = split_documentation(&field.doc, 0);

            Ok(format!(
                "
{TAB}{doc}
{TAB}{datatype} {name};"
            ))
        })
        .process_results(|mut x| x.join("\n"))?;

    let struct_name = symbols.query(def);

    let struct_name = struct_name.raw();

    let struct_doc = split_documentation(&json.doc, 0);

    let content = format!(
        "
{struct_doc}
struct {struct_name} {{
{fields}
}};"
    );

    Ok(content)
}

fn generate_int_enum_cxx(
    symbols: &SymbolTable,
    int_enum: &IntEnum,
    def: DefinitionRef,
) -> Result<String, GenerationError> {
    let start = int_enum.start;

    let enum_sym = symbols.query(def);

    let enum_name = enum_sym.raw();

    let mut variants_iter = int_enum.sorted_variants();

    let first_variant = variants_iter
        .next()
        .map(|variant| {
            let name = symbols.query_field(def, variant.index);

            let start = variant.value.unwrap_or(start);
            let doc = split_documentation(&variant.doc, 1);

            format!("\n{doc}\n{TAB}{name} = {start},")
        })
        .unwrap_or_default();

    let variants_str = variants_iter
        .map(|variant| {
            let name = symbols.query_field(def, variant.index);

            let maybe_val = variant.value.map(|v| format!(" = {v}")).unwrap_or_default();
            let doc = split_documentation(&variant.doc, 1);

            format!("\n{doc}\n{TAB}{name}{maybe_val}")
        })
        .join(",\n");

    let doc = split_documentation(&int_enum.doc, 0);

    let content = format!(
        "{doc}
enum class {enum_name} {{
{first_variant}
{variants_str}
}};",
    );

    Ok(content)
}

fn generate_str_enum_cxx(
    symbols: &SymbolTable,
    str_enum: &StringEnum,
    def: DefinitionRef,
) -> Result<String, GenerationError> {
    let sym = symbols.query(def);

    let name = sym.raw();

    let variants = str_enum
        .sorted_variants()
        .map(|variant| {
            let name = symbols.query_field(def, variant.index);

            let doc = split_documentation(&variant.doc, 1);
            let val = &variant.value;
            format!("\n{doc}\n{TAB}constexpr const auto {name} = \"{val}\";")
        })
        .join("\n");

    let doc = split_documentation(&str_enum.doc, 0);

    let content = format!(
        "{doc}
namespace {name} {{
{TAB}using Type = std::string;
{variants}
}};",
    );

    Ok(content)
}

#[cfg(test)]
mod tests {
    use super::symbols::*;
    use super::*;
    use crate::kdl_parser::SourceInfo;

    use std::sync::{Arc, LazyLock};

    struct SyntheticData {
        json: Json,
        int_enum: IntEnum,
        str_enum: StringEnum,
    }

    fn build_synthetic_definitions() -> SyntheticData {
        let source = Arc::new(SourceInfo::new(String::new(), String::new()));

        let arced_name: Arc<str> = TEST_NAME.into();

        let mut json = Json::new(
            TEST_NAME.to_owned(),
            0,
            String::new(),
            source,
            (0, 0).into(),
        );

        assert!(json.add_field(JsonField {
            index: 0,
            name: Arc::clone(&arced_name),
            key: String::new(),
            type_: DataType::String,
            optional: false,
            doc: String::new(),
            span: (0, 0).into(),
        }));

        let mut int_enum = IntEnum::new(TEST_NAME.to_owned(), 0, String::new(), 0);

        int_enum.add_variant(IntEnumVariant {
            index: 0,
            name: Arc::clone(&arced_name),
            doc: String::new(),
            value: None,
        });

        let mut str_enum = StringEnum::new(TEST_NAME.to_owned(), 0, String::new());

        str_enum.add_variant(StringEnumVariant {
            index: 0,
            name: arced_name,
            doc: String::new(),
            value: String::new(),
        });

        SyntheticData {
            json,
            int_enum,
            str_enum,
        }
    }

    const TEST_NAME: &str = "any-random_namedSequence-Of_characters";
    static TEST_GENERATOR: LazyLock<CxxGenerator> =
        LazyLock::new(|| CxxGenerator::new(JSONLibrary::Glaze, None));

    static TEST_DATA: LazyLock<SyntheticData> = LazyLock::new(build_synthetic_definitions);

    #[test]
    fn can_format_structs() {
        let expected = "AnyRandomNamedSequenceOfCharacters";
        assert_eq!(struct_format(TEST_NAME), expected);

        assert_eq!(TEST_GENERATOR.json_name(&TEST_DATA.json).as_ref(), expected);
    }

    #[test]
    fn can_format_struct_fields() {
        let expected = "any_random_named_sequence_of_characters";
        assert_eq!(struct_field_format(TEST_NAME), expected);

        assert_eq!(
            TEST_GENERATOR
                .json_field_name(TEST_DATA.json.find_field_by_name(TEST_NAME).unwrap())
                .as_ref(),
            expected
        );
    }

    #[test]
    fn can_format_enums() {
        let expected = "AnyRandomNamedSequenceOfCharacters";
        assert_eq!(enum_format(TEST_NAME), expected);

        assert_eq!(
            TEST_GENERATOR.int_enum_name(&TEST_DATA.int_enum).as_ref(),
            expected
        );

        assert_eq!(
            TEST_GENERATOR
                .string_enum_name(&TEST_DATA.str_enum)
                .as_ref(),
            expected
        );
    }

    #[test]
    fn can_format_enum_variants() {
        let expected = "AnyRandomNamedSequenceOfCharacters";
        assert_eq!(enum_variant_format(TEST_NAME), expected);

        assert_eq!(
            TEST_GENERATOR
                .int_enum_variant_name(TEST_DATA.int_enum.find_variant_by_name(TEST_NAME).unwrap())
                .as_ref(),
            expected
        );

        assert_eq!(
            TEST_GENERATOR
                .string_enum_variant_name(
                    TEST_DATA.str_enum.find_variant_by_name(TEST_NAME).unwrap()
                )
                .as_ref(),
            expected
        );
    }

    #[test]
    fn can_split_documentation() {
        const DOC: &str = r#"# Foo

Bar.
    Baz."#;

        assert_eq!(
            split_documentation(DOC, 0),
            r#"/// # Foo
///
/// Bar.
///     Baz."#
        );

        assert_eq!(
            split_documentation(DOC, 2),
            r#"        /// # Foo
        ///
        /// Bar.
        ///     Baz."#
        );
    }
}
