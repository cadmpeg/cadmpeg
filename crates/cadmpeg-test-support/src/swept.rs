// SPDX-License-Identifier: Apache-2.0
//! A sheet on a surface of revolution whose construction and solved form have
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
    ShellId, SurfaceId,
};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse, Region,
    Sense, Shell,
};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::model::{id, push_edge, push_vertex};

const RADIUS: f64 = 10.0;
const HEIGHT: f64 = 30.0;
/// The angles that bound the face, neither at a knot of the solved form.
const ANGLES: [f64; 2] = [PI / 8.0, 5.0 * PI / 8.0];
/// The parts of a parameter-space curve at which [`boundary_gap`] reads it.
const STEPS: u32 = 16;

/// A sheet of one face, a part of the half cylinder of radius 10 that the line
/// from `(10, 0, 0)` to `(10, 0, 30)` sweeps about `+z`.
///
/// The construction states the height in millimeters as `u` and the angle in
/// radians as `v`. The solved form is the exact rational surface, on which `u`
/// runs from 0 to 1 and `v` reaches the angles between its knots at other
/// values. Each parameter-space curve is a line in the parameters of the
/// construction, at the parameter of its edge.
///
/// # Panics
///
/// Does not panic: every constant is admitted.
#[must_use]
pub fn revolved_sheet() -> CadIr {
    let mut ir = CadIr::empty();
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let ruling = |angle: f64| {
        SolvedCurveGeometry::Line(LineCurve::try_new(on_sheet(angle, 0.0), axis).expect("a ruling"))
    };
    let [near, far] = ANGLES;
    for (key, angle, height) in [
        ("near-bottom", near, 0.0),
        ("near-top", near, HEIGHT),
        ("far-bottom", far, 0.0),
        ("far-top", far, HEIGHT),
    ] {
        push_vertex(&mut ir, key, on_sheet(angle, height));
    }
    for (key, angle, ends) in [
        ("near", near, ["near-bottom", "near-top"]),
        ("far", far, ["far-bottom", "far-top"]),
    ] {
        push_edge(&mut ir, key, ruling(angle), [0.0, HEIGHT], ends);
    }
    for (key, height, ends) in [
        ("bottom", 0.0, ["near-bottom", "far-bottom"]),
        ("top", HEIGHT, ["near-top", "far-top"]),
    ] {
        let circle = CircleCurve::try_new(
            Point3::new(0.0, 0.0, height),
            axis,
            Vector3::new(1.0, 0.0, 0.0),
            RADIUS,
        )
        .expect("a circle");
        push_edge(
            &mut ir,
            key,
            SolvedCurveGeometry::Circle(circle),
            ANGLES,
            ends,
        );
    }

    let profile = NurbsCurve::new(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        NurbsPoles3::Polynomial {
            points: vec![on_sheet(0.0, 0.0), on_sheet(0.0, HEIGHT)],
        },
        false,
    )
    .expect("a profile");
    let unit_axis = UnitVector3::new(axis).expect("a unit axis");
    let turn = RationalArc::circular([0.0, PI], [0.0, PI]).expect("a half turn");
    let origin = Point3::new(0.0, 0.0, 0.0);
    let solved =
        NurbsSurface::revolved(&profile, origin, unit_axis, turn, false).expect("a half cylinder");
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id(CurveId::mint, "curve", "profile"),
        geometry: CurveGeometry::Solved(ruling(0.0)),
        source_object: None,
    });
    let construction = id(ProceduralSurfaceId::mint, "construction", "side");
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                id(CurveId::mint, "curve", "profile"),
                (FinitePoint3::new(origin).expect("an origin"), unit_axis),
                [0.0, PI],
                None,
                Some([0.0, 1.0]),
                false,
                None,
            )
            .expect("a revolution"),
        ),
        Some(RecordBounds::try_new([Some(0.0), Some(HEIGHT), None, None]).expect("finite bounds")),
    ));
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface", "side"),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: Some(SolvedSurfaceGeometry::Nurbs(solved)),
        },
        source_object: None,
    });

    // The normal points to the axis, so this ring is counterclockwise in (u, v).
    let ring = [
        (
            "near",
            Sense::Forward,
            [0.0, near],
            [1.0, 0.0],
            [0.0, HEIGHT],
        ),
        ("top", Sense::Forward, [HEIGHT, 0.0], [0.0, 1.0], ANGLES),
        (
            "far",
            Sense::Reversed,
            [0.0, far],
            [1.0, 0.0],
            [0.0, HEIGHT],
        ),
        ("bottom", Sense::Reversed, [0.0, 0.0], [0.0, 1.0], ANGLES),
    ];
    for (key, sense, origin, direction, range) in ring {
        let line = LinePcurve::try_new(
            Point2::new(origin[0], origin[1]),
            Point2::new(direction[0], direction[1]),
        )
        .expect("a line");
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, "pcurve", key),
            geometry: PcurveGeometry::Line(line),
            metadata: PcurveMetadata::general(None, FiniteVector::new(range), None),
        });
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, "coedge", key),
            owner_loop: id(LoopId::mint, "loop", "side"),
            edge: id(EdgeId::mint, "edge", key),
            radial_next: id(CoedgeId::mint, "coedge", key),
            sense,
            pcurves: vec![PcurveUse {
                pcurve: id(PcurveId::mint, "pcurve", key),
                isoparametric: None,
                parameter_range: Some(DirectedParameterRange::new(range).expect("a range")),
            }],
            use_curve: None,
        });
    }
    let coedges = ring.map(|(key, ..)| id(CoedgeId::mint, "coedge", key));
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop", "side"),
        face: id(FaceId::mint, "face", "side"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(coedges.to_vec(), Vec::new()).expect("a non-empty ring"),
        ),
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
    ir.finalize();
    ir
}

/// The largest distance between the boundary of [`revolved_sheet`] and the
/// parameter-space curves of `ir`, which states the same sheet: at the ends the
/// distance from the vertices of the edge, and between them from the closest
/// edge.
///
/// # Panics
///
/// Panics when the model does not have the four edges of the sheet, each with
/// one parameter-space curve, or when a curve or a surface has no point at a
/// stated parameter.
#[must_use]
#[track_caller]
pub fn boundary_gap(ir: &CadIr) -> f64 {
    let model = &ir.geometry;
    assert_eq!(model.coedges.len(), 4);
    let index = ModelIndex::build(ir);
    let gaps = model.coedges.iter().map(|coedge| {
        let owner = model
            .faces
            .iter()
            .find(|face| face.loops.stated().any(|id| *id == coedge.owner_loop))
            .expect("a face");
        let edge = model
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .expect("an edge");
        let [use_] = coedge.pcurves.as_slice() else {
            panic!("coedge {} has {} pcurves", coedge.id, coedge.pcurves.len());
        };
        let pcurve = model
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == use_.pcurve)
            .expect("a pcurve");
        let [start, end] = use_
            .parameter_range
            .map(DirectedParameterRange::endpoints)
            .or_else(|| pcurve.parameter_range().map(FiniteVector::get))
            .or_else(|| edge.param_range().map(FiniteVector::get))
            .expect("a bounded curve");
        let image = |part: f64| {
            let parameter = (end - start).mul_add(part, start);
            let uv = pcurve_uv(Standard, &pcurve.geometry, parameter)
                .expect("a pcurve point")
                .get();
            model_surface_point_by_id(Standard, &index, &owner.surface, uv.u, uv.v)
                .expect("a surface point")
                .get()
        };
        let [first, last] = [edge.start(), edge.end()].map(|vertex| {
            let vertex = vertex.expect("a bounded edge");
            let (position, _) = index
                .vertex_position(vertex.as_str())
                .expect("a vertex position");
            *position
        });
        let from_vertices =
            |[first, last]: [Point3; 2]| image(0.0).distance(first).max(image(1.0).distance(last));
        (0..=STEPS)
            .map(|step| off_boundary(image(f64::from(step) / f64::from(STEPS))))
            .fold(
                from_vertices([first, last]).min(from_vertices([last, first])),
                f64::max,
            )
    });
    gaps.fold(0.0, f64::max)
}

/// The distance of `point` from the closest edge of [`revolved_sheet`].
fn off_boundary(point: Point3) -> f64 {
    let height = point.z.clamp(0.0, HEIGHT);
    let [near, far] = ANGLES;
    let angle = point.y.atan2(point.x).clamp(near, far);
    [(near, height), (far, height), (angle, 0.0), (angle, HEIGHT)]
        .into_iter()
        .map(|(angle, height)| point.distance(on_sheet(angle, height)))
        .fold(f64::INFINITY, f64::min)
}

/// The point of [`revolved_sheet`] at an angle and a height.
fn on_sheet(angle: f64, height: f64) -> Point3 {
    Point3::new(RADIUS * angle.cos(), RADIUS * angle.sin(), height)
}
