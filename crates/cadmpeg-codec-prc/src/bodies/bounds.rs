// SPDX-License-Identifier: Apache-2.0
//! The boundary of a face that states no loop: the sides of its rectangle in
//! the parameters of its surface.
//!
//! The rectangle is the trim domain of the face, else the domain of the
//! surface. The surface itself tells which opposite sides are one curve, which
//! sides are one point and whether it has an area inside them. Each side that bounds the face is stated as a
//! parameter curve, from which the edge takes its 3D curve like any other edge
//! that states no curve of its own.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::nurbs_surface_isocurve;
use cadmpeg_ir::geometry::nurbs::sides::{side_extent, side_gap, NaturalBoundary, SIDE_CORNERS};
use cadmpeg_ir::geometry::nurbs::{
    nurbs_pcurve_parameter_domain, NurbsSurface, SurfaceParameterAxis,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::covers_full_turn;

use super::input::{
    Affine2, BodyInput, CoedgeInput, EdgeInput, FaceInput, LoopInput, PcurveInput, PcurveInputKind,
    PcurveUseInput, SurfaceInputKind, VertexInput,
};
use super::lift::Support;
use super::math::{
    apply_affine2, base_surface, invert_affine2, is_domain_sentinel, BaseSurface, TURN_TOLERANCE,
};

/// Distance in millimetres within which two points of a surface are one, for a
/// body that states no larger tolerance.
const MIN_SIDE_TOLERANCE: f64 = 1.0e-6;
/// The largest distance in millimetres that a body's or face's own tolerance
/// makes two points of a surface one.
const SIDE_TOLERANCE_CEILING: f64 = 0.1;
/// The poles that the sides of the spline faces of one body without loops can
/// repeat. Each such side is a whole row of its surface.
const BOUNDARY_POLE_LIMIT: usize = 1 << 23;
/// Steps in which a side without stored poles is compared along its length.
const SIDE_STEPS: u32 = 16;
/// The corner at which each side ends.
const NEXT: [usize; 4] = [1, 2, 3, 0];
/// The two pairs of opposite sides.
const OPPOSITE: [[usize; 2]; 2] = [[0, 2], [1, 3]];

/// The rectangle of one face without loops.
pub(super) struct Rectangle {
    pub(super) face: usize,
    pub(super) surface: usize,
    /// Corners in declared parameters, counterclockwise from the low corner.
    /// Side `i` runs from corner `i` to the next.
    corners: [[f64; 2]; 4],
    /// Whether the loops run clockwise in declared parameters.
    reversed: bool,
    /// The parameter curve of each side.
    pcurves: [usize; 4],
}

/// The knot interval of one direction of a spline surface.
fn knot_interval(knots: &[f64], degree: u32) -> Option<[f64; 2]> {
    let order = usize::try_from(degree).ok()?.checked_add(1)?;
    nurbs_pcurve_parameter_domain(degree, knots, knots.len().checked_sub(order)?)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
}

/// The rectangle of a face without loops on `surface`, in declared parameters.
fn domain(base: &BaseSurface<'_>, trim: Option<[[f64; 2]; 2]>) -> Option<[[f64; 2]; 2]> {
    let stated = trim.or(base.domain);
    match &base.surface.kind {
        SurfaceInputKind::Nurbs {
            degree_u,
            degree_v,
            knots_u,
            knots_v,
            ..
        } => {
            let u = knot_interval(knots_u, *degree_u)?;
            let v = knot_interval(knots_v, *degree_v)?;
            // The knots are implicit parameters and the rectangle is declared.
            let [a, b] =
                [[u[0], v[0]], [u[1], v[1]]].map(|knot| invert_affine2(base.implicit, knot));
            let knots = [
                [a[0].min(b[0]), a[1].min(b[1])],
                [a[0].max(b[0]), a[1].max(b[1])],
            ];
            let [low, high] = stated.unwrap_or(knots);
            // A spline surface ends at its knots.
            Some([
                [low[0].max(knots[0][0]), low[1].max(knots[0][1])],
                [high[0].min(knots[1][0]), high[1].min(knots[1][1])],
            ])
        }
        SurfaceInputKind::Sphere { .. } => {
            Some(stated.unwrap_or([[0.0, -FRAC_PI_2], [TAU, FRAC_PI_2]]))
        }
        SurfaceInputKind::Torus { .. } => Some(stated.unwrap_or([[0.0, 0.0], [TAU, TAU]])),
        _ => stated,
    }
}

/// Whether the rectangle passes over a pole of a sphere or the apex of a cone,
/// where the surface folds and the rectangle bounds no face.
fn folds(base: &BaseSurface<'_>, low: [f64; 2], high: [f64; 2]) -> bool {
    let map = base.implicit;
    let v = [low, high].map(|corner| apply_affine2(map, corner).v);
    let u = apply_affine2(map, [high[0], low[1]]).v;
    let (min, max) = (v[0].min(v[1]).min(u), v[0].max(v[1]).max(u));
    match base.surface.kind {
        SurfaceInputKind::Sphere { .. } => {
            min < -FRAC_PI_2 - TURN_TOLERANCE || max > FRAC_PI_2 + TURN_TOLERANCE
        }
        SurfaceInputKind::Cone {
            radius_at_origin,
            semi_angle,
        } => {
            let radius = |v: f64| radius_at_origin + v * semi_angle.tan();
            let slack = TURN_TOLERANCE * radius_at_origin.abs().max(1.0);
            radius(min).min(radius(max)) < -slack && radius(min).max(radius(max)) > slack
        }
        _ => false,
    }
}

/// Adds the parameter curves of every face that lists no loop and has a
/// bounded rectangle. `maps` take the declared parameters of each surface to
/// those of its carrier.
pub(super) fn frame(input: &mut BodyInput, maps: &[Option<Affine2>]) -> Vec<Rectangle> {
    let mut rectangles = Vec::new();
    let mut poles_left = BOUNDARY_POLE_LIMIT;
    for (fi, face) in input.faces.iter().enumerate() {
        if face.lists_loops || !face.loops.is_empty() {
            continue;
        }
        let Some((si, base, map)) = face
            .surface
            .and_then(|si| Some((si, base_surface(&input.surfaces, si)?, (*maps.get(si)?)?)))
        else {
            continue;
        };
        let Some([low, mut high]) = domain(&base, face.trim) else {
            continue;
        };
        if low.iter().chain(&high).any(|&x| is_domain_sentinel(x))
            || !(low[0] < high[0] && low[1] < high[1])
            || folds(&base, low, high)
        {
            continue;
        }
        if let SurfaceInputKind::Nurbs {
            degree_u,
            degree_v,
            knots_u,
            knots_v,
            ..
        } = &base.surface.kind
        {
            let poles = |knots: &[f64], degree: u32| {
                knots
                    .len()
                    .checked_sub(usize::try_from(degree).ok()?.checked_add(1)?)
            };
            // Two sides run along each direction.
            let left = poles(knots_u, *degree_u)
                .zip(poles(knots_v, *degree_v))
                .and_then(|(u, v)| u.checked_add(v)?.checked_mul(2))
                .and_then(|poles| poles_left.checked_sub(poles));
            let Some(left) = left else {
                continue;
            };
            poles_left = left;
        }
        // An angle covers no more than one turn.
        for axis in 0..2 {
            let mut end = low;
            end[axis] = high[axis];
            let (from, to) = (apply_affine2(map, low), apply_affine2(map, end));
            let (du, dv) = ((to.u - from.u).abs(), (to.v - from.v).abs());
            let angle = match &base.surface.kind {
                SurfaceInputKind::Cylinder { .. }
                | SurfaceInputKind::Revolution { .. }
                | SurfaceInputKind::Cone { .. }
                | SurfaceInputKind::Sphere { .. } => du >= dv,
                SurfaceInputKind::Torus { .. } => true,
                _ => false,
            };
            let span = du.max(dv);
            if angle && covers_full_turn(span, TURN_TOLERANCE) {
                high[axis] = low[axis] + (high[axis] - low[axis]) * (TAU / span);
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
            reversed: face.same_sense == mirrored,
            pcurves,
        });
    }
    rectangles
}

/// What the sides of a rectangle are.
#[derive(Default)]
struct Sides {
    /// The sides that are one point.
    collapsed: [bool; 4],
    /// Whether sides 0 and 2, and sides 1 and 3, are one curve.
    same: [bool; 2],
}

/// The sides of a rectangle on a spline surface, from the pole rows of the
/// surface at the sides. `None` where a side runs over a part of the knots, so
/// that its row has more than the side.
fn pole_sides(
    ctx: &DecodeContext<'_>,
    surface: &NurbsSurface,
    corners: [Point2; 4],
    tolerance: f64,
) -> Result<Option<Sides>, CodecError> {
    let domains = [
        nurbs_pcurve_parameter_domain(surface.u_degree(), surface.u_knots(), surface.u_count()),
        nurbs_pcurve_parameter_domain(surface.v_degree(), surface.v_knots(), surface.v_count()),
    ];
    let [Some(u), Some(v)] = domains else {
        return Ok(None);
    };
    let domains = [u.endpoints(), v.endpoints()];
    let mut rows = Vec::with_capacity(4);
    for [from, to] in SIDE_CORNERS {
        let (a, b) = (corners[from], corners[to]);
        let (fixed, at, along, [low, high]) = if a.u.to_bits() == b.u.to_bits() {
            (SurfaceParameterAxis::U, a.u, [a.v, b.v], domains[1])
        } else {
            (SurfaceParameterAxis::V, a.v, [a.u, b.u], domains[0])
        };
        if along[0].min(along[1]) > low || along[0].max(along[1]) < high {
            return Ok(None);
        }
        let Some(row) = nurbs_surface_isocurve(ctx, surface, fixed, at)? else {
            return Ok(None);
        };
        rows.push(row);
    }
    let mut sides = Sides::default();
    for (collapsed, row) in sides.collapsed.iter_mut().zip(&rows) {
        *collapsed = side_extent(row.weighted_poles().map(|(pole, _)| pole))
            .is_some_and(|extent| extent <= tolerance);
    }
    for (same, [low, high]) in sides.same.iter_mut().zip(OPPOSITE) {
        if let (Some(first), Some(second)) = (rows.get(low), rows.get(high)) {
            *same = side_gap(first.weighted_poles(), second.weighted_poles())
                .is_some_and(|gap| gap <= tolerance);
        }
    }
    Ok(Some(sides))
}

/// Points of the surface along the straight parameter line from `a` to `b`.
/// `None` where the surface has no point somewhere on the line.
fn line(
    ctx: &DecodeContext<'_>,
    support: &Support<'_>,
    a: Point2,
    b: Point2,
) -> Result<Option<Vec<Point3>>, CodecError> {
    let mut points = Vec::new();
    for step in 0..=SIDE_STEPS {
        let uv = between(a, b, f64::from(step) / f64::from(SIDE_STEPS));
        let Some(point) = support.point(ctx, uv)? else {
            return Ok(None);
        };
        points.push(point);
    }
    Ok(Some(points))
}

/// The parameters at the fraction `t` of the way from `a` to `b`.
fn between(a: Point2, b: Point2, t: f64) -> Point2 {
    Point2::new(a.u + (b.u - a.u) * t, a.v + (b.v - a.v) * t)
}

/// Whether two lines of points are one curve.
fn coincide(first: &[Point3], second: &[Point3], tolerance: f64) -> bool {
    first
        .iter()
        .zip(second)
        .all(|(a, b)| a.distance(*b) <= tolerance)
}

/// The sides of a rectangle, from points of the surface along them. `None`
/// where the surface has no point somewhere on a side.
fn sampled_sides(
    ctx: &DecodeContext<'_>,
    support: &Support<'_>,
    corners: [Point2; 4],
    tolerance: f64,
) -> Result<Option<Sides>, CodecError> {
    let mut points: [Vec<Point3>; 4] = Default::default();
    for ([from, to], side) in SIDE_CORNERS.into_iter().zip(&mut points) {
        let Some(found) = line(ctx, support, corners[from], corners[to])? else {
            return Ok(None);
        };
        *side = found;
    }
    let mut sides = Sides::default();
    for (collapsed, side) in sides.collapsed.iter_mut().zip(&points) {
        *collapsed = side_extent(side.iter().copied()).is_some_and(|extent| extent <= tolerance);
    }
    for (same, [low, high]) in sides.same.iter_mut().zip(OPPOSITE) {
        if let (Some(first), Some(second)) = (points.get(low), points.get(high)) {
            *same = coincide(first, second, tolerance);
        }
    }
    Ok(Some(sides))
}

/// Whether the surface inside a rectangle has an area. It has none where the
/// lines that run across it, in one of the two directions, are all the curve
/// of the side they run beside. `None` where the surface has no point
/// somewhere inside.
fn has_area(
    ctx: &DecodeContext<'_>,
    support: &Support<'_>,
    corners: [Point2; 4],
    tolerance: f64,
) -> Result<Option<bool>, CodecError> {
    for [side, opposite] in OPPOSITE {
        let ([from, to], [end_from, end_to]) = (SIDE_CORNERS[side], SIDE_CORNERS[opposite]);
        let Some(beside) = line(ctx, support, corners[from], corners[to])? else {
            return Ok(None);
        };
        let mut leaves = false;
        for step in 1..SIDE_STEPS {
            let t = f64::from(step) / f64::from(SIDE_STEPS);
            let a = between(corners[from], corners[end_from], t);
            let b = between(corners[to], corners[end_to], t);
            let Some(inside) = line(ctx, support, a, b)? else {
                return Ok(None);
            };
            if !coincide(&beside, &inside, tolerance) {
                leaves = true;
                break;
            }
        }
        if !leaves {
            return Ok(Some(false));
        }
    }
    Ok(Some(true))
}

/// The arenas of a body that a boundary adds to.
pub(super) struct Boundary<'a> {
    pub(super) vertices: &'a mut Vec<VertexInput>,
    pub(super) edges: &'a mut Vec<EdgeInput>,
    pub(super) faces: &'a mut [FaceInput],
}

/// How a rectangle bounds its face.
pub(super) enum Bound {
    /// The face covers a surface that closes on itself and has no loop.
    Closed,
    /// The face has its loops.
    Sides,
    /// The sides leave no boundary and the surface has no area between them.
    Thin,
    /// The surface cannot be evaluated along the sides.
    Unknown,
}

/// Gives the face of `rectangle` its vertices, edges and loops. `map` takes
/// declared parameters to those of `support`, `scale` context lengths to
/// millimetres, and points within `tolerance` millimetres are one.
pub(super) fn bound(
    ctx: &DecodeContext<'_>,
    body: &mut Boundary<'_>,
    rectangle: &Rectangle,
    support: &Support<'_>,
    map: Affine2,
    scale: f64,
    tolerance: f64,
) -> Result<Bound, CodecError> {
    let tolerance = tolerance.clamp(MIN_SIDE_TOLERANCE, SIDE_TOLERANCE_CEILING);
    let corners = rectangle.corners.map(|corner| apply_affine2(map, corner));
    let mut at = [Point3::new(0.0, 0.0, 0.0); 4];
    for (point, uv) in at.iter_mut().zip(corners) {
        let Some(found) = support.point(ctx, uv)? else {
            return Ok(Bound::Unknown);
        };
        *point = found;
    }
    let spline = match support {
        Support::Surface(surface) => match surface.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(surface)) => Some(surface),
            _ => None,
        },
        Support::Jet(_) | Support::Model { .. } => None,
    };
    let mut sides = match spline {
        Some(surface) => pole_sides(ctx, surface, corners, tolerance)?,
        None => None,
    };
    if sides.is_none() {
        sides = sampled_sides(ctx, support, corners, tolerance)?;
    }
    let Some(Sides { collapsed, same }) = sides else {
        return Ok(Bound::Unknown);
    };
    let boundary = NaturalBoundary::new(collapsed, same, !rectangle.reversed);
    if boundary.is_closed() {
        return Ok(match has_area(ctx, support, corners, tolerance)? {
            Some(true) => Bound::Closed,
            Some(false) => Bound::Thin,
            None => Bound::Unknown,
        });
    }

    let mut vertex_of = [None; 4];
    let mut vertex = |vertices: &mut Vec<VertexInput>, corner: usize| {
        let corner = boundary.corner(corner);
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
    // Sides that are one curve are a seam, which bounds nothing.
    let closed = (0..2).any(|side| boundary.is_seam(side));
    let mut loops = Vec::new();
    let mut ring = Vec::new();
    for side in 0..4 {
        if boundary.is_seam(side) {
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
    Ok(Bound::Sides)
}
