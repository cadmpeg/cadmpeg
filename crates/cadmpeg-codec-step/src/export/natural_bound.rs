// SPDX-License-Identifier: Apache-2.0
//! The STEP bound of a face that covers the whole domain of its surface.
//!
//! Two opposite sides that are one curve become one seam edge with two traces,
//! and a side that is one point becomes a vertex.

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::nurbs_surface_point;
use cadmpeg_ir::eval::{finite_or_refusal, nurbs_surface_isoline, IsolineDirection};
use cadmpeg_ir::geometry::nurbs::sides::{side_extent, side_gap, NaturalBoundary, SIDE_CORNERS};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point2, Point3};

use crate::geometry;
use crate::writer::{push_ref, push_refs, Ref, StepEmit};

/// The four sides of a surface domain and the loop they make, with the sides
/// and corners in the order of [`NaturalBoundary`].
#[derive(Clone)]
pub(super) struct NaturalBound {
    pub(super) boundary: NaturalBoundary,
    pub(super) corners: [Point3; 4],
    /// Each side on its free parameter.
    pub(super) sides: [SolvedCurveGeometry; 4],
    /// `[[u0, u1], [v0, v1]]`.
    pub(super) domain: [[f64; 2]; 2],
}

/// The isolines at the ends of the knot domains of a NURBS surface.
pub(super) struct PatchSides {
    domain: [[f64; 2]; 2],
    curves: [NurbsCurve; 4],
    /// Whether sides 0 and 2, and sides 1 and 3, are one curve.
    same: [bool; 2],
}

impl PatchSides {
    /// The sides of `nurbs`, where opposite sides are one curve within
    /// `tolerance`. The reason states why there are none.
    pub(super) fn of(
        admission: EvaluationAdmission<'_, '_>,
        nurbs: &NurbsSurface,
        tolerance: f64,
    ) -> Result<Result<Self, &'static str>, ResourceLimit> {
        let (Some(u), Some(v)) = (
            geometry::knot_domain(nurbs.u_degree(), nurbs.u_knots(), nurbs.u_count()),
            geometry::knot_domain(nurbs.v_degree(), nurbs.v_knots(), nurbs.v_count()),
        ) else {
            return Ok(Err("the support has no knot domain"));
        };
        let mut curves = Vec::with_capacity(4);
        for (direction, at) in [
            (IsolineDirection::ConstantV, v[0]),
            (IsolineDirection::ConstantU, u[1]),
            (IsolineDirection::ConstantV, v[1]),
            (IsolineDirection::ConstantU, u[0]),
        ] {
            curves.extend(nurbs_surface_isoline(admission, nurbs, direction, at)?);
        }
        let Ok(curves) = <[NurbsCurve; 4]>::try_from(curves) else {
            return Ok(Err("a side of the parameter rectangle does not evaluate"));
        };
        let periodic = [nurbs.v_periodic(), nurbs.u_periodic()];
        let same = std::array::from_fn(|side| {
            let [first, second] = [&curves[side], &curves[side + 2]];
            periodic[side]
                || side_gap(first.weighted_poles(), second.weighted_poles())
                    .is_some_and(|gap| gap <= tolerance)
        });
        Ok(Ok(Self {
            domain: [u, v],
            curves,
            same,
        }))
    }

    /// Whether sides 0 and 2, and sides 1 and 3, are one curve.
    pub(super) const fn same(&self) -> [bool; 2] {
        self.same
    }

    /// The point that `side` is within `tolerance`.
    pub(super) fn pole(&self, side: usize, tolerance: f64) -> Option<Point3> {
        let poles = || self.curves[side].weighted_poles().map(|(pole, _)| pole);
        poles()
            .next()
            .filter(|_| side_extent(poles()).is_some_and(|extent| extent <= tolerance))
    }

    /// The loop along the sides, with each side within `tolerance` of a point
    /// taken as that point. The reason states why there is none.
    pub(super) fn bound(
        self,
        admission: EvaluationAdmission<'_, '_>,
        nurbs: &NurbsSurface,
        counterclockwise: bool,
        tolerance: f64,
    ) -> Result<Result<NaturalBound, &'static str>, ResourceLimit> {
        let [[u0, u1], [v0, v1]] = self.domain;
        let mut corners = [Point3::new(0.0, 0.0, 0.0); 4];
        for (corner, (u, v)) in corners
            .iter_mut()
            .zip([(u0, v0), (u1, v0), (u1, v1), (u0, v1)])
        {
            let Some(point) = finite_or_refusal(nurbs_surface_point(admission, nurbs, u, v))?
            else {
                return Ok(Err("a parameter rectangle corner does not evaluate"));
            };
            *corner = point.get();
        }
        let boundary = NaturalBoundary::new(
            std::array::from_fn(|side| self.pole(side, tolerance).is_some()),
            self.same,
            counterclockwise,
        );
        for (index, corner) in corners.iter().enumerate() {
            for (other_index, other) in corners.iter().enumerate().skip(index + 1) {
                if boundary.corner(index) != boundary.corner(other_index)
                    && other.distance(*corner) <= tolerance
                {
                    return Ok(Err("two corners of the parameter rectangle coincide"));
                }
            }
        }
        Ok(Ok(NaturalBound {
            boundary,
            corners,
            sides: self.curves.map(SolvedCurveGeometry::Nurbs),
            domain: self.domain,
        }))
    }
}

/// Write `bound` as a `FACE_OUTER_BOUND` on `surface`.
pub(super) fn emit_natural_bound(
    e: &mut impl StepEmit,
    bound: &NaturalBound,
    surface: Ref,
    flag: &str,
) -> Option<Ref> {
    let boundary = bound.boundary;
    let mut vertices: Vec<Ref> = Vec::with_capacity(bound.corners.len());
    for (index, corner) in bound.corners.iter().enumerate() {
        let vertex = if let Some(shared) = vertices.get(boundary.corner(index)) {
            *shared
        } else {
            let point = geometry::point(e, *corner);
            e.vertex_point(point)
        };
        vertices.push(vertex);
    }
    let [[u0, u1], [v0, v1]] = bound.domain;
    let traces = [
        (Point2::new(0.0, v0), Point2::new(1.0, 0.0)),
        (Point2::new(u1, 0.0), Point2::new(0.0, 1.0)),
        (Point2::new(0.0, v1), Point2::new(1.0, 0.0)),
        (Point2::new(u0, 0.0), Point2::new(0.0, 1.0)),
    ];
    let context = e.pcurve_context();
    let mut edges: [Option<Ref>; 4] = [None; 4];
    let mut pcurves: [Option<Ref>; 4] = [None; 4];
    for side in (0..4).filter(|side| boundary.has_edge(*side)) {
        let curve = geometry::curve(e, &bound.sides[side])?;
        let seam = boundary.is_seam(side);
        let mut used = Vec::with_capacity(2);
        for at in std::iter::once(side).chain(seam.then_some(side + 2)) {
            let (origin, direction) = traces[at];
            let trace = LinePcurve::try_new(origin, direction).ok()?;
            let trace = geometry::pcurve(e, &PcurveGeometry::Line(trace))?;
            let pcurve = e.pcurve(surface, trace, context);
            pcurves[at] = Some(pcurve);
            used.push(pcurve);
        }
        let kind = if seam { "SEAM_CURVE" } else { "SURFACE_CURVE" };
        let carrier = e.emit_entity(kind, |out| {
            out.push_str("'',");
            push_ref(out, curve);
            out.push(',');
            push_refs(out, &used);
            out.push_str(",.CURVE_3D.");
        });
        let [start, end] = SIDE_CORNERS[side].map(|corner| vertices[corner]);
        edges[side] = Some(e.edge_curve(start, end, carrier));
    }
    let mut uses = Vec::with_capacity(4);
    for used in boundary.uses() {
        let (edge, pcurve) = (edges[used.edge]?, pcurves[used.side]?);
        let seam = boundary.is_seam(used.side);
        let kind = if seam { "SEAM_EDGE" } else { "ORIENTED_EDGE" };
        uses.push(e.emit_entity(kind, |out| {
            out.push_str("'',*,*,");
            push_ref(out, edge);
            out.push_str(if used.forward { ",.T." } else { ",.F." });
            if seam {
                out.push(',');
                push_ref(out, pcurve);
            }
        }));
    }
    let edge_loop = e.edge_loop(&uses);
    Some(e.face_bound("FACE_OUTER_BOUND", edge_loop, flag))
}
