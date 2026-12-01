use std::sync::Arc;

use miette::SourceSpan;
use winnow::{LocatingSlice, Parser};

use crate::kdl_parser::SourceInfo;
use crate::kdl_parser::parser::type_parser::combinators::TypeError;
use crate::kdl_parser::{Diagnostic, ParsingError, schema::NumberEncoding};

use crate::kdl_parser::schema::DataType;

pub fn generic_parse(
    input: &str,
    _encoding: Option<NumberEncoding>,
    source_code: &Arc<SourceInfo>,
    span: SourceSpan,
) -> Result<DataType, ParsingError> {
    let input = combinators::Input {
        input: LocatingSlice::new(input),
        state: combinators::State::new(),
    };

    let parsing_res = combinators::parse_datatype.parse(input);

    match parsing_res {
        Ok(datatype) => Ok(datatype),

        Err(e) => Err(ParsingError::from(convert_error_to_diagnostic(
            e.into_inner(),
            source_code,
            span,
        ))),
    }
}

/// Maps a span that is relative to the *decoded* type string onto the
/// raw value representation in the source code.
///
/// The KDL parser gives us the raw representation of the value (including
/// its delimiters, e.g. `"..."`, `#"..."#` or `"""..."""`). Winnow gives us
/// spans relative to the decoded string, so we need to account for the
/// opening delimiter.
///
/// For forms where the mapping is not a simple 1:1 translation (escaped
/// basic strings and multiline strings), we fall back to highlighting the
/// whole value. That is always correct, even if it is less precise.
fn resolve_span(
    value_span: SourceSpan,
    source_info: &SourceInfo,
    relative: Option<SourceSpan>,
) -> SourceSpan {
    let Some(relative) = relative else {
        return value_span;
    };

    // A zero-width span is not useful to the user, so highlight the whole
    // value instead.
    if relative.is_empty() {
        return value_span;
    }

    let Some(raw) = source_info
        .source_code
        .get(value_span.offset()..(value_span.offset() + value_span.len()))
    else {
        return value_span;
    };

    // Find where the *content* starts and how long the closing delimiter is.
    let (content_start, closing_len) = if raw.starts_with("\"\"\"") {
        // Multiline strings are trimmed and dedented by KDL v2, so decoded
        // offsets do not line up with the raw source.
        return value_span;
    } else if let Some(quote_pos) = raw.find('"') {
        let Some(hashes) = raw.get(..quote_pos) else {
            return value_span;
        };
        if !hashes.chars().all(|c| c == '#') {
            return value_span;
        }

        if hashes.is_empty() {
            // Basic string. Escapes change the length of the raw source, so
            // only map when the content has no escapes.
            let content = raw.get(1..raw.len().saturating_sub(1)).unwrap_or("");
            if content.contains('\\') {
                return value_span;
            }

            (1, 1)
        } else {
            // Raw string: content is verbatim, so offsets map 1:1.
            (hashes.len() + 1, hashes.len() + 1)
        }
    } else {
        // Unquoted value: content is the whole representation.
        (0, 0)
    };

    let content_end = raw.len().saturating_sub(closing_len);
    let start = relative.offset();
    let end = start.saturating_add(relative.len());
    if end > content_end {
        return value_span;
    }

    SourceSpan::from(
        (value_span.offset() + content_start + start)..(value_span.offset() + content_start + end),
    )
}

fn convert_error_to_diagnostic(
    error: TypeError,
    source_code: &Arc<SourceInfo>,
    value_span: SourceSpan,
) -> Diagnostic {
    let TypeError {
        message,
        severity,
        help,
        span,
        related,
    } = error;

    let mut flat = Vec::new();
    flatten_related(related, &mut flat);

    let message = message.unwrap_or_else(|| String::from("unknown error when parsing type"));

    Diagnostic {
        message,
        severity,
        source_info: Arc::clone(source_code),
        span: resolve_span(value_span, source_code, span),
        help,
        label: None,
        related: flat
            .into_iter()
            .map(|e| convert_error_to_diagnostic(e, &Arc::clone(source_code), value_span))
            .collect(),
    }
}

fn flatten_related(errors: Vec<TypeError>, out: &mut Vec<TypeError>) {
    for mut error in errors {
        let nested = std::mem::take(&mut error.related);
        flatten_related(nested, out);
        if !error.is_empty() {
            out.push(error);
        }
    }
}

mod combinators {
    use std::fmt::Display;
    use std::num::NonZeroUsize;
    use std::ops::Range;
    use std::sync::Arc;

    use crate::kdl_parser::schema::{
        ArraySeparator, ArraySize, BoolEncoding, DataType, DefinitionEncoding, NumberEncoding,
    };
    use miette::SourceSpan;
    use winnow::ascii::{alpha1, alphanumeric1, space0, space1};
    use winnow::combinator::{
        alt, cut_err, delimited, not, opt, peek, preceded, separated, separated_pair,
    };
    use winnow::error::{AddContext, FromExternalError, ParserError};
    use winnow::stream::{Location, Stream};
    use winnow::token::literal;

    use winnow::{LocatingSlice, Stateful, prelude::*};

    const MAX_DEPTH: usize = 128;

    #[derive(Clone, Debug)]
    pub struct State {
        depth: usize,
    }

    impl State {
        pub const fn new() -> Self {
            Self { depth: 0 }
        }
    }

    pub type Input<'i> = Stateful<LocatingSlice<&'i str>, State>;

    #[derive(Debug, Clone)]
    pub struct TypeError {
        pub message: Option<String>,
        pub severity: miette::Severity,
        pub help: Option<String>,
        /// Span relative to the decoded type string.
        pub span: Option<SourceSpan>,
        /// Diagnostics that give context for this error.
        pub related: Vec<Self>,
    }

    impl TypeError {
        #[must_use]
        pub fn error(message: impl Into<String>) -> Self {
            Self {
                message: Some(message.into()),
                severity: miette::Severity::Error,
                help: None,
                span: None,
                related: vec![],
            }
        }

        #[must_use]
        pub fn with_help(mut self, help: impl Into<String>) -> Self {
            self.help = Some(help.into());
            self
        }

        #[must_use]
        pub fn with_span(mut self, span: impl Into<SourceSpan>) -> Self {
            self.span = Some(span.into());
            self
        }

        pub const fn is_empty(&self) -> bool {
            self.message.is_none() && self.related.is_empty() && self.span.is_none()
        }
    }

    impl<I: Stream + Clone> ParserError<I> for TypeError {
        type Inner = Self;

        fn from_input(_input: &I) -> Self {
            Self {
                message: None,
                severity: miette::Severity::Error,
                help: None,
                span: None,
                related: vec![],
            }
        }

        fn into_inner(self) -> winnow::Result<Self::Inner, Self> {
            Ok(self)
        }
    }

    impl<I> FromExternalError<I, Self> for TypeError {
        fn from_external_error(_input: &I, e: Self) -> Self {
            e
        }
    }

    impl<I> FromExternalError<I, Self> for Box<TypeError> {
        fn from_external_error(_input: &I, e: Self) -> Self {
            e
        }
    }

    impl<I> AddContext<I, Self> for TypeError
    where
        I: Stream + Clone + Location,
    {
        fn add_context(
            self,
            input: &I,
            token_start: &<I as Stream>::Checkpoint,
            context: Self,
        ) -> Self {
            // Recover the checkpoint's offset by resetting a cheap clone.
            let mut at_start = input.clone();
            at_start.reset(token_start);
            let start = at_start.current_token_start();
            let end = input.current_token_start();

            let mut new = context;

            new.span.get_or_insert_with(|| (start..end).into());

            if !self.is_empty() {
                new.related.push(self);
            }
            new
        }
    }

    impl Display for TypeError {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            if self.is_empty() {
                write!(f, "unknown error")
            } else {
                let Some(ref msg) = self.message else {
                    unreachable!(
                        "TypeError `message` is empty, but we checked beforehand that it is not."
                    );
                };
                write!(f, "{}", msg)
            }
        }
    }

    impl std::error::Error for TypeError {}

    type PResult<T = DataType> = winnow::ModalResult<T, TypeError>;

    #[derive(Debug)]
    enum Modifier<'a> {
        Unnamed {
            name: &'a str,
            params: Vec<&'a str>,
        },

        Named {
            name: &'a str,

            #[expect(
                dead_code,
                reason = "The map type does not yet use the named parameter"
            )]
            params: Vec<(&'a str, &'a str)>,
        },
    }

    macro_rules! generate_intlike {
        ($fn_name:ident, $type_name:ident, $enum_name:ident) => {
            fn $fn_name(input: &mut Input) -> PResult {
                let (_, span) = (stringify!($type_name), not(peek(alpha1)))
                    .with_span()
                    .parse_next(input)?;

                cut_err(opt(parse_modifier).try_map(|modifiers| {
                    match modifiers {
                        None => Err(TypeError::error(format!(
                            "number-like type `{}` requires an encoding",
                            stringify!($type_name)
                        ))
                        .with_help(format!(
                            "specify either {0}::num or {0}::str",
                            stringify!($type_name)
                        ))
                        .with_span(span.clone())
                        .into()),

                        Some(modifiers) => {
                            let last_encoding = modifiers
                                .iter()
                                .filter_map(|(modifier, _span)| match modifier {
                                    Modifier::Unnamed { name: "str", .. } => {
                                        Some(NumberEncoding::String)
                                    }
                                    Modifier::Unnamed {
                                        name: "int" | "num",
                                        ..
                                    } => Some(NumberEncoding::Int),
                                    _ => None,
                                })
                                .next_back();

                            match last_encoding {
                                Some(encoding) => Ok(DataType::$enum_name { encoding }),
                                None => Err(TypeError::error(format!(
                                    "no encoding specified when parsing modifiers of type `{}`",
                                    stringify!($type_name)
                                ))
                                .with_help(format!(
                                    "specify one of `{0}::str` or `{0}::num`",
                                    stringify!($type_name)
                                ))
                                .with_span(span.clone())
                                .into()),
                            }
                        }
                    }
                }))
                .parse_next(input)
            }
        };
    }

    pub fn parse_datatype(input: &mut Input) -> PResult {
        if input.state.depth >= MAX_DEPTH {
            return Err(winnow::error::ErrMode::Cut(TypeError::error(format!(
                "Reached maximum recursive depth ({}) when parsing datatype.",
                MAX_DEPTH
            ))));
        }

        input.state.depth += 1;

        let res = (
            space0,
            alt((
                parse_map,
                parse_array,
                parse_i32,
                parse_i64,
                parse_u32,
                parse_u64,
                parse_f32,
                parse_f64,
                parse_bool,
                parse_str,
                parse_datetime_unix,
                parse_datetime,
                parse_custom_type,
            )),
        )
            .map(|(_space, v)| v)
            .parse_next(input);

        input.state.depth -= 1;

        res
    }

    generate_intlike!(parse_i32, i32, I32);
    generate_intlike!(parse_u32, u32, U32);
    generate_intlike!(parse_i64, i64, I64);
    generate_intlike!(parse_u64, u64, U64);
    generate_intlike!(parse_f32, f32, F32);

    fn parse_bool(input: &mut Input) -> PResult {
        preceded(
            ("bool", not(peek(alpha1))),
            cut_err(opt(parse_modifier).map(|modifiers| match modifiers {
                None => DataType::Bool {
                    encoding: BoolEncoding::Bool,
                },

                Some(modifiers) => {
                    let last_specified_encoding = modifiers
                        .iter()
                        .filter_map(|(modifier, _range)| match modifier {
                            Modifier::Unnamed { name: "str", .. } => Some(BoolEncoding::String),
                            Modifier::Unnamed {
                                name: "int" | "num",
                                ..
                            } => Some(BoolEncoding::Int),
                            _ => None,
                        })
                        .next_back();

                    let encoding = last_specified_encoding.unwrap_or(BoolEncoding::Bool);

                    DataType::Bool { encoding }
                }
            })),
        )
        .parse_next(input)
    }

    fn parse_f64(input: &mut Input) -> PResult {
        preceded("f64", (not(alphanumeric1), opt(parse_modifier)))
            .map(|((), _maybe_modifiers)| DataType::F64)
            .parse_next(input)
    }

    fn parse_str(input: &mut Input) -> PResult {
        preceded("str", (not(alphanumeric1), opt(parse_modifier)))
            .map(|((), _maybe_modifiers)| DataType::String)
            .parse_next(input)
    }

    fn parse_datetime(input: &mut Input) -> PResult {
        preceded("datetime", (not(alphanumeric1), opt(parse_modifier)))
            .map(|((), _maybe_modifiers)| DataType::Datetime)
            .parse_next(input)
    }

    fn parse_datetime_unix(input: &mut Input) -> PResult {
        preceded("datetime-unix", (not(alphanumeric1), opt(parse_modifier)))
            .map(|((), _maybe_modifiers)| DataType::DatetimeUnix)
            .parse_next(input)
    }

    fn parse_custom_type(input: &mut Input) -> PResult {
        macro_rules! gen_error {
            (match $var:expr, $(($name:ident -> $expected:expr)),+ $(,)*) => {
                match $var {
                    $(
                    stringify!($name) => Err(TypeError::error(
                        concat!("Found legacy Python datatype `", stringify!($name), "`."))
                        .with_help(concat!("Replace it with `", stringify!($expected), "`."))
                    ),
                    )+

                    _ => Ok(())
                }
            };
        }

        fn error_on_python_datatype(custom_str: &str) -> Result<(), TypeError> {
            gen_error!(match custom_str,
                (int -> i32::num),
                (intstr -> i32::str),
                (long -> i64::num),
                (longstr -> i64::str),
                (float -> f32::num),
                (floatstr -> f32::str),
                (double -> f64::num),
                (doublestr -> f64::str),
                (boolint -> bool::num),
                (intbool -> bool::num),
                (boolstr -> bool::str),
                (strbool -> bool::str),
                (commalist -> "[...]::sep(comma)"),
                (atlist -> "[...]::sep(at)"),
                (colonlist -> "[...]::sep(colon)"),
                (datetimeunix -> "datetime-unix"),
            )
        }

        ((alphanumeric1, (not(alphanumeric1), opt(parse_modifier))).with_span())
            .try_map(
                |((name, ((), maybe_modifiers)), span)| -> Result<DataType, TypeError> {
                    error_on_python_datatype(name).map_err(|e| e.with_span(span.clone()))?;

                    let encoding = maybe_modifiers
                        .and_then(|modifiers| {
                            modifiers
                                .iter()
                                .filter_map(|(modifier, _range)| match modifier {
                                    Modifier::Unnamed { name: "str", .. } => {
                                        Some(DefinitionEncoding::String)
                                    }
                                    Modifier::Unnamed {
                                        name: "json" | "native",
                                        ..
                                    } => Some(DefinitionEncoding::Native),
                                    _ => None,
                                })
                                .next_back()
                        })
                        .unwrap_or(DefinitionEncoding::Native);

                    Ok(DataType::Custom {
                        encoding,
                        name: name.into(),
                    })
                },
            )
            .parse_next(input)
    }

    fn parse_map(input: &mut Input) -> PResult {
        (
            delimited(
                ("%{", space0),
                (separated_pair(
                    parse_datatype,
                    cut_err(
                        (space1, literal("=>"), space1).context(
                            TypeError::error("expected separator ` => ` in map")
                                .with_help("a map is defined as `%{foo => bar}`."),
                        ),
                    ),
                    parse_datatype,
                ),),
                (space0, "}"),
            ),
            cut_err(opt(parse_modifier)),
        )
            .map(|(((x, y),), _mods)| DataType::Map {
                key: Arc::new(x),
                value: Arc::new(y),
            })
            .parse_next(input)
    }

    fn parse_array(input: &mut Input) -> PResult {
        #[derive(Debug, Clone)]
        enum PartialArrayType {
            StringArray {
                separator: ArraySeparator,
                size: ArraySize,
            },
            NormalArray {
                size: ArraySize,
            },
        }

        (delimited("[", parse_datatype, "]"),
            cut_err(opt(parse_modifier).try_map(|maybe_modifiers| {
                match maybe_modifiers {

                None => Ok(PartialArrayType::NormalArray { size: ArraySize::Dynamic }),

                Some(modifiers) => {

                    let array_sizes =
                        modifiers
                        .iter()
                        .filter_map(|(modifier, span)| -> Option<Result<_, TypeError>> {

                            match modifier {
                                Modifier::Unnamed { name: "size", params } => {
                                    let res =
                                        params
                                        .first()
                                        .ok_or_else(|| TypeError::error("array modifier `size` needs to include the number of elements")
                                            .with_help("add one of `::size(1)`, `::size(42)` or `::size(n)`")
                                            .with_span(span.clone())
                                        )
                                        .and_then(|&size| {
                                            if size == "n" {
                                                 Ok(ArraySize::Dynamic)
                                            } else {
                                                // Try to parse as an integer.
                                                let n = size.parse::<usize>().map_err(|_e| {
                                                        TypeError::error(format!("unexpected argument value `{size}` in array modifier `size`"))
                                                            .with_help("use one of `::size(1)`, `::size(42)` or `::size(n)`")
                                                            .with_span(span.clone())
                                                    })?;

                                                match NonZeroUsize::new(n) {
                                                    Some(v) => Ok(ArraySize::Fixed(v)),

                                                    None => Err(TypeError::error(format!("fixed array size `{size}` is <= 0"))
                                                        .with_help("use a strictly positive size such as `::size(42)`")
                                                        .with_span(span.clone())
                                                    )
                                                }
                                            }
                                        });

                                    Some(res)
                                }

                                Modifier::Named { name: "size", .. } => {
                                    Some(Err(TypeError::error("the modifier `size` should be unnamed, not named!")
                                    .with_help("use `::size(42)` instead of `::size(foo: 42)`")
                                    .with_span(span.clone())
                                ))


                                }

                                _ => None,
                            }
                        })
                        .collect::<Result<Vec<_>, _>>()?;

                    if array_sizes.len() > 1 {
                        return Err(TypeError::error("multiple sizes specified for array")
                            .with_help("please specify only one size between `::size(1)`, `::size(42)`, `::size(n)`")
                        );
                    }

                    let array_size = array_sizes.first().copied().unwrap_or_default();

                    let maybe_separators: Result<Vec<_>, _> = modifiers.iter().filter_map(|(modifier, span)| -> Option<Result<_, TypeError>> {

                            let missing_separator_help = "add one of `::sep(at)`, `::sep(colon)`, `::sep(pipe)`, `::sep(comma)`";

                            match modifier {
                                Modifier::Unnamed { name: "sep", params } => {
                                    let x =
                                        params
                                        .first()
                                        .ok_or_else(|| TypeError::error("array modifier `sep` needs to include the separator")
                                            .with_help(missing_separator_help)
                                            .with_span(span.clone())
                                        )
                                        .and_then(|&sep| {
                                            match sep {
                                                "at" => Ok(ArraySeparator::At),
                                                "colon" => Ok(ArraySeparator::Colon),
                                                "comma" => Ok(ArraySeparator::Comma),
                                                "pipe" => Ok(ArraySeparator::Pipe),
                                                _ => Err(TypeError::error(format!("unknown separator {sep}"))
                                                    .with_help(missing_separator_help)
                                                    .with_span(span.clone())
                                                )
                                            }
                                        })
                                        .map(|separator| {
                                            PartialArrayType::StringArray { separator, size: array_size }
                                        });

                                    Some(x)
                                }

                                Modifier::Named { name: "sep", .. } => {
                                    Some(Err(TypeError::error("the modifier `sep` should be unnamed, not named!")
                                            .with_help("use `::sep(comma)` instead of `::sep(foo: comma)`")
                                            .with_span(span.clone())
                                    ))
                                }

                                _ => None
                            }
                        }).collect();

                    let maybe_separators = maybe_separators?;

                    if maybe_separators.len() > 1 {
                        return Err(TypeError::error("multiple separators specified for string array")
                            .with_help("please specify only one separator.")
                        );
                    }

                    Ok(maybe_separators.first().cloned().unwrap_or(PartialArrayType::NormalArray { size: array_size }))
                }
            }
            })
            ))
            .map(|(inner, array_type)| {
                match array_type {
                    PartialArrayType::NormalArray { size} => DataType::Array{
                        size,
                        inner: inner.into()
                    },
                    PartialArrayType::StringArray { size,  separator } => DataType::StringArray { inner: inner.into(), separator, size },
                }
            })
            .parse_next(input)
    }

    fn parse_modifier<'a>(input: &mut Input<'a>) -> PResult<Vec<(Modifier<'a>, Range<usize>)>> {
        fn modifier_unnamed_param<'a>(
            input: &mut Input<'a>,
        ) -> PResult<(Modifier<'a>, Range<usize>)> {
            (
                alphanumeric1,
                opt(delimited(
                    '(',
                    separated(1.., alphanumeric1, (',', space1)),
                    ')',
                )),
            )
                .map(|(name, params)| Modifier::Unnamed {
                    name,
                    params: params.unwrap_or_else(Vec::new),
                })
                .with_span()
                .parse_next(input)
        }

        fn modifier_named_param<'a>(
            input: &mut Input<'a>,
        ) -> PResult<(Modifier<'a>, Range<usize>)> {
            type ParsedKeyValueModifier<'a> = (&'a str, Option<Vec<(&'a str, (), &'a str)>>);
            (
                alphanumeric1,
                opt(delimited(
                    '(',
                    separated(
                        1..,
                        (alphanumeric1, (':', space1).void(), alphanumeric1),
                        (',', space1),
                    ),
                    ')',
                )),
            )
                .map(|(name, params): ParsedKeyValueModifier| Modifier::Named {
                    name,
                    params: params
                        .map(|v| {
                            v.iter()
                                .map(|(key, (), value)| (*key, *value))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default(),
                })
                .with_span()
                .parse_next(input)
        }

        preceded(
            "::",
            cut_err(alt((
                delimited(
                    '{',
                    separated(
                        1..,
                        alt((modifier_unnamed_param, modifier_named_param)),
                        (',', cut_err(space1.context(TypeError::error("expected modifiers in modifier list to be separated by comma _and_ a space")
                                                     .with_help("like so: {foo, bar}")
                        ))),
                    ),
                    '}',
                ),
                alt((modifier_unnamed_param, modifier_named_param)).map(|x| vec![x]),
            )))
            .context(TypeError::error("expected modifier or modifier list required after '::' in type definition")
                .with_help("add either a modifier (`::foo`) or a modifier list (`::{foo, bar}`), note that the latter is separated by comma _and_ space")
            ),
        )
        .parse_next(input)
    }

    #[cfg(test)]
    mod tests {
        use crate::kdl_parser::schema::{DataType, NumberEncoding};

        use super::*;

        use proptest::prelude::*;
        use proptest::strategy::Strategy;

        fn arbitrary_modifier() -> impl Strategy<Value = String> {
            macro_rules! mod_params {
                () => {
                    proptest::collection::vec("[a-zA-Z][a-zA-Z0-9]*", 0..5)
                };
            }

            ("[a-zA-Z][a-zA-Z0-9]*", mod_params!()).prop_map(|(name, params)| {
                if params.is_empty() {
                    name
                } else {
                    format!("{name}({})", params.join(", "))
                }
            })
        }

        fn arbitrary_datatype() -> impl Strategy<Value = String> {
            let leaf = prop_oneof![arbitrary_primitive(), arbitrary_non_primitive()];

            leaf.prop_recursive(20, 200, 10, |inner| {
                prop_oneof![
                    inner.clone().prop_flat_map(|val| { arbitrary_array(val) }),
                    (inner.clone(), inner)
                        .prop_flat_map(|(left, right)| { arbitrary_map(left, right) })
                ]
            })
        }

        fn arbitrary_primitive() -> impl Strategy<Value = String> {
            macro_rules! extra_mods {
                () => {
                    prop::collection::vec(arbitrary_modifier(), 0..3)
                };
            }

            let intlikes = {
                let intlikes = prop_oneof![
                    Just("i32"),
                    Just("u32"),
                    Just("i64"),
                    Just("u64"),
                    Just("f32"),
                ];

                let intlike_encoding = prop_oneof![Just("int"), Just("num"), Just("str")];

                (intlikes, intlike_encoding, extra_mods!()).prop_map(|(outer, encoding, mods)| {
                    if mods.is_empty() {
                        format!("{outer}::{encoding}")
                    } else {
                        format!("{outer}::{{{encoding}, {}}}", mods.join(", "))
                    }
                })
            };

            let bools = {
                let bool_encoding = prop_oneof![
                    Just(None),
                    Just(Some(String::from("int"))),
                    Just(Some(String::from("num"))),
                    Just(Some(String::from("str"))),
                ];

                (bool_encoding, extra_mods!()).prop_map(|(enc, mods)| {
                    if let Some(enc) = enc {
                        if mods.is_empty() {
                            format!("bool::{enc}")
                        } else {
                            format!("bool::{{{enc}, {}}}", mods.join(", "))
                        }
                    } else {
                        if mods.is_empty() {
                            String::from("bool")
                        } else {
                            format!("bool::{{{}}}", mods.join(", "))
                        }
                    }
                })
            };

            let rest = prop_oneof![
                Just(String::from("str")),
                Just(String::from("f64")),
                Just(String::from("datetime")),
                Just(String::from("datetime-unix")),
            ];

            prop_oneof![
                intlikes,
                bools,
                (rest, extra_mods!()).prop_map(|(name, mods)| {
                    if mods.is_empty() {
                        name
                    } else {
                        format!("{name}::{{{}}}", mods.join(", "))
                    }
                })
            ]
        }

        fn arbitrary_array(inner: String) -> impl Strategy<Value = String> {
            macro_rules! extra_mods {
                () => {
                    prop::collection::vec(arbitrary_modifier(), 0..3)
                };
            }

            let size = prop_oneof![
                Just(String::from("size(n)")),
                (1..=usize::MAX).prop_map(|v| format!("size({v})"))
            ];

            let separator = prop_oneof![
                Just(String::from("sep(comma)")),
                Just(String::from("sep(pipe)")),
                Just(String::from("sep(colon)")),
                Just(String::from("sep(at)")),
            ];

            let size_or_separator = prop_oneof![
                Just(String::new()),
                size.clone().prop_map(|size| format!("::{size}")),
                (size.clone(), extra_mods!()).prop_map(|(size, mods)| {
                    if mods.is_empty() {
                        format!("::{{{size}}}")
                    } else {
                        format!("::{{{size}, {}}}", mods.join(", "))
                    }
                }),
                separator
                    .clone()
                    .prop_map(|separator| format!("::{separator}")),
                (separator.clone(), extra_mods!()).prop_map(|(separator, mods)| {
                    if mods.is_empty() {
                        format!("::{{{separator}}}")
                    } else {
                        format!("::{{{separator}, {}}}", mods.join(", "))
                    }
                }),
                (size, separator, extra_mods!()).prop_map(|(size, separator, mods)| {
                    if mods.is_empty() {
                        format!("::{{{separator}, {size}}}")
                    } else {
                        format!("::{{{separator}, {size}, {}}}", mods.join(", "))
                    }
                })
            ];

            size_or_separator.prop_map(move |extra| format!("[{inner}]{extra}"))
        }

        #[expect(
            clippy::needless_pass_by_value,
            reason = "proptest and rustc throw a fit if we use references"
        )]
        fn arbitrary_map(left: String, right: String) -> impl Strategy<Value = String> {
            (
                Just(format!("%{{ {left} => {right} }}")),
                prop::collection::vec(arbitrary_modifier(), 0..4),
            )
                .prop_map(|(map, mods)| {
                    if mods.is_empty() {
                        map
                    } else {
                        format!("{map}::{{{}}}", mods.join(", "))
                    }
                })
        }

        prop_compose! {
            fn arbitrary_non_primitive()(
                name in "[A-Z][a-zA-Z0-9]*"
            ) -> String {
                name
            }
        }

        proptest! {
            #[test]
            fn test_arbitrary_types(s in arbitrary_datatype()) {
                println!("{s}");
                let mut input = Input {
                    input: LocatingSlice::new(&s),
                    state: State::new(),
                };
                let val = parse_datatype(&mut input);
                println!("{val:#?}");
                assert!(val.is_ok(), "Error: {}", val.unwrap_err().into_inner().unwrap());

            }
        }

        #[test]
        fn errors_on_unspecified_i32() {
            let s = "i32";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            println!("{val:?}");
            val.unwrap_err();
        }

        #[test]
        fn can_parse_string_encoded_i32() {
            let s = "i32::str";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(
                val,
                Ok(DataType::I32 {
                    encoding: NumberEncoding::String
                })
            ));
        }

        #[test]
        fn can_parse_string_encoded_i32_with_extra() {
            let s = "i32::{str, foo}";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(
                val,
                Ok(DataType::I32 {
                    encoding: NumberEncoding::String
                })
            ));
        }

        #[test]
        fn can_parse_int_encoded_i32() {
            let s = "i32::int";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(
                val,
                Ok(DataType::I32 {
                    encoding: NumberEncoding::Int
                })
            ));
        }

        #[test]
        fn arrays_of_primitive_require_encoding() {
            let s = "[i32]";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Err(..)));
        }

        #[test]
        fn can_parse_normal_arrays() {
            let s = "[i32::int]";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Ok(DataType::Array { .. })));
        }

        #[test]
        fn can_parse_string_at_arrays() {
            let s = "[str]::sep(at)";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(
                val,
                Ok(DataType::StringArray {
                    separator: ArraySeparator::At,
                    ..
                })
            ));
        }

        #[test]
        fn can_parse_string_comma_arrays() {
            let s = "[str]::sep(comma)";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(
                val,
                Ok(DataType::StringArray {
                    separator: ArraySeparator::Comma,
                    ..
                })
            ));
        }

        #[test]
        fn can_parse_string_colon_arrays() {
            let s = "[str]::sep(colon)";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(
                val,
                Ok(DataType::StringArray {
                    separator: ArraySeparator::Colon,
                    ..
                })
            ));
        }

        #[test]
        fn can_parse_sized_arrays() {
            let s = "[i32::int]::size(1)";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Ok(DataType::Array { .. })));
        }

        #[test]
        fn can_parse_datetime() {
            let s = "datetime";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Ok(DataType::Datetime)));
        }

        #[test]
        fn can_parse_datetime_unix() {
            let s = "datetime-unix";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Ok(DataType::DatetimeUnix)));
        }

        #[test]
        fn can_parse_custom_type() {
            let s = "Foo";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(
                val,
                Ok(DataType::Custom {
                    encoding: DefinitionEncoding::Native,
                    ..
                })
            ));
        }

        #[test]
        fn can_parse_ambiguous_custom_type() {
            let vals = &[
                "strange", // starts with "str"
                "i32foo", "f64foo",
            ];

            for &v in vals {
                let mut input = Input {
                    input: LocatingSlice::new(v),
                    state: State::new(),
                };
                let val = parse_datatype(&mut input);
                assert!(!matches!(val, Ok(DataType::String)));
                assert!(matches!(
                    val,
                    Ok(DataType::Custom {
                        encoding: DefinitionEncoding::Native,
                        ..
                    })
                ));
            }
        }

        #[test]
        fn can_parse_maps() {
            let s = "%{i32::str => i64::str}";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Ok(DataType::Map { .. })));
        }

        #[test]
        fn can_parse_nested_maps() {
            let s = "%{i32::str => %{i64::str => f32::int}}";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Ok(DataType::Map { .. })));
        }

        #[test]
        fn way_too_many_parenthesis() {
            let s = "[[[%{i32::{str} => %{i64::{str, foo(x, y, z)} => f32::{int, bar(x)}}}]::size(1)]::sep(comma)]";
            let mut input = Input {
                input: LocatingSlice::new(s),
                state: State::new(),
            };
            let val = parse_datatype(&mut input);
            assert!(matches!(val, Ok(DataType::Array { .. })));
        }
    }
}
