// SPDX-License-Identifier: Apache-2.0
//! The boundary of a face that states no loop: the sides of its rectangle in
//! the parameters of its surface.
//!
//! The rectangle is the trim domain of the face, else the domain of the
//! surface. Each side is stated as a parameter curve, from which the edge takes
//! its 3D curve like any other edge that states no curve of its own.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::decode::surface_point;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::rolling_ball_jet_point;
use cadmpeg_ir::math::Point3;

use super::input::{
    Affine2, BodyInput, CoedgeInput, EdgeInput, FaceInput, LoopInput, PcurveInput, PcurveInputKind,
    PcurveUseInput, SurfaceInput, SurfaceInputKind, VertexInput,
};
use super::lift::Support;
use super::math::{apply_affine2, is_domain_sentinel};

/// Excess below a full turn that rounding leaves in an angular range.
const TURN_TOLERANCE: f64 = 1.0e-9;
/// Distance in millimetres within which the points of a side are one point.
const COLLAPSED_SIDE: f64 = 1.0e-6;
/// The corner at which each side ends.
const NEXT: [usize; 4] = [1, 2, 3, 0];

/// The rectangle of one face without loops.
pub(super) struct Rectangle {
    pub(super) face: usize,
    pub(super) surface: usize,
    /// Corners in declared parameters, counterclockwise from the low corner.
    /// Side `i` runs from corner `i` to the next.
    corners: [[f64; 2]; 4],
    /// Whether the declared `u` and `v` ranges close on themselves.
    closes: [bool; 2],
    /// Whether the loops run clockwise in declared parameters.
    reversed: bool,
    /// The parameter curve of each side.
    pcurves: [usize; 4],
}

/// The knot interval of one direction of a spline surface.
fn knot_interval(knots: &[f64], degree: u32) -> Option<[f64; 2]> {
    let degree = usize::try_from(degree).ok()?;
    let last = knots.len().checked_sub(degree.checked_add(1)?)?;
    Some([*knots.get(degree)?, *knots.get(last)?])
}

/// The rectangle that bounds a face without loops on `surface`, when it is not
/// the whole of a surface that needs no boundary.
fn domain(surface: &SurfaceInput, trim: Option<[[f64; 2]; 2]>) -> Option<[[f64; 2]; 2]> {
    let own = surface.uv_param.map(|uv| uv.domain);
    match &surface.kind {
        SurfaceInputKind::Plane
        | SurfaceInputKind::Cylinder { .. }
        | SurfaceInputKind::Cone { .. }
        | SurfaceInputKind::Sphere { .. }
        | SurfaceInputKind::Torus { .. } => trim.or(own),
        SurfaceInputKind::Nurbs {
            degree_u,
            degree_v,
            knots_u,
            knots_v,
            ..
        } => {
            let [low, high] = trim?;
            let u = knot_interval(knots_u, *degree_u)?;
            let v = knot_interval(knots_v, *degree_v)?;
            let whole = low[0] <= u[0] && high[0] >= u[1] && low[1] <= v[0] && high[1] >= v[1];
            (!whole).then_some([low, high])
        }
        // The other surfaces end where their own domain ends.
        _ => trim.filter(|trim| Some(*trim) != own),
    }
}

/// Adds the parameter curves of every face without loops that has a bounded
/// rectangle. `maps` take the declared parameters of each surface to those of
/// its carrier.
pub(super) fn frame(input: &mut BodyInput, maps: &[Affine2]) -> Vec<Rectangle> {
    let mut rectangles = Vec::new();
    for (fi, face) in input.faces.iter().enumerate() {
        if !face.loops.is_empty() {
            continue;
        }
        let Some((si, surface, map)) = face
            .surface
            .and_then(|si| Some((si, input.surfaces.get(si)?, *maps.get(si)?)))
        else {
            continue;
        };
        let Some([low, mut high]) = domain(surface, face.trim) else {
            continue;
        };
        if low.iter().chain(&high).any(|&x| is_domain_sentinel(x))
            || !(low[0] < high[0] && low[1] < high[1])
        {
            continue;
        }
        let mut closes = [false; 2];
        for axis in 0..2 {
            let mut end = low;
            end[axis] = high[axis];
            let (from, to) = (apply_affine2(map, low), apply_affine2(map, end));
            let (du, dv) = ((to.u - from.u).abs(), (to.v - from.v).abs());
            let (carrier_axis, span) = if du >= dv { (0, du) } else { (1, dv) };
            let angle = match &surface.kind {
                SurfaceInputKind::Cylinder { .. }
                | SurfaceInputKind::Cone { .. }
                | SurfaceInputKind::Sphere { .. } => carrier_axis == 0,
                SurfaceInputKind::Torus { .. } => true,
                _ => false,
            };
            if angle && span >= TAU - TURN_TOLERANCE {
                closes[axis] = true;
                high[axis] = low[axis] + (high[axis] - low[axis]) * (TAU / span);
            }
            if let SurfaceInputKind::Nurbs {
                degree_u,
                degree_v,
                knots_u,
                knots_v,
                closed_u,
                closed_v,
                ..
            } = &surface.kind
            {
                let (closed, knots, degree) = if carrier_axis == 0 {
                    (*closed_u, knots_u, *degree_u)
                } else {
                    (*closed_v, knots_v, *degree_v)
                };
                closes[axis] = closed
                    && knot_interval(knots, degree)
                        .is_some_and(|[a, b]| low[axis] <= a && high[axis] >= b);
            }
        }
        let corners = [low, [high[0], low[1]], high, [low[0], high[1]]];
        let mirrored = map[0][0] * map[1][1] - map[0][1] * map[1][0] < 0.0;
        let pcurves = [0, 1, 2, 3].map(|side| {
            let index = input.pcurves.len();
            input.pcurves.push(PcurveInput {
                transform2d: None,
                kind: PcurveInputKind::Nurbs {
                    degree: 1,
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    poles: vec![corners[side], corners[NEXT[side]]],
                    weights: None,
                    closed: false,
                },
            });
            index
        });
        rectangles.push(Rectangle {
            face: fi,
            surface: si,
            corners,
            closes,
            reversed: face.same_sense == mirrored,
            pcurves,
        });
    }
    rectangles
}

/// The arenas of a body that a boundary adds to.
pub(super) struct Boundary<'a> {
    pub(super) vertices: &'a mut Vec<VertexInput>,
    pub(super) edges: &'a mut Vec<EdgeInput>,
    pub(super) faces: &'a mut [FaceInput],
}

/// Gives the face of `rectangle` its vertices, edges and loops. `map` takes
/// declared parameters to those of `support`, and `scale` context lengths to
/// millimetres. Returns `false` when the surface cannot be evaluated.
pub(super) fn bound(
    ctx: &DecodeContext<'_>,
    body: &mut Boundary<'_>,
    rectangle: &Rectangle,
    support: &Support<'_>,
    map: Affine2,
    scale: f64,
) -> Result<bool, CodecError> {
    let corners = rectangle.corners;
    let point = |p: [f64; 2]| -> Result<Option<Point3>, CodecError> {
        let uv = apply_affine2(map, p);
        let point = match support {
            Support::Surface(surface) => {
                finite_or_refusal(surface_point(ctx, *surface, uv.u, uv.v))?
            }
            Support::Jet(jet) => finite_or_refusal(rolling_ball_jet_point(jet, uv.u, uv.v))?,
        };
        Ok(point.map(cadmpeg_ir::scalar::FinitePoint3::get))
    };
    let mut at = [Point3::new(0.0, 0.0, 0.0); 4];
    let mut collapsed = [false; 4];
    for side in 0..4 {
        let (a, b) = (corners[side], corners[NEXT[side]]);
        let middle = [0.5 * (a[0] + b[0]), 0.5 * (a[1] + b[1])];
        let (Some(start), Some(mid), Some(end)) = (point(a)?, point(middle)?, point(b)?) else {
            return Ok(false);
        };
        at[side] = start;
        collapsed[side] =
            start.distance(mid) <= COLLAPSED_SIDE && end.distance(mid) <= COLLAPSED_SIDE;
    }

    // Corners that are one point of the surface become one vertex.
    let mut same = [0, 1, 2, 3];
    let mut weld = |a: usize, b: usize| {
        let (from, to) = (same[a].max(same[b]), same[a].min(same[b]));
        for corner in &mut same {
            if *corner == from {
                *corner = to;
            }
        }
    };
    let [closes_u, closes_v] = rectangle.closes;
    if closes_u {
        weld(0, 1);
        weld(3, 2);
    }
    if closes_v {
        weld(0, 3);
        weld(1, 2);
    }
    for side in 0..4 {
        if collapsed[side] {
            weld(side, NEXT[side]);
        }
    }
    // The two sides across a range that closes are a seam, which bounds
    // nothing. Sides 1 and 3 run across `u`.
    let seam = |side: usize| if side % 2 == 1 { closes_u } else { closes_v };
    if (0..4).all(|side| seam(side) || collapsed[side]) {
        return Ok(true);
    }

    let mut vertex_of = [None; 4];
    let mut vertex = |vertices: &mut Vec<VertexInput>, corner: usize| {
        let corner = same[corner];
        *vertex_of[corner].get_or_insert_with(|| {
            let index = vertices.len();
            vertices.push(VertexInput {
                position: [at[corner].x, at[corner].y, at[corner].z].map(|x| x / scale),
                tolerance: None,
                spread_tolerance: None,
            });
            index
        })
    };
    let closed = closes_u || closes_v;
    let mut loops = Vec::new();
    let mut ring = Vec::new();
    for side in 0..4 {
        if seam(side) {
            continue;
        }
        if collapsed[side] {
            // A side of a band that is one point is a pole or an apex.
            if closed {
                loops.push(LoopInput {
                    vertex_only: Some(vertex(body.vertices, side)),
                    coedges: Vec::new(),
                });
            }
            continue;
        }
        let start_vertex = Some(vertex(body.vertices, side));
        let end_vertex = Some(vertex(body.vertices, NEXT[side]));
        let edge_index = body.edges.len();
        body.edges.push(EdgeInput {
            curve: None,
            trim: None,
            start_vertex,
            end_vertex,
            tolerance: None,
            degenerate: false,
        });
        ring.push(CoedgeInput {
            edge_index,
            same_sense: !rectangle.reversed,
            pcurve: Some(PcurveUseInput {
                pcurve: rectangle.pcurves[side],
                same_sense: !rectangle.reversed,
                isoparametric: None,
                interval: None,
            }),
        });
        // Each side of a band is a loop of its own.
        if closed {
            loops.push(LoopInput {
                vertex_only: None,
                coedges: std::mem::take(&mut ring),
            });
        }
    }
    if !ring.is_empty() {
        if rectangle.reversed {
            ring.reverse();
        }
        loops.push(LoopInput {
            vertex_only: None,
            coedges: ring,
        });
    }
    if let Some(face) = body.faces.get_mut(rectangle.face) {
        face.outer_loop = (loops.len() == 1).then_some(0);
        face.loops = loops;
    }
    Ok(true)
}
