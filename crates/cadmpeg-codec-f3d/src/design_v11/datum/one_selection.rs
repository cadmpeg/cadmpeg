// SPDX-License-Identifier: Apache-2.0
//! Work planes that one selection and one `RotateAngle` value construct.

use cadmpeg_ir::design::construction::{ConstructionInput, Relation, ScalarDimension, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::selection::Picked;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};

use super::{design_stream, evaluated, extra_offset_zero, work_plane, RuleReading};
use crate::design::decode::meta::OriginEntity;
use crate::design::decode::placement_construction::work_planes::{
    unique_placement, LINE_ANGLE_REF_TYPE,
};
use crate::design_v11::body::{self, Source};
use crate::design_v11::{read, selections};
use crate::records::entity_header::SegmentTypeData;
use crate::records::feature::path_features::pipe::{is_persistent, is_recipe};
use crate::records::feature::scope::DesignWorkPlaneInput;
use crate::records::placement_construction::DesignPlacementConstruction;

/// Placement `refType` of a plane tangent to a face at an angle.
const TANGENT_ANGLE_REF_TYPE: u32 = 10;

/// What one `refType` states about its selection.
struct Form {
    /// Whether the selection has a type that this form reads.
    admits: fn(&SegmentTypeData) -> bool,
    /// Why another type is refused.
    refused: &'static str,
    /// The name of the selection.
    operand: &'static str,
    /// The relation of the plane to the selection.
    relation: Relation,
    /// What the reader takes without a check.
    unchecked: &'static str,
}

fn form(ref_type: u32) -> Option<Form> {
    match ref_type {
        LINE_ANGLE_REF_TYPE => Some(Form {
            admits: is_persistent,
            refused: "its line input is not one persistent entity selection",
            operand: "the line of the plane",
            relation: Relation::Coincident,
            unchecked: "the plane takes its angle relation from placement refType 4 and its RotateAngle owner; the line that its entity selection names is not resolved, so no line is checked against its solved frame and the selection stays native, and the reference of the angle remains unread",
        }),
        TANGENT_ANGLE_REF_TYPE => Some(Form {
            admits: is_recipe,
            refused: "its face input is not one recipe selection",
            operand: "the face of the plane",
            relation: Relation::Tangent,
            unchecked: "the plane takes its tangent relation from placement refType 10 and its angle from its RotateAngle owner; its table stores one recipe selection, taken as the face, and no reference plane, so the reference of the angle remains unread and the relations are not checked against the solved frame",
        }),
        _ => None,
    }
}

/// The line that the selection of a `refType` 4 plane names.
enum Line {
    /// An origin axis, a construction axis, or a planar sketch line that the
    /// solved plane holds.
    Held(Box<Picked>),
    /// A line that does not lie in the solved plane.
    Apart,
    /// The selection names no such line.
    Unresolved,
}

const LINE_HELD: &str = "the plane takes its angle relation from placement refType 4 and its RotateAngle owner; its solved frame holds the line that its entity selection names, but its table stores no reference plane, so the reference of the angle remains unread and the angle is not checked against the solved frame";
const LINE_APART: &str = "the plane takes its angle relation from placement refType 4 and its RotateAngle owner; the line that its entity selection names does not lie in its solved frame, so the selection stays native, and the reference of the angle remains unread";

/// The pick and two points of the origin axis or construction axis whose
/// entity identity is `identity`, for the selection `record`.
fn entity_line(source: &Source<'_>, record: u32, identity: u64) -> Option<(Picked, [Point3; 2])> {
    if let Some(entity) = source.read.origin_entity(source.scope, identity) {
        let OriginEntity::Axis(axis) = entity else {
            return None;
        };
        let mut end = [0.0; 3];
        *end.get_mut(axis)? = 1.0;
        let ends = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(end[0], end[1], end[2]),
        ];
        return Some((read::origin_pick(record, entity), ends));
    }
    let axis = source.read.work_axis(source.scope, identity)?;
    let line = crate::design::datum::axis::solved_line(axis)?;
    let (start, direction) = (line.origin.get(), line.direction.as_raw());
    let end = Point3::new(
        start.x + direction.x,
        start.y + direction.y,
        start.z + direction.z,
    );
    let target = source.read.datum(axis)?.target;
    Some((read::named(target, record), [start, end]))
}

/// The line that the plane's frame records for the selection `record`, checked
/// against the solved plane within the document tolerances.
fn line(source: &Source<'_>, record: u32) -> Line {
    let named = || {
        let mut recorded = source
            .scope
            .work_plane_frame()?
            .input_selections
            .as_deref()?
            .iter()
            .filter(|recorded| recorded.record_index() == record);
        let (Some(recorded), None) = (recorded.next(), recorded.next()) else {
            return None;
        };
        match recorded {
            DesignWorkPlaneInput::Entity(selection) => {
                entity_line(source, record, selection.primary_identity)
            }
            DesignWorkPlaneInput::SketchCurve(curve) => {
                let target = source.read.sketch_curve_target(
                    source.scope,
                    curve.sketch_placement_record,
                    curve.curve_identity,
                    source.feature,
                )?;
                let ends = source.read.sketch_line(&target)?;
                Some((read::named(target, record), ends))
            }
            DesignWorkPlaneInput::Recipe(_) | DesignWorkPlaneInput::SketchProfile(_) => None,
        }
    };
    let tolerances = source.read.tolerances;
    let (Some((pick, [start, end])), Some(plane)) =
        (named(), work_plane(source.scope, &tolerances))
    else {
        return Line::Unresolved;
    };
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get());
    let (origin, normal) = (plane.origin.get(), Vector3::from(plane.normal));
    let between =
        |from: Point3, to: Point3| Vector3::new(to.x - from.x, to.y - from.y, to.z - from.z);
    let direction = between(start, end);
    let length = direction.norm();
    if length <= linear {
        return Line::Unresolved;
    }
    let held = [start, end]
        .into_iter()
        .all(|point| between(origin, point).dot(normal).abs() <= linear)
        && direction.dot(normal).abs() <= angular.portable_sin() * length;
    if held {
        Line::Held(Box::new(pick))
    } else {
        Line::Apart
    }
}

/// The inputs of a work plane whose placement has `refType` 4 or 10 and whose
/// reference table holds the `RotateAngle` owner, the placement and one
/// selection: the selection with the relation of the `refType`, then an angle
/// with an unread reference. The placement and the selection follow the owner
/// in either order, and for `refType` 4 an `ExtraOffset` owner can end the
/// table and the selection is the line that `line` resolves, where it does.
/// `None` for another `refType` or no unique placement; otherwise why the
/// inputs are not stated.
pub(super) fn rule(source: &mut Source<'_>) -> Option<Result<RuleReading, &'static str>> {
    let placement = unique_placement(source.scope, source.read.index.placements)?;
    let ref_type = placement.fields.ref_type.value;
    let form = form(ref_type)?;
    let members = source
        .scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let is_placement = |record: u32| u64::from(record) == placement.record_index;
    let table = match members.as_slice() {
        [owner, first, second] => Some((*owner, *first, *second)),
        [owner, first, second, extra]
            if ref_type == LINE_ANGLE_REF_TYPE
                && source
                    .held("ExtraOffset")
                    .iter()
                    .any(|parameter| source.is_owned_by(parameter, *extra)) =>
        {
            Some((*owner, *first, *second))
        }
        _ => None,
    }
    .and_then(
        |(owner, first, second)| match (is_placement(first), is_placement(second)) {
            (true, false) => Some((owner, second)),
            (false, true) => Some((owner, first)),
            _ => None,
        },
    );
    let Some((owner, selection)) = table else {
        return Some(Err(
            "its reference table is not the RotateAngle owner, the placement, and one selection",
        ));
    };
    Some((|| {
        let extra = members.get(3).map(|extra| u64::from(*extra));
        checked_table(source, placement, u64::from(owner), extra)?;
        let stream = design_stream(source)?;
        if !source
            .read
            .sole_type(&stream, selection)
            .is_some_and(form.admits)
        {
            return Err(form.refused);
        }
        let angle = source
            .owner(owner, &ValueKind::Quantity(Quantity::ANGLE))
            .filter(|parameter| {
                super::super::pattern::has_role(parameter, "RotateAngle")
                    && evaluated(parameter).is_some()
            })
            .ok_or("its placement value names no evaluated RotateAngle parameter of the plane")?
            .id
            .clone();
        let line = if ref_type == LINE_ANGLE_REF_TYPE {
            line(source, selection)
        } else {
            Line::Unresolved
        };
        let (chosen, unchecked) = match line {
            Line::Held(pick) => (source.selection(vec![*pick], form.operand), LINE_HELD),
            Line::Apart => (source.records([selection], form.operand), LINE_APART),
            Line::Unresolved => (source.records([selection], form.operand), form.unchecked),
        };
        let inputs = vec![
            body::input(chosen, Some((Subject::Whole, form.relation))),
            ConstructionInput {
                value: Some(ScalarDimension::Angle(Dimension::Parameter(angle))),
                ..body::input(
                    selections::unread(),
                    Some((Subject::Whole, Relation::Angle)),
                )
            },
        ];
        Ok((ref_type, inputs, Some(unchecked.to_owned())))
    })())
}

/// Why the placement or the owners of the table do not have the rule's form:
/// the placement in its checked solved form with no plane or edge reference,
/// a frame with no reference record, every `ExtraOffset` parameter an
/// evaluated zero, one value that names `owner`, and an `extraOffset` that is
/// absent, null, or names `extra`.
fn checked_table(
    source: &Source<'_>,
    placement: &DesignPlacementConstruction,
    owner: u64,
    extra: Option<u64>,
) -> Result<(), &'static str> {
    let fields = &placement.fields;
    if crate::design::decode::placement_construction::checked_solved_frame(placement).is_none() {
        return Err("its placement has no checked solved frame");
    }
    if fields.plane_references.count.value != 0
        || fields
            .edge_references
            .as_ref()
            .is_none_or(|edges| edges.count.value != 0)
        || source.scope.work_plane_reference().is_some()
    {
        return Err("its placement names references that the rule does not read");
    }
    extra_offset_zero(source, placement)?;
    let [rotate] = fields.values.members.as_slice() else {
        return Err("its placement names no single RotateAngle owner");
    };
    let named_extra = fields
        .extra_offset
        .as_ref()
        .filter(|named| !named.is_null());
    if rotate.local_target() != Some(owner)
        || named_extra.is_some_and(|named| extra.is_none() || named.local_target() != extra)
    {
        return Err("its table does not name its angle owner and offset owner");
    }
    Ok(())
}
