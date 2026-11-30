use std::{collections::HashMap, sync::Arc};

use stringcase::Caser;

use crate::intermediate::{
    DefinitionRegistry,
    schema::{ArraySize, DataType, Definition, DefinitionEncoding, DefinitionRef, IntEnum},
};

const TARGET_POINTER_ALIGNMENT: usize = 8;

// TODO(anri): If needed we could implement actual target ABI layouting.

pub struct Symbol {
    raw: Arc<str>,
    type_name: Arc<str>,
    fqn: Arc<str>,
    alignment: usize,
}

impl Symbol {
    pub fn fqn(&self) -> &str {
        &self.fqn
    }

    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    pub const fn alignment(&self) -> usize {
        self.alignment
    }
}

pub fn struct_format(string: &str) -> String {
    string.to_pascal_case()
}

pub fn enum_format(string: &str) -> String {
    string.to_pascal_case()
}

pub fn enum_variant_format(string: &str) -> String {
    string.to_pascal_case()
}

pub fn struct_field_format(string: &str) -> String {
    string.to_snake_case()
}

pub struct SymbolTable {
    // namespace: Option<&'a String>,
    types: HashMap<DefinitionRef, Symbol>,
    fields: HashMap<(DefinitionRef, usize), Arc<str>>,
}

impl SymbolTable {
    pub fn new(
        registry: &DefinitionRegistry,
        sorted_defs: &[DefinitionRef],
        namespace: Option<&str>,
    ) -> Self {
        let mut table = Self {
            types: HashMap::with_capacity(registry.definition_count()),
            fields: HashMap::with_capacity(registry.definition_count()),
        };

        for &def in sorted_defs {
            match registry.get(def) {
                Definition::Json(json) => {
                    let raw: Arc<str> = Arc::from(struct_format(&json.name));
                    let fqn = if let Some(ns) = namespace {
                        Arc::from(format!("{ns}::{raw}"))
                    } else {
                        Arc::clone(&raw)
                    };

                    let mut alignment = 1;

                    for field in json.fields_any_order() {
                        alignment = table.alignment_of(&field.type_).max(alignment);

                        table.fields.insert(
                            (def, field.index),
                            Arc::from(struct_field_format(&field.name)),
                        );
                    }

                    table.types.insert(
                        def,
                        Symbol {
                            raw: Arc::clone(&raw),
                            type_name: raw,
                            fqn,
                            alignment,
                        },
                    );
                }

                Definition::IntEnum(int_enum) => {
                    let alignment = int_enum_alignment(int_enum);
                    let raw: Arc<str> = Arc::from(enum_format(&int_enum.name));
                    let fqn = if let Some(ns) = namespace {
                        Arc::from(format!("{ns}::{raw}"))
                    } else {
                        Arc::clone(&raw)
                    };

                    table.types.insert(
                        def,
                        Symbol {
                            raw: Arc::clone(&raw),
                            type_name: raw,
                            fqn,
                            alignment,
                        },
                    );

                    for field in int_enum.sorted_variants() {
                        table.fields.insert(
                            (def, field.index),
                            Arc::from(enum_variant_format(&field.name)),
                        );
                    }
                }

                Definition::StringEnum(string_enum) => {
                    let raw: Arc<str> = enum_format(&string_enum.name).into();
                    let fqn = if let Some(ns) = namespace {
                        Arc::from(format!("{ns}::{raw}"))
                    } else {
                        Arc::clone(&raw)
                    };

                    table.types.insert(
                        def,
                        Symbol {
                            raw: Arc::clone(&raw),
                            type_name: format!("{raw}::Type").into(),
                            fqn,
                            alignment: TARGET_POINTER_ALIGNMENT,
                        },
                    );

                    for field in string_enum.sorted_variants() {
                        table.fields.insert(
                            (def, field.index),
                            Arc::from(enum_variant_format(&field.name)),
                        );
                    }
                }
            }
        }

        table
    }

    pub fn query(&self, def: DefinitionRef) -> Option<&Symbol> {
        self.types.get(&def)
    }

    pub fn query_field(&self, def: DefinitionRef, index: usize) -> Option<&str> {
        self.fields.get(&(def, index)).map(AsRef::as_ref)
    }

    pub fn alignment_of(&self, datatype: &DataType) -> usize {
        match datatype {
            DataType::Bool { .. } => 1,

            DataType::I32 { .. } | DataType::U32 { .. } | DataType::F32 { .. } => 4,

            DataType::I64 { .. }
            | DataType::U64 { .. }
            | DataType::F64
            | DataType::Datetime
            | DataType::DatetimeUnix => 8,

            DataType::String
            | DataType::Map { .. }
            | DataType::Array {
                size: ArraySize::Dynamic,
                ..
            }
            | DataType::StringArray {
                size: ArraySize::Dynamic,
                ..
            } => TARGET_POINTER_ALIGNMENT,

            DataType::Array {
                inner_type,
                size: ArraySize::Fixed(_),
            } => self.alignment_of(inner_type),

            DataType::StringArray {
                size: ArraySize::Fixed(_),
                ..
            } => unimplemented!("fixed-size string arrays are not implemented"),

            DataType::Definition {
                definition,
                encoding: DefinitionEncoding::Native,
            } => {
                let Some(sym) = self.types.get(definition) else {
                    unreachable!("dependencies must be in topological order");
                };

                sym.alignment()
            }

            DataType::Definition {
                encoding: DefinitionEncoding::String,
                ..
            } => unimplemented!("string-encoded definitions are not implemented"),

            DataType::Unknown { .. } => {
                unreachable!("a complete registry must not have unknown definitions!")
            }
        }
    }
}

fn int_enum_alignment(int_enum: &IntEnum) -> usize {
    let mut next = int_enum.start;
    let mut min = int_enum.start;
    let mut max = int_enum.start;

    for variant in int_enum.sorted_variants() {
        let value = variant.value.unwrap_or(next);
        min = min.min(value);
        max = max.max(value);
        next = value.saturating_add(1);
    }

    if (i32::try_from(min).is_ok() && i32::try_from(max).is_ok())
        || (u32::try_from(min).is_ok() && u32::try_from(max).is_ok())
    {
        4
    } else if (i64::try_from(min).is_ok() && i64::try_from(max).is_ok())
        || (u64::try_from(min).is_ok() && u64::try_from(max).is_ok())
    {
        8
    } else {
        // 128 bits
        // TODO(anri): C++ doesn't easily support enums with `i128` as backing.
        16
    }
}
