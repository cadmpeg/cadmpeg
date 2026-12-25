use super::DesignFlangeSide;
use crate::layout::{
    sheet_metal_contour_expanded_prefix as expanded, sheet_metal_contour_short_prefix as short,
};
use crate::records::identity::Located;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, PositiveReal};
use cadmpeg_ir::units::NonzeroVector3;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignContourFlangeOperation {
    pub(crate) operation: Located<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_carrier"
    )]
    pub(crate) carrier: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_settings"
    )]
    pub(crate) settings: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_profile_control"
    )]
    pub(crate) profile_control: Option<Located<u32>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_inline_thickness"
    )]
    pub(crate) inline_thickness: Option<Located<PositiveReal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_travel"
    )]
    pub(crate) travel: Option<DesignContourTravel>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule"
    )]
    pub(crate) rule: Option<DesignContourRule>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_current"
    )]
    pub(crate) current: Option<DesignContourCurrentFrame>,
}

/// How the distances of a contour flange lie about the plane of its profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignContourExtent {
    /// One distance on one side.
    OneSide,
    /// The same distance on each side.
    Symmetric,
    /// One distance on each side, each with its own owner.
    TwoSides,
}

/// What only the version-7 frame of a contour flange stores.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignContourCurrentFrame {
    pub(crate) extent: DesignContourExtent,
    /// The side of the first profile curve that the material lies on.
    pub(crate) side: DesignFlangeSide,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_against_owner"
    )]
    pub(crate) against_owner: Option<Located<u32>>,
    pub(crate) profile_group: Located<u32>,
    /// The curves of the profile in picked order. Empty where they do not read.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) profile_curves: Vec<DesignContourCurve>,
    /// Whether the scope owns the record that binds a bend radius of its own.
    pub(crate) bend_radius_override: bool,
}

/// A sketch curve that the profile of a contour flange names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignContourCurve {
    /// The curve-identity record.
    pub(crate) record_index: u32,
    /// The entity container of the sketch.
    pub(crate) sketch: u64,
    /// The primary identity of the curve in that sketch.
    pub(crate) curve: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignContourTravel {
    pub(crate) owner: Located<u32>,
    #[serde(default)]
    pub(crate) owner_role_assumed: bool,
    /// The stored unit vector, absent where the scope stores a zero vector.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_direction"
    )]
    pub(crate) direction: Option<Located<NonzeroVector3>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignContourRule {
    pub(crate) record_index: u32,
    pub(crate) reference_assumed: bool,
    /// Whether the bend radius and the K factor come from a version-0 rule.
    #[serde(default)]
    pub(crate) values_assumed: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_bend_radius"
    )]
    pub(crate) bend_radius: Option<Located<NonNegativeReal>>,
    pub(crate) thickness: Located<PositiveReal>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_k_factor"
    )]
    pub(crate) k_factor: Option<Located<FiniteReal>>,
}

cadmpeg_core::named_optional_field!(
    deserialize_bend_radius,
    Located<NonNegativeReal>,
    "bend_radius"
);
cadmpeg_core::named_optional_field!(deserialize_k_factor, Located<FiniteReal>, "k_factor");

cadmpeg_core::named_optional_field!(deserialize_travel, DesignContourTravel, "travel");
cadmpeg_core::named_optional_field!(deserialize_rule, DesignContourRule, "rule");
cadmpeg_core::named_optional_field!(deserialize_current, DesignContourCurrentFrame, "current");
cadmpeg_core::named_optional_field!(deserialize_against_owner, Located<u32>, "against_owner");
cadmpeg_core::named_optional_field!(deserialize_direction, Located<NonzeroVector3>, "direction");
rewrite_native_scalar!(DesignContourFlangeOperation);

impl DesignContourFlangeOperation {
    pub(crate) fn valid_for_scope(
        &self,
        scope: &super::super::scope::DesignParameterScope,
    ) -> bool {
        let has_reference = |index| {
            scope
                .reference_members()
                .values()
                .any(|value| *value == index)
        };
        let within = |offset: u64, width: u64| {
            offset >= scope.byte_offset()
                && offset
                    .checked_add(width)
                    .is_some_and(|end| end <= scope.reference_count_offset())
        };
        self.operation
            .offset
            .checked_sub(scope.byte_offset())
            .is_some_and(|offset| {
                [short::OPERATION, expanded::OPERATION]
                    .into_iter()
                    .any(|expected| cadmpeg_core::decode::u64_from_index(expected) == offset)
            })
            && within(self.operation.offset, 4)
            && self
                .carrier
                .as_ref()
                .is_none_or(|carrier| has_reference(carrier.value) && within(carrier.offset, 11))
            && self
                .settings
                .as_ref()
                .is_none_or(|settings| has_reference(settings.value) && within(settings.offset, 11))
            && self.profile_control.as_ref().is_none_or(|control| {
                within(control.offset, 4)
                    && self.carrier.as_ref().is_some_and(|carrier| {
                        control.offset.checked_add(5) == Some(carrier.offset)
                    })
            })
            && self.inline_thickness.as_ref().is_none_or(|thickness| {
                within(thickness.offset, 8)
                    && self.carrier.as_ref().is_some_and(|carrier| {
                        matches!(thickness.offset.checked_sub(carrier.offset), Some(11 | 51))
                    })
            })
            && self.travel.as_ref().is_none_or(|travel| {
                has_reference(travel.owner.value)
                    && within(travel.owner.offset, 11)
                    && match (&travel.direction, &self.current) {
                        (None, current) => current.is_some(),
                        (Some(direction), Some(_)) => within(direction.offset, 24),
                        (Some(direction), None) => {
                            within(direction.offset, 24)
                                && direction.offset.checked_add(25) == Some(travel.owner.offset)
                        }
                    }
            })
            && self.current.as_ref().is_none_or(|current| {
                current.against_owner.is_some() == (current.extent == DesignContourExtent::TwoSides)
                    && current
                        .against_owner
                        .iter()
                        .chain([&current.profile_group])
                        .all(|reference| {
                            has_reference(reference.value) && within(reference.offset, 11)
                        })
            })
    }
}

cadmpeg_core::named_optional_field!(deserialize_carrier, Located<u32>, "carrier");

cadmpeg_core::named_optional_field!(deserialize_settings, Located<u32>, "settings");

cadmpeg_core::named_optional_field!(deserialize_profile_control, Located<u32>, "profile_control");

cadmpeg_core::named_optional_field!(
    deserialize_inline_thickness,
    Located<PositiveReal>,
    "inline_thickness"
);
