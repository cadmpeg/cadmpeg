// SPDX-License-Identifier: Apache-2.0
//! B-rep records: the carriers and topology of one body, converted from and
//! to the IR, and encoded as a B-rep prim (spec §17).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod convert;
pub(crate) mod lift;
pub(crate) mod nurbs;
pub(crate) mod patch;
pub(crate) mod primitive;
pub(crate) mod scale;
pub(crate) mod solid;

use cadmpeg_ir::geometry::nurbs::sides::{side_extent, side_gap};
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Catalog {
    Analytic,
    Nurbs,
}

impl Catalog {
    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::Analytic => "analytic",
            Self::Nurbs => "nurbs",
        }
    }
}

pub(crate) type Reference = (Catalog, usize);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct EdgeRecord {
    pub(crate) vertices: [usize; 2],
    pub(crate) curve: Option<Reference>,
    pub(crate) range: [f64; 2],
    pub(crate) same_sense: bool,
    pub(crate) tolerance: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OrientedEdgeRecord {
    pub(crate) edge: usize,
    pub(crate) orientation: bool,
    pub(crate) pcurve: Option<Reference>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoopRecord {
    pub(crate) oriented_edges: Vec<usize>,
    pub(crate) vertex: Option<usize>,
    pub(crate) poles: Vec<PoleRecord>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PoleRecord {
    pub(crate) after: usize,
    pub(crate) vertex: usize,
    pub(crate) pcurve: Option<Reference>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FaceRecord {
    pub(crate) loops: Vec<usize>,
    pub(crate) surface: Reference,
    pub(crate) same_sense: bool,
    pub(crate) id: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShellRecord {
    pub(crate) faces: Vec<usize>,
    pub(crate) closed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SolidRecord {
    pub(crate) outer: usize,
    pub(crate) voids: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceKind {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
    Extrusion,
    Revolution,
}

impl SurfaceKind {
    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::Plane => "plane",
            Self::Cylinder => "cylinder",
            Self::Cone => "cone",
            Self::Sphere => "sphere",
            Self::Torus => "torus",
            Self::Extrusion => "extrusion",
            Self::Revolution => "revolution",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CurveKind {
    Line,
    Circle,
    Ellipse,
    Parabola,
    Hyperbola,
}

impl CurveKind {
    pub(crate) const fn token(self) -> &'static str {
        match self {
            Self::Line => "line",
            Self::Circle => "circle",
            Self::Ellipse => "ellipse",
            Self::Parabola => "parabola",
            Self::Hyperbola => "hyperbola",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PcurveKind {
    Circle,
    Ellipse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Form {
    #[default]
    Open,
    Closed,
    Periodic,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Frame {
    pub(crate) position: [f64; 3],
    pub(crate) axis: [f64; 3],
    pub(crate) ref_direction: [f64; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AnalyticSurface {
    pub(crate) kind: SurfaceKind,
    pub(crate) frame: Frame,
    pub(crate) params: Vec<f64>,
    pub(crate) profile: Option<Reference>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AnalyticCurve {
    pub(crate) kind: CurveKind,
    pub(crate) frame: Frame,
    pub(crate) params: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AnalyticPcurve {
    pub(crate) kind: PcurveKind,
    pub(crate) position: [f64; 2],
    pub(crate) ref_direction: [f64; 2],
    pub(crate) params: Vec<f64>,
    pub(crate) range: [f64; 2],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NurbsSurfaceRecord {
    pub(crate) u_order: usize,
    pub(crate) v_order: usize,
    pub(crate) u_count: usize,
    pub(crate) v_count: usize,
    pub(crate) u_form: Form,
    pub(crate) v_form: Form,
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) weights: Vec<f64>,
    pub(crate) u_knots: Vec<f64>,
    pub(crate) v_knots: Vec<f64>,
}

impl NurbsSurfaceRecord {
    /// The record with `u` and `v` exchanged.
    pub(crate) fn transposed(self) -> Option<Self> {
        let order = (0..self.v_count)
            .flat_map(|v| (0..self.u_count).map(move |u| (u, v)))
            .map(|(u, v)| u.checked_mul(self.v_count)?.checked_add(v))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            u_order: self.v_order,
            v_order: self.u_order,
            u_count: self.v_count,
            v_count: self.u_count,
            u_form: self.v_form,
            v_form: self.u_form,
            points: order
                .iter()
                .map(|&at| self.points.get(at).copied())
                .collect::<Option<_>>()?,
            weights: order
                .iter()
                .map(|&at| self.weights.get(at).copied())
                .collect::<Option<_>>()?,
            u_knots: self.v_knots,
            v_knots: self.u_knots,
        })
    }

    /// The record of `nurbs`, or `None` where a weight is not positive.
    pub(crate) fn of(nurbs: &NurbsSurface) -> Option<Self> {
        let (u_count, v_count) = (nurbs.u_count(), nurbs.v_count());
        let point = |point: Point3| [point.x, point.y, point.z];
        let (points, weights) = match nurbs.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                let points: Vec<_> = rows.iter().flatten().map(|p| point(p.get())).collect();
                let weights = vec![1.0; points.len()];
                (points, weights)
            }
            NurbsPoleGrid::Rational { rows } => {
                let count = u_count.checked_mul(v_count)?;
                let mut points = Vec::with_capacity(count);
                let mut weights = Vec::with_capacity(count);
                for pole in rows.iter().flatten() {
                    let weight = pole.weight.get();
                    if weight <= 0.0 {
                        return None;
                    }
                    points.push(point(pole.point.get()));
                    weights.push(weight);
                }
                (points, weights)
            }
        };
        let form = |periodic: bool| if periodic { Form::Periodic } else { Form::Open };
        Some(Self {
            u_order: usize::try_from(nurbs.u_degree()).ok()?.checked_add(1)?,
            v_order: usize::try_from(nurbs.v_degree()).ok()?.checked_add(1)?,
            u_count,
            v_count,
            u_form: form(nurbs.u_periodic()),
            v_form: form(nurbs.v_periodic()),
            points,
            weights,
            u_knots: nurbs.u_knots().as_slice().to_vec(),
            v_knots: nurbs.v_knots().as_slice().to_vec(),
        })
    }

    /// The surface with its points multiplied by `scale`, where `periodic`
    /// tells the parameters that repeat.
    pub(crate) fn surface(
        &self,
        scale: f64,
        [u_periodic, v_periodic]: [bool; 2],
    ) -> Result<NurbsSurface, String> {
        let degree = |order: usize| {
            let degree = order.checked_sub(1).and_then(|at| u32::try_from(at).ok());
            degree.ok_or("an order has no degree")
        };
        let row = |u: usize| {
            let start = u.checked_mul(self.v_count)?;
            let end = start.checked_add(self.v_count)?;
            Some(start..end)
        };
        let rows = (0..self.u_count).map(|u| {
            let range = row(u).ok_or("a pole index overflows")?;
            let points = self.points.get(range).ok_or("a pole is missing")?;
            let points = points.iter().map(|point| finite_point(*point, scale));
            points.map(|point| point.map(FinitePoint3::get)).collect()
        });
        let rows = rows.collect::<Result<Vec<Vec<Point3>>, String>>()?;
        let weights = rational(&self.weights)
            .map(|weights| {
                (0..self.u_count)
                    .map(|u| {
                        let range = row(u).ok_or("a pole index overflows")?;
                        Ok(weights.get(range).unwrap_or_default().to_vec())
                    })
                    .collect::<Result<Vec<Vec<f64>>, String>>()
            })
            .transpose()?;
        let poles = NurbsPoleGrid::from_lanes(rows, weights).map_err(|error| error.to_string())?;
        NurbsSurface::new(
            NurbsSurfaceAxis::new(degree(self.u_order)?, self.u_knots.clone(), u_periodic),
            NurbsSurfaceAxis::new(degree(self.v_order)?, self.v_knots.clone(), v_periodic),
            poles,
            false,
        )
        .map_err(|error| error.to_string())
    }
}

/// The weights of a rational carrier. `None` where each weight is one.
pub(crate) fn rational(weights: &[f64]) -> Option<Vec<f64>> {
    weights
        .iter()
        .any(|weight| *weight != 1.0)
        .then(|| weights.to_vec())
}

pub(crate) fn finite_point(point: [f64; 3], scale: f64) -> Result<FinitePoint3, String> {
    FinitePoint3::new(Point3::from(point.map(|value| value * scale)))
        .ok_or_else(|| "a position is not finite".to_owned())
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NurbsCurveRecord<const N: usize> {
    pub(crate) order: usize,
    pub(crate) points: Vec<[f64; N]>,
    pub(crate) weights: Vec<f64>,
    pub(crate) knots: Vec<f64>,
    pub(crate) form: Form,
}

pub(crate) fn stays_near(
    points: impl IntoIterator<Item = [f64; 3]>,
    target: [f64; 3],
    tolerance: f64,
) -> bool {
    side_extent(std::iter::once(target).chain(points).map(Point3::from))
        .is_some_and(|extent| extent <= tolerance)
}

impl NurbsCurveRecord<3> {
    /// The curve with its points multiplied by `scale`. A curve that is not
    /// periodic as stated is read as a curve that does not repeat.
    pub(crate) fn curve(&self, scale: f64) -> Result<NurbsCurve, String> {
        let points = self
            .points
            .iter()
            .map(|point| finite_point(*point, scale).map(FinitePoint3::get))
            .collect::<Result<Vec<_>, _>>()?;
        let degree = self
            .order
            .checked_sub(1)
            .and_then(|order| u32::try_from(order).ok())
            .ok_or("a curve order exceeds u32")?;
        let build = |periodic| {
            NurbsPoles3::from_lanes(points.clone(), rational(&self.weights))
                .and_then(|poles| NurbsCurve::new(degree, self.knots.clone(), poles, periodic))
        };
        build(self.form == Form::Periodic)
            .or_else(|_| build(false))
            .map_err(|error| error.to_string())
    }

    pub(crate) fn collapsed(&self, tolerance: f64) -> bool {
        side_extent(self.points.iter().copied().map(Point3::from))
            .is_some_and(|extent| extent <= tolerance)
    }

    pub(crate) fn same_side(&self, other: &Self, tolerance: f64) -> bool {
        side_gap(self.weighted_points(), other.weighted_points())
            .is_some_and(|gap| gap <= tolerance)
    }

    fn weighted_points(&self) -> impl Iterator<Item = (Point3, f64)> + '_ {
        let points = self.points.iter().copied().map(Point3::from);
        points.zip(self.weights.iter().copied())
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Brep {
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) edges: Vec<EdgeRecord>,
    pub(crate) oriented_edges: Vec<OrientedEdgeRecord>,
    pub(crate) loops: Vec<LoopRecord>,
    pub(crate) faces: Vec<FaceRecord>,
    pub(crate) shells: Vec<ShellRecord>,
    pub(crate) solids: Vec<SolidRecord>,
    pub(crate) analytic_surfaces: Vec<AnalyticSurface>,
    pub(crate) nurbs_surfaces: Vec<NurbsSurfaceRecord>,
    pub(crate) analytic_curves: Vec<AnalyticCurve>,
    pub(crate) nurbs_curves: Vec<NurbsCurveRecord<3>>,
    pub(crate) analytic_pcurves: Vec<AnalyticPcurve>,
    pub(crate) nurbs_pcurves: Vec<NurbsCurveRecord<2>>,
    pub(crate) tolerance: f64,
    pub(crate) angle_scale: f64,
    pub(crate) valid: bool,
}

pub(crate) const DEFAULT_TOLERANCE: f64 = 1e-6;
