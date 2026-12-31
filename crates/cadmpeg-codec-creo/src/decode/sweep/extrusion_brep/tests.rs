// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::ids::mint;

mod face_senses;

use super::sketch_profiles_cover_generated_extrusion_sides;
use crate::decode::section::test_support::{carriers, entity, forward, section};
use crate::decode::section::{Section, SectionGeometry};
use crate::test_support::blank_definition;
use crate::test_support::feature_entity_table;
use crate::test_support::surface_row;
use crate::test_support::table_entry;
use crate::test_support::{model_surface, plane_geometry};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::AnnotationBuilder;

fn admitted_extrusion_fixture() -> (crate::container::ContainerScan<'static>, CadIr, Section) {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(crate::feature::rows::FeatureRow {
        feature_id: 7,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("feature row body"),
        body_offset: 1,
        offset: 0,
    });
    scan.features.definitions.push(definition());
    scan.features.section_transforms.push(
        crate::placement::FeatureSectionTransform::new(
            7,
            Some(7),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            0,
        )
        .expect("section frame"),
    );
    scan.features
        .operations
        .push(crate::feature::operations::FeatureOperation {
            feature_id: 7,
            kind: crate::feature::operations::OperationKind::Extrude,
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::Resolved(
                crate::feature::operations::FeatureRecipe::ProtrudeExtrude,
            ),
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        });
    scan.features.entity_tables.push(
        feature_entity_table(
            7,
            29,
            vec![
                table_entry(31, 204, None),
                table_entry(32, 203, None),
                table_entry(33, 200, Some(11)),
                table_entry(34, 200, Some(12)),
                table_entry(35, 200, Some(13)),
                table_entry(36, 200, Some(14)),
            ],
        )
        .with_surface_ids([31, 32, 33, 34, 35, 36]),
    );
    let row = |id| crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 7,
        reversed: id == 31,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture index fits usize"),
    };
    scan.surfaces.rows.extend((31..=36).map(row));
    let plane = |id, z| {
        model_surface(
            id,
            plane_geometry([0.0, 0.0, z], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        )
    };
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([plane(31, 0.0), plane(32, 2.0)]);
    let sketch_id = mint::<SketchId>("creo:model:sketch#7");
    let mut entities = Vec::new();
    let mut uses = Vec::new();
    for (index, (start, end)) in [
        ([0.0, 0.0], [1.0, 0.0]),
        ([1.0, 0.0], [1.0, 1.0]),
        ([1.0, 1.0], [0.0, 1.0]),
        ([0.0, 1.0], [0.0, 0.0]),
    ]
    .into_iter()
    .enumerate()
    {
        let id = SketchEntityId::mint(format!("creo:featdefs:sketch_entity#7:{}", index + 11))
            .expect("sketch entity identity");
        entities.push(entity(
            &id,
            SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                .expect("line"),
        ));
        uses.push(forward(&id));
    }
    (scan, ir, section(&sketch_id, entities, vec![uses]))
}

#[test]
fn closed_extrusion_reaches_brep_admission() {
    let (scan, mut ir, section) = admitted_extrusion_fixture();
    let mut carriers = carriers(section.clone());
    assert!(super::feature_allows_additive_linear_extrusion(&scan, 7));
    assert!(super::feature_is_first_material_operation(&scan, 7));
    let definition = &scan.features.definitions[0];
    let transform = &scan.features.section_transforms[0];
    let counts = crate::decode::sketch_ids::definition_id_counts(&scan);
    let sketch_id = crate::decode::sketch_ids::model_sketch_id_with_counts(&counts, definition)
        .expect("sketch ID admitted");
    crate::decode::with_service_context(|ctx| {
        assert!(super::resolved_feature_extrusion_span(
            &scan, &ir, &carriers, definition, transform
        )
        .expect("compute the resolved feature extrusion span")
        .is_some());
        assert!(super::sketch_profiles_cover_generated_extrusion_sides(
            &scan, 7, &section
        ));
        let profiles = super::resolved_sketch_profiles(ctx, &carriers, &sketch_id, 1)
            .expect("resolve the sketch profiles")
            .expect("profile geometry");
        assert!(super::ordered_extrusion_profiles(
            ctx,
            profiles,
            &mut crate::lane_refusal::LaneRefusals::new()
        )
        .expect("order the extrusion profiles")
        .is_some());
    });
    let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
    let count = crate::decode::with_service_context(|ctx| {
        super::transfer_resolved_extrusion_breps(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut diagnostics,
            &mut carriers,
        )
    })
    .expect("admitted transfer");
    assert_eq!(count, 1);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert!(diagnostics.rejected_extrusion_bodies.is_empty());
}

/// The body of a section of two saved circles, each with its center on the
/// first axis and its radius, and the reasons for refused bodies.
fn extruded_circles(circles: [(f64, f64); 2]) -> (CadIr, Vec<String>) {
    let (mut scan, mut ir, _) = admitted_extrusion_fixture();
    scan.features.entity_tables[0] = feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 203, None),
            table_entry(33, 200, Some(11)),
            table_entry(34, 200, Some(12)),
        ],
    )
    .with_surface_ids([31, 32, 33, 34]);
    scan.surfaces.rows.truncate(4);
    for row in &mut scan.surfaces.rows[2..] {
        row.kind = crate::surface::SurfaceKind::Cylinder;
    }
    let sketch_id = mint::<SketchId>("creo:model:sketch#7");
    let circle = |(center, radius)| {
        SectionGeometry::circle(
            Point2::new(center, 2.0),
            cadmpeg_ir::scalar::Length::new(radius).expect("radius"),
        )
        .expect("circle")
    };
    let geometries = [(11, circle(circles[0])), (12, circle(circles[1]))];
    let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
    let count = crate::decode::with_service_context(|ctx| {
        let chains = crate::decode::sketch::geometry::saved_profile_chains(&sketch_id, &geometries);
        assert_eq!(chains.len(), 2);
        let entities = geometries
            .iter()
            .zip(&chains)
            .map(|((_, geometry), chain)| entity(&chain[0].entity, geometry.clone()))
            .collect();
        super::transfer_resolved_extrusion_breps(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut diagnostics,
            &mut carriers(section(&sketch_id, entities, chains)),
        )
    })
    .expect("admitted transfer");
    assert_eq!(count, ir.geometry.bodies.len());
    let reasons = diagnostics.rejected_extrusion_bodies.into_iter();
    (ir, reasons.map(|(_, reason)| reason).collect())
}

#[test]
fn concentric_saved_circles_extrude_as_a_ring() {
    let (ir, reasons) = extruded_circles([(1.0, 1.0), (1.0, 3.0)]);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(reasons, [""; 0]);
    let mut loops = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.loops.stated().count())
        .collect::<Vec<_>>();
    loops.sort_unstable();
    assert_eq!(loops.len(), 4);
    assert_eq!(loops[2..], [2, 2]);
}

#[test]
fn a_profile_set_without_one_outer_profile_names_the_refused_body() {
    for (circles, reason) in [
        ([(0.0, 2.0), (2.0, 2.0)], "meet away from a shared end"),
        ([(0.0, 1.0), (9.0, 1.0)], "no one profile contains"),
    ] {
        let (ir, reasons) = extruded_circles(circles);
        assert!(ir.geometry.bodies.is_empty());
        assert_eq!(reasons.len(), 1);
        assert!(reasons[0].contains(reason), "{}", reasons[0]);
    }
}

#[test]
fn an_extrusion_without_a_closed_section_or_an_extent_names_the_refused_body() {
    let refused = |scan: &crate::container::ContainerScan<'_>, mut ir: CadIr, section| {
        let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
        let count = crate::decode::with_service_context(|ctx| {
            super::transfer_resolved_extrusion_breps(
                ctx,
                scan,
                &mut ir,
                &mut AnnotationBuilder::new(),
                &mut diagnostics,
                &mut carriers(section),
            )
        })
        .expect("admitted transfer");
        assert_eq!(count, 0);
        let mut reasons = diagnostics.rejected_extrusion_bodies.into_iter();
        let (body, reason) = reasons.next().expect("a refused body");
        assert!(body.as_str().contains('7') && reasons.next().is_none());
        reason
    };
    let (scan, ir, mut section) = admitted_extrusion_fixture();
    section.curves[1].stored.geometry =
        SectionGeometry::line(Point2::new(1.0, 0.0), Point2::new(1.0, 0.5)).expect("line");
    assert!(refused(&scan, ir, section).contains("closed chain"));

    let (scan, _, section) = admitted_extrusion_fixture();
    assert!(refused(&scan, CadIr::empty(), section).contains("extent"));

    let (mut scan, ir, section) = admitted_extrusion_fixture();
    scan.features.entity_tables[0].entries.pop();
    assert!(refused(&scan, ir, section).contains("generated side surfaces"));

    let (scan, ir, mut section) = admitted_extrusion_fixture();
    section.curves[1].stored.geometry = SectionGeometry::Nurbs {
        curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(1.0, 0.0),
                Point2::new(f64::MAX, f64::MAX),
                Point2::new(1.0, 1.0),
            ],
            None,
            false,
        )
        .expect("spline"),
    };
    assert!(!refused(&scan, ir, section).is_empty());
}

#[test]
fn dropped_open_inner_outline_with_generated_side_refuses_extrusion_body() {
    let (mut scan, mut ir, mut section) = admitted_extrusion_fixture();
    let inner_id = SketchEntityId::mint("creo:featdefs:sketch_entity#7:21".to_string())
        .expect("sketch entity identity");
    // Open inner segment lives in `section.curves` (not `section.profiles`),
    // as when `resolved_segment_profile_chains` drops an open inner chain.
    section.curves.push(crate::decode::section::SectionCurve {
        stored: entity(
            &inner_id,
            SectionGeometry::line(Point2::new(0.2, 0.2), Point2::new(0.8, 0.2)).expect("line"),
        ),
        millimetres: SectionGeometry::line(Point2::new(0.2, 0.2), Point2::new(0.8, 0.2))
            .expect("line"),
    });
    scan.features.entity_tables[0]
        .entries
        .push(table_entry(37, 200, Some(21)));
    scan.features.entity_tables[0].mark_surface_ids([31, 32, 33, 34, 35, 36, 37]);
    scan.surfaces
        .rows
        .push(surface_row(37, crate::surface::SurfaceKind::Plane, 7, 0));

    let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
    let count = crate::decode::with_service_context(|ctx| {
        super::transfer_resolved_extrusion_breps(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut diagnostics,
            &mut carriers(section),
        )
    })
    .expect("admitted transfer");
    assert_eq!(count, 0);
    assert!(ir.geometry.bodies.is_empty());
    let reasons: Vec<_> = diagnostics.rejected_extrusion_bodies.into_iter().collect();
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].0.as_str().contains('7'));
    assert!(reasons[0].1.contains("generated side surfaces"));
}

#[test]
fn extrusion_cap_of_an_arc_stored_with_extra_turns_traces_one_sweep() {
    let (scan, mut ir, mut section) = admitted_extrusion_fixture();
    section.curves[2].stored.geometry = SectionGeometry::arc(
        Point2::new(0.5, 1.0),
        cadmpeg_ir::scalar::Length::new(0.5).expect("radius"),
        cadmpeg_ir::scalar::Angle::new(0.0).expect("start angle"),
        cadmpeg_ir::scalar::Angle::new(std::f64::consts::PI + 30_000.0 * std::f64::consts::TAU)
            .expect("end angle"),
    )
    .expect("arc");
    let mut carriers = carriers(section);
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("empty root admitted");
    let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
    let count = super::transfer_resolved_extrusion_breps(
        &ctx,
        &scan,
        &mut ir,
        &mut AnnotationBuilder::new(),
        &mut diagnostics,
        &mut carriers,
    )
    .expect("admitted transfer");
    assert_eq!(count, 1);
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert!(diagnostics.rejected_extrusion_bodies.is_empty());
    assert_eq!(ctx.resource_refusal(), None);
    assert!(ctx.finish_session().is_ok());
}

fn definition() -> crate::feature::definitions::FeatureDefinition {
    crate::feature::definitions::FeatureDefinition {
        section_3d: Some(crate::test_support::blank_section()),
        ..blank_definition(7, Some(7))
    }
}

fn generated_side_table() -> crate::feature::entity::FeatureEntityTable {
    feature_entity_table(7, 29, vec![table_entry(31, 200, Some(11))]).with_surface_ids([31])
}

fn section_of_one_side() -> Section {
    let sketch_id = SketchId::mint("creo:model:sketch#7".to_string()).expect("valid test fixture");
    let entity = SketchEntityId::mint("creo:featdefs:sketch_entity#7:11".to_string())
        .expect("valid test fixture");
    section(&sketch_id, Vec::new(), vec![vec![forward(&entity)]])
}

#[test]
fn generated_side_coverage_rejects_duplicate_surface_rows() {
    {
        let _ = definition();
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.entity_tables.push(generated_side_table());
        scan.surfaces
            .rows
            .push(surface_row(31, crate::surface::SurfaceKind::Plane, 7, 0));
        let section = section_of_one_side();

        assert!(sketch_profiles_cover_generated_extrusion_sides(
            &scan, 7, &section
        ));

        let mut duplicate_profile = section.clone();
        let repeated_use = duplicate_profile.profiles[0][0].clone();
        duplicate_profile.profiles[0].push(repeated_use);
        assert!(!sketch_profiles_cover_generated_extrusion_sides(
            &scan,
            7,
            &duplicate_profile
        ));

        let duplicate = scan.surfaces.rows[0].clone();
        scan.surfaces.rows.push(duplicate);
        assert!(!sketch_profiles_cover_generated_extrusion_sides(
            &scan, 7, &section
        ));
    };
}

#[test]
fn generated_side_coverage_accepts_explicit_rowless_results() {
    {
        let _ = definition();
        let mut scan = crate::test_support::empty_container_scan();
        let mut table = generated_side_table();
        let cap = |entity_id, class_id| table_entry(entity_id, class_id, None);
        let materialized = table_entry(32, 200, Some(13));
        table.entries = vec![
            cap(29, 204),
            cap(30, 203),
            table.entries[0].clone(),
            materialized,
        ];
        table.mark_surface_ids([29, 30, 32]);
        scan.features.entity_tables.push(table);
        scan.surfaces
            .rows
            .extend([surface_row(29, crate::surface::SurfaceKind::Plane, 7, 0)]);
        scan.surfaces
            .rows
            .extend([surface_row(30, crate::surface::SurfaceKind::Plane, 7, 0)]);
        scan.surfaces
            .rows
            .extend([surface_row(32, crate::surface::SurfaceKind::Plane, 7, 0)]);
        let mut section = section_of_one_side();
        section.profiles[0].push(forward(
            &SketchEntityId::mint("creo:featdefs:sketch_entity#7:13".to_string())
                .expect("valid test fixture"),
        ));

        assert!(sketch_profiles_cover_generated_extrusion_sides(
            &scan, 7, &section
        ));
    };
}

#[test]
fn nurbs_top_edge_overflow_rejects_cleanly_without_panicking_or_partial_entities() {
    let (mut scan, mut ir, mut section) = admitted_extrusion_fixture();
    let lower = -5.0e307;
    let upper = 5.0e292;
    let normal = [0.6, -0.8, 0.0];
    let u_axis = [0.8, 0.6, 0.0];
    let origin = [1.797_693_134_862_315_5e308, 0.0, 0.0];
    let upper_plane_origin = [
        origin[0] + (-1.0e307) * u_axis[0] + upper * normal[0],
        origin[1] + (-1.0e307) * u_axis[1] + upper * normal[1],
        0.0,
    ];
    scan.features.section_transforms[0] = crate::placement::FeatureSectionTransform::new(
        7,
        Some(7),
        origin,
        u_axis,
        [0.0, 0.0, 1.0],
        0,
    )
    .expect("section frame");
    scan.features.entity_tables[0] = feature_entity_table(
        7,
        29,
        vec![
            table_entry(31, 204, None),
            table_entry(32, 204, None),
            table_entry(33, 200, Some(11)),
            table_entry(34, 200, Some(12)),
            table_entry(35, 200, Some(13)),
            table_entry(36, 200, Some(14)),
        ],
    )
    .with_surface_ids([31, 32, 33, 34, 35, 36]);
    ir.geometry.surfaces = vec![
        model_surface(
            31,
            plane_geometry(
                std::array::from_fn(|i| origin[i] + lower * normal[i]),
                normal,
                u_axis,
            ),
        ),
        model_surface(32, plane_geometry(upper_plane_origin, normal, u_axis)),
    ];
    // Provide perpendicular side planes so `feature_plane_equations` resolves and
    // `extrusion_span` uses only planes 31 and 32.
    ir.geometry.surfaces.extend(
        (33..=36).map(|id| model_surface(id, plane_geometry(origin, [0.0, 0.0, 1.0], u_axis))),
    );
    // Keep the profile unit-scale and non-self-intersecting so `ordered_extrusion_profiles`
    // and `extrusion_brep_side_surface` succeed (`bot.x + sweep.x` rounds to `f64::MAX`),
    // while `origin.x + 0.6 * upper` overflows to infinity on the top edge.
    section.curves[1].stored.geometry = SectionGeometry::Nurbs {
        curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(1.0, 0.0),
                Point2::new(2.0, 0.5),
                Point2::new(1.0, 1.0),
            ],
            None,
            false,
        )
        .expect("nurbs curve"),
    };
    let mut carriers = carriers(section);
    let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
    let count = crate::decode::with_service_context(|ctx| {
        super::transfer_resolved_extrusion_breps(
            ctx,
            &scan,
            &mut ir,
            &mut AnnotationBuilder::new(),
            &mut diagnostics,
            &mut carriers,
        )
    })
    .expect("clean rejection without panic");
    assert_eq!(count, 0);
    assert!(
        diagnostics
            .rejected_extrusion_bodies
            .iter()
            .any(|(_, reason)| reason.contains("top edge curve")),
        "expected top edge curve rejection, got {:?}",
        diagnostics.rejected_extrusion_bodies
    );
    assert!(ir.geometry.points.is_empty());
    assert!(ir.geometry.vertices.is_empty());
    assert!(ir.geometry.edges.is_empty());
    assert!(ir.geometry.curves.is_empty());
    assert!(ir.geometry.bodies.is_empty());
}
