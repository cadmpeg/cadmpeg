// SPDX-License-Identifier: Apache-2.0
//! Neutral geometry of Parasolid B-spline carriers.
//!
//! [`b_curve`] and [`b_surface`] map the fields of a `NURBS_CURVE` or
//! `NURBS_SURF` node, with the control values, knot multiplicities, and
//! distinct knots of the nodes it names, to IR NURBS geometry. Control points
//! convert from metres to millimetres; knots and parameter-space poles keep
//! their stored values. The `sense` of the wrapping `B_SURFACE` stays with
//! the host.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::BTreeMap;

use crate::precision::MM_PER_METRE as MILLIMETRES_PER_METRE;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsError, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3};

use crate::records::node_type::{B_CURVE, B_SURFACE};
use crate::records::primary::Node;

/// The knot vector of one parameter direction: its declared distinct-knot
/// count and the multiplicity and distinct-knot values of the nodes it names.
#[derive(Debug, Clone, Copy)]
pub struct Knots<'a> {
    /// The declared distinct-knot count.
    pub count: usize,
    /// The knot multiplicities.
    pub multiplicities: &'a [u16],
    /// The distinct knots.
    pub values: &'a [f64],
}

/// The fields of a `NURBS_CURVE` node and the arrays it names.
#[derive(Debug, Clone, Copy)]
pub struct CurveFields<'a> {
    /// The degree.
    pub degree: u32,
    /// The number of control points.
    pub vertex_count: usize,
    /// The values per control point.
    pub vertex_dim: usize,
    /// Whether the control points carry weights.
    pub rational: bool,
    /// Whether the curve is periodic.
    pub periodic: bool,
    /// The control values, homogeneous when rational, in metres for a
    /// model-space curve.
    pub vertices: &'a [f64],
    /// The knot vector.
    pub knots: Knots<'a>,
}

/// The fields of a `NURBS_SURF` node and the arrays it names.
#[derive(Debug, Clone, Copy)]
pub struct SurfaceFields<'a> {
    /// The `u` and `v` degrees.
    pub degrees: [u32; 2],
    /// The `u` and `v` control-point counts.
    pub vertex_counts: [usize; 2],
    /// The values per control point.
    pub vertex_dim: usize,
    /// Whether the control points carry weights.
    pub rational: bool,
    /// Whether the surface is periodic in `u` and in `v`.
    pub periodic: [bool; 2],
    /// The control values in `u`-major order, homogeneous when rational, in
    /// metres.
    pub vertices: &'a [f64],
    /// The `u` and `v` knot vectors.
    pub knots: [Knots<'a>; 2],
}

/// A B-curve: a model-space curve, or a parameter-space curve of dimension 2.
#[derive(Debug, Clone, PartialEq)]
pub enum BCurve {
    /// A curve in model space, in millimetres.
    Spatial(NurbsCurve),
    /// A curve in the parameter space of a support surface.
    Planar(PcurveNurbs),
}

/// Why a B-spline carrier has no neutral geometry.
#[derive(Debug, Clone, PartialEq)]
pub enum Refusal {
    /// The fields contradict each other: a dimension that disagrees with the
    /// rational flag, a control or knot count that disagrees with its array,
    /// or a zero multiplicity.
    Fields,
    /// A homogeneous control point stores a weight that is zero or negative.
    NonpositiveWeight,
    /// The IR refuses the assembled lanes.
    Lanes(NurbsError),
}

/// The neutral geometry of a `NURBS_CURVE`: a model-space curve when its
/// control points are `x y z` or `x·w y·w z·w w`, a parameter-space curve
/// when they are `u v` or `u·w v·w w`. A vertex dimension of 4 is
/// homogeneous whatever the rational flag states.
pub fn b_curve(fields: &CurveFields<'_>) -> Result<BCurve, Refusal> {
    let expected = knot_total(fields.vertex_count, fields.degree)?;
    let knots = expand(&fields.knots, expected)?;
    match (fields.vertex_dim, fields.rational) {
        (3, false) | (4, _) => {
            let rational = fields.vertex_dim == 4;
            let (points, weights) = spatial_poles(fields.vertices, fields.vertex_count, rational)?;
            NurbsCurve::from_lanes(fields.degree, knots, points, weights, fields.periodic)
                .map(BCurve::Spatial)
                .map_err(Refusal::Lanes)
        }
        (2, false) | (3, true) => {
            let (points, weights) =
                planar_poles(fields.vertices, fields.vertex_count, fields.rational)?;
            PcurveNurbs::from_lanes(fields.degree, knots, points, weights, fields.periodic)
                .map(BCurve::Planar)
                .map_err(Refusal::Lanes)
        }
        _ => Err(Refusal::Fields),
    }
}

/// The neutral geometry of a `B_CURVE` node whose descriptor, control values,
/// multiplicities, and knots are in `nodes`.
#[must_use]
pub fn b_curve_of(nodes: &BTreeMap<u32, Node<'_>>, curve: Node<'_>) -> Option<BCurve> {
    let referenced = |node: Node<'_>, field: &str| nodes.get(&node.pointer(field)?).copied();
    if curve.kind() != B_CURVE {
        return None;
    }
    let desc = read_curve_fields(referenced(curve, "nurbs")?)?;
    let vertices = nodes.get(&desc.vertices)?.reals("vertices")?;
    let multiplicities = nodes.get(&desc.mult)?.shorts("mult")?;
    let knots = nodes.get(&desc.knots)?.reals("knots")?;
    b_curve(&CurveFields {
        degree: u32::from(desc.degree),
        vertex_count: desc.vertex_count,
        vertex_dim: usize::from(desc.vertex_dim),
        rational: desc.rational,
        periodic: desc.periodic,
        vertices: &vertices,
        knots: Knots {
            count: desc.distinct,
            multiplicities: &multiplicities,
            values: &knots,
        },
    })
    .ok()
}

/// The descriptor fields of a `NURBS_CURVE` node.
#[derive(Debug, Clone, Copy)]
pub struct CurveNodeFields {
    /// Degree of the curve.
    pub degree: u16,
    /// Stored number of control points.
    pub vertex_count: usize,
    /// Numbers in each control point.
    pub vertex_dim: u16,
    /// Whether each control point carries a weight.
    pub rational: bool,
    /// Whether the curve is periodic.
    pub periodic: bool,
    /// Stored number of distinct knots.
    pub distinct: usize,
    /// Node of the control points.
    pub vertices: u32,
    /// Node of the knot multiplicities.
    pub mult: u32,
    /// Node of the distinct knots.
    pub knots: u32,
}

/// Read the descriptor fields of a `NURBS_CURVE` node.
#[must_use]
pub fn read_curve_fields(node: Node<'_>) -> Option<CurveNodeFields> {
    let count = |name: &str| usize::try_from(node.integer(name)?).ok();
    Some(CurveNodeFields {
        degree: node.short("degree")?,
        vertex_count: count("n_vertices")?,
        vertex_dim: node.short("vertex_dim")?,
        rational: node.logical("rational")?,
        periodic: node.logical("periodic")?,
        distinct: count("n_knots")?,
        vertices: node.pointer("bspline_vertices")?,
        mult: node.pointer("knot_mult")?,
        knots: node.pointer("knots")?,
    })
}

/// Raw descriptor fields read once from a `NURBS_SURF` primary node.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SurfaceNodeFields {
    pub(crate) u_degree: u16,
    pub(crate) v_degree: u16,
    pub(crate) u_count: usize,
    pub(crate) v_count: usize,
    pub(crate) u_periodic: bool,
    pub(crate) v_periodic: bool,
    pub(crate) u_distinct: usize,
    pub(crate) v_distinct: usize,
    pub(crate) u_mult: u32,
    pub(crate) v_mult: u32,
    pub(crate) u_knots: u32,
    pub(crate) v_knots: u32,
    pub(crate) vertices: u32,
    pub(crate) vertex_dim: u16,
    pub(crate) rational: bool,
}

/// Read the shared fields of a `NURBS_SURF` node.
pub(crate) fn read_surface_fields(node: Node<'_>) -> Option<SurfaceNodeFields> {
    let count = |name: &str| usize::try_from(node.integer(name)?).ok();
    Some(SurfaceNodeFields {
        u_degree: node.short("u_degree")?,
        v_degree: node.short("v_degree")?,
        u_count: count("n_u_vertices")?,
        v_count: count("n_v_vertices")?,
        u_periodic: node.logical("u_periodic")?,
        v_periodic: node.logical("v_periodic")?,
        u_distinct: count("n_u_knots")?,
        v_distinct: count("n_v_knots")?,
        u_mult: node.pointer("u_knot_mult")?,
        v_mult: node.pointer("v_knot_mult")?,
        u_knots: node.pointer("u_knots")?,
        v_knots: node.pointer("v_knots")?,
        vertices: node.pointer("bspline_vertices")?,
        vertex_dim: node.short("vertex_dim")?,
        rational: node.logical("rational")?,
    })
}

/// The neutral geometry of a `B_SURFACE` node whose descriptor, control
/// values, multiplicities, and knots are in `nodes`.
#[must_use]
pub fn b_surface_of(
    nodes: &BTreeMap<u32, Node<'_>>,
    surface: Node<'_>,
    normal_reversed: bool,
) -> Option<NurbsSurface> {
    if surface.kind() != B_SURFACE {
        return None;
    }
    let data = nodes.get(&surface.pointer("nurbs")?).copied()?;
    let desc = read_surface_fields(data)?;
    let vertices = nodes.get(&desc.vertices)?.reals("vertices")?;
    let u_mult = nodes.get(&desc.u_mult)?.shorts("mult")?;
    let v_mult = nodes.get(&desc.v_mult)?.shorts("mult")?;
    let u_knots = nodes.get(&desc.u_knots)?.reals("knots")?;
    let v_knots = nodes.get(&desc.v_knots)?.reals("knots")?;
    b_surface(
        &SurfaceFields {
            degrees: [u32::from(desc.u_degree), u32::from(desc.v_degree)],
            vertex_counts: [desc.u_count, desc.v_count],
            vertex_dim: usize::from(desc.vertex_dim),
            rational: desc.rational,
            periodic: [desc.u_periodic, desc.v_periodic],
            vertices: &vertices,
            knots: [
                Knots {
                    count: desc.u_distinct,
                    multiplicities: &u_mult,
                    values: &u_knots,
                },
                Knots {
                    count: desc.v_distinct,
                    multiplicities: &v_mult,
                    values: &v_knots,
                },
            ],
        },
        normal_reversed,
    )
    .ok()
}

/// The neutral geometry of a `NURBS_SURF`, with its normal reversed when the
/// host's `B_SURFACE` sense reverses it.
pub fn b_surface(
    fields: &SurfaceFields<'_>,
    normal_reversed: bool,
) -> Result<NurbsSurface, Refusal> {
    matches!((fields.vertex_dim, fields.rational), (3, false) | (4, true))
        .then_some(())
        .ok_or(Refusal::Fields)?;
    let [u_count, v_count] = fields.vertex_counts;
    let count = u_count.checked_mul(v_count).ok_or(Refusal::Fields)?;
    let u_knots = expand(&fields.knots[0], knot_total(u_count, fields.degrees[0])?)?;
    let v_knots = expand(&fields.knots[1], knot_total(v_count, fields.degrees[1])?)?;
    let (points, weights) = spatial_poles(fields.vertices, count, fields.rational)?;
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(fields.degrees[0], u_knots, fields.periodic[0]),
        NurbsSurfaceAxis::new(fields.degrees[1], v_knots, fields.periodic[1]),
        NurbsSurfaceLanes::new(
            rows(&points, v_count),
            weights.map(|weights| rows(&weights, v_count)),
        ),
        normal_reversed,
    )
    .map_err(Refusal::Lanes)
}

fn rows<T: Clone>(values: &[T], width: usize) -> Vec<Vec<T>> {
    values.chunks(width.max(1)).map(<[T]>::to_vec).collect()
}

fn knot_total(vertex_count: usize, degree: u32) -> Result<usize, Refusal> {
    vertex_count
        .checked_add(usize::try_from(degree).map_err(|_| Refusal::Fields)?)
        .and_then(|total| total.checked_add(1))
        .ok_or(Refusal::Fields)
}

fn expand(knots: &Knots<'_>, expected: usize) -> Result<Vec<f64>, Refusal> {
    let multiplicities = knots
        .multiplicities
        .get(..knots.count)
        .ok_or(Refusal::Fields)?;
    let values = knots.values.get(..knots.count).ok_or(Refusal::Fields)?;
    (knots.count > 0 && multiplicities.iter().all(|multiplicity| *multiplicity > 0))
        .then_some(())
        .ok_or(Refusal::Fields)?;
    let mut expanded = Vec::new();
    for (value, multiplicity) in values.iter().zip(multiplicities) {
        let multiplicity = usize::from(*multiplicity);
        if expanded
            .len()
            .checked_add(multiplicity)
            .is_none_or(|total| total > expected)
        {
            return Err(Refusal::Fields);
        }
        expanded.extend((0..multiplicity).map(|_| *value));
    }
    (expanded.len() == expected)
        .then_some(expanded)
        .ok_or(Refusal::Fields)
}

fn weight(pole: &[f64], rational: bool) -> Result<f64, Refusal> {
    let weight = if rational {
        pole.last().copied().ok_or(Refusal::Fields)?
    } else {
        1.0
    };
    (weight > 0.0)
        .then_some(weight)
        .ok_or(Refusal::NonpositiveWeight)
}

type Lanes<P> = (Vec<P>, Option<Vec<f64>>);

fn spatial_poles(vertices: &[f64], count: usize, rational: bool) -> Result<Lanes<Point3>, Refusal> {
    poles::<_, 3>(vertices, count, rational, |pole, weight| {
        Point3::new(
            pole.first().copied().unwrap_or(0.0) / weight * MILLIMETRES_PER_METRE,
            pole.get(1).copied().unwrap_or(0.0) / weight * MILLIMETRES_PER_METRE,
            pole.get(2).copied().unwrap_or(0.0) / weight * MILLIMETRES_PER_METRE,
        )
    })
}

fn planar_poles(vertices: &[f64], count: usize, rational: bool) -> Result<Lanes<Point2>, Refusal> {
    poles::<_, 2>(vertices, count, rational, |pole, weight| {
        Point2::new(
            pole.first().copied().unwrap_or(0.0) / weight,
            pole.get(1).copied().unwrap_or(0.0) / weight,
        )
    })
}

fn poles<P, const DIMENSION: usize>(
    vertices: &[f64],
    count: usize,
    rational: bool,
    point: impl Fn(&[f64], f64) -> P,
) -> Result<Lanes<P>, Refusal> {
    let dim = DIMENSION
        .checked_add(usize::from(rational))
        .ok_or(Refusal::Fields)?;
    let lane = count.checked_mul(dim).ok_or(Refusal::Fields)?;
    let used = vertices.get(..lane).ok_or(Refusal::Fields)?;
    vertices
        .get(lane..)
        .ok_or(Refusal::Fields)?
        .iter()
        .all(|value| *value == 0.0)
        .then_some(())
        .ok_or(Refusal::Fields)?;
    let mut points = Vec::new();
    points
        .try_reserve_exact(count)
        .map_err(|_| Refusal::Fields)?;
    let mut weights = if rational {
        let mut w = Vec::new();
        w.try_reserve_exact(count).map_err(|_| Refusal::Fields)?;
        Some(w)
    } else {
        None
    };
    for pole in used.chunks_exact(dim) {
        let weight = weight(pole, rational)?;
        points.push(point(pole, weight));
        if let Some(weights) = &mut weights {
            weights.push(weight);
        }
    }
    Ok((points, weights))
}

#[cfg(test)]
mod tests;
