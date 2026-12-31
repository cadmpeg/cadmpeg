// SPDX-License-Identifier: Apache-2.0
//! Exact bounds of closed surface domains.

pub(super) mod spindle;

use std::f64::consts::TAU;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::sides::NaturalBoundary;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::{Face, LoopBoundary, Sense};

use super::natural_bound::{emit_natural_bound, NaturalBound, PatchSides};
use super::Builder;
use crate::geometry;
use crate::writer::{push_ref, Ref, StepEmit};

#[derive(Clone)]
pub(super) enum ClosedBound {
    Poles(Vec<Point3>),
    Seams(Box<NaturalBound>),
    Stated,
    Spindle(Box<spindle::Spindle>),
}

impl Builder<'_> {
    pub(super) fn whole_closed_bound(
        &self,
        face: &Face,
    ) -> Result<Option<ClosedBound>, ResourceLimit> {
        let Some(face_loops) = face.loops.boundary() else {
            return Ok(None);
        };
        let mut vertex_loops = false;
        let mut collapsed_rings = false;
        for id in face_loops {
            match self.loops.get(id.as_str()).copied() {
                Some(lp) if matches!(lp.boundary, LoopBoundary::Vertex { .. }) => {
                    vertex_loops = true;
                }
                Some(lp) if self.tables.collapsed_ring(lp).is_some() => collapsed_rings = true,
                _ => return Ok(None),
            }
        }
        let revolved = match self.tables.revolved_spheres.get(face.id.as_str()) {
            Some(Ok(sphere)) => Some(SolvedSurfaceGeometry::Sphere(sphere.sphere)),
            Some(Err(_)) | None => None,
        };
        let Some(surface) = revolved.as_ref().or_else(|| {
            self.surfaces
                .get(face.surface.as_str())
                .and_then(|s| s.geometry.solved())
        }) else {
            return Ok(None);
        };
        let forward = face.sense == Sense::Forward;
        let bound = match surface {
            SolvedSurfaceGeometry::Sphere(s) => ClosedBound::Poles(vec![s
                .center()
                .get()
                .translated(*s.frame().axis().as_raw(), s.radius().get())]),
            SolvedSurfaceGeometry::Torus(torus)
                if torus.major_radius().get() > torus.minor_radius().get().abs() =>
            {
                let center = torus.center().get();
                let axis = *torus.frame().axis().as_raw();
                let reference = *torus.frame().reference().as_raw();
                let meridian_normal = reference.cross(axis);
                let major = torus.major_radius().get();
                let minor = torus.minor_radius().get().abs();
                let Ok(latitude) = CircleCurve::try_new(center, axis, reference, major + minor)
                else {
                    return Ok(None);
                };
                let Ok(meridian) = CircleCurve::try_new(
                    center.translated(reference, major),
                    meridian_normal,
                    reference,
                    minor,
                ) else {
                    return Ok(None);
                };
                let latitude = SolvedCurveGeometry::Circle(latitude);
                let meridian = SolvedCurveGeometry::Circle(meridian);
                ClosedBound::Seams(Box::new(NaturalBound {
                    boundary: NaturalBoundary::new([false; 4], [true; 2], forward),
                    corners: [center.translated(reference, major + minor); 4],
                    sides: [latitude.clone(), meridian.clone(), latitude, meridian],
                    domain: [[0.0, TAU], [0.0, TAU]],
                }))
            }
            SolvedSurfaceGeometry::Torus(_) => return Ok(self.spindle_bound(face)),
            SolvedSurfaceGeometry::Nurbs(n) if !collapsed_rings => {
                let tolerance = self.ir.tolerances.linear.get();
                let pole_tolerance = if face_loops.is_empty() {
                    0.0
                } else {
                    tolerance
                };
                let Some(bound) = nurbs_bound(
                    EvaluationAdmission::Write(self.context),
                    n,
                    forward,
                    tolerance,
                    pole_tolerance,
                )?
                else {
                    return Ok(None);
                };
                bound
            }
            _ => return Ok(None),
        };
        if !face_loops.is_empty() && matches!(bound, ClosedBound::Poles(_)) {
            Ok(Some(ClosedBound::Stated))
        } else if face_loops.is_empty() || !vertex_loops {
            Ok(Some(bound))
        } else {
            Ok(None)
        }
    }
}

pub(super) fn emit_closed_bound(
    e: &mut impl StepEmit,
    bound: &ClosedBound,
    surface: Ref,
    flag: &str,
) -> Option<Vec<Ref>> {
    match bound {
        ClosedBound::Stated => Some(Vec::new()),
        ClosedBound::Spindle(_) => None,
        ClosedBound::Poles(poles) => Some(
            poles
                .iter()
                .map(|&point| {
                    let point = geometry::point(e, point);
                    let vertex = e.vertex_point(point);
                    let lp = e.emit_entity("VERTEX_LOOP", |out| {
                        out.push_str("'',");
                        push_ref(out, vertex);
                    });
                    e.face_bound("FACE_BOUND", lp, flag)
                })
                .collect(),
        ),
        ClosedBound::Seams(seams) => {
            emit_natural_bound(e, seams, surface, flag).map(|bound| vec![bound])
        }
    }
}

fn nurbs_bound(
    admission: EvaluationAdmission<'_, '_>,
    n: &NurbsSurface,
    forward: bool,
    seam_tolerance: f64,
    pole_tolerance: f64,
) -> Result<Option<ClosedBound>, ResourceLimit> {
    let Ok(sides) = PatchSides::of(admission, n, seam_tolerance)? else {
        return Ok(None);
    };
    let poles = |first: usize| {
        let pole = |side| sides.pole(side, pole_tolerance);
        let poles = [pole(first)?, pole(first + 2)?];
        Some(ClosedBound::Poles(poles.to_vec()))
    };
    Ok(match sides.same() {
        [true, true] => sides
            .bound(admission, n, forward != n.normal_reversed(), pole_tolerance)?
            .ok()
            .map(|bound| ClosedBound::Seams(Box::new(bound))),
        [false, true] => poles(0),
        [true, false] => poles(1),
        [false, false] => None,
    })
}
