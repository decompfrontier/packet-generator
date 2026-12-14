use std::collections::HashMap;
use std::convert::Infallible;
use std::marker::PhantomData;
use std::sync::Arc;

use super::schema::*;

use miette::SourceSpan;
use petgraph::algo::toposort;
use petgraph::prelude::*;

use crate::intermediate::registry::sealed::RegistryState;
use crate::kdl_parser::{Diagnostic, Diagnostics, SourceInfo};

#[derive(Debug, Clone, thiserror::Error)]
pub enum RegistryError {
    #[error("the definition `{name}` refers to a type `{target}` that does not exist")]
    IncompleteDefinition {
        name: String,
        target: String,
        field_span: SourceSpan,
    },
}

#[derive(Debug, Clone, thiserror::Error)]
#[error("found cycle")]
pub struct DefinitionCycle(pub DefinitionRef);

/// This function looks at which types the given `datatype`
/// (related to one in [`Json::fields`]) are non-primitive
/// (that is, are other definitions) and lists them out.
///
/// # Example
///
/// Given the following KDL:
/// ```kdl
/// field foo type="%{ Bar => [Baz] }"
/// ```
/// The output of this function should be equivalent to a `vec![ Bar, Baz ]`.
///
/// # Intended usage
///
/// This function is later used by the registry to correctly identify
/// and resolve dependencies between types when building the DAG.
fn extract_dependency_from_field(datatype: &DataType) -> Vec<DefinitionRef> {
    let mut ret = vec![];

    // NOTE:
    // When adding a new compound [`DataType`] (e.g., [`DataType::Map`],
    // [`DataType::Array`]), this match MUST be updated to include the new
    // datatype.
    match datatype {
        DataType::Definition { definition, .. } => ret.push(*definition),

        DataType::Array { inner_type, .. } | DataType::StringArray { inner_type, .. } => {
            ret.append(&mut extract_dependency_from_field(inner_type.as_ref()));
        }

        DataType::Map { key, value } => {
            ret.append(&mut extract_dependency_from_field(key.as_ref()));
            ret.append(&mut extract_dependency_from_field(value.as_ref()));
        }

        _ => {}
    }

    ret
}

#[expect(
    clippy::too_many_arguments,
    reason = "The recursive helper carries the field context through nested datatypes."
)]
fn resolve_unknown_definitions(
    target_definition: DefinitionRef,
    json_name: &str,
    source: &Arc<SourceInfo>,
    field_name: &str,
    field_span: SourceSpan,
    datatype: &mut DataType,
    names: &HashMap<Arc<str>, DefinitionRef>,
    missing_edges: &mut Vec<(DefinitionRef, DefinitionRef)>,
    diagnostics: &mut Diagnostics,
) {
    match datatype {
        DataType::Unknown { name, encoding } => {
            let name: &str = name;

            if let Some(idx) = names.get(name) {
                missing_edges.push((*idx, target_definition));

                *datatype = DataType::Definition {
                    encoding: *encoding,
                    definition: *idx,
                };
            } else {
                diagnostics.push(Diagnostic {
                    message: format!("could not find definition `{name}`"),
                    severity: miette::Severity::Error,
                    source_info: Arc::clone(source),
                    span: field_span,
                    help: None,
                    label: None,
                    related: vec![Diagnostic {
                        message: format!(
                            "the definition {name} is used inside field `{}::{}`",
                            json_name, field_name
                        ),
                        severity: miette::Severity::Advice,
                        source_info: Arc::clone(source),
                        span: field_span,
                        help: None,
                        label: None,
                        related: vec![],
                    }],
                });
            }
        }

        DataType::Array { inner_type, .. } | DataType::StringArray { inner_type, .. } => {
            resolve_unknown_definitions(
                target_definition,
                json_name,
                source,
                field_name,
                field_span,
                Arc::make_mut(inner_type),
                names,
                missing_edges,
                diagnostics,
            );
        }

        DataType::Map { key, value } => {
            resolve_unknown_definitions(
                target_definition,
                json_name,
                source,
                field_name,
                field_span,
                Arc::make_mut(key),
                names,
                missing_edges,
                diagnostics,
            );

            resolve_unknown_definitions(
                target_definition,
                json_name,
                source,
                field_name,
                field_span,
                Arc::make_mut(value),
                names,
                missing_edges,
                diagnostics,
            );
        }

        DataType::I32 { .. }
        | DataType::U32 { .. }
        | DataType::I64 { .. }
        | DataType::U64 { .. }
        | DataType::F32 { .. }
        | DataType::F64
        | DataType::Bool { .. }
        | DataType::String
        | DataType::Datetime
        | DataType::DatetimeUnix
        | DataType::Definition { .. } => {}
    }
}

/// Marker type that indicated that the [`DefinitionRegistry`] is
/// incomplete/partial and may not be valid.
#[derive(Debug)]
pub struct Partial;

/// Marker type that indicates that the [`DefinitionRegistry`] _must_ be valid.
#[derive(Debug)]
pub struct Complete;

mod sealed {
    pub trait RegistryState {}
}

impl sealed::RegistryState for Partial {}

impl sealed::RegistryState for Complete {}

/// The Intermediate Representation consumed by a
/// [`Generator`](crate::generators::Generator).
/// A KDL [`Document`](crate::kdl_parser::Document) parses into this.
///
/// The registry keeps track of a graph of [`Definition`]s and their
/// dependencies.
///
/// This is a typestate struct which can only be initialized in the [`Partial`]
/// state through [`DefinitionRegistry::new`].
/// In the [`Partial`] state, it can be modified as one sees fit.
/// However, to be usable by any of the [Generators](crate::generators),
/// it must be validated through [`DefinitionRegistry::finalize`] which
/// returns [`DefinitionRegistry<Complete>`].
///
/// For ease of use the default state, when used in code, is [`Complete`].
#[derive(Debug, Clone)]
pub struct DefinitionRegistry<T: sealed::RegistryState = Complete> {
    definitions: StableDiGraph<Definition, ()>,
    names: HashMap<Arc<str>, DefinitionRef>,
    _private: std::marker::PhantomData<T>,
}

impl Default for DefinitionRegistry<Partial> {
    fn default() -> Self {
        Self {
            definitions: StableDiGraph::default(),
            names: HashMap::default(),
            _private: PhantomData,
        }
    }
}

impl<T: RegistryState> DefinitionRegistry<T> {
    /// Searches a [`Definition`] by `name` and returns a (weak) reference to
    /// it.
    #[must_use]
    pub fn find_weak<S: AsRef<str>>(&self, name: S) -> Option<DefinitionRef> {
        self.names.get(name.as_ref()).copied()
    }
}

/// A partial [`DefinitionRegistry`] that can be mutated.
/// Even if this type is typically constructed from a
/// [`Document`](crate::kdl_parser::Document) (which by definition is valid,
/// since it is _not_ a
/// [`RawDocument`](crate::kdl_parser::schema::RawDocument)), it may not
/// _necessarily_ contain valid data and thus cannot be used as-is
/// by a [`Generator`](crate::generators::Generator).
///
/// # Invalid states
///
/// The most common case where this (partial) registry is invalid occurs when
/// a [`Definition`] references a non-existing [`Definition`].
/// We cannot, however, ensure that all references are valid during an
/// [`DefinitionRegistry::insert`] since a _referenced_ [`Definition`] may
/// be inserted later.
///
/// The method [`DefinitionRegistry::finalize`] resolves all references and
/// either returns a complete [`DefinitionRegistry<Complete>`] or errors.
impl DefinitionRegistry<Partial> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            definitions: StableDiGraph::new(),
            names: HashMap::new(),
            _private: std::marker::PhantomData {},
        }
    }

    /// Inserts a [`Definition`] into the registry and returns a
    /// [reference](DefinitionRef) to it.
    pub fn insert(&mut self, definition: Definition) -> DefinitionRef {
        match definition {
            Definition::Json(ref json) => {
                let mut dependencies = vec![];

                for field in json.fields_any_order() {
                    dependencies.append(&mut extract_dependency_from_field(&field.type_));
                }

                let this_def_idx = self
                    .names
                    .entry(Arc::clone(&json.name))
                    .or_insert_with(|| DefinitionRef(self.definitions.add_node(definition)));

                for &dependency in &dependencies {
                    self.definitions.add_edge(dependency.0, this_def_idx.0, ());
                }

                *this_def_idx
            }

            Definition::IntEnum(ref int_enum) => {
                let name = Arc::clone(&int_enum.name);
                let idx = DefinitionRef(self.definitions.add_node(definition));
                self.names.insert(name, idx);

                idx
            }

            Definition::StringEnum(ref string_enum) => {
                let name = Arc::clone(&string_enum.name);
                let idx = DefinitionRef(self.definitions.add_node(definition));
                self.names.insert(name, idx);

                idx
            }
        }
    }

    /// Validates the current partial registry to build a
    /// complete [`DefinitionRegistry<Complete>`](DefinitionRegistry<Complete>).
    ///
    /// # Errors
    ///
    /// Return `Err` if the [`Definition`]s reference non-existing
    /// [`Definition`]s.
    pub fn finalize(mut self) -> Result<DefinitionRegistry, Diagnostics> {
        let all_nodes: Vec<_> = self.definitions.node_indices().collect();
        let mut missing_edges = vec![];
        let mut diagnostics = Diagnostics::new();

        for node_idx in &all_nodes {
            let node = &mut self.definitions[*node_idx];

            // TODO(anri): we should let the registry return itself on error,
            // so the error is recoverable.
            // But this is sketchy with the std::mem::take below since it may
            // result in a possible empty field.
            if let Definition::Json(json) = node {
                let Some(myself_definition) = self.names.get(&json.name) else {
                    unreachable!(
                        "Cannot find definition `{}`, which was added to the registry before",
                        json.name
                    );
                };

                let _infallible = json.transform_fields_inplace(
                    |json_name, json_source, field| -> Result<(), Infallible> {
                        resolve_unknown_definitions(
                            *myself_definition,
                            json_name,
                            json_source,
                            field.name,
                            *field.span,
                            field.type_,
                            &self.names,
                            &mut missing_edges,
                            &mut diagnostics,
                        );

                        Ok(())
                    },
                );
            }
        }

        if !diagnostics.is_empty() {
            return Err(diagnostics);
        }

        for (source, destination) in &missing_edges {
            self.definitions.add_edge(source.0, destination.0, ());
        }

        Ok(DefinitionRegistry {
            definitions: self.definitions,
            names: self.names,
            _private: std::marker::PhantomData {},
        })
    }
}

/// A read-only _always valid_ registry, that can be used to generate
/// source code through a [`Generator`](crate::generators::Generator).
///
/// The only way to construct this type is from
/// [`DefinitionRegistry<Partial>::finalize`].
///
///
/// # Validity guarantees
///
/// Since the complete registry is _immutable_, the validity of the references
/// inside the [`Definition`]s rests on the correctness of
/// [`DefinitionRegistry<Partial>::finalize`].
impl DefinitionRegistry<Complete> {
    /// Directly obtains a strong reference to a [`Definition`]
    /// from a (weak) reference [`DefinitionRef`].
    #[must_use]
    pub fn get(&self, definition_ref: DefinitionRef) -> &Definition {
        &self.definitions[definition_ref.0]
    }

    /// Searches a [`Definition`] by `name` and returns both a (strong)
    /// reference to it (`&Definition`) and a (weak) reference.
    pub fn find<S: AsRef<str>>(&self, name: S) -> Option<(&Definition, DefinitionRef)> {
        self.names
            .get(name.as_ref())
            .map(|&idx| (&self.definitions[idx.0], idx))
    }

    /// Returns an iterator over all definitions.
    pub fn all_definitions(&self) -> impl Iterator<Item = DefinitionRef> {
        self.definitions.node_indices().map(DefinitionRef)
    }

    /// Returns a topological sort of all the [`Definition`]s.
    ///
    /// Mainly useful for programming languages where the declaration order
    /// matters (for example, C and C++).
    ///
    /// # Errors
    ///
    /// Errors if the definitions have a cycle between each other;
    /// that is, if the internal dependency graph _is not_ a
    /// [Directed Acyclic Graph](https://en.wikipedia.org/wiki/Directed_acyclic_graph)).
    pub fn sorted_definitions(&self) -> Result<Vec<DefinitionRef>, DefinitionCycle> {
        let vec = toposort(&self.definitions, None)
            .map_err(|x| DefinitionCycle(DefinitionRef(x.node_id())))?;

        Ok(vec.into_iter().map(DefinitionRef).collect())
    }

    /// Given a [`DefinitionRef`], returns its dependencies, that is, the types
    /// it makes use of.
    pub fn dependencies_of(
        &self,
        definition: DefinitionRef,
    ) -> impl Iterator<Item = DefinitionRef> {
        self.definitions
            .neighbors_directed(definition.0, Direction::Incoming)
            .map(DefinitionRef)
    }

    /// Given a [`DefinitionRef`], returns its dependants, that is the types
    /// that use it.
    pub fn dependants_of(&self, definition: DefinitionRef) -> impl Iterator<Item = DefinitionRef> {
        self.definitions
            .neighbors_directed(definition.0, Direction::Outgoing)
            .map(DefinitionRef)
    }

    #[must_use]
    pub fn definition_count(&self) -> usize {
        self.definitions.node_count()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::kdl_parser::SourceInfo;

    use super::*;
    use crate::intermediate::schema::arbitrary::*;
    use proptest::prelude::*;

    #[test]
    pub fn registry_can_handle_circular_definitions() {
        let mut definitions = DefinitionRegistry::new();

        let source = Arc::new(SourceInfo {
            name: String::from("test.kdl"),
            source_code: String::from("json {{}}"),
        });

        {
            let field = JsonField {
                index: 0,
                name: "bar".into(),
                key: String::from("bar"),
                type_: DataType::String,
                optional: false,
                doc: String::from("some documentation"),
                span: SourceSpan::from((0, 0)),
            };

            let mut s = Json::new(
                String::from("Foo"),
                0,
                String::from("some documentation"),
                Arc::clone(&source),
                SourceSpan::from((0, 0)),
            );
            assert!(s.add_field(field));

            definitions.insert(Definition::Json(s));
        };

        {
            let foo_struct = definitions
                .find_weak("Foo")
                .expect("Foo was inserted above.");

            let field = JsonField {
                index: 0,
                name: "has_foo".into(),
                key: String::from("bar"),
                type_: DataType::Definition {
                    definition: foo_struct,
                    encoding: DefinitionEncoding::Native,
                },
                optional: false,
                doc: String::from("some documentation"),
                span: SourceSpan::from((0, 0)),
            };

            let mut s = Json::new(
                String::from("Bar"),
                1,
                String::from("some documentation"),
                source,
                SourceSpan::from((0, 0)),
            );
            assert!(s.add_field(field));

            definitions.insert(Definition::Json(s));
        };

        let definitions = definitions.finalize().expect("should resolve cycles?");

        definitions.find("Bar").expect("Bar was inserted above.");
    }

    #[test]
    fn registry_reports_all_missing_definitions() {
        let mut definitions = DefinitionRegistry::new();

        let source = Arc::new(SourceInfo {
            name: String::from("test.kdl"),
            source_code: String::from("json {{}}"),
        });

        for (index, missing) in ["MissingA", "MissingB"].into_iter().enumerate() {
            let mut json = Json::new(
                format!("Json{index}"),
                index,
                String::from("some documentation"),
                Arc::clone(&source),
                SourceSpan::from((0, 0)),
            );

            if !json.add_field(JsonField {
                index: 0,
                name: "value".into(),
                key: String::from("value"),
                type_: DataType::Unknown {
                    encoding: DefinitionEncoding::Native,
                    name: String::from(missing),
                },
                optional: false,
                doc: String::from("some documentation"),
                span: SourceSpan::from((0, 0)),
            }) {
                panic!("test fields are unique");
            }

            definitions.insert(Definition::Json(json));
        }

        let Err(diagnostics) = definitions.finalize() else {
            panic!("expected missing definition diagnostics");
        };

        assert_eq!(diagnostics.error_count(), 2);
    }

    // These tests track a possible bug where, when adding more compound types
    // to `DataType` (like `Map` or `Array`), one may inadvertidedly fail to
    // add their dependency resolution in `extract_dependency_from_field`.
    proptest! {
        #[test]
        fn must_not_extract_dependency_from_primitive(datatype in arbitrary_primitive_datatype()) {
            assert_eq!(
                extract_dependency_from_field(&datatype), []
            );
        }

        #[test]
        fn must_extract_dependency_from_definition(datatype in arbitrary_non_primitive_datatype()) {
            assert_ne!(
                extract_dependency_from_field(&datatype), []
            );
        }
    }
}
