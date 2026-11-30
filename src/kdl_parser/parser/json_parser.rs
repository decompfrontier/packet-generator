use std::{borrow::Cow, collections::HashSet, str::FromStr, sync::Arc};

use kdl::{KdlNode, KdlValue};
use miette::{Severity, SourceSpan};

use crate::kdl_parser::{
    Diagnostic, Diagnostics, ParsingError, SourceInfo,
    parser::{ErrorContext, KdlDocumentUtilsExt, KdlNodeUtilsExt, type_parser::generic_parse},
    schema::{JsonDefinition, JsonExample, JsonField, NumberEncoding},
};

const TYPE_PROPERTY: &str = "type";

const HASH_CHILD: &str = "hash";
const DOC_CHILD: &str = "doc";
const KEY_CHILD: &str = "key";

const EXAMPLE_CHILD: &str = "example";
const EXAMPLE_NAME_PROPERTY: &str = "name";
const EXAMPLE_SHOULD_FAIL_PROPERTY: &str = "should-fail";

const FIELD_DEFINITION: &str = "field";

const TRANSPARENT_PROPERTY_NAME: &str = "transparent";

pub fn parse_data_definition(
    definition: &KdlNode,
    source_code: &Arc<SourceInfo>,
    index: usize,
) -> Result<JsonDefinition, ParsingError> {
    let name = definition.extract_argument_string(
        0,
        ErrorContext {
            source_info: Arc::clone(source_code),
            context: "definition".into(),
            not_found_help: Some("add a name to the definition".into()),
            wrong_type_help: Some("give it a name as a string".into()),
        },
    )?;

    let data_children = definition.children().ok_or_else(|| {
        ParsingError::from(Diagnostic {
            message: "JSON definition has no children".to_owned(),
            severity: Severity::Error,
            source_info: Arc::clone(source_code),
            span: definition.span(),
            help: Some(format!(
                "specify children `{HASH_CHILD}`, `{DOC_CHILD}` and some `{FIELD_DEFINITION}`s"
            )),
            label: None,
            related: vec![],
        })
    })?;

    let hash = data_children
        .get(HASH_CHILD)
        .map(|node| {
            node.extract_argument_string(
                0,
                ErrorContext {
                    source_info: Arc::clone(source_code),
                    context: "JSON definition `{name}`".into(),
                    not_found_help: None,
                    wrong_type_help: None,
                },
            )
        })
        .transpose()?
        .map(ToOwned::to_owned);

    let doc = data_children
        .extract_child_node(
            DOC_CHILD,
            ErrorContext {
                source_info: Arc::clone(source_code),
                context: format!("JSON definition `{name}`").into(),
                not_found_help: Some(format!("specify child `{DOC_CHILD} \"Example\"`").into()),
                wrong_type_help: None,
            },
        )?
        .extract_argument_string(
            0,
            ErrorContext {
                source_info: Arc::clone(source_code),
                context: format!("JSON definition `{name}`").into(),
                not_found_help: Some(format!("specify child `{DOC_CHILD} \"Example\"`").into()),
                wrong_type_help: None,
            },
        )?;

    let examples: Vec<JsonExample> = data_children
        .nodes()
        .iter()
        .filter(|&node| node.name().value() == EXAMPLE_CHILD)
        .map(|node| parse_example(node, source_code))
        .collect::<Result<Vec<JsonExample>, ParsingError>>()?;

    // Check that all the examples have a name if more than one example is
    // provided.
    // Moreover, check that the names do not collide.
    //
    // This is needed for the E2E tests, otherwise we don't know how to name
    // the tests.
    if examples.len() > 1 {
        let mut diagnostics = Diagnostics::new();

        let mut seen_names = HashSet::new();

        for example in &examples {
            // The example does not have a name.
            if example.name.is_none() {
                diagnostics.push(Diagnostic::error(
                    Arc::clone(source_code),
                    example.span,
                    format!(
                        "JSON definition {} has multiple examples, but this one does not have a name",
                        name
                    ),
                ).with_help(format!(
                    "name the example with `{EXAMPLE_NAME_PROPERTY}=\"some name here\"`"
                )));
            }

            // The example's name is not fresh.
            if let Some(ref name) = example.name {
                if !seen_names.insert(name) {
                    diagnostics.push(Diagnostic::error(
                    Arc::clone(source_code),
                    example.span,
                    format!("conflicting example names: an example was already defined with name `{}`", name),
                ).with_help("name the example differently"));
                }
            }
        }

        if diagnostics.has_errors() {
            return Err(ParsingError::Diagnostics { diagnostics });
        }
    }

    let fields: Vec<JsonField> = data_children
        .nodes()
        .iter()
        .filter(|&node| node.name().value() == FIELD_DEFINITION)
        .enumerate()
        .map(|(index, node)| parse_field(node, source_code, name, index))
        .collect::<Result<Vec<JsonField>, ParsingError>>()?;

    Ok(JsonDefinition {
        index,
        source_info: Arc::clone(source_code),
        span: definition.span(),
        name: name.into(),
        doc: doc.into(),
        hash,
        fields,
        examples,
    })
}

fn parse_example(
    node: &KdlNode,
    source_code: &Arc<SourceInfo>,
) -> Result<JsonExample, ParsingError> {
    let example_name: Option<String> = node
        .get(EXAMPLE_NAME_PROPERTY)
        .and_then(|v| v.as_string())
        .map(ToOwned::to_owned);

    let should_fail = node
        .get(EXAMPLE_SHOULD_FAIL_PROPERTY)
        .and_then(KdlValue::as_bool)
        .unwrap_or_default();

    let content = node
        .extract_argument_string(
            0,
            ErrorContext {
                // TODO(anri): Improve diagnostics here.
                source_info: Arc::clone(source_code),
                context: Cow::Borrowed("example definition"),
                not_found_help: None,
                wrong_type_help: None,
            },
        )?
        .to_owned();

    Ok(JsonExample {
        name: example_name,
        content,
        should_fail,
        span: node.span(),
    })
}

fn parse_field(
    node: &KdlNode,
    source_code: &Arc<SourceInfo>,
    data_name: &str,
    index: usize,
) -> Result<JsonField, ParsingError> {
    let field_node = node.extract_argument_string(
        0,
        ErrorContext {
            source_info: Arc::clone(source_code),
            context: format!("field definition in JSON {data_name}").into(),
            not_found_help: Some("add a name to the field".into()),
            wrong_type_help: None,
        },
    )?;

    let maybe_encoding = node
        .get("encoding")
        .and_then(|v| v.as_string())
        .map(NumberEncoding::from_str)
        .transpose()
        .map_err(|e| {
            ParsingError::from(Diagnostic {
                message: e,
                severity: Severity::Warning,
                source_info: Arc::clone(source_code),
                span: node.span(),
                help: None,
                label: None,
                related: vec![],
            })
        })?;

    let datatype = {
        let datatype_entry =
            node.entry(TYPE_PROPERTY).ok_or_else(|| -> ParsingError {
                    ParsingError::from(Diagnostic {
                        message: format!(
                            "property `{TYPE_PROPERTY}` not provided for JSON field definition `{data_name}::{field_node}`",
                        ),
                        severity: Severity::Error,
                        source_info: Arc::clone(source_code),
                        span: node.span(),
                        help: Some(format!("specify `{TYPE_PROPERTY}=\"...\"`.")),
                        label: None,
                        related: vec![],
                    })
        })?;

        let datatype_str = datatype_entry.value().as_string().ok_or_else(|| ParsingError::from(Diagnostic{
                message: format!(
                    "property `{TYPE_PROPERTY}`, of JSON field definition `{data_name}::{field_node}`, is not a string",
                ),
                severity: Severity::Error,
                source_info: Arc::clone(source_code),
                span: datatype_entry.span(),
                help: Some(format!("specify `{TYPE_PROPERTY}=\"...\"`.")),
                label: None,
                related: vec![],
            }))?;

        let entry_span = datatype_entry.span();
        let value_repr = datatype_entry
            .format()
            .map(|f| f.value_repr.as_str())
            .unwrap_or_default();
        let value_span = SourceSpan::from(
            (entry_span.offset() + entry_span.len() - value_repr.len())
                ..(entry_span.offset() + entry_span.len()),
        );

        generic_parse(datatype_str, maybe_encoding, source_code, value_span)
    }?;

    let children = node.extract_children(ErrorContext {
        source_info: Arc::clone(source_code),
        context: "field definition".into(),
        not_found_help: Some(format!("specify children `{KEY_CHILD}`, `{DOC_CHILD}`").into()),
        wrong_type_help: None,
    })?;

    let optional_node = children
        .get("optional")
        .map(|c| {
            c.extract_argument_bool(
                0,
                ErrorContext {
                    source_info: Arc::clone(source_code),
                    context: format!("field definition `{data_name}::{field_node}`").into(),
                    not_found_help: None,
                    wrong_type_help: None,
                },
            )
        })
        .transpose()?
        .unwrap_or(false);

    let key_node = children.extract_child_node(
        "key",
        ErrorContext {
            source_info: Arc::clone(source_code),
            context: format!("field definition `{data_name}::{field_node}`").into(),
            not_found_help: Some(
                format!(
                    "specify child `{KEY_CHILD} \"foobar\"` or `{KEY_CHILD} {TRANSPARENT_PROPERTY_NAME}=#true`"
                )
                .into(),
            ),
            wrong_type_help: None,
        },
    )?;

    let key = key_node
        // TODO(anri):
        // Generate a warning if `transparent` is used as an argument instead of
        // a property.
        // Or make such string reserved, or use another child, like `key-transparent`.
        .extract_argument_string(
            0,
            ErrorContext {
                source_info: Arc::clone(source_code),
                context: format!("field definition `{data_name}::{field_node}`").into(),
                not_found_help: None,
                wrong_type_help: None,
            },
        )
        .map(ToOwned::to_owned)?;

    let doc = children
        .extract_child_node(
            DOC_CHILD,
            ErrorContext {
                source_info: Arc::clone(source_code),
                context: format!("field definition `{data_name}::{field_node}`").into(),
                not_found_help: Some(format!("specify child `{DOC_CHILD} \"Example\"`").into()),
                wrong_type_help: None,
            },
        )?
        .extract_argument_string(
            0,
            ErrorContext {
                source_info: Arc::clone(source_code),
                context: format!("field definition `{data_name}::{field_node}`").into(),
                not_found_help: None,
                wrong_type_help: None,
            },
        )?;

    Ok(JsonField {
        index,
        source_info: Arc::clone(source_code),
        span: node.span(),
        name: field_node.to_owned(),
        r#type: datatype,
        key,
        doc: doc.to_owned(),
        escape: false,
        optional: optional_node,
    })
}
