//! Error types and related utilities used in the parser.
//!
//! The main type is [`Diagnostic`] to issue user-facing errors through
//! the [`miette::Diagnostic`] trait.

use miette::{LabeledSpan, MietteSpanContents, Severity, SourceCode, SourceSpan};
use std::{fmt::Display, path::PathBuf, sync::Arc};

use kdl::{KdlDiagnostic, KdlError};

/// Information about the origin of a KDL document.
///
/// Used for generating correct [`Diagnostic`]s.
#[derive(Debug, Clone, PartialOrd, Ord, PartialEq, Eq, Hash)]
pub struct SourceInfo {
    /// Simple name (relative path) of the source code.
    pub name: String,

    /// The actual source code.
    pub source_code: String,
}

impl SourceInfo {
    /// Returns a new [`SourceInfo`].
    pub fn new(name: impl Into<String>, source_code: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            source_code: source_code.into(),
        }
    }
}

impl SourceCode for SourceInfo {
    fn read_span<'a>(
        &'a self,
        span: &SourceSpan,
        context_lines_before: usize,
        context_lines_after: usize,
    ) -> Result<Box<dyn miette::SpanContents<'a> + 'a>, miette::MietteError> {
        let inner_span =
            self.source_code
                .read_span(span, context_lines_before, context_lines_after)?;

        Ok(Box::new(
            MietteSpanContents::new_named(
                self.name.clone(),
                inner_span.data(),
                *inner_span.span(),
                inner_span.line(),
                inner_span.column(),
                inner_span.line_count(),
            )
            .with_language("kdl"),
        ))
    }
}

/// Main diagnostic type for the parser.
///
/// This type contains every information needed to resolve one
/// Error/Warning/Advice (see [`Severity`]) and related diagnostics.
#[derive(Debug, Clone, thiserror::Error)]
pub struct Diagnostic {
    /// The message to display to the end-user.
    pub message: String,

    /// The [`Severity`] of the diagnostic.
    pub severity: Severity,

    /// The original [information](SourceInfo) about the source code.
    pub source_info: Arc<SourceInfo>,

    /// The byte span where the diagnostic must apply.
    pub span: SourceSpan,

    /// Optional help string to display to the end-user.
    pub help: Option<String>,

    /// Optional label that will be display to the end-user.
    ///
    /// If `None` then by default `"here"` will be used.
    ///
    /// # Example
    ///
    /// Setting `label` to `Some(String::from("foo"))` will display the
    /// following:
    ///
    /// ```text
    /// some error here
    ///            ^^^^
    ///            foo
    /// ```
    ///
    /// Where the `foo` is the `label`.
    pub label: Option<String>,

    /// Related diagnostics.
    pub related: Vec<Self>,
}

impl Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = self.message.clone();
        write!(f, "{message}")
    }
}

impl miette::Diagnostic for Diagnostic {
    fn severity(&self) -> Option<miette::Severity> {
        Some(self.severity)
    }

    fn help<'a>(&'a self) -> Option<Box<dyn std::fmt::Display + 'a>> {
        match &self.help {
            Some(x) => Some(Box::new(x)),
            None => None,
        }
    }

    fn source_code(&self) -> Option<&dyn miette::SourceCode> {
        Some(&self.source_info)
    }

    fn labels(&self) -> Option<Box<dyn Iterator<Item = miette::LabeledSpan> + '_>> {
        let label = self.label.clone().unwrap_or_else(|| "here".to_owned());

        let labeled_span = LabeledSpan::new_with_span(Some(label), self.span);

        Some(Box::new(std::iter::once(labeled_span)))
    }

    fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn miette::Diagnostic> + 'a>> {
        if self.related.is_empty() {
            None
        } else {
            Some(Box::new(
                self.related.iter().map(|d| d as &dyn miette::Diagnostic),
            ))
        }
    }
}

impl Diagnostic {
    pub(crate) fn error(
        source_info: Arc<SourceInfo>,
        span: SourceSpan,
        message: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            severity: Severity::Error,
            source_info,
            span,
            help: None,
            label: None,
            related: vec![],
        }
    }

    pub(crate) fn warning(
        source_info: Arc<SourceInfo>,
        span: SourceSpan,
        message: impl Into<String>,
    ) -> Self {
        Self {
            severity: Severity::Warning,
            ..Self::error(source_info, span, message)
        }
    }

    pub(crate) fn from_kdl(diagnostic: &KdlDiagnostic, source_info: Arc<SourceInfo>) -> Self {
        Self {
            message: diagnostic
                .message
                .clone()
                .unwrap_or_else(|| "KDL syntax error".to_owned()),
            severity: diagnostic.severity,
            source_info,
            span: diagnostic.span,
            help: diagnostic.help.clone(),
            label: diagnostic.label.clone(),
            related: vec![],
        }
    }

    #[must_use]
    pub fn with_help(mut self, message: impl Into<String>) -> Self {
        self.help = Some(message.into());

        self
    }

    #[must_use]
    pub fn with_label(mut self, message: impl Into<String>) -> Self {
        self.label = Some(message.into());

        self
    }
}

/// A collection of diagnostics produced while parsing.
#[derive(Debug, Clone, Default)]
pub struct Diagnostics(Vec<Diagnostic>);

impl Diagnostics {
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    #[must_use]
    pub const fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.0
            .iter()
            .any(|diagnostic| diagnostic.severity == Severity::Error)
    }

    #[must_use]
    pub fn error_count(&self) -> usize {
        self.0
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .count()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Diagnostic> {
        self.0.iter()
    }

    /// Prints every diagnostic as a [`miette::Report`].
    pub fn print(&self) {
        for diagnostic in &self.0 {
            eprintln!("{:?}", miette::Report::new(diagnostic.clone()));
        }
    }

    pub(crate) fn push(&mut self, diagnostic: Diagnostic) {
        self.0.push(diagnostic);
    }

    pub(crate) fn sort_and_dedup(&mut self) {
        self.0.sort_by(|a, b| {
            a.source_info
                .name
                .cmp(&b.source_info.name)
                .then_with(|| a.span.offset().cmp(&b.span.offset()))
                .then_with(|| a.span.len().cmp(&b.span.len()))
                .then_with(|| severity_rank(a.severity).cmp(&severity_rank(b.severity)))
        });

        self.0.dedup_by(|a, b| {
            a.source_info.name == b.source_info.name
                && a.span.offset() == b.span.offset()
                && a.span.len() == b.span.len()
                && a.message == b.message
        });
    }
}

impl Extend<Diagnostic> for Diagnostics {
    fn extend<T: IntoIterator<Item = Diagnostic>>(&mut self, iter: T) {
        self.0.extend(iter);
    }
}

impl FromIterator<Diagnostic> for Diagnostics {
    fn from_iter<T: IntoIterator<Item = Diagnostic>>(iter: T) -> Self {
        Self(iter.into_iter().collect())
    }
}

impl From<Diagnostic> for Diagnostics {
    fn from(diagnostic: Diagnostic) -> Self {
        Self(vec![diagnostic])
    }
}

impl IntoIterator for Diagnostics {
    type Item = Diagnostic;
    type IntoIter = std::vec::IntoIter<Diagnostic>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a Diagnostics {
    type Item = &'a Diagnostic;
    type IntoIter = std::slice::Iter<'a, Diagnostic>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

const fn severity_rank(severity: Severity) -> u8 {
    match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Advice => 2,
    }
}

/// An aggregate error carrying every diagnostic from a failed parse.
#[derive(Debug)]
pub struct ParseError {
    pub diagnostics: Diagnostics,
}

impl Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "parsing failed with {} error(s)",
            self.diagnostics.error_count()
        )
    }
}

impl std::error::Error for ParseError {}

impl miette::Diagnostic for ParseError {
    fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn miette::Diagnostic> + 'a>> {
        Some(Box::new(
            self.diagnostics
                .iter()
                .map(|diagnostic| diagnostic as &dyn miette::Diagnostic),
        ))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ParsingError {
    #[error(transparent)]
    KdlError(#[from] KdlError),

    #[error("no document found")]
    NoDocumentProvided,

    #[error("problems when parsing packet definition")]
    Diagnostics { diagnostics: Diagnostics },

    #[error("failed to canonicalize file path \"{path}\"")]
    NoAbsoluteFilePath {
        path: PathBuf,

        source: std::io::Error,
    },

    #[error(transparent)]
    GenericIoError(#[from] std::io::Error),
}

impl ParsingError {
    pub(crate) fn into_diagnostics(
        self,
        source_info: Arc<SourceInfo>,
        span: SourceSpan,
    ) -> Diagnostics {
        match self {
            Self::Diagnostics { diagnostics, .. } => diagnostics,
            Self::KdlError(error) => error
                .diagnostics
                .iter()
                .map(|diagnostic| Diagnostic::from_kdl(diagnostic, Arc::clone(&source_info)))
                .collect(),
            other => Diagnostics(vec![Diagnostic::error(
                source_info,
                span,
                other.to_string(),
            )]),
        }
    }
}

impl From<Diagnostic> for ParsingError {
    fn from(diag: Diagnostic) -> Self {
        Self::Diagnostics {
            diagnostics: Diagnostics(vec![diag]),
        }
    }
}

impl miette::Diagnostic for ParsingError {
    fn code<'a>(&'a self) -> Option<Box<dyn std::fmt::Display + 'a>> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.code(),
            _ => None,
        }
    }

    fn severity(&self) -> Option<miette::Severity> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.severity(),
            _ => None,
        }
    }

    fn help<'a>(&'a self) -> Option<Box<dyn std::fmt::Display + 'a>> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.help(),
            _ => None,
        }
    }

    fn url<'a>(&'a self) -> Option<Box<dyn std::fmt::Display + 'a>> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.url(),
            _ => None,
        }
    }

    fn source_code(&self) -> Option<&dyn miette::SourceCode> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.source_code(),
            // Self::Diagnostics {
            //     source_info: source_code,
            //     ..
            // } => Some(source_code),
            _ => None,
        }
    }

    fn labels(&self) -> Option<Box<dyn Iterator<Item = miette::LabeledSpan> + '_>> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.labels(),
            _ => None,
        }
    }

    fn related<'a>(&'a self) -> Option<Box<dyn Iterator<Item = &'a dyn miette::Diagnostic> + 'a>> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.related(),
            Self::Diagnostics { diagnostics, .. } => Some(Box::new(
                diagnostics.iter().map(|d| d as &dyn miette::Diagnostic),
            )),

            _ => None,
        }
    }

    fn diagnostic_source(&self) -> Option<&dyn miette::Diagnostic> {
        match self {
            Self::KdlError(kdl_error) => kdl_error.diagnostic_source(),
            _ => None,
        }
    }
}
