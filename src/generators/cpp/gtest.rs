use stringcase::Caser;

use std::fmt::Write;

use crate::{
    generators::{GenerationError, cpp::SymbolTable},
    intermediate::{
        DefinitionRegistry,
        schema::{Definition, DefinitionRef},
    },
};

use super::AUTOGENERATION_NOTICE;

pub(super) fn generate_glaze_test_file<'a>(
    registry: &'a DefinitionRegistry,
    sorted_definitions: impl Iterator<Item = &'a DefinitionRef>,
    symbol_table: &SymbolTable,
    headers: &[String],
) -> Result<Option<String>, GenerationError> {
    let mut tests = String::new();

    for &definition in sorted_definitions {
        let Definition::Json(json) = registry.get(definition) else {
            continue;
        };

        let struct_sym = symbol_table.query(definition);

        let json_struct_fqn = struct_sym.fqn();

        for example in json.examples_iter() {
            let json_test_name = json.name.to_snake_case();
            let example_name = if let Some(ref name) = example.name {
                format!("_{}", name.to_snake_case())
            } else {
                String::new()
            };
            let example_content = &example.content;

            // TODO(anri): Inside of here I'm using `->dump()`, which allows
            // me to compare strings and not the actual values of the JSONs.
            //
            // Unfortunately, `f64` comparison is broken for some reason.
            let _ignore_error = writeln!(
                tests,
                r#"
    TEST(packetgen, roundtrip_{json_test_name}{example_name}) {{
        constexpr auto input = R"json({example_content})json";

        auto parsed = glz::read_json<{json_struct_fqn}>(input);

        ASSERT_TRUE(parsed.has_value())
            << glz::format_error(parsed.error(), input);

        std::string output;
        const auto write_ec = glz::write_json(parsed.value(), output);
        ASSERT_EQ(write_ec.ec, glz::error_code::none);

        const auto expected = glz::read_json<glz::generic_sorted_u64>(input)->dump();
        const auto actual = glz::read_json<glz::generic_sorted_u64>(output)->dump();
        ASSERT_TRUE(expected.has_value());
        ASSERT_TRUE(actual.has_value());
        ASSERT_TRUE(actual.value() == expected.value());
    }}
"#
            );
        }
    }

    if tests.is_empty() {
        return Ok(None);
    }

    let mut content = format!(
        r#"
{AUTOGENERATION_NOTICE}

#include <gtest/gtest.h>
#include <string>
#include <pkgen_helpers.hpp>
#include <pkgen_glaze_helpers.hpp>

"#
    );

    for header in headers {
        let _ignored = writeln!(content, "#include \"{header}\"");
    }

    content.push_str("namespace {\n");
    content.push_str(&tests);
    content.push_str("} // namespace");

    Ok(Some(content))
}
