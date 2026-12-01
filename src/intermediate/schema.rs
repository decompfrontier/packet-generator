use std::{hash::Hash, num::NonZeroUsize, sync::Arc};

use indexmap::IndexMap;
use miette::SourceSpan;
use petgraph::graph::NodeIndex;

use crate::kdl_parser::SourceInfo;

#[derive(Clone, Debug)]
pub struct FieldAlreadyExistsError {}

/// A weak reference to a [`Definition`]. Can be seen as being equivalent to
/// [`std::sync::Weak`].
///
/// A instance of this type is completely useless by itself and must be used
/// in the context of a [`DefinitionRegistry`](super::DefinitionRegistry).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DefinitionRef(pub(in crate::intermediate) NodeIndex);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NumberEncoding {
    String,
    Number,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BoolEncoding {
    String,
    Int,
    Bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Definition {
    Json(Json),
    IntEnum(IntEnum),
    StringEnum(StringEnum),
}

impl Definition {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Json(json) => &json.name,
            Self::IntEnum(int_enum) => &int_enum.name,
            Self::StringEnum(string_enum) => &string_enum.name,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
/// How a [`Definition`] should be (de)serialized, if either in their native
/// natural state or as a string.
pub enum DefinitionEncoding {
    Native,
    String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Json {
    /// The index of the definition in the given [source code](Self::source).
    pub index: usize,

    /// The name of the JSON definition.
    pub name: Arc<str>,

    fields: IndexMap<Arc<str>, JsonField>,

    /// The documentation attached to the JSON definition.
    pub doc: String,

    /// The source file from which this JSON comes from,
    pub source: Arc<SourceInfo>,

    /// The span, related to a [source code](Self::source), where this JSON
    /// is defined.
    pub span: SourceSpan,

    examples: Vec<JsonExample>,
}

impl Json {
    #[must_use]
    pub fn new(
        name: impl Into<Arc<str>>,
        index: usize,
        doc: String,
        defined_in_source: Arc<SourceInfo>,
        defined_in_span: SourceSpan,
    ) -> Self {
        Self {
            index,
            name: name.into(),
            fields: IndexMap::new(),
            doc,
            source: defined_in_source,
            span: defined_in_span,
            examples: vec![],
        }
    }

    pub fn add_example(&mut self, example: JsonExample) {
        self.examples.push(example);
    }

    pub fn examples_iter(&self) -> impl Iterator<Item = &JsonExample> {
        self.examples.iter()
    }

    pub fn examples_iter_mut(&mut self) -> impl Iterator<Item = &mut JsonExample> {
        self.examples.iter_mut()
    }

    /// Adds a field to the JSON.
    ///
    /// # Errors
    ///
    /// Returns `false` if the field already exists.
    pub fn add_field(&mut self, field: JsonField) -> bool {
        match self.fields.entry(Arc::clone(&field.name)) {
            indexmap::map::Entry::Occupied(_) => false,

            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(field);

                true
            }
        }
    }

    /// Removes a field from the JSON.
    ///
    /// Returns `false` if the field did not exist.
    pub fn remove_field(&mut self, field: &JsonField) -> bool {
        self.fields.shift_remove(&field.name).is_some()
    }

    /// Removes a field from the JSON.
    ///
    /// Returns `false` if the field did not exist.
    pub fn remove_field_by_name(&mut self, name: impl AsRef<str>) -> bool {
        self.fields.shift_remove(name.as_ref()).is_some()
    }

    /// Returns a reference to a [`JsonField`] named `name` contained inside
    /// this [`Json`].
    ///
    /// Returns [`None`] if the field does not exist.
    pub fn find_field_by_name(&self, name: impl AsRef<str>) -> Option<&JsonField> {
        self.fields.get(name.as_ref())
    }

    /// Returns an iterator over [`JsonField`]s which is naturally sorted
    /// on declaration order ([`JsonField::index`]).
    ///
    /// [`crate::generators::Generator`]s should call this instead of directly
    /// accessing the field.
    ///
    /// ## Performance
    ///
    /// Currently, this is `O(1)`.
    pub fn fields_sorted(&self) -> impl Iterator<Item = &JsonField> {
        self.fields.values()
    }

    /// Returns an iterator over [`JsonField`]s with unspecified order.
    pub fn fields_any_order(&self) -> impl Iterator<Item = &JsonField> {
        self.fields.values()
    }

    /// Returns the number of [`JsonField`]s present in this [`Json`].
    #[must_use]
    pub fn field_count(&self) -> usize {
        self.fields.len()
    }

    /// Applies a transformation `f` to the [`JsonField`]s that does not change
    /// the relative order of the fields.
    ///
    /// # Panic-safety
    ///
    /// This method is neither panic-safe nor atomic: if a panic occurs inside
    /// `f`, then the current [`Json`] will have *partially* transformed fields.
    ///
    /// # Errors
    ///
    /// Returns all the errors that occurred.
    pub(crate) fn transform_fields_inplace<F, E>(&mut self, mut f: F) -> Result<(), Vec<E>>
    where
        F: FnMut(&str, &Arc<SourceInfo>, JsonFieldMutView) -> Result<(), E>,
    {
        let Self {
            name: json_name,
            source: json_source,
            ..
        } = self;

        let mut errors = Vec::with_capacity(self.fields.len());

        for field in self.fields.values_mut() {
            let view = JsonFieldMutView::from(field);

            if let Err(e) = f(json_name, json_source, view) {
                errors.push(e);
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    /// Applies a transformation `f` to the [`JsonField`]s that does not change
    /// the relative order of the fields.
    ///
    /// The transformation is applied atomically.
    ///
    /// # Errors
    ///
    /// Returns the first error where `f` failed, but does not modify the
    /// original fields inside the [`Json`].
    pub fn transform_fields_atomic<F, E>(&mut self, mut f: F) -> Result<(), E>
    where
        F: FnMut(&str, &Arc<SourceInfo>, JsonFieldMutView) -> Result<(), E>,
    {
        let Self {
            name: json_name,
            source,
            ..
        } = self;

        let mut new_fields = self.fields.clone();

        match new_fields.values_mut().try_for_each(|field| {
            let view = JsonFieldMutView::from(field);

            f(json_name, source, view)
        }) {
            Ok(()) => {
                self.fields = new_fields;
                Ok(())
            }

            Err(e) => Err(e),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonExample {
    pub name: Option<String>,
    pub content: String,
    pub should_fail: bool,
}

// TODO(anri): On deriving ParialEq/PartialOrd:
//
// I am unsure on what is the best course of action here, because in RDBMS-speak
// this type would have primary key on `index` and (separate) unique constraints
// on `index` and `name`.
//
// We don't really care about the other fields.
// So, if we encounter two JSONs with the same `name`, I guess they should be
// equal...? But I want sorting by `index` too...
#[derive(Clone, Debug, Eq, PartialEq, PartialOrd, Ord, Hash)]
pub struct JsonField {
    pub index: usize,
    pub name: Arc<str>,
    pub key: String,
    pub type_: DataType,
    pub optional: bool,
    pub doc: String,
    pub span: SourceSpan,
}

/// A safe mutable view over a [`JsonField`].
/// Crucially, it does not allow mutating the index and the name.
pub struct JsonFieldMutView<'a> {
    pub index: usize,
    pub name: &'a str,
    pub key: &'a mut String,
    pub type_: &'a mut DataType,
    pub optional: &'a mut bool,
    pub doc: &'a mut String,
    pub span: &'a SourceSpan,
}

impl<'a> From<&'a mut JsonField> for JsonFieldMutView<'a> {
    fn from(value: &'a mut JsonField) -> Self {
        Self {
            index: value.index,
            name: &value.name,
            key: &mut value.key,
            type_: &mut value.type_,
            optional: &mut value.optional,
            doc: &mut value.doc,
            span: &value.span,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StringEnum {
    pub index: usize,
    pub name: Arc<str>,
    pub doc: String,
    variants: IndexMap<Arc<str>, StringEnumVariant>,
}

impl StringEnum {
    #[must_use]
    pub fn new(name: impl Into<Arc<str>>, index: usize, doc: impl Into<String>) -> Self {
        Self {
            index,
            name: name.into(),
            doc: doc.into(),
            variants: IndexMap::new(),
        }
    }

    pub fn add_variant(&mut self, field: StringEnumVariant) -> bool {
        match self.variants.entry(Arc::clone(&field.name)) {
            indexmap::map::Entry::Occupied(_) => false,

            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(field);
                true
            }
        }
    }

    pub fn find_variant_by_name(&self, name: impl AsRef<str>) -> Option<&StringEnumVariant> {
        self.variants.get(name.as_ref())
    }

    pub fn sorted_variants(&self) -> impl Iterator<Item = &StringEnumVariant> {
        self.variants.values()
    }

    #[must_use]
    pub fn variant_count(&self) -> usize {
        self.variants.len()
    }
}

#[derive(Clone, Debug, Eq, PartialOrd, Ord, PartialEq, Hash)]
pub struct StringEnumVariant {
    pub index: usize,
    pub name: Arc<str>,
    pub doc: String,
    pub value: String,
}

#[expect(dead_code, reason = "May be used later")]
pub(crate) struct StringEnumVariantMutView<'a> {
    pub index: usize,
    pub name: &'a str,
    pub doc: &'a mut String,
    pub value: &'a mut String,
}

impl<'a> From<&'a mut StringEnumVariant> for StringEnumVariantMutView<'a> {
    fn from(value: &'a mut StringEnumVariant) -> Self {
        Self {
            index: value.index,
            name: &value.name,
            doc: &mut value.doc,
            value: &mut value.value,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntEnum {
    pub index: usize,
    pub name: Arc<str>,
    pub start: i128,
    pub doc: String,
    variants: IndexMap<Arc<str>, IntEnumVariant>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IntEnumVariant {
    pub index: usize,
    pub name: Arc<str>,
    pub doc: String,
    pub value: Option<i128>,
}

#[expect(dead_code, reason = "May be used later")]
pub(crate) struct IntEnumVariantMutView<'a> {
    pub index: usize,
    pub name: &'a str,
    pub doc: &'a mut String,
    pub value: &'a mut Option<i128>,
}

impl<'a> From<&'a mut IntEnumVariant> for IntEnumVariantMutView<'a> {
    fn from(value: &'a mut IntEnumVariant) -> Self {
        Self {
            index: value.index,
            name: &value.name,
            doc: &mut value.doc,
            value: &mut value.value,
        }
    }
}

impl IntEnum {
    #[must_use]
    pub fn new(
        name: impl Into<Arc<str>>,
        index: usize,
        doc: impl Into<String>,
        start: i128,
    ) -> Self {
        Self {
            index,
            name: name.into(),
            start,
            doc: doc.into(),
            variants: IndexMap::new(),
        }
    }

    pub fn add_variant(&mut self, field: IntEnumVariant) -> bool {
        match self.variants.entry(Arc::clone(&field.name)) {
            indexmap::map::Entry::Occupied(_) => false,

            indexmap::map::Entry::Vacant(entry) => {
                entry.insert(field);
                true
            }
        }
    }

    pub fn find_variant_by_name(&self, name: impl AsRef<str>) -> Option<&IntEnumVariant> {
        self.variants.get(name.as_ref())
    }

    pub fn sorted_variants(&self) -> impl Iterator<Item = &IntEnumVariant> {
        self.variants.values()
    }

    #[must_use]
    pub fn variant_count(&self) -> usize {
        self.variants.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ArraySeparator {
    /// Array separated by ','
    ///
    /// ## Example
    ///
    /// [i32] = "1,3,4,5,6"
    Comma,

    /// Array separated by '@'
    ///
    /// ## Example
    ///
    /// [i32] = "1@3@4@5@6"
    At,

    /// Array separated by '|'
    ///
    /// ## Example
    ///
    /// [i32] = "1|3|4|5|6"
    Pipe,

    /// Array separated by ':'
    ///
    /// ## Example
    ///
    /// [i32] = "1:3:4:5:6"
    Colon,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub enum ArraySize {
    #[default]
    /// Unbounded array size.
    Dynamic,

    /// Fixed array size.
    Fixed(NonZeroUsize),
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum DataType {
    I32 {
        encoding: NumberEncoding,
    },

    U32 {
        encoding: NumberEncoding,
    },

    I64 {
        encoding: NumberEncoding,
    },

    U64 {
        encoding: NumberEncoding,
    },

    F32 {
        encoding: NumberEncoding,
    },

    F64,

    Bool {
        encoding: BoolEncoding,
    },

    String,

    Datetime,

    DatetimeUnix,

    Map {
        key: Arc<Self>,
        value: Arc<Self>,
    },

    StringArray {
        inner_type: Arc<Self>,
        separator: ArraySeparator,
        size: ArraySize,
    },

    Array {
        inner_type: Arc<Self>,
        size: ArraySize,
    },

    Definition {
        encoding: DefinitionEncoding,
        definition: DefinitionRef,
    },

    Unknown {
        encoding: DefinitionEncoding,
        name: String,
    },
}

/// Dev-only module for easy `proptest` tests.
#[cfg(test)]
pub mod arbitrary {
    use super::*;
    use proptest::prelude::*;

    pub fn arbitrary_int_encoding() -> impl Strategy<Value = NumberEncoding> {
        prop_oneof![Just(NumberEncoding::Number), Just(NumberEncoding::String)]
    }

    pub fn arbitrary_bool_encoding() -> impl Strategy<Value = BoolEncoding> {
        prop_oneof![
            Just(BoolEncoding::Bool),
            Just(BoolEncoding::Int),
            Just(BoolEncoding::String)
        ]
    }

    pub fn arbitrary_json_encoding() -> impl Strategy<Value = DefinitionEncoding> {
        prop_oneof![
            Just(DefinitionEncoding::Native),
            Just(DefinitionEncoding::String)
        ]
    }

    pub fn arbitrary_array_size() -> impl Strategy<Value = ArraySize> {
        prop_oneof![
            Just(ArraySize::Dynamic),
            any::<NonZeroUsize>().prop_map(ArraySize::Fixed)
        ]
    }

    pub fn arbitrary_array_separator() -> impl Strategy<Value = ArraySeparator> {
        prop_oneof![
            Just(ArraySeparator::Comma),
            Just(ArraySeparator::Colon),
            Just(ArraySeparator::Pipe),
            Just(ArraySeparator::At),
        ]
    }

    prop_compose! {
        pub fn arbitrary_source_info()(name in ".*", source_code in ".*") -> SourceInfo {
            SourceInfo {
                name,
                source_code
            }
        }
    }

    prop_compose! {
        pub fn arbitrary_source_span()(start in 0..(usize::MAX - 100))(end in start..usize::MAX, start in Just(start)) -> SourceSpan {
            (start..end).into()
        }
    }

    prop_compose! {
        pub fn arbitrary_json()(
            name in "[a-zA-Z][a-zA-Z0-9]*",
            index in 0..usize::MAX,
            doc in ".*",
            defined_in_source in arbitrary_source_info(),
            defined_in_span in arbitrary_source_span()
        ) -> Json {
            Json::new(name, index, doc, Arc::new(defined_in_source), defined_in_span)
        }
    }

    prop_compose! {
        pub fn arbitrary_unknown_datatype()(
            name in ".*",
            encoding in arbitrary_json_encoding()
        ) -> DataType {
            DataType::Unknown { encoding, name }
        }
    }

    prop_compose! {
        pub fn arbitrary_definition_ref()(x in any::<usize>()) -> DefinitionRef {
            DefinitionRef(NodeIndex::new(x))
        }
    }

    fn arbitrary_self_referential_datatype(
        inner: BoxedStrategy<DataType>,
    ) -> impl Strategy<Value = DataType> {
        prop_oneof![
            (inner.clone(), arbitrary_array_size()).prop_map(|(inner_type, size)| {
                DataType::Array {
                    inner_type: Arc::new(inner_type),
                    size,
                }
            }),
            (
                inner.clone(),
                arbitrary_array_separator(),
                arbitrary_array_size()
            )
                .prop_map(|(inner_type, separator, size)| {
                    DataType::StringArray {
                        inner_type: Arc::new(inner_type),
                        size,
                        separator,
                    }
                }),
            inner.prop_map(|inner_type| {
                DataType::Map {
                    key: Arc::new(inner_type.clone()),
                    value: Arc::new(inner_type),
                }
            }),
        ]
    }

    pub fn arbitrary_datatype() -> impl Strategy<Value = DataType> {
        let leaf = prop_oneof![
            arbitrary_int_encoding().prop_map(|encoding| DataType::I32 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::U32 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::I64 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::U64 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::F32 { encoding }),
            arbitrary_bool_encoding().prop_map(|encoding| DataType::Bool { encoding }),
            Just(DataType::F64),
            Just(DataType::String),
            Just(DataType::Datetime),
            Just(DataType::DatetimeUnix),
            (arbitrary_definition_ref(), arbitrary_json_encoding()).prop_map(
                |(definition, encoding)| DataType::Definition {
                    encoding,
                    definition
                }
            ),
            arbitrary_unknown_datatype()
        ];

        leaf.prop_recursive(8, 200, 10, arbitrary_self_referential_datatype)
    }

    pub fn arbitrary_primitive_datatype() -> impl Strategy<Value = DataType> {
        let leaf = prop_oneof![
            arbitrary_int_encoding().prop_map(|encoding| DataType::I32 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::U32 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::I64 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::U64 { encoding }),
            arbitrary_int_encoding().prop_map(|encoding| DataType::F32 { encoding }),
            arbitrary_bool_encoding().prop_map(|encoding| DataType::Bool { encoding }),
            Just(DataType::F64),
            Just(DataType::String),
            Just(DataType::Datetime),
            Just(DataType::DatetimeUnix),
        ];

        leaf.prop_recursive(8, 200, 10, arbitrary_self_referential_datatype)
    }

    pub fn arbitrary_non_primitive_datatype() -> impl Strategy<Value = DataType> {
        let leaf = prop_oneof![
            (arbitrary_definition_ref(), arbitrary_json_encoding()).prop_map(
                |(definition, encoding)| DataType::Definition {
                    encoding,
                    definition
                }
            ),
        ];

        leaf.prop_recursive(8, 200, 10, arbitrary_self_referential_datatype)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering;

    #[test]
    // #[ignore = "known issue: StringEnumVariant compares only index for Eq but
    // all fields for Ord"]
    fn string_enum_variant_eq_matches_ord() {
        let a = StringEnumVariant {
            index: 0,
            name: Arc::from("a"),
            doc: String::new(),
            value: String::from("1"),
        };
        let b = StringEnumVariant {
            index: 0,
            name: Arc::from("b"),
            doc: String::new(),
            value: String::from("2"),
        };

        assert_eq!(
            a == b,
            a.cmp(&b) == Ordering::Equal,
            "Eq and Ord must agree"
        );
    }
}
