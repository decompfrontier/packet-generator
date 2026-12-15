//! Brave Frontier packet generator library.
//!
//! The end-goal of this library is to generate C++ source code for parsing
//! Brave Frontier's network packets.
//! The structure of the packets are defined over custom KDL files defined by
//! this library.

#![forbid(clippy::expect_used, clippy::unwrap_used)]

pub mod generators;
pub mod intermediate;
pub mod kdl_parser;

pub use vfs;

use std::hash::Hash;

use crate::kdl_parser::{Diagnostics, ParseError, Parser};

use vfs::{Vfs, VfsPathRef};

/// Parses KDL documents into a registry of definitions that can be used for
/// generating source code.
///
/// # Example
///
/// ```rust
/// use packet_generator::kdl_parser::Parser;
/// use packet_generator::vfs::{InMemoryFS, Vfs};
///
/// let doc = r#"
///     json Foo {
///         doc "Is a foo!"
///         field bar type="str" {
///             key "bar"
///             doc "A bar inside a Foo"
///         }
///     }
/// "#;
///
/// let mut filemap = InMemoryFS::new();
/// let path = filemap.normalize_path("foo.kdl").expect("Path is ok");
/// filemap
///     .add_file(&path.as_path_ref(), doc)
///     .expect("can add file");
///
/// let parser = Parser::new(filemap);
///
/// match packet_generator::parse_kdl([path.as_path_ref()], &parser) {
///     Ok((registry, diagnostics)) => {
///         diagnostics.print();
///         println!("{:#?}", registry.find("Foo"));
///     }
///
///     Err(error) => error.diagnostics.print(),
/// }
/// ```
///
/// # Errors
///
/// Will return `Err` if it was not possible to parse any of the files or
/// their includes, or if the resulting definitions are invalid.
/// See [`ParseError`].
pub fn parse_kdl<'a, V, I>(
    documents: I,
    parser: &Parser<V>,
) -> Result<(intermediate::DefinitionRegistry, Diagnostics), ParseError>
where
    V: Vfs,
    V::Root: Eq + Hash + 'a,
    I: IntoIterator<Item = VfsPathRef<'a, V>>,
{
    let report = parser.parse(documents);
    let (document, warnings) = report.finalize()?;

    let registry = match document.into_registry() {
        Ok(registry) => registry,
        Err(ParseError { mut diagnostics }) => {
            diagnostics.extend(warnings);
            diagnostics.sort_and_dedup();
            return Err(ParseError { diagnostics });
        }
    };

    Ok((registry, warnings))
}
