// SPDX-License-Identifier: Apache-2.0
//! Extrude and revolve extents (`docs/formats/solidedge.md` §6): the extent
//! kind, side, depth, axis and angle of a protrusion, a cutout and a revolved
//! protrusion, stated on the feature's design operation.
//!
//! A feature whose slots do not resolve, or hold a value the specification
//! does not state, stays unresolved and adds `feature.extent-unread`. Stored
//! lengths are metres; the design states millimetres.

mod open_side;
mod sheet_cut;

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole,
    Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin, Revolve};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, SolidOutput, SymmetricMeasure, Targets,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OrderedSelection, PickTarget, Picked, Picks, Selection, Witness,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::features::feature_id;
use crate::features::part_functions;
use crate::features::Kind;
use crate::features::Listed;
use crate::layout::{
    between_planes_slots, double_value, extent_slots, hole_slots, key_point_extent,
    multi_profile_slots, ref_axis, revolve_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};

/// The class of a feature stored as a part function.
pub(crate) const PART_CLASS: &str = "CLSID_JMPart";
/// The class of a stored number.
pub(crate) const DOUBLE_CLASS: &str = "Double Value Object";
/// The class of a stored dimension.
pub(crate) const DIMENSION_CLASS: &str = "CLSID_JDim";
/// The class of a stored revolve axis.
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
const KIND_FROM_TO: f64 = 15.0;
/// A full turn of a revolved feature.
const KIND_FULL_TURN: f64 = 17.0;
const KIND_KEY_POINT: f64 = 72.0;
pub(crate) const KIND_THROUGH_ALL: f64 = 16.0;
/// The side values (§6.2).
pub(crate) const SIDE_AGAINST: f64 = 1.0;
pub(crate) const SIDE_ALONG: f64 = 2.0;
pub(crate) const SIDE_BOTH: f64 = 3.0;
/// Both sides of an extent that ends at faces or runs through all material.
const SIDE_BOTH_THROUGH: f64 = 6.0;

/// A stored enumeration value equals its code within this distance.
pub(crate) const EPS_CODE: f64 = 1e-9;
/// Minimum absolute cosine between a limiting plane normal and the profile normal.
const EPS_LIMIT_PARALLEL: f64 = 1e-9;
/// Two limiting planes are at least this far apart, in millimetres.
const EPS_LIMIT_DISTANCE: f64 = 1e-6;
/// A stored axis direction has unit length within this distance.
const EPS_AXIS_UNIT: f64 = 1e-6;
/// A profile point lies on the axis when its sense value is within this
/// bound, in square millimetres.
const EPS_ON_AXIS: f64 = 1e-9;
/// A sweep angle exceeds a full turn by no more than this, in radians.
const EPS_FULL_TURN: f64 = 1e-9;
/// Millimetres per metre.
pub(crate) const MM_PER_M: f64 = 1000.0;
/// Stored draft-treatment header and slot offsets past the function name
/// (shifted by [`extrude_profile_shift`] for multi-profile extrudes).
const DRAFT_HEADER_TAG: u32 = 0x3;
const DRAFT_TREATMENT_CODE: f64 = 173.0;
const DRAFT_CODE_HEADER_AFTER_NAME: usize = 448;
const DRAFT_CODE_MARK_AFTER_NAME: usize = 452;
const DRAFT_CODE_AFTER_NAME: usize = 456;
const DRAFT_ANGLE_AFTER_NAME: usize = 476;

/// What a feature function extends.
#[derive(Clone, Copy)]
enum Shape {
    /// An extruded protrusion (`cut` false) or cutout (`cut` true).
    Extrude { cut: bool },
    /// A revolved protrusion.
    Revolve { cut: bool },
}

fn shape(function: &str) -> Option<Shape> {
    Some(match function {
        "JMProtrusionFunction" => Shape::Extrude { cut: false },
        "JMCutoutFunction" | crate::features::SHEET_CUTOUT_FUNCTION => Shape::Extrude { cut: true },
        "JMRevolvedProtrusionFunction" => Shape::Revolve { cut: false },
        "JMRevolvedCutoutFunction" => Shape::Revolve { cut: true },
        _ => return None,
    })
}

/// The frame, the model-space end points of the lines, the circular and
/// elliptical curves, and the spline poles of a sketch, in millimetres.
pub(crate) struct Profile {
    frame: FrameValue,
    points: Vec<Vector3>,
    arcs: Vec<ModelArc>,
    /// The poles of the splines. A spline lies in the convex hull of its poles.
    poles: Vec<Vector3>,
}

impl Profile {
    /// Sample points of the profile curves: the line ends, the arc ends and
    /// the four quadrant points of each circle.
    pub(crate) fn samples(&self) -> Vec<Vector3> {
        let mut samples = self.points.clone();
        for arc in &self.arcs {
            let at = |t: f64| {
                let (cos, sin) = (t.cos(), t.sin());
                Vector3::new(
                    arc.centre.x + arc.u.x * cos + arc.v.x * sin,
                    arc.centre.y + arc.u.y * cos + arc.v.y * sin,
                    arc.centre.z + arc.u.z * cos + arc.v.z * sin,
                )
            };
            if arc.sweep >= std::f64::consts::TAU {
                for quarter in 0..4 {
                    samples.push(at(f64::from(quarter) * std::f64::consts::FRAC_PI_2));
                }
            } else {
                samples.push(at(arc.start));
                samples.push(at(arc.start + arc.sweep));
            }
        }
        samples
    }
}

/// A circle, ellipse or arc in model space: the points `centre + u cos t + v sin t`
/// for `t` from `start` through `sweep` radians.
struct ModelArc {
    centre: Vector3,
    u: Vector3,
    v: Vector3,
    start: f64,
    sweep: f64,
}

pub(crate) fn is(value: f64, code: f64) -> bool {
    (value - code).abs() <= EPS_CODE
}

/// Slot tag and mark words for single and list object references.
pub(crate) const TAG_ONE: u32 = 0x10;
pub(crate) const TAG_LIST: u32 = 0x8000_0010;
pub(crate) const MARK_REF: u32 = 0x8000_0000;
pub(crate) const MARK_ALT: u32 = 0x4000_0000;

/// Whether `bytes` holds the `(TAG_ONE, MARK_REF)` slot header at `at`.
pub(crate) fn has_slot_header(bytes: &[u8], at: usize) -> bool {
    View::u32_le_at(bytes, at) == Some(TAG_ONE)
        && at
            .checked_add(4)
            .and_then(|next| View::u32_le_at(bytes, next))
            == Some(MARK_REF)
}

/// Target identifier of a typed single-object slot whose header starts at `at`.
pub(crate) fn typed_one_slot(bytes: &[u8], at: usize) -> Option<u32> {
    if View::u32_le_at(bytes, at)? != TAG_ONE {
        return None;
    }
    let mark = View::u32_le_at(bytes, at.checked_add(4)?)?;
    if mark != MARK_REF && mark != MARK_ALT {
        return None;
    }
    View::u32_le_at(bytes, at.checked_add(8)?)
}

/// Target identifier of a typed one-item list slot whose header starts at `at`.
pub(crate) fn typed_list1_slot(bytes: &[u8], at: usize) -> Option<u32> {
    if View::u32_le_at(bytes, at)? != TAG_LIST
        || View::u32_le_at(bytes, at.checked_add(4)?)? != 1
        || View::u32_le_at(bytes, at.checked_add(8)?)? != MARK_REF
    {
        return None;
    }
    View::u32_le_at(bytes, at.checked_add(12)?)
}

/// Finite scalar value of a `Double Value Object` or `CLSID_JDim` target.
pub(crate) fn scalar_object(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    if id == 0 {
        return None;
    }
    let target = cluster.object(id)?;
    match types.class_name(target.form, target.flags) {
        Some(DOUBLE_CLASS) => {
            View::f64_le_at(target.bytes, double_value::VALUE).filter(|value| value.is_finite())
        }
        Some(DIMENSION_CLASS) => crate::dimension::value(target.bytes),
        _ => None,
    }
}

/// Three consecutive finite `f64` values starting at `at`.
pub(crate) fn vec3_at(bytes: &[u8], at: usize) -> Option<Vector3> {
    let x = View::f64_le_at(bytes, at)?;
    let y = View::f64_le_at(bytes, at.checked_add(8)?)?;
    let z = View::f64_le_at(bytes, at.checked_add(16)?)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Vector3::new(x, y, z))
}

/// The `u32` identifier stored `after` bytes past the function name ending at
/// `end`.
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

/// The object `id` names and its class.
pub(crate) fn named<'a>(
    cluster: &Cluster<'a>,
    types: &'a TypeTable,
    id: u32,
    what: &str,
) -> Result<(Object<'a>, &'a str), String> {
    if id == 0 {
        return Err(format!("the {what} slot names no object"));
    }
    let object = cluster
        .object(id)
        .ok_or_else(|| format!("the {what} object {id:#x} is not in the cluster"))?;
    let class = types
        .class_name(object.form, object.flags)
        .ok_or_else(|| format!("the {what} object {id:#x} has no class"))?;
    Ok((object, class))
}

/// The object `id` names, which is of class `class`.
pub(crate) fn named_of_class<'a>(
    cluster: &Cluster<'a>,
    types: &'a TypeTable,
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

pub(crate) fn real_at(object: &Object<'_>, at: usize, what: &str) -> Result<f64, String> {
    View::f64_le_at(object.bytes, at)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("the {what} object does not hold a finite value"))
}

/// The value of a `CLSID_JDim` (§7.1).
pub(crate) fn dimension_value(object: &Object<'_>, what: &str) -> Result<f64, String> {
    crate::dimension::value(object.bytes)
        .ok_or_else(|| format!("the {what} object is not a readable dimension"))
}

/// The value of a `Double Value Object`.
pub(crate) fn double_slot(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<f64, String> {
    let id = slot(object, end, after)?;
    let found = named_of_class(cluster, types, id, what, DOUBLE_CLASS)?;
    real_at(&found, double_value::VALUE, what)
}

/// The value of a `Double Value Object` slot that may be absent or empty.
/// `Ok(None)` where the record ends cleanly at or before the slot or the slot
/// names no object; `Err` where the slot starts and is cut off or names an
/// object that does not read.
pub(crate) fn optional_double_slot(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<Option<f64>, String> {
    let Some(id) = optional_slot(object, end, after)? else {
        return Ok(None);
    };
    let found = named_of_class(cluster, types, id, what, DOUBLE_CLASS)?;
    real_at(&found, double_value::VALUE, what).map(Some)
}

/// The value of the `CLSID_JDim` that the slot `after` names.
pub(crate) fn dimension_slot(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<f64, String> {
    let id = slot(object, end, after)?;
    let found = named_of_class(cluster, types, id, what, DIMENSION_CLASS)?;
    dimension_value(&found, what)
}

/// The value of a `CLSID_JDim` or a `Double Value Object`.
pub(crate) fn measure_slot(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<f64, String> {
    let id = slot(object, end, after)?;
    let (found, class) = named(cluster, types, id, what)?;
    match class {
        DOUBLE_CLASS => real_at(&found, double_value::VALUE, what),
        DIMENSION_CLASS => dimension_value(&found, what),
        other => Err(format!("the {what} object is of class {other}")),
    }
}

/// A sweep boolean: a protrusion joins, a cutout cuts. The document does
/// not name the bodies the boolean applies to, so its targets are unread.
pub(crate) fn output(cut: bool) -> SolidOutput {
    SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::Apply {
            op: if cut { BooleanOp::Cut } else { BooleanOp::Join },
            targets: Some(Targets::Selected(Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            })),
        }),
    }
}

pub(crate) fn profile_selection(sketch: &SketchId) -> Result<OrderedSelection, String> {
    input_selection(
        std::iter::once(PickTarget::Sketch(sketch.clone())),
        "the profile selection is invalid",
    )
}

/// A selection of the inputs `targets`, each picked by its identity alone.
/// `invalid` is the error where the targets are not a member set.
pub(crate) fn input_selection(
    targets: impl Iterator<Item = PickTarget>,
    invalid: &str,
) -> Result<OrderedSelection, String> {
    let picks = targets
        .map(|target| Picked {
            target,
            context: None,
            native: None,
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        })
        .collect();
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(picks).map_err(|_| invalid.to_owned())?),
        native: None,
    })
}

fn length(metres: f64) -> Result<Dimension<Length>, String> {
    Length::new(metres * MM_PER_M)
        .map(Dimension::Literal)
        .ok_or_else(|| "a stored length is not finite".to_owned())
}

fn key_point_limit(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Limit<Length>, String> {
    let extent = named_of_class(
        cluster,
        types,
        slot(object, end, DEPTH_AFTER_NAME)?,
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
        .and_then(|p| FinitePoint3::new(Point3::new(p.x, p.y, p.z)))
        .ok_or("the limiting vertex has no finite point of the vertex class")?;
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(cadmpeg_ir::design::names::NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: cadmpeg_ir::design::names::NativeNameValue::Integers(vec![i64::from(proxy_id)]),
        }),
        domain: None,
        witness: Some(Witness {
            point: Some(point),
            direction: None,
            endpoints: None,
            frame: None,
            curves: Vec::new(),
            surface: None,
            body: None,
        }),
        resolved: None,
        resolution: None,
    };
    Ok(Limit::ToPoint(Construction::<kinds::Point> {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(Selection {
                at: Anchor::Input,
                picks: Picks::Named(
                    Members::new(vec![pick])
                        .map_err(|_| "the limiting vertex selection is invalid")?,
                ),
                native: None,
            })),
            value: None,
            reversed: None,
        }],
        resolved: Some(point),
        ..Construction::default()
    }))
}

/// The order of two limiting planes along the profile normal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlaneOrder {
    /// The start plane is the lower one.
    Stored,
    /// The end plane is the lower one.
    Reversed,
    /// The planes cross in the profile, or no curve of the profile reads.
    Unproved,
}

/// The order of two planes whose height difference over the profile runs from
/// `low` to `high`, in millimetres. `None` where the planes coincide.
fn plane_order(low: f64, high: f64) -> Option<PlaneOrder> {
    let above = high > EPS_LIMIT_DISTANCE;
    let below = low < -EPS_LIMIT_DISTANCE;
    if !low.is_finite() || !high.is_finite() {
        return Some(PlaneOrder::Unproved);
    }
    match (above, below) {
        (true, false) => Some(PlaneOrder::Stored),
        (false, true) => Some(PlaneOrder::Reversed),
        (true, true) => Some(PlaneOrder::Unproved),
        (false, false) => None,
    }
}

/// The pick of the end operand of extent kind `15`, and the loss of its
/// reading. A whole-body pick is named by its body identifier and resolves
/// through `keys` (§7.6).
fn end_pick(
    object: &Object<'_>,
    end_operand: &Object<'_>,
    keys: &BTreeMap<u32, BodyId>,
) -> (Picked, Option<LossNote>) {
    let (native, witness, resolved, note) = if let Some(key) =
        crate::proxy::picked_body(end_operand.bytes)
    {
        let body = keys.get(&key);
        let note = if body.is_some() {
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
            body.map(|body| vec![EntityRef::Body(body.clone())]),
            Some(note),
        )
    } else {
        let witness = crate::proxy::face_witness(end_operand.bytes);
        let reason = if witness.is_none() {
            Some("the end face does not state a plane, a cylinder or a spline surface")
        } else if crate::proxy::has_several_records(end_operand.bytes) {
            Some("the end operand selects several faces and the limit states the first one")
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
        (value, witness, None, note)
    };
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: Some(cadmpeg_ir::design::names::NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: native,
        }),
        domain: None,
        witness,
        resolved,
        resolution: None,
    };
    (pick, note)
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
            crate::patterns::PLANE_CLASS,
        )?;
        crate::reference_planes::plane(&plane)
    };
    let start = read_plane(slot(object, end, between_planes_slots::START_PLANE)?)?;
    let normal = Vector3::from(frame.z_axis);
    let height = |plane: &Construction<kinds::Plane>| {
        let value = plane
            .resolved
            .as_ref()
            .ok_or("the limiting plane has no position")?;
        let n = Vector3::from(value.normal);
        let denominator = n.dot(normal);
        if denominator.abs() <= EPS_LIMIT_PARALLEL {
            return Err("a limiting plane is perpendicular to the profile plane");
        }
        let gradient = Vector3::new(-n.x / denominator, -n.y / denominator, -n.z / denominator);
        let origin = value.origin.get();
        Ok((
            n.dot(Vector3::new(origin.x, origin.y, origin.z)) / denominator,
            gradient,
        ))
    };
    let first = height(&start)?;
    let mut start = Limit::ToPlane(start);
    let (mut stop, swap, note) = if plane_id != 0 {
        let plane = read_plane(plane_id)?;
        let second = height(&plane)?;
        let gradient = Vector3::new(
            second.1.x - first.1.x,
            second.1.y - first.1.y,
            second.1.z - first.1.z,
        );
        let constant = second.0 - first.0;
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        let mut include = |value: f64| {
            low = low.min(value);
            high = high.max(value);
        };
        if gradient.norm() <= EPS_LIMIT_PARALLEL {
            include(constant);
        }
        for profile in run.geometry {
            for point in profile.points.iter().chain(&profile.poles) {
                include(constant + gradient.dot(*point));
            }
            for arc in &profile.arcs {
                arc_extrema(
                    arc,
                    constant + gradient.dot(arc.centre),
                    |v| gradient.dot(v),
                    &mut include,
                );
            }
        }
        let order = plane_order(low, high).ok_or("the limiting planes coincide in the profile")?;
        let note = (order == PlaneOrder::Unproved).then(|| {
            SolidEdgeLossCode::FeatureLimitOrderAssumed.note(format!(
                "feature object {:#x}: the profile curves do not establish the order of the limiting planes; the extent is assumed to run from the stored start plane to the stored end plane",
                object.id
            ))
        });
        (Limit::ToPlane(plane), order == PlaneOrder::Reversed, note)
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
                target: Selection {
                    at: Anchor::Input,
                    picks: Picks::Named(
                        Members::new(vec![pick])
                            .map_err(|_| "the end face selection is invalid")?,
                    ),
                    native: None,
                },
                offset: None,
                extend: None,
                far: None,
            },
            against.ok_or("the side slot of an extent to an end face names no object")?,
            note,
        )
    };
    if swap {
        std::mem::swap(&mut start, &mut stop);
    }
    Ok((
        Span::Between {
            start: Box::new(start),
            end: Box::new(stop),
        },
        note,
    ))
}

/// The profiles of a protrusion or cutout: the geometry of the profiles that
/// read, and the count of the stored run. `keys` maps body identifiers to
/// stored bodies.
#[derive(Clone, Copy)]
struct ProfileRun<'a> {
    geometry: &'a [Profile],
    sketch_count: usize,
    profiles_read: usize,
    stored: usize,
    cut: bool,
    keys: &'a BTreeMap<u32, BodyId>,
}

/// The operation of a protrusion or cutout, whether its profile side is
/// unread, the loss of its limits, and any stored draft angle not transferred.
struct ReadExtrude {
    operation: FeatureOperation,
    profile_side_unread: bool,
    limit_note: Option<LossNote>,
    draft_note: Option<LossNote>,
}

/// Return a loss note when an extrude carries a stored draft treatment whose
/// angle cannot yet be transferred with a verified sign rule.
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
    let code = double_slot(
        cluster,
        types,
        object,
        shifted_end,
        DRAFT_CODE_AFTER_NAME,
        "draft code",
    )
    .ok()?;
    if !is(code, DRAFT_TREATMENT_CODE) {
        return None;
    }
    let detail = match dimension_slot(
        cluster,
        types,
        object,
        shifted_end,
        DRAFT_ANGLE_AFTER_NAME,
        "draft angle",
    ) {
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
    let draft_note = unread_extrude_draft(cluster, types, object, end);
    let profile_side_unread = (|| -> Result<(), String> {
        if stored > 1 && slot(object, end, multi_profile_slots::PROFILE_SIDE)? != 0 {
            double_slot(
                cluster,
                types,
                object,
                end,
                multi_profile_slots::PROFILE_SIDE,
                "profile side",
            )?;
        }
        Ok(())
    })()
    .is_err();
    let kind = double_slot(cluster, types, object, end, KIND_AFTER_NAME, "extent kind")?;
    if is(kind, KIND_FROM_TO) {
        let side = optional_double_slot(cluster, types, object, end, SIDE_AFTER_NAME, "side")?;
        if side.is_some_and(|side| !is(side, SIDE_ALONG) && !is(side, SIDE_AGAINST)) {
            return Err("the side of extent kind 15 is not 1 or 2".to_owned());
        }
        let (span, limit_note) = profile_geometry
            .first()
            .filter(|_| profile_geometry.len() == run.sketch_count)
            .map(|profile| &profile.frame)
            .ok_or_else(|| "the profile plane has no position".to_owned())
            .and_then(|frame| {
                between_planes(
                    cluster,
                    types,
                    object,
                    end,
                    frame,
                    run,
                    side.map(|side| is(side, SIDE_AGAINST)),
                )
            })
            .map_err(|reason| {
                format!("the limiting planes of extent kind 15 do not read: {reason}")
            })?;
        return Ok(ReadExtrude {
            operation: extrusion(selection, span, false, cut),
            profile_side_unread,
            limit_note,
            draft_note,
        });
    }
    let side = double_slot(cluster, types, object, end, SIDE_AFTER_NAME, "side")?;
    let through = is(kind, KIND_THROUGH_ALL) || is(kind, KIND_THROUGH_NEXT);
    let both = is(side, SIDE_BOTH) || (through && is(side, SIDE_BOTH_THROUGH));
    let against = is(side, SIDE_AGAINST);
    if !both && !against && !is(side, SIDE_ALONG) {
        return Err(format!("the side value {side} is not 1, 2 or 3"));
    }
    let span = if is(kind, KIND_FINITE) {
        let depth = measure_slot(cluster, types, object, end, DEPTH_AFTER_NAME, "depth")?;
        if depth <= 0.0 {
            return Err(format!("the depth {depth} is not positive"));
        }
        let amount = length(depth)?;
        if both {
            // The stored depth is the total extent of both sides.
            Span::Symmetric {
                amount: Some(amount),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            }
        } else {
            Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(amount)),
            }
        }
    } else if is(kind, KIND_KEY_POINT) {
        let limit = Box::new(key_point_limit(cluster, types, object, end)?);
        if both {
            Span::Symmetric {
                amount: None,
                measure: None,
                limit: Some(limit),
            }
        } else {
            Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: limit,
            }
        }
    } else if through {
        let limit = || {
            if is(kind, KIND_THROUGH_ALL) {
                Limit::ThroughAll
            } else {
                Limit::Next
            }
        };
        Span::Between {
            start: Box::new(if both { limit() } else { Limit::AtOrigin }),
            end: Box::new(limit()),
        }
    } else {
        return Err(format!("the extent kind {kind} is not 13, 14, 16 or 72"));
    };
    Ok(ReadExtrude {
        operation: extrusion(selection, span, against, cut),
        profile_side_unread,
        limit_note: None,
        draft_note,
    })
}

fn extrusion(
    profile: OrderedSelection,
    span: Span<Length>,
    against: bool,
    cut: bool,
) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude {
        profile,
        loops: None,
        direction: Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(against)),
        }),
        origin: Some(ExtrudeOrigin::ProfilePlane),
        span: Some(span),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: output(cut),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

fn axis(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<AxisValue, String> {
    axis_at(cluster, types, object, end, AXIS_AFTER_NAME)
}

/// The axis of the `CLSID_JMRefAxis` object stored `after` bytes past the
/// function name ending at `end` (§6.4), in millimetres.
pub(crate) fn axis_at(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Result<AxisValue, String> {
    let id = slot(object, end, after)?;
    let found = named_of_class(cluster, types, id, "axis", AXIS_CLASS)?;
    if found.bytes.get(ref_axis::MARKER).copied() != Some(ref_axis::MARKER_VALUE) {
        return Err("the axis object does not carry the axis marker".to_owned());
    }
    let point = vec3_at(found.bytes, ref_axis::POINT)
        .ok_or_else(|| "the axis object does not hold finite values".to_owned())?;
    let direction = vec3_at(found.bytes, ref_axis::DIRECTION)
        .ok_or_else(|| "the axis object does not hold finite values".to_owned())?;
    if (direction.norm() - 1.0).abs() > EPS_AXIS_UNIT {
        return Err("the axis direction is not a unit vector".to_owned());
    }
    Ok(AxisValue {
        origin: FinitePoint3::new(Point3::new(
            point.x * MM_PER_M,
            point.y * MM_PER_M,
            point.z * MM_PER_M,
        ))
        .ok_or_else(|| "the axis point is not finite".to_owned())?,
        direction: UnitVector3::normalized(direction)
            .ok_or_else(|| "the axis direction is not a unit vector".to_owned())?,
    })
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

/// Visit the values at the ends and any interior extrema of
/// `base + side(arc.u) * cos(t) + side(arc.v) * sin(t)` over `arc`.
fn arc_extrema(
    arc: &ModelArc,
    base: f64,
    side: impl Fn(Vector3) -> f64,
    mut include: impl FnMut(f64),
) {
    let (k1, k2) = (side(arc.u), side(arc.v));
    let at = |t: f64| base + k1 * t.cos() + k2 * t.sin();
    include(at(arc.start));
    include(at(arc.start + arc.sweep));
    let peak = k2.atan2(k1);
    for extreme in [peak, peak + std::f64::consts::PI] {
        if (extreme - arc.start).rem_euclid(std::f64::consts::TAU) <= arc.sweep {
            include(at(extreme));
        }
    }
}

/// The sign of the rotation about `axis` that moves the profile towards its
/// normal `A`. A profile point `p` off the axis moves in direction
/// `D x (p - c)` under a positive rotation about `D` through `c`, so the
/// sign is that of `A . (D x (p - c))`. Along an arc that value is
/// `k0 + k1 cos t + k2 sin t`, so its ends and the two extremes inside its
/// span bound it. `Err` where the profile has no point off the axis or points
/// on both sides of it for a partial turn.
fn towards_normal(axis: &AxisValue, profile: &Profile, full_turn: bool) -> Result<f64, String> {
    let normal = Vector3::from(profile.frame.z_axis);
    let direction = Vector3::from(axis.direction);
    let centre = axis.origin.get();
    let (mut positive, mut negative) = (false, false);
    let mut classify = |sense: f64| {
        if sense > EPS_ON_AXIS {
            positive = true;
        } else if sense < -EPS_ON_AXIS {
            negative = true;
        }
    };
    let side = |vector: Vector3| normal.dot(direction.cross(vector));
    for point in &profile.points {
        classify(side(Vector3::new(
            point.x - centre.x,
            point.y - centre.y,
            point.z - centre.z,
        )));
    }
    for arc in &profile.arcs {
        let k0 = side(Vector3::new(
            arc.centre.x - centre.x,
            arc.centre.y - centre.y,
            arc.centre.z - centre.z,
        ));
        arc_extrema(arc, k0, side, &mut classify);
    }
    match (positive, negative) {
        (true, false) => Ok(1.0),
        (false, true) => Ok(-1.0),
        (true, true) if full_turn => Ok(1.0),
        (true, true) => Err("the profile lies on both sides of the axis".to_owned()),
        (false, false) => Err("the profile has no point off the axis".to_owned()),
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
) -> Result<FeatureOperation, String> {
    let Some(profile) = run.geometry.first() else {
        return Err("the revolution has no profile geometry".to_owned());
    };
    let kind = double_slot(cluster, types, object, end, KIND_AFTER_NAME, "extent kind")?;
    if !is(kind, KIND_FINITE) && !is(kind, KIND_FULL_TURN) {
        return Err(format!(
            "the extent kind {kind} of a revolve is not 13 or 17"
        ));
    }
    let side = double_slot(cluster, types, object, end, SIDE_AFTER_NAME, "side")?;
    let axis = axis(cluster, types, object, end)?;
    let angle = measure_slot(cluster, types, object, end, ANGLE_AFTER_NAME, "angle")?;
    if angle <= 0.0 || angle > std::f64::consts::TAU + EPS_FULL_TURN {
        return Err(format!("the sweep angle {angle} is not in (0, 2*pi]"));
    }
    let (span, sense_assumed) = if is(side, SIDE_BOTH) {
        // The stored angle is the total sweep of both sides.
        (
            Span::Symmetric {
                amount: Some(Dimension::Literal(
                    Angle::new(angle).ok_or_else(|| "the sweep angle is not finite".to_owned())?,
                )),
                measure: Some(SymmetricMeasure::Total),
                limit: None,
            },
            false,
        )
    } else {
        let full_turn = is(angle, std::f64::consts::TAU);
        let (towards, assumed) = match towards_normal(&axis, profile, false) {
            Ok(sign) => (sign, false),
            Err(_) if full_turn => (towards_normal(&axis, profile, true)?, true),
            Err(reason) => return Err(reason),
        };
        let sign = if is(side, SIDE_ALONG) {
            towards
        } else if is(side, SIDE_AGAINST) {
            -towards
        } else {
            return Err(format!("the side value {side} is not 1, 2 or 3"));
        };
        (
            Span::Between {
                start: Box::new(Limit::AtOrigin),
                end: Box::new(Limit::Amount(Dimension::Literal(
                    Angle::new(sign * angle)
                        .ok_or_else(|| "the sweep angle is not finite".to_owned())?,
                ))),
            },
            assumed,
        )
    };
    if sense_assumed {
        losses.push(SolidEdgeLossCode::FeatureRevolveSenseAssumed.note(format!(
            "feature object {:#x}: the full-turn profile crosses the axis; positive rotation is assumed for side 2 and negative rotation for side 1; an edit to a partial angle requires a side choice",
            object.id
        )));
    }
    let operation = FeatureOperation::Revolve(Box::new(Revolve {
        profile: selection,
        loops: None,
        axis: Some(Construction::<kinds::Axis> {
            resolved: Some(axis),
            ..Construction::default()
        }),
        span: Some(span),
        fit: None,
        output: output(run.cut),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }));
    if is(kind, KIND_FULL_TURN) && !is(angle, std::f64::consts::TAU) {
        losses.push(SolidEdgeLossCode::FeatureRevolveAngleAssumed.note(format!(
            "feature object {:#x}: extent kind 17 is a full turn, but the stored sweep angle is smaller; the stored angle is assumed to be the extent",
            object.id
        )));
    }
    Ok(operation)
}

/// The model-space point of profile coordinates (`u`, `v`), in millimetres.
pub(crate) fn model_point(frame: &FrameValue, u: f64, v: f64) -> Vector3 {
    let origin = frame.origin.get();
    let x = Vector3::from(frame.x_axis);
    let y = Vector3::from(frame.y_axis);
    Vector3::new(
        origin.x + u * x.x + v * y.x,
        origin.y + u * x.y + v * y.y,
        origin.z + u * x.z + v * y.z,
    )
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

/// Entity identifiers in `selection` belonging to `sketch`, or `None` when
/// `selection` picks the whole `sketch` (or selects no entity of `sketch`).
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
        entity.sketch == sketch.id && filter.as_ref().is_none_or(|set| set.contains(&entity.id))
    });
    Some(profile_geometry_of(frame, entities))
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

fn profile_geometry_of<'a>(
    frame: FrameValue,
    entities: impl Iterator<
        Item = &'a cadmpeg_ir::design::ops::sketch::SketchEntity<
            cadmpeg_ir::design::ops::sketch::Planar,
        >,
    >,
) -> Profile {
    let mut points = Vec::new();
    let mut arcs = Vec::new();
    let mut poles = Vec::new();
    let (x, y) = (Vector3::from(frame.x_axis), Vector3::from(frame.y_axis));
    let scaled = |axis: Vector3, r: f64| Vector3::new(axis.x * r, axis.y * r, axis.z * r);
    for entity in entities {
        let EntityDefinition::Free(curve) = &entity.definition else {
            continue;
        };
        let mut at = |u: f64, v: f64| points.push(model_point(&frame, u, v));
        match curve {
            PlanarCurve::Line { start, end } => {
                at(start.get().u, start.get().v);
                at(end.get().u, end.get().v);
            }
            PlanarCurve::Circle { center, radius } => {
                let (c, r) = (center.get(), radius.get());
                arcs.push(ModelArc {
                    centre: model_point(&frame, c.u, c.v),
                    u: scaled(x, r),
                    v: scaled(y, r),
                    start: 0.0,
                    sweep: std::f64::consts::TAU,
                });
            }
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let (c, r) = (center.get(), radius.get());
                arcs.push(ModelArc {
                    centre: model_point(&frame, c.u, c.v),
                    u: scaled(x, r),
                    v: scaled(y, r),
                    start: start.get(),
                    sweep: (end.get() - start.get()).rem_euclid(std::f64::consts::TAU),
                });
            }
            PlanarCurve::Ellipse {
                center,
                major,
                radii: [first, second],
                range,
            } => {
                let (c, [du, dv]) = (center.get(), major.get());
                let (first, second) = (first.get(), second.get());
                let [start, sweep] = range.map_or([0.0, std::f64::consts::TAU], |[start, end]| {
                    let sweep = (end.get() - start.get()).rem_euclid(std::f64::consts::TAU);
                    [start.get(), sweep]
                });
                let combined = |across: f64, up: f64| {
                    Vector3::new(
                        x.x * across + y.x * up,
                        x.y * across + y.y * up,
                        x.z * across + y.z * up,
                    )
                };
                arcs.push(ModelArc {
                    centre: model_point(&frame, c.u, c.v),
                    u: combined(first * du, first * dv),
                    v: combined(-second * dv, second * du),
                    start,
                    sweep,
                });
            }
            PlanarCurve::Nurbs(spline) => poles.extend(
                spline
                    .control_points()
                    .iter()
                    .map(|pole| model_point(&frame, pole.get().u, pole.get().v)),
            ),
            _ => {}
        }
    }
    Profile {
        frame,
        points,
        arcs,
        poles,
    }
}

/// The object of the first listed feature that can make or change a body:
/// a function or a pattern group. Sketches, planes and folders precede it.
fn first_feature(listed: &[Listed]) -> Option<u32> {
    listed
        .iter()
        .find(|entry| matches!(entry.kind, Kind::Function(_) | Kind::Group))
        .map(|entry| entry.object)
}

/// A protrusion that no feature precedes creates the part's first body.
fn create_body(operation: &mut FeatureOperation) {
    let Some(output) = operation.solid_output_mut() else {
        return;
    };
    if matches!(
        output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    ) {
        output.boolean = Some(Boolean::NewBody);
    }
}

/// Let the first listed feature create the part's body where it is a
/// protrusion of any kind (§6.1).
pub(crate) fn create_first_body(listed: &[Listed], ir: &mut CadIr) {
    let Some(id) = first_feature(listed).map(feature_id) else {
        return;
    };
    if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
        create_body(&mut feature.definition.operation);
    }
}

/// State the extent of each extrude and revolve feature whose profile is a
/// stated sketch. A feature that does not read keeps its unresolved operation
/// and adds `feature.extent-unread`.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    keys: &BTreeMap<u32, BodyId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = crate::features::feature_indices(&ir.design.features);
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
    for (object_id, function, object, end) in part_functions(cluster, types, listed, |_| true) {
        let Some(shape) = shape(function) else {
            continue;
        };
        let id = feature_id(object_id);
        let mut unread = 0_usize;
        let read = match shape {
            Shape::Extrude { cut } => (|| {
                let profiles = crate::sketches::extrusion_profiles(cluster, types, &object, end)?;
                let mut stated_profiles = Vec::new();
                let mut sketches = Vec::new();
                for &profile in &profiles {
                    if let Ok(sketch) =
                        crate::sketches::stated_sketch(ir, &id, profile, "extrusion")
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
                    &id,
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
                    limit_note,
                    draft_note,
                } = extrude(cluster, types, &object, end, selection, &run)?;
                let has_draft = draft_note.is_some();
                losses.extend(limit_note);
                losses.extend(draft_note);
                if function == crate::features::SHEET_CUTOUT_FUNCTION {
                    let shifted = extrude_profile_shift(profiles.len())
                        .and_then(|shift| end.checked_add(shift))
                        .ok_or_else(|| "the parameter offset overflows".to_owned())?;
                    losses.extend(sheet_cut::state(
                        cluster,
                        types,
                        &object,
                        shifted,
                        ir,
                        &id,
                        &mut operation,
                    ));
                }
                let side = open_side::read(ir, cluster, types, &object, end, &profiles, &run);
                let all_closed = profiles.len() > 1
                    && profiles.len() == stated_profiles.len()
                    && !profile_side_unread
                    && matches!(&side, Ok((options, _)) if options.is_empty())
                    && profiles.iter().all(|profile| {
                        crate::sketches::profile_is_closed_complete(cluster, types, *profile)
                    });
                if let FeatureOperation::Extrude(extrude) = &mut operation {
                    let target = &mut extrude.native_options;
                    open_side::state(side, object.id, !cut, target, losses);
                }
                if profile_side_unread {
                    losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                        "feature object {object_id:#x}: the profile side does not read; the feature keeps its profiles and extent and leaves its members unstated"
                    )));
                }
                unread = profiles.len() - stated_profiles.len();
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
                            slot(&object, shifted, multi_profile_slots::PROFILE_SIDE)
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
                if matches!(&operation, FeatureOperation::Extrude(extrude)
                    if matches!(&extrude.span, Some(Span::Between { start, end })
                        if matches!(start.as_ref(), Limit::ToPlane(_)) || matches!(end.as_ref(), Limit::ToPlane(_))))
                {
                    losses.push(SolidEdgeLossCode::FeatureLimitPlanesAssumed.note(format!(
                        "feature object {object_id:#x}: the start reference plane and end reference plane or topology proxy are assumed to limit the extent; an end face uses the proxy identifier and an end body its body identifier as a native pick"
                    )));
                }
                let (key_point, both) = match &operation {
                    FeatureOperation::Extrude(extrude) => match &extrude.span {
                        Some(Span::Between { end, .. }) => {
                            (matches!(end.as_ref(), Limit::ToPoint(_)), false)
                        }
                        Some(Span::Symmetric {
                            limit: Some(limit), ..
                        }) => (matches!(limit.as_ref(), Limit::ToPoint(_)), true),
                        _ => (false, false),
                    },
                    _ => (false, false),
                };
                if key_point && both {
                    losses.push(SolidEdgeLossCode::FeatureKeyPointSidesAssumed.note(format!(
                        "feature object {object_id:#x}: the extent to both sides is assumed to reach the key point on one side and the same distance on the other"
                    )));
                }
                if key_point {
                    losses.push(SolidEdgeLossCode::FeatureKeyPointPickAssumed.note(
                        format!("feature object {object_id:#x}: the key point limit uses the topology proxy identifier as a native vertex pick; its portable persistent topology reference is not resolved")
                    ));
                }
                if profiles.len() > 1 {
                    losses.push(
                        SolidEdgeLossCode::FeatureProfileCombinationAssumed.note(format!(
                            "feature object {object_id:#x}: consecutive profiles are assumed to \
                             form one combined region set without a stored selector; disjoint, \
                             touching, crossing, non-coplanar, or spline profiles could instead \
                             bound holes or overlap"
                        )),
                    );
                }
                unread += usize::from(profile_side_unread) + usize::from(has_draft);
                Ok(operation)
            })(),
            Shape::Revolve { cut } => {
                let stored = end
                    .checked_add(crate::sketches::PROFILE_AFTER_NAME)
                    .and_then(|at| View::u32_le_at(object.bytes, at));
                let sketch = stored
                    .and_then(|profile| {
                        crate::sketches::stated_sketch(ir, &id, profile, "revolution").ok()
                    })
                    .or_else(|| sketch_by_owner.get(&id).cloned());
                let Some(sketch) = sketch else {
                    continue;
                };
                let selection = stored
                    .and_then(|profile| {
                        crate::sketches::profiles_selection(
                            ir,
                            cluster,
                            types,
                            &id,
                            &[profile],
                            false,
                            "revolution",
                        )
                        .ok()
                    })
                    .or_else(|| profile_selection(&sketch).ok());
                let (Some(selection), Some(profile)) = (
                    selection.clone(),
                    selection.and_then(|sel| {
                        profile_of_selection_indexed(
                            ir,
                            &sketch,
                            &sel,
                            &sketch_indices,
                            &entities_by_sketch,
                        )
                    }),
                ) else {
                    continue;
                };
                let run = ProfileRun {
                    geometry: std::slice::from_ref(&profile),
                    sketch_count: 1,
                    profiles_read: 1,
                    stored: 1,
                    cut,
                    keys,
                };
                revolve(cluster, types, &object, end, selection, &run, losses).map(
                    |mut operation| {
                        if let FeatureOperation::Revolve(ref mut definition) = operation {
                            let profiles = stored.as_slice();
                            let side =
                                open_side::read(ir, cluster, types, &object, end, profiles, &run);
                            let target = &mut definition.native_options;
                            // Several chains are settled for extruded cutouts only.
                            open_side::state(side, object.id, true, target, losses);
                        }
                        operation
                    },
                )
            }
        };
        match read {
            Ok(operation) => {
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    feature.definition.operation = operation;
                    if unread > 0 {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                    }
                }
            }
            Err(reason) => {
                if let Some(feature) = feature_indices
                    .get(&id)
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                }
                losses.push(SolidEdgeLossCode::FeatureExtentUnread.note(format!(
                    "the extent of feature object {object_id:#x} ({function}) does not read: {reason}; the \
                     feature stays unresolved"
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests;
