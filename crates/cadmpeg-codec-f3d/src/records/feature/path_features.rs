// SPDX-License-Identifier: Apache-2.0
//! Path features: revolve, loft, sweep and pipe constructions.

use super::extrude::DesignExtrudeOperation;
use super::work_geometry::DesignWorkPointConstruction;
use crate::records::identity::Located;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroAngle, PositiveAngle};
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(
    deserialize_opposite_angle_offset,
    u64,
    "opposite_angle_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_opposite_angle_record_index,
    u32,
    "opposite_angle_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_second_side,
    DesignRevolveSecondSideWire,
    "second_side"
);
cadmpeg_core::named_optional_field!(deserialize_solid, bool, "solid");
cadmpeg_core::named_optional_field!(deserialize_angle, f64, "angle");
cadmpeg_core::named_optional_field!(deserialize_targets, DesignRevolveTargets, "targets");
cadmpeg_core::named_optional_field!(deserialize_side_two, Located<u32>, "side_two");
cadmpeg_core::named_optional_field!(deserialize_reference_target, u64, "reference_target");
cadmpeg_core::named_optional_field!(deserialize_closed_flag, DesignStoredFlag, "closed_flag");
cadmpeg_core::named_optional_field!(deserialize_merge_flag, DesignStoredFlag, "merge_flag");
cadmpeg_core::named_optional_field!(
    deserialize_first_condition,
    DesignLoftEndCondition,
    "first_condition"
);
cadmpeg_core::named_optional_field!(
    deserialize_last_condition,
    DesignLoftEndCondition,
    "last_condition"
);
cadmpeg_core::named_optional_field!(deserialize_solid_flag, DesignStoredFlag, "solid_flag");
/// Exact construction carried by a Revolve, Loft, Sweep, or Pipe scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum DesignPathFeatureConstruction {
    /// Fixed-angle revolution result operation.
    Revolve(DesignRevolveConstruction),
    /// Loft result operation.
    Loft(DesignLoftConstruction),
    /// Sweep result operation and fixed dimension lanes.
    Sweep(DesignSweepConstruction),
    /// Native Pipe prefix and canonical scalar-owner identities.
    Pipe(DesignPipeConstruction),
}

/// Fixed construction of a `Revolve` scope.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(
    try_from = "DesignRevolveConstructionWire",
    into = "DesignRevolveConstructionWire"
)]
pub(crate) struct DesignRevolveConstruction {
    /// Boolean result operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation u32.
    pub(crate) operation_offset: u64,
    /// Angular travel, or the target groups that end the travel.
    pub(crate) travel: DesignRevolveTravel,
    /// Referenced travel owner: the angular-travel scalar record, or the
    /// zero-valued owner of a to-object scope.
    pub(crate) angle_record_index: u32,
    /// Byte offset of the travel owner's scalar.
    pub(crate) angle_offset: u64,
    /// Zero-valued opposite-side angle scalar record, when serialized.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) opposite_angle: Option<Located<u32>>,
    /// Travel opposite the revolution direction, when the scope revolves to
    /// both sides of the profile plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) second_side: Option<DesignRevolveSecondSide>,
    /// Solid flag of a referenced-angle, Symmetric, or Two Sides form: `true`
    /// for a solid body and `false` for a surface body.
    pub(crate) solid: Option<bool>,
    /// Whether the stored angle is negative, so that the profile turns toward
    /// the negative normal of its sketch plane.
    pub(crate) reversed: bool,
}

impl DesignRevolveConstruction {
    /// Whether the revolution makes one full turn, which no side directs.
    pub(crate) fn turns_full(&self) -> bool {
        self.second_side.is_none()
            && matches!(self.travel, DesignRevolveTravel::Angle(angle)
                if angle == PositiveAngle::FULL_TURN)
    }

    /// The side of the profile plane that the turn, or side one of a turn to
    /// both sides, starts toward: whether it is the side of the negative
    /// normal. The records state none for a turn between two targets.
    pub(crate) const fn starts_against(&self) -> Option<bool> {
        match self.travel {
            DesignRevolveTravel::ToTargets(targets) if targets.side_two.is_some() => None,
            _ => Some(self.reversed),
        }
    }
}

/// Travel of a `Revolve` scope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DesignRevolveTravel {
    /// Positive angular travel in radians.
    Angle(PositiveAngle),
    /// Travel that ends at selected target groups.
    ToTargets(DesignRevolveTargets),
}

/// Target groups of a to-object `Revolve` scope. Each value is a role
/// `0x0000000500000000` construction-group record and each offset is the byte
/// offset of its marked record index.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignRevolveTargets {
    /// Side-one target group.
    pub(crate) side_one: Located<u32>,
    /// Side-two target group of a two-sided scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_side_two"
    )]
    pub(crate) side_two: Option<Located<u32>>,
}

/// Opposite-side travel of a Symmetric or Two Sides `Revolve` scope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DesignRevolveSecondSide {
    /// Whether the scope mirrors the first side (Symmetric) rather than
    /// storing an independent second angle (Two Sides).
    pub(crate) symmetric: bool,
    /// Angular travel opposite the revolution direction, in radians. A negative
    /// travel starts the revolution on the side of the first travel.
    pub(crate) angle: NonZeroAngle,
    /// Referenced opposite-side angle owner record.
    pub(crate) angle_record_index: u32,
    /// Byte offset of the opposite-side angular travel.
    pub(crate) angle_offset: u64,
}

#[derive(Serialize, Deserialize)]
struct DesignRevolveSecondSideWire {
    symmetric: bool,
    angle: f64,
    angle_record_index: u32,
    angle_offset: u64,
}

#[derive(Serialize, Deserialize)]
struct DesignRevolveConstructionWire {
    /// Boolean result operation.
    operation: DesignExtrudeOperation,
    /// Byte offset of the operation u32.
    operation_offset: u64,
    /// Positive angular travel in radians.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle"
    )]
    angle: Option<f64>,
    /// Target groups of a to-object scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_targets"
    )]
    targets: Option<DesignRevolveTargets>,
    /// Referenced travel-owner record.
    angle_record_index: u32,
    /// Byte offset of the travel owner's scalar.
    angle_offset: u64,
    /// Zero-valued opposite-side angle scalar record, when serialized.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opposite_angle_record_index"
    )]
    opposite_angle_record_index: Option<u32>,
    /// Byte offset of the opposite-side angle scalar, when serialized.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_opposite_angle_offset"
    )]
    opposite_angle_offset: Option<u64>,
    /// Opposite-side travel of a Symmetric or Two Sides scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_side"
    )]
    second_side: Option<DesignRevolveSecondSideWire>,
    /// Solid flag of a referenced-angle, Symmetric, or Two Sides form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_solid"
    )]
    solid: Option<bool>,
    /// Whether the stored angle is negative.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reversed: bool,
}

impl From<DesignRevolveConstruction> for DesignRevolveConstructionWire {
    fn from(value: DesignRevolveConstruction) -> Self {
        let (angle, targets) = match value.travel {
            DesignRevolveTravel::Angle(angle) => (Some(angle.get()), None),
            DesignRevolveTravel::ToTargets(targets) => (None, Some(targets)),
        };
        Self {
            operation: value.operation,
            operation_offset: value.operation_offset,
            angle,
            targets,
            angle_record_index: value.angle_record_index,
            angle_offset: value.angle_offset,
            opposite_angle_record_index: value.opposite_angle.map(|located| located.value),
            opposite_angle_offset: value.opposite_angle.map(|located| located.offset),
            second_side: value.second_side.map(|side| DesignRevolveSecondSideWire {
                symmetric: side.symmetric,
                angle: side.angle.get(),
                angle_record_index: side.angle_record_index,
                angle_offset: side.angle_offset,
            }),
            solid: value.solid,
            reversed: value.reversed,
        }
    }
}

impl TryFrom<DesignRevolveConstructionWire> for DesignRevolveConstruction {
    type Error = String;
    fn try_from(value: DesignRevolveConstructionWire) -> Result<Self, Self::Error> {
        let travel = match (value.angle, value.targets) {
            (Some(angle), None) => DesignRevolveTravel::Angle(
                PositiveAngle::new(angle).ok_or("angle must be positive and finite")?,
            ),
            (None, Some(targets)) => {
                if value.opposite_angle_record_index.is_some()
                    || value.second_side.is_some()
                    || value.reversed
                {
                    return Err(
                        "a to-object Revolve has no opposite angle, second-side angle, or reversal"
                            .into(),
                    );
                }
                DesignRevolveTravel::ToTargets(targets)
            }
            _ => return Err("exactly one of angle and targets must occur".into()),
        };
        Ok(Self {
            operation: value.operation,
            operation_offset: value.operation_offset,
            travel,
            angle_record_index: value.angle_record_index,
            angle_offset: value.angle_offset,
            opposite_angle: match (
                value.opposite_angle_record_index,
                value.opposite_angle_offset,
            ) {
                (None, None) => None,
                (Some(value), Some(offset)) => Some(Located { value, offset }),
                _ => {
                    return Err(
                        "opposite_angle_record_index and opposite_angle_offset must occur together"
                            .into(),
                    )
                }
            },
            second_side: value
                .second_side
                .map(|side| {
                    let angle = NonZeroAngle::new(side.angle)
                        .ok_or("second-side angle must be nonzero and finite")?;
                    if side.symmetric && angle.get() < 0.0 {
                        return Err("a symmetric second-side angle must be positive".to_owned());
                    }
                    Ok::<_, String>(DesignRevolveSecondSide {
                        symmetric: side.symmetric,
                        angle,
                        angle_record_index: side.angle_record_index,
                        angle_offset: side.angle_offset,
                    })
                })
                .transpose()?,
            solid: value.solid,
            reversed: value.reversed,
        })
    }
}

/// Fixed construction of a `Loft` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignLoftConstruction {
    /// Boolean result operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation u32.
    pub(crate) operation_offset: u64,
    /// Centerline group that the marked reference at standard-prefix offset 33 names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reference_target"
    )]
    pub(crate) reference_target: Option<u64>,
    /// Section records of the scope body's section list, in section order.
    pub(crate) section_records: Vec<u32>,
    /// Construction-operand groups of the scope body's rail list, in rail order.
    pub(crate) rail_groups: Vec<u32>,
    /// Closed flag after the rail list, in a prologue form that states it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_closed_flag"
    )]
    pub(crate) closed_flag: Option<DesignStoredFlag>,
    /// Solid flag after the rail list, in a prologue form that states it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_solid_flag"
    )]
    pub(crate) solid_flag: Option<DesignStoredFlag>,
    /// Tangent-edge merge flag, in a prefix form with four flag bytes.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_merge_flag"
    )]
    pub(crate) merge_flag: Option<DesignStoredFlag>,
    /// End condition of the first section, in a body form that states it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_condition"
    )]
    pub(crate) first_condition: Option<DesignLoftEndCondition>,
    /// End condition of the last section, in a body form that states it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_last_condition"
    )]
    pub(crate) last_condition: Option<DesignLoftEndCondition>,
}

impl DesignLoftConstruction {
    /// Whether the scope prefix has four flag bytes, in a scope that starts at
    /// `scope`.
    pub(crate) fn has_four_flags(&self, scope: u64) -> bool {
        use crate::layout::{compact_loft_operation_prefix, standard_loft_operation_prefix};
        self.operation_offset
            .checked_sub(scope)
            .and_then(|from| usize::try_from(from).ok())
            .is_some_and(|from| {
                from == compact_loft_operation_prefix::OPERATION
                    || from == standard_loft_operation_prefix::OPERATION
            })
    }
}

/// Stored end condition of the first or the last section of a `Loft`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignLoftEndCondition {
    /// Edge-alignment word, the third word of the head.
    pub(crate) alignment: u32,
    /// Stored condition word.
    pub(crate) value: u32,
    /// Byte offset of the condition word.
    pub(crate) offset: u64,
    /// Parameter owner of the takeoff angle.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_angle_owner"
    )]
    pub(crate) angle_owner: Option<u32>,
    /// Parameter owner of the weight.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_weight_owner"
    )]
    pub(crate) weight_owner: Option<u32>,
}
cadmpeg_core::named_optional_field!(deserialize_angle_owner, u32, "angle_owner");
cadmpeg_core::named_optional_field!(deserialize_weight_owner, u32, "weight_owner");

/// A flag byte of a `Loft` or `Sweep` scope and its offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignStoredFlag {
    /// Stored byte.
    pub(crate) value: u8,
    /// Byte offset of the flag.
    pub(crate) offset: u64,
}

impl DesignStoredFlag {
    /// The setting that the stored byte names: `1` set and `0` clear.
    pub(crate) const fn set(self) -> Option<bool> {
        match self.value {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

/// Fixed construction of a `Sweep` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignSweepConstruction {
    /// Boolean result operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation u32.
    pub(crate) operation_offset: u64,
    /// Scalar values in lane order: `AlongDistance` and `AgainstDistance`,
    /// followed by `AlongRailDistance`, `AgainstRailDistance`, `TwistAngle`, and
    /// `TaperAngle` when present.
    pub(crate) values: Vec<FiniteReal>,
    /// Referenced scalar records in lane order.
    pub(crate) record_indexes: Vec<u32>,
    /// Byte offsets of the scalar values in lane order.
    pub(crate) value_offsets: Vec<u64>,
    /// Section orientation word of the scope body, when the body stores it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_sweep_orientation"
    )]
    pub(crate) orientation: Option<DesignSweepOrientation>,
    /// Scaling of the section by the guide rail, in a six-lane scope that
    /// names one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_profile_scaling"
    )]
    pub(crate) profile_scaling: Option<DesignSweepProfileScaling>,
    /// Solid flag after the result-operation u32, in a six-lane scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_solid_flag"
    )]
    pub(crate) solid_flag: Option<DesignStoredFlag>,
}

/// Section-orientation u32 of a `Sweep` and its offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignSweepOrientation {
    /// Stored orientation value.
    pub(crate) value: u32,
    /// Byte offset of the orientation u32.
    pub(crate) offset: u64,
}

impl DesignSweepOrientation {
    /// The orientation the stored value names.
    pub(crate) const fn kind(self) -> Option<DesignSweepOrientationKind> {
        DesignSweepOrientationKind::from_stored(self.value)
    }
}

/// Orientation of the section along the path of a `Sweep`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignSweepOrientationKind {
    /// Stored value `1`: the section keeps its start orientation.
    Parallel,
    /// Stored value `2`: the section stays perpendicular to the path tangent.
    Perpendicular,
    /// Stored value `3`: a guide rail, which ends where the plane normal to
    /// the end of the path cuts it.
    RailToPathEnd,
    /// Stored value `4`: a guide rail of its own full extent.
    RailFullExtent,
}

/// How the guide rail of a `Sweep` scales the section.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignSweepProfileScaling {
    /// The section scales in both of its directions.
    Scale,
    /// The section scales toward the rail only.
    Stretch,
    /// The section keeps its size.
    None,
}

cadmpeg_core::named_optional_field!(
    deserialize_profile_scaling,
    DesignSweepProfileScaling,
    "profile_scaling"
);

impl DesignSweepOrientationKind {
    /// The orientation a stored u32 names.
    pub(crate) const fn from_stored(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::Parallel),
            2 => Some(Self::Perpendicular),
            3 => Some(Self::RailToPathEnd),
            4 => Some(Self::RailFullExtent),
            _ => None,
        }
    }

    /// Whether the orientation belongs to a Sweep with a guide rail.
    pub(crate) const fn follows_rail(self) -> bool {
        matches!(self, Self::RailToPathEnd | Self::RailFullExtent)
    }
}

/// A non-null guide reference is this many bytes longer than a null one.
pub(crate) const GUIDE_REFERENCE_GROWTH: usize = 10;

/// A reference with an inline type GUID is this many bytes longer than one
/// without it.
pub(crate) const TYPED_REFERENCE_GROWTH: usize = crate::bytes::TYPED_LOCAL_REFERENCE_LEN - 11;

/// Non-null references of the short six-lane `Sweep` controls before the
/// guide-face reference, before the guide-rail reference, and before the
/// orientation, in a scope without a guide.
pub(crate) const SHORT_SWEEP_REFERENCES: [usize; 3] = [4, 5, 8];

/// The form of the body of a `Sweep` scope after its result-operation u32.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DesignSweepBodyForm {
    /// Two scalar lanes.
    Two,
    /// Six scalar lanes, with a u32 after the lead flag.
    Six,
    /// Six scalar lanes, without that u32.
    ShortSix,
    /// [`Self::ShortSix`] whose references carry an inline type GUID.
    TypedShortSix,
}

impl DesignSweepBodyForm {
    /// The forms of a scope body with `lanes` scalar lanes.
    pub(crate) const fn of_lanes(lanes: usize) -> &'static [Self] {
        match lanes {
            2 => &[Self::Two],
            6 => &[Self::Six, Self::ShortSix, Self::TypedShortSix],
            _ => &[],
        }
    }

    /// Bytes from the result-operation u32 to the solid flag.
    pub(crate) const fn solid_flag(self) -> Option<usize> {
        use crate::layout::{
            short_six_lane_sweep_controls as short, six_lane_sweep_controls as six,
        };
        match self {
            Self::Two => None,
            Self::Six => Some(six::SOLID_FLAG),
            Self::ShortSix | Self::TypedShortSix => Some(short::SOLID_FLAG),
        }
    }

    /// Bytes from the result-operation u32 to the orientation u32 that stores
    /// `kind`.
    pub(crate) const fn orientation(self, kind: DesignSweepOrientationKind) -> Option<usize> {
        use crate::layout::{
            short_six_lane_sweep_controls as short, six_lane_sweep_controls as six,
            two_lane_sweep_controls as two,
        };
        let [_, _, references] = SHORT_SWEEP_REFERENCES;
        let typed = short::ORIENTATION + references * TYPED_REFERENCE_GROWTH;
        match (self, kind.follows_rail()) {
            (Self::Two, false) => Some(two::ORIENTATION),
            (Self::Two, true) => None,
            (Self::Six, false) => Some(six::ORIENTATION),
            (Self::Six, true) => Some(six::ORIENTATION + GUIDE_REFERENCE_GROWTH),
            (Self::ShortSix, false) => Some(short::ORIENTATION),
            (Self::ShortSix, true) => Some(short::ORIENTATION + GUIDE_REFERENCE_GROWTH),
            (Self::TypedShortSix, false) => Some(typed),
            (Self::TypedShortSix, true) => {
                Some(typed + GUIDE_REFERENCE_GROWTH + TYPED_REFERENCE_GROWTH)
            }
        }
    }
}

cadmpeg_core::named_optional_field!(
    deserialize_sweep_orientation,
    DesignSweepOrientation,
    "orientation"
);

/// Native construction of a `Pipe` scope.
///
/// The four scalar values live on the canonical parameter-owner records named
/// by `record_indexes`; the construction keeps only their identities.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "DesignPipeConstructionWire")]
pub(crate) struct DesignPipeConstruction {
    /// Boolean result operation.
    pub(crate) operation: DesignExtrudeOperation,
    /// Byte offset of the operation u32.
    pub(crate) operation_offset: u64,
    /// Whether the section has an inward hollow wall.
    pub(crate) is_hollow: bool,
    /// Byte offset of the hollow Boolean.
    pub(crate) is_hollow_offset: u64,
    /// Source bytes following the result operation.
    pub(crate) opaque_post_operation: NativeBytes<[u8; 2]>,
    /// Byte offset of the source pair following the result operation.
    pub(crate) opaque_post_operation_offset: u64,
    /// Canonical scalar owners in forward-fraction, reverse-fraction,
    /// Section Size, and Section Thickness order.
    pub(crate) record_indexes: [u32; 4],
    /// Optional native point-selection pair.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) point_selection: Option<DesignPipePointSelection>,
    /// Section shape read from the section frame after the prefix.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) section: Option<DesignPipeSection>,
}

/// Section-shape u32 of a `Pipe` and its offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignPipeSection {
    /// Stored section-shape value.
    pub(crate) shape_value: u32,
    /// Byte offset of the section-shape u32.
    pub(crate) shape_offset: u64,
}

impl DesignPipeSection {
    /// Bytes from the end of the prefix to the section-shape u32. Six
    /// references precede it; `typed` tells whether they carry a type GUID.
    pub(crate) const fn shape_delta(typed: bool) -> usize {
        let growth = if typed { 6 * TYPED_REFERENCE_GROWTH } else { 0 };
        crate::layout::pipe_section_frame::SHAPE + growth
    }

    /// The shape the stored value names.
    pub(crate) const fn shape(self) -> Option<DesignPipeSectionShape> {
        DesignPipeSectionShape::from_stored(self.shape_value)
    }
}

/// Section shape stored by a `Pipe` scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignPipeSectionShape {
    /// Stored value `0`.
    Circular,
    /// Stored value `1`.
    Square,
    /// Stored value `2`.
    Triangular,
}

impl DesignPipeSectionShape {
    /// The shape a stored u32 names.
    pub(crate) const fn from_stored(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Circular),
            1 => Some(Self::Square),
            2 => Some(Self::Triangular),
            _ => None,
        }
    }
}

cadmpeg_core::named_optional_field!(deserialize_pipe_section, DesignPipeSection, "section");

/// Point-data record and its recipe-selection input named by a `Pipe` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignPipePointSelection {
    /// Offset of the marked prefix reference that names the point-data record.
    pub(crate) prefix_reference_offset: u64,
    /// Complete point-data construction.
    pub(crate) point_data: DesignWorkPointConstruction,
}

cadmpeg_core::named_optional_field!(
    deserialize_pipe_point_selection,
    DesignPipePointSelection,
    "point_selection"
);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesignPipeConstructionWire {
    operation: DesignExtrudeOperation,
    operation_offset: u64,
    is_hollow: bool,
    is_hollow_offset: u64,
    opaque_post_operation: NativeBytes<[u8; 2]>,
    opaque_post_operation_offset: u64,
    record_indexes: [u32; 4],
    #[serde(default, deserialize_with = "deserialize_pipe_point_selection")]
    point_selection: Option<DesignPipePointSelection>,
    #[serde(default, deserialize_with = "deserialize_pipe_section")]
    section: Option<DesignPipeSection>,
}

impl TryFrom<DesignPipeConstructionWire> for DesignPipeConstruction {
    type Error = &'static str;

    fn try_from(value: DesignPipeConstructionWire) -> Result<Self, Self::Error> {
        if value.is_hollow_offset.checked_add(1) != Some(value.operation_offset)
            || value.operation_offset.checked_add(4) != Some(value.opaque_post_operation_offset)
            || value
                .record_indexes
                .iter()
                .enumerate()
                .any(|(ordinal, id)| *id == 0 || value.record_indexes[..ordinal].contains(id))
        {
            return Err("invalid Pipe prefix offsets or scalar identities");
        }
        Ok(Self {
            operation: value.operation,
            operation_offset: value.operation_offset,
            is_hollow: value.is_hollow,
            is_hollow_offset: value.is_hollow_offset,
            opaque_post_operation: value.opaque_post_operation,
            opaque_post_operation_offset: value.opaque_post_operation_offset,
            record_indexes: value.record_indexes,
            point_selection: value.point_selection,
            section: value.section,
        })
    }
}

impl DesignPipeConstruction {
    /// Whether the prefix fields sit at the compact or legacy offsets of a
    /// scope starting at `start`, before its reference table at `table`.
    pub(super) fn scope_offsets_are_valid(&self, start: u64, table: u64) -> bool {
        use crate::layout::{
            fixed_pipe_operation_prefix as compact, legacy_pipe_operation_prefix as legacy,
        };
        use cadmpeg_core::decode::u64_from_index;
        let compact = start.checked_add(u64_from_index(compact::IS_HOLLOW));
        let legacy = start.checked_add(u64_from_index(legacy::IS_HOLLOW));
        let prefix_end = self.opaque_post_operation_offset.checked_add(2);
        [compact, legacy].contains(&Some(self.is_hollow_offset))
            && self.is_hollow_offset.checked_add(1) == Some(self.operation_offset)
            && self.operation_offset.checked_add(4) == Some(self.opaque_post_operation_offset)
            && prefix_end.is_some_and(|end| end <= table)
            && self.point_selection.as_ref().is_none_or(|selection| {
                prefix_end.is_some_and(|end| selection.prefix_reference_offset > end)
                    && selection
                        .prefix_reference_offset
                        .checked_add(10)
                        .is_some_and(|end| end <= table)
            })
            && self.section.is_none_or(|section| {
                self.point_selection.is_none()
                    && [false, true].into_iter().any(|typed| {
                        let delta = u64_from_index(DesignPipeSection::shape_delta(typed));
                        prefix_end.and_then(|end| end.checked_add(delta))
                            == Some(section.shape_offset)
                    })
                    && section
                        .shape_offset
                        .checked_add(4)
                        .is_some_and(|end| end <= table)
            })
    }
}

pub(crate) mod pipe;
