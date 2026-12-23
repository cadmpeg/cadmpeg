// SPDX-License-Identifier: Apache-2.0
//! face evidence tests.

use super::{
    attach_free_vertices, native_support_circle_param_range, standard_native_support_endpoint_pair,
    AnnotationBuilder, CadIr, PcurveGeometry, Point, Point2, Point3, PointId,
    SolvedSurfaceGeometry, StandardEdgeSupport, Surface, SurfaceGeometry, SurfaceId, Vector3,
    Vertex, VertexId,
};
use crate::families::standard::decode::copy_standard_extrusion_definition;
use crate::families::standard::decode::standard_extrusion_support_id;

#[test]
fn standard_empty_vertex_population_creates_no_owner_or_annotations() {
    let mut ir = CadIr::empty();
    let before = ir.clone();
    let mut annotations = AnnotationBuilder::new();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        attach_free_vertices(&mut ir, &mut annotations, &mut admission)
    })
    .expect("attach free vertices");
    assert_eq!(ir, before);
    assert_eq!(annotations.build(), AnnotationBuilder::new().build());
}

#[test]
fn standard_surface_entity_limit_refuses_before_first_surface_append() {
    let bytes = crate::test_support::test_container::standard_catpart();
    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.clone())
    })
    .expect("scan the container");
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 1;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy)
        .expect("standard fixture fits the input-byte limit");
    let result = crate::families::standard::decode::try_decode_standard(
        &ctx,
        &scan,
        &mut crate::nurbs::LaneRefusals::new(),
    );
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) = result else {
        panic!("first standard surface must exceed the entity limit");
    };
    assert_eq!(
        limit.dimension,
        cadmpeg_core::decode::ResourceDimension::Entities
    );
    assert_eq!(limit.used, 1);
    assert_eq!(limit.operation, "admit CATIA family model entity");
}

#[test]
fn standard_free_vertex_owner_limit_refuses_before_shell_creation() {
    let mut ir = CadIr::empty();
    ir.geometry.vertices.push(Vertex {
        id: VertexId::mint("catia:test:vertex#v").expect("identity grammar"),
        point: PointId::mint("catia:test:point#p").expect("identity grammar"),
        tolerance: None,
    });
    let mut annotations = AnnotationBuilder::new();
    crate::test_support::with_entity_limit(0, |ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) =
            attach_free_vertices(&mut ir, &mut annotations, &mut admission)
        else {
            panic!("free-vertex owner must exceed the entity limit");
        };
        assert_eq!(
            limit.dimension,
            cadmpeg_core::decode::ResourceDimension::Entities
        );
        assert_eq!(limit.operation, "admit CATIA family model entity");
    });
    assert!(ir.geometry.bodies.is_empty());
    assert!(ir.geometry.regions.is_empty());
    assert!(ir.geometry.shells.is_empty());
}

#[test]
fn standard_unbound_vertices_receive_one_free_vertex_owner() {
    let mut ir = CadIr::empty();
    ir.geometry.vertices.push(Vertex {
        id: VertexId::mint("catia:test:vertex#v".to_string()).expect("identity grammar"),
        point: PointId::mint("catia:test:point#p".to_string()).expect("identity grammar"),
        tolerance: None,
    });
    let mut annotations = AnnotationBuilder::new();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        attach_free_vertices(&mut ir, &mut annotations, &mut admission)
    })
    .expect("attach free vertices");
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.regions.len(), 1);
    assert_eq!(ir.geometry.shells.len(), 1);
    assert_eq!(
        ir.geometry.shells[0]
            .free_vertices()
            .cloned()
            .collect::<Vec<_>>(),
        [VertexId::mint("catia:test:vertex#v".to_string()).expect("identity grammar")]
    );
}

/// A unit-radius cone about +Z whose cross-section radius overflows at
/// v = 1e308, with the pcurve that lifts onto its unit circle and the pcurve
/// that lifts to points without finite coordinates.
fn overflowing_cone_support(parameter_range: [f64; 2]) -> StandardEdgeSupport {
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            1.0,
            1.5,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let line = |origin_v: f64| {
        PcurveGeometry::Line(
            cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
                Point2::new(0.0, origin_v),
                Point2::new(1.0, 0.0),
            )
            .expect("valid LinePcurve fixture"),
        )
    };
    StandardEdgeSupport {
        surface_object_ids: [20, 21],
        carriers: [
            crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(cone.clone()),
            crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(cone),
        ],
        pcurves: [line(0.0), line(1.0e308)],
        parameter_range,
    }
}

#[test]
fn a_native_circle_range_reads_from_the_finite_support_when_its_partner_overflows() {
    let native = overflowing_cone_support([0.0, 1.5 * std::f64::consts::PI]);
    assert_eq!(
        native_support_circle_param_range(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &native,
            Point3::new(0.0, 0.0, 0.0),
            1.0,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            [Point3::new(1.0, 0.0, 0.0), Point3::new(0.0, -1.0, 0.0)],
        ),
        Ok(Some([0.0, 1.5 * std::f64::consts::PI]))
    );
}

#[test]
fn a_native_endpoint_pair_reads_from_the_finite_support_when_its_partner_overflows() {
    let native = overflowing_cone_support([1.0, 4.0]);
    let points = [1.0_f64, 4.0]
        .into_iter()
        .enumerate()
        .map(|(index, angle)| {
            Point::new(
                PointId::mint(format!("catia:test:point#overflow-{index}"))
                    .expect("identity grammar"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(angle.cos(), angle.sin(), 0.0))
                    .expect("a finite position is a point"),
                None,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        standard_native_support_endpoint_pair(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &native,
            &points,
            [0, 1]
        ),
        Ok(Some([0, 1]))
    );
}

#[test]
fn a_native_endpoint_pair_reads_from_the_finite_support_when_its_placed_partner_overflows() {
    let mut native = overflowing_cone_support([1.0, 4.0]);
    native.carriers = native.carriers.map(|carrier| match carrier {
        crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(
            SurfaceGeometry::Solved(cone),
        ) => crate::families::b5::transfer::ResolvedPcurveSurface::Geometry(
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
                cadmpeg_ir::geometry::PlacedSurface::try_new(
                    Box::new(cone),
                    cadmpeg_ir::transform::Transform::identity(),
                )
                .expect("valid PlacedSurface fixture"),
            )),
        ),
        carrier => carrier,
    });
    let points = [1.0_f64, 4.0]
        .into_iter()
        .enumerate()
        .map(|(index, angle)| {
            Point::new(
                PointId::mint(format!("catia:test:point#placed-overflow-{index}"))
                    .expect("identity grammar"),
                cadmpeg_ir::units::FinitePoint3::new(Point3::new(angle.cos(), angle.sin(), 0.0))
                    .expect("a finite position is a point"),
                None,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        standard_native_support_endpoint_pair(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &native,
            &points,
            [0, 1]
        ),
        Ok(Some([0, 1]))
    );
}

#[test]
fn extrusion_support_adds_one_surface_and_support_entry() {
    use std::collections::HashMap;
    let mut surfaces = Vec::new();
    let mut supports = HashMap::new();
    let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        standard_extrusion_support_id(
            &mut AnnotationBuilder::new(),
            &mut surfaces,
            &mut supports,
            7,
            geometry,
            &mut admission,
        )
    })
    .expect("compute the standard extrusion support ID");
    assert_eq!(surfaces.len(), 1);
    assert_eq!(supports.len(), 1);
}

#[test]
fn standard_face_attachment_mints_face_body_region_and_shell_ids() {
    let brep = crate::test_support::test_topology::standard_quad_topology_stream();
    let bindings = [(
        SurfaceId::mint("catia:test:surface#face").expect("identity grammar"),
        true,
        0,
    )];
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        crate::families::standard::decode::attach_standard_faces(
            ctx,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &bindings,
            &brep,
            &mut admission,
            &mut crate::face_family::FaceFamilies::default(),
        )
    })
    .expect("attach standard faces");
    assert_eq!(ir.geometry.faces[0].id.as_str(), "catia:standard:face#0");
    assert_eq!(ir.geometry.bodies[0].id.as_str(), "catia:standard:body#0");
    assert_eq!(
        ir.geometry.regions[0].id.as_str(),
        "catia:standard:region#0-0"
    );
    assert_eq!(
        ir.geometry.shells[0].id.as_str(),
        "catia:standard:shell#0-0"
    );
    assert_eq!(
        ir.geometry
            .stated_shell_faces(&ir.geometry.shells[0].id)
            .count(),
        1
    );
}

#[test]
fn standard_face_on_a_plane_with_no_loop_is_stated_partial_and_charged() {
    let brep = crate::test_support::test_topology::standard_quad_topology_stream();
    let surface_id = SurfaceId::mint("catia:test:surface#plane").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    });
    let bindings = [(surface_id, true, 0)];
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        crate::families::standard::decode::attach_standard_faces(
            ctx,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &bindings,
            &brep,
            &mut admission,
            &mut crate::face_family::FaceFamilies::default(),
        )
    })
    .expect("attach standard faces");
    assert_eq!(
        ir.geometry.faces[0].loops,
        cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops: Vec::new() }
    );
    let mut losses = Vec::new();
    crate::assemble::state_loopless_faces(&mut ir, &mut losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CatiaLossCode::TopologyFaceBoundaryUnstated.kind()
    );
    assert!(losses[0].message.contains("catia:standard:face#0"));
}

#[test]
fn loopless_face_on_an_absent_surface_is_not_charged() {
    let brep = crate::test_support::test_topology::standard_quad_topology_stream();
    let bindings = [(
        SurfaceId::mint("catia:test:surface#absent").expect("identity grammar"),
        true,
        0,
    )];
    let mut ir = CadIr::empty();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        crate::families::standard::decode::attach_standard_faces(
            ctx,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &bindings,
            &brep,
            &mut admission,
            &mut crate::face_family::FaceFamilies::default(),
        )
    })
    .expect("attach standard faces");
    let mut losses = Vec::new();
    crate::assemble::state_loopless_faces(&mut ir, &mut losses);
    assert!(losses.is_empty());
}

#[test]
fn face_partition_splits_components_into_separate_regions_and_shells() {
    let brep = crate::test_support::test_topology::standard_quad_topology_stream();
    let bindings = [(
        SurfaceId::mint("catia:test:surface#partition").expect("identity grammar"),
        true,
        0,
    )];
    let mut base_ir = CadIr::empty();
    let mut base_annotations = AnnotationBuilder::new();
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        crate::families::standard::decode::attach_standard_faces(
            ctx,
            &mut base_ir,
            &mut base_annotations,
            &bindings,
            &brep,
            &mut admission,
            &mut crate::face_family::FaceFamilies::default(),
        )
    })
    .expect("attach standard faces");
    let mut second = base_ir.geometry.faces[0].clone();
    second.id = cadmpeg_ir::ids::FaceId::mint("catia:standard:face#1").expect("identity grammar");
    crate::assemble::annotate(
        &mut base_annotations,
        &second.id,
        "MainDataStream+SurfacicReps",
        0,
        "surfacic_reps_face_sense",
        cadmpeg_ir::Exactness::ByteExact,
    )
    .expect("annotate the entity");
    base_ir.geometry.faces.push(second);
    let components = [vec![0], vec![1]];
    let result = crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        crate::families::standard::decode::partition_standard_face_components(
            &mut base_ir,
            &mut base_annotations,
            &components,
            &mut admission,
        )
    })
    .expect("partition standard face components");
    assert!(result);
    assert_eq!(base_ir.geometry.regions.len(), 2);
    assert_eq!(
        base_ir.geometry.regions[1].id.as_str(),
        "catia:standard:region#0-1"
    );
    assert_eq!(
        base_ir.geometry.shells[1].id.as_str(),
        "catia:standard:shell#0-1"
    );
    assert_eq!(
        base_ir
            .geometry
            .stated_shell_faces(&base_ir.geometry.shells[1].id)
            .next()
            .expect("shell face")
            .id
            .as_str(),
        "catia:standard:face#1"
    );
}

#[test]
fn extrusion_definition_copy_equals_the_source_definition() {
    let directrix =
        cadmpeg_ir::ids::CurveId::mint("catia:test:directrix#7").expect("identity grammar");
    let direction =
        cadmpeg_ir::units::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0))
            .expect("finite direction");
    let definition = cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::legacy(
        directrix, None, direction, None, None,
    );
    let copied = { copy_standard_extrusion_definition(&definition) };
    assert_eq!(
        copied,
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Extrusion(
            definition
        ),
    );
}
