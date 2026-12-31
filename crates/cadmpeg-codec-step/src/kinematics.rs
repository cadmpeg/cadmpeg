// SPDX-License-Identifier: Apache-2.0
//! Typed STEP-native records, kinematics/pose evaluation helpers, edit helpers,
//! invariant validation, and ISO 10303-4442 Domain Model XML actuation checks
//! for AP242 assembly constraints, kinematic joint frames, and motion (`#5568`).

#[cfg(test)]
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use cadmpeg_ir::ids::{Identity, IdentityKey};
use serde::{Deserialize, Serialize};

use crate::ids::{self, kind};

fn sanitize_key(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "document".to_owned()
    } else {
        cleaned
    }
}

/// Canonical `step` native record identity for a kinematics record.
pub(crate) fn kinematics_identity(scope: &str) -> Identity {
    ids::data(
        kind!("kinematics"),
        IdentityKey::encode_segment(&sanitize_key(scope)),
    )
}

/// Physical unit attached to a joint value, limit, constraint offset, or motion sample.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "label", rename_all = "snake_case")]
pub(crate) enum StepJointUnit {
    Degrees,
    Radians,
    Millimetres,
    Metres,
    Inches,
    /// Unit declared in source that could not be resolved to a supported linear or angular unit.
    Unknown(String),
}

impl StepJointUnit {
    /// Parses a unit string from Part 21 or metadata tags without silently defaulting unknown units.
    pub(crate) fn parse_explicit(raw: &str) -> Self {
        let norm = raw.trim().to_ascii_lowercase();
        match norm.as_str() {
            "deg" | "degree" | "degrees" => Self::Degrees,
            "rad" | "radian" | "radians" => Self::Radians,
            "mm" | "millimetre" | "millimetres" | "millimeter" | "millimeters" => Self::Millimetres,
            "m" | "metre" | "metres" | "meter" | "meters" => Self::Metres,
            "in" | "inch" | "inches" => Self::Inches,
            other => Self::Unknown(other.to_owned()),
        }
    }

    /// Canonical short label used in Part 21 emission and diagnostics.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Degrees => "degree".to_owned(),
            Self::Radians => "radian".to_owned(),
            Self::Millimetres => "mm".to_owned(),
            Self::Metres => "m".to_owned(),
            Self::Inches => "inch".to_owned(),
            Self::Unknown(raw) => raw.clone(),
        }
    }

    /// Returns `true` when the unit is unrecognized.
    pub(crate) fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(_))
    }

    /// Converts an angular value to radians, returning `None` for linear or unknown units.
    pub(crate) fn to_radians(&self, value: f64) -> Option<f64> {
        match self {
            Self::Radians => Some(value),
            Self::Degrees => Some(value.to_radians()),
            Self::Millimetres | Self::Metres | Self::Inches | Self::Unknown(_) => None,
        }
    }

    /// Converts a linear value to millimetres, returning `None` for angular or unknown units.
    pub(crate) fn to_mm(&self, value: f64) -> Option<f64> {
        use cadmpeg_ir::design::units::UnitSymbol::{In, M};
        match self {
            Self::Millimetres => Some(value),
            Self::Metres => Some(value * M.canonical().0),
            Self::Inches => Some(value * In.canonical().0),
            Self::Degrees | Self::Radians | Self::Unknown(_) => None,
        }
    }

    /// Converts a value in this unit into `target` if both belong to the same quantity.
    #[cfg(test)]
    pub(crate) fn convert_to(&self, value: f64, target: &Self) -> Option<f64> {
        use cadmpeg_ir::design::units::UnitSymbol::{In, M};
        if self == target && !self.is_unknown() {
            return Some(value);
        }
        if let Some(rad) = self.to_radians(value) {
            return match target {
                Self::Radians => Some(rad),
                Self::Degrees => Some(rad.to_degrees()),
                _ => None,
            };
        }
        if let Some(mm) = self.to_mm(value) {
            return match target {
                Self::Millimetres => Some(mm),
                Self::Metres => Some(mm / M.canonical().0),
                Self::Inches => Some(mm / In.canonical().0),
                _ => None,
            };
        }
        None
    }
}

/// Kinematic joint classification covering AP242 low-order, high-order, coupled, and rigid pairs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub(crate) enum StepJointKind {
    Revolute,
    Prismatic,
    Cylindrical,
    Spherical,
    Planar,
    Universal,
    Screw,
    Gear,
    RackAndPinion,
    Coupled,
    Rigid,
    Contact,
    Unsupported(String),
}

impl StepJointKind {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Revolute => "revolute".to_owned(),
            Self::Prismatic => "prismatic".to_owned(),
            Self::Cylindrical => "cylindrical".to_owned(),
            Self::Spherical => "spherical".to_owned(),
            Self::Planar => "planar".to_owned(),
            Self::Universal => "universal".to_owned(),
            Self::Screw => "screw".to_owned(),
            Self::Gear => "gear".to_owned(),
            Self::RackAndPinion => "rack_and_pinion".to_owned(),
            Self::Coupled => "coupled".to_owned(),
            Self::Rigid => "rigid".to_owned(),
            Self::Contact => "contact".to_owned(),
            Self::Unsupported(name) => name.clone(),
        }
    }

    pub(crate) fn parse_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "revolute" | "revolute_pair" | "revolute_pair_with_range" => Self::Revolute,
            "prismatic" | "prismatic_pair" | "prismatic_pair_with_range" => Self::Prismatic,
            "cylindrical" | "cylindrical_pair" | "cylindrical_pair_with_range" => Self::Cylindrical,
            "spherical" | "spherical_pair" | "spherical_pair_with_range" => Self::Spherical,
            "planar" | "planar_pair" | "planar_pair_with_range" => Self::Planar,
            "universal" | "universal_pair" | "universal_pair_with_range" => Self::Universal,
            "screw" | "screw_pair" | "screw_pair_with_range" => Self::Screw,
            "gear" | "gear_pair" | "gear_pair_with_range" => Self::Gear,
            "rack_and_pinion" | "rack_and_pinion_pair" | "rack_and_pinion_pair_with_range" => {
                Self::RackAndPinion
            }
            "coupled" | "low_order_kinematic_pair_with_motion_coupling" => Self::Coupled,
            "rigid" | "fixed" | "fully_constrained_pair" | "rigid_link_pair" => Self::Rigid,
            "contact" | "high_order_kinematic_pair" | "rolling_surface_pair" | "surface_pair" => {
                Self::Contact
            }
            other => Self::Unsupported(other.to_owned()),
        }
    }

    pub(crate) fn expects_angular(&self) -> bool {
        matches!(self, Self::Revolute | Self::Spherical | Self::Universal)
    }

    pub(crate) fn expects_linear(&self) -> bool {
        matches!(self, Self::Prismatic)
    }
}

/// Assembly mating constraint classification.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "name", rename_all = "snake_case")]
pub(crate) enum StepMatingConstraintKind {
    Coincident,
    Concentric,
    Parallel,
    Perpendicular,
    Distance,
    Angle,
    Contact,
    Fixed,
    Other(String),
}

impl StepMatingConstraintKind {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Coincident => "coincident".to_owned(),
            Self::Concentric => "concentric".to_owned(),
            Self::Parallel => "parallel".to_owned(),
            Self::Perpendicular => "perpendicular".to_owned(),
            Self::Distance => "distance".to_owned(),
            Self::Angle => "angle".to_owned(),
            Self::Contact => "contact".to_owned(),
            Self::Fixed => "fixed".to_owned(),
            Self::Other(raw) => raw.clone(),
        }
    }

    pub(crate) fn parse_label(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "coincident" | "incidence" | "incidence_assembly_constraint" => Self::Coincident,
            "concentric" | "coaxial" | "coaxial_assembly_constraint" => Self::Concentric,
            "parallel" | "parallel_assembly_constraint" => Self::Parallel,
            "perpendicular" | "perpendicular_assembly_constraint" => Self::Perpendicular,
            "distance" | "surface_distance_assembly_constraint_with_dimension" => Self::Distance,
            "angle" | "angle_assembly_constraint_with_dimension" => Self::Angle,
            "contact" => Self::Contact,
            "fixed" | "fixed_constituent_assembly_constraint" => Self::Fixed,
            other => Self::Other(other.to_owned()),
        }
    }
}

/// ISO 10303-4442 Domain Model XML schema family (distinct from AP242 Part 21 edition).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepDomainModelFamily {
    /// Editions 1 and 2 (`DomainModel.xsd` ed-1 and ed-2 are byte-identical).
    Dm1To2,
    /// Editions 3 and 4 (`ActuatedPair` with mandatory `Name` before axis children).
    Dm3To4,
    /// Edition 5 (`ActuatedDirection` with `ActuationAlongOrAroundAxis`, `Direction`, `Name`).
    Dm5,
}

impl StepDomainModelFamily {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Dm1To2 => "dm-1-2",
            Self::Dm3To4 => "dm-3-4",
            Self::Dm5 => "dm-5",
        }
    }

    pub(crate) fn parse_label(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "dm-1-2" | "dm1" | "dm2" | "10303-4442-ed-1" | "10303-4442-ed-2" => Some(Self::Dm1To2),
            "dm-3-4" | "dm3" | "dm4" | "10303-4442-ed-3" | "10303-4442-ed-4" => Some(Self::Dm3To4),
            "dm-5" | "dm5" | "10303-4442-ed-5" => Some(Self::Dm5),
            _ => None,
        }
    }
}

/// Local coordinate axis for actuation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepActuationAxis {
    X,
    Y,
    Z,
}

impl StepActuationAxis {
    #[cfg(test)]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
        }
    }
}

/// Actuation kinematic degree-of-freedom kind (strictly separates rotation from translation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepActuationKind {
    Rotation,
    Translation,
}

impl StepActuationKind {
    #[cfg(test)]
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Rotation => "rotation",
            Self::Translation => "translation",
        }
    }

    pub(crate) fn from_token(token: &str) -> Option<(Self, StepActuationAxis)> {
        match token.trim() {
            "Rx" => Some((Self::Rotation, StepActuationAxis::X)),
            "Ry" => Some((Self::Rotation, StepActuationAxis::Y)),
            "Rz" => Some((Self::Rotation, StepActuationAxis::Z)),
            "Tx" => Some((Self::Translation, StepActuationAxis::X)),
            "Ty" => Some((Self::Translation, StepActuationAxis::Y)),
            "Tz" => Some((Self::Translation, StepActuationAxis::Z)),
            _ => None,
        }
    }

    pub(crate) fn token(self, axis: StepActuationAxis) -> &'static str {
        match (self, axis) {
            (Self::Rotation, StepActuationAxis::X) => "Rx",
            (Self::Rotation, StepActuationAxis::Y) => "Ry",
            (Self::Rotation, StepActuationAxis::Z) => "Rz",
            (Self::Translation, StepActuationAxis::X) => "Tx",
            (Self::Translation, StepActuationAxis::Y) => "Ty",
            (Self::Translation, StepActuationAxis::Z) => "Tz",
        }
    }
}

/// Explicit actuation direction value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepActuationDirection {
    PositiveOnly,
    NegativeOnly,
    Bidirectional,
    /// Explicitly declared `unactuated` (strictly distinct from `Absent`).
    ExplicitUnactuated,
}

impl StepActuationDirection {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::PositiveOnly => "positive_only",
            Self::NegativeOnly => "negative_only",
            Self::Bidirectional => "bidirectional",
            Self::ExplicitUnactuated => "unactuated",
        }
    }

    pub(crate) fn parse_label(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "positive_only" => Some(Self::PositiveOnly),
            "negative_only" => Some(Self::NegativeOnly),
            "bidirectional" => Some(Self::Bidirectional),
            "unactuated" => Some(Self::ExplicitUnactuated),
            _ => None,
        }
    }
}

/// Distinguishes an omitted actuation direction from an explicitly unactuated direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "state", content = "value", rename_all = "snake_case")]
pub(crate) enum StepActuationDirectionState {
    Absent,
    Specified(StepActuationDirection),
}

impl StepActuationDirectionState {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Specified(dir) => dir.label(),
        }
    }

    pub(crate) fn parse_label(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("absent") {
            return Some(Self::Absent);
        }
        StepActuationDirection::parse_label(trimmed).map(Self::Specified)
    }
}

cadmpeg_core::named_optional_field!(deserialize_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_owning_joint_id, String, "owning_joint_id");
cadmpeg_core::named_optional_field!(deserialize_occurrence_id, String, "occurrence_id");
cadmpeg_core::named_optional_field!(
    deserialize_schema_family,
    StepDomainModelFamily,
    "schema_family"
);
cadmpeg_core::named_optional_field!(deserialize_product_id, String, "product_id");
cadmpeg_core::named_optional_field!(
    deserialize_parent_occurrence_id,
    String,
    "parent_occurrence_id"
);
cadmpeg_core::named_optional_field!(deserialize_lower, f64, "lower");
cadmpeg_core::named_optional_field!(deserialize_upper, f64, "upper");
cadmpeg_core::named_optional_field!(deserialize_ratio, f64, "ratio");
cadmpeg_core::named_optional_field!(deserialize_pitch_mm, f64, "pitch_mm");
cadmpeg_core::named_optional_field!(deserialize_restriction, String, "restriction");
cadmpeg_core::named_optional_field!(deserialize_first_link_id, String, "first_link_id");
cadmpeg_core::named_optional_field!(deserialize_second_link_id, String, "second_link_id");
cadmpeg_core::named_optional_field!(
    deserialize_first_occurrence_id,
    String,
    "first_occurrence_id"
);
cadmpeg_core::named_optional_field!(
    deserialize_second_occurrence_id,
    String,
    "second_occurrence_id"
);
cadmpeg_core::named_optional_field!(deserialize_limits, StepJointLimits, "limits");
cadmpeg_core::named_optional_field!(deserialize_coupling, StepJointCoupling, "coupling");
cadmpeg_core::named_optional_field!(
    deserialize_contact_geometry_ref,
    String,
    "contact_geometry_ref"
);
cadmpeg_core::named_optional_field!(deserialize_loop_id, String, "loop_id");
cadmpeg_core::named_optional_field!(deserialize_offset, f64, "offset");
cadmpeg_core::named_optional_field!(deserialize_unit, StepJointUnit, "unit");
cadmpeg_core::named_optional_field!(deserialize_positive_sense, f64, "positive_sense");
cadmpeg_core::named_optional_field!(deserialize_target_joint_id, String, "target_joint_id");
cadmpeg_core::named_optional_field!(deserialize_target_link_id, String, "target_link_id");

/// One ISO 10303-4442 Domain Model XML actuation declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepXmlActuationRecord {
    pub(crate) uid: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub(crate) name: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owning_joint_id"
    )]
    pub(crate) owning_joint_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_id"
    )]
    pub(crate) occurrence_id: Option<String>,
    pub(crate) kind: StepActuationKind,
    pub(crate) axis: StepActuationAxis,
    pub(crate) direction: StepActuationDirectionState,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_schema_family"
    )]
    pub(crate) schema_family: Option<StepDomainModelFamily>,
}

/// Validation failure returned by Domain Model XML actuation validation or emission.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepXmlActuationError {
    pub(crate) path: String,
    pub(crate) message: String,
}

/// Named marker point attached to an occurrence in local coordinates (millimetres).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepMarkerPoint {
    pub(crate) name: String,
    pub(crate) local_position_mm: [f64; 3],
    pub(crate) unit: StepJointUnit,
}

/// Occurrence entry participating in kinematics or assembly constraints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepKinematicOccurrence {
    pub(crate) occurrence_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_product_id"
    )]
    pub(crate) product_id: Option<String>,
    pub(crate) label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_parent_occurrence_id"
    )]
    pub(crate) parent_occurrence_id: Option<String>,
    /// Row-major 4×4 rigid transform in millimetres relative to parent frame.
    pub(crate) placement: [f64; 16],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) markers: Vec<StepMarkerPoint>,
}

/// Kinematic link binding an occurrence into a mechanism structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepKinematicLink {
    pub(crate) link_id: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_id"
    )]
    pub(crate) occurrence_id: Option<String>,
    pub(crate) is_ground: bool,
}

/// Lower and upper joint travel limits in the declared unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepJointLimits {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lower"
    )]
    pub(crate) lower: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_upper"
    )]
    pub(crate) upper: Option<f64>,
    pub(crate) unit: StepJointUnit,
}

/// Coupling metadata for gear, rack-and-pinion, screw, or coupled joints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepJointCoupling {
    pub(crate) coupling_kind: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ratio"
    )]
    pub(crate) ratio: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_pitch_mm"
    )]
    pub(crate) pitch_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) coupled_joint_ids: Vec<String>,
    pub(crate) supported: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_restriction"
    )]
    pub(crate) restriction: Option<String>,
}

/// Kinematic joint with explicit participants, attachment frames, sense, units, limits, and couplings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepKinematicJoint {
    pub(crate) joint_id: String,
    pub(crate) name: String,
    pub(crate) kind: StepJointKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_link_id"
    )]
    pub(crate) first_link_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_link_id"
    )]
    pub(crate) second_link_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_occurrence_id"
    )]
    pub(crate) first_occurrence_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_occurrence_id"
    )]
    pub(crate) second_occurrence_id: Option<String>,
    /// Row-major 4×4 placement of the joint frame inside the first link frame (mm).
    pub(crate) pair_placement_in_first_link: [f64; 16],
    /// Row-major 4×4 placement of the joint frame inside the second link frame (mm).
    pub(crate) pair_placement_in_second_link: [f64; 16],
    /// Joint axis vector expressed in the joint frame (default `+Z`).
    pub(crate) axis: [f64; 3],
    /// Positive sense multiplier (`+1.0` or `-1.0`).
    pub(crate) positive_sense: f64,
    pub(crate) value_unit: StepJointUnit,
    /// Reference configuration value (kept strictly separate from sampled/named poses).
    pub(crate) reference_value: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_limits"
    )]
    pub(crate) limits: Option<StepJointLimits>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_coupling"
    )]
    pub(crate) coupling: Option<StepJointCoupling>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_contact_geometry_ref"
    )]
    pub(crate) contact_geometry_ref: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_loop_id"
    )]
    pub(crate) loop_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) actuation_uids: Vec<String>,
}

/// Closed or open kinematic loop referencing joint IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepKinematicLoop {
    pub(crate) loop_id: String,
    pub(crate) name: String,
    pub(crate) joint_ids: Vec<String>,
    pub(crate) is_closed: bool,
}

/// Assembly mating constraint between two explicit occurrences and reference geometry paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepAssemblyConstraint {
    pub(crate) constraint_id: String,
    pub(crate) name: String,
    pub(crate) kind: StepMatingConstraintKind,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_occurrence_id"
    )]
    pub(crate) first_occurrence_id: Option<String>,
    pub(crate) first_ref_geometry: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_occurrence_id"
    )]
    pub(crate) second_occurrence_id: Option<String>,
    pub(crate) second_ref_geometry: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_offset"
    )]
    pub(crate) offset: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unit"
    )]
    pub(crate) unit: Option<StepJointUnit>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_positive_sense"
    )]
    pub(crate) positive_sense: Option<f64>,
}

/// Joint value entry within a named or sampled pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepJointPoseValue {
    pub(crate) joint_id: String,
    pub(crate) value: f64,
    pub(crate) unit: StepJointUnit,
}

/// Named or sampled mechanism configuration (`MECHANISM_STATE_REPRESENTATION`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepMechanismPose {
    pub(crate) pose_id: String,
    pub(crate) name: String,
    /// `true` for the reference configuration; `false` for named/sampled poses.
    pub(crate) is_reference: bool,
    pub(crate) joint_values: Vec<StepJointPoseValue>,
}

/// Single time-indexed sample in a motion trajectory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepMotionSample {
    pub(crate) time_s: f64,
    pub(crate) value: f64,
    pub(crate) unit: StepJointUnit,
}

/// Time-indexed motion trajectory (`LINK_MOTION_RELATIONSHIP` / `INTERPOLATED_CONFIGURATION_SEQUENCE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepMotionTrajectory {
    pub(crate) motion_id: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_joint_id"
    )]
    pub(crate) target_joint_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_link_id"
    )]
    pub(crate) target_link_id: Option<String>,
    pub(crate) interpolation: String,
    pub(crate) samples: Vec<StepMotionSample>,
}

/// Structured diagnostic naming the affected path and restriction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepKinematicsDiagnostic {
    pub(crate) code: String,
    pub(crate) affected_path: String,
    pub(crate) restriction: String,
    pub(crate) message: String,
}

/// Canonical container stored under `native.step.kinematics`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepKinematicsRecord {
    pub(crate) id: Identity,
    pub(crate) scope: String,
    pub(crate) occurrences: Vec<StepKinematicOccurrence>,
    pub(crate) links: Vec<StepKinematicLink>,
    pub(crate) joints: Vec<StepKinematicJoint>,
    pub(crate) loops: Vec<StepKinematicLoop>,
    pub(crate) constraints: Vec<StepAssemblyConstraint>,
    pub(crate) poses: Vec<StepMechanismPose>,
    pub(crate) motions: Vec<StepMotionTrajectory>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) xml_actuations: Vec<StepXmlActuationRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepKinematicsDiagnostic>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) schema_mismatch: bool,
}

impl StepKinematicsRecord {
    /// Returns `true` when there are no material kinematic, constraint, pose, motion, or actuation entries.
    pub(crate) fn is_empty(&self) -> bool {
        self.links.is_empty()
            && self.joints.is_empty()
            && self.loops.is_empty()
            && self.constraints.is_empty()
            && self.poses.is_empty()
            && self.motions.is_empty()
            && self.xml_actuations.is_empty()
    }
}

/// Row-major 4×4 identity matrix.
pub(crate) const fn mat4_identity() -> [f64; 16] {
    [
        1.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, //
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// Row-major 4×4 translation matrix.
#[cfg(test)]
pub(crate) const fn mat4_translation(t: [f64; 3]) -> [f64; 16] {
    [
        1.0, 0.0, 0.0, t[0], //
        0.0, 1.0, 0.0, t[1], //
        0.0, 0.0, 1.0, t[2], //
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// Row-major 4×4 matrix multiplication `a * b`.
#[cfg(test)]
pub(crate) fn mat4_mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut out = [0.0; 16];
    for r in 0_usize..4 {
        for c in 0_usize..4 {
            let mut sum = 0.0;
            for k in 0_usize..4 {
                if let (Some(ai), Some(bi)) = (
                    r.checked_mul(4).and_then(|base| base.checked_add(k)),
                    k.checked_mul(4).and_then(|base| base.checked_add(c)),
                ) {
                    sum += a[ai] * b[bi];
                }
            }
            if let Some(oi) = r.checked_mul(4).and_then(|base| base.checked_add(c)) {
                out[oi] = sum;
            }
        }
    }
    out
}

/// Transforms a 3D point by a row-major 4×4 affine matrix.
#[cfg(test)]
pub(crate) fn mat4_transform_point(m: &[f64; 16], p: [f64; 3]) -> [f64; 3] {
    [
        m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3],
        m[4] * p[0] + m[5] * p[1] + m[6] * p[2] + m[7],
        m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11],
    ]
}

/// Rigid inverse of a row-major 4×4 orthonormal transform matrix.
#[cfg(test)]
pub(crate) fn mat4_inverse_rigid(m: &[f64; 16]) -> [f64; 16] {
    let tx = m[3];
    let ty = m[7];
    let tz = m[11];
    [
        m[0],
        m[4],
        m[8],
        -(m[0] * tx + m[4] * ty + m[8] * tz),
        m[1],
        m[5],
        m[9],
        -(m[1] * tx + m[5] * ty + m[9] * tz),
        m[2],
        m[6],
        m[10],
        -(m[2] * tx + m[6] * ty + m[10] * tz),
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

#[cfg(test)]
const AXIS_NORM_EPS: f64 = 1e-12;

/// Rotation matrix about an arbitrary unit axis.
#[cfg(test)]
pub(crate) fn mat4_rotation_about_axis(axis: [f64; 3], angle_rad: f64) -> [f64; 16] {
    let norm = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    let unit = if norm > AXIS_NORM_EPS {
        cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
            axis[0] / norm,
            axis[1] / norm,
            axis[2] / norm,
        ))
        .unwrap_or(cadmpeg_ir::scalar::UnitVector3::Z_AXIS)
    } else {
        cadmpeg_ir::scalar::UnitVector3::Z_AXIS
    };
    let rows = cadmpeg_ir::transform::Turn::new(unit, angle_rad)
        .transform(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
        .map_or(cadmpeg_ir::transform::Transform::identity(), Into::into)
        .affine_rows();
    [
        rows[0][0], rows[0][1], rows[0][2], 0.0, rows[1][0], rows[1][1], rows[1][2], 0.0,
        rows[2][0], rows[2][1], rows[2][2], 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

/// Canonicalizes all collections in `record` so ordering is independent of Part 21 or XML record order.
pub(crate) fn canonicalize_record(record: &mut StepKinematicsRecord) {
    for occ in &mut record.occurrences {
        occ.markers.sort_by(|a, b| a.name.cmp(&b.name));
    }
    record
        .occurrences
        .sort_by(|a, b| a.occurrence_id.cmp(&b.occurrence_id));
    record.links.sort_by(|a, b| a.link_id.cmp(&b.link_id));
    for joint in &mut record.joints {
        joint.actuation_uids.sort();
        joint.actuation_uids.dedup();
        if let Some(coupling) = &mut joint.coupling {
            coupling.coupled_joint_ids.sort();
            coupling.coupled_joint_ids.dedup();
        }
    }
    record.joints.sort_by(|a, b| a.joint_id.cmp(&b.joint_id));
    record.loops.sort_by(|a, b| a.loop_id.cmp(&b.loop_id));
    record
        .constraints
        .sort_by(|a, b| a.constraint_id.cmp(&b.constraint_id));
    for pose in &mut record.poses {
        pose.joint_values
            .sort_by(|a, b| a.joint_id.cmp(&b.joint_id));
    }
    record.poses.sort_by(|a, b| a.pose_id.cmp(&b.pose_id));
    for motion in &mut record.motions {
        motion.samples.sort_by(|a, b| a.time_s.total_cmp(&b.time_s));
    }
    record.motions.sort_by(|a, b| a.motion_id.cmp(&b.motion_id));
    record.xml_actuations.sort_by(|a, b| {
        (
            &a.owning_joint_id,
            &a.occurrence_id,
            &a.name,
            a.kind,
            a.axis,
            &a.uid,
        )
            .cmp(&(
                &b.owning_joint_id,
                &b.occurrence_id,
                &b.name,
                b.kind,
                b.axis,
                &b.uid,
            ))
    });
    record.diagnostics.sort_by(|a, b| {
        (&a.code, &a.affected_path, &a.message).cmp(&(&b.code, &b.affected_path, &b.message))
    });
    record.diagnostics.dedup();
}

/// Validates kinematic invariants, returning structured diagnostics without mutating static placements.
pub(crate) fn validate_kinematics(record: &StepKinematicsRecord) -> Vec<StepKinematicsDiagnostic> {
    let mut diags: Vec<StepKinematicsDiagnostic> = Vec::new();
    let occ_ids: BTreeSet<&str> = record
        .occurrences
        .iter()
        .map(|o| o.occurrence_id.as_str())
        .collect();
    let link_ids: BTreeSet<&str> = record.links.iter().map(|l| l.link_id.as_str()).collect();
    let joint_ids: BTreeSet<&str> = record.joints.iter().map(|j| j.joint_id.as_str()).collect();

    if record.schema_mismatch {
        diags.push(StepKinematicsDiagnostic {
            code: "kinematics.schema-mismatch".to_owned(),
            affected_path: format!("KINEMATICS({})", record.scope),
            restriction: "declared schema lacks AP242 kinematic/constraint entities".to_owned(),
            message: format!(
                "kinematic or assembly constraint entities appear in '{}' under a declared schema that lacks them",
                record.scope
            ),
        });
    }

    for occ in &record.occurrences {
        for marker in &occ.markers {
            if marker.unit.is_unknown() {
                let path = format!("occurrence:{}/marker:{}", occ.occurrence_id, marker.name);
                diags.push(StepKinematicsDiagnostic {
                    code: "kinematics.unknown-unit".to_owned(),
                    affected_path: path.clone(),
                    restriction: format!("unknown unit '{}'", marker.unit.label()),
                    message: format!("unknown unit '{}' on {path}", marker.unit.label()),
                });
            }
        }
    }

    for joint in &record.joints {
        let path = format!("joint:{}", joint.joint_id);
        let first_link_ok = joint
            .first_link_id
            .as_deref()
            .is_some_and(|id| link_ids.contains(id));
        let second_link_ok = joint
            .second_link_id
            .as_deref()
            .is_some_and(|id| link_ids.contains(id));
        let first_occ_ok = joint
            .first_occurrence_id
            .as_deref()
            .is_some_and(|id| occ_ids.contains(id));
        let second_occ_ok = joint
            .second_occurrence_id
            .as_deref()
            .is_some_and(|id| occ_ids.contains(id));

        if (!first_link_ok && !first_occ_ok) || (!second_link_ok && !second_occ_ok) {
            let missing_side = if !first_link_ok && !first_occ_ok {
                "first endpoint"
            } else {
                "second endpoint"
            };
            diags.push(StepKinematicsDiagnostic {
                code: "kinematics.missing-endpoint".to_owned(),
                affected_path: path.clone(),
                restriction: format!("missing {missing_side}; static placements remain usable"),
                message: format!(
                    "{path} is missing its {missing_side}; joint did not survive while unambiguous static placements remain usable"
                ),
            });
        }

        if joint.value_unit.is_unknown() {
            diags.push(StepKinematicsDiagnostic {
                code: "kinematics.unknown-unit".to_owned(),
                affected_path: path.clone(),
                restriction: format!("unknown joint unit '{}'", joint.value_unit.label()),
                message: format!(
                    "{path} declares unknown unit '{}'",
                    joint.value_unit.label()
                ),
            });
        } else if (joint.kind.expects_angular() && joint.value_unit.to_radians(1.0).is_none())
            || (joint.kind.expects_linear() && joint.value_unit.to_mm(1.0).is_none())
        {
            diags.push(StepKinematicsDiagnostic {
                code: "kinematics.unknown-unit".to_owned(),
                affected_path: path.clone(),
                restriction: format!(
                    "unit '{}' does not match joint kind '{}'",
                    joint.value_unit.label(),
                    joint.kind.label()
                ),
                message: format!(
                    "{path} has incompatible unit '{}' for '{}' joint",
                    joint.value_unit.label(),
                    joint.kind.label()
                ),
            });
        }

        if let Some(limits) = &joint.limits {
            if limits.unit.is_unknown() {
                diags.push(StepKinematicsDiagnostic {
                    code: "kinematics.unknown-unit".to_owned(),
                    affected_path: format!("{path}/limits"),
                    restriction: format!("unknown limit unit '{}'", limits.unit.label()),
                    message: format!(
                        "{path}/limits declares unknown unit '{}'",
                        limits.unit.label()
                    ),
                });
            }
        }

        if let StepJointKind::Unsupported(ref raw) = joint.kind {
            diags.push(StepKinematicsDiagnostic {
                code: "kinematics.unsupported-coupling".to_owned(),
                affected_path: path.clone(),
                restriction: format!("unsupported joint kind '{raw}'"),
                message: format!("{path} uses unsupported joint kind '{raw}'"),
            });
        }

        if let Some(coupling) = &joint.coupling {
            if !coupling.supported {
                let reason = coupling.restriction.clone().unwrap_or_else(|| {
                    format!("unsupported coupling '{}'", coupling.coupling_kind)
                });
                diags.push(StepKinematicsDiagnostic {
                    code: "kinematics.unsupported-coupling".to_owned(),
                    affected_path: path.clone(),
                    restriction: reason.clone(),
                    message: format!("{path} coupling restriction: {reason}"),
                });
            }
        }
    }

    for kin_loop in &record.loops {
        let missing: Vec<&str> = kin_loop
            .joint_ids
            .iter()
            .map(String::as_str)
            .filter(|id| !joint_ids.contains(id))
            .collect();
        if !missing.is_empty() || (kin_loop.is_closed && kin_loop.joint_ids.len() < 2) {
            let path = format!("loop:{}", kin_loop.loop_id);
            diags.push(StepKinematicsDiagnostic {
                code: "kinematics.loop-unresolved".to_owned(),
                affected_path: path.clone(),
                restriction: if missing.is_empty() {
                    "closed loop requires at least two joints".to_owned()
                } else {
                    format!("missing joints: {}", missing.join(", "))
                },
                message: format!(
                    "{path} could not be resolved ({})",
                    if missing.is_empty() {
                        "fewer than two joints".to_owned()
                    } else {
                        format!("missing {}", missing.join(", "))
                    }
                ),
            });
        }
    }

    for constraint in &record.constraints {
        let path = format!("constraint:{}", constraint.constraint_id);
        let first_ok = constraint
            .first_occurrence_id
            .as_deref()
            .is_some_and(|id| occ_ids.contains(id));
        let second_ok = constraint
            .second_occurrence_id
            .as_deref()
            .is_some_and(|id| occ_ids.contains(id));
        if !first_ok || !second_ok {
            diags.push(StepKinematicsDiagnostic {
                code: "kinematics.constraint-incomplete".to_owned(),
                affected_path: path.clone(),
                restriction: "missing occurrence endpoint".to_owned(),
                message: format!("{path} is missing one or more occurrence endpoints"),
            });
        }
        if let Some(unit) = &constraint.unit {
            if unit.is_unknown() {
                diags.push(StepKinematicsDiagnostic {
                    code: "kinematics.unknown-unit".to_owned(),
                    affected_path: path.clone(),
                    restriction: format!("unknown constraint unit '{}'", unit.label()),
                    message: format!("{path} declares unknown unit '{}'", unit.label()),
                });
            }
        }
    }

    for motion in &record.motions {
        let path = format!("motion:{}", motion.motion_id);
        if let Some(jid) = &motion.target_joint_id {
            if !joint_ids.contains(jid.as_str()) {
                diags.push(StepKinematicsDiagnostic {
                    code: "kinematics.motion-unrepresentable".to_owned(),
                    affected_path: path.clone(),
                    restriction: format!("target joint '{jid}' not found"),
                    message: format!("{path} references missing joint '{jid}'"),
                });
            }
        }
        if let Some(lid) = &motion.target_link_id {
            if !link_ids.contains(lid.as_str()) {
                diags.push(StepKinematicsDiagnostic {
                    code: "kinematics.motion-unrepresentable".to_owned(),
                    affected_path: path.clone(),
                    restriction: format!("target link '{lid}' not found"),
                    message: format!("{path} references missing link '{lid}'"),
                });
            }
        }
        for sample in &motion.samples {
            if sample.unit.is_unknown() {
                diags.push(StepKinematicsDiagnostic {
                    code: "kinematics.unknown-unit".to_owned(),
                    affected_path: path.clone(),
                    restriction: format!("unknown sample unit '{}'", sample.unit.label()),
                    message: format!(
                        "{path} has sample at t={} with unknown unit '{}'",
                        sample.time_s,
                        sample.unit.label()
                    ),
                });
            }
        }
    }

    for act in &record.xml_actuations {
        if act.schema_family == Some(StepDomainModelFamily::Dm3To4)
            && act.name.as_deref().is_none_or(str::is_empty)
        {
            let path = format!("actuation:{}", act.uid);
            diags.push(StepKinematicsDiagnostic {
                code: "kinematics.unsupported-actuation".to_owned(),
                affected_path: path.clone(),
                restriction: "DM 3-4 requires Name before axis element".to_owned(),
                message: format!("{path} omits Name required by ISO 10303-4442 DM 3-4"),
            });
        }
    }

    diags.sort_by(|a, b| {
        (&a.code, &a.affected_path, &a.message).cmp(&(&b.code, &b.affected_path, &b.message))
    });
    diags.dedup();
    diags
}

/// Resolves an occurrence's unambiguous static world placement in parent frame by walking
/// `parent_occurrence_id`, even when joints fail validation.
#[cfg(test)]
pub(crate) fn resolve_static_occurrence_placement(
    record: &StepKinematicsRecord,
    occurrence_id: &str,
) -> Option<[f64; 16]> {
    let by_id: BTreeMap<&str, &StepKinematicOccurrence> = record
        .occurrences
        .iter()
        .map(|o| (o.occurrence_id.as_str(), o))
        .collect();
    let mut visited = BTreeSet::new();
    let mut current = by_id.get(occurrence_id).copied()?;
    let mut acc = current.placement;
    visited.insert(current.occurrence_id.as_str());
    while let Some(parent_id) = current.parent_occurrence_id.as_deref() {
        if !visited.insert(parent_id) {
            return None;
        }
        let parent = by_id.get(parent_id).copied()?;
        acc = mat4_mul(&parent.placement, &acc);
        current = parent;
    }
    Some(acc)
}

/// Pure helper that updates ONLY the target occurrence's static placement matrix without
/// mutating joint definitions, reference values, or named/sampled poses.
#[cfg(test)]
pub(crate) fn edit_occurrence_placement(
    record: &mut StepKinematicsRecord,
    occurrence_id: &str,
    new_placement: [f64; 16],
) -> Result<(), String> {
    let Some(occ) = record
        .occurrences
        .iter_mut()
        .find(|o| o.occurrence_id == occurrence_id)
    else {
        return Err(format!("occurrence '{occurrence_id}' not found"));
    };
    occ.placement = new_placement;
    Ok(())
}

/// Evaluates a fixed marker position in the parent frame using only static occurrence placements.
#[cfg(test)]
pub(crate) fn evaluate_fixed_marker_in_parent(
    record: &StepKinematicsRecord,
    occurrence_id: &str,
    marker_name: &str,
) -> Result<[f64; 3], StepKinematicsDiagnostic> {
    let occ = record
        .occurrences
        .iter()
        .find(|o| o.occurrence_id == occurrence_id)
        .ok_or_else(|| StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: format!("occurrence:{occurrence_id}"),
            restriction: "occurrence not found".to_owned(),
            message: format!("occurrence '{occurrence_id}' not found"),
        })?;
    let marker = occ
        .markers
        .iter()
        .find(|m| m.name == marker_name)
        .ok_or_else(|| StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: format!("occurrence:{occurrence_id}/marker:{marker_name}"),
            restriction: "marker not found".to_owned(),
            message: format!("marker '{marker_name}' not found on occurrence '{occurrence_id}'"),
        })?;
    if marker.unit.is_unknown() {
        return Err(StepKinematicsDiagnostic {
            code: "kinematics.unknown-unit".to_owned(),
            affected_path: format!("occurrence:{occurrence_id}/marker:{marker_name}"),
            restriction: format!("unknown unit '{}'", marker.unit.label()),
            message: format!(
                "marker '{marker_name}' has unknown unit '{}'",
                marker.unit.label()
            ),
        });
    }
    let world = resolve_static_occurrence_placement(record, occurrence_id).ok_or_else(|| {
        StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: format!("occurrence:{occurrence_id}"),
            restriction: "parent placement chain could not be resolved".to_owned(),
            message: format!("placement chain for '{occurrence_id}' could not be resolved"),
        }
    })?;
    Ok(mat4_transform_point(&world, marker.local_position_mm))
}

/// Evaluates a single-joint direct kinematic marker position in the parent frame (NO general solver).
#[cfg(test)]
pub(crate) fn evaluate_marker_at_joint_value(
    record: &StepKinematicsRecord,
    joint_id: &str,
    marker_occurrence_id: &str,
    marker_name: &str,
    joint_value: f64,
    value_unit: &StepJointUnit,
) -> Result<[f64; 3], StepKinematicsDiagnostic> {
    let path = format!("joint:{joint_id}");
    let joint = record
        .joints
        .iter()
        .find(|j| j.joint_id == joint_id)
        .ok_or_else(|| StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: path.clone(),
            restriction: "joint not found".to_owned(),
            message: format!("joint '{joint_id}' not found"),
        })?;

    if value_unit.is_unknown() {
        return Err(StepKinematicsDiagnostic {
            code: "kinematics.unknown-unit".to_owned(),
            affected_path: path,
            restriction: format!("unknown value unit '{}'", value_unit.label()),
            message: format!(
                "joint '{joint_id}' given unknown unit '{}'",
                value_unit.label()
            ),
        });
    }

    if let Some(coupling) = &joint.coupling {
        if !coupling.supported {
            let reason = coupling
                .restriction
                .clone()
                .unwrap_or_else(|| format!("unsupported coupling '{}'", coupling.coupling_kind));
            return Err(StepKinematicsDiagnostic {
                code: "kinematics.unsupported-coupling".to_owned(),
                affected_path: path,
                restriction: reason.clone(),
                message: format!("joint '{joint_id}' cannot be evaluated: {reason}"),
            });
        }
    }

    let first_occ_id = joint
        .first_occurrence_id
        .as_deref()
        .or_else(|| {
            joint.first_link_id.as_deref().and_then(|lid| {
                record
                    .links
                    .iter()
                    .find(|l| l.link_id == lid)
                    .and_then(|l| l.occurrence_id.as_deref())
            })
        })
        .ok_or_else(|| StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: path.clone(),
            restriction: "missing first endpoint; static placements remain usable".to_owned(),
            message: format!("joint '{joint_id}' is missing its first endpoint"),
        })?;

    let second_occ_id = joint
        .second_occurrence_id
        .as_deref()
        .or_else(|| {
            joint.second_link_id.as_deref().and_then(|lid| {
                record
                    .links
                    .iter()
                    .find(|l| l.link_id == lid)
                    .and_then(|l| l.occurrence_id.as_deref())
            })
        })
        .ok_or_else(|| StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: path.clone(),
            restriction: "missing second endpoint; static placements remain usable".to_owned(),
            message: format!("joint '{joint_id}' is missing its second endpoint"),
        })?;

    let first_world =
        resolve_static_occurrence_placement(record, first_occ_id).ok_or_else(|| {
            StepKinematicsDiagnostic {
                code: "kinematics.missing-endpoint".to_owned(),
                affected_path: path.clone(),
                restriction: format!("first occurrence '{first_occ_id}' missing"),
                message: format!(
                    "joint '{joint_id}' references missing occurrence '{first_occ_id}'"
                ),
            }
        })?;
    if resolve_static_occurrence_placement(record, second_occ_id).is_none() {
        return Err(StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: path.clone(),
            restriction: format!("second occurrence '{second_occ_id}' missing"),
            message: format!("joint '{joint_id}' references missing occurrence '{second_occ_id}'"),
        });
    }

    let marker_occ = record
        .occurrences
        .iter()
        .find(|o| o.occurrence_id == marker_occurrence_id)
        .ok_or_else(|| StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: format!("occurrence:{marker_occurrence_id}"),
            restriction: "marker occurrence not found".to_owned(),
            message: format!("marker occurrence '{marker_occurrence_id}' not found"),
        })?;
    let marker = marker_occ
        .markers
        .iter()
        .find(|m| m.name == marker_name)
        .ok_or_else(|| StepKinematicsDiagnostic {
            code: "kinematics.missing-endpoint".to_owned(),
            affected_path: format!("occurrence:{marker_occurrence_id}/marker:{marker_name}"),
            restriction: "marker not found".to_owned(),
            message: format!("marker '{marker_name}' not found on '{marker_occurrence_id}'"),
        })?;
    if marker.unit.is_unknown() {
        return Err(StepKinematicsDiagnostic {
            code: "kinematics.unknown-unit".to_owned(),
            affected_path: format!("occurrence:{marker_occurrence_id}/marker:{marker_name}"),
            restriction: format!("unknown marker unit '{}'", marker.unit.label()),
            message: format!(
                "marker '{marker_name}' has unknown unit '{}'",
                marker.unit.label()
            ),
        });
    }

    let joint_motion = match joint.kind {
        StepJointKind::Revolute => {
            let rad =
                value_unit
                    .to_radians(joint_value)
                    .ok_or_else(|| StepKinematicsDiagnostic {
                        code: "kinematics.unknown-unit".to_owned(),
                        affected_path: path.clone(),
                        restriction: format!(
                            "non-angular unit '{}' for revolute joint",
                            value_unit.label()
                        ),
                        message: format!("revolute joint '{joint_id}' requires an angular unit"),
                    })?;
            mat4_rotation_about_axis(joint.axis, rad * joint.positive_sense)
        }
        StepJointKind::Prismatic => {
            let mm = value_unit
                .to_mm(joint_value)
                .ok_or_else(|| StepKinematicsDiagnostic {
                    code: "kinematics.unknown-unit".to_owned(),
                    affected_path: path.clone(),
                    restriction: format!(
                        "non-linear unit '{}' for prismatic joint",
                        value_unit.label()
                    ),
                    message: format!("prismatic joint '{joint_id}' requires a linear unit"),
                })?;
            let d = mm * joint.positive_sense;
            mat4_translation([joint.axis[0] * d, joint.axis[1] * d, joint.axis[2] * d])
        }
        StepJointKind::Rigid => mat4_identity(),
        _ => {
            return Err(StepKinematicsDiagnostic {
                code: "kinematics.unsupported-coupling".to_owned(),
                affected_path: path,
                restriction: format!(
                    "direct single-joint evaluation does not solve '{}' joints",
                    joint.kind.label()
                ),
                message: format!(
                    "joint '{joint_id}' kind '{}' is not supported by single-joint evaluation",
                    joint.kind.label()
                ),
            });
        }
    };

    let inv_f2 = mat4_inverse_rigid(&joint.pair_placement_in_second_link);
    let p_joint = mat4_transform_point(&inv_f2, marker.local_position_mm);
    let p_moved = mat4_transform_point(&joint_motion, p_joint);
    let p_first = mat4_transform_point(&joint.pair_placement_in_first_link, p_moved);
    Ok(mat4_transform_point(&first_world, p_first))
}

/// Helper to read `<Name><CharacterString>...</CharacterString></Name>`.
#[cfg(test)]
fn parse_name_element(node: roxmltree::Node<'_, '_>) -> Result<String, String> {
    let char_str = node
        .children()
        .find(|c| c.is_element() && c.tag_name().name() == "CharacterString")
        .ok_or_else(|| "Name element missing CharacterString child".to_owned())?;
    let text = char_str.text().unwrap_or("").trim();
    if text.is_empty() {
        return Err("Name CharacterString must not be empty".to_owned());
    }
    Ok(text.to_owned())
}

/// Validates ISO 10303-4442 Domain Model XML actuation elements against `family` (`Dm1To2`, `Dm3To4`, `Dm5`).
///
/// Enforces `@maxwxyz`'s `#5568` matrix:
/// - `Dm1To2`: `ActuatedPair` with optional `Name` before axis elements (`Rx`/`Ry`/`Rz`/`Tx`/`Ty`/`Tz`).
/// - `Dm3To4`: `ActuatedPair` with mandatory `Name` before axis elements.
/// - `Dm5`: `ActuatedDirection` with `ActuationAlongOrAroundAxis`, `Direction`, `Name`.
/// - Rejects invalid axes (e.g. `Ux`) in ALL families.
/// - Distinguishes absent direction (`Absent`) from explicit `unactuated` (`Specified(ExplicitUnactuated)`).
/// - Never infers a new axis from XML record order.
#[cfg(test)]
pub(crate) fn validate_dm_actuation_xml(
    xml: &str,
    family: StepDomainModelFamily,
) -> Result<Vec<StepXmlActuationRecord>, Vec<StepXmlActuationError>> {
    let doc = roxmltree::Document::parse(xml).map_err(|err| {
        vec![StepXmlActuationError {
            path: "xml".to_owned(),
            message: format!("malformed XML: {err}"),
        }]
    })?;

    let mut records = Vec::new();
    let mut errors = Vec::new();

    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        let tag = node.tag_name().name();
        if !matches!(tag, "Probe" | "ActuatedPair" | "ActuatedDirection") {
            continue;
        }
        let uid = node.attribute("uid").unwrap_or("").to_owned();
        let path = if uid.is_empty() {
            tag.to_owned()
        } else {
            format!("{tag}[uid={uid}]")
        };
        let owning_joint_id = node
            .attribute("joint")
            .or_else(|| node.attribute("owningJoint"))
            .map(str::to_owned);
        let occurrence_id = node.attribute("occurrence").map(str::to_owned);

        let children: Vec<roxmltree::Node<'_, '_>> = node
            .children()
            .filter(roxmltree::Node::is_element)
            .collect();
        if children.is_empty() {
            errors.push(StepXmlActuationError {
                path,
                message: "actuation element has no children".to_owned(),
            });
            continue;
        }

        match family {
            StepDomainModelFamily::Dm1To2 | StepDomainModelFamily::Dm3To4 => {
                if tag == "ActuatedDirection" {
                    errors.push(StepXmlActuationError {
                        path,
                        message: format!(
                            "ActuatedDirection is a DM 5 type and invalid in {}",
                            family.label()
                        ),
                    });
                    continue;
                }
                let mut seen_name: Option<String> = None;
                let mut seen_axis = false;
                let mut invalid = false;
                let mut idx: usize = 0;

                for child in &children {
                    let cname = child.tag_name().name();
                    if cname == "ActuationAlongOrAroundAxis" || cname == "Direction" {
                        errors.push(StepXmlActuationError {
                            path: path.clone(),
                            message: format!(
                                "DM 5 child '{cname}' is not permitted in {}",
                                family.label()
                            ),
                        });
                        invalid = true;
                        continue;
                    }
                    if cname == "Name" {
                        if seen_axis {
                            errors.push(StepXmlActuationError {
                                path: path.clone(),
                                message: "Name must precede axis elements".to_owned(),
                            });
                            invalid = true;
                            continue;
                        }
                        match parse_name_element(*child) {
                            Ok(n) => seen_name = Some(n),
                            Err(msg) => {
                                errors.push(StepXmlActuationError {
                                    path: path.clone(),
                                    message: msg,
                                });
                                invalid = true;
                            }
                        }
                        continue;
                    }
                    let Some((kind, axis)) = StepActuationKind::from_token(cname) else {
                        errors.push(StepXmlActuationError {
                            path: path.clone(),
                            message: format!(
                                "invalid actuation axis element '{cname}' in {}",
                                family.label()
                            ),
                        });
                        invalid = true;
                        continue;
                    };
                    seen_axis = true;
                    let text = child.text().unwrap_or("").trim();
                    let direction = if text.is_empty() {
                        StepActuationDirectionState::Absent
                    } else if let Some(parsed) = StepActuationDirection::parse_label(text) {
                        StepActuationDirectionState::Specified(parsed)
                    } else {
                        errors.push(StepXmlActuationError {
                            path: path.clone(),
                            message: format!("invalid direction '{text}' on axis '{cname}'"),
                        });
                        invalid = true;
                        continue;
                    };
                    let rec_uid = if children
                        .iter()
                        .filter(|c| StepActuationKind::from_token(c.tag_name().name()).is_some())
                        .count()
                        > 1
                    {
                        format!("{uid}#{idx}")
                    } else {
                        uid.clone()
                    };
                    idx = idx.saturating_add(1);
                    records.push(StepXmlActuationRecord {
                        uid: rec_uid,
                        name: seen_name.clone(),
                        owning_joint_id: owning_joint_id.clone(),
                        occurrence_id: occurrence_id.clone(),
                        kind,
                        axis,
                        direction,
                        schema_family: Some(family),
                    });
                }

                if family == StepDomainModelFamily::Dm3To4 && seen_name.is_none() {
                    errors.push(StepXmlActuationError {
                        path: path.clone(),
                        message: "DM 3-4 requires Name before axis element(s)".to_owned(),
                    });
                    invalid = true;
                }
                if !seen_axis && !invalid {
                    errors.push(StepXmlActuationError {
                        path,
                        message: "actuation element contains no valid axis element".to_owned(),
                    });
                }
            }
            StepDomainModelFamily::Dm5 => {
                if tag == "ActuatedPair" {
                    errors.push(StepXmlActuationError {
                        path,
                        message: "ActuatedPair is a DM 1-4 type and invalid in DM 5".to_owned(),
                    });
                    continue;
                }
                let mut axis_pair: Option<(StepActuationKind, StepActuationAxis)> = None;
                let mut direction = StepActuationDirectionState::Absent;
                let mut name: Option<String> = None;
                let mut invalid = false;

                for child in &children {
                    match child.tag_name().name() {
                        "ActuationAlongOrAroundAxis" => {
                            let text = child.text().unwrap_or("").trim();
                            match StepActuationKind::from_token(text) {
                                Some(pair) => axis_pair = Some(pair),
                                None => {
                                    errors.push(StepXmlActuationError {
                                        path: path.clone(),
                                        message: format!(
                                            "invalid ActuationAlongOrAroundAxis '{text}' in DM 5"
                                        ),
                                    });
                                    invalid = true;
                                }
                            }
                        }
                        "Direction" => {
                            let text = child.text().unwrap_or("").trim();
                            if text.is_empty() {
                                direction = StepActuationDirectionState::Absent;
                            } else if let Some(parsed) = StepActuationDirection::parse_label(text) {
                                direction = StepActuationDirectionState::Specified(parsed);
                            } else {
                                errors.push(StepXmlActuationError {
                                    path: path.clone(),
                                    message: format!("invalid Direction '{text}' in DM 5"),
                                });
                                invalid = true;
                            }
                        }
                        "Name" => match parse_name_element(*child) {
                            Ok(n) => name = Some(n),
                            Err(msg) => {
                                errors.push(StepXmlActuationError {
                                    path: path.clone(),
                                    message: msg,
                                });
                                invalid = true;
                            }
                        },
                        other => {
                            errors.push(StepXmlActuationError {
                                path: path.clone(),
                                message: format!("element '{other}' is not permitted in DM 5"),
                            });
                            invalid = true;
                        }
                    }
                }

                if let Some((kind, axis)) = axis_pair {
                    if !invalid {
                        records.push(StepXmlActuationRecord {
                            uid,
                            name,
                            owning_joint_id,
                            occurrence_id,
                            kind,
                            axis,
                            direction,
                            schema_family: Some(StepDomainModelFamily::Dm5),
                        });
                    }
                } else if !invalid {
                    errors.push(StepXmlActuationError {
                        path,
                        message: "DM 5 requires ActuationAlongOrAroundAxis".to_owned(),
                    });
                }
            }
        }
    }

    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(records)
}

/// Semantically compares two sets of Domain Model XML actuation records independently of record order.
/// Checks owning joint, occurrence, name, kind (Rotation vs Translation), axis (X/Y/Z), and direction
/// (keeping `Absent` strictly distinct from `Specified(ExplicitUnactuated)`).
#[cfg(test)]
pub(crate) fn compare_actuations_semantic(
    expected: &[StepXmlActuationRecord],
    actual: &[StepXmlActuationRecord],
) -> Result<(), Vec<String>> {
    let mut mismatches = Vec::new();
    let exp_map: BTreeMap<&str, &StepXmlActuationRecord> =
        expected.iter().map(|r| (r.uid.as_str(), r)).collect();
    let act_map: BTreeMap<&str, &StepXmlActuationRecord> =
        actual.iter().map(|r| (r.uid.as_str(), r)).collect();

    for (uid, exp) in &exp_map {
        let Some(act) = act_map.get(uid) else {
            mismatches.push(format!("missing actuation uid='{uid}'"));
            continue;
        };
        if exp.owning_joint_id != act.owning_joint_id {
            mismatches.push(format!(
                "uid='{uid}' owning_joint mismatch: expected {:?}, got {:?}",
                exp.owning_joint_id, act.owning_joint_id
            ));
        }
        if exp.occurrence_id != act.occurrence_id {
            mismatches.push(format!(
                "uid='{uid}' occurrence mismatch: expected {:?}, got {:?}",
                exp.occurrence_id, act.occurrence_id
            ));
        }
        if exp.name != act.name {
            mismatches.push(format!(
                "uid='{uid}' name mismatch: expected {:?}, got {:?}",
                exp.name, act.name
            ));
        }
        if exp.kind != act.kind {
            mismatches.push(format!(
                "uid='{uid}' kind mismatch (rotation vs translation): expected '{}', got '{}'",
                exp.kind.label(),
                act.kind.label()
            ));
        }
        if exp.axis != act.axis {
            mismatches.push(format!(
                "uid='{uid}' axis mismatch: expected '{}', got '{}'",
                exp.axis.label(),
                act.axis.label()
            ));
        }
        if exp.direction != act.direction {
            mismatches.push(format!(
                "uid='{uid}' direction mismatch: expected '{}', got '{}'",
                exp.direction.label(),
                act.direction.label()
            ));
        }
    }
    for uid in act_map.keys() {
        if !exp_map.contains_key(uid) {
            mismatches.push(format!("unexpected extra actuation uid='{uid}'"));
        }
    }

    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(mismatches)
    }
}

/// Edits ONLY the direction sense of one actuation record matched by `uid`, leaving all other
/// records, axes, kinds, names, joints, and occurrences unchanged.
#[cfg(test)]
pub(crate) fn edit_actuation_direction(
    records: &mut [StepXmlActuationRecord],
    uid: &str,
    new_direction: StepActuationDirectionState,
) -> Result<(), String> {
    let Some(rec) = records.iter_mut().find(|r| r.uid == uid) else {
        return Err(format!("actuation uid='{uid}' not found"));
    };
    rec.direction = new_direction;
    Ok(())
}

/// Emits canonical Domain Model XML for `records` under `family`, naming any unrepresentable link
/// before offering a reduced export.
#[cfg(test)]
pub(crate) fn emit_dm_actuation_xml(
    records: &[StepXmlActuationRecord],
    family: StepDomainModelFamily,
) -> Result<String, Vec<String>> {
    let mut sorted: Vec<&StepXmlActuationRecord> = records.iter().collect();
    sorted.sort_by(|a, b| {
        (
            &a.owning_joint_id,
            &a.occurrence_id,
            &a.name,
            a.kind,
            a.axis,
            &a.uid,
        )
            .cmp(&(
                &b.owning_joint_id,
                &b.occurrence_id,
                &b.name,
                b.kind,
                b.axis,
                &b.uid,
            ))
    });

    let mut errors = Vec::new();
    let mut out = String::from("<Uos>\n");
    for rec in &sorted {
        let joint_attr = rec
            .owning_joint_id
            .as_deref()
            .map(|j| format!(" joint=\"{j}\""))
            .unwrap_or_default();
        let occ_attr = rec
            .occurrence_id
            .as_deref()
            .map(|o| format!(" occurrence=\"{o}\""))
            .unwrap_or_default();
        let token = rec.kind.token(rec.axis);

        match family {
            StepDomainModelFamily::Dm1To2 => {
                out.push_str("  <ActuatedPair uid=\"");
                out.push_str(&rec.uid);
                out.push('"');
                out.push_str(&joint_attr);
                out.push_str(&occ_attr);
                out.push_str(">\n");
                if let Some(name) = &rec.name {
                    out.push_str("    <Name><CharacterString>");
                    out.push_str(name);
                    out.push_str("</CharacterString></Name>\n");
                }
                match rec.direction {
                    StepActuationDirectionState::Absent => {
                        out.push_str("    <");
                        out.push_str(token);
                        out.push_str("/>\n");
                    }
                    StepActuationDirectionState::Specified(dir) => {
                        out.push_str("    <");
                        out.push_str(token);
                        out.push('>');
                        out.push_str(dir.label());
                        out.push_str("</");
                        out.push_str(token);
                        out.push_str(">\n");
                    }
                }
                out.push_str("  </ActuatedPair>\n");
            }
            StepDomainModelFamily::Dm3To4 => {
                let Some(name) = rec.name.as_deref().filter(|s| !s.is_empty()) else {
                    errors.push(format!(
                        "actuation uid='{}' cannot be exported to DM 3-4: missing required Name",
                        rec.uid
                    ));
                    continue;
                };
                out.push_str("  <ActuatedPair uid=\"");
                out.push_str(&rec.uid);
                out.push('"');
                out.push_str(&joint_attr);
                out.push_str(&occ_attr);
                out.push_str(">\n");
                out.push_str("    <Name><CharacterString>");
                out.push_str(name);
                out.push_str("</CharacterString></Name>\n");
                match rec.direction {
                    StepActuationDirectionState::Absent => {
                        out.push_str("    <");
                        out.push_str(token);
                        out.push_str("/>\n");
                    }
                    StepActuationDirectionState::Specified(dir) => {
                        out.push_str("    <");
                        out.push_str(token);
                        out.push('>');
                        out.push_str(dir.label());
                        out.push_str("</");
                        out.push_str(token);
                        out.push_str(">\n");
                    }
                }
                out.push_str("  </ActuatedPair>\n");
            }
            StepDomainModelFamily::Dm5 => {
                out.push_str("  <ActuatedDirection uid=\"");
                out.push_str(&rec.uid);
                out.push('"');
                out.push_str(&joint_attr);
                out.push_str(&occ_attr);
                out.push_str(">\n");
                out.push_str("    <ActuationAlongOrAroundAxis>");
                out.push_str(token);
                out.push_str("</ActuationAlongOrAroundAxis>\n");
                match rec.direction {
                    StepActuationDirectionState::Absent => {}
                    StepActuationDirectionState::Specified(dir) => {
                        out.push_str("    <Direction>");
                        out.push_str(dir.label());
                        out.push_str("</Direction>\n");
                    }
                }
                if let Some(name) = &rec.name {
                    out.push_str("    <Name><CharacterString>");
                    out.push_str(name);
                    out.push_str("</CharacterString></Name>\n");
                }
                out.push_str("  </ActuatedDirection>\n");
            }
        }
    }
    out.push_str("</Uos>\n");
    if !errors.is_empty() {
        return Err(errors);
    }
    Ok(out)
}
