// SPDX-License-Identifier: Apache-2.0

use super::{ArenaPositions, Builder, Tables};
use crate::brep::{ShapePayload, ShapePayloadRecord, TextTShapes};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedSurfaceGeometry, Surface,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::transform::Transform;

#[test]
fn repeated_records_are_checked_only_against_the_current_payload() {
    let payload = ShapePayloadRecord {
        id: "fcstd:native:shape#synthetic".into(),
        property: "fcstd:native:property#synthetic".into(),
        entry: "fcstd:native:entry#synthetic".into(),
        payload: ShapePayload::Empty,
    };
    let mut records = vec![
        ("same", 1),
        ("old", 9),
        ("same", 1),
        ("same", 1),
        ("same", 2),
        ("same", 2),
    ];
    let mut losses = Vec::new();
    super::keep_first_from(&mut records, 2, |record| record.0, &payload, &mut losses);
    assert_eq!(
        records,
        vec![
            ("same", 1),
            ("old", 9),
            ("same", 1),
            ("same", 2),
            ("same", 2)
        ]
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::FreecadLossCode::TopologyRecordRepeated
            .note(String::new())
            .code
    );
    let mut first = vec![("same", 1), ("same", 1)];
    let mut first_losses = Vec::new();
    super::keep_first_from(
        &mut first,
        0,
        |record| record.0,
        &payload,
        &mut first_losses,
    );
    assert_eq!(first, vec![("same", 1)]);
    assert_eq!(first_losses.len(), 1);
}

#[test]
fn located_surfaces_copy_only_their_own_construction_and_reuse_placements() {
    let payload = ShapePayloadRecord {
        id: "fcstd:native:shape#synthetic".into(),
        property: "fcstd:native:property#synthetic".into(),
        entry: "fcstd:native:entry#synthetic".into(),
        payload: ShapePayload::Empty,
    };
    let tshapes = TextTShapes::default();
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &[],
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &tshapes,
        triangulations: &[],
        roots: &[],
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut positions = ArenaPositions::default();
    let mut builder = Builder::new(
        &ctx,
        &payload,
        tables,
        cadmpeg_core::text::NonBlankString::new("synthetic").unwrap(),
        &mut positions,
    )
    .unwrap();
    let mut ir = CadIr::empty();
    let base = SurfaceId::mint(crate::native::model_id("surface", &payload.id, "1")).unwrap();
    let solved = SurfaceId::mint(crate::native::model_id("surface", &payload.id, "2")).unwrap();
    for id in [&base, &solved] {
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            source_object: None,
        });
    }
    ir.geometry
        .add_procedural_surface(
            &base,
            ProceduralSurface::new(
                ProceduralSurfaceId::mint("fcstd:model:surface#synthetic:construction").unwrap(),
                ProceduralSurfaceDefinition::Replica {
                    source: solved.clone(),
                    transform: Transform::identity(),
                },
                None,
            ),
        )
        .unwrap();
    let transform = Transform::affine([
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();

    assert_eq!(
        builder
            .located_surface(&mut ir, 1, 0, Transform::identity())
            .unwrap(),
        base
    );
    let located_solved = builder.located_surface(&mut ir, 2, 0, transform).unwrap();
    assert_eq!(ir.geometry.procedural_surfaces.len(), 1);
    let located = builder.located_surface(&mut ir, 1, 0, transform).unwrap();
    assert_eq!(ir.geometry.procedural_surfaces.len(), 2);
    assert_eq!(
        builder.located_surface(&mut ir, 1, 0, transform).unwrap(),
        located
    );
    assert_eq!(ir.geometry.surfaces.len(), 4);
    assert_eq!(ir.geometry.procedural_surfaces.len(), 2);
    let replica = &ir.geometry.procedural_surfaces[1];
    assert_eq!(
        ir.geometry.procedural_surface_owner(&replica.id),
        Some(&located)
    );
    assert!(
        matches!(replica.definition(), ProceduralSurfaceDefinition::Replica {
        source, transform: placement,
    } if source == &base && *placement == transform)
    );
    assert!(ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == located_solved)
        .unwrap()
        .geometry
        .procedural_construction()
        .is_none());
}

#[test]
fn a_located_curve_without_solved_geometry_is_a_replica_of_its_base() {
    let payload = ShapePayloadRecord {
        id: "fcstd:native:shape#synthetic".into(),
        property: "fcstd:native:property#synthetic".into(),
        entry: "fcstd:native:entry#synthetic".into(),
        payload: ShapePayload::Empty,
    };
    let tshapes = TextTShapes::default();
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &[],
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &tshapes,
        triangulations: &[],
        roots: &[],
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut positions = ArenaPositions::default();
    let mut builder = Builder::new(
        &ctx,
        &payload,
        tables,
        cadmpeg_core::text::NonBlankString::new("synthetic").unwrap(),
        &mut positions,
    )
    .unwrap();
    let mut ir = CadIr::empty();
    let base = CurveId::mint(crate::native::model_id("curve", &payload.id, "1")).unwrap();
    let construction = ProceduralCurveId::mint("fcstd:model:curve#synthetic:construction").unwrap();
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: base.clone(),
        geometry: CurveGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        },
        source_object: None,
    });
    ir.geometry
        .add_procedural_curves(vec![(
            base.clone(),
            ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::Replica {
                    source: base.clone(),
                    transform: Transform::identity(),
                },
            ),
        )])
        .unwrap()
        .unwrap();
    let transform = Transform::affine([
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap();

    let located = builder.located_curve(&mut ir, 1, transform).unwrap();
    assert_eq!(
        builder.located_curve(&mut ir, 1, transform).unwrap(),
        located
    );
    assert_eq!(ir.geometry.curves.len(), 2);
    assert_eq!(ir.geometry.procedural_curves.len(), 2);
    let replica = &ir.geometry.procedural_curves[1];
    assert_eq!(
        ir.geometry.curves[1].geometry.procedural_construction(),
        Some(&replica.id)
    );
    assert!(
        matches!(replica.definition(), ProceduralCurveDefinition::Replica {
        source, transform: placement,
    } if source == &base && *placement == transform)
    );
}
