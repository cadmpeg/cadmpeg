// SPDX-License-Identifier: Apache-2.0
//! A face or an edge of a model on a construction with no solved cache.

use crate::model::id;
use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{EdgeId, FaceId, ProceduralCurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::Vector3;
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
