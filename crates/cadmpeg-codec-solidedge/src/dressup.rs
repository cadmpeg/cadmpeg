// SPDX-License-Identifier: Apache-2.0
//! Holes, rounds, chamfers and thin walls (`docs/formats/solidedge.md` §7),
//! stated on the feature's design operation.
//!
//! A feature whose slots do not resolve, or hold a value the specification
//! does not state, stays unresolved and adds `feature.dressup-unread`. The
//! edges a round or a chamfer selects carry the stored line or circle
//! geometry and arc end points (§7.6), and the open faces of a thin wall carry
//! their stored surfaces. Every other selection is a topology proxy that the
//! decoder does not read; it is stated as an unread selection. An unread or
//! incomplete selection adds one `feature.selection-unread` note for the
//! document. The stations of a variable-radius round read from the
//! proxies of its vertices. Stored lengths are metres and stored angles are
//! radians; the design states millimetres, except the inline thread diameters
//! and thread depth, which use the unit of the thread standard.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, FrameValue, InputReference, InputRole, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Bore, CenterSource, Chamfer, ChamferSet, ChamferSize, Cone, Fillet,
    FilletSection, FilletSet, FilletSize, Hole, HoleHead, HolePositions, HoleShape, ShellFeature,
    StationAt, Stations, ThreadLength, ThreadSpec, ValueStation,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Targets, Thickness, WallSide};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, PickTarget, Picks, PrincipalEntity, Selection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    FinitePoint3, Fraction, InteriorAngle, Length, NonNegativeLength, PositiveLength, UnitVector3,
};

use crate::extents::{
    model_point, named_of_class, nonnegative_length, positive_length, simple_limit, slot,
    FeatureSlots, KIND_AFTER_NAME_HOLE, KIND_FROM_TO, SIDE_AFTER_NAME_HOLE,
};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::{
    chamfer_slots, hole_2d, hole_prop_data, hole_slots, hole_thread, round_slots, thin_wall_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{
    counted_name_ends, dressup_edge_selection, edge_line, face_selection, selects_one_edge,
    vertex_point, PROXY_CLASS,
};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{
    profile_members, profiles_selection, HOLE_2D_CLASS, PROFILE_AFTER_NAME_SHORT,
};
use crate::slots::ScalarSlot::{Double, JDim, Measure};
use crate::slots::{is, is_double_class, named, profile_side, real_at, SIDE_BOTH};
use crate::units::MM_PER_M;

mod edge_run;

/// The native option of a hole that drills to both sides of its profile plane
/// (§7.2).
const HOLE_SIDE_KEY: &str = "solidedge:hole-side";
const HOLE_THREAD_DEPTH_KEY: &str = "solidedge:thread-depth";

const EPS_PLANE_PARALLEL: f64 = 1e-9;
const EPS_PLANE_DISTANCE: f64 = 1e-6;
const EPS_NOMINAL_DIAMETER: f64 = 1e-6;

const PROP_DATA_CLASS: &str = "CLSID_JMHolePropData";

/// Bytes from the end of a function name to each hole slot (§7.2).
const HOLE_PROP_AFTER_NAME: usize = hole_slots::PROPERTIES;
const HOLE_COUNTERBORE_DEPTH_AFTER_NAME: usize = hole_slots::COUNTERBORE_DEPTH;
const HOLE_SINK_ANGLE_AFTER_NAME: usize = hole_slots::SINK_ANGLE;
const HOLE_DEPTH_AFTER_NAME: usize = hole_slots::DEPTH;

/// Bytes from the end of a function name to the slots of a round (§7.3).
const ROUND_PROXY_AFTER_NAME: usize = round_slots::PROXY;
const ROUND_KIND_AFTER_NAME: usize = round_slots::KIND;
const ROUND_RADIUS_AFTER_NAME: usize = round_slots::RADIUS;
pub(crate) const ROUND_STRIDE: usize = 20;
/// Bytes from the end of a function name to the vertex proxies of a round with
/// `n` sets: `ROUND_VERTICES_BASE + ROUND_VERTICES_PER_SET * n` (§7.3).
const ROUND_VERTICES_BASE: usize = 108;
const ROUND_VERTICES_PER_SET: usize = 60;
const SECTION_GAP: usize = 12;

/// Bytes from the end of a function name to each chamfer slot (§7.4).
const CHAMFER_TYPE_AFTER_NAME: usize = chamfer_slots::KIND;
/// The face on which the first setback lies (§7.4).
const CHAMFER_REFERENCE_AFTER_NAME: usize = chamfer_slots::REFERENCE;
const CHAMFER_EDGES_AFTER_NAME: usize = chamfer_slots::EDGES;
const CHAMFER_FIRST_AFTER_NAME: usize = chamfer_slots::FIRST;
const CHAMFER_SECOND_AFTER_NAME: usize = chamfer_slots::SECOND;
/// Bytes from the edge slot of one chamfer set to that of the next.
const CHAMFER_STRIDE: usize = 20;

/// Bytes from the end of a function name to each thin-wall slot (§7.5).
const THINWALL_TYPE_AFTER_NAME: usize = thin_wall_slots::KIND;
const THINWALL_THICKNESS_AFTER_NAME: usize = thin_wall_slots::THICKNESS;
const THINWALL_FACES_AFTER_NAME: usize = thin_wall_slots::FACES;
/// The thin-wall type that hollows the body inward (§7.5).
const THINWALL_INWARD: f64 = 4.0;

/// The hole types of `CLSID_JMHolePropData` (§7.2).
const HOLE_SIMPLE: u32 = 0;
const HOLE_COUNTERSINK: u32 = 1;
const HOLE_COUNTERBORE: u32 = 2;
const HOLE_TAPPED: u32 = 3;
/// Counted update function names preceding the inline thread block (§7.2).
const HOLE_UPDATE_NAMES: [&[u8]; 2] = [
    b"JMHoleDataToHole2dUpdateFunc\0",
    b"JMDimToHoleDataUpdateFunc\0",
];

/// The set kinds of a round (§7.3).
const SET_CONSTANT_RADIUS: f64 = 1.0;
const SET_VARIABLE_RADIUS: f64 = 2.0;

const EPS_SAME_BORE_M: f64 = 1e-9;
const EPS_SAME_VERTEX_MM: f64 = 1e-3;

/// The chamfer types (§7.4).
const CHAMFER_EQUAL: f64 = 41.0;
const CHAMFER_DISTANCE_ANGLE: f64 = 42.0;
const CHAMFER_TWO_DISTANCES: f64 = 43.0;

#[derive(Default)]
struct ThreadNotes {
    unread: bool,
    standard_absent: bool,
    depth_assumed: bool,
}

struct Read {
    operation: FeatureOperation,
    /// Why each operand that the operation leaves out does not read.
    unread: Vec<String>,
    selection_unread: bool,
    thread: ThreadNotes,
    radii_assumed: usize,
    second_side_unstated: bool,
    notes: Vec<LossNote>,
    /// The features that are assumed to stop at a straight stored edge.
    edge_stops_assumed: usize,
}

/// The operand that reads. The reason of another goes to `unread`.
fn keep<T>(read: Result<T, String>, unread: &mut Vec<String>) -> Option<T> {
    read.map_err(|reason| unread.push(reason)).ok()
}

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection::new(Anchor::Input, Picks::Unread)
}

fn angle(radians: f64, what: &str) -> Result<Dimension<InteriorAngle>, String> {
    InteriorAngle::new(radians)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the {what} {radians} is not between 0 and pi"))
}

fn is_proxy(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> bool {
    slot(object, end, after)
        .is_ok_and(|id| cluster.object_of_class(types, id, PROXY_CLASS).is_some())
}

fn edges_of<O: MemberOrder>(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Result<(Selection<O>, bool), String> {
    let (proxy, _) = named(cluster, types, slot(object, end, after)?, "edge proxy")?;
    Ok(dressup_edge_selection(&proxy))
}

/// The thread a tapped hole's properties object stores (§7.2): the diameters
/// in millimetres and the designation, which stands as the thread's standard.
/// `None` where a value does not read.
fn thread_spec(prop: &Object<'_>, major_at: usize) -> Option<ThreadSpec> {
    let bytes = prop.bytes;
    let length = |at: usize| View::f64_le_at(bytes, at).and_then(PositiveLength::new);
    let minor = length(hole_thread::MINOR_DIAMETER)?;
    let major = length(major_at)?;
    if major <= minor {
        return None;
    }
    let depth = length(hole_prop_data::THREAD_DEPTH).map(Dimension::Literal);
    let (designation, _) =
        crate::thread::read_utf16_counted(bytes, hole_thread::DESIGNATION_LENGTH)?;
    Some(ThreadSpec {
        standard: Some(crate::thread::standard_size(designation, None)?),
        major_diameter: Some(Dimension::Literal(major)),
        minor_diameter: Some(Dimension::Literal(minor)),
        length: depth.map(ThreadLength::Blind),
        ..ThreadSpec::new()
    })
}

fn is_threaded_bore(prop: &Object<'_>, diameter: f64) -> bool {
    View::u32_le_at(prop.bytes, hole_thread::DESIGNATION_LENGTH).is_some_and(|count| count > 0)
        && View::f64_le_at(prop.bytes, hole_thread::NOMINAL_DIAMETER)
            .is_some_and(|nominal| (nominal - diameter * MM_PER_M).abs() <= EPS_NOMINAL_DIAMETER)
}

fn tap_drill(prop: &Object<'_>) -> Option<f64> {
    let bytes = prop.bytes;
    let read = crate::thread::read_utf16_counted;
    let (designation, end) = read(bytes, hole_thread::DESIGNATION_LENGTH)?;
    let (_, end) = read(
        bytes,
        end.checked_add(crate::layout::hole_thread_names::FIRST_NAME_LENGTH)?,
    )?;
    let (_, end) = read(bytes, end)?;
    let (size, end) = read(bytes, end)?;
    if size != designation {
        return None;
    }
    let nominal = View::f64_le_at(bytes, hole_thread::NOMINAL_DIAMETER)?;
    View::f64_le_at(
        bytes,
        end.checked_add(crate::layout::hole_thread_drill::TAP_DRILL)?,
    )
    .filter(|drill| drill.is_finite() && *drill > 0.0 && *drill < nominal)
}

fn last_update_name_end(bytes: &[u8]) -> Option<usize> {
    HOLE_UPDATE_NAMES
        .into_iter()
        .flat_map(|name| counted_name_ends(bytes, name))
        .max()
}

/// The thread block stored after the update slots of a threaded
/// `CLSID_JMHolePropData` object whose offset-80 flag is `1` (§7.2). Returns
/// the spec and whether the thread standard name was absent.
fn threaded_hole_spec(prop: &Object<'_>) -> Option<(ThreadSpec, bool)> {
    let bytes = prop.bytes;
    let last_end = last_update_name_end(bytes)?;
    let parsed = crate::thread::parse_inline_thread(bytes, last_end)?;
    if parsed.kind != crate::thread::ThreadKind::Internal {
        return None;
    }
    let standard_absent = parsed.standard.is_none();
    let standard = crate::thread::standard_size(parsed.designation, parsed.standard)?;
    let major_mm = PositiveLength::new(parsed.major_mm).map(Dimension::Literal)?;
    let minor_mm = PositiveLength::new(parsed.minor_mm).map(Dimension::Literal)?;
    let depth = View::f64_le_at(bytes, hole_prop_data::THREAD_DEPTH)
        .filter(|value| value.is_finite() && *value > 0.0)
        .and_then(|value| PositiveLength::new(value * parsed.unit_scale))
        .map(Dimension::Literal);
    Some((
        ThreadSpec {
            standard: Some(standard),
            major_diameter: Some(major_mm),
            minor_diameter: Some(minor_mm),
            length: depth.map(ThreadLength::Blind),
            ..ThreadSpec::new()
        },
        standard_absent,
    ))
}

/// The common positive finite bore diameter at offset 40 of every
/// `CLSID_JHole2d` member in the hole's profile, in metres (§7.2). Returns
/// `Ok(None)` when the profile has no `CLSID_JHole2d` member, and `Err` when a
/// member bore does not read or members disagree.
fn profile_bore_diameter(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Option<f64>, String> {
    let profile = slot(object, end, PROFILE_AFTER_NAME_SHORT)?;
    let members = profile_members(cluster, types, profile)
        .ok_or_else(|| "its profile member list does not read".to_owned())?;
    let mut found: Option<f64> = None;
    for id in members {
        let Some(member) = cluster.object_of_class(types, id, HOLE_2D_CLASS) else {
            continue;
        };
        if member.bytes.len() <= hole_2d::BORE_DIAMETER {
            continue;
        }
        let bore = View::f64_le_at(member.bytes, hole_2d::BORE_DIAMETER)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .ok_or_else(|| {
                format!("hole-2d member {id:#x} has an unreadable or negative bore diameter")
            })?;
        if bore == 0.0 {
            continue;
        }
        if let Some(prev) = found {
            if (bore - prev).abs() > EPS_SAME_BORE_M {
                return Err("profile hole-2d members disagree on bore diameter".to_owned());
            }
        } else {
            found = Some(bore);
        }
    }
    Ok(found)
}

fn stride(base: usize, count: usize, step: usize) -> Result<usize, String> {
    count
        .checked_mul(step)
        .and_then(|bytes| bytes.checked_add(base))
        .ok_or_else(|| "a slot offset overflows".to_owned())
}

fn distance(a: Vector3, b: Vector3) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2) + (a.z - b.z).powi(2)).sqrt()
}

fn proxy_at<'a>(
    cluster: &Cluster<'a>,
    types: &'a TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<Object<'a>, String> {
    named_of_class(cluster, types, slot(object, end, after)?, what, PROXY_CLASS)
}

/// The size of a variable-radius set: one station for each vertex proxy,
/// placed at fraction 0 where the vertex is the start of the edge and at
/// fraction 1 where it is the end, in order of fraction (§7.3).
fn variable_size(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    vertices_at: usize,
) -> Result<FilletSize, String> {
    let edge = proxy_at(cluster, types, object, end, ROUND_PROXY_AFTER_NAME, "edge")?;
    if !selects_one_edge(&edge) {
        return Err("a variable-radius set does not select one edge".to_owned());
    }
    let line = edge_line(edge.bytes)
        .ok_or_else(|| "the edge proxy does not hold a straight edge".to_owned())?;
    let (start, finish) = (line.start, line.end());
    let mut count = 0_usize;
    while is_proxy(
        cluster,
        types,
        object,
        end,
        stride(vertices_at, count, ROUND_STRIDE)?,
    ) {
        count = count
            .checked_add(1)
            .ok_or_else(|| "the vertex count overflows".to_owned())?;
    }
    if count < 2 {
        return Err("a variable-radius set names fewer than two vertices".to_owned());
    }
    let radii_at = stride(vertices_at, count, ROUND_STRIDE).and_then(|at| {
        at.checked_add(SECTION_GAP)
            .ok_or_else(|| "a slot offset overflows".to_owned())
    })?;
    let mut points: Vec<(f64, Dimension<NonNegativeLength>)> = Vec::new();
    for j in 0..count {
        let vertex = proxy_at(
            cluster,
            types,
            object,
            end,
            stride(vertices_at, j, ROUND_STRIDE)?,
            "vertex",
        )?;
        let point = vertex_point(vertex.bytes)
            .ok_or_else(|| format!("the proxy of vertex {j} does not hold a point"))?;
        let fraction = if distance(point, start) <= EPS_SAME_VERTEX_MM {
            0.0
        } else if distance(point, finish) <= EPS_SAME_VERTEX_MM {
            1.0
        } else {
            return Err(format!("vertex {j} is not an end of the edge"));
        };
        let radius = FeatureSlots::new(cluster, types, object, end)
            .optional_nonzero_scalar(stride(radii_at, j, ROUND_STRIDE)?, "vertex radius", JDim)?
            .ok_or_else(|| format!("vertex {j} has no radius"))?;
        points.push((fraction, nonnegative_length(radius, "vertex radius")?));
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    if points.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err("two vertices of a variable-radius set lie at one end of the edge".to_owned());
    }
    let points = points
        .into_iter()
        .map(|(fraction, value)| {
            Ok(ValueStation {
                value: Some(value),
                ..ValueStation::new(StationAt::Parameter {
                    along: Along::Chain {},
                    fraction: Some(Dimension::Literal(
                        Fraction::new(fraction)
                            .ok_or_else(|| "the fraction is invalid".to_owned())?,
                    )),
                })
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(FilletSize::Variable(Stations {
        points,
        ..Stations::new()
    }))
}

/// The frame of the sketch that the hole's profile slot names, owned by the
/// hole or standalone (§5).
fn frame_of(
    ir: &CadIr,
    sketch_frames: &BTreeMap<SketchId, FrameValue>,
    owner: &FeatureId,
    object: &Object<'_>,
    end: usize,
) -> Option<FrameValue> {
    let profile = slot(object, end, PROFILE_AFTER_NAME_SHORT).ok()?;
    let id = crate::sketches::stated_sketch(ir, owner, profile, "hole").ok()?;
    sketch_frames.get(&id).cloned()
}

struct Positions {
    linked: HolePositions,
    coordinates: Vec<(f64, f64)>,
    sketch: SketchId,
    point_ids: Option<Vec<SketchEntityId>>,
}

/// The hole positions of the profile the feature names: the points of its
/// sketch, which states one point per stored hole position (§7.2).
fn positions(
    ir: &CadIr,
    owner: &FeatureId,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    notes: &mut Vec<String>,
) -> Result<Positions, String> {
    let profile = slot(object, end, PROFILE_AFTER_NAME_SHORT)?;
    let members = profile_members(cluster, types, profile)
        .ok_or_else(|| "its profile member list does not read".to_owned())?;
    let mut coordinates = Vec::new();
    let mut point_members = Vec::new();
    let mut unread_positions = 0_usize;
    for id in members {
        let Some(member) = cluster.object_of_class(types, id, HOLE_2D_CLASS) else {
            continue;
        };
        let (Ok(raw_x), Ok(raw_y)) = (
            real_at(&member, hole_2d::X, "hole position"),
            real_at(&member, hole_2d::Y, "hole position"),
        ) else {
            unread_positions = unread_positions
                .checked_add(1)
                .ok_or_else(|| "the hole position count overflows".to_owned())?;
            continue;
        };
        let x = raw_x * MM_PER_M;
        let y = raw_y * MM_PER_M;
        if !x.is_finite() || !y.is_finite() {
            unread_positions = unread_positions
                .checked_add(1)
                .ok_or_else(|| "the hole position count overflows".to_owned())?;
            continue;
        }
        coordinates.push((x, y));
        point_members.push(id);
    }
    if coordinates.is_empty() {
        return Err(if unread_positions == 0 {
            "its profile holds no hole position".to_owned()
        } else {
            format!("all {unread_positions} hole position(s) are unreadable or non-finite")
        });
    }
    if unread_positions > 0 {
        notes.push(format!(
            "{unread_positions} hole position(s) are unreadable or non-finite"
        ));
    }
    let points = profiles_selection(ir, cluster, types, owner, &[profile], true, "hole")?;
    let sketch = crate::sketches::stated_sketch(ir, owner, profile, "hole")?;
    let point_ids = crate::sketches::profile_point_ids(ir, &sketch, profile, &point_members);
    let whole_sketch = matches!(
        &points.picks,
        Picks::Named(members)
            if members
                .as_slice()
                .iter()
                .any(|pick| matches!(pick.target, cadmpeg_ir::design::selection::PickTarget::Sketch(_)))
    );
    Ok(Positions {
        linked: HolePositions::Points {
            points,
            centers: whole_sketch.then(|| BTreeSet::from([CenterSource::Points])),
        },
        coordinates,
        sketch,
        point_ids,
    })
}

fn direction(frame: &FrameValue, side: f64) -> Result<Construction<kinds::Direction>, String> {
    let (against, both) = profile_side(side)?;
    along(frame, if against || both { -1.0 } else { 1.0 })
}

fn along(frame: &FrameValue, sign: f64) -> Result<Construction<kinds::Direction>, String> {
    let normal = Vector3::from(frame.z_axis);
    let resolved = UnitVector3::normalized(Vector3::new(
        sign * normal.x,
        sign * normal.y,
        sign * normal.z,
    ))
    .ok_or_else(|| "the profile normal is not a unit vector".to_owned())?;
    Ok(Construction::<kinds::Direction> {
        resolved: Some(resolved),
        ..Construction::default()
    })
}

fn placed_positions(
    frame: &FrameValue,
    positions: &Positions,
    offset: f64,
) -> Result<HolePositions, String> {
    let normal = Vector3::from(frame.z_axis);
    let distance = Length::new(offset).ok_or_else(|| "a hole position is not finite".to_owned())?;
    positions
        .coordinates
        .iter()
        .enumerate()
        .map(|(index, &(u, v))| {
            let at = model_point(frame, u, v);
            let point = FinitePoint3::new(Point3::new(
                at.x + offset * normal.x,
                at.y + offset * normal.y,
                at.z + offset * normal.z,
            ))
            .ok_or_else(|| "a hole position is not finite".to_owned())?;
            let mut inputs = Vec::new();
            if let Some(ids) = &positions.point_ids {
                for (relation, target, value) in [
                    (
                        Relation::Projection,
                        PickTarget::SketchEntity(ids[index].clone()),
                        None,
                    ),
                    (
                        Relation::Offset,
                        PickTarget::SketchFrame {
                            sketch: positions.sketch.clone(),
                            entity: PrincipalEntity::XyPlane,
                        },
                        Some(ScalarDimension::Length(Dimension::Literal(distance))),
                    ),
                ] {
                    let selection = crate::selection::input_selection(
                        std::iter::once(target),
                        "the hole position selection is invalid",
                    )?;
                    inputs.push(ConstructionInput {
                        role: Some(InputRole {
                            subject: Subject::Whole,
                            relation,
                        }),
                        reference: Some(InputReference::Picks(selection)),
                        value,
                        ..ConstructionInput::new()
                    });
                }
            }
            Ok(Construction::<kinds::Point>::new(inputs, Some(point)))
        })
        .collect::<Result<Vec<_>, String>>()
        .map(HolePositions::Placed)
}

struct Drilling {
    direction: Construction<kinds::Direction>,
    extent: Limit<Length>,
    start: Option<f64>,
    lead: f64,
}

fn between_planes(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    frame: &FrameValue,
    head: &HoleHead,
) -> Result<Drilling, String> {
    let normal = Vector3::from(frame.z_axis);
    let origin = frame.origin.get();
    let plane = |after, what| -> Result<_, String> {
        let found = named_of_class(
            cluster,
            types,
            slot(object, end, after)?,
            what,
            crate::feature_list::PLANE_CLASS,
        )?;
        let plane = crate::reference_planes::plane(&found)?;
        let value = plane
            .resolved
            .as_ref()
            .ok_or_else(|| format!("the {what} has no position"))?;
        if Vector3::from(value.normal).cross(normal).norm() > EPS_PLANE_PARALLEL {
            return Err(format!("the {what} is not parallel to the profile plane"));
        }
        let at = value.origin.get();
        let height = normal.dot(Vector3::new(
            at.x - origin.x,
            at.y - origin.y,
            at.z - origin.z,
        ));
        if !height.is_finite() {
            return Err(format!("the {what} distance is not finite"));
        }
        Ok((plane, height))
    };
    let (to_plane, to) = plane(hole_slots::TO_PLANE, "second plane")?;
    let (sign, start) = if matches!(head, HoleHead::Plain) {
        let (_, from) = plane(hole_slots::FROM_PLANE, "first plane")?;
        let gap = to - from;
        if !gap.is_finite() || gap.abs() <= EPS_PLANE_DISTANCE {
            return Err(
                "the two planes of the hole coincide or have no finite separation".to_owned(),
            );
        }
        (
            gap.signum(),
            (from.abs() > EPS_PLANE_DISTANCE).then_some(from),
        )
    } else {
        if to.abs() <= EPS_PLANE_DISTANCE {
            return Err("the second plane of the hole is its profile plane".to_owned());
        }
        (to.signum(), None)
    };
    Ok(Drilling {
        direction: along(frame, sign)?,
        extent: Limit::ToPlane(to_plane),
        start,
        lead: start.map_or(0.0, |from| -sign * from),
    })
}

fn side_options(side: f64) -> NativeOptions {
    if is(side, SIDE_BOTH) {
        BTreeMap::from([(
            cadmpeg_ir::codec_name!(HOLE_SIDE_KEY),
            NativeOption::Text(Dimension::Literal(cadmpeg_core::nonblank_literal!("both"))),
        )])
    } else {
        BTreeMap::new()
    }
}

/// The hole of a `JMHoleFunction` feature (§7.2).
fn hole(
    ir: &CadIr,
    owner: &FeatureId,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    frame: &FrameValue,
) -> Result<Read, String> {
    let mut unread_operands = Vec::new();
    let notes = &mut unread_operands;
    let positions = positions(ir, owner, cluster, types, object, end, notes)?;
    let prop = named_of_class(
        cluster,
        types,
        slot(object, end, HOLE_PROP_AFTER_NAME)?,
        "hole properties",
        PROP_DATA_CLASS,
    )?;
    let code = View::u32_le_at(prop.bytes, hole_prop_data::HOLE_TYPE)
        .ok_or_else(|| "the hole properties object is too short".to_owned())?;
    let threaded = View::u32_le_at(prop.bytes, hole_prop_data::THREADED) == Some(1);
    let assumed_thread = code == HOLE_SIMPLE
        && !threaded
        && real_at(&prop, hole_prop_data::DIAMETER, "hole diameter")
            .is_ok_and(|diameter| is_threaded_bore(&prop, diameter));
    let diameter = profile_bore_diameter(cluster, types, object, end)
        .and_then(|bore| {
            bore.map_or_else(
                || {
                    if assumed_thread {
                        tap_drill(&prop).map(|mm| mm / MM_PER_M).ok_or_else(|| {
                            "the tap drill diameter of the threaded hole does not read".to_owned()
                        })
                    } else {
                        real_at(&prop, hole_prop_data::DIAMETER, "hole diameter")
                    }
                },
                Ok,
            )
        })
        .and_then(|diameter| positive_length(diameter, "hole diameter"));
    let diameter = keep(diameter, notes);
    let slots = FeatureSlots::new(cluster, types, object, end);
    let read_head_diameter = || real_at(&prop, hole_prop_data::HEAD_DIAMETER, "head diameter");
    let read_head_depth = || -> Result<f64, String> {
        match slots.optional_nonzero_scalar(
            HOLE_COUNTERBORE_DEPTH_AFTER_NAME,
            "counterbore depth",
            Measure,
        )? {
            Some(depth) => Ok(depth),
            None => real_at(&prop, hole_prop_data::HEAD_DEPTH, "counterbore depth"),
        }
    };
    let mut thread = None;
    let mut thread_notes = ThreadNotes::default();
    let mut losses = Vec::new();
    let head = match code {
        HOLE_SIMPLE => {
            if assumed_thread {
                if diameter.is_some() {
                    thread = thread_spec(&prop, hole_thread::NOMINAL_DIAMETER);
                }
                thread_notes.unread = thread.is_none();
                thread_notes.standard_absent = thread.is_some();
                thread_notes.depth_assumed =
                    thread.as_ref().is_some_and(|spec| spec.length.is_some());
                losses.push(SolidEdgeLossCode::FeatureHoleThreadAssumed.note(format!(
                    "feature object {:#x}: a type-0 hole whose diameter matches its stored nominal thread diameter is assumed threaded; its bore uses the profile diameter or stored tap drill",
                    object.id
                )));
            }
            Some(HoleHead::Plain)
        }
        HOLE_COUNTERSINK => {
            let diameter = read_head_diameter()
                .and_then(|metres| positive_length(metres, "countersink diameter"));
            let radians = slots
                .optional_nonzero_scalar(HOLE_SINK_ANGLE_AFTER_NAME, "countersink angle", JDim)
                .and_then(|stored| match stored {
                    Some(radians) => Ok(radians),
                    None => real_at(&prop, hole_prop_data::SINK_ANGLE, "countersink angle")
                        .map(f64::to_radians),
                })
                .and_then(|radians| angle(radians, "countersink angle"));
            Some(HoleHead::Countersink(Cone {
                diameter: keep(diameter, notes),
                angle: keep(radians, notes),
                ..Cone::new()
            }))
        }
        HOLE_COUNTERBORE | HOLE_TAPPED => {
            let sizes = [read_head_diameter(), read_head_depth()];
            if code == HOLE_TAPPED {
                thread = thread_spec(&prop, hole_thread::MAJOR_DIAMETER);
                thread_notes.unread = thread.is_none();
                thread_notes.standard_absent = thread.is_some();
                thread_notes.depth_assumed = thread
                    .as_ref()
                    .is_some_and(|thread| thread.length.is_some());
            }
            if code == HOLE_TAPPED && sizes.iter().flatten().any(|size| *size <= 0.0) {
                Some(HoleHead::Plain)
            } else {
                let [diameter, depth] = sizes;
                let length = |size: Result<f64, String>, what: &str| {
                    size.and_then(|metres| positive_length(metres, what))
                };
                Some(HoleHead::Counterbore {
                    diameter: keep(length(diameter, "counterbore diameter"), notes),
                    depth: keep(length(depth, "counterbore depth"), notes),
                })
            }
        }
        other => {
            notes.push(format!("the hole type {other} is not 0, 1, 2 or 3"));
            None
        }
    };
    if code != HOLE_TAPPED && threaded {
        match threaded_hole_spec(&prop) {
            Some((spec, absent)) => {
                thread_notes.depth_assumed = spec.length.is_some();
                thread_notes.standard_absent = absent;
                thread = Some(spec);
            }
            None => {
                thread_notes.unread = true;
            }
        }
    }
    let read_depth =
        || match slots.optional_nonzero_scalar(HOLE_DEPTH_AFTER_NAME, "hole depth", Measure)? {
            Some(depth) => Ok(depth),
            None => real_at(&prop, hole_prop_data::DEPTH, "hole depth"),
        };
    let kind = keep(
        slots.scalar(KIND_AFTER_NAME_HOLE, "extent kind", Double),
        notes,
    );
    let mut start = None;
    let mut lead = 0.0;
    let mut both = false;
    let mut native_options = BTreeMap::new();
    let mut second_side_unstated = false;
    let (direction, mut extent) = if kind.is_some_and(|kind| is(kind, KIND_FROM_TO)) {
        let drilling = head
            .as_ref()
            .ok_or_else(|| "the hole head does not read".to_owned())
            .and_then(|head| between_planes(cluster, types, object, end, frame, head));
        match keep(drilling, notes) {
            Some(drilling) => {
                if code == HOLE_TAPPED && !matches!(head, Some(HoleHead::Plain)) {
                    losses.push(SolidEdgeLossCode::FeatureHoleExtentAssumed.note(format!(
                        "feature object {:#x}: a tapped hole with a counterbore between planes is assumed to start on the profile plane and end at the second plane", object.id
                    )));
                }
                start = drilling.start;
                lead = drilling.lead;
                (Some(drilling.direction), Some(drilling.extent))
            }
            None => (None, None),
        }
    } else {
        let extent = kind.and_then(|kind| {
            keep(
                simple_limit(kind, read_depth, "hole depth").and_then(|limit| {
                    limit.ok_or_else(|| format!("the extent kind {kind} is not 13, 14, 15 or 16"))
                }),
                notes,
            )
        });
        let side = keep(
            slots
                .scalar(SIDE_AFTER_NAME_HOLE, "side", Double)
                .and_then(|side| Ok((direction(frame, side)?, side))),
            notes,
        );
        let direction = side.map(|(direction, side)| {
            both = is(side, SIDE_BOTH);
            native_options = side_options(side);
            direction
        });
        (direction, extent)
    };
    if both {
        match &mut extent {
            Some(Limit::Amount(Dimension::Literal(depth)))
                if matches!(head, Some(HoleHead::Plain)) =>
            {
                let original = depth.get();
                if let Some(total) = keep(
                    Length::new(2.0 * original)
                        .ok_or_else(|| "the hole depth is not finite".to_owned()),
                    notes,
                ) {
                    start = Some(original);
                    *depth = total;
                } else {
                    extent = None;
                }
            }
            _ => second_side_unstated = true,
        }
    }
    if let Some(spec) = thread.as_mut() {
        if let Some(ThreadLength::Blind(Dimension::Literal(depth))) = spec.length {
            if both {
                spec.length = None;
                thread_notes.depth_assumed = false;
                losses.push(SolidEdgeLossCode::FeatureThreadDepthAssumed.note(format!(
                    "feature object {:#x}: the thread depth is assumed to divide equally about the profile plane; the native option {HOLE_THREAD_DEPTH_KEY} retains the depth without a thread length from the hole start", object.id
                )));
            } else {
                spec.length = PositiveLength::new(depth.get() + lead)
                    .map(|length| ThreadLength::Blind(Dimension::Literal(length)));
            }
            if spec.length.is_none() {
                native_options.insert(
                    cadmpeg_ir::codec_name!(HOLE_THREAD_DEPTH_KEY),
                    NativeOption::Length(Dimension::Literal(
                        Length::new(depth.get())
                            .ok_or_else(|| "the thread depth is not finite".to_owned())?,
                    )),
                );
            }
        }
    }
    let positions = if let Some(offset) = start {
        match keep(placed_positions(frame, &positions, offset), notes) {
            Some(placed) => {
                if positions.point_ids.is_none() {
                    if let HolePositions::Points { points, .. } = positions.linked {
                        native_options.insert(
                            cadmpeg_ir::codec_name!("solidedge:hole-profile"),
                            NativeOption::OrderedSelection(points),
                        );
                    }
                    losses.push(SolidEdgeLossCode::FeatureHolePositionsResolved.note(format!(
                        "feature object {:#x}: the hole starts away from its profile plane and an individual sketch point is unread; resolved start positions sever the sketch-point links; solidedge:hole-profile retains the source selection", object.id
                    )));
                }
                placed
            }
            None => {
                extent = None;
                positions.linked
            }
        }
    } else {
        positions.linked
    };
    Ok(Read {
        operation: FeatureOperation::Hole(Box::new(Hole {
            direction,
            extent,
            thread,
            targets: Some(Targets::Selected(Selection::new(
                Anchor::Input,
                Picks::Unread,
            ))),
            native_options,
            ..Hole::new(
                positions,
                HoleShape::Bore(Bore {
                    diameter,
                    head,
                    ..Bore::new()
                }),
            )
        })),
        unread: unread_operands,
        selection_unread: false,
        thread: thread_notes,
        radii_assumed: 0,
        second_side_unstated,
        notes: losses,
        edge_stops_assumed: 0,
    })
}

/// The radius that the radius slot of a constant-radius set names, and
/// whether a `Double Value Object` holds it (§7.3). `None` where the slot
/// holds `0`.
fn set_radius(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> Result<Option<(f64, bool)>, String> {
    let id = slot(object, end, after)?;
    if id == 0 {
        return Ok(None);
    }
    let (_, class) = named(cluster, types, id, "radius")?;
    let assumed = is_double_class(class);
    let value = FeatureSlots::new(cluster, types, object, end).scalar(after, "radius", Measure)?;
    Ok(Some((value, assumed)))
}

/// Number of consecutive edge-set proxy slots starting at `round_slots::PROXY`
/// after the function name ending at `end` (§7.3).
pub(crate) fn round_set_count(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> usize {
    proxy_run(
        cluster,
        types,
        object,
        end,
        ROUND_PROXY_AFTER_NAME,
        ROUND_STRIDE,
    )
}

/// Number of consecutive edge-set proxy slots starting at `chamfer_slots::EDGES`
/// after the function name ending at `end` (§7.4).
pub(crate) fn chamfer_set_count(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> usize {
    proxy_run(
        cluster,
        types,
        object,
        end,
        CHAMFER_EDGES_AFTER_NAME,
        CHAMFER_STRIDE,
    )
}

/// Byte offset after the function name for the first setback of a chamfer with
/// `count` edge sets (§7.4). `None` where the chamfer has no set.
pub(crate) fn chamfer_first_offset(count: usize) -> Option<usize> {
    stride(
        CHAMFER_FIRST_AFTER_NAME,
        count.checked_sub(1)?,
        CHAMFER_STRIDE,
    )
    .ok()
}

/// Number of consecutive slots that name a topology proxy, `step` bytes apart
/// from `base` after the function name ending at `end`.
fn proxy_run(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    base: usize,
    step: usize,
) -> usize {
    let mut count = 0_usize;
    while stride(base, count, step).is_ok_and(|after| is_proxy(cluster, types, object, end, after))
    {
        let Some(next) = count.checked_add(1) else {
            break;
        };
        count = next;
    }
    count
}

/// Byte offset after the function name for the radius slot of edge set
/// `set_index` in a round with `count` sets (§7.3).
pub(crate) fn round_radius_offset(count: usize, set_index: usize) -> Option<usize> {
    let slot_index = count.checked_mul(2)?.checked_add(set_index)?;
    stride(ROUND_RADIUS_AFTER_NAME, slot_index, ROUND_STRIDE).ok()
}

/// The round of a `JMRoundFunction` feature (§7.3).
fn round(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Read, String> {
    let count = round_set_count(cluster, types, object, end);
    if count == 0 {
        return Err("it names no edge set".to_owned());
    }
    let mut sets = Vec::new();
    let mut unread_operands = Vec::new();
    let mut selection_unread = false;
    let mut radii_assumed = 0_usize;
    let mut any_edge_read = false;
    for k in 0..count {
        let edges_at = stride(ROUND_PROXY_AFTER_NAME, k, ROUND_STRIDE)?;
        let (edges, stated) = match edges_of(cluster, types, object, end, edges_at) {
            Ok(result) => {
                any_edge_read = true;
                result
            }
            Err(reason) => {
                selection_unread = true;
                unread_operands.push(format!("the edges of edge set {k}: {reason}"));
                (unread(), false)
            }
        };
        selection_unread |= !stated;
        let kind_at = stride(
            ROUND_KIND_AFTER_NAME,
            count
                .checked_add(k)
                .ok_or_else(|| "a slot offset overflows".to_owned())?,
            ROUND_STRIDE,
        )?;
        let radius_at =
            round_radius_offset(count, k).ok_or_else(|| "a slot offset overflows".to_owned())?;
        let mut read_size = || {
            let kind = FeatureSlots::new(cluster, types, object, end)
                .scalar(kind_at, "set kind", Double)?;
            if is(kind, SET_CONSTANT_RADIUS) {
                let (radius, assumed) = set_radius(cluster, types, object, end, radius_at)?
                    .ok_or_else(|| "it has no radius".to_owned())?;
                let radius = positive_length(radius, "radius")?;
                radii_assumed = radii_assumed
                    .checked_add(usize::from(assumed))
                    .ok_or_else(|| "the assumed round-radius count overflows".to_owned())?;
                Ok(FilletSize::Radius(radius))
            } else if is(kind, SET_VARIABLE_RADIUS) && count == 1 {
                let vertices_at = stride(ROUND_VERTICES_BASE, count, ROUND_VERTICES_PER_SET)?;
                variable_size(cluster, types, object, end, vertices_at)
            } else {
                Err(format!("its kind {kind} is not 1"))
            }
        };
        let size = read_size().map_err(|reason| format!("the size of edge set {k}: {reason}"));
        let size = keep(size, &mut unread_operands);
        sets.push(FilletSet::Edges {
            edges,
            section: FilletSection {
                size,
                ..FilletSection::new()
            },
            spine: None,
            hold: [None, None],
        });
    }
    if !any_edge_read {
        return Err("no edge set reads".to_owned());
    }
    let mut selections: Vec<_> = sets
        .iter_mut()
        .filter_map(|set| match set {
            FilletSet::Edges { edges, .. } => Some(edges),
            FilletSet::Faces { .. } | FilletSet::FullRound { .. } => None,
        })
        .collect();
    let stop_assumed = !selection_unread && edge_run::state_round_stop(&mut selections);
    Ok(Read {
        operation: FeatureOperation::Fillet(Box::new(Fillet {
            sets,
            ..Fillet::new(BlendControls::default())
        })),
        unread: unread_operands,
        selection_unread,
        thread: ThreadNotes::default(),
        radii_assumed,
        second_side_unstated: false,
        notes: Vec::new(),
        edge_stops_assumed: usize::from(stop_assumed),
    })
}

/// The chamfer of a `JMChamferFunction` feature (§7.4).
fn chamfer(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Read, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let kind = slots.scalar(CHAMFER_TYPE_AFTER_NAME, "type", Double)?;
    let count = chamfer_set_count(cluster, types, object, end);
    let Some(first_at) = chamfer_first_offset(count) else {
        return Err("the edge slot names no topology proxy".to_owned());
    };
    let mut selections = Vec::new();
    let mut unread_operands = Vec::new();
    let mut stated = true;
    let mut any_edge_read = false;
    for index in 0..count {
        let edges_at = stride(CHAMFER_EDGES_AFTER_NAME, index, CHAMFER_STRIDE)?;
        match edges_of(cluster, types, object, end, edges_at) {
            Ok((edges, read)) => {
                any_edge_read = true;
                stated &= read;
                selections.push(edges);
            }
            Err(reason) => {
                stated = false;
                unread_operands.push(format!("the edges of edge set {index}: {reason}"));
                selections.push(unread());
            }
        }
    }
    if !any_edge_read {
        return Err("no edge set reads".to_owned());
    }
    if count > 1 && !is(kind, CHAMFER_EQUAL) {
        return Err(format!(
            "the slots of a chamfer of type {kind} with several edge sets are not known"
        ));
    }
    if stated {
        edge_run::stop_at_edges(&mut selections.iter_mut().collect::<Vec<_>>());
    }
    let first = slots.scalar(first_at, "first setback", Measure)?;
    let second = |what: &str| slots.scalar(CHAMFER_SECOND_AFTER_NAME, what, Measure);
    let (size, reference) = if is(kind, CHAMFER_EQUAL) {
        (
            ChamferSize::Distance(positive_length(first, "setback")?),
            None,
        )
    } else if is(kind, CHAMFER_TWO_DISTANCES) {
        (
            ChamferSize::Distances {
                first: Some(positive_length(first, "first setback")?),
                second: Some(positive_length(
                    second("second setback")?,
                    "second setback",
                )?),
            },
            Some(unread()),
        )
    } else if is(kind, CHAMFER_DISTANCE_ANGLE) {
        (
            ChamferSize::DistanceAngle {
                distance: Some(positive_length(first, "setback")?),
                angle: Some(angle(second("angle")?, "angle")?),
            },
            Some(unread()),
        )
    } else {
        return Err(format!("the chamfer type {kind} is not 41, 42 or 43"));
    };
    let has_reference = reference.is_some();
    if has_reference && slot(object, end, CHAMFER_REFERENCE_AFTER_NAME).is_err() {
        return Err("the block has no reference slot".to_owned());
    }
    Ok(Read {
        operation: FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: selections
                .into_iter()
                .map(|edges| ChamferSet {
                    size: Some(size.clone()),
                    reference: reference.clone(),
                    ..ChamferSet::new(edges)
                })
                .collect(),
            ..Chamfer::new(BlendControls::default())
        })),
        unread: unread_operands,
        selection_unread: !stated || has_reference,
        thread: ThreadNotes::default(),
        radii_assumed: 0,
        second_side_unstated: false,
        notes: Vec::new(),
        edge_stops_assumed: 0,
    })
}

/// The thin wall of a `JMThinwallAssocFunctionNew` feature (§7.5).
fn thinwall(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Read, String> {
    let slots = FeatureSlots::new(cluster, types, object, end);
    let kind = slots.scalar(THINWALL_TYPE_AFTER_NAME, "thin-wall type", Double)?;
    if !is(kind, THINWALL_INWARD) {
        return Err(format!("the thin-wall type {kind} is not 4"));
    }
    let thickness = slots
        .optional_nonzero_scalar(THINWALL_THICKNESS_AFTER_NAME, "wall thickness", JDim)?
        .ok_or_else(|| "the thickness slot names no object".to_owned())?;
    let proxy = proxy_at(
        cluster,
        types,
        object,
        end,
        THINWALL_FACES_AFTER_NAME,
        "open-face",
    )?;
    let (removed, stated) = face_selection(&proxy);
    Ok(Read {
        operation: FeatureOperation::Shell(Box::new(ShellFeature {
            thickness: Some(Thickness::OneSide {
                value: Some(positive_length(thickness, "wall thickness")?),
                side: Some(WallSide::Inside),
            }),
            ..ShellFeature::new(removed)
        })),
        unread: Vec::new(),
        selection_unread: !stated,
        thread: ThreadNotes::default(),
        radii_assumed: 0,
        second_side_unstated: false,
        notes: Vec::new(),
        edge_stops_assumed: 0,
    })
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let sketch_frames: BTreeMap<SketchId, FrameValue> = ir
        .design
        .sketches
        .iter()
        .filter_map(|sketch| match &sketch.plane {
            SketchPlane::Placed(plane) => Some((sketch.id.clone(), plane.resolved.clone()?)),
            SketchPlane::Block => None,
        })
        .collect();
    let mut selections = 0_usize;
    let mut threads = 0_usize;
    let mut depths = 0_usize;
    let mut radii = 0_usize;
    let mut edge_stops = 0_usize;
    project_part_functions(
        cluster,
        types,
        listed,
        |function| {
            matches!(
                function,
                "JMHoleFunction"
                    | "JMRoundFunction"
                    | "JMChamferFunction"
                    | "JMThinwallAssocFunctionNew"
            )
        },
        ir,
        losses,
        |feature, function, object, end, ir, losses| {
            let object_id = object.id;
            let id = &feature.id;
            let read = match function {
                "JMHoleFunction" => frame_of(ir, &sketch_frames, id, object, end)
                    .ok_or_else(|| "its profile is not a stated sketch".to_owned())
                    .and_then(|frame| hole(ir, id, cluster, types, object, end, &frame)),
                "JMRoundFunction" => round(cluster, types, object, end),
                "JMChamferFunction" => chamfer(cluster, types, object, end),
                _ => thinwall(cluster, types, object, end),
            }
            .map_err(|reason| {
                (
                    SolidEdgeLossCode::FeatureDressupUnread,
                    format!(
                        "feature object {object_id:#x} ({function}) does not read: {reason}; the feature stays \
                         unresolved"
                    ),
                )
            })?;
            for reason in &read.unread {
                losses.push(SolidEdgeLossCode::FeatureDressupUnread.note(format!(
                    "feature object {object_id:#x} ({function}): {reason}; the feature states its \
                     other operands"
                )));
            }
            losses.extend(read.notes);
            let second_side_unstated = read.second_side_unstated;
            if second_side_unstated {
                losses.push(SolidEdgeLossCode::FeatureHoleSideAssumed.note(format!(
                    "feature object {object_id:#x}: hole side 3 is assumed to drill to both sides of the profile plane; the hole states the stored extent against the profile normal only, and the native option {HOLE_SIDE_KEY} states both sides"
                )));
            }
            if read.thread.standard_absent {
                losses.push(SolidEdgeLossCode::FeatureThreadAssumed.note(format!(
                    "feature object {object_id:#x}: no thread standard name is stored; the \
                     designation is placed in standard with size omitted"
                )));
            }
            let selection_unstated = read.selection_unread
                && matches!(
                    read.operation,
                    FeatureOperation::Fillet(_)
                        | FeatureOperation::Chamfer(_)
                        | FeatureOperation::Shell(_)
                );
            let next_selections = selections
                .checked_add(usize::from(read.selection_unread))
                .ok_or_else(|| {
                    (
                        SolidEdgeLossCode::FeatureDressupUnread,
                        "the unread selection count overflows".to_owned(),
                    )
                })?;
            let next_threads = threads
                .checked_add(usize::from(read.thread.unread))
                .ok_or_else(|| {
                    (
                        SolidEdgeLossCode::FeatureDressupUnread,
                        "the unread thread count overflows".to_owned(),
                    )
                })?;
            let next_depths = depths
                .checked_add(usize::from(read.thread.depth_assumed))
                .ok_or_else(|| {
                    (
                        SolidEdgeLossCode::FeatureDressupUnread,
                        "the assumed thread-depth count overflows".to_owned(),
                    )
                })?;
            let next_radii = radii.checked_add(read.radii_assumed).ok_or_else(|| {
                (
                    SolidEdgeLossCode::FeatureDressupUnread,
                    "the assumed round-radius count overflows".to_owned(),
                )
            })?;
            let next_edge_stops =
                edge_stops
                    .checked_add(read.edge_stops_assumed)
                    .ok_or_else(|| {
                        (
                            SolidEdgeLossCode::FeatureDressupUnread,
                            "the assumed edge-stop count overflows".to_owned(),
                        )
                    })?;
            selections = next_selections;
            threads = next_threads;
            depths = next_depths;
            radii = next_radii;
            edge_stops = next_edge_stops;
            Ok((
                read.operation,
                !read.unread.is_empty()
                    || read.thread.unread
                    || second_side_unstated
                    || selection_unstated,
            ))
        },
    );
    if selections > 0 {
        losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
            "{selections} feature(s) select edges or faces that are not read; each states an \
             unread selection or a pick without geometry"
        )));
    }
    if threads > 0 {
        losses.push(SolidEdgeLossCode::FeatureThreadUnread.note(format!(
            "{threads} threaded hole feature(s) store a thread that is not read; each states its \
             bore without a thread"
        )));
    }
    if depths > 0 {
        losses.push(SolidEdgeLossCode::FeatureThreadDepthAssumed.note(format!(
            "{depths} threaded hole feature(s) store a thread depth and no known thread depth \
             method; each retains the depth as a blind thread length or a native length option; \
             inline threaded holes infer the unit from the thread standard name"
        )));
    }
    if radii > 0 {
        losses.push(SolidEdgeLossCode::FeatureRoundRadiusAssumed.note(format!(
            "{radii} round set(s) name a double object in place of a dimension in the radius slot; \
             its value is read as the constant radius of the set"
        )));
    }
    if edge_stops > 0 {
        losses.push(SolidEdgeLossCode::FeatureEdgeStopAssumed.note(format!(
            "{edge_stops} round feature(s) store a straight edge with an end that meets no other \
             stored edge; each is assumed to stop at its stored edges"
        )));
    }
}

#[cfg(test)]
mod tests;
