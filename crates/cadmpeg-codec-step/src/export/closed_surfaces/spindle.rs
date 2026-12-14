// SPDX-License-Identifier: Apache-2.0
//! Pole-bounded sheets of a spindle torus.

use std::f64::consts::TAU;

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::topology::{BodyKind, Face, LoopBoundary, Sense};

use super::{Builder, ClosedBound};
use crate::geometry;
use crate::writer::{push_ref, push_refs, Emitter, Ref, StepEmit};

#[derive(Clone)]
pub(in crate::export) struct Spindle {
    outer: bool,
    interval: [f64; 2],
    vertices: [String; 2],
    meridian: CircleCurve,
    forward: bool,
}

impl Builder<'_> {
    pub(in crate::export) fn spindle_bound(&self, face: &Face) -> Option<ClosedBound> {
        let SolvedSurfaceGeometry::Torus(torus) = self
            .surfaces
            .get(face.surface.as_str())?
            .geometry
            .solved()?
        else {
            return None;
        };
        let major = torus.major_radius().get();
        let minor = torus.minor_radius().get();
        let face_loops = face.loops.boundary()?;
        if minor <= major
            || face_loops.len() != 2
            || self
                .faces
                .values()
                .filter(|other| other.surface == face.surface)
                .count()
                != 1
        {
            return None;
        }
        let shell = self.shells.get(face.shell.as_str())?;
        let region = self
            .ir
            .geometry
            .regions
            .iter()
            .find(|region| region.id == shell.region)?;
        let body = self.bodies.get(region.body.as_str())?;
        if self.children.stated_shell_faces(&shell.id).len() != 1
            || body.kind != BodyKind::Solid
            || self.children.complete_shells(region)?.first() != Some(&shell.id)
        {
            return None;
        }
        let outer = match self.procedural_surfaces.get(face.surface.as_str()) {
            Some(surface) => match surface.definition() {
                ProceduralSurfaceDefinition::DegenerateTorus { select_outer } => *select_outer,
                _ => return None,
            },
            None => face.sense == Sense::Forward,
        };
        let angle = (-major / minor).acos();
        let interval = if outer {
            [-angle, angle]
        } else {
            [angle, TAU - angle]
        };
        let center = torus.center().get();
        let axis = *torus.frame().axis().as_raw();
        let reference = *torus.frame().reference().as_raw();
        let height = ((minor - major) * (minor + major)).sqrt();
        if !height.is_finite() || height <= self.ir.tolerances.linear.get() {
            return None;
        }
        let mut vertices = Vec::new();
        for sign in if outer { [-1.0, 1.0] } else { [1.0, -1.0] } {
            let expected = center.translated(axis, sign * height);
            let vertex = face_loops.iter().find_map(|id| {
                let LoopBoundary::Vertex { vertex, .. } = &self.loops.get(id.as_str())?.boundary
                else {
                    return None;
                };
                let record = self.vertices.get(vertex.as_str())?;
                let point = self.points.get(record.point.as_str())?.position().get();
                (point.distance(expected) <= self.ir.tolerances.linear.get())
                    .then(|| vertex.to_string())
            })?;
            vertices.push(vertex);
        }
        let meridian = CircleCurve::try_new(
            center.translated(reference, major),
            reference.cross(axis),
            reference,
            minor,
        )
        .ok()?;
        Some(ClosedBound::Spindle(Box::new(Spindle {
            outer,
            interval,
            vertices: vertices.try_into().ok()?,
            meridian,
            forward: face.sense == Sense::Forward,
        })))
    }
}

pub(in crate::export) fn emit_spindle_bound_with<E: StepEmit>(
    e: &mut E,
    start: Ref,
    end: Ref,
    spindle: &Spindle,
    surface: Ref,
    flag: &str,
) -> Option<Vec<Ref>> {
    let curve = geometry::curve(e, &SolvedCurveGeometry::Circle(spindle.meridian))?;
    let context = e.pcurve_context();
    let [low, high] = spindle.interval;
    let mut pcurves = Vec::new();
    for u in [0.0, TAU] {
        let trace = LinePcurve::try_new(Point2::new(u, 0.0), Point2::new(0.0, 1.0)).ok()?;
        let trace = geometry::pcurve(e, &PcurveGeometry::Line(trace))?;
        let trace = e.emit_entity("TRIMMED_CURVE", |out| {
            out.push_str("'',");
            push_ref(out, trace);
            out.push_str(",(PARAMETER_VALUE(");
            Emitter::push_real(out, low);
            out.push_str(")),(PARAMETER_VALUE(");
            Emitter::push_real(out, high);
            out.push_str(")),.T.,.PARAMETER.");
        });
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
    let trimmed = e.emit_entity("TRIMMED_CURVE", |out| {
        out.push_str("'',");
        push_ref(out, curve);
        out.push_str(",(PARAMETER_VALUE(");
        Emitter::push_real(out, low);
        out.push_str(")),(PARAMETER_VALUE(");
        Emitter::push_real(out, high);
        out.push_str(")),.T.,.PARAMETER.");
    });
    let seam = e.emit_entity("SEAM_CURVE", |out| {
        out.push_str("'',");
        push_ref(out, trimmed);
        out.push(',');
        push_refs(out, &pcurves);
        out.push_str(",.CURVE_3D.");
    });
    let edge = e.emit_entity("EDGE_CURVE", |out| {
        out.push_str("'',");
        push_ref(out, start);
        out.push(',');
        push_ref(out, end);
        out.push(',');
        push_ref(out, seam);
        out.push_str(",.T.");
    });
    let order = if spindle.forward {
        [(1, true), (0, false)]
    } else {
        [(0, true), (1, false)]
    };
    let uses = order.map(|(trace, forward)| {
        let pcurve_ref = pcurves[trace];
        e.emit_entity("SEAM_EDGE", |out| {
            out.push_str("'',*,*,");
            push_ref(out, edge);
            out.push(',');
            out.push_str(if forward { ".T." } else { ".F." });
            out.push(',');
            push_ref(out, pcurve_ref);
        })
    });
    let lp = e.emit_entity("EDGE_LOOP", |out| {
        out.push_str("'',");
        push_refs(out, &uses);
    });
    Some(vec![e.emit_entity("FACE_OUTER_BOUND", |out| {
        out.push_str("'',");
        push_ref(out, lp);
        out.push(',');
        out.push_str(flag);
    })])
}

impl Spindle {
    pub(in crate::export) fn vertices(&self) -> &[String; 2] {
        &self.vertices
    }

    pub(in crate::export) fn outer(&self) -> bool {
        self.outer
    }
}
