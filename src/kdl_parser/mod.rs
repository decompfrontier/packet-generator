// TODO(anri): rename the module.
//! Module for parsing the KDL files into [`Document`]s.

use crate::{intermediate::DefinitionRegistry, kdl_parser::schema::RawDocument};

use miette::Severity;
use vfs::Vfs;

mod errors;
mod parser;
pub mod schema;
mod to_intermediate;

// Exports
pub use errors::{Diagnostic, Diagnostics, ParseError, ParsingError, SourceInfo};

pub const DEFAULT_MAX_FILE_SIZE: usize = vfs::megabytes(128);

/// A valid KDL document.
///
/// This is the only type that can be converted to the IR, later used by
/// the generator, by calling [`Document::into_registry`].
pub struct Document(RawDocument);

/// Parser configuration and entry point.
///
/// The trait parameter `V` specifies which [VFS](crate::vfs) to use.
#[derive(Debug, Clone)]
pub struct Parser<V = vfs::DiskFS>
where
    V: Vfs,
{
    vfs: V,
    pub(crate) max_file_size: usize,
}

impl<V: Vfs> Parser<V> {
    #[must_use]
    pub const fn new(vfs: V) -> Self {
        Self {
            vfs,
            max_file_size: DEFAULT_MAX_FILE_SIZE,
        }
    }

    #[must_use]
    pub const fn vfs(&self) -> &V {
        &self.vfs
    }

    #[must_use]
    pub const fn with_max_file_size(mut self, max_file_size: usize) -> Self {
        self.max_file_size = max_file_size;
        self
    }
}

/// Represents either a parsed [`RawDocument`] with some warnings, or a failed
/// parse.
///
/// Slightly more ergonomic than wielding a
/// [`Result<(RawDocument, Diagnostics), Diagnostics>`].
///
/// Can be converted into a [`Document`] by using [`RawParse::finalize`].
/// Metadata prior to finalization can be extracted by using
/// [`RawParse::raw_document`], modified with [`RawParse::raw_document_mut`]
/// or by `match`-ing on the enum as one sees fit.
#[must_use]
#[derive(Debug)]
pub enum RawParse {
    Done {
        document: RawDocument,
        warnings: Diagnostics,
    },

    Fatal(Diagnostics),
}

impl RawParse {
    #[must_use]
    pub const fn has_fatal_errors(&self) -> bool {
        matches!(self, Self::Fatal(_))
    }

    #[must_use]
    pub fn fatal_error_count(&self) -> usize {
        match self {
            Self::Done { .. } => 0,
            Self::Fatal(diagnostics) => diagnostics.error_count(),
        }
    }

    #[must_use]
    pub fn has_warnings(&self) -> bool {
        match self {
            Self::Done { warnings, .. } => !warnings.is_empty(),
            Self::Fatal(diagnostics) => diagnostics.iter().any(|d| d.severity == Severity::Warning),
        }
    }

    #[must_use]
    pub fn warning_count(&self) -> usize {
        match self {
            Self::Done { warnings, .. } => warnings.len(),
            Self::Fatal(diagnostics) => diagnostics
                .iter()
                .filter(|d| d.severity == Severity::Warning)
                .count(),
        }
    }

    /// If the document was parsed successfully, returns a reference
    /// to the underlying [`RawDocument`].
    ///
    /// Use this method to inspect the document without matching.
    #[must_use]
    pub const fn raw_document(&self) -> Option<&RawDocument> {
        match self {
            Self::Done { document, .. } => Some(document),
            Self::Fatal(_) => None,
        }
    }

    /// If the document was parsed successfully, returns a mutable reference
    /// to the underlying [`RawDocument`].
    ///
    /// Use this method to modify the document prior to finalization without
    /// matching.
    #[must_use]
    pub const fn raw_document_mut(&mut self) -> Option<&mut RawDocument> {
        match self {
            Self::Done { document, .. } => Some(document),
            Self::Fatal(_) => None,
        }
    }

    /// # Errors
    ///
    /// Returns [`ParseError`] if the merged document fails validation.
    pub fn finalize(self) -> Result<(Document, Diagnostics), ParseError> {
        match self {
            Self::Done { document, warnings } => match document.finalize() {
                Ok(document) => Ok((document, warnings)),
                Err(mut diagnostics) => {
                    diagnostics.extend(warnings);
                    diagnostics.sort_and_dedup();
                    Err(ParseError { diagnostics })
                }
            },

            Self::Fatal(diagnostics) => Err(ParseError { diagnostics }),
        }
    }
}

impl Document {
    /// Converts a [`Document`] into a [`DefinitionRegistry`] (IR), returning
    /// diagnostics in the process.
    ///
    /// This is the only entrypoint for converting the result of KDL's parser
    /// into the intermediate representation used by a
    /// [`Generator`](crate::generators::Generator).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError`] on error if validation fails.
    /// In particular, this step checks and resolves every usage of a
    /// [`Definition`](crate::intermediate::schema::Definition):
    /// diagnostics are returned if an unknown
    /// [`Definition`](crate::intermediate::schema::Definition) is used.
    #[must_use = "Converting a `Document` to the IR representation implies that you want to use the resulting registry."]
    pub fn into_registry(self) -> Result<DefinitionRegistry, ParseError> {
        let mut registry = DefinitionRegistry::new();

        to_intermediate::add_enum_definitions(&mut registry, self.0.enum_definitions)
            .map_err(|diagnostics| ParseError { diagnostics })?;

        to_intermediate::add_json_definitions(&mut registry, self.0.json_definitions)
            .map_err(|diagnostics| ParseError { diagnostics })?;

        registry
            .finalize()
            .map_err(|diagnostics| ParseError { diagnostics })
    }
}
