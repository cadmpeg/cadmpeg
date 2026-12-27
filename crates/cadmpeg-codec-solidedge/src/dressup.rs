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

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Bore, CenterSource, Chamfer, ChamferSet, ChamferSize, Cone, Fillet,
    FilletSection, FilletSet, FilletSize, Hole, HoleHead, HolePositions, HoleShape, ShellFeature,
    StationAt, Stations, ThreadLength, ThreadSpec, ValueStation,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Targets, Thickness, WallSide};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Fraction, InteriorAngle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::extents::ScalarSlot::{Double, JDim, Measure};
use crate::extents::{
    model_point, named, named_of_class, real_at, simple_limit, slot, FeatureSlots,
    KIND_AFTER_NAME_HOLE, KIND_FROM_TO, SIDE_AFTER_NAME_HOLE,
};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::{
    chamfer_slots, hole_2d, hole_prop_data, hole_slots, hole_thread, round_slots, thin_wall_slots,
};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{
    counted_name_ends, dressup_edge_selection, edge_line, face_selection, selects_several_edges,
    vertex_point, PROXY_CLASS,
};
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{
    profile_members, profiles_selection, HOLE_2D_CLASS, PROFILE_AFTER_NAME_SHORT,
};
use crate::slots::{is, DOUBLE_CLASS, SIDE_AGAINST, SIDE_ALONG, SIDE_BOTH};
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
    selection_unread: bool,
    thread: ThreadNotes,
    radii_assumed: usize,
    second_side_unstated: bool,
    notes: Vec<LossNote>,
    /// The features that are assumed to stop at a straight stored edge.
    edge_stops_assumed: usize,
}

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

fn length(metres: f64, what: &str) -> Result<Dimension<PositiveLength>, String> {
    PositiveLength::new(metres * MM_PER_M)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the {what} {metres} is not a positive length"))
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
        pitch_diameter: None,
        pitch: None,
        hand: None,
        length: depth.map(ThreadLength::Blind),
        modeled: None,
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
        end.checked_add(crate::layout::hole_thread_names_prefix::LEN)?,
    )?;
    let (_, end) = read(bytes, end)?;
    let (size, end) = read(bytes, end)?;
    if size != designation {
        return None;
    }
    let nominal = View::f64_le_at(bytes, hole_thread::NOMINAL_DIAMETER)?;
    View::f64_le_at(
        bytes,
        end.checked_add(crate::layout::hole_thread_drill_prefix::LEN)?,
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
            pitch_diameter: None,
            pitch: None,
            hand: None,
            length: depth.map(ThreadLength::Blind),
            modeled: None,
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
    if selects_several_edges(&edge) {
        return Err("a variable-radius set selects several edges".to_owned());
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
    let mut points: Vec<(f64, NonNegativeLength)> = Vec::new();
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
        let value = NonNegativeLength::new(radius * MM_PER_M)
            .ok_or_else(|| format!("the vertex radius {radius} is not a length"))?;
        points.push((fraction, value));
    }
    points.sort_by(|a, b| a.0.total_cmp(&b.0));
    if points.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Err("two vertices of a variable-radius set lie at one end of the edge".to_owned());
    }
    let points = points
        .into_iter()
        .map(|(fraction, value)| {
            Ok(ValueStation {
                at: StationAt::Parameter {
                    along: Along::Chain {},
                    fraction: Some(Dimension::Literal(
                        Fraction::new(fraction)
                            .ok_or_else(|| "the fraction is invalid".to_owned())?,
                    )),
                },
                value: Some(Dimension::Literal(value)),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(FilletSize::Variable(Stations {
        points,
        law: None,
        chain_start: None,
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
) -> Result<Positions, String> {
    let profile = slot(object, end, PROFILE_AFTER_NAME_SHORT)?;
    let members = profile_members(cluster, types, profile)
        .ok_or_else(|| "its profile member list does not read".to_owned())?;
    let mut coordinates = Vec::new();
    for id in members {
        let Some(member) = cluster.object_of_class(types, id, HOLE_2D_CLASS) else {
            continue;
        };
        let x = real_at(&member, hole_2d::X, "hole position")? * MM_PER_M;
        let y = real_at(&member, hole_2d::Y, "hole position")? * MM_PER_M;
        if !x.is_finite() || !y.is_finite() {
            return Err("a hole position is not finite".to_owned());
        }
        coordinates.push((x, y));
    }
    if coordinates.is_empty() {
        return Err("its profile holds no hole position".to_owned());
    }
    let points = profiles_selection(ir, cluster, types, owner, &[profile], true, "hole")?;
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
    })
}

fn direction(frame: &FrameValue, side: f64) -> Result<Construction<kinds::Direction>, String> {
    let sign = if is(side, SIDE_ALONG) {
        1.0
    } else if is(side, SIDE_AGAINST) || is(side, SIDE_BOTH) {
        -1.0
    } else {
        return Err(format!("the side value {side} is not 1, 2 or 3"));
    };
    along(frame, sign)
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
    points: &[(f64, f64)],
    offset: f64,
) -> Result<HolePositions, String> {
    let normal = Vector3::from(frame.z_axis);
    points
        .iter()
        .map(|&(u, v)| {
            let at = model_point(frame, u, v);
            let point = FinitePoint3::new(Point3::new(
                at.x + offset * normal.x,
                at.y + offset * normal.y,
                at.z + offset * normal.z,
            ))
            .ok_or_else(|| "a hole position is not finite".to_owned())?;
            Ok(Construction::<kinds::Point> {
                resolved: Some(point),
                ..Construction::default()
            })
        })
        .collect::<Result<Vec<_>, String>>()
        .map(HolePositions::Placed)
}

struct Drilling {
    direction: Construction<kinds::Direction>,
    extent: Limit<Length>,
    start: Option<f64>,
    lead: f64,
    both: bool,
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
        both: false,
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
    let Positions {
        linked: positions,
        coordinates,
    } = positions(ir, owner, cluster, types, object, end)?;
    let prop = named_of_class(
        cluster,
        types,
        slot(object, end, HOLE_PROP_AFTER_NAME)?,
        "hole properties",
        PROP_DATA_CLASS,
    )?;
    let code = View::u32_le_at(prop.bytes, hole_prop_data::HOLE_TYPE)
        .ok_or_else(|| "the hole properties object is too short".to_owned())?;
    let prop_diameter = real_at(&prop, hole_prop_data::DIAMETER, "hole diameter")?;
    let profile_bore = profile_bore_diameter(cluster, types, object, end)?;
    let mut diameter = profile_bore.unwrap_or(prop_diameter);
    let threaded = View::u32_le_at(prop.bytes, hole_prop_data::THREADED) == Some(1);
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
    let counterbore = |head_diameter: f64, head_depth: f64| -> Result<HoleHead, String> {
        Ok(HoleHead::Counterbore {
            diameter: Some(length(head_diameter, "counterbore diameter")?),
            depth: Some(length(head_depth, "counterbore depth")?),
        })
    };
    let mut thread = None;
    let mut thread_notes = ThreadNotes::default();
    let mut notes = Vec::new();
    let head = match code {
        HOLE_SIMPLE => {
            if !threaded && is_threaded_bore(&prop, prop_diameter) {
                if profile_bore.is_none() {
                    diameter = tap_drill(&prop).ok_or_else(|| {
                        "the tap drill diameter of the threaded hole does not read".to_owned()
                    })? / MM_PER_M;
                }
                thread = thread_spec(&prop, hole_thread::NOMINAL_DIAMETER);
                thread_notes.unread = thread.is_none();
                thread_notes.standard_absent = thread.is_some();
                thread_notes.depth_assumed =
                    thread.as_ref().is_some_and(|spec| spec.length.is_some());
                notes.push(SolidEdgeLossCode::FeatureHoleThreadAssumed.note(format!(
                    "feature object {:#x}: a type-0 hole whose diameter matches its stored nominal thread diameter is assumed threaded; its bore uses the profile diameter or stored tap drill",
                    object.id
                )));
            }
            HoleHead::Plain
        }
        HOLE_COUNTERSINK => {
            let head_diameter = read_head_diameter()?;
            let radians = match slots.optional_nonzero_scalar(
                HOLE_SINK_ANGLE_AFTER_NAME,
                "countersink angle",
                JDim,
            )? {
                Some(radians) => radians,
                None => {
                    real_at(&prop, hole_prop_data::SINK_ANGLE, "countersink angle")?.to_radians()
                }
            };
            HoleHead::Countersink(Cone {
                diameter: Some(length(head_diameter, "countersink diameter")?),
                depth: None,
                angle: Some(angle(radians, "countersink angle")?),
            })
        }
        HOLE_COUNTERBORE => {
            let head_diameter = read_head_diameter()?;
            let head_depth = read_head_depth()?;
            counterbore(head_diameter, head_depth)?
        }
        HOLE_TAPPED => {
            let head_diameter = read_head_diameter()?;
            let head_depth = read_head_depth()?;
            thread = thread_spec(&prop, hole_thread::MAJOR_DIAMETER);
            thread_notes.unread = thread.is_none();
            thread_notes.standard_absent = thread.is_some();
            thread_notes.depth_assumed = thread
                .as_ref()
                .is_some_and(|thread| thread.length.is_some());
            if head_diameter > 0.0 && head_depth > 0.0 {
                counterbore(head_diameter, head_depth)?
            } else {
                HoleHead::Plain
            }
        }
        other => return Err(format!("the hole type {other} is not 0, 1, 2 or 3")),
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
    let kind = slots.scalar(KIND_AFTER_NAME_HOLE, "extent kind", Double)?;
    let mut second_side_unstated = false;
    let mut native_options = BTreeMap::new();
    let drilling = if is(kind, KIND_FROM_TO) {
        if code == HOLE_TAPPED && !matches!(head, HoleHead::Plain) {
            notes.push(SolidEdgeLossCode::FeatureHoleExtentAssumed.note(format!(
                "feature object {:#x}: a tapped hole with a counterbore between planes is assumed to start on the profile plane and end at the second plane", object.id
            )));
        }
        between_planes(cluster, types, object, end, frame, &head)?
    } else {
        let side = slots.scalar(SIDE_AFTER_NAME_HOLE, "side", Double)?;
        native_options = side_options(side);
        let direction = direction(frame, side)?;
        let both = is(side, SIDE_BOTH);
        let mut extent = simple_limit(
            kind,
            || match slots.optional_nonzero_scalar(HOLE_DEPTH_AFTER_NAME, "hole depth", Measure)? {
                Some(depth) => Ok(depth),
                None => real_at(&prop, hole_prop_data::DEPTH, "hole depth"),
            },
            "hole depth",
        )?
        .ok_or_else(|| format!("the extent kind {kind} is not 13, 14, 15 or 16"))?;
        let mut start = None;
        if both {
            match &mut extent {
                Limit::Amount(Dimension::Literal(depth)) if matches!(head, HoleHead::Plain) => {
                    start = Some(depth.get());
                    *depth = Length::new(2.0 * depth.get())
                        .ok_or_else(|| "the hole depth is not finite".to_owned())?;
                }
                _ => second_side_unstated = true,
            }
        }
        Drilling {
            direction,
            extent,
            start,
            lead: 0.0,
            both,
        }
    };
    if let Some(spec) = thread.as_mut() {
        if let Some(ThreadLength::Blind(Dimension::Literal(depth))) = spec.length {
            if drilling.both {
                spec.length = None;
                thread_notes.depth_assumed = false;
                native_options.insert(
                    cadmpeg_ir::codec_name!(HOLE_THREAD_DEPTH_KEY),
                    NativeOption::Length(Dimension::Literal(
                        Length::new(depth.get())
                            .ok_or_else(|| "the thread depth is not finite".to_owned())?,
                    )),
                );
                notes.push(SolidEdgeLossCode::FeatureThreadDepthAssumed.note(format!(
                    "feature object {:#x}: the thread depth is assumed to divide equally about the profile plane; the native option {HOLE_THREAD_DEPTH_KEY} retains the depth without a thread length from the hole start", object.id
                )));
            } else {
                spec.length = PositiveLength::new(depth.get() + drilling.lead)
                    .map(|length| ThreadLength::Blind(Dimension::Literal(length)));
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
    }
    let positions = match drilling.start {
        Some(offset) => {
            notes.push(SolidEdgeLossCode::FeatureHolePositionsResolved.note(format!(
                "feature object {:#x}: the hole starts away from its profile plane; resolved start positions sever the sketch-point links", object.id
            )));
            placed_positions(frame, &coordinates, offset)?
        }
        None => positions,
    };
    Ok(Read {
        operation: FeatureOperation::Hole(Box::new(Hole {
            positions,
            start: None,
            direction: Some(drilling.direction),
            shape: HoleShape::Bore(Bore {
                diameter: Some(length(diameter, "hole diameter")?),
                head: Some(head),
                taper: None,
                bottom: None,
                near_chamfer: None,
                neck_chamfer: None,
                far_chamfer: None,
            }),
            extent: Some(drilling.extent),
            standard: None,
            thread,
            targets: Some(Targets::Selected(Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            })),
            series: Vec::new(),
            native_options,
            source_settings: BTreeMap::new(),
        })),
        selection_unread: false,
        thread: thread_notes,
        radii_assumed: 0,
        second_side_unstated,
        notes,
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
    let assumed = class == DOUBLE_CLASS;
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
    let mut selection_unread = false;
    let mut radii_assumed = 0_usize;
    for k in 0..count {
        let (edges, stated) = edges_of(
            cluster,
            types,
            object,
            end,
            stride(ROUND_PROXY_AFTER_NAME, k, ROUND_STRIDE)?,
        )?;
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
        let kind =
            FeatureSlots::new(cluster, types, object, end).scalar(kind_at, "set kind", Double)?;
        let size = if is(kind, SET_CONSTANT_RADIUS) {
            let (radius, assumed) = set_radius(cluster, types, object, end, radius_at)?
                .ok_or_else(|| format!("set {k} has no radius"))?;
            radii_assumed += usize::from(assumed);
            FilletSize::Radius(length(radius, "radius")?)
        } else if is(kind, SET_VARIABLE_RADIUS) && count == 1 {
            let vertices_at = stride(ROUND_VERTICES_BASE, count, ROUND_VERTICES_PER_SET)?;
            variable_size(cluster, types, object, end, vertices_at)?
        } else {
            return Err(format!("the kind {kind} of set {k} is not 1"));
        };
        sets.push(FilletSet::Edges {
            edges,
            section: FilletSection {
                size: Some(size),
                profile: None,
                weight: None,
            },
            spine: None,
            hold: [None, None],
        });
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
            controls: BlendControls::default(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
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
    let mut stated = true;
    for index in 0..count {
        let edges_at = stride(CHAMFER_EDGES_AFTER_NAME, index, CHAMFER_STRIDE)?;
        let (edges, read) = edges_of(cluster, types, object, end, edges_at)?;
        stated &= read;
        selections.push(edges);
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
        (ChamferSize::Distance(length(first, "setback")?), None)
    } else if is(kind, CHAMFER_TWO_DISTANCES) {
        (
            ChamferSize::Distances {
                first: Some(length(first, "first setback")?),
                second: Some(length(second("second setback")?, "second setback")?),
            },
            Some(unread()),
        )
    } else if is(kind, CHAMFER_DISTANCE_ANGLE) {
        (
            ChamferSize::DistanceAngle {
                distance: Some(length(first, "setback")?),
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
                    edges,
                    size: Some(size.clone()),
                    reference: reference.clone(),
                    flip: None,
                    measure: None,
                })
                .collect(),
            controls: BlendControls::default(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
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
            bodies: None,
            removed,
            thickness: Some(Thickness::OneSide {
                value: Some(length(thickness, "wall thickness")?),
                side: Some(WallSide::Inside),
            }),
            faces: Vec::new(),
            join: None,
            face_meeting: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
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
            selections += usize::from(read.selection_unread);
            threads += usize::from(read.thread.unread);
            depths += usize::from(read.thread.depth_assumed);
            radii += read.radii_assumed;
            edge_stops += read.edge_stops_assumed;
            Ok((
                read.operation,
                read.thread.unread || second_side_unstated || selection_unstated,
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
