//! Utilities for converting a [`Document`](super::Document) into
//! the [IR](crate::intermediate) ([`DefinitionRegistry`]).

use std::sync::Arc;

use super::schema::EnumDefinition;
use crate::{
    intermediate::{
        DefinitionRegistry, Partial,
        schema::{
            self as intermediate, BoolEncoding as IntermediateBoolEncoding,
            DataType as IntermediateDataType, Definition, Json, JsonField,
            NumberEncoding as IntermediateNumberEncoding,
        },
    },
    kdl_parser::{
        Diagnostic, Diagnostics,
        schema::{
            self, BoolEncoding, DataType as SchemaDataType, JsonDefinition as SchemaJsonDefinition,
            JsonField as SchemaJsonField, NumberEncoding as SchemaNumberEncoding,
        },
    },
};

const MAX_RECURSION_LIMIT: usize = 128;

fn convert_datatype_recursive(
    type_: &schema::DataType,
    registry: &mut DefinitionRegistry<Partial>,
    mut depth: usize,
) -> intermediate::DataType {
    // TODO(anri): make this a error recoverable.
    assert!(
        depth < MAX_RECURSION_LIMIT,
        "This DataType is huge: reached recursion limit ({MAX_RECURSION_LIMIT})."
    );

    depth += 1;

    match type_ {
        SchemaDataType::I32 { encoding } => match encoding {
            SchemaNumberEncoding::String => IntermediateDataType::I32 {
                encoding: IntermediateNumberEncoding::String,
            },
            SchemaNumberEncoding::Int => IntermediateDataType::I32 {
                encoding: IntermediateNumberEncoding::Number,
            },
        },

        SchemaDataType::U32 { encoding } => match encoding {
            SchemaNumberEncoding::String => IntermediateDataType::U32 {
                encoding: IntermediateNumberEncoding::String,
            },
            SchemaNumberEncoding::Int => IntermediateDataType::U32 {
                encoding: IntermediateNumberEncoding::Number,
            },
        },

        SchemaDataType::I64 { encoding } => match encoding {
            SchemaNumberEncoding::String => IntermediateDataType::I64 {
                encoding: IntermediateNumberEncoding::String,
            },
            SchemaNumberEncoding::Int => IntermediateDataType::I64 {
                encoding: IntermediateNumberEncoding::Number,
            },
        },

        SchemaDataType::U64 { encoding } => match encoding {
            SchemaNumberEncoding::String => IntermediateDataType::U64 {
                encoding: IntermediateNumberEncoding::String,
            },
            SchemaNumberEncoding::Int => IntermediateDataType::U64 {
                encoding: IntermediateNumberEncoding::Number,
            },
        },

        SchemaDataType::F32 { encoding } => match encoding {
            SchemaNumberEncoding::String => IntermediateDataType::F32 {
                encoding: IntermediateNumberEncoding::String,
            },
            SchemaNumberEncoding::Int => IntermediateDataType::F32 {
                encoding: IntermediateNumberEncoding::Number,
            },
        },

        SchemaDataType::F64 => IntermediateDataType::F64,

        SchemaDataType::Bool { encoding } => match encoding {
            BoolEncoding::String => IntermediateDataType::Bool {
                encoding: IntermediateBoolEncoding::String,
            },

            BoolEncoding::Int => IntermediateDataType::Bool {
                encoding: IntermediateBoolEncoding::Int,
            },

            BoolEncoding::Bool => IntermediateDataType::Bool {
                encoding: IntermediateBoolEncoding::Bool,
            },
        },

        SchemaDataType::Datetime => IntermediateDataType::Datetime,
        SchemaDataType::DatetimeUnix => IntermediateDataType::DatetimeUnix,

        SchemaDataType::String => IntermediateDataType::String,

        SchemaDataType::Array { inner, size } => IntermediateDataType::Array {
            inner_type: Arc::new(convert_datatype_recursive(inner, registry, depth)),
            size: (*size).into(),
        },

        SchemaDataType::StringArray {
            inner,
            separator,
            size,
        } => {
            use crate::kdl_parser::schema;

            let size = (*size).into();

            match separator {
                schema::ArraySeparator::Comma => intermediate::DataType::StringArray {
                    separator: intermediate::ArraySeparator::Comma,
                    inner_type: Arc::new(convert_datatype_recursive(inner, registry, depth)),
                    size,
                },

                schema::ArraySeparator::Pipe => intermediate::DataType::StringArray {
                    separator: intermediate::ArraySeparator::Pipe,
                    inner_type: Arc::new(convert_datatype_recursive(inner, registry, depth)),
                    size,
                },

                schema::ArraySeparator::At => intermediate::DataType::StringArray {
                    separator: intermediate::ArraySeparator::At,
                    inner_type: Arc::new(convert_datatype_recursive(inner, registry, depth)),
                    size,
                },

                schema::ArraySeparator::Colon => intermediate::DataType::StringArray {
                    separator: intermediate::ArraySeparator::Colon,
                    inner_type: Arc::new(convert_datatype_recursive(inner, registry, depth)),
                    size,
                },
            }
        }

        SchemaDataType::Map { key, value } => intermediate::DataType::Map {
            key: Arc::new(convert_datatype_recursive(key, registry, depth)),
            value: Arc::new(convert_datatype_recursive(value, registry, depth)),
        },

        SchemaDataType::Custom { encoding, name } => {
            if let Some(idx) = registry.find_weak(name) {
                intermediate::DataType::Definition {
                    encoding: (*encoding).into(),
                    definition: idx,
                }
            } else {
                intermediate::DataType::Unknown {
                    encoding: (*encoding).into(),
                    name: name.to_owned(),
                }
            }
        }
    }
}

fn convert_json_datatype(
    schema_field: &SchemaJsonField,
    registry: &mut DefinitionRegistry<Partial>,
) -> IntermediateDataType {
    convert_datatype_recursive(&schema_field.r#type, registry, 0)
}

pub fn add_enum_definitions(
    registry: &mut DefinitionRegistry<Partial>,
    enums: Vec<EnumDefinition>,
) -> Result<(), Diagnostics> {
    use crate::intermediate::schema::{IntEnum, StringEnum};

    let mut diagnostics = Diagnostics::new();

    for enum_ in enums {
        match enum_ {
            EnumDefinition::StringEnum(enum_def) => match StringEnum::try_from(enum_def) {
                Ok(def) => {
                    registry.insert(Definition::StringEnum(def));
                }

                Err(e) => diagnostics.push(e),
            },

            EnumDefinition::IntEnum(enum_def) => match IntEnum::try_from(enum_def) {
                Ok(def) => {
                    registry.insert(Definition::IntEnum(def));
                }

                Err(e) => diagnostics.push(e),
            },
        }
    }

    if diagnostics.is_empty() {
        Ok(())
    } else {
        Err(diagnostics)
    }
}

pub fn add_json_definitions(
    registry: &mut DefinitionRegistry<Partial>,
    structs: Vec<SchemaJsonDefinition>,
) -> Result<(), Diagnostics> {
    let mut diagnostics = Diagnostics::new();

    for struct_ in structs {
        let mut struct_def = Json::new(
            struct_.name,
            struct_.index,
            struct_.doc,
            struct_.source_info,
            struct_.span,
        );

        for field in struct_.fields {
            let field_name = field.name.clone();
            let field_source = Arc::clone(&field.source_info);
            let field_span = field.span;

            let res = struct_def.add_field(JsonField {
                index: field.index,
                name: field.name.clone().into(),
                key: field.key.clone(),
                type_: convert_json_datatype(&field, registry),
                optional: field.optional,
                doc: field.doc,
                span: field.span,
            });

            if !res {
                diagnostics.push(Diagnostic {
                    message: format!(
                        "JSON definition {} has multiple fields named {}",
                        struct_def.name, field_name
                    ),
                    severity: miette::Severity::Error,
                    source_info: field_source,
                    span: field_span,
                    help: None,
                    label: None,
                    related: vec![],
                });
            }
        }

        let example_count = struct_.examples.len();

        for example in struct_.examples {
            if example_count > 1 && example.name.is_none() {
                let mut diag = Diagnostic::error(
                    Arc::clone(&struct_def.source),
                    example.span,
                    format!(
                        "JSON definition {} has multiple examples, but this one is not named",
                        struct_def.name
                    ),
                );

                diag.help = Some(String::from("name the example"));

                diagnostics.push(diag);
            } else {
                struct_def.add_example(intermediate::JsonExample {
                    name: example.name,
                    content: example.content,
                    should_fail: example.should_fail,
                });
            }
        }

        registry.insert(Definition::Json(struct_def));
    }

    if diagnostics.is_empty() {
        Ok(())
    } else {
        Err(diagnostics)
    }
}
