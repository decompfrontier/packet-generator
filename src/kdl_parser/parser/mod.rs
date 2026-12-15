use std::{borrow::Cow, sync::Arc};

use kdl::{KdlDocument, KdlNode};
use miette::Severity;

use crate::kdl_parser::{
    Diagnostic, ParsingError, SourceInfo,
    schema::{EnumDefinition, RawDocument},
};

pub mod enum_parser;
pub mod json_parser;
mod parse;
pub mod type_parser;

/// Used when including other files.
const IMPORT_NODE_NAME: &str = "import";

const JSON_DEFINITION_NAME: &str = "json";
const INT_ENUM_DEFINITION_NAME: &str = "int-enum";
const STRING_ENUM_DEFINITION_NAME: &str = "str-enum";
const XML_DEFINITION_NAME: &str = "xml";
const HTTP_DEFINITION_NAME: &str = "http";
const PLIST_DEFINITION_NAME: &str = "plist";

struct ErrorContext<'a> {
    source_info: Arc<SourceInfo>,
    context: Cow<'a, str>,
    not_found_help: Option<Cow<'a, str>>,
    wrong_type_help: Option<Cow<'a, str>>,
}

#[expect(dead_code, reason = "the remaining methods may be used at some point")]
trait KdlNodeUtilsExt {
    fn extract_argument_string(
        &self,
        index: usize,
        error_context: ErrorContext,
    ) -> Result<&str, ParsingError>;

    fn extract_argument_int(
        &self,
        index: usize,
        error_context: ErrorContext,
    ) -> Result<i128, ParsingError>;

    fn extract_argument_bool(
        &self,
        index: usize,
        error_context: ErrorContext,
    ) -> Result<bool, ParsingError>;

    fn extract_property_string(
        &self,
        property_name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<&str, ParsingError>;

    fn extract_property_bool(
        &self,
        property_name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<bool, ParsingError>;

    fn extract_property_int(
        &self,
        property_name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<i128, ParsingError>;

    fn extract_children(&self, error_context: ErrorContext) -> Result<&KdlDocument, ParsingError>;
}

trait KdlDocumentUtilsExt {
    fn extract_child_node(
        &self,
        name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<&KdlNode, ParsingError>;
}

impl KdlDocumentUtilsExt for KdlDocument {
    fn extract_child_node(
        &self,
        name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<&KdlNode, ParsingError> {
        self.get(name.as_ref()).ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!("{} lacks child `{}`", error_context.context, name.as_ref()),
                severity: Severity::Error,
                source_info: error_context.source_info,
                span: self.span(),
                help: error_context.not_found_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }
}

impl KdlNodeUtilsExt for KdlNode {
    fn extract_argument_string(
        &self,
        index: usize,
        error_context: ErrorContext,
    ) -> Result<&str, ParsingError> {
        let entry = self.entry(index).ok_or_else(|| -> ParsingError {
            ParsingError::from(Diagnostic {
                message: format!(
                    "argument #{} not provided for {}",
                    index + 1,
                    error_context.context
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: self.span(),
                help: error_context.not_found_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })?;

        entry.value().as_string().ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!(
                    "{} (argument #{}) is not a string",
                    error_context.context,
                    index + 1
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: entry.span(),
                help: error_context.wrong_type_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }

    fn extract_argument_bool(
        &self,
        index: usize,
        error_context: ErrorContext,
    ) -> Result<bool, ParsingError> {
        let entry = self.entry(index).ok_or_else(|| -> ParsingError {
            ParsingError::from(Diagnostic {
                message: format!(
                    "argument #{} not provided for {}",
                    index + 1,
                    error_context.context
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: self.span(),
                help: error_context.not_found_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })?;

        entry.value().as_bool().ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!(
                    "{} (argument #{}) is not a boolean",
                    error_context.context,
                    index + 1
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: entry.span(),
                help: error_context.wrong_type_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }

    fn extract_argument_int(
        &self,
        index: usize,
        error_context: ErrorContext,
    ) -> Result<i128, ParsingError> {
        let entry = self.entry(index).ok_or_else(|| -> ParsingError {
            ParsingError::from(Diagnostic {
                message: format!(
                    "argument #{} not provided for {}",
                    index + 1,
                    error_context.context
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: self.span(),
                help: error_context.not_found_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })?;

        entry.value().as_integer().ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!(
                    "{} (argument #{}) is not a string",
                    error_context.context,
                    index + 1
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: entry.span(),
                help: error_context.wrong_type_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }

    fn extract_property_string(
        &self,
        property_name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<&str, ParsingError> {
        let entry = self
            .entry(property_name.as_ref())
            .ok_or_else(|| -> ParsingError {
                ParsingError::from(Diagnostic {
                    message: format!(
                        "property `{}` not provided for {}",
                        property_name.as_ref(),
                        error_context.context
                    ),
                    severity: Severity::Error,
                    source_info: Arc::clone(&error_context.source_info),
                    span: self.span(),
                    help: error_context.not_found_help.map(Cow::into_owned),
                    label: None,
                    related: vec![],
                })
            })?;

        entry.value().as_string().ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!(
                    "property `{}` for {} does not contain a string",
                    property_name.as_ref(),
                    error_context.context
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: entry.span(),
                help: error_context.wrong_type_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }

    fn extract_property_bool(
        &self,
        property_name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<bool, ParsingError> {
        let entry = self
            .entry(property_name.as_ref())
            .ok_or_else(|| -> ParsingError {
                ParsingError::from(Diagnostic {
                    message: format!(
                        "property `{}` not provided for {}",
                        property_name.as_ref(),
                        error_context.context
                    ),
                    severity: Severity::Error,
                    source_info: Arc::clone(&error_context.source_info),
                    span: self.span(),
                    help: error_context.not_found_help.map(Cow::into_owned),
                    label: None,
                    related: vec![],
                })
            })?;

        entry.value().as_bool().ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!(
                    "property `{}` for {} does not contain a boolean value (#true or #false)",
                    property_name.as_ref(),
                    error_context.context
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: self.span(),
                help: error_context.wrong_type_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }

    fn extract_property_int(
        &self,
        property_name: impl AsRef<str>,
        error_context: ErrorContext,
    ) -> Result<i128, ParsingError> {
        let entry = self
            .entry(property_name.as_ref())
            .ok_or_else(|| -> ParsingError {
                ParsingError::from(Diagnostic {
                    message: format!(
                        "property `{}` not provided for {}",
                        property_name.as_ref(),
                        error_context.context
                    ),
                    severity: Severity::Error,
                    source_info: Arc::clone(&error_context.source_info),
                    span: self.span(),
                    help: error_context.not_found_help.map(Cow::into_owned),
                    label: None,
                    related: vec![],
                })
            })?;

        entry.value().as_integer().ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!(
                    "property `{}` for {} does not contain a string",
                    property_name.as_ref(),
                    error_context.context
                ),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: entry.span(),
                help: error_context.wrong_type_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }

    fn extract_children(&self, error_context: ErrorContext) -> Result<&KdlDocument, ParsingError> {
        self.children().ok_or_else(|| {
            ParsingError::from(Diagnostic {
                message: format!("{} does not have any child", error_context.context),
                severity: Severity::Error,
                source_info: Arc::clone(&error_context.source_info),
                span: self.span(),
                help: error_context.not_found_help.map(Cow::into_owned),
                label: None,
                related: vec![],
            })
        })
    }
}

fn parse_all_definitions(
    raw_document: &mut RawDocument,
    definitions: &[KdlNode],
    source_info: &Arc<SourceInfo>,
) -> Result<Vec<Diagnostic>, ParsingError> {
    let mut all_diagnostics = vec![];

    for (index, definition) in definitions.iter().enumerate() {
        match definition.name().value() {
            JSON_DEFINITION_NAME => {
                match json_parser::parse_data_definition(definition, source_info, index) {
                    Ok(def) => {
                        raw_document.json_definitions.push(def);
                    }

                    Err(ParsingError::Diagnostics { diagnostics, .. }) => {
                        all_diagnostics.extend(diagnostics);
                    }

                    Err(e) => return Err(e),
                }
            }

            INT_ENUM_DEFINITION_NAME => {
                match enum_parser::parse_int_enum_definition(definition, source_info, index) {
                    Ok(def) => {
                        raw_document
                            .enum_definitions
                            .push(EnumDefinition::IntEnum(def));
                    }

                    Err(ParsingError::Diagnostics { diagnostics, .. }) => {
                        all_diagnostics.extend(diagnostics);
                    }

                    Err(e) => return Err(e),
                }
            }

            STRING_ENUM_DEFINITION_NAME => {
                match enum_parser::parse_string_enum_definition(definition, source_info, index) {
                    Ok(def) => {
                        raw_document
                            .enum_definitions
                            .push(EnumDefinition::StringEnum(def));
                    }

                    Err(ParsingError::Diagnostics { diagnostics, .. }) => {
                        all_diagnostics.extend(diagnostics);
                    }

                    Err(e) => return Err(e),
                }
            }

            node @ (HTTP_DEFINITION_NAME | XML_DEFINITION_NAME | PLIST_DEFINITION_NAME) => {
                all_diagnostics.push(Diagnostic {
                    message: format!("node `{node}` is not supported yet"),
                    severity: Severity::Warning,
                    source_info: Arc::clone(source_info),
                    span: definition.span(),
                    help: None,
                    label: None,
                    related: vec![],
                });
            }

            IMPORT_NODE_NAME => {
                // Ignore the "import" node since it is not a definition.
            }

            other => {
                all_diagnostics.push(Diagnostic {
                    message: format!("unrecognized node `{other}`"),
                    severity: Severity::Warning,
                    source_info: Arc::clone(source_info),
                    span: definition.span(),
                    help: None,
                    label: None,
                    related: vec![],
                });
            }
        }
    }

    Ok(all_diagnostics)
}
