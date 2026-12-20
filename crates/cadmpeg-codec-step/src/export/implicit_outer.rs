// SPDX-License-Identifier: Apache-2.0
//! The outer bound of a face whose curve-bounded surface leaves the outer
//! boundary implicit.
//!
//! A STEP face is the finite region to the left of each of its bounds, so the
//! natural boundary of the support must be written as a bound or the face
//! changes its domain.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::{
    finite_or_refusal, model_surface_point, nurbs_surface_isoline, IsolineDirection,
};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::{Face, LoopBoundary, LoopBoundaryRole, Sense};

use super::face_emit::ModelTables;
use super::{Builder, FastMap};
use crate::geometry;
use crate::writer::{push_ref, push_refs, Ref, StepEmit};

/// What a face's implicit outer boundary needs in STEP.
enum ImplicitOuter<'a> {
    /// The face's loops state its whole boundary.
    Stated,
    /// The natural boundary is the parameter rectangle of a NURBS support.
    Rectangle(&'a NurbsSurface),
    /// STEP has no bound for the natural boundary, for the stated reason.
    Unwritable(&'static str),
}

/// The STEP outer bound of a face whose outer boundary is implicit.
#[derive(Clone)]
pub(super) enum OuterBound {
    Closed(Box<super::closed_surfaces::ClosedBound>),
    /// The parameter rectangle of the support.
    Rectangle(Box<ParameterRectangle>),
    /// STEP has no bound for the natural boundary, for the stated reason.
    Unwritable(&'static str),
}

/// The four sides of a NURBS parameter rectangle, ready to emit.
#[derive(Clone)]
pub(super) struct ParameterRectangle {
    /// The corners at `(u0, v0)`, `(u1, v0)`, `(u1, v1)` and `(u0, v1)`.
    corners: [Point3; 4],
    /// `[[u0, u1], [v0, v1]]`.
    domain: [[f64; 2]; 2],
    /// The isolines at `v0`, `u1`, `v1` and `u0`, each on the free parameter.
    sides: [NurbsCurve; 4],
    /// Whether the loop runs counterclockwise in `(u, v)`.
    counterclockwise: bool,
}

/// Corners of each side, as indices into [`ParameterRectangle::corners`], in
/// the direction of the side's free parameter.
const SIDE_CORNERS: [[usize; 2]; 4] = [[0, 1], [1, 2], [3, 2], [0, 3]];

impl<'a> Builder<'a> {
    /// The outer bound of every face whose outer boundary is implicit.
    pub(super) fn implicit_outer_bounds_parallel(
        &self,
        workers: usize,
        support_feet: &std::sync::Arc<cadmpeg_ir::eval::nurbs_projection::SupportFeet>,
    ) -> Result<FastMap<&'a str, OuterBound>, ResourceLimit> {
        let mut bounds =
            FastMap::with_capacity_and_hasher(0, cadmpeg_ir::index::FastBuildHasher::default());
        let mut rect_jobs: Vec<(&'a str, &'a Face, &'a NurbsSurface)> = Vec::new();
        for face in &self.ir.geometry.faces {
            if !self
                .faces
                .get(face.id.as_str())
                .is_some_and(|&cur| std::ptr::eq(cur, face))
            {
                continue;
            }
            let id = face.id.as_str();
            let is_nurbs_vertex_only = face.loops.boundary().is_some_and(|loops| {
                loops.iter().all(|lid| {
                    self.loops
                        .get(lid.as_str())
                        .is_some_and(|lp| matches!(lp.boundary, LoopBoundary::Vertex { .. }))
                })
            }) && self
                .surfaces
                .get(face.surface.as_str())
                .and_then(|s| s.geometry.solved())
                .is_some_and(|sg| matches!(sg, SolvedSurfaceGeometry::Nurbs(_)));
            if is_nurbs_vertex_only {
                if let Some(bound) = self.whole_closed_bound(face)? {
                    bounds.insert(id, OuterBound::Closed(Box::new(bound)));
                    continue;
                }
            } else if let Some(bound) = self.whole_closed_bound(face)? {
                bounds.insert(id, OuterBound::Closed(Box::new(bound)));
                continue;
            }
            match implicit_outer(&self.tables, face) {
                ImplicitOuter::Stated => {}
                ImplicitOuter::Rectangle(nurbs) => rect_jobs.push((id, face, nurbs)),
                ImplicitOuter::Unwritable(reason) => {
                    bounds.insert(id, OuterBound::Unwritable(reason));
                }
            }
        }
        let mut committed = 0usize;
        if workers >= 2 && rect_jobs.len() >= 2 && self.context.resource_refusal().is_none() {
            let tables = &self.tables;
            let forks =
                self.context
                    .fork_each(workers, &rect_jobs, |fork_ctx, &(_, face, nurbs)| {
                        support_feet
                            .scope(|| {
                                cadmpeg_ir::eval::with_section_memo(|| {
                                    parameter_rectangle(tables, fork_ctx, face, nurbs)
                                })
                            })
                            .ok()
                    });
            for (&(id, _, _), forked) in rect_jobs.iter().zip(forks) {
                if !self.context.commit_fork(&forked) {
                    break;
                }
                committed += 1;
                let bound = match forked.value {
                    Ok(rectangle) => OuterBound::Rectangle(Box::new(rectangle)),
                    Err(reason) => OuterBound::Unwritable(reason),
                };
                bounds.insert(id, bound);
            }
        }
        if committed < rect_jobs.len() {
            let tables = &self.tables;
            support_feet.scope(|| {
                cadmpeg_ir::eval::with_section_memo(|| {
                    for &(id, face, nurbs) in &rect_jobs[committed..] {
                        let bound = match parameter_rectangle(tables, self.context, face, nurbs)? {
                            Ok(rectangle) => OuterBound::Rectangle(Box::new(rectangle)),
                            Err(reason) => OuterBound::Unwritable(reason),
                        };
                        bounds.insert(id, bound);
                    }
                    Ok(())
                })
            })?;
        }
        Ok(bounds)
    }
}

/// The implicit outer boundary of `face`, from the curve-bounded
/// construction of its surface.
fn implicit_outer<'a>(tables: &ModelTables<'a>, face: &Face) -> ImplicitOuter<'a> {
    let Some(procedural) = tables.procedural_surfaces.get(face.surface.as_str()) else {
        return ImplicitOuter::Stated;
    };
    let ProceduralSurfaceDefinition::CurveBounded {
        support,
        implicit_outer: true,
        ..
    } = procedural.definition()
    else {
        return ImplicitOuter::Stated;
    };
    if face
        .loops
        .stated()
        .any(|id| face.loop_role(id) == LoopBoundaryRole::Outer)
    {
        return ImplicitOuter::Stated;
    }
    let support = tables
        .surfaces
        .get(support.as_str())
        .and_then(|surface| surface.geometry.solved());
    let carrier = tables
        .surfaces
        .get(face.surface.as_str())
        .and_then(|surface| surface.geometry.solved());
    let Some(support) = support else {
        return ImplicitOuter::Unwritable("the support has no solved carrier");
    };
    match geometry::emitted_basis(support) {
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_) => ImplicitOuter::Unwritable("the support is unbounded"),
        SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_) => ImplicitOuter::Stated,
        SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.u_periodic() && nurbs.v_periodic() => {
            ImplicitOuter::Stated
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) if nurbs.u_periodic() || nurbs.v_periodic() => {
            ImplicitOuter::Unwritable("the support's natural boundary is two closed isolines")
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => match support {
            SolvedSurfaceGeometry::Nurbs(_) if carrier == Some(support) => {
                ImplicitOuter::Rectangle(nurbs)
            }
            SolvedSurfaceGeometry::Nurbs(_) => {
                ImplicitOuter::Unwritable("the face carrier is not the support")
            }
            _ => ImplicitOuter::Unwritable("the support is a placed NURBS surface"),
        },
        SolvedSurfaceGeometry::Polygonal(_)
        | SolvedSurfaceGeometry::Transformed(_)
        | SolvedSurfaceGeometry::Unknown { .. } => {
            ImplicitOuter::Unwritable("the support has no stated natural boundary")
        }
    }
}

/// The sides of the parameter rectangle of `nurbs`, wound so the face
/// lies on their left.
fn parameter_rectangle(
    tables: &ModelTables<'_>,
    context: &DecodeContext<'_>,
    face: &Face,
    nurbs: &NurbsSurface,
) -> Result<Result<ParameterRectangle, &'static str>, ResourceLimit> {
    let (Some(u), Some(v)) = (
        knot_domain(nurbs.u_knots(), nurbs.u_degree(), nurbs.u_count()),
        knot_domain(nurbs.v_knots(), nurbs.v_degree(), nurbs.v_count()),
    ) else {
        return Ok(Err("the support has no knot domain"));
    };
    let domain = [u, v];
    let [[u0, u1], [v0, v1]] = domain;
    let Some(surface) = tables.surfaces.get(face.surface.as_str()) else {
        return Ok(Err("the face carrier is missing"));
    };
    let mut corners = [Point3::new(0.0, 0.0, 0.0); 4];
    for (corner, (u, v)) in corners
        .iter_mut()
        .zip([(u0, v0), (u1, v0), (u1, v1), (u0, v1)])
    {
        let Some(point) = finite_or_refusal(model_surface_point(
            EvaluationAdmission::Write(context),
            &tables.model_index,
            &surface.geometry,
            u,
            v,
        ))?
        else {
            return Ok(Err("a parameter rectangle corner does not evaluate"));
        };
        *corner = point.get();
    }
    let tolerance = tables.ir.tolerances.linear.get();
    for (index, corner) in corners.iter().enumerate() {
        if corners[index + 1..]
            .iter()
            .any(|other| other.distance(*corner) <= tolerance)
        {
            return Ok(Err("two corners of the parameter rectangle coincide"));
        }
    }
    let mut sides = Vec::with_capacity(4);
    for (direction, at) in [
        (IsolineDirection::ConstantV, v0),
        (IsolineDirection::ConstantU, u1),
        (IsolineDirection::ConstantV, v1),
        (IsolineDirection::ConstantU, u0),
    ] {
        let Some(side) =
            nurbs_surface_isoline(EvaluationAdmission::Write(context), nurbs, direction, at)?
        else {
            return Ok(Err("a side of the parameter rectangle does not evaluate"));
        };
        sides.push(side);
    }
    let Ok(sides) = <[NurbsCurve; 4]>::try_from(sides) else {
        return Ok(Err("a side of the parameter rectangle does not evaluate"));
    };
    Ok(Ok(ParameterRectangle {
        corners,
        domain,
        sides,
        counterclockwise: matches!(face.sense, Sense::Forward) != nurbs.normal_reversed(),
    }))
}

/// Write the rectangle as a `FACE_OUTER_BOUND` on `surface`.
pub(super) fn emit_parameter_rectangle(
    e: &mut impl StepEmit,
    rectangle: &ParameterRectangle,
    surface: Ref,
    bound_flag: &str,
) -> Option<Ref> {
    let ParameterRectangle {
        corners,
        domain: [[u0, u1], [v0, v1]],
        sides,
        counterclockwise,
    } = rectangle;
    let vertices = corners.map(|corner| {
        let point = geometry::point(e, corner);
        e.emit_entity("VERTEX_POINT", |out| {
            out.push_str("'',");
            push_ref(out, point);
        })
    });
    let traces = [
        ([0.0, *v0], [1.0, 0.0]),
        ([*u1, 0.0], [0.0, 1.0]),
        ([0.0, *v1], [1.0, 0.0]),
        ([*u0, 0.0], [0.0, 1.0]),
    ];
    let context = e.pcurve_context();
    let mut edges = Vec::with_capacity(sides.len());
    for ((side, [start, end]), ([ou, ov], [du, dv])) in sides.iter().zip(SIDE_CORNERS).zip(traces) {
        let curve = geometry::curve(e, &SolvedCurveGeometry::Nurbs(side.clone()))?;
        let trace = LinePcurve::try_new(Point2::new(ou, ov), Point2::new(du, dv)).ok()?;
        let trace = geometry::pcurve(e, &PcurveGeometry::Line(trace))?;
        let representation = e.emit_entity("DEFINITIONAL_REPRESENTATION", |out| {
            out.push_str("'',(");
            push_ref(out, trace);
            out.push_str("),");
            push_ref(out, context);
        });
        let pcurve = e.emit_entity("PCURVE", |out| {
            out.push_str("'',");
            push_ref(out, surface);
            out.push(',');
            push_ref(out, representation);
        });
        let surface_curve = e.emit_entity("SURFACE_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, curve);
            out.push_str(",(");
            push_ref(out, pcurve);
            out.push_str("),.CURVE_3D.");
        });
        edges.push(e.emit_entity("EDGE_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, vertices[start]);
            out.push(',');
            push_ref(out, vertices[end]);
            out.push(',');
            push_ref(out, surface_curve);
            out.push_str(",.T.");
        }));
    }
    let order: [(usize, bool); 4] = if *counterclockwise {
        [(0, true), (1, true), (2, false), (3, false)]
    } else {
        [(3, true), (2, true), (1, false), (0, false)]
    };
    let oriented = order
        .into_iter()
        .map(|(side, forward)| {
            let flag = if forward { ".T." } else { ".F." };
            let edge_ref = edges[side];
            e.emit_entity("ORIENTED_EDGE", |out| {
                out.push_str("'',*,*,");
                push_ref(out, edge_ref);
                out.push(',');
                out.push_str(flag);
            })
        })
        .collect::<Vec<_>>();
    let edge_loop = e.emit_entity("EDGE_LOOP", |out| {
        out.push_str("'',");
        push_refs(out, &oriented);
    });
    Some(e.emit_entity("FACE_OUTER_BOUND", |out| {
        out.push_str("'',");
        push_ref(out, edge_loop);
        out.push(',');
        out.push_str(bound_flag);
    }))
}

/// The parameter interval `[knots[degree], knots[count]]` of a B-spline axis.
fn knot_domain(knots: &[f64], degree: u32, count: usize) -> Option<[f64; 2]> {
    let degree = usize::try_from(degree).ok()?;
    let start = *knots.get(degree)?;
    let end = *knots.get(count)?;
    (start < end).then_some([start, end])
}

#[cfg(test)]
mod tests;
