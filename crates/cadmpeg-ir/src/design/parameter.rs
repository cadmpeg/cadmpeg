// SPDX-License-Identifier: Apache-2.0
//! Design parameters: the named values of a scope.
//!
//! A parameter's expression states how its value follows from literals,
//! other parameters, and measurements of the geometry. Its value is the cache
//! of that definition, in canonical units.

use crate::design::names::NativeName;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use super::expr::Expression;
use super::ids::{ContainerId, ParameterProgramId};
use super::options::NativeOptions;
use super::units::{Quantity, Unit, ValueKind};
use crate::design::ids::{FeatureId, ParameterId};
use crate::ids::{AttributeId, Identity, ProductDefinitionId};
use crate::scalar::FiniteReal;

/// A named value of a scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub struct DesignParameter {
    /// The parameter's identity.
    pub id: ParameterId,
    /// The definition whose design holds the parameter.
    pub scope: ProductDefinitionId,
    /// The record the source lists the parameter under. `None` is a user
    /// parameter of the scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner"
    )]
    pub owner: Option<ParameterOwner>,
    /// The parameter's place, from 0, in the one list where the source lists
    /// the parameters of its owner, or of its scope where `owner` is `None`.
    /// It orders display only. `None` where the source lists none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position"
    )]
    pub position: Option<u32>,
    /// The source's name without its owner's name. `None` only for a
    /// spreadsheet cell with no alias.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<NonBlankString>,
    /// The declared quantity. `None` states that the source does not say it
    /// or the decoder has not read it: the value is the source's number,
    /// unconverted, with meaning only to a writer of the same codec.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_kind"
    )]
    pub kind: Option<ValueKind>,
    /// The unit the source declares for the parameter. It occurs only with a
    /// `Quantity` kind and has that quantity's exponents.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unit"
    )]
    pub unit: Option<Unit>,
    /// How the value is determined.
    pub definition: ParameterDefinition,
    /// The cache of the definition in canonical units, as the source stores
    /// it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_value"
    )]
    pub value: Option<ParameterValue>,
    /// The source's diameter or radius presentation of the value, only where
    /// it differs from what the dimension that binds the parameter measures.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_display"
    )]
    pub display: Option<DimensionDisplay>,
    /// The tolerance of the dimension that the parameter's value drives, in
    /// the parameter's canonical unit. `None` is a tolerance not stated or not
    /// read.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tolerance"
    )]
    pub tolerance: Option<Tolerance>,
    /// The key by which a definition's general tolerance by decimal places
    /// looks up the dimension's entry.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_decimals"
    )]
    pub decimals: Option<u8>,
    /// The source's comment on the parameter.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_comment"
    )]
    pub comment: Option<String>,
    /// Source facts whose meaning is not established, and typed facts whose
    /// carrier is unread.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source facts with no design meaning.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
    /// The record that gives the parameter its identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
}

arena_record!(DesignParameter, DesignParameter, id);

impl DesignParameter {
    /// The owning feature and the name, where the parameter has both.
    #[must_use]
    pub fn feature_name(&self) -> Option<(&FeatureId, &NonBlankString)> {
        match (&self.owner, &self.name) {
            (Some(ParameterOwner::Feature(owner)), Some(name)) => Some((owner, name)),
            _ => None,
        }
    }

    /// The parameter that a reference dimension of the feature `owner`
    /// measures, with its measured `value` in the canonical unit of
    /// `quantity` where the source stores one.
    #[must_use]
    pub fn driven(
        id: ParameterId,
        scope: ProductDefinitionId,
        owner: FeatureId,
        quantity: Quantity,
        value: Option<FiniteReal>,
    ) -> Self {
        Self {
            id,
            scope,
            owner: Some(ParameterOwner::Feature(owner)),
            position: None,
            name: None,
            kind: Some(ValueKind::Quantity(quantity)),
            unit: None,
            definition: ParameterDefinition::Driven,
            value: value.map(ParameterValue::Number),
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }
}

/// The place of each parameter in the list of its owner (CADIR §5.12).
///
/// Each row is an owner, the list that holds the parameter, a key and the place
/// of the parameter in that list, `None` where the list gives it no place. An
/// owner keeps its places only where all its rows name one list and no place
/// occurs twice.
pub fn listed_positions<O: Ord, L: PartialEq, K: Ord, P: Ord + Copy>(
    rows: impl IntoIterator<Item = (O, L, K, Option<P>)>,
) -> BTreeMap<K, P> {
    let mut owners = BTreeMap::<O, Vec<(L, K, Option<P>)>>::new();
    for (owner, list, key, place) in rows {
        owners.entry(owner).or_default().push((list, key, place));
    }
    owners
        .into_values()
        .filter(|rows| {
            let mut places = BTreeSet::new();
            rows.iter().all(|(list, _, place)| {
                *list == rows[0].0 && place.is_none_or(|place| places.insert(place))
            })
        })
        .flatten()
        .filter_map(|(_, key, place)| Some((key, place?)))
        .collect()
}

/// Whether a parameter that is minted for the feature `owner` can take `name`,
/// given the names `held` in its scope, each with the feature that owns it: names
/// are unique among the parameters of one scope with one owner (CADIR §5.12).
pub fn name_is_free<'a>(
    name: &NonBlankString,
    owner: &FeatureId,
    held: impl IntoIterator<Item = (&'a FeatureId, &'a NonBlankString)>,
) -> bool {
    held.into_iter()
        .all(|(other, taken)| other != owner || taken != name)
}

/// Outcome of binding a sketch dimension to a parameter of a required quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimensionBinding {
    /// An existing parameter already has the required quantity.
    Parameter,
    /// No parameter exists and a reference dimension should mint a driven one.
    Mint,
    /// No parameter matches, or a non-reference dimension names an absent one.
    Unbound,
}

/// Decides whether a sketch dimension binds to `held`, mints a driven
/// parameter for a reference dimension, or remains unbound.
#[must_use]
pub fn dimension_binding(
    held: Option<&ValueKind>,
    quantity: Quantity,
    reference: bool,
) -> DimensionBinding {
    match held {
        Some(ValueKind::Quantity(found)) if *found == quantity => DimensionBinding::Parameter,
        Some(_) => DimensionBinding::Unbound,
        None if reference => DimensionBinding::Mint,
        None => DimensionBinding::Unbound,
    }
}

/// The record the source lists a parameter under.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ParameterOwner {
    /// A model parameter of a feature.
    Feature(FeatureId),
    /// A property of an ordered container that an expression binds.
    Container(ContainerId),
    /// A parameter minted for a source property linked to a dimension or to a
    /// measure, owned by the model attribute that holds the property.
    Attribute(AttributeId),
}

/// How a parameter's value is determined.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ParameterDefinition {
    /// By an expression; a literal parameter holds a one-literal expression.
    Expression(Expression),
    /// Geometry determines the value: a reference dimension.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Driven,
    /// A parameter program sets the value.
    Assigned(ParameterProgramId),
    /// The source holds the parameter with no value and no definition of it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Unset,
}

impl ParameterDefinition {
    /// The expression that defines the parameter.
    #[must_use]
    pub const fn expression(&self) -> Option<&Expression> {
        match self {
            Self::Expression(expression) => Some(expression),
            Self::Driven | Self::Assigned(_) | Self::Unset => None,
        }
    }
}

/// A parameter's cached value; the variant follows the parameter's kind.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::OneZero)]
pub enum ParameterValue {
    /// A quantity, in its canonical unit.
    Number(FiniteReal),
    /// An integer.
    Integer(i64),
    /// A Boolean.
    Boolean(bool),
    /// A text.
    Text(String),
}

/// A source's diameter or radius presentation of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum DimensionDisplay {
    /// As a diameter.
    Diameter,
    /// As a radius.
    Radius,
}

/// The tolerance of a dimension: the document's one tolerance type.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(
    tag = "kind",
    content = "value",
    rename_all = "snake_case",
    deny_unknown_fields
)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub enum Tolerance {
    /// The limits less the nominal, in the canonical unit of the dimension's
    /// quantity.
    Deviations(Deviations),
    /// A limits-and-fits designation of the feature the dimension sizes, with
    /// the mating feature's, and the deviations the source stores beside it.
    Fit {
        /// The designation of the feature the dimension sizes.
        fit: LimitsAndFits,
        /// The mating feature's designation.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_mate"
        )]
        mate: Option<LimitsAndFits>,
        /// The deviations the source stores beside the designation.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_deviations"
        )]
        deviations: Option<FitDeviations>,
    },
    /// The dimension has no tolerance of its own; the definition's general
    /// tolerance applies.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    General,
    /// The dimension is theoretically exact: it has no tolerance of its own
    /// and the general tolerance does not apply to it.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::refuse_value")]
    Basic,
    /// One limit only: the nominal is that limit, and the value may lie
    /// anywhere beyond it on the other side.
    SingleLimit(LimitSide),
}

impl Tolerance {
    /// The deviations that the tolerance states, its own or those beside its
    /// fit.
    #[must_use]
    pub fn deviations(&self) -> Option<&Deviations> {
        match self {
            Self::Deviations(deviations)
            | Self::Fit {
                deviations:
                    Some(
                        FitDeviations::Cell(deviations)
                        | FitDeviations::Own(deviations)
                        | FitDeviations::Unchecked(deviations),
                    ),
                ..
            } => Some(deviations),
            Self::Fit {
                deviations: None, ..
            }
            | Self::General
            | Self::Basic
            | Self::SingleLimit(_) => None,
        }
    }
}

/// Two deviations, each the limit less the nominal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct Deviations {
    /// The lower deviation.
    pub lower: FiniteReal,
    /// The upper deviation.
    pub upper: FiniteReal,
}

impl Deviations {
    /// Whether the lower deviation is below the upper one, as a tolerance
    /// needs.
    #[must_use]
    pub fn is_ordered(&self) -> bool {
        self.lower.get() < self.upper.get()
    }

    /// The deviation of `limit` from `nominal`: the shortest decimal that
    /// gives `limit`, or their difference. `None` where it is not finite.
    #[must_use]
    pub fn of_limit(nominal: FiniteReal, limit: FiniteReal) -> Option<FiniteReal> {
        let (nominal, limit) = (nominal.get(), limit.get());
        let difference = limit - nominal;
        FiniteReal::new(crate::math::shortest_decimal(difference, |deviation| {
            (nominal + deviation).to_bits() == limit.to_bits()
        }))
    }
}

/// The two deviations that a source stores, before one is known to be the
/// lower one.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviationPair {
    /// The value in the lower place is below the other one.
    Ordered(Deviations),
    /// The value in the lower place is above the other one. The deviations
    /// are exchanged.
    Reversed(Deviations),
    /// Both values are this one, which leaves no tolerance zone.
    Equal(FiniteReal),
}

impl DeviationPair {
    /// The pair of the values in the lower and the upper place.
    #[must_use]
    pub fn new(lower: FiniteReal, upper: FiniteReal) -> Self {
        if lower.get() < upper.get() {
            Self::Ordered(Deviations { lower, upper })
        } else if lower.get() > upper.get() {
            Self::Reversed(Deviations {
                lower: upper,
                upper: lower,
            })
        } else {
            Self::Equal(lower)
        }
    }

    /// The pair of the limits in the lower and the upper place about
    /// `nominal`, or `None` where a deviation is not finite.
    #[must_use]
    pub fn of_limits(nominal: FiniteReal, lower: FiniteReal, upper: FiniteReal) -> Option<Self> {
        Some(Self::new(
            Deviations::of_limit(nominal, lower)?,
            Deviations::of_limit(nominal, upper)?,
        ))
    }
}

/// A fit's stored deviations: the designation's published cell (a cache),
/// the source's own where they differ from it, or deviations no table the
/// decoder holds checks.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum FitDeviations {
    /// The designation's cell at the nominal in a published table the decoder
    /// holds.
    Cell(Deviations),
    /// The source's own deviations, which differ from that cell.
    Own(Deviations),
    /// Deviations of a designation whose standard's table the decoder does
    /// not hold.
    Unchecked(Deviations),
}

/// The side of a single-limit dimension's limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::OneZero)]
pub enum LimitSide {
    /// The nominal is the least permitted value.
    Minimum,
    /// The nominal is the greatest permitted value.
    Maximum,
}

cadmpeg_core::named_optional_field!(deserialize_comment<T>, T, "comment");
cadmpeg_core::named_optional_field!(deserialize_decimals<T>, T, "decimals");
cadmpeg_core::named_optional_field!(deserialize_deviations<T>, T, "deviations");
cadmpeg_core::named_optional_field!(deserialize_display<T>, T, "display");
cadmpeg_core::named_optional_field!(deserialize_kind<T>, T, "kind");
cadmpeg_core::named_optional_field!(deserialize_mate<T>, T, "mate");
cadmpeg_core::named_optional_field!(deserialize_name<T>, T, "name");
cadmpeg_core::named_optional_field!(deserialize_native_ref<T>, T, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_owner<T>, T, "owner");
cadmpeg_core::named_optional_field!(deserialize_position<T>, T, "position");
cadmpeg_core::named_optional_field!(deserialize_tolerance<T>, T, "tolerance");
cadmpeg_core::named_optional_field!(deserialize_unit<T>, T, "unit");
cadmpeg_core::named_optional_field!(deserialize_value<T>, T, "value");

/// A limits-and-fits designation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct LimitsAndFits {
    /// The fundamental deviation's letter, stored in capitals.
    pub form_variance: cadmpeg_core::text::NonBlankString,
    /// The feature the designation applies to.
    pub zone: FitZone,
    /// The tolerance grade.
    pub grade: cadmpeg_core::text::NonBlankString,
    /// The standard whose table defines the designation, where the source
    /// names one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_fit_source"
    )]
    pub source: Option<FitStandard>,
}

impl LimitsAndFits {
    /// Whether the fundamental deviation holds capital letters only.
    #[must_use]
    pub fn is_in_capitals(&self) -> bool {
        self.form_variance
            .as_str()
            .bytes()
            .all(|letter| letter.is_ascii_uppercase())
    }
}

/// The feature a limits-and-fits designation applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum FitZone {
    /// A hole.
    Hole,
    /// A shaft.
    Shaft,
}

/// The standard whose table defines a limits-and-fits designation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum FitStandard {
    /// ISO 286.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    Iso286,
    /// ANSI B4.1.
    #[serde(deserialize_with = "cadmpeg_core::tag_only::read")]
    AnsiB41,
    /// The source's own name of another standard.
    Native(Box<NativeName>),
}

cadmpeg_core::named_optional_field!(deserialize_fit_source, FitStandard, "source");

#[cfg(test)]
mod tests;
