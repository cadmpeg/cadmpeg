// SPDX-License-Identifier: Apache-2.0
//! Extrude and revolve extents (`docs/formats/solidedge.md` §6): the extent
//! kind, side, depth, axis and angle of a protrusion, a cutout and a revolved
//! protrusion, stated on the feature's design operation.
//!
//! A feature whose slots do not resolve, or hold a value the specification
//! does not state, stays unresolved and adds `feature.extent-unread`. Stored
//! lengths are metres; the design states millimetres.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod combination;
mod external_vertex;
mod limit_order;
mod open_join;
mod open_side;
mod sheet_cut;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole,
    Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin, Revolve};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, SolidOutput, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, Selection, Witness,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::crossings::PlanarSpans;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::counterclockwise_sweep;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    is_full_turn, Angle, FiniteReal, Length, NonNegativeLength, PositiveLength,
};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3};
use cadmpeg_ir::Exactness;

use crate::axis_source::{AxisSource, AxisSources, AxisStep};
use crate::feature_list::{feature_id, project_part_functions, Kind, Listed};
use crate::layout::{
    between_planes_slots, extent_slots, hole_slots, key_point_extent, multi_profile_slots,
    ref_axis, revolve_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::selection::input_selection;
use crate::slots::ScalarSlot::{Double, JDim, Measure};
use crate::slots::{
    has_slot_header, is, named, profile_side, scalar_value, single_side, unit_axis, vec3_at,
    ScalarSlot, MARK_REF, SIDE_AGAINST, SIDE_ALONG, SLOT_HEADER_LEN,
};
use crate::units::{positive_mm, MM_PER_M};

pub(crate) const PART_CLASS: &str = "CLSID_JMPart";
const AXIS_CLASS: &str = "CLSID_JMRefAxis";

/// Bytes from the end of a function name to each parameter slot (§6.1).
pub(crate) const KIND_AFTER_NAME: usize = extent_slots::KIND;
pub(crate) const SIDE_AFTER_NAME: usize = extent_slots::SIDE;
/// The extent kind and side of a hole (§7.2).
pub(crate) const KIND_AFTER_NAME_HOLE: usize = hole_slots::KIND;
pub(crate) const SIDE_AFTER_NAME_HOLE: usize = hole_slots::SIDE;
const DEPTH_AFTER_NAME: usize = extent_slots::DEPTH;
const AXIS_AFTER_NAME: usize = revolve_slots::AXIS;
const ANGLE_AFTER_NAME: usize = revolve_slots::ANGLE;

/// The extent-kind values (§6.2).
pub(crate) const KIND_FINITE: f64 = 13.0;
pub(crate) const KIND_THROUGH_NEXT: f64 = 14.0;
pub(crate) const KIND_FROM_TO: f64 = 15.0;
const KIND_FULL_TURN: f64 = 17.0;
pub(crate) const KIND_KEY_POINT: f64 = 72.0;
pub(crate) const KIND_THROUGH_ALL: f64 = 16.0;
const SIDE_BOTH_THROUGH: f64 = 6.0;

const EPS_LIMIT_PARALLEL: f64 = 1e-9;
const EPS_LIMIT_DISTANCE: f64 = 1e-6;
const EPS_AXIS_UNIT: f64 = 1e-6;
const EPS_ON_AXIS: f64 = 1e-9;
const EPS_FULL_TURN: f64 = 1e-9;
const DRAFT_HEADER_TAG: u32 = 0x3;

const FULL_TURN_SENSE: &str = "the full-turn profile shows no single side of the axis; positive rotation is assumed for side 2 and negative rotation for side 1; an edit to a partial angle requires a side choice";

const SIDE_OF_OTHER_CURVES: &str =
    "a profile curve shows no side of the axis; the side of the other curves is assumed for it";
const DRAFT_TREATMENT_CODE: f64 = 173.0;
const DRAFT_CODE_HEADER_AFTER_NAME: usize = 448;
const DRAFT_CODE_MARK_AFTER_NAME: usize = 452;
const DRAFT_CODE_AFTER_NAME: usize = 456;
const DRAFT_ANGLE_AFTER_NAME: usize = 476;

const PROTRUSION_FUNCTION: &str = "JMProtrusionFunction";
const CUTOUT_FUNCTION: &str = "JMCutoutFunction";
const REVOLVED_PROTRUSION_FUNCTION: &str = "JMRevolvedProtrusionFunction";
const REVOLVED_CUTOUT_FUNCTION: &str = "JMRevolvedCutoutFunction";

/// The frame and the curves of the selected part of a sketch, in millimetres,
/// without its construction curves, which bound no profile (§5.1).
pub(crate) struct Profile {
    frame: FrameValue,
    curves: Vec<PlanarCurve>,
}

impl Profile {
    /// The mean point of the curves by length.
    pub(crate) fn centre(&self) -> Option<Vector3> {
        let (mut length, mut moment) = (0.0, [0.0; 2]);
        for curve in &self.curves {
            let points = chord_points(curve);
            for (from, to) in points.iter().zip(points.iter().skip(1)) {
                let chord = (to.u - from.u).portable_hypot(to.v - from.v);
                length += chord;
                moment[0] += chord * from.u.midpoint(to.u);
                moment[1] += chord * from.v.midpoint(to.v);
            }
        }
        (length > 0.0).then(|| model_point(&self.frame, moment[0] / length, moment[1] / length))
    }
}

/// Points along `curve`, the ends included, whose chords follow it.
fn chord_points(curve: &PlanarCurve) -> Vec<Point2> {
    const CHORDS: u32 = 64;
    let between = |[from, to]: [f64; 2]| {
        (0..=CHORDS).map(move |step| from + (to - from) * f64::from(step) / f64::from(CHORDS))
    };
    let turned = |from: Angle, to: Angle| {
        let from = from.get();
        [from, from + counterclockwise_sweep(from, to.get())]
    };
    let range = match curve {
        PlanarCurve::Nurbs(spline) => {
            if let Some(spans) = PlanarSpans::build(spline) {
                return between(spans.domain())
                    .map(|parameter| spans.point_at(parameter))
                    .collect();
            }
            None
        }
        PlanarCurve::Circle { .. } | PlanarCurve::Ellipse { range: None, .. } => {
            Some([0.0, std::f64::consts::TAU])
        }
        PlanarCurve::Arc { start, end, .. }
        | PlanarCurve::Ellipse {
            range: Some([start, end]),
            ..
        } => Some(turned(*start, *end)),
        PlanarCurve::Parabola { range, .. } | PlanarCurve::Hyperbola { range, .. } => {
            range.map(|range| range.map(FiniteReal::get))
        }
        _ => None,
    };
    match range {
        Some(range) => between(range)
            .filter_map(|parameter| curve.conic_point(parameter))
            .map(FinitePoint2::get)
            .collect(),
        None => curve
            .ends()
            .into_iter()
            .flatten()
            .map(FinitePoint2::get)
            .collect(),
    }
}

pub(crate) fn slot(object: &Object<'_>, end: usize, after: usize) -> Result<u32, String> {
    end.checked_add(after)
        .and_then(|at| View::u32_le_at(object.bytes, at))
        .ok_or_else(|| format!("the feature block has no slot {after} bytes after its name"))
}

/// The `u32` identifier of an optional slot `after` bytes past the function
/// name ending at `end`. Returns `Ok(None)` when the record ends cleanly at or
/// before the slot offset or stores `0`, and `Err` when the slot starts and is
/// cut off or the offset overflows.
pub(crate) fn optional_slot(
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Result<Option<u32>, String> {
    let at = end
        .checked_add(after)
        .ok_or_else(|| format!("the feature block has no slot {after} bytes after its name"))?;
    if at >= object.bytes.len() {
        return Ok(None);
    }
    View::u32_le_at(object.bytes, at)
        .map(|id| (id != 0).then_some(id))
        .ok_or_else(|| format!("the slot {after} bytes after the feature name is truncated"))
}

pub(crate) fn named_of_class<'a>(
    cluster: &Cluster<'a>,
    types: &TypeTable,
    id: u32,
    what: &str,
    class: &str,
) -> Result<Object<'a>, String> {
    let (object, found) = named(cluster, types, id, what)?;
    if found != class {
        return Err(format!("the {what} object is of class {found}"));
    }
    Ok(object)
}

#[derive(Clone, Copy)]
pub(crate) struct FeatureSlots<'a, 'b> {
    cluster: &'a Cluster<'b>,
    types: &'a TypeTable,
    object: &'a Object<'b>,
    end: usize,
}

impl<'a, 'b> FeatureSlots<'a, 'b> {
    pub(crate) const fn new(
        cluster: &'a Cluster<'b>,
        types: &'a TypeTable,
        object: &'a Object<'b>,
        end: usize,
    ) -> Self {
        Self {
            cluster,
            types,
            object,
            end,
        }
    }

    fn named(&self, after: usize, what: &str) -> Result<(Object<'b>, &'a str), String> {
        named(
            self.cluster,
            self.types,
            slot(self.object, self.end, after)?,
            what,
        )
    }

    fn read_scalar(&self, id: u32, what: &str, kind: ScalarSlot) -> Result<f64, String> {
        scalar_value(self.cluster, self.types, id, what, kind)
    }

    pub(crate) fn scalar(&self, after: usize, what: &str, kind: ScalarSlot) -> Result<f64, String> {
        let id = slot(self.object, self.end, after)?;
        self.read_scalar(id, what, kind)
    }

    pub(crate) fn optional_nonzero_scalar(
        &self,
        after: usize,
        what: &str,
        kind: ScalarSlot,
    ) -> Result<Option<f64>, String> {
        let id = slot(self.object, self.end, after)?;
        if id == 0 {
            return Ok(None);
        }
        self.read_scalar(id, what, kind).map(Some)
    }

    pub(crate) fn optional_scalar(
        &self,
        after: usize,
        what: &str,
        kind: ScalarSlot,
    ) -> Result<Option<f64>, String> {
        let Some(id) = optional_slot(self.object, self.end, after)? else {
            return Ok(None);
        };
        self.read_scalar(id, what, kind).map(Some)
    }
}

pub(crate) fn output(cut: bool) -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::Apply {
            op: if cut { BooleanOp::Cut } else { BooleanOp::Join },
            targets: Some(Targets::Selected(Selection::new(
                Anchor::Input,
                Picks::Unread,
            ))),
        }),
        ..SolidOutput::new()
    }
}

pub(crate) fn profile_selection(sketch: &SketchId) -> Result<OrderedSelection, String> {
    input_selection(
        std::iter::once(PickTarget::Sketch(sketch.clone())),
        "the profile selection is invalid",
    )
}

/// [`positive_mm`] as a literal dimension.
pub(crate) fn positive_length(
    metres: f64,
    what: &str,
) -> Result<Dimension<PositiveLength>, String> {
    positive_mm(metres, what).map(Dimension::Literal)
}

/// [`positive_length`] as a signed length.
pub(crate) fn positive_depth(metres: f64, what: &str) -> Result<Dimension<Length>, String> {
    positive_length(metres, what)?;
    Length::new(metres * MM_PER_M)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the {what} is not finite"))
}

/// A length stored in metres that can be zero, in millimetres.
pub(crate) fn nonnegative_mm(metres: f64, what: &str) -> Result<NonNegativeLength, String> {
    NonNegativeLength::new(metres * MM_PER_M)
        .ok_or_else(|| format!("the {what} {metres} is not a length of zero or more"))
}

/// [`nonnegative_mm`] as a literal dimension.
pub(crate) fn nonnegative_length(
    metres: f64,
    what: &str,
) -> Result<Dimension<NonNegativeLength>, String> {
    nonnegative_mm(metres, what).map(Dimension::Literal)
}

/// Map a stored extent-kind code (`13`, `14`, or `16`) to a one-sided
/// [`Limit<Length>`], or `None` for another code. It calls `read_finite_depth`
/// only for finite extents.
pub(crate) fn simple_limit(
    kind: f64,
    read_finite_depth: impl FnOnce() -> Result<f64, String>,
    what: &str,
) -> Result<Option<Limit<Length>>, String> {
    Ok(if is(kind, KIND_FINITE) {
        Some(Limit::Amount(positive_depth(read_finite_depth()?, what)?))
    } else if is(kind, KIND_THROUGH_ALL) {
        Some(Limit::ThroughAll)
    } else if is(kind, KIND_THROUGH_NEXT) {
        Some(Limit::Next)
    } else {
        None
    })
}

/// Whether the first and the second direction of an extrusion end at a key
/// point.
pub(crate) fn ends_at_key_points(operation: &FeatureOperation) -> (bool, bool) {
    let FeatureOperation::Extrude(extrude) = operation else {
        return (false, false);
    };
    let at_point = |limit: &Limit<Length>| matches!(limit, Limit::ToPoint(_));
    match &extrude.span {
        Some(Span::Between { start, end }) => (at_point(end), at_point(start)),
        Some(Span::Symmetric {
            limit: Some(limit), ..
        }) => (at_point(limit), false),
        _ => (false, false),
    }
}

/// Charges an external vertex of the key-point extent in slot `after`, and
/// keeps its link texts under option names that start with `prefix` (§6.2).
pub(crate) fn charge_external_vertex(
    slots: &FeatureSlots<'_, '_>,
    after: usize,
    prefix: &str,
    operation: &mut FeatureOperation,
    losses: &mut Vec<LossNote>,
) {
    if let (Some(link), FeatureOperation::Extrude(extrude)) =
        (external_vertex::read(slots, after), operation)
    {
        losses.push(link.loss(slots.object.id));
        extrude.native_options.extend(link.options(prefix));
    }
}

/// The charges of an extrusion that ends at a key point (§6.2).
pub(crate) fn charge_key_point(
    operation: &FeatureOperation,
    object: u32,
    losses: &mut Vec<LossNote>,
) {
    let (first, second) = ends_at_key_points(operation);
    let key_point = first || second;
    let both = matches!(
        operation,
        FeatureOperation::Extrude(extrude) if matches!(extrude.span, Some(Span::Symmetric { .. }))
    );
    if key_point && both {
        losses.push(SolidEdgeLossCode::FeatureKeyPointSidesAssumed.note(format!(
            "feature object {object:#x}: the extent to both sides is assumed to reach the key point on one side and the same distance on the other"
        )));
    }
    if key_point {
        losses.push(SolidEdgeLossCode::FeatureKeyPointPickAssumed.note(format!(
            "feature object {object:#x}: the key point limit uses the topology proxy identifier as a native vertex pick; its portable persistent topology reference is not resolved"
        )));
    }
}

pub(crate) fn key_point_limit(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Result<Limit<Length>, String> {
    let extent = named_of_class(
        cluster,
        types,
        slot(object, end, after)?,
        "key point extent",
        "CLSID_JMKeyPointExtent",
    )?;
    let proxy_id = slot(&extent, 0, key_point_extent::VERTEX)?;
    let (proxy, class) = named(cluster, types, proxy_id, "limiting vertex")?;
    if !matches!(
        class,
        "CLSID_JMTopologyProxy" | "CLSID_JExtRefObject" | "CLSID_JMembassy"
    ) {
        return Err(format!("the limiting vertex object is of class {class}"));
    }
    let point = crate::proxy::key_point(proxy.bytes)
        .or_else(|| {
            (class == external_vertex::CLASS)
                .then(|| external_vertex::point(proxy.bytes))
                .flatten()
        })
        .and_then(|p| FinitePoint3::new(Point3::new(p.x, p.y, p.z)))
        .ok_or("the limiting vertex has no finite point of the vertex class")?;
    let pick = Picked {
        native: Some(cadmpeg_ir::design::names::NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: cadmpeg_ir::design::names::NativeNameValue::Integers(vec![i64::from(proxy_id)]),
        }),
        witness: Some(Witness {
            point: Some(point),
            ..Witness::new()
        }),
        ..Picked::new(PickTarget::Native { within: None })
    };
    Ok(Limit::ToPoint(Construction::<kinds::Point> {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(Selection::new(
                Anchor::Input,
                Picks::Named(
                    Members::new(vec![pick])
                        .map_err(|_| "the limiting vertex selection is invalid")?,
                ),
            ))),
            ..ConstructionInput::new()
        }],
        resolved: Some(point),
        ..Construction::default()
    }))
}

/// The pick of the end operand of extent kind `15`, and the loss of its
/// reading. A whole-body pick is named by its body identifier; `keys` states
/// whether a stored body has it (§7.6).
fn end_pick(
    object: &Object<'_>,
    end_operand: &Object<'_>,
    keys: &BTreeMap<u32, BodyId>,
) -> (Picked, Option<LossNote>) {
    let (native, witness, note) = if let Some(key) = crate::proxy::picked_body(end_operand.bytes) {
        let note = if keys.contains_key(&key) {
            SolidEdgeLossCode::FeatureLimitBodyAssumed.note(format!(
                    "feature object {:#x}: the end operand picks a whole body; the extent is assumed to end where the profile sweep meets that body",
                    object.id
                ))
        } else {
            SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
                    "feature object {:#x}: the end operand picks a whole body whose identifier names no stored body",
                    object.id
                ))
        };
        (
            cadmpeg_ir::design::names::NativeNameValue::Integers(vec![i64::from(key)]),
            None,
            Some(note),
        )
    } else {
        let witness = crate::proxy::face_witness(end_operand.bytes);
        let reason = if witness.is_none() {
            Some("the end face does not state a plane, a cylinder or a spline surface")
        } else if !crate::proxy::holds_one_record(end_operand.bytes) {
            Some("the end operand does not hold one face record alone, and the limit states the first face")
        } else {
            None
        };
        let note = reason.map(|reason| {
            SolidEdgeLossCode::FeatureSelectionUnread
                .note(format!("feature object {:#x}: {reason}", object.id))
        });
        let value = crate::proxy::single_face_moniker(end_operand.bytes).map_or_else(
            || {
                cadmpeg_ir::design::names::NativeNameValue::Integers(vec![i64::from(
                    end_operand.id,
                )])
            },
            |raw| {
                cadmpeg_ir::design::names::NativeNameValue::Bytes(
                    cadmpeg_ir::design::names::Base64Bytes(raw.to_vec()),
                )
            },
        );
        (value, witness, note)
    };
    let pick = Picked {
        native: Some(cadmpeg_ir::design::names::NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: native,
        }),
        witness,
        ..Picked::new(PickTarget::Native { within: None })
    };
    (pick, note)
}

/// The distance along `travel` from the plane of `frame` to a limiting plane.
fn limit_height(
    frame: &FrameValue,
    travel: Vector3,
    plane: &Construction<kinds::Plane>,
) -> Result<LinearForm, &'static str> {
    let value = plane
        .resolved
        .as_ref()
        .ok_or("the limiting plane has no position")?;
    let plane = (value.origin.get(), Vector3::from(value.normal));
    LinearForm::along_to_plane(frame, travel, plane, EPS_LIMIT_PARALLEL)
        .ok_or("a limiting plane is perpendicular to the profile plane")
}

/// The height of a plane above another one.
fn height_gap(upper: LinearForm, lower: LinearForm) -> LinearForm {
    LinearForm {
        constant: upper.constant - lower.constant,
        slope: [
            upper.slope[0] - lower.slope[0],
            upper.slope[1] - lower.slope[1],
        ],
    }
}

/// The span of extent kind `15` from its start plane to its end plane, end
/// face or end body, and the loss of its reading (§6.2). `against` is the
/// stored side, or `None` where the side slot names no object.
fn between_planes(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    frame: &FrameValue,
    run: &ProfileRun<'_>,
    against: Option<bool>,
) -> Result<(Span<Length>, Option<LossNote>), String> {
    let plane_id = slot(object, end, between_planes_slots::END_PLANE)?;
    let face_id = slot(object, end, between_planes_slots::END_FACE)?;
    if (plane_id == 0) == (face_id == 0) {
        return Err("exactly one end plane or end face must be set".to_owned());
    }
    let read_plane = |id| {
        let plane = named_of_class(
            cluster,
            types,
            id,
            "limiting plane",
            crate::feature_list::PLANE_CLASS,
        )?;
        crate::reference_planes::plane(&plane)
    };
    let start = read_plane(slot(object, end, between_planes_slots::START_PLANE)?)?;
    let normal = Vector3::from(frame.z_axis);
    let height =
        |frame: &FrameValue, plane: &Construction<kinds::Plane>| limit_height(frame, normal, plane);
    let first = height(frame, &start)?;
    let (mut stop, swap, note) = if plane_id != 0 {
        let plane = read_plane(plane_id)?;
        let gap = height_gap(height(frame, &plane)?, first);
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut include = |[least, greatest]: [f64; 2]| {
            low = low.min(least);
            high = high.max(greatest);
        };
        if gap.slope[0].hypot(gap.slope[1]) <= EPS_LIMIT_PARALLEL {
            include([gap.constant; 2]);
        }
        for profile in run.geometry {
            let gap = height_gap(
                height(&profile.frame, &plane)?,
                height(&profile.frame, &start)?,
            );
            for range in profile.curves.iter().filter_map(|curve| gap.range(curve)) {
                include(range);
            }
        }
        let side = if low.is_finite() && high.is_finite() {
            Side::of([low, high], EPS_LIMIT_DISTANCE)
        } else {
            Side::Both
        };
        if side == Side::On {
            return Err("the limiting planes coincide in the profile".into());
        }
        let note = (side == Side::Both).then(|| {
            SolidEdgeLossCode::FeatureLimitOrderAssumed.note(format!(
                "feature object {:#x}: the profile curves do not establish the order of the limiting planes; the extent is assumed to run from the stored start plane to the stored end plane",
                object.id
            ))
        });
        (Limit::ToPlane(plane), side == Side::Negative, note)
    } else {
        let face = named_of_class(
            cluster,
            types,
            face_id,
            "end face",
            crate::proxy::PROXY_CLASS,
        )?;
        let (pick, note) = end_pick(object, &face, run.keys);
        (
            Limit::ToGeometry {
                target: Selection::new(
                    Anchor::Input,
                    Picks::Named(
                        Members::new(vec![pick])
                            .map_err(|_| "the end face selection is invalid")?,
                    ),
                ),
                offset: None,
                extend: None,
                far: None,
            },
            against.ok_or("the side slot of an extent to an end face names no object")?,
            note,
        )
    };
    let mut start = Limit::ToPlane(start);
    if swap {
        std::mem::swap(&mut start, &mut stop);
    }
    Ok((Span::between(start, stop), note))
}

fn second_limit(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    against: bool,
) -> Result<Option<Limit<Length>>, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let stored = slots.scalar(extent_slots::SECOND_KIND, "second extent kind", Double);
    let Some(kind) = stored.as_ref().ok().copied().filter(|kind| {
        [
            KIND_FINITE,
            KIND_THROUGH_NEXT,
            KIND_FROM_TO,
            KIND_THROUGH_ALL,
            KIND_KEY_POINT,
        ]
        .iter()
        .any(|code| is(*kind, *code))
    }) else {
        let holds_kind = end
            .checked_add(extent_slots::SECOND_KIND - SLOT_HEADER_LEN)
            .is_some_and(|at| has_slot_header(object.bytes, at))
            && slot(object, end, extent_slots::SECOND_KIND)? != 0;
        return if holds_kind {
            let kind = stored?;
            Err(format!("the second extent kind {kind} is not known"))
        } else {
            Ok(None)
        };
    };
    let side = slots.scalar(extent_slots::SECOND_SIDE, "second side", Double)?;
    let opposite = if against { SIDE_ALONG } else { SIDE_AGAINST };
    if !is(side, opposite) {
        return Err(format!(
            "the second side value {side} is not opposite to the first side"
        ));
    }
    let limit = simple_limit(
        kind,
        || slots.scalar(extent_slots::SECOND_DEPTH, "second depth", Measure),
        "second depth",
    )?
    .ok_or_else(|| format!("the second extent kind {kind} is not 13, 14 or 16"))?;
    Ok(Some(limit))
}

#[derive(Clone, Copy)]
struct ProfileRun<'a> {
    geometry: &'a [Profile],
    sketch_count: usize,
    profiles_read: usize,
    stored: usize,
    cut: bool,
    keys: &'a BTreeMap<u32, BodyId>,
}

struct ReadExtrude {
    operation: FeatureOperation,
    profile_side_unread: bool,
    second_unread: Option<String>,
    limit_note: Option<LossNote>,
    draft_note: Option<LossNote>,
}

fn unread_extrude_draft(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    shifted_end: usize,
) -> Option<LossNote> {
    if slot(object, shifted_end, DRAFT_CODE_HEADER_AFTER_NAME).ok()? != DRAFT_HEADER_TAG
        || slot(object, shifted_end, DRAFT_CODE_MARK_AFTER_NAME).ok()? != MARK_REF
    {
        return None;
    }
    let slots = FeatureSlots::new(cluster, types, object, shifted_end);
    let code = slots
        .scalar(DRAFT_CODE_AFTER_NAME, "draft code", Double)
        .ok()?;
    if !is(code, DRAFT_TREATMENT_CODE) {
        return None;
    }
    let detail = match slots.scalar(DRAFT_ANGLE_AFTER_NAME, "draft angle", JDim) {
        Ok(radians) => {
            format!("the extrude stores a draft angle ({radians:.6} rad) that is not transferred")
        }
        Err(reason) => format!("the extrude draft angle does not read ({reason})"),
    };
    Some(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
        "feature object {:#x}: {detail}; extruded walls stay straight because the draft sign and treatment options are not established across multiple designs",
        object.id
    )))
}

/// Byte shift added to §6.1 extent slot offsets for an extrusion with
/// `stored` consecutive profiles.
pub(crate) fn extrude_profile_shift(stored: usize) -> Option<usize> {
    stored
        .checked_sub(1)?
        .checked_mul(crate::sketches::LOFT_SECTION_STRIDE)
}

fn extrude(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    selection: OrderedSelection,
    run: &ProfileRun<'_>,
    read_second: bool,
) -> Result<ReadExtrude, String> {
    let ProfileRun {
        geometry: profile_geometry,
        stored,
        cut,
        ..
    } = *run;
    let shift = extrude_profile_shift(stored).ok_or("the parameter offset overflows")?;
    let end = end
        .checked_add(shift)
        .ok_or("the parameter offset overflows")?;
    let slots = FeatureSlots::new(cluster, types, object, end);
    let draft_note = unread_extrude_draft(cluster, types, object, end);
    let profile_side_unread = (|| -> Result<(), String> {
        if stored > 1 && slot(object, end, multi_profile_slots::PROFILE_SIDE)? != 0 {
            slots.scalar(multi_profile_slots::PROFILE_SIDE, "profile side", Double)?;
        }
        Ok(())
    })()
    .is_err();
    let kind = slots.scalar(KIND_AFTER_NAME, "extent kind", Double)?;
    if is(kind, KIND_FROM_TO) {
        let side = slots
            .optional_scalar(SIDE_AFTER_NAME, "side", Double)?
            .map(single_side)
            .transpose()?;
        let (span, limit_note) = profile_geometry
            .first()
            .filter(|_| profile_geometry.len() == run.sketch_count)
            .map(|profile| &profile.frame)
            .ok_or_else(|| "the profile plane has no position".to_owned())
            .and_then(|frame| between_planes(cluster, types, object, end, frame, run, side))
            .map_err(|reason| {
                format!("the limiting planes of extent kind 15 do not read: {reason}")
            })?;
        return Ok(ReadExtrude {
            operation: extrusion(selection, span, false, output(cut)),
            profile_side_unread,
            second_unread: None,
            limit_note,
            draft_note,
        });
    }
    let side = slots.scalar(SIDE_AFTER_NAME, "side", Double)?;
    let through = is(kind, KIND_THROUGH_ALL) || is(kind, KIND_THROUGH_NEXT);
    let (against, both) = if through && is(side, SIDE_BOTH_THROUGH) {
        (false, true)
    } else {
        profile_side(side)?
    };
    let mut span = if is(kind, KIND_KEY_POINT) {
        let limit = key_point_limit(cluster, types, object, end, DEPTH_AFTER_NAME)?;
        if both {
            Span::symmetric_limit(limit)
        } else {
            Span::one_side(limit)
        }
    } else {
        let limit = simple_limit(
            kind,
            || slots.scalar(DEPTH_AFTER_NAME, "depth", Measure),
            "depth",
        )?
        .ok_or_else(|| format!("the extent kind {kind} is not 13, 14, 16 or 72"))?;
        match (limit, both) {
            (Limit::Amount(amount), true) => Span::symmetric(amount, SymmetricMeasure::Total),
            (limit, true) => Span::each_side(limit),
            (limit, false) => Span::one_side(limit),
        }
    };
    let (second, second_unread) = if read_second && !both {
        match second_limit(cluster, types, object, end, against) {
            Ok(second) => (second, None),
            Err(reason) => (None, Some(reason)),
        }
    } else {
        (None, None)
    };
    let limit_note = (second.is_some() && !cut).then(|| {
        SolidEdgeLossCode::FeatureSecondExtentAssumed.note(format!(
            "feature object {:#x}: the second extent slots of a protrusion are assumed to use the cutout layout", object.id
        ))
    });
    if let (Some(second), Span::Between { start, .. }) = (second, &mut span) {
        **start = second;
    }
    Ok(ReadExtrude {
        operation: extrusion(selection, span, against, output(cut)),
        profile_side_unread,
        second_unread,
        limit_note,
        draft_note,
    })
}

/// Checks that an extent-kind code is finite (`13`, §6.2).
pub(crate) fn finite_kind(kind: f64) -> Result<(), String> {
    is(kind, KIND_FINITE)
        .then_some(())
        .ok_or_else(|| format!("the extent kind {kind} is not 13"))
}

/// The depth in the slot `depth_after` of an extrusion whose extent kind, in
/// the slot `kind_after`, can only be finite (§6.2).
pub(crate) fn finite_depth(
    slots: &FeatureSlots<'_, '_>,
    kind_after: usize,
    depth_after: usize,
) -> Result<Dimension<Length>, String> {
    finite_kind(slots.scalar(kind_after, "extent kind", Double)?)?;
    positive_depth(slots.scalar(depth_after, "depth", Measure)?, "depth")
}

pub(crate) fn extrusion(
    profile: OrderedSelection,
    span: Span<Length>,
    against: bool,
    output: SolidOutput,
) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude {
        direction: Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(against)),
        }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(span),
        ..Extrude::new(profile, output)
    }))
}

fn axis(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<(AxisValue, AxisSource), String> {
    axis_at(cluster, types, object, end, AXIS_AFTER_NAME)
}

/// The axis of the `CLSID_JMRefAxis` object stored `after` bytes past the
/// function name ending at `end` (§6.4), in millimetres, and the source that
/// it names.
pub(crate) fn axis_at(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Result<(AxisValue, AxisSource), String> {
    let id = slot(object, end, after)?;
    let found = named_of_class(cluster, types, id, "axis", AXIS_CLASS)?;
    if found.bytes.get(ref_axis::MARKER).copied() != Some(ref_axis::MARKER_VALUE) {
        return Err("the axis object does not carry the axis marker".to_owned());
    }
    let point = vec3_at(found.bytes, ref_axis::POINT)
        .ok_or_else(|| "the axis object does not hold finite values".to_owned())?;
    let direction = vec3_at(found.bytes, ref_axis::DIRECTION)
        .ok_or_else(|| "the axis object does not hold finite values".to_owned())?;
    let axis = AxisValue {
        origin: FinitePoint3::new(Point3::new(
            point.x * MM_PER_M,
            point.y * MM_PER_M,
            point.z * MM_PER_M,
        ))
        .ok_or_else(|| "the axis point is not finite".to_owned())?,
        direction: unit_axis(direction, EPS_AXIS_UNIT)
            .ok_or_else(|| "the axis direction is not a unit vector".to_owned())?,
    };
    Ok((axis, AxisSource::of_record(found.bytes)))
}

/// The stored finite length of the `CLSID_JMRefAxis` object at `after` bytes
/// past `end` (§6.4), in metres. `None` where the axis lacks a positive finite
/// length.
pub(crate) fn axis_length_at(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Option<f64> {
    let id = slot(object, end, after).ok()?;
    let found = named_of_class(cluster, types, id, "axis", AXIS_CLASS).ok()?;
    if found.bytes.get(ref_axis::MARKER).copied() != Some(ref_axis::MARKER_VALUE) {
        return None;
    }
    View::f64_le_at(found.bytes, ref_axis::LENGTH).filter(|&value| value.is_finite() && value > 0.0)
}

/// The sign of a turn that carries `profile` toward its normal, and the reason
/// where that sign is an assumption.
fn towards_normal(
    axis: &AxisValue,
    profile: &Profile,
    full_turn: bool,
) -> Result<(f64, Option<&'static str>), String> {
    let sense = LinearForm::toward_normal(
        &profile.frame,
        axis.origin.get(),
        Vector3::from(axis.direction),
    );
    let whole = sense.side_over(&profile.curves, EPS_ON_AXIS);
    let side = whole.unwrap_or_else(|| {
        let curves = profile.curves.iter();
        curves
            .filter_map(|curve| sense.side(curve, EPS_ON_AXIS))
            .fold(Side::On, Side::and)
    });
    let open = whole.is_none().then_some(SIDE_OF_OTHER_CURVES);
    match side {
        Side::Positive => Ok((1.0, open)),
        Side::Negative => Ok((-1.0, open)),
        Side::Both if full_turn => Ok((1.0, Some(FULL_TURN_SENSE))),
        Side::On if full_turn && open.is_some() => Ok((1.0, Some(FULL_TURN_SENSE))),
        Side::Both => Err("the profile lies on both sides of the axis".to_owned()),
        Side::On => Err("the profile shows no point off the axis".to_owned()),
    }
}

fn revolve(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    selection: OrderedSelection,
    run: &ProfileRun<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(FeatureOperation, AxisSource), String> {
    let Some(profile) = run.geometry.first() else {
        return Err("the revolution has no profile geometry".to_owned());
    };
    let slots = FeatureSlots::new(cluster, types, object, end);
    let kind = slots.scalar(KIND_AFTER_NAME, "extent kind", Double)?;
    if !is(kind, KIND_FINITE) && !is(kind, KIND_FULL_TURN) {
        return Err(format!(
            "the extent kind {kind} of a revolve is not 13 or 17"
        ));
    }
    let side = slots.scalar(SIDE_AFTER_NAME, "side", Double)?;
    let (axis, source) = axis(cluster, types, object, end)?;
    let angle = slots.scalar(ANGLE_AFTER_NAME, "angle", Measure)?;
    if angle <= 0.0 || angle > std::f64::consts::TAU + EPS_FULL_TURN {
        return Err(format!("the sweep angle {angle} is not in (0, 2*pi]"));
    }
    let (against, both) = profile_side(side)?;
    let (span, sense_assumed) = if both {
        let total = Dimension::Literal(
            Angle::new(angle).ok_or_else(|| "the sweep angle is not finite".to_owned())?,
        );
        (Span::symmetric(total, SymmetricMeasure::Total), None)
    } else {
        let full_turn = is_full_turn(angle, EPS_FULL_TURN);
        let (towards, assumed) = towards_normal(&axis, profile, full_turn)?;
        let sign = if against { -towards } else { towards };
        let turn = Dimension::Literal(
            Angle::new(sign * angle).ok_or_else(|| "the sweep angle is not finite".to_owned())?,
        );
        (Span::one_side(Limit::Amount(turn)), assumed)
    };
    if let Some(reason) = sense_assumed {
        losses.push(
            SolidEdgeLossCode::FeatureRevolveSenseAssumed
                .note(format!("feature object {:#x}: {reason}", object.id)),
        );
    }
    let operation = FeatureOperation::Revolve(Box::new(Revolve {
        axis: Some(Construction::<kinds::Axis> {
            resolved: Some(axis),
            ..Construction::default()
        }),
        span: Some(span),
        ..Revolve::new(selection, output(run.cut))
    }));
    if is(kind, KIND_FULL_TURN) && !is_full_turn(angle, EPS_FULL_TURN) {
        losses.push(SolidEdgeLossCode::FeatureRevolveAngleAssumed.note(format!(
            "feature object {:#x}: extent kind 17 is a full turn, but the stored sweep angle is smaller; the stored angle is assumed to be the extent",
            object.id
        )));
    }
    Ok((operation, source))
}

pub(crate) fn model_point(frame: &FrameValue, u: f64, v: f64) -> Vector3 {
    let point = frame.model_point(Point2 { u, v });
    Vector3::new(point.x, point.y, point.z)
}

fn entity_pick_filter_in<'a>(
    sketch: &SketchId,
    selection: &OrderedSelection,
    rows: impl Iterator<
        Item = &'a cadmpeg_ir::design::ops::sketch::SketchEntity<
            cadmpeg_ir::design::ops::sketch::Planar,
        >,
    >,
) -> Option<std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchEntityId>> {
    let Picks::Named(picks) = &selection.picks else {
        return None;
    };
    let mut wanted = std::collections::BTreeSet::new();
    for pick in picks.as_slice() {
        match &pick.target {
            PickTarget::Sketch(picked) if picked == sketch => return None,
            PickTarget::SketchEntity(entity) => {
                wanted.insert(entity);
            }
            _ => {}
        }
    }
    if wanted.is_empty() {
        return None;
    }
    let entities = rows
        .filter(|row| &row.sketch == sketch && wanted.contains(&row.id))
        .map(|row| row.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    (!entities.is_empty()).then_some(entities)
}

pub(crate) fn entity_pick_filter(
    ir: &CadIr,
    sketch: &SketchId,
    selection: &OrderedSelection,
) -> Option<std::collections::BTreeSet<cadmpeg_ir::design::ids::SketchEntityId>> {
    entity_pick_filter_in(sketch, selection, ir.design.sketch_entities.iter())
}

fn profile_from_iter<'a>(
    sketch: &cadmpeg_ir::design::ops::sketch::Sketch,
    selection: &OrderedSelection,
    rows: impl Iterator<
            Item = &'a cadmpeg_ir::design::ops::sketch::SketchEntity<
                cadmpeg_ir::design::ops::sketch::Planar,
            >,
        > + Clone,
) -> Option<Profile> {
    let cadmpeg_ir::design::ops::sketch::SketchPlane::Placed(plane) = &sketch.plane else {
        return None;
    };
    let frame = plane.resolved.clone()?;
    let filter = entity_pick_filter_in(&sketch.id, selection, rows.clone());
    let entities = rows.filter(|entity| {
        entity.sketch == sketch.id
            && entity.construction != Some(true)
            && filter.as_ref().is_none_or(|set| set.contains(&entity.id))
    });
    let curves = entities
        .filter_map(|entity| match entity.definition.solved_curve()? {
            PlanarCurve::Point(_) => None,
            curve => Some(curve.clone()),
        })
        .collect();
    Some(Profile { frame, curves })
}

pub(crate) fn profile_of_selection(
    ir: &CadIr,
    id: &SketchId,
    selection: &OrderedSelection,
) -> Option<Profile> {
    let sketch = ir.design.sketches.iter().find(|s| &s.id == id)?;
    profile_from_iter(sketch, selection, ir.design.sketch_entities.iter())
}

fn profile_of_selection_indexed(
    ir: &CadIr,
    id: &SketchId,
    selection: &OrderedSelection,
    sketch_indices: &BTreeMap<SketchId, usize>,
    entities_by_sketch: &BTreeMap<SketchId, Vec<usize>>,
) -> Option<Profile> {
    let sketch = ir.design.sketches.get(*sketch_indices.get(id)?)?;
    let indices: &[usize] = entities_by_sketch.get(id).map_or(&[], Vec::as_slice);
    let rows = indices
        .iter()
        .filter_map(|&idx| ir.design.sketch_entities.get(idx));
    profile_from_iter(sketch, selection, rows)
}

/// The features that can create the first body. An object that does not read
/// can have created it, so none follows one.
fn first_features(listed: &[Listed]) -> impl Iterator<Item = u32> + '_ {
    let mut empty = true;
    listed
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                Kind::Function(_) | Kind::Group | Kind::Unreadable
            )
        })
        .take_while(move |entry| std::mem::replace(&mut empty, entry.suppressed == Some(true)))
        .map(|entry| entry.object)
}

/// The exactness of feature fields that no record states.
pub(crate) type FieldMarks = Vec<(FeatureId, &'static str, Exactness)>;

pub(crate) fn create_body(operation: &mut FeatureOperation) -> Option<&'static str> {
    operation.promote_leading_new_body()
}

/// Let the first active feature, and each suppressed one before it, create the
/// part's body where it is a protrusion of any kind (§6.1).
pub(crate) fn create_first_body(listed: &[Listed], ir: &mut CadIr, marks: &mut FieldMarks) {
    for id in first_features(listed).map(feature_id) {
        if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
            if let Some(field) = create_body(&mut feature.definition.operation) {
                marks.push((id, field, Exactness::Inferred));
            }
        }
    }
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    keys: &BTreeMap<u32, BodyId>,
    axes: &mut AxisSources<'_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let legacy_storage = types.has_legacy_feature_storage();
    let active_older = listed
        .iter()
        .filter(|entry| legacy_storage && entry.suppressed == Some(false))
        .map(|entry| entry.object)
        .collect::<BTreeSet<_>>();
    let sketch_indices = ir
        .design
        .sketches
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<BTreeMap<_, _>>();
    let mut sketch_by_owner = BTreeMap::new();
    for sketch in &ir.design.sketches {
        sketch_by_owner
            .entry(sketch.owner.clone())
            .or_insert_with(|| sketch.id.clone());
    }
    let mut entities_by_sketch = BTreeMap::<SketchId, Vec<usize>>::new();
    for (i, entity) in ir.design.sketch_entities.iter().enumerate() {
        entities_by_sketch
            .entry(entity.sketch.clone())
            .or_default()
            .push(i);
    }
    project_part_functions(
        cluster,
        types,
        listed,
        |function| {
            matches!(
                function,
                PROTRUSION_FUNCTION
                    | CUTOUT_FUNCTION
                    | crate::feature_list::SHEET_CUTOUT_FUNCTION
                    | REVOLVED_PROTRUSION_FUNCTION
                    | REVOLVED_CUTOUT_FUNCTION
            )
        },
        ir,
        losses,
        |feature, function, object, end, ir, losses| {
            let object_id = object.id;
            let id = &feature.id;
            let cut = !matches!(function, PROTRUSION_FUNCTION | REVOLVED_PROTRUSION_FUNCTION);
            let extruded = |losses: &mut Vec<LossNote>| {
                let profiles = crate::sketches::extrusion_profiles(cluster, types, object, end)?;
                let mut stated_profiles = Vec::new();
                let mut sketches = Vec::new();
                for &profile in &profiles {
                    if let Ok(sketch) = crate::sketches::stated_sketch(ir, id, profile, "extrusion")
                    {
                        stated_profiles.push(profile);
                        if !sketches.contains(&sketch) {
                            sketches.push(sketch);
                        }
                    }
                }
                if sketches.is_empty() {
                    return Err("no profile of the extrusion is a stated sketch".to_owned());
                }
                let selection = crate::sketches::profiles_selection(
                    ir,
                    cluster,
                    types,
                    id,
                    &stated_profiles,
                    false,
                    "extrusion",
                )?;
                let geometry = sketches
                    .iter()
                    .filter_map(|id| {
                        profile_of_selection_indexed(
                            ir,
                            id,
                            &selection,
                            &sketch_indices,
                            &entities_by_sketch,
                        )
                    })
                    .collect::<Vec<_>>();
                let run = ProfileRun {
                    geometry: &geometry,
                    sketch_count: sketches.len(),
                    profiles_read: stated_profiles.len(),
                    stored: profiles.len(),
                    cut,
                    keys,
                };
                let ReadExtrude {
                    mut operation,
                    profile_side_unread,
                    second_unread,
                    limit_note,
                    draft_note,
                } = extrude(
                    cluster,
                    types,
                    object,
                    end,
                    selection,
                    &run,
                    function != crate::feature_list::SHEET_CUTOUT_FUNCTION,
                )?;
                let has_draft = draft_note.is_some();
                let has_unread_second = second_unread.is_some();
                losses.extend(second_unread.map(|reason| {
                    SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "feature object {object_id:#x}: {reason}; the feature states its first extent only and leaves its members unstated"
                    ))
                }));
                let side = open_side::read(ir, cluster, types, object, end, &profiles, &run);
                losses.extend(limit_note.or_else(|| {
                    let FeatureOperation::Extrude(extrude) = &operation else {
                        return None;
                    };
                    limit_order::assumed_over_region(
                        object_id,
                        extrude.span.as_ref(),
                        side.as_ref(),
                        &geometry,
                    )
                }));
                losses.extend(draft_note);
                if function == crate::feature_list::SHEET_CUTOUT_FUNCTION {
                    let shifted = extrude_profile_shift(profiles.len())
                        .and_then(|shift| end.checked_add(shift))
                        .ok_or_else(|| "the parameter offset overflows".to_owned())?;
                    losses.extend(sheet_cut::state(
                        cluster,
                        types,
                        object,
                        shifted,
                        ir,
                        id,
                        &mut operation,
                    ));
                }
                let all_closed = profiles.len() > 1
                    && profiles.len() == stated_profiles.len()
                    && !profile_side_unread
                    && matches!(&side, Ok(open) if open.chains.is_empty())
                    && profiles.iter().all(|profile| {
                        crate::sketches::profile_is_closed_complete(cluster, types, *profile)
                    });
                if let FeatureOperation::Extrude(extrude) = &mut operation {
                    let ends = open_join::extrusion_ends(extrude.span.as_ref());
                    let target = &mut extrude.native_options;
                    let open = open_side::state(side, object.id, !cut, target, losses);
                    if open && !cut && active_older.contains(&object_id) {
                        open_join::state(object, &run, ends, target, losses);
                    }
                }
                if profile_side_unread {
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "feature object {object_id:#x}: the profile side does not read; the feature keeps its profiles and extent and leaves its members unstated"
                    )));
                }
                let unread = profiles
                    .len()
                    .checked_sub(stated_profiles.len())
                    .ok_or_else(|| "the unread profile count underflows".to_owned())?;
                if unread > 0 {
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "feature object {:#x}: {unread} of {} profiles do not read; the feature \
                         states the others and leaves its members unstated",
                        object_id,
                        profiles.len()
                    )));
                }
                if profiles.len() > 1
                    && !all_closed
                    && extrude_profile_shift(profiles.len())
                        .and_then(|shift| end.checked_add(shift))
                        .ok_or_else(|| "the parameter offset overflows".to_owned())
                        .and_then(|shifted| {
                            slot(object, shifted, multi_profile_slots::PROFILE_SIDE)
                        })?
                        == 0
                {
                    losses.push(SolidEdgeLossCode::FeatureProfileSideAssumed.note(format!(
                        "feature object {:#x}: the empty profile-side slot leaves an open or \
                         incomplete multi-profile run with no stated profile side; extent and \
                         direction use their stored operands",
                        object.id
                    )));
                }
                charge_key_point(&operation, object_id, losses);
                if ends_at_key_points(&operation).0 {
                    let shift = extrude_profile_shift(profiles.len())
                        .and_then(|shift| end.checked_add(shift))
                        .ok_or_else(|| "the parameter offset overflows".to_owned())?;
                    let slots = FeatureSlots::new(cluster, types, object, shift);
                    charge_external_vertex(&slots, DEPTH_AFTER_NAME, "", &mut operation, losses);
                }
                if profiles.len() > 1
                    && !combination::settled(ir, cluster, types, function, &profiles)
                {
                    losses.push(
                        SolidEdgeLossCode::FeatureProfileCombinationAssumed.note(format!(
                            "feature object {object_id:#x}: consecutive profiles are assumed to \
                             form one combined region set without a stored selector; disjoint, \
                             touching, crossing, non-coplanar, or spline profiles could instead \
                             bound holes or overlap"
                        )),
                    );
                }
                Ok((
                    operation,
                    unread > 0 || profile_side_unread || has_draft || has_unread_second,
                ))
            };
            let mut revolved = |losses: &mut Vec<LossNote>| {
                let stored = end
                    .checked_add(crate::sketches::PROFILE_AFTER_NAME)
                    .and_then(|at| View::u32_le_at(object.bytes, at));
                let sketch = stored
                    .and_then(|profile| {
                        crate::sketches::stated_sketch(ir, id, profile, "revolution").ok()
                    })
                    .or_else(|| sketch_by_owner.get(id).cloned())
                    .ok_or_else(|| "the revolution has no stated sketch".to_owned())?;
                let selection = stored
                    .and_then(|profile| {
                        crate::sketches::profiles_selection(
                            ir,
                            cluster,
                            types,
                            id,
                            &[profile],
                            false,
                            "revolution",
                        )
                        .ok()
                    })
                    .or_else(|| profile_selection(&sketch).ok())
                    .ok_or_else(|| "the revolution has no profile selection".to_owned())?;
                let profile = profile_of_selection_indexed(
                    ir,
                    &sketch,
                    &selection,
                    &sketch_indices,
                    &entities_by_sketch,
                )
                .ok_or_else(|| "the revolution has no profile geometry".to_owned())?;
                let run = ProfileRun {
                    geometry: std::slice::from_ref(&profile),
                    sketch_count: 1,
                    profiles_read: 1,
                    stored: 1,
                    cut,
                    keys,
                };
                revolve(cluster, types, object, end, selection, &run, losses).map(
                    |(mut operation, source)| {
                        if let FeatureOperation::Revolve(ref mut definition) = operation {
                            if let Some(Construction {
                                inputs,
                                resolved: Some(axis),
                                ..
                            }) = &mut definition.axis
                            {
                                let step = AxisStep {
                                    object: object_id,
                                    sketch: &sketch,
                                    profile: stored,
                                    subject: Subject::Whole,
                                };
                                *inputs = axes.inputs(ir, &step, source, axis, losses);
                            }
                            let profiles = stored.as_slice();
                            let side =
                                open_side::read(ir, cluster, types, object, end, profiles, &run);
                            let ends = open_join::revolution_ends(definition.span.as_ref());
                            let target = &mut definition.native_options;
                            let open = open_side::state(side, object.id, true, target, losses);
                            if open && !cut && active_older.contains(&object_id) {
                                open_join::state(object, &run, ends, target, losses);
                            }
                        }
                        (operation, false)
                    },
                )
            };
            let read = if matches!(
                function,
                REVOLVED_PROTRUSION_FUNCTION | REVOLVED_CUTOUT_FUNCTION
            ) {
                revolved(losses)
            } else {
                extruded(losses)
            };
            read.map_err(|reason: String| {
            (
                SolidEdgeLossCode::FeatureExtentUnread,
                format!(
                    "the extent of feature object {object_id:#x} ({function}) does not read: {reason}; the \
                     feature stays unresolved"
                ),
            )
        })
        },
    );
}

#[cfg(test)]
mod tests;
