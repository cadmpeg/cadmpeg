// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_core::decode::test_support::service_decode_context;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction;
use cadmpeg_ir::geometry::{
    CompositeCurveSegment, CompositeCurveTransition, Curve, CurveGeometry, ProceduralSurface,
    SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::Vector3;
use cadmpeg_test_support::assembly::translation;

use super::placed_bodies;

#[test]
fn a_body_swept_along_a_composite_that_lists_itself_is_kept() {
    let mut ir = unit_cube().expect("the example builds");
    let directrix = CurveId::try_from("test:model:curve#looped").expect("identity grammar");
    let segment = CompositeCurveSegment {
        curve: directrix.clone(),
        same_sense: true,
        transition: CompositeCurveTransition::Continuous,
    };
    ir.geometry.curves.push(Curve::new(
        directrix.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Composite {
            segments: vec![segment].try_into().expect("one segment"),
            self_intersect: None,
        }),
    ));
    let construction =
        ProceduralSurfaceId::mint("test:model:procedural_surface#swept").expect("identity grammar");
    let surface = &mut ir.geometry.surfaces[0];
    surface.geometry = SurfaceGeometry::Procedural {
        construction: construction.clone(),
        cache: None,
    };
    let owner = surface.id.clone();
    let extrusion = ExtrusionSurfaceConstruction::try_new(
        directrix,
        None,
        Vector3::new(1.0, 0.0, 0.0),
        None,
        None,
    )
    .expect("an extrusion");
    ir.geometry
        .add_procedural_surface(
            &owner,
            ProceduralSurface::new(
                construction,
                ProceduralSurfaceDefinition::Extrusion(extrusion),
                None,
            ),
        )
        .expect("the construction defines the surface");
    let body = ir.geometry.bodies[0].id.clone();
    let moved = translation(5.0, 0.0, 0.0);

    let ctx = service_decode_context();
    let placed = placed_bodies(&ctx, &ir, "test", BTreeMap::from([(body.clone(), moved)]))
        .expect("the refusal is per body");

    assert_eq!(placed.kept.len(), 1);
    assert_eq!(placed.kept[0].0, body);
}
