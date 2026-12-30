// SPDX-License-Identifier: Apache-2.0
//! A face or an edge of a model on a construction with no solved cache.

use crate::model::id;
use cadmpeg_ir::geometry::analytic::{EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::curve_payloads::SpatialOffsetCurveConstruction;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, EdgeId, FaceId, ProceduralCurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteVector3;
use cadmpeg_ir::CadIr;

/// Puts the first face of `ir` on an extrusion of the first curve along +z,
/// with no parameter interval and no cache, and returns the face.
///
/// # Panics
///
/// Panics if `ir` has no curve, or its first face no surface.
#[track_caller]
pub fn extrude_first_face(ir: &mut CadIr) -> FaceId {
    let face = &ir.geometry.faces[0];
    let (face, surface) = (face.id.clone(), face.surface.clone());
    let directrix = ir.geometry.curves[0].id.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|row| row.id == surface)
        .expect("the surface of the face")
        .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    let direction = FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("a finite direction");
    ir.geometry
        .add_procedural_surface(
            &surface,
            ProceduralSurface::new(
                id(ProceduralSurfaceId::mint, "extrusion", "cacheless"),
                ProceduralSurfaceDefinition::Extrusion(ExtrusionSurfaceConstruction::legacy(
                    directrix, None, direction, None, None,
                )),
                None,
            ),
        )
        .expect("the extrusion attaches");
    face
}

/// Puts the first edge of `ir` on the intersection of the first two surfaces,
/// with no parameter-space curve and no cache, and returns the edge.
///
/// # Panics
///
/// Panics if `ir` has fewer than two surfaces, or its first edge no curve.
#[track_caller]
pub fn intersect_first_edge(ir: &mut CadIr) -> EdgeId {
    let edge = &ir.geometry.edges[0];
    let curve = edge.curve().expect("an edge with a curve").clone();
    let edge = edge.id.clone();
    let context = IntcurveSupportContext::without_discontinuities(
        [0, 1].map(|side| IntcurveSupportSide {
            surface: Some(ir.geometry.surfaces[side].id.clone()),
            ..IntcurveSupportSide::new()
        }),
        [0.0, 1.0],
    )
    .expect("two supports on a finite interval");
    ir.geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve)
        .expect("the curve of the edge")
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    ir.geometry
        .add_procedural_curve(
            &curve,
            ProceduralCurve::new(
                id(ProceduralCurveId::mint, "intersection", "cacheless"),
                ProceduralCurveDefinition::Intersection {
                    context,
                    asm: None,
                    cache: None,
                },
            ),
        )
        .expect("the intersection attaches");
    edge
}

/// Replaces the line of the first edge of `ir` by the offset of a parallel
/// line, which lies on it but has no solved form. Returns the curve of the
/// edge.
///
/// # Panics
///
/// Panics if the first edge of `ir` is on no line.
#[track_caller]
pub fn state_first_edge_as_an_offset(ir: &mut CadIr) -> CurveId {
    const DISTANCE: f64 = 0.25;
    let curve = ir.geometry.edges[0]
        .curve()
        .expect("an edge with a curve")
        .clone();
    let carrier = ir
        .geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve)
        .expect("the curve of the edge");
    let unknown = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    let CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) =
        std::mem::replace(&mut carrier.geometry, unknown)
    else {
        panic!("the first edge lies on a line");
    };
    let tangent = *line.direction().as_raw();
    let axis = if tangent.z.abs() < 0.5 {
        Vector3::new(0.0, 0.0, 1.0)
    } else {
        Vector3::new(1.0, 0.0, 0.0)
    };
    let side = axis.cross(tangent);
    let origin = line.origin().get();
    let beside = Point3::new(
        origin.x - DISTANCE * side.x,
        origin.y - DISTANCE * side.y,
        origin.z - DISTANCE * side.z,
    );
    let source = SolvedCurveGeometry::Line(LineCurve::try_new(beside, tangent).expect("a line"));
    attach_offset(ir, &curve, source, DISTANCE, axis);
    curve
}

/// Replaces the curve of the first edge of `ir` by the offset of an ellipse
/// about the origin in the xy plane, which has no solved form. The ends of the
/// edge stay where they are. Returns the curve of the edge.
///
/// # Panics
///
/// Panics if the first edge of `ir` has no curve.
#[track_caller]
pub fn state_first_edge_as_an_ellipse_offset(ir: &mut CadIr) -> CurveId {
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let curve = ir.geometry.edges[0]
        .curve()
        .expect("an edge with a curve")
        .clone();
    ir.geometry
        .curves
        .iter_mut()
        .find(|row| row.id == curve)
        .expect("the curve of the edge")
        .geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    let source = SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            axis,
            Vector3::new(1.0, 0.0, 0.0),
            6.0,
            2.0,
        )
        .expect("an ellipse"),
    );
    attach_offset(ir, &curve, source, 0.5, axis);
    curve
}

#[track_caller]
fn attach_offset(
    ir: &mut CadIr,
    curve: &CurveId,
    source: SolvedCurveGeometry,
    distance: f64,
    axis: Vector3,
) {
    let id_of_source = id(CurveId::mint, "curve", "offset-source");
    ir.geometry.curves.push(Curve::new(
        id_of_source.clone(),
        CurveGeometry::Solved(source),
    ));
    ir.geometry
        .add_procedural_curve(
            curve,
            ProceduralCurve::new(
                id(ProceduralCurveId::mint, "offset", "cacheless"),
                ProceduralCurveDefinition::SpatialOffset(
                    SpatialOffsetCurveConstruction::try_new(id_of_source, distance, axis, None)
                        .expect("an offset"),
                ),
            ),
        )
        .expect("the offset attaches");
}
