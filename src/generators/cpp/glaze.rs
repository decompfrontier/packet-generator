use itertools::Itertools;

use crate::generators::GenerationError;

use crate::intermediate::{DefinitionRegistry, schema::*};

const TAB: &str = "    ";

// #[derive(Debug, Default)]
// pub struct GlazeAddon {
//     addons: Vec<Box<dyn Addon<For = Self>>>,
// }
//
// impl WithAddons for GlazeAddon {
//     fn add_addon<T>(&mut self, addon: T)
//     where
//         T: Addon<For = Self> + 'static,
//         Self: Sized,
//     {
//         self.addons.push(Box::new(addon));
//     }
// }
//
// impl Addon for GlazeAddon {
//     type For = CxxGenerator;
//
//     fn content(
//         &self,
//         registry: &DefinitionRegistry,
//     ) -> Option<Result<AddonOutput<'_>, GenerationError>> {
//         let generated_sources: Result<Vec<String>, GenerationError> =
// registry             .all_definitions()
//             .filter_map(|def| match registry.get(def) {
//                 Definition::Json(json) => Some(generate_json_cxx(registry,
// json)),                 _ => None,
//             })
//             .collect();
//
//         match generated_sources {
//             Ok(content) => {
//                 let inner = content.join("\n\n");
//
//                 let content = format!(
//                     "// Auto-generated Glaze definitions
// #if __has_include(<glaze/glaze.hpp>)
// #include <pkgen_glaze_helpers.hpp>
//
// {inner}
//
// #endif // __has_include(<glaze/glaze.hpp>)
//         "
//                 );
//
//                 Some(Ok(AddonOutput::InsertInCurrent {
//                     content: content.into(),
//                 }))
//             }
//             Err(e) => Some(Err(e)),
//         }
//     }
// }

const fn get_glz_array_separator(sep: ArraySeparator) -> char {
    match sep {
        ArraySeparator::Comma => ',',
        ArraySeparator::At => '@',
        ArraySeparator::Colon => ':',
        ArraySeparator::Pipe => '|',
    }
}

/// Converts a `DataType` to types recognized by C++ with Glaze.
fn get_glz_mapper(
    //parent_name: &str,
    name: &str,
    datatype: &DataType,
    _registry: &DefinitionRegistry,
) -> Result<String, GenerationError> {
    match datatype {
        DataType::I32 {
            encoding: NumberEncoding::String,
        }
        | DataType::U32 {
            encoding: NumberEncoding::String,
        }
        | DataType::F32 {
            encoding: NumberEncoding::String,
        }
        | DataType::I64 {
            encoding: NumberEncoding::String,
        } => Ok(format!("glz::quoted_num<&T::{name}>")),

        DataType::F32 {
            encoding: NumberEncoding::Number,
        } => Ok(format!("glz_write_f32(&T::{name})")),
        DataType::F64 => Ok(format!("glz_write_f64(&T::{name})")),
        DataType::Bool {
            encoding: BoolEncoding::String,
        } => Ok(format!("pkg::glaze::bool_as_string<&T::{name}>()")),
        DataType::Bool {
            encoding: BoolEncoding::Int,
        } => Ok(format!("glz::bools_as_numbers<&T::{name}>")),
        DataType::Datetime => Ok(format!("pkg::glaze::datetime<&T::{name}>()")),
        DataType::DatetimeUnix => Ok(format!("pkg::glaze::datetime_unix<&T::{name}>()")),

        DataType::Array {
            size: ArraySize::Fixed(n),
            inner_type: _,
        } => match n.get() {
            1 => Ok(format!("pkg::glaze::single_array<&T::{name}>()")),
            _ => Ok(format!("&T::{name}")),
        },

        DataType::StringArray {
            inner_type: _,
            separator,
            size: ArraySize::Dynamic,
        } => {
            let glz_sep = get_glz_array_separator(*separator);
            Ok(format!(
                "pkg::glaze::array_string<T, &T::{name}, '{glz_sep}'>"
            ))
        }

        DataType::StringArray {
            inner_type: _,
            separator: _,
            size: ArraySize::Fixed(_),
        } => {
            todo!("Fixed-length string arrays are not implemented.");
        }

        // NOTE(arves) => For custom encoding one should override the specific
        // concepts
        _ => Ok(format!("&T::{name}")),
    }
}

pub(super) const fn preamble() -> &'static str {
    "// Auto-generated Glaze definitions
#if __has_include(<glaze/glaze.hpp>)
#include <pkgen_glaze_helpers.hpp>
        "
}

pub(super) const fn postamble() -> &'static str {
    r#"#endif // __has_include(<glaze/glaze.hpp>)"#
}

pub(super) fn generate_json_cxx(
    registry: &DefinitionRegistry,
    json: &Json,
) -> Result<String, GenerationError> {
    let struct_name = super::struct_format(&json.name);

    let fields: String = json
        .fields_any_order()
        .map(|field| -> Result<String, GenerationError> {
            let field_name = super::struct_field_format(&field.name);
            let mapper = get_glz_mapper(&field_name, &field.type_, registry)?;
            let key: &str = &field.key;

            Ok(format!("{TAB}{TAB}\"{key}\", {mapper}"))
        })
        .process_results(|mut x| x.join(",\n"))?;

    let content = format!(
        "template <>
struct glz::meta<{struct_name}> {{
{TAB}using T = {struct_name};
{TAB}static constexpr auto value = object(
{fields}
{TAB});
}};"
    );

    Ok(content)
}
