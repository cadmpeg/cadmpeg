// SPDX-License-Identifier: Apache-2.0
//! Holes, rounds and chamfers (`docs/formats/solidedge.md` §7), stated on the
//! feature's design operation.
//!
//! A feature whose slots do not resolve, or hold a value the specification
//! does not state, stays unresolved and adds `feature.dressup-unread`. The
//! edges a round or a chamfer selects are stored as topology proxies (§7.5);
//! they are stated as unread selections and add one
//! `feature.selection-unread` note for the document. The stations of a
//! variable-radius round read from the proxies of its vertices. Stored lengths are
//! metres and stored angles are radians; the design states millimetres.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Bore, CenterSource, Chamfer, ChamferSet, ChamferSize, Cone, Fillet,
    FilletSection, FilletSet, FilletSize, Hole, HoleHead, HolePositions, HoleShape, StationAt,
    Stations, ValueStation,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::ops::sketch::SketchPlane;
use cadmpeg_ir::design::options::Targets;
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Fraction, InteriorAngle, Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use crate::construction;
use crate::extents::{
    dimension_value, double_slot, is, measure_slot, named, profile_selection, real_at, slot,
    DIMENSION_CLASS, KIND_AFTER_NAME_HOLE, KIND_FINITE, KIND_THROUGH_ALL, MM_PER_M, PART_CLASS,
    SIDE_AFTER_NAME_HOLE, SIDE_AGAINST, SIDE_ALONG,
};
use crate::features::{feature_id, function_span, Kind, Listed};
use crate::layout::{hole_2d, hole_prop_data};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{profile_members, sketch_id, HOLE_2D_CLASS, PROFILE_AFTER_NAME_SHORT};

/// The class of the hole parameters.
const PROP_DATA_CLASS: &str = "CLSID_JMHolePropData";
/// The class of a stored edge or face selection.
const PROXY_CLASS: &str = "CLSID_JMTopologyProxy";

/// Bytes from the end of a function name to each hole slot (§7.2).
const HOLE_PROP_AFTER_NAME: usize = 96;
const HOLE_COUNTERBORE_DEPTH_AFTER_NAME: usize = 124;
const HOLE_SINK_ANGLE_AFTER_NAME: usize = 152;
const HOLE_DEPTH_AFTER_NAME: usize = 264;

/// Bytes from the end of a function name to the slots of a round (§7.3).
const ROUND_PROXY_AFTER_NAME: usize = 72;
const ROUND_KIND_AFTER_NAME: usize = 84;
const ROUND_RADIUS_AFTER_NAME: usize = 96;
/// Bytes between the slots of one kind in a round.
const ROUND_STRIDE: usize = 20;
/// Bytes from the end of a function name to the vertex proxies of a round with
/// `n` sets: `ROUND_VERTICES_BASE + ROUND_VERTICES_PER_SET * n` (§7.3).
const ROUND_VERTICES_BASE: usize = 108;
const ROUND_VERTICES_PER_SET: usize = 60;
/// Bytes between the last slot of a section of a variable-radius set and the
/// first slot of the next section.
const SECTION_GAP: usize = 12;

/// Bytes from the end of a function name to each chamfer slot (§7.4).
const CHAMFER_TYPE_AFTER_NAME: usize = 68;
/// The face on which the first setback lies (§7.4).
const CHAMFER_REFERENCE_AFTER_NAME: usize = 96;
const CHAMFER_EDGES_AFTER_NAME: usize = 128;
const CHAMFER_FIRST_AFTER_NAME: usize = 156;
const CHAMFER_SECOND_AFTER_NAME: usize = 184;

/// The hole types of `CLSID_JMHolePropData` (§7.2).
const HOLE_SIMPLE: u32 = 0;
const HOLE_COUNTERSINK: u32 = 1;
const HOLE_COUNTERBORE: u32 = 2;
const HOLE_TAPPED: u32 = 3;

/// The set kinds of a round (§7.3).
const SET_CONSTANT_RADIUS: f64 = 1.0;
const SET_VARIABLE_RADIUS: f64 = 2.0;

/// The last ten bytes of the geometry class identifier of a topology proxy
/// (§7.5).
const GEOMETRY_TAIL: [u8; 10] = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
/// The geometry kind byte of a straight edge (§7.5).
const GEOMETRY_LINE: u8 = 3;
/// The distance in metres within which a vertex coincides with an edge end.
const EPS_SAME_VERTEX: f64 = 1e-6;

/// The chamfer types (§7.4).
const CHAMFER_EQUAL: f64 = 41.0;
const CHAMFER_DISTANCE_ANGLE: f64 = 42.0;
const CHAMFER_TWO_DISTANCES: f64 = 43.0;

/// What one feature reads as.
struct Read {
    operation: FeatureOperation,
    /// The operation states an unread selection.
    selection_unread: bool,
    /// The feature is tapped and its thread is not stated.
    thread_unread: bool,
}

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    }
}

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

/// A positive stored length in metres, as a literal in millimetres.
fn length(metres: f64, what: &str) -> Result<Dimension<PositiveLength>, String> {
    PositiveLength::new(metres * MM_PER_M)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the {what} {metres} is not a positive length"))
}

/// A stored angle in radians that lies strictly between zero and a half turn.
fn angle(radians: f64, what: &str) -> Result<Dimension<InteriorAngle>, String> {
    InteriorAngle::new(radians)
        .map(Dimension::Literal)
        .ok_or_else(|| format!("the {what} {radians} is not between 0 and pi"))
}

/// The value of the `CLSID_JDim` a slot names; `None` where the slot holds
/// `0`.
fn dimension_slot(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<Option<f64>, String> {
    let id = slot(object, end, after)?;
    if id == 0 {
        return Ok(None);
    }
    let (found, class) = named(cluster, types, id, what)?;
    if class != DIMENSION_CLASS {
        return Err(format!("the {what} object is of class {class}"));
    }
    dimension_value(&found, what).map(Some)
}

/// Whether the slot names a topology proxy.
fn is_proxy(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
) -> bool {
    slot(object, end, after).is_ok_and(|id| {
        cluster
            .object(id)
            .is_some_and(|found| types.class_name(found.form, found.flags) == Some(PROXY_CLASS))
    })
}

/// `base + step * count`, checked.
fn stride(base: usize, count: usize, step: usize) -> Result<usize, String> {
    count
        .checked_mul(step)
        .and_then(|bytes| bytes.checked_add(base))
        .ok_or_else(|| "a slot offset overflows".to_owned())
}

/// The offset of the geometry record of a topology proxy: the byte after the
/// geometry class identifier (§7.5).
fn geometry_at(proxy: &Object<'_>) -> Result<usize, String> {
    proxy
        .bytes
        .windows(GEOMETRY_TAIL.len())
        .position(|window| window == GEOMETRY_TAIL)
        .map(|at| at + GEOMETRY_TAIL.len())
        .ok_or_else(|| "a topology proxy holds no geometry class identifier".to_owned())
}

/// The `f64` at `at`, finite.
fn finite_at(bytes: &[u8], at: usize, what: &str) -> Result<f64, String> {
    View::f64_le_at(bytes, at)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("the {what} of a topology proxy does not read"))
}

/// The start, direction and length of the straight edge a proxy stores, in
/// metres (§7.5).
fn line_edge(proxy: &Object<'_>) -> Result<([f64; 3], [f64; 3], f64), String> {
    let at = geometry_at(proxy)?;
    if proxy.bytes.get(at) != Some(&GEOMETRY_LINE) {
        return Err("a topology proxy does not hold a straight edge".to_owned());
    }
    let mut start = [0.0; 3];
    let mut direction = [0.0; 3];
    for i in 0..3 {
        start[i] = finite_at(proxy.bytes, at + 1 + 8 * i, "edge start")?;
        direction[i] = finite_at(proxy.bytes, at + 25 + 8 * i, "edge direction")?;
    }
    let length = finite_at(proxy.bytes, at + 57, "edge length")?;
    Ok((start, direction, length))
}

/// The point a vertex proxy stores, in metres (§7.5).
fn vertex_point(proxy: &Object<'_>) -> Result<[f64; 3], String> {
    let at = geometry_at(proxy)?;
    let mut point = [0.0; 3];
    for (i, value) in point.iter_mut().enumerate() {
        *value = finite_at(proxy.bytes, at + 8 * i, "vertex point")?;
    }
    Ok(point)
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The topology proxy object a slot names.
fn proxy_at<'a>(
    cluster: &Cluster<'a>,
    types: &'a TypeTable,
    object: &Object<'_>,
    end: usize,
    after: usize,
    what: &str,
) -> Result<Object<'a>, String> {
    let (found, class) = named(cluster, types, slot(object, end, after)?, what)?;
    if class != PROXY_CLASS {
        return Err(format!("the {what} object is of class {class}"));
    }
    Ok(found)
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
    let (start, direction, length) = line_edge(&edge)?;
    let finish = [
        start[0] + direction[0] * length,
        start[1] + direction[1] * length,
        start[2] + direction[2] * length,
    ];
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
        let point = vertex_point(&vertex)?;
        let fraction = if distance(point, start) <= EPS_SAME_VERTEX {
            0.0
        } else if distance(point, finish) <= EPS_SAME_VERTEX {
            1.0
        } else {
            return Err(format!("vertex {j} is not an end of the edge"));
        };
        let radius = dimension_slot(
            cluster,
            types,
            object,
            end,
            stride(radii_at, j, ROUND_STRIDE)?,
            "vertex radius",
        )?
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

/// The frame of the sketch `owner` owns.
fn frame_of(ir: &CadIr, owner: &FeatureId) -> Option<FrameValue> {
    let sketch = ir.design.sketches.iter().find(|s| &s.owner == owner)?;
    let SketchPlane::Placed(plane) = &sketch.plane else {
        return None;
    };
    plane.resolved.clone()
}

/// The hole positions of the profile the feature names: the points of its
/// sketch, which states one point per stored hole position (§7.2).
fn positions(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<HolePositions, String> {
    let profile = slot(object, end, PROFILE_AFTER_NAME_SHORT)?;
    let members = profile_members(cluster, types, profile)
        .ok_or_else(|| "its profile member list does not read".to_owned())?;
    let mut count = 0_usize;
    for id in members {
        let Some(member) = cluster.object(id) else {
            continue;
        };
        if types.class_name(member.form, member.flags) != Some(HOLE_2D_CLASS) {
            continue;
        }
        for at in [hole_2d::X, hole_2d::Y] {
            let value = real_at(&member, at, "hole position")?;
            if !value.is_finite() {
                return Err("a hole position is not finite".to_owned());
            }
        }
        count += 1;
    }
    if count == 0 {
        return Err("its profile holds no hole position".to_owned());
    }
    Ok(HolePositions::Points {
        points: profile_selection(&sketch_id(profile))?,
        centers: Some(BTreeSet::from([CenterSource::Points])),
    })
}

/// The drilling direction of the side value: along the profile normal for
/// side 2, against it for side 1.
fn direction(frame: &FrameValue, side: f64) -> Result<Construction<kinds::Direction>, String> {
    let normal = Vector3::from(frame.z_axis);
    let sign = if is(side, SIDE_ALONG) {
        1.0
    } else if is(side, SIDE_AGAINST) {
        -1.0
    } else {
        return Err(format!("the side value {side} is not 1 or 2"));
    };
    let resolved = UnitVector3::normalized(Vector3::new(
        sign * normal.x,
        sign * normal.y,
        sign * normal.z,
    ))
    .ok_or_else(|| "the profile normal is not a unit vector".to_owned())?;
    Ok(Construction::<kinds::Direction> {
        resolved: Some(resolved),
        ..construction::empty()
    })
}

/// The hole of a `JMHoleFunction` feature (§7.2).
fn hole(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
    frame: &FrameValue,
) -> Result<Read, String> {
    let positions = positions(cluster, types, object, end)?;
    let (prop, class) = named(
        cluster,
        types,
        slot(object, end, HOLE_PROP_AFTER_NAME)?,
        "hole properties",
    )?;
    if class != PROP_DATA_CLASS {
        return Err(format!("the hole properties object is of class {class}"));
    }
    let code = View::u32_le_at(prop.bytes, hole_prop_data::HOLE_TYPE)
        .ok_or_else(|| "the hole properties object is too short".to_owned())?;
    let diameter = real_at(&prop, hole_prop_data::DIAMETER, "hole diameter")?;
    let head_diameter = real_at(&prop, hole_prop_data::HEAD_DIAMETER, "head diameter")?;
    let head_depth = match dimension_slot(
        cluster,
        types,
        object,
        end,
        HOLE_COUNTERBORE_DEPTH_AFTER_NAME,
        "counterbore depth",
    )? {
        Some(depth) => depth,
        None => real_at(&prop, hole_prop_data::HEAD_DEPTH, "counterbore depth")?,
    };
    let counterbore = || -> Result<HoleHead, String> {
        Ok(HoleHead::Counterbore {
            diameter: Some(length(head_diameter, "counterbore diameter")?),
            depth: Some(length(head_depth, "counterbore depth")?),
        })
    };
    let mut thread_unread = false;
    let head = match code {
        HOLE_SIMPLE => HoleHead::Plain,
        HOLE_COUNTERSINK => {
            let radians = match dimension_slot(
                cluster,
                types,
                object,
                end,
                HOLE_SINK_ANGLE_AFTER_NAME,
                "countersink angle",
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
        HOLE_COUNTERBORE => counterbore()?,
        HOLE_TAPPED => {
            thread_unread = true;
            if head_diameter > 0.0 && head_depth > 0.0 {
                counterbore()?
            } else {
                HoleHead::Plain
            }
        }
        other => return Err(format!("the hole type {other} is not 0, 1, 2 or 3")),
    };
    let kind = double_slot(
        cluster,
        types,
        object,
        end,
        KIND_AFTER_NAME_HOLE,
        "extent kind",
    )?;
    let side = double_slot(cluster, types, object, end, SIDE_AFTER_NAME_HOLE, "side")?;
    let extent = if is(kind, KIND_THROUGH_ALL) {
        Limit::ThroughAll
    } else if is(kind, KIND_FINITE) {
        let depth = match dimension_slot(
            cluster,
            types,
            object,
            end,
            HOLE_DEPTH_AFTER_NAME,
            "hole depth",
        )? {
            Some(depth) => depth,
            None => real_at(&prop, hole_prop_data::DEPTH, "hole depth")?,
        };
        if depth <= 0.0 {
            return Err(format!("the hole depth {depth} is not positive"));
        }
        Limit::Amount(Dimension::Literal(
            Length::new(depth * MM_PER_M)
                .ok_or_else(|| "the hole depth is not finite".to_owned())?,
        ))
    } else {
        return Err(format!("the extent kind {kind} is not 13 or 16"));
    };
    Ok(Read {
        operation: FeatureOperation::Hole(Box::new(Hole {
            positions,
            start: None,
            direction: Some(direction(frame, side)?),
            shape: HoleShape::Bore(Bore {
                diameter: Some(length(diameter, "hole diameter")?),
                head: Some(head),
                taper: None,
                bottom: None,
                near_chamfer: None,
                neck_chamfer: None,
                far_chamfer: None,
            }),
            extent: Some(extent),
            standard: None,
            thread: None,
            targets: Some(Targets::Selected(Selection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            })),
            series: Vec::new(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
        selection_unread: false,
        thread_unread,
    })
}

/// The round of a `JMRoundFunction` feature (§7.3).
fn round(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Read, String> {
    let mut count = 0_usize;
    while is_proxy(
        cluster,
        types,
        object,
        end,
        stride(ROUND_PROXY_AFTER_NAME, count, ROUND_STRIDE)?,
    ) {
        count = count
            .checked_add(1)
            .ok_or_else(|| "the set count overflows".to_owned())?;
    }
    if count == 0 {
        return Err("it names no edge set".to_owned());
    }
    let mut sets = Vec::new();
    for k in 0..count {
        let kind_at = stride(
            ROUND_KIND_AFTER_NAME,
            count
                .checked_add(k)
                .ok_or_else(|| "a slot offset overflows".to_owned())?,
            ROUND_STRIDE,
        )?;
        let radius_at = stride(
            ROUND_RADIUS_AFTER_NAME,
            count
                .checked_mul(2)
                .and_then(|twice| twice.checked_add(k))
                .ok_or_else(|| "a slot offset overflows".to_owned())?,
            ROUND_STRIDE,
        )?;
        let kind = double_slot(cluster, types, object, end, kind_at, "set kind")?;
        let size = if is(kind, SET_CONSTANT_RADIUS) {
            let radius = dimension_slot(cluster, types, object, end, radius_at, "radius")?
                .ok_or_else(|| format!("set {k} has no radius"))?;
            FilletSize::Radius(length(radius, "radius")?)
        } else if is(kind, SET_VARIABLE_RADIUS) && count == 1 {
            let vertices_at = stride(ROUND_VERTICES_BASE, count, ROUND_VERTICES_PER_SET)?;
            variable_size(cluster, types, object, end, vertices_at)?
        } else {
            return Err(format!("the kind {kind} of set {k} is not 1"));
        };
        sets.push(FilletSet::Edges {
            edges: unread(),
            section: FilletSection {
                size: Some(size),
                profile: None,
                weight: None,
            },
            spine: None,
            hold: [None, None],
        });
    }
    Ok(Read {
        operation: FeatureOperation::Fillet(Box::new(Fillet {
            sets,
            controls: controls(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
        selection_unread: true,
        thread_unread: false,
    })
}

/// The chamfer of a `JMChamferFunction` feature (§7.4).
fn chamfer(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<Read, String> {
    let kind = double_slot(cluster, types, object, end, CHAMFER_TYPE_AFTER_NAME, "type")?;
    if !is_proxy(cluster, types, object, end, CHAMFER_EDGES_AFTER_NAME) {
        return Err("the edge slot names no topology proxy".to_owned());
    }
    let first = measure_slot(
        cluster,
        types,
        object,
        end,
        CHAMFER_FIRST_AFTER_NAME,
        "first setback",
    )?;
    let second =
        |what: &str| measure_slot(cluster, types, object, end, CHAMFER_SECOND_AFTER_NAME, what);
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
    if reference.is_some() && slot(object, end, CHAMFER_REFERENCE_AFTER_NAME).is_err() {
        return Err("the block has no reference slot".to_owned());
    }
    Ok(Read {
        operation: FeatureOperation::Chamfer(Box::new(Chamfer {
            sets: vec![ChamferSet {
                edges: unread(),
                size: Some(size),
                reference,
                flip: None,
                measure: None,
            }],
            controls: controls(),
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
        selection_unread: true,
        thread_unread: false,
    })
}

/// State the operation of each hole, round and chamfer feature that reads. A
/// feature that does not read keeps its unresolved operation and adds
/// `feature.dressup-unread`. Unread selections add one
/// `feature.selection-unread` note and tapped holes one
/// `feature.thread-unread` note, each naming the count of features.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let mut selections = 0_usize;
    let mut threads = 0_usize;
    for entry in listed {
        let Kind::Function(Some(function)) = &entry.kind else {
            continue;
        };
        if !matches!(
            function.as_str(),
            "JMHoleFunction" | "JMRoundFunction" | "JMChamferFunction"
        ) {
            continue;
        }
        let Some(object) = cluster.object(entry.object) else {
            continue;
        };
        if types.class_name(object.form, object.flags) != Some(PART_CLASS) {
            continue;
        }
        let Some((_, end)) = function_span(&object) else {
            continue;
        };
        let id = feature_id(entry.object);
        let read = match function.as_str() {
            "JMHoleFunction" => frame_of(ir, &id)
                .ok_or_else(|| "its profile is not a stated sketch".to_owned())
                .and_then(|frame| hole(cluster, types, &object, end, &frame)),
            "JMRoundFunction" => round(cluster, types, &object, end),
            _ => chamfer(cluster, types, &object, end),
        };
        match read {
            Ok(read) => {
                if let Some(feature) = ir.design.features.iter_mut().find(|f| f.id == id) {
                    feature.definition.operation = read.operation;
                    selections += usize::from(read.selection_unread);
                    threads += usize::from(read.thread_unread);
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::FeatureDressupUnread.note(format!(
                "feature object {:#x} ({function}) does not read: {reason}; the feature stays \
                 unresolved",
                entry.object
            ))),
        }
    }
    if selections > 0 {
        losses.push(SolidEdgeLossCode::FeatureSelectionUnread.note(format!(
            "{selections} feature(s) select edges that are not read; each states an unread \
             selection"
        )));
    }
    if threads > 0 {
        losses.push(SolidEdgeLossCode::FeatureThreadUnread.note(format!(
            "{threads} tapped hole feature(s) store a thread that is not read; each states its \
             tap drill bore without a thread"
        )));
    }
}

#[cfg(test)]
mod tests;
