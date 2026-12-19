// SPDX-License-Identifier: Apache-2.0
//! Exact bounds of closed surface domains.

pub(super) mod spindle;

use std::f64::consts::TAU;

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::decode::nurbs_surface_point;
use cadmpeg_ir::eval::{finite_or_refusal, nurbs_surface_isoline, IsolineDirection};
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::{Face, LoopBoundary, Sense};

use super::Builder;
use crate::geometry;
use crate::writer::{push_ref, push_refs, Ref, StepEmit};

#[derive(Clone)]
pub(super) enum ClosedBound {
    Poles(Vec<Point3>),
    Seams(Box<Seams>),
    Stated,
    Spindle(Box<spindle::Spindle>),
}

#[derive(Clone)]
pub(super) struct Seams {
    point: Point3,
    curves: [SolvedCurveGeometry; 2],
    domain: [[f64; 2]; 2],
    forward: bool,
}

impl Builder<'_> {
    pub(super) fn whole_closed_bound(
        &self,
        face: &Face,
    ) -> Result<Option<ClosedBound>, ResourceLimit> {
        let Some(face_loops) = face.loops.boundary() else {
            return Ok(None);
        };
        for id in face_loops {
            if !self
                .loops
                .get(id.as_str())
                .is_some_and(|lp| matches!(lp.boundary, LoopBoundary::Vertex { .. }))
            {
                return Ok(None);
            }
        }
        let Some(surface) = self
            .surfaces
            .get(face.surface.as_str())
            .and_then(|s| s.geometry.solved())
        else {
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
                ClosedBound::Seams(Box::new(Seams {
                    point: center.translated(reference, major + minor),
                    curves: [
                        SolvedCurveGeometry::Circle(latitude),
                        SolvedCurveGeometry::Circle(meridian),
                    ],
                    domain: [[0.0, TAU], [0.0, TAU]],
                    forward,
                }))
            }
            SolvedSurfaceGeometry::Torus(_) => return Ok(self.spindle_bound(face)),
            SolvedSurfaceGeometry::Nurbs(n) => {
                let tolerance = if face_loops.is_empty() {
                    0.0
                } else {
                    self.ir.tolerances.linear.get()
                };
                let Some(bound) = nurbs_bound(
                    EvaluationAdmission::Write(self.context),
                    n,
                    forward,
                    tolerance,
                )?
                else {
                    return Ok(None);
                };
                bound
            }
            _ => return Ok(None),
        };
        if face_loops.is_empty() {
            Ok(Some(bound))
        } else if matches!(bound, ClosedBound::Poles(_)) {
            Ok(Some(ClosedBound::Stated))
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
                    let vertex = e.emit_entity("VERTEX_POINT", |out| {
                        out.push_str("'',");
                        push_ref(out, point);
                    });
                    let lp = e.emit_entity("VERTEX_LOOP", |out| {
                        out.push_str("'',");
                        push_ref(out, vertex);
                    });
                    e.emit_entity("FACE_BOUND", |out| {
                        out.push_str("'',");
                        push_ref(out, lp);
                        out.push(',');
                        out.push_str(flag);
                    })
                })
                .collect(),
        ),
        ClosedBound::Seams(seams) => {
            emit_closed_seams(e, seams, surface, flag).map(|bound| vec![bound])
        }
    }
}

fn emit_closed_seams(
    e: &mut impl StepEmit,
    seams: &Seams,
    surface: Ref,
    flag: &str,
) -> Option<Ref> {
    let point = geometry::point(e, seams.point);
    let vertex = e.emit_entity("VERTEX_POINT", |out| {
        out.push_str("'',");
        push_ref(out, point);
    });
    let [[u0, u1], [v0, v1]] = seams.domain;
    let traces = [
        [
            (Point2::new(0.0, v0), Point2::new(1.0, 0.0)),
            (Point2::new(0.0, v1), Point2::new(1.0, 0.0)),
        ],
        [
            (Point2::new(u1, 0.0), Point2::new(0.0, 1.0)),
            (Point2::new(u0, 0.0), Point2::new(0.0, 1.0)),
        ],
    ];
    let context = e.pcurve_context();
    let mut edges = Vec::new();
    for (curve, traces) in seams.curves.iter().zip(traces) {
        let curve = geometry::curve(e, curve)?;
        let mut pcurves = Vec::new();
        for (origin, direction) in traces {
            let trace = LinePcurve::try_new(origin, direction).ok()?;
            let trace = geometry::pcurve(e, &PcurveGeometry::Line(trace))?;
            let representation = e.emit_entity("DEFINITIONAL_REPRESENTATION", |out| {
                out.push_str("'',(");
                push_ref(out, trace);
                out.push_str("),");
                push_ref(out, context);
            });
            pcurves.push(e.emit_entity("PCURVE", |out| {
                out.push_str("'',");
                push_ref(out, surface);
                out.push(',');
                push_ref(out, representation);
            }));
        }
        let seam = e.emit_entity("SEAM_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, curve);
            out.push(',');
            push_refs(out, &pcurves);
            out.push_str(",.CURVE_3D.");
        });
        let edge = e.emit_entity("EDGE_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, vertex);
            out.push(',');
            push_ref(out, vertex);
            out.push(',');
            push_ref(out, seam);
            out.push_str(",.T.");
        });
        edges.push((edge, pcurves));
    }
    let order = if seams.forward {
        [(0, 0, true), (1, 0, true), (0, 1, false), (1, 1, false)]
    } else {
        [(1, 1, true), (0, 1, true), (1, 0, false), (0, 0, false)]
    };
    let uses = order
        .into_iter()
        .map(|(edge, trace, forward)| {
            let sense = if forward { ".T." } else { ".F." };
            let edge_ref = edges[edge].0;
            let pcurve_ref = edges[edge].1[trace];
            e.emit_entity("SEAM_EDGE", |out| {
                out.push_str("'',*,*,");
                push_ref(out, edge_ref);
                out.push(',');
                out.push_str(sense);
                out.push(',');
                push_ref(out, pcurve_ref);
            })
        })
        .collect::<Vec<_>>();
    let lp = e.emit_entity("EDGE_LOOP", |out| {
        out.push_str("'',");
        push_refs(out, &uses);
    });
    Some(e.emit_entity("FACE_OUTER_BOUND", |out| {
        out.push_str("'',");
        push_ref(out, lp);
        out.push(',');
        out.push_str(flag);
    }))
}

fn domain(knots: &[f64], degree: u32, count: usize) -> Option<[f64; 2]> {
    let start = *knots.get(usize::try_from(degree).ok()?)?;
    let end = *knots.get(count)?;
    (start < end).then_some([start, end])
}

fn same_curve(a: &NurbsCurve, b: &NurbsCurve) -> bool {
    a.degree() == b.degree()
        && a.knots() == b.knots()
        && a.control_points() == b.control_points()
        && a.weights() == b.weights()
}

fn pole(curve: &NurbsCurve, tolerance: f64) -> Option<Point3> {
    let points = curve.control_points();
    let first = points.first()?.get();
    points
        .iter()
        .all(|p| p.get().distance(first) <= tolerance)
        .then_some(first)
}

fn nurbs_bound(
    admission: EvaluationAdmission<'_, '_>,
    n: &NurbsSurface,
    forward: bool,
    tolerance: f64,
) -> Result<Option<ClosedBound>, ResourceLimit> {
    let (Some([u0, u1]), Some([v0, v1])) = (
        domain(n.u_knots(), n.u_degree(), n.u_count()),
        domain(n.v_knots(), n.v_degree(), n.v_count()),
    ) else {
        return Ok(None);
    };
    let mut sides = Vec::new();
    for (direction, at) in [
        (IsolineDirection::ConstantV, v0),
        (IsolineDirection::ConstantU, u1),
        (IsolineDirection::ConstantV, v1),
        (IsolineDirection::ConstantU, u0),
    ] {
        let Some(curve) = nurbs_surface_isoline(admission, n, direction, at)? else {
            return Ok(None);
        };
        sides.push(curve);
    }
    let u_seam = n.u_periodic() || same_curve(&sides[1], &sides[3]);
    let v_seam = n.v_periodic() || same_curve(&sides[0], &sides[2]);
    if u_seam && v_seam {
        let Some(point) = finite_or_refusal(nurbs_surface_point(admission, n, u0, v0))? else {
            return Ok(None);
        };
        Ok(Some(ClosedBound::Seams(Box::new(Seams {
            point: point.get(),
            curves: [
                SolvedCurveGeometry::Nurbs(sides[0].clone()),
                SolvedCurveGeometry::Nurbs(sides[1].clone()),
            ],
            domain: [[u0, u1], [v0, v1]],
            forward: forward != n.normal_reversed(),
        }))))
    } else if u_seam {
        Ok(pole(&sides[0], tolerance)
            .zip(pole(&sides[2], tolerance))
            .map(|(a, b)| ClosedBound::Poles(vec![a, b])))
    } else if v_seam {
        Ok(pole(&sides[1], tolerance)
            .zip(pole(&sides[3], tolerance))
            .map(|(a, b)| ClosedBound::Poles(vec![a, b])))
    } else {
        Ok(None)
    }
}
