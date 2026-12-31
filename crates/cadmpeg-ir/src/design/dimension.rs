// SPDX-License-Identifier: Apache-2.0
//! Dimensions: values that a parameter can drive, and references to
//! parameters.

use std::num::NonZeroU32;

use cadmpeg_core::text::NonBlankString;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::ids::ProcessParameterId;
use super::selection::OccurrencePath;
use crate::design::ids::ParameterId;
use crate::design::options::Hand;
use crate::design::units::{AngularSpeed, Area, Duration, Feed, PositiveArea, Quantity, ValueKind};
use crate::ids::ProductDefinitionId;
use crate::scalar::{
    Angle, FiniteReal, Fraction, InteriorAngle, Length, NonNegativeLength, NonZeroLength,
    NonZeroReal, PositiveLength, PositiveReal, SlopeAngle,
};

/// The serde struct name used by [`Dimension<T, P>`] so streaming walkers can
/// distinguish length, angle, and dimensionless dimensions without changing
/// the wire JSON representation.
#[doc(hidden)]
pub trait DimensionStructName {
    const DIMENSION_STRUCT: &'static str;
}

macro_rules! dimension_struct_name {
    ($($type:ty => $name:literal;)*) => {$(
        impl DimensionStructName for $type {
            const DIMENSION_STRUCT: &'static str = $name;
        }
    )*};
}

dimension_struct_name! {
    Length => "Dimension:length";
    NonZeroLength => "Dimension:length";
    PositiveLength => "Dimension:length";
    NonNegativeLength => "Dimension:length";
    Angle => "Dimension:angle";
    SlopeAngle => "Dimension:angle";
    InteriorAngle => "Dimension:angle";
    FiniteReal => "Dimension:real";
    NonZeroReal => "Dimension:real";
    PositiveReal => "Dimension:real";
    Fraction => "Dimension:real";
    Area => "Dimension:real";
    PositiveArea => "Dimension:real";
    bool => "Dimension";
    i64 => "Dimension";
    u32 => "Dimension";
    NonZeroU32 => "Dimension";
    NonBlankString => "Dimension";
    Hand => "Dimension";
    AngularSpeed => "Dimension";
    Duration => "Dimension";
    Feed => "Dimension";
}

/// A value that a parameter can drive: a literal, or a binding to a
/// parameter. A bound dimension stores no value.
#[derive(Debug, Clone, PartialEq, cadmpeg_derive::DeserializeTagged)]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields,
    bound(deserialize = "T: ::serde::de::DeserializeOwned, P: ::serde::de::DeserializeOwned")
)]
pub enum Dimension<T, P = ParameterId> {
    /// The value itself.
    Literal(T),
    /// A binding to a parameter of the scope that holds the dimension.
    Parameter(P),
    /// A binding to a parameter with the opposite sign, or the complement
    /// where `T` is `bool`. It occurs only where `T` is a quantity or `bool`.
    Negated(P),
}

impl<T: Serialize + DimensionStructName, P: Serialize> Serialize for Dimension<T, P> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct(T::DIMENSION_STRUCT, 2)?;
        match self {
            Self::Literal(value) => {
                state.serialize_field("kind", "literal")?;
                state.serialize_field("value", value)?;
            }
            Self::Parameter(parameter) => {
                state.serialize_field("kind", "parameter")?;
                state.serialize_field("value", parameter)?;
            }
            Self::Negated(parameter) => {
                state.serialize_field("kind", "negated")?;
                state.serialize_field("value", parameter)?;
            }
        }
        state.end()
    }
}

impl<T: Copy, P> Dimension<T, P> {
    #[doc(hidden)]
    pub fn literal(&self) -> Option<T> {
        match self {
            Self::Literal(value) => Some(*value),
            Self::Parameter(_) | Self::Negated(_) => None,
        }
    }
}

impl<T, P> Dimension<T, P> {
    /// The bound parameter and whether it is negated, `None` for a literal.
    #[must_use]
    pub const fn binding(&self) -> Option<(&P, bool)> {
        match self {
            Self::Literal(_) => None,
            Self::Parameter(parameter) => Some((parameter, false)),
            Self::Negated(parameter) => Some((parameter, true)),
        }
    }

    /// Reads a dimension value of type `T` from a parameter cache, negating
    /// numbers and integers or complementing Booleans when `negated` is set,
    /// and matching plain, tagged, and native text wire forms (§5.14).
    ///
    /// # Errors
    ///
    /// Returns a reason string when `cache` is not admitted by `T`.
    pub fn from_cache<V: DeserializeOwned>(
        cache: &super::parameter::ParameterValue,
        negated: bool,
    ) -> Result<V, String> {
        use super::parameter::ParameterValue;
        use serde_json::Value as Json;

        let wire = match (cache, negated) {
            (ParameterValue::Number(value), false) => Json::from(value.get()),
            (ParameterValue::Number(value), true) => Json::from(-value.get() + 0.0),
            (ParameterValue::Integer(value), false) => Json::from(*value),
            (ParameterValue::Integer(value), true) => Json::from(
                value
                    .checked_neg()
                    .ok_or_else(|| "integer overflow".to_owned())?,
            ),
            (ParameterValue::Boolean(value), negated) => Json::from(*value != negated),
            (ParameterValue::Text(text), false) => {
                let forms = [
                    Json::from(text.as_str()),
                    cadmpeg_core::json!({ "kind": text }),
                    cadmpeg_core::json!({ "kind": "native", "value": text }),
                ];
                let mut last = None;
                for form in forms {
                    match cadmpeg_core::serde_erase::from_json_value::<V>(&form) {
                        Ok(value) => return Ok(value),
                        Err(error) => last = Some(error),
                    }
                }
                return Err(last.map_or_else(String::new, |error| error.to_string()));
            }
            (ParameterValue::Text(_), true) => {
                return Err("a negated binding takes a quantity, an integer, or a Boolean".into());
            }
        };
        cadmpeg_core::serde_erase::from_json_value(&wire).map_err(|error| error.to_string())
    }

    /// The dimension of the opposite sign, or the complement where `T` is
    /// `bool`. `value` gives the opposite of a literal.
    #[must_use]
    pub fn opposite(self, value: impl FnOnce(T) -> T) -> Self {
        match self {
            Self::Literal(literal) => Self::Literal(value(literal)),
            Self::Parameter(parameter) => Self::Negated(parameter),
            Self::Negated(parameter) => Self::Parameter(parameter),
        }
    }
}

/// The value type of a dimension: the kind a parameter it binds has, whether
/// `Negated` applies to it, and the values it admits.
pub trait Bound: DeserializeOwned {
    /// The value type's name in a finding.
    const NAME: &'static str;
    /// Whether the value type is a quantity, a Boolean, or an integer, which
    /// `Negated` may bind.
    const NEGATABLE: bool;
    /// The kind a bound parameter has.
    fn kind() -> ValueKind;
}

macro_rules! bound {
    ($($type:ty => $name:literal, $negatable:literal, $kind:expr;)*) => {$(
        impl Bound for $type {
            const NAME: &'static str = $name;
            const NEGATABLE: bool = $negatable;
            fn kind() -> ValueKind {
                $kind
            }
        }
    )*};
}

bound! {
    Length => "length", true, ValueKind::Quantity(Quantity::LENGTH);
    NonZeroLength => "nonzero length", true, ValueKind::Quantity(Quantity::LENGTH);
    PositiveLength => "positive length", true, ValueKind::Quantity(Quantity::LENGTH);
    NonNegativeLength => "nonnegative length", true, ValueKind::Quantity(Quantity::LENGTH);
    Angle => "angle", true, ValueKind::Quantity(Quantity::ANGLE);
    SlopeAngle => "slope angle", true, ValueKind::Quantity(Quantity::ANGLE);
    InteriorAngle => "interior angle", true, ValueKind::Quantity(Quantity::ANGLE);
    FiniteReal => "real", true, ValueKind::Quantity(Quantity::REAL);
    NonZeroReal => "nonzero real", true, ValueKind::Quantity(Quantity::REAL);
    PositiveReal => "positive real", true, ValueKind::Quantity(Quantity::REAL);
    Fraction => "fraction", true, ValueKind::Quantity(Quantity::REAL);
    Area => "area", true, ValueKind::Quantity(Quantity::AREA);
    PositiveArea => "positive area", true, ValueKind::Quantity(Quantity::AREA);
    bool => "Boolean", true, ValueKind::Boolean;
    i64 => "integer", true, ValueKind::Integer;
    u32 => "count", false, ValueKind::Integer;
    NonZeroU32 => "nonzero count", false, ValueKind::Integer;
    NonBlankString => "text", false, ValueKind::Text;
    Hand => "hand", false, ValueKind::Text;
}

/// A value that a parameter can drive: a literal, or a binding to a
/// parameter. A bound dimension stores no value.
#[cfg(feature = "schema")]
#[doc(hidden)]
#[derive(JsonSchema)]
#[schemars(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub enum DimensionSchema<T, P> {
    /// The value itself.
    Literal(T),
    /// A binding to a parameter of the scope that holds the dimension.
    Parameter(P),
    /// A binding to a parameter with the opposite sign, or the complement
    /// where `T` is `bool`. It occurs only where `T` is a quantity or `bool`.
    Negated(P),
}

#[cfg(feature = "schema")]
impl<T: JsonSchema, P: JsonSchema> JsonSchema for Dimension<T, P> {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        let value = T::schema_name();
        let parameter = P::schema_name();
        crate::schema_name_mapped(
            "Dimension",
            &[
                (
                    value.as_ref(),
                    &[
                        ("boolean", "Boolean"),
                        ("int64", "Integer"),
                        ("uint32", "Count"),
                        ("NonBlankString", "Text"),
                    ],
                ),
                (parameter.as_ref(), &[]),
            ],
        )
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        DimensionSchema::<T, P>::json_schema(generator)
    }
}

/// A reference to a design parameter of any scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ParameterRef {
    /// The parameter.
    pub target: RefTarget,
    /// The occurrence path, from the referencing scope's definition, through
    /// which the source names the parameter.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_through"
    )]
    pub through: Option<OccurrencePath>,
}

impl ParameterRef {
    /// The parameter of this document that the reference names, read through
    /// no occurrence.
    #[must_use]
    pub const fn local(&self) -> Option<&ParameterId> {
        match (&self.target, &self.through) {
            (RefTarget::Parameter(id), None) => Some(id),
            _ => None,
        }
    }
}

/// The parameter that a [`ParameterRef`] names.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
pub enum RefTarget {
    /// A parameter of this document.
    Parameter(ParameterId),
    /// A parameter, by its source name, of a definition with `External`
    /// storage whose document was not read.
    External {
        /// The definition that holds the parameter.
        definition: ProductDefinitionId,
        /// The source name of the parameter.
        name: NonBlankString,
    },
}

/// A reference from a process expression or a process dimension: a process
/// parameter or a design parameter.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ParamRef {
    /// A process parameter.
    Process(ProcessParameterId),
    /// A design parameter.
    Design(ParameterRef),
}

cadmpeg_core::named_optional_field!(deserialize_through, OccurrencePath, "through");
