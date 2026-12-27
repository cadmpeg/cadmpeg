// SPDX-License-Identifier: Apache-2.0
//! A definition's rule for every dimension that states no tolerance of its
//! own (CADIR v11 §8.1).

use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::design::parameter::Deviations;
use crate::pmi::PmiQuantity;

/// The tolerance of a dimension that states `Tolerance::General`: one rule
/// in force for lengths and one for angles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
#[identities(none)]
#[derive(cadmpeg_derive::OneZero)]
pub struct GeneralTolerance {
    /// The rule for lengths, radii, and diameters.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linear"
    )]
    pub linear: Option<LinearGeneral>,
    /// The rule for angles.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angular"
    )]
    pub angular: Option<AngularGeneral>,
}

impl GeneralTolerance {
    /// Whether the rule for `quantity` states an entry for a dimension of
    /// `size` that displays `decimals`, or `None` where no rule applies to the
    /// quantity.
    #[must_use]
    pub fn has_entry(
        &self,
        quantity: PmiQuantity,
        decimals: Option<u8>,
        size: Option<f64>,
    ) -> Option<bool> {
        let at_decimals = |entries: &BTreeMap<u8, Deviations>| {
            decimals.is_some_and(|decimals| entries.contains_key(&decimals))
        };
        match quantity {
            PmiQuantity::Length => self.linear.as_ref().map(|linear| match linear {
                LinearGeneral::Iso2768(class) => size.is_some_and(|size| class.holds(size)),
                LinearGeneral::ByDecimals(entries) => at_decimals(entries),
                LinearGeneral::Uniform(_) => true,
            }),
            PmiQuantity::Angle => self.angular.as_ref().map(|angular| match angular {
                AngularGeneral::ByDecimals(entries) => at_decimals(entries),
                AngularGeneral::Uniform(_) => true,
            }),
            PmiQuantity::Ratio | PmiQuantity::Area => None,
        }
    }
}

/// The general rule for lengths, radii, and diameters.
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
pub enum LinearGeneral {
    /// ISO 2768-1 table 1 applied to every length, radius, and diameter: the
    /// symmetric deviation by the class and the nominal size's range.
    Iso2768(LinearGeneralClass),
    /// The deviations by the dimension's `decimals`, the key the rule looks
    /// a dimension up by.
    ByDecimals(
        #[serde(with = "cadmpeg_core::distinct_keys::pairs")]
        #[cfg_attr(feature = "schema", schemars(with = "Vec<(u8, Deviations)>"))]
        BTreeMap<u8, Deviations>,
    ),
    /// One pair of deviations for every length, radius, and diameter.
    Uniform(Deviations),
}

/// The general rule for angles.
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
pub enum AngularGeneral {
    /// The deviations by the dimension's `decimals`, the key the rule looks
    /// a dimension up by.
    ByDecimals(
        #[serde(with = "cadmpeg_core::distinct_keys::pairs")]
        #[cfg_attr(feature = "schema", schemars(with = "Vec<(u8, Deviations)>"))]
        BTreeMap<u8, Deviations>,
    ),
    /// One pair of deviations for every angle.
    Uniform(Deviations),
}

/// An ISO 2768-1 tolerance class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum LinearGeneralClass {
    /// Class f.
    Fine,
    /// Class m.
    Medium,
    /// Class c.
    Coarse,
    /// Class v.
    VeryCoarse,
}

impl LinearGeneralClass {
    /// Whether ISO 2768-1 table 1 has a value for `size` in this class: above
    /// 0.5 up to 2000 for `Fine`, to 4000 for `Medium` and `Coarse`, and above
    /// 3 up to 4000 for `VeryCoarse`, whose first cell is empty (§8.1).
    fn holds(self, size: f64) -> bool {
        let (above, up_to) = match self {
            Self::Fine => (0.5, 2000.0),
            Self::Medium | Self::Coarse => (0.5, 4000.0),
            Self::VeryCoarse => (3.0, 4000.0),
        };
        size.abs() > above && size.abs() <= up_to
    }
}

cadmpeg_core::named_optional_field!(deserialize_linear, LinearGeneral, "linear");
cadmpeg_core::named_optional_field!(deserialize_angular, AngularGeneral, "angular");
