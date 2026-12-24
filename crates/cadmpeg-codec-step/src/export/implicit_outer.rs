// SPDX-License-Identifier: Apache-2.0
//! The outer bound of a face whose curve-bounded surface leaves the outer
//! boundary implicit.
//!
//! A STEP face is the finite region to the left of each of its bounds, so the
//! natural boundary of the support must be written as a bound or the face
//! changes its domain.

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::topology::{Face, LoopBoundaryRole, Sense};

use super::face_emit::ModelTables;
use super::natural_bound::{NaturalBound, PatchSides};
use super::{Builder, FastMap};
use crate::geometry;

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
    /// The loop along the parameter rectangle of the support.
    Rectangle(Box<NaturalBound>),
    /// STEP has no bound for the natural boundary, for the stated reason.
    Unwritable(&'static str),
}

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
        let tolerance = self.ir.tolerances.linear.get();
        for face in &self.ir.geometry.faces {
            if !self
                .faces
                .get(face.id.as_str())
                .is_some_and(|&cur| std::ptr::eq(cur, face))
            {
                continue;
            }
            let id = face.id.as_str();
            if let Some(bound) = self.whole_closed_bound(face)? {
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
            let forks =
                self.context
                    .fork_each(workers, &rect_jobs, |fork_ctx, &(_, face, nurbs)| {
                        support_feet
                            .scope(|| {
                                cadmpeg_ir::eval::with_section_memo(|| {
                                    parameter_rectangle(fork_ctx, face, nurbs, tolerance)
                                })
                            })
                            .ok()
                    });
            for (&(id, _, _), forked) in rect_jobs.iter().zip(forks) {
                if !self.context.commit_fork(&forked) {
                    break;
                }
                committed += 1;
                if let Some(bound) = forked.value {
                    bounds.insert(id, bound);
                }
            }
        }
        if committed < rect_jobs.len() {
            support_feet.scope(|| {
                cadmpeg_ir::eval::with_section_memo(|| {
                    for &(id, face, nurbs) in &rect_jobs[committed..] {
                        if let Some(bound) =
                            parameter_rectangle(self.context, face, nurbs, tolerance)?
                        {
                            bounds.insert(id, bound);
                        }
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

/// The loop along the parameter rectangle of `nurbs`, wound so the face lies
/// on its left. `None` for a support that closes on itself, which has no
/// boundary: the loops of the face state all of it.
fn parameter_rectangle(
    context: &DecodeContext<'_>,
    face: &Face,
    nurbs: &NurbsSurface,
    tolerance: f64,
) -> Result<Option<OuterBound>, ResourceLimit> {
    let admission = EvaluationAdmission::Write(context);
    let sides = match PatchSides::of(admission, nurbs, tolerance)? {
        Ok(sides) => sides,
        Err(reason) => return Ok(Some(OuterBound::Unwritable(reason))),
    };
    let counterclockwise = matches!(face.sense, Sense::Forward) != nurbs.normal_reversed();
    Ok(
        match sides.bound(admission, nurbs, counterclockwise, tolerance)? {
            Ok(bound) if bound.boundary.is_closed() => None,
            Ok(bound) => Some(OuterBound::Rectangle(Box::new(bound))),
            Err(reason) => Some(OuterBound::Unwritable(reason)),
        },
    )
}

#[cfg(test)]
mod tests;
