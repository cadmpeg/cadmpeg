// SPDX-License-Identifier: Apache-2.0
//! Sheets on a surface of revolution whose construction and solved form have
//! different parameters.

use std::f64::consts::PI;

use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::arc::RationalArc;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, RecordBounds, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, ProceduralSurfaceId, RegionId,
    ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Body, BodyKind, Coedge, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
    PcurveUse, Region, Sense, Shell,
};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::model::{id, push_edge, push_vertex};

/// The angles that bound the face, neither at a knot of the solved form.
const ANGLES: [f64; 2] = [PI / 8.0, 5.0 * PI / 8.0];
/// The parts of a parameter-space curve at which [`RevolvedSheet::boundary_gap`]
/// reads it.
const STEPS: u32 = 64;

/// A sheet of one face, a part of the half turn that a line sweeps about `+z`.
///
/// The construction states the length along the line in millimeters as `u` and
/// the angle in radians as `v`. The solved form is the exact rational surface, on
/// which `u` runs from 0 to 1 and `v` reaches the angles between its knots at
/// other values. Each parameter-space curve is a line in the parameters of the
/// construction, at the parameter of its edge.
#[derive(Debug, Clone, Copy)]
pub struct RevolvedSheet {
    /// The radius at the height 0.
    bottom: f64,
    /// The radius at the largest height. A line that ends on the axis makes a
    /// pole there.
    top: f64,
    height: f64,
}

impl RevolvedSheet {
    /// A part of a cylinder of radius 10 and height 30.
    pub const CYLINDER: Self = Self {
        bottom: 10.0,
        top: 10.0,
        height: 30.0,
    };
    /// A part of a cone of radius 6 and height 8, with its tip.
    pub const CONE: Self = Self {
        bottom: 6.0,
        top: 0.0,
        height: 8.0,
    };

    /// The length of the line that sweeps the sheet.
    fn length(self) -> f64 {
        (self.bottom - self.top).hypot(self.height)
    }

    /// The point at an angle and a length along the line.
    fn point(self, angle: f64, along: f64) -> Point3 {
        let part = along / self.length();
        let radius = (self.top - self.bottom).mul_add(part, self.bottom);
        Point3::new(
            radius * angle.cos(),
            radius * angle.sin(),
            self.height * part,
        )
    }

    /// The line at an angle, by its length.
    fn ruling(self, angle: f64) -> SolvedCurveGeometry {
        let length = self.length();
        let direction = self
            .point(angle, length)
            .vector_from(self.point(angle, 0.0))
            .scale(1.0 / length);
        SolvedCurveGeometry::Line(
            LineCurve::try_new(self.point(angle, 0.0), direction).expect("a ruling"),
        )
    }

    /// The model of the sheet.
    ///
    /// # Panics
    ///
    /// Does not panic: every constant is admitted.
    #[must_use]
    pub fn model(self) -> CadIr {
        let mut ir = CadIr::empty();
        let [near, far] = ANGLES;
        let length = self.length();
        let has_pole = self.top == 0.0;
        let tops = if has_pole {
            ["tip"; 2]
        } else {
            ["near-top", "far-top"]
        };
        push_vertex(&mut ir, "near-bottom", self.point(near, 0.0));
        push_vertex(&mut ir, "far-bottom", self.point(far, 0.0));
        push_vertex(&mut ir, tops[0], self.point(near, length));
        if !has_pole {
            push_vertex(&mut ir, tops[1], self.point(far, length));
        }
        for (key, angle, ends) in [
            ("near", near, ["near-bottom", tops[0]]),
            ("far", far, ["far-bottom", tops[1]]),
        ] {
            push_edge(&mut ir, key, self.ruling(angle), [0.0, length], ends);
        }
        push_edge(
            &mut ir,
            "bottom",
            circle(0.0, self.bottom),
            ANGLES,
            ["near-bottom", "far-bottom"],
        );
        if !has_pole {
            push_edge(&mut ir, "top", circle(self.height, self.top), ANGLES, tops);
        }
        self.push_surface(&mut ir);

        // The normal points to the axis, so this ring is counterclockwise in (u, v).
        let ruling = |angle: f64| ([0.0, angle], [1.0, 0.0], [0.0, length]);
        let turn = |along: f64| ([along, 0.0], [0.0, 1.0], ANGLES);
        let mut ring = Vec::new();
        for (key, sense, line) in [
            ("near", Sense::Forward, ruling(near)),
            ("top", Sense::Forward, turn(length)),
            ("far", Sense::Reversed, ruling(far)),
            ("bottom", Sense::Reversed, turn(0.0)),
        ] {
            let use_ = push_line(&mut ir, key, line);
            if key == "top" && has_pole {
                continue;
            }
            ring.push(id(CoedgeId::mint, "coedge", key));
            ir.geometry.coedges.push(Coedge {
                id: id(CoedgeId::mint, "coedge", key),
                owner_loop: id(LoopId::mint, "loop", "side"),
                edge: id(EdgeId::mint, "edge", key),
                radial_next: id(CoedgeId::mint, "coedge", key),
                sense,
                pcurves: vec![use_],
                use_curve: None,
            });
        }
        let pole = has_pole.then(|| AnchoredVertexUse {
            vertex: id(VertexId::mint, "vertex", tops[0]),
            after: id(CoedgeId::mint, "coedge", "near"),
            pcurves: vec![line_use("top", ANGLES)],
        });
        let boundary = LoopRing::new(ring, pole.into_iter().collect()).expect("a ring");
        push_side_face(&mut ir, boundary);
        ir.finalize();
        ir
    }

    /// Appends the surface with its construction and its solved form.
    fn push_surface(self, ir: &mut CadIr) {
        let length = self.length();
        let profile = NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![self.point(0.0, 0.0), self.point(0.0, length)],
            },
            false,
        )
        .expect("a profile");
        let axis = UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("a unit axis");
        let turn = RationalArc::circular([0.0, PI], [0.0, PI]).expect("a half turn");
        let origin = Point3::new(0.0, 0.0, 0.0);
        let solved =
            NurbsSurface::revolved(&profile, origin, axis, turn, false).expect("a half turn");
        ir.geometry.curves.push(Curve {
            parameter_range: None,
            id: id(CurveId::mint, "curve", "profile"),
            geometry: CurveGeometry::Solved(self.ruling(0.0)),
            source_object: None,
        });
        let construction = id(ProceduralSurfaceId::mint, "construction", "side");
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Revolution(
                RevolutionSurfaceConstruction::try_new(
                    id(CurveId::mint, "curve", "profile"),
                    (FinitePoint3::new(origin).expect("an origin"), axis),
                    [0.0, PI],
                    None,
                    Some([0.0, 1.0]),
                    false,
                    None,
                )
                .expect("a revolution"),
            ),
            Some(
                RecordBounds::try_new([Some(0.0), Some(length), None, None])
                    .expect("finite bounds"),
            ),
        ));
        ir.geometry.surfaces.push(Surface {
            id: id(SurfaceId::mint, "surface", "side"),
            geometry: SurfaceGeometry::Procedural {
                construction,
                cache: Some(SolvedSurfaceGeometry::Nurbs(solved)),
            },
            source_object: None,
        });
    }

    /// The largest distance of the parameter-space curves of `ir`, which states
    /// this sheet, from the edges of the sheet.
    ///
    /// # Panics
    ///
    /// Panics when the model has no coedge or a coedge has no parameter-space
    /// curve, or when a curve or a surface has no point at a stated parameter.
    #[must_use]
    #[track_caller]
    pub fn boundary_gap(self, ir: &CadIr) -> f64 {
        let model = &ir.geometry;
        assert!(!model.coedges.is_empty(), "the model has no coedge");
        let index = ModelIndex::build(ir);
        let on_edges = model.coedges.iter().flat_map(|coedge| {
            let edge = model
                .edges
                .iter()
                .find(|edge| edge.id == coedge.edge)
                .expect("an edge");
            assert!(!coedge.pcurves.is_empty(), "{} has no pcurve", coedge.id);
            let range = edge.param_range();
            coedge
                .pcurves
                .iter()
                .map(move |use_| (&coedge.owner_loop, use_, range))
        });
        let at_vertices = model.loops.iter().flat_map(|boundary| {
            boundary
                .vertex_pcurves()
                .map(move |use_| (&boundary.id, use_, None))
        });
        let mut gap = 0.0_f64;
        for (owner_loop, use_, edge_range) in on_edges.chain(at_vertices) {
            let owner = model
                .faces
                .iter()
                .find(|face| face.loops.stated().any(|id| id == owner_loop))
                .expect("a face");
            let pcurve = model
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == use_.pcurve)
                .expect("a pcurve");
            let [start, end] = use_
                .parameter_range
                .map(DirectedParameterRange::endpoints)
                .or_else(|| {
                    pcurve
                        .parameter_range()
                        .or(edge_range)
                        .map(FiniteVector::get)
                })
                .expect("a bounded curve");
            for step in 0..=STEPS {
                let part = f64::from(step) / f64::from(STEPS);
                let parameter = (end - start).mul_add(part, start);
                let uv = pcurve_uv(Standard, &pcurve.geometry, parameter)
                    .expect("a pcurve point")
                    .get();
                let point = model_surface_point_by_id(Standard, &index, &owner.surface, uv.u, uv.v)
                    .expect("a surface point");
                gap = gap.max(self.off_boundary(point.get()));
            }
        }
        gap
    }

    /// The distance of `point` from the edges of the sheet, measured at its own
    /// height and at its own angle.
    fn off_boundary(self, point: Point3) -> f64 {
        let length = self.length();
        let along = (point.z / self.height).clamp(0.0, 1.0) * length;
        let [near, far] = ANGLES;
        let angle = point.y.atan2(point.x).clamp(near, far);
        [(near, along), (far, along), (angle, 0.0), (angle, length)]
            .into_iter()
            .map(|(angle, along)| point.distance(self.point(angle, along)))
            .fold(f64::INFINITY, f64::min)
    }
}

/// The circle about the axis at a height.
fn circle(height: f64, radius: f64) -> SolvedCurveGeometry {
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, height),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    );
    SolvedCurveGeometry::Circle(circle.expect("a circle"))
}

/// The use of the parameter-space curve `key` over `range`.
fn line_use(key: &str, range: [f64; 2]) -> PcurveUse {
    PcurveUse {
        pcurve: id(PcurveId::mint, "pcurve", key),
        isoparametric: None,
        parameter_range: Some(DirectedParameterRange::new(range).expect("a range")),
    }
}

/// Appends the line `key` through `origin` along `direction` in the parameter
/// space, and returns its use over `range`.
fn push_line(
    ir: &mut CadIr,
    key: &str,
    (origin, direction, range): ([f64; 2], [f64; 2], [f64; 2]),
) -> PcurveUse {
    let [origin, direction] = [origin, direction].map(|[u, v]| Point2::new(u, v));
    ir.geometry.pcurves.push(Pcurve {
        id: id(PcurveId::mint, "pcurve", key),
        geometry: PcurveGeometry::Line(LinePcurve::try_new(origin, direction).expect("a line")),
        metadata: PcurveMetadata::general(None, FiniteVector::new(range), None),
    });
    line_use(key, range)
}

/// Appends the face with the boundary `ring`, and the sheet body that holds it.
fn push_side_face(ir: &mut CadIr, ring: LoopRing) {
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop", "side"),
        face: id(FaceId::mint, "face", "side"),
        boundary: LoopBoundary::Ring(ring),
    });
    ir.geometry.faces.push(Face {
        id: id(FaceId::mint, "face", "side"),
        shell: id(ShellId::mint, "shell", "side"),
        surface: id(SurfaceId::mint, "surface", "side"),
        sense: Sense::Forward,
        loops: FaceLoops::classified(id(LoopId::mint, "loop", "side"), Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell", "side"),
        id(RegionId::mint, "region", "side"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region", "side"),
        id(BodyId::mint, "body", "side"),
        vec![id(ShellId::mint, "shell", "side")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "body", "side"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
}
