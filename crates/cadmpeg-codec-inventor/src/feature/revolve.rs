// SPDX-License-Identifier: Apache-2.0
//! Revolve controls and parameter dimensions.

use cadmpeg_core::decode::{bounded_len, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::scalar::{Angle, PositiveAngle};
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};
use serde::{Deserialize, Serialize};

use super::maps::{ProfileRead, RegionRead};
use super::operation::BodyBoolean;
use super::split::SPLIT_BOOLEAN_TYPE;
use super::{
    PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily, AUXILIARY_ENUM_TYPE, BOOLEAN_TYPE, BOUNDARY_PATCH_TYPE,
    EXTENT_TYPE, FEATURE_DIMENSIONS_TYPE, OBJECT_COLLECTION_TYPE, PART_OPERATION_TYPE,
    REVOLVE_EXTENT_FULL, SURFACE_BODY_TYPE, WORK_AXIS_TYPE,
};
use crate::layout::pm_dc_feature_dimension_tail as dimension_tail;
use crate::loss::InventorLossCode;
use crate::pmdc::{type_id_string, Cursor, PmDcListMetadata, PmDcReference};
use crate::record_identity::{Located, RecordPayload};
use crate::sketch::read::{ReadEntity, ReadSketch};

pub(super) const CONTROL_TYPE: [u8; 16] = [
    0xc2, 0x6a, 0xa0, 0xc7, 0x28, 0x41, 0x23, 0x12, 0xab, 0xf0, 0x72, 0x8f, 0x9d, 0x59, 0x8b, 0xc9,
];
pub(crate) const DIMENSION_TYPE: [u8; 16] = [
    0xb1, 0x37, 0x77, 0x79, 0xd2, 0x11, 0x67, 0x94, 0xa0, 0x00, 0x49, 0x80, 0x36, 0x03, 0xc8, 0xc9,
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DimensionPayload {
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) item_count: u32,
    pub(crate) metadata: Option<PmDcListMetadata>,
    pub(crate) items: NativeBytes<Vec<u8>>,
    pub(crate) annotation: NativeBytes<[u8; 5]>,
    pub(crate) parameter: PmDcReference,
}

impl Default for DimensionPayload {
    fn default() -> Self {
        Self {
            header_value: 0,
            header_id: 0,
            item_count: 0,
            metadata: None,
            items: NativeBytes::new(Vec::new()),
            annotation: NativeBytes::new([0; 5]),
            parameter: PmDcReference::from_packed(0),
        }
    }
}

pub(crate) type Dimension = Located<DimensionPayload>;

impl RecordPayload for DimensionPayload {
    const KIND: &'static str = "feature-dimension";
}

pub(super) fn parse_dimension(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
) -> Result<DimensionPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("feature dimension header value")?;
    let header_id = cursor.u16("feature dimension header id")?;
    if cursor.u32("feature dimension list marker")? != 0x3000_0002 {
        return Err(CodecError::malformed(
            "Inventor feature dimension list marker is invalid",
        ));
    }
    let count = cursor.u32("feature dimension item count")?;
    let metadata = if count == 0 {
        None
    } else {
        Some(PmDcListMetadata::U32(
            cursor.u32_array("feature dimension list metadata")?,
        ))
    };
    let mut source = cursor.into_view();
    let data_len = source
        .remaining()
        .checked_sub(dimension_tail::LEN)
        .ok_or_else(|| CodecError::truncated(source.location(), "feature dimension tail"))?;
    if (count == 0 && data_len != 0) || bounded_len(u64::from(count), 1, data_len).is_none() {
        return Err(CodecError::malformed(
            "Inventor feature dimension count disagrees with its annotation data",
        ));
    }
    let mut items = ctx.alloc_filled(data_len, 0u8, "retain Inventor dimension annotation data")?;
    items.copy_from_slice(crate::reader::take(
        &mut source,
        data_len,
        "feature dimension annotation data",
    )?);
    let mut cursor = Cursor::new(source);
    let mut annotation = [0; 5];
    for byte in &mut annotation {
        *byte = cursor.u8("feature dimension annotation byte")?;
    }
    let parameter = cursor.reference("feature dimension parameter")?;
    cursor.finish("feature dimension")?;
    Ok(DimensionPayload {
        header_value,
        header_id,
        item_count: count,
        metadata,
        items: NativeBytes::new(items),
        annotation: NativeBytes::new(annotation),
        parameter,
    })
}

/// The axis of a revolve in model space.
pub(crate) struct Axis {
    pub(crate) origin: FinitePoint3,
    pub(crate) direction: NonzeroVector3,
}

pub(crate) struct Operands {
    pub(crate) axis: Axis,
    pub(crate) angle: PositiveAngle,
    pub(crate) symmetric: bool,
    pub(crate) op: BodyBoolean,
    pub(crate) unresolved_control: bool,
    /// The direction control applies a reading that no sample settles.
    pub(crate) direction_assumed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeReason {
    Slots,
    Slot(usize),
    Operation,
    Angle,
    Dimension,
    Axis,
    Extent(u16),
    Direction(u16),
    ProfileOrResult,
    ProfileCrossesAxis,
}

impl NativeReason {
    pub(crate) fn note(self) -> cadmpeg_ir::report::loss::LossNote {
        let code = match self {
            Self::Extent(_) => InventorLossCode::FeatureRevolveExtentNative,
            Self::Direction(_) => InventorLossCode::FeatureRevolveDirectionNative,
            _ => InventorLossCode::FeatureRevolveOperandsNative,
        };
        let reason = match self {
            Self::Slots => "property vector is not the 20-slot form".to_owned(),
            Self::Slot(slot) => format!("slot {slot} differs from the admitted control pattern"),
            Self::Operation => "part operation is unresolved".to_owned(),
            Self::Angle => "angular parameter is unresolved or outside the extent range".to_owned(),
            Self::Dimension => {
                "feature dimension does not resolve to the angle parameter".to_owned()
            }
            Self::Axis => "work-axis controls or nonzero span are unresolved".to_owned(),
            Self::Extent(value) => format!("extent value {value} has unresolved angular operands"),
            Self::Direction(value) => format!("fixed-angle direction value {value} is unresolved"),
            Self::ProfileOrResult => "profile or result-body selection is unresolved".to_owned(),
            Self::ProfileCrossesAxis => {
                "the profile has points on both sides of the revolve axis".to_owned()
            }
        };
        code.note(format!("Retained Inventor revolve natively: {reason}."))
    }
}

pub(super) fn indexed_operands(
    source: &PmDcFeature,
    index: &super::ProjectionIndex<'_>,
) -> Result<Operands, NativeReason> {
    operands(
        source,
        |slot| super::slot_property(source, slot, index),
        |slot| super::angle_parameter(source, slot, index),
        |ordinal| {
            index
                .dimensions
                .get(&(source.identity.segment_token.as_str(), ordinal))?
                .as_ref()
                .copied()
        },
    )
}

/// Slot count, slots that must be null, and the slots with a required
/// record type of one revolve form.
type SlotForm = (usize, &'static [usize], &'static [(usize, [u8; 16])]);

pub(crate) fn operands<'a>(
    source: &PmDcFeature,
    property: impl Fn(usize) -> Option<&'a PmDcFeatureProperty>,
    angle: impl Fn(usize) -> Option<Angle>,
    dimension: impl Fn(u32) -> Option<&'a Dimension>,
) -> Result<Operands, NativeReason> {
    let slots = source.properties.references();
    let body_form = is_body_form(source);
    let (count, null_slots, form_types): SlotForm = if body_form {
        (
            BODY_FORM_SLOTS,
            &[8],
            &[(5, SPLIT_BOOLEAN_TYPE), (BODY_SLOT, SURFACE_BODY_TYPE)],
        )
    } else {
        (
            20,
            &[6, 8, 13, 14, 15, 18, 19],
            &[
                (5, CONTROL_TYPE),
                (16, BOOLEAN_TYPE),
                (17, OBJECT_COLLECTION_TYPE),
            ],
        )
    };
    if slots.len() != count {
        return Err(NativeReason::Slots);
    }
    for &slot in null_slots {
        if slots[slot].index() != 0 {
            return Err(NativeReason::Slot(slot));
        }
    }
    if slots[11].index() != 0 && slots[11].index() != slots[1].index() {
        return Err(NativeReason::Slot(11));
    }
    for &(slot, type_id) in [
        (0, PART_OPERATION_TYPE),
        (1, BOUNDARY_PATCH_TYPE),
        (2, WORK_AXIS_TYPE),
        (3, EXTENT_TYPE),
        (7, FEATURE_DIMENSIONS_TYPE),
        (9, AUXILIARY_ENUM_TYPE),
        (10, BOOLEAN_TYPE),
        (12, BOOLEAN_TYPE),
    ]
    .iter()
    .chain(form_types)
    {
        if property(slot)
            .ok_or(NativeReason::Slot(slot))?
            .identity
            .type_id
            .as_str()
            != type_id_string(type_id)
        {
            return Err(NativeReason::Slot(slot));
        }
    }
    let enumeration = |slot, family, expected_type| match property(slot)?.kind {
        PmDcFeaturePropertyKind::Enumeration {
            family: actual,
            type_value,
            value,
        } if actual == family && type_value == expected_type => Some(value),
        _ => None,
    };
    let op = match enumeration(0, PmDcFeatureEnumFamily::PartOperation, 5)
        .ok_or(NativeReason::Operation)?
    {
        1 => BodyBoolean::NewBody,
        2 => BodyBoolean::Cut,
        3 => BodyBoolean::Join,
        4 => BodyBoolean::Intersect,
        _ => return Err(NativeReason::Operation),
    };
    if enumeration(9, PmDcFeatureEnumFamily::Auxiliary, 4).ok_or(NativeReason::Slot(9))? != 0 {
        return Err(NativeReason::Slot(9));
    }
    // The slot-5 Boolean of the segment-major-10 form has no read direction
    // meaning. It reads only where the extent is one full turn.
    let control = if body_form {
        if !matches!(
            property(5).ok_or(NativeReason::Slot(5))?.kind,
            PmDcFeaturePropertyKind::Boolean { .. }
        ) {
            return Err(NativeReason::Slot(5));
        }
        None
    } else {
        Some(enumeration(5, PmDcFeatureEnumFamily::Auxiliary, 3).ok_or(NativeReason::Slot(5))?)
    };
    for (slot, expected) in [(10, true), (12, false)] {
        if !matches!(&property(slot).ok_or(NativeReason::Slot(slot))?.kind, PmDcFeaturePropertyKind::Boolean { value, .. } if *value == expected)
        {
            return Err(NativeReason::Slot(slot));
        }
    }
    let unresolved_control = if body_form {
        false
    } else {
        let PmDcFeaturePropertyKind::Boolean { value, .. } =
            property(16).ok_or(NativeReason::Slot(16))?.kind
        else {
            return Err(NativeReason::Slot(16));
        };
        value
    };
    if !matches!(&property(1).ok_or(NativeReason::Slot(1))?.kind, PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::BoundaryPatch, items,
    } if !items.references().is_empty())
    {
        return Err(NativeReason::Slot(1));
    }
    let angle_value = angle(4).ok_or(NativeReason::Angle)?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FeatureDimensions,
        items,
    } = &property(7).ok_or(NativeReason::Dimension)?.kind
    else {
        return Err(NativeReason::Dimension);
    };
    let [item] = items.references() else {
        return Err(NativeReason::Dimension);
    };
    let dimension = dimension(item.record_ordinal().ok_or(NativeReason::Dimension)?)
        .ok_or(NativeReason::Dimension)?;
    if dimension.parameter.index() != slots[4].index() {
        return Err(NativeReason::Dimension);
    }
    let PmDcFeaturePropertyKind::WorkAxis {
        entity_flags: 0,
        values,
        references,
        marker: false,
        origin,
        span,
        state: 0 | 1,
    } = &property(2).ok_or(NativeReason::Axis)?.kind
    else {
        return Err(NativeReason::Axis);
    };
    if values.len() != if source.save_version_major > 21 { 3 } else { 2 }
        || values.iter().any(|value| *value != 0)
        || !references.references().is_empty()
    {
        return Err(NativeReason::Axis);
    }
    let origin = origin.map(cadmpeg_ir::scalar::FiniteReal::get);
    let span = span.map(cadmpeg_ir::scalar::FiniteReal::get);
    let direction_vector =
        cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(span[0], span[1], span[2]))
            .ok_or(NativeReason::Axis)?;
    let mut axis = Axis {
        origin: FinitePoint3::new(Point3::new(
            origin[0] * 10.0,
            origin[1] * 10.0,
            origin[2] * 10.0,
        ))
        .ok_or(NativeReason::Axis)?,
        direction: NonzeroVector3::from(direction_vector),
    };
    let extent_type = super::extent_type_value(source.save_version_major);
    let extent_value =
        enumeration(3, PmDcFeatureEnumFamily::Extent, extent_type).ok_or(NativeReason::Slot(3))?;
    let travel = match (extent_value, control) {
        (REVOLVE_EXTENT_FULL, Some(value)) if value > 1 => return Err(NativeReason::Slot(5)),
        (REVOLVE_EXTENT_FULL, _) => std::f64::consts::TAU,
        (1, Some(value)) if value > 2 => return Err(NativeReason::Direction(value)),
        // A full turn about the axis covers the same swept region in either
        // rotation direction.
        (1, _) if (angle_value.get() - std::f64::consts::TAU).abs() <= EPS_FULL_TURN_ANGLE => {
            std::f64::consts::TAU
        }
        (1, Some(_)) => angle_value.get(),
        (1, None) => return Err(NativeReason::Slot(5)),
        (other, _) => return Err(NativeReason::Extent(other)),
    };
    let angle = PositiveAngle::new(travel).ok_or(NativeReason::Angle)?;
    let full_turn = (travel - std::f64::consts::TAU).abs() <= EPS_FULL_TURN_ANGLE;
    let direction_assumed = extent_value == 1
        && !full_turn
        && match control {
            Some(1) => source.save_version_major != REVOLVE_REVERSE_SETTLED_MAJOR,
            Some(2) => true,
            _ => false,
        };
    if extent_value == 1 && control == Some(1) && !full_turn {
        axis.direction =
            NonzeroVector3::new(axis.direction.get().scale(-1.0)).ok_or(NativeReason::Axis)?;
    }
    Ok(Operands {
        axis,
        angle,
        symmetric: control == Some(2),
        op,
        unresolved_control,
        direction_assumed,
    })
}

/// The segment major version at which slot-5 value 1 is a settled reversal.
const REVOLVE_REVERSE_SETTLED_MAJOR: u8 = 16;

/// The segment major version whose revolves store the 13-slot body form.
const BODY_FORM_MAJOR: u8 = 10;
/// The property-vector length of the body form.
const BODY_FORM_SLOTS: usize = 13;
/// The slot of the body form that selects the surface body the revolve
/// changes.
pub(crate) const BODY_SLOT: usize = 6;

/// Whether `source` stores the segment-major-10 body form: no slots after
/// slot 12, a split Boolean control in slot 5, and the surface body in slot
/// 6 in place of a result collection.
pub(crate) fn is_body_form(source: &PmDcFeature) -> bool {
    source.save_version_major == BODY_FORM_MAJOR
}

/// Largest difference, in radians, of a stored fixed angle from one turn at
/// which the angle states a full turn.
const EPS_FULL_TURN_ANGLE: f64 = 1.0e-12;

/// Distance from the axis, in sketch units, at or below which a profile
/// point lies on the axis.
pub(crate) const EPS_AXIS_SIDE: f64 = 1.0e-7;
/// Largest component of the axis direction along the sketch normal.
const EPS_AXIS_DIRECTION_NORMAL: f64 = 1.0e-9;
/// Largest distance of the axis origin from the sketch plane, in sketch units.
const EPS_AXIS_PLANE_OFFSET: f64 = 1.0e-6;

/// A revolve axis in the coordinates of its profile sketch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SketchAxis {
    origin: [f64; 2],
    direction: [f64; 2],
}

impl SketchAxis {
    /// The axis in the sketch plane, or `None` when the axis does not lie in
    /// that plane or the sketch is unplaced.
    pub(crate) fn in_sketch(sketch: &ReadSketch, axis: &Axis) -> Option<Self> {
        let axes = &sketch.axes;
        let (frame_origin, normal, u) = (axes.origin.get(), axes.normal.get(), axes.u_axis.get());
        let normal = unit([normal.x, normal.y, normal.z])?;
        let u = unit([u.x, u.y, u.z])?;
        let v = [
            normal[1] * u[2] - normal[2] * u[1],
            normal[2] * u[0] - normal[0] * u[2],
            normal[0] * u[1] - normal[1] * u[0],
        ];
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let direction = axis.direction.get();
        let direction = unit([direction.x, direction.y, direction.z])?;
        let origin = axis.origin.get();
        let offset = [
            origin.x - frame_origin.x,
            origin.y - frame_origin.y,
            origin.z - frame_origin.z,
        ];
        if dot(direction, normal).abs() > EPS_AXIS_DIRECTION_NORMAL
            || dot(offset, normal).abs() > EPS_AXIS_PLANE_OFFSET
        {
            return None;
        }
        Some(Self {
            origin: [dot(offset, u), dot(offset, v)],
            direction: [dot(direction, u), dot(direction, v)],
        })
    }

    /// Signed distance of a sketch point from the axis, scaled by the in-plane
    /// length of the axis direction.
    fn side(&self, point: [f64; 2]) -> f64 {
        self.direction[0] * (point[1] - self.origin[1])
            - self.direction[1] * (point[0] - self.origin[0])
    }

    /// The exact range of [`Self::side`] over one profile curve, or `None` for
    /// a curve kind this predicate does not evaluate. The side is linear in the
    /// point, so a circle spans `side(center) ± radius * |direction|`, and an
    /// arc spans its endpoint values plus each extreme its sweep passes.
    fn side_range(&self, curve: &PlanarCurve) -> Option<(f64, f64)> {
        let span =
            (self.direction[0] * self.direction[0] + self.direction[1] * self.direction[1]).sqrt();
        match curve {
            PlanarCurve::Line { start, end } => {
                let (a, b) = (self.side([start.u, start.v]), self.side([end.u, end.v]));
                Some((a.min(b), a.max(b)))
            }
            PlanarCurve::Circle { center, radius } => {
                let middle = self.side([center.u, center.v]);
                let reach = radius.get() * span;
                Some((middle - reach, middle + reach))
            }
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let start = start.get();
                let mut sweep = end.get() - start;
                if sweep <= 0.0 {
                    sweep += std::f64::consts::TAU;
                }
                let middle = self.side([center.u, center.v]);
                let reach = radius.get() * span;
                // side(center + r(cos t, sin t)) = middle + reach * sin(t - phase).
                let phase = self.direction[1].atan2(self.direction[0]);
                let at = |angle: f64| middle + reach * (angle - phase).sin();
                let (a, b) = (at(start), at(start + sweep));
                let (mut low, mut high) = (a.min(b), a.max(b));
                let passes =
                    |extreme: f64| (extreme - start).rem_euclid(std::f64::consts::TAU) <= sweep;
                if passes(phase + std::f64::consts::FRAC_PI_2) {
                    high = middle + reach;
                }
                if passes(phase - std::f64::consts::FRAC_PI_2) {
                    low = middle - reach;
                }
                Some((low, high))
            }
            _ => None,
        }
    }
}

fn unit(vector: [f64; 3]) -> Option<[f64; 3]> {
    let norm = vector.iter().map(|c| c * c).sum::<f64>().sqrt();
    (norm.is_finite() && norm > 0.0).then(|| vector.map(|c| c / norm))
}

/// Whether the revolve profile has points on both sides of its axis. `None`
/// when the profile form, a profile curve, or the axis placement is outside
/// what this predicate evaluates: whole-loop regions of lines, arcs, and
/// circles about an axis in the sketch plane.
pub(crate) fn profile_crosses_axis<'a>(
    profile: &ProfileRead,
    axis: &Axis,
    sketch: impl Fn(&cadmpeg_ir::design::ids::SketchId) -> Option<&'a ReadSketch>,
    entity: impl Fn(&SketchEntityId) -> Option<&'a ReadEntity>,
) -> Option<bool> {
    let ProfileRead::Regions {
        sketch: id,
        regions,
    } = profile
    else {
        return None;
    };
    let axis = SketchAxis::in_sketch(sketch(id)?, axis)?;
    let (mut negative, mut positive) = (false, false);
    for region in regions {
        let RegionRead::Loops { outer, holes, .. } = region else {
            return None;
        };
        for member in outer.iter().chain(holes.iter().flatten()) {
            let (low, high) = axis.side_range(entity(member)?.curve.planar.as_ref()?)?;
            negative |= low < -EPS_AXIS_SIDE;
            positive |= high > EPS_AXIS_SIDE;
        }
    }
    Some(negative && positive)
}

#[cfg(test)]
mod tests;
