// SPDX-License-Identifier: Apache-2.0

mod face_senses;

use super::{
    cap_coedge_ids, copy_ring_coedges, generated_extrusion_identity, push_rejected_extrusion,
    refused_lane_message, sketch_profiles_cover_generated_extrusion_sides, JoinedLaneRecords,
};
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

#[test]
fn extrusion_refused_lane_message_joins_records() {
    let records = ["first".to_string(), "second".to_string()];
    assert_eq!(
        refused_lane_message("cap 7", &records),
        "Refused lanes on cap 7: first; second"
    );
}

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
    let sketch_id = SketchId::mint("creo:model:sketch#7").expect("sketch identity");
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
    let sketch_id = super::model_sketch_id(&scan, definition).expect("sketch ID admitted");
    crate::decode::with_service_context(|ctx| {
        assert!(super::resolved_feature_extrusion_span(
            &scan, &ir, &carriers, definition, transform
        )
        .expect("compute the resolved feature extrusion span")
        .is_some());
        assert!(super::sketch_profiles_cover_generated_extrusion_sides(
            &scan, definition, 7, &section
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

#[test]
fn concentric_saved_circles_extrude_as_a_ring() {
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
    let sketch_id = SketchId::mint("creo:model:sketch#7").expect("sketch identity");
    let circle = |radius| {
        SectionGeometry::circle(
            Point2::new(1.0, 2.0),
            cadmpeg_ir::scalar::Length::new(radius).expect("radius"),
        )
        .expect("circle")
    };
    let geometries = [(11, circle(1.0)), (12, circle(3.0))];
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
    assert_eq!(count, 1);
    assert!(diagnostics.rejected_extrusion_bodies.is_empty());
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
fn extrusion_cap_of_an_arc_stored_with_extra_turns_traces_one_sweep() {
    // A half turn plus 30_000 full turns sweeps the same half turn as the
    // profile area and the edge curves, so the cap stays within two
    // quarter-turn segments and the extrusion transfers.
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

fn rejected_extrusion() -> crate::decode::surfaces::brep::BrepTransferDiagnostics {
    let mut diagnostics = crate::decode::surfaces::brep::BrepTransferDiagnostics::default();
    let records = [
        "first refused lane".to_string(),
        "second refused lane".to_string(),
    ];
    push_rejected_extrusion(
        &mut diagnostics,
        cadmpeg_ir::ids::BodyId::mint("creo:feature:extrusion#7:body")
            .expect("valid body identity"),
        format_args!(
            "refused extrusion side lanes: {}",
            JoinedLaneRecords(&records)
        ),
    );
    diagnostics
}

#[test]
fn extrusion_rejection_preserves_joined_reason_order() {
    let diagnostics = rejected_extrusion();
    assert_eq!(
        diagnostics.rejected_extrusion_bodies[0].1,
        "refused extrusion side lanes: first refused lane; second refused lane"
    );
}

#[test]
fn generated_extrusion_identity_composes_feature_key() {
    let id = generated_extrusion_identity::<cadmpeg_ir::ids::BodyId>(format_args!("7:body"))
        .expect("generated identity");
    assert_eq!(
        id.as_str(),
        cadmpeg_ir::ids::BodyId::compose(
            &crate::identity::FEATURE_EXTRUSION,
            cadmpeg_ir::ids::IdentityKey::from(7).colon(cadmpeg_ir::identity_key!("body")),
        )
        .as_str()
    );
}

#[test]
fn cap_coedge_ids_preserve_ring_order() {
    let bottom = cap_coedge_ids(7, 0, 2, "bottom-cap", true).expect("bottom ring");
    let top = cap_coedge_ids(7, 0, 2, "top-cap", false).expect("top ring");
    assert!(bottom[0].as_str().ends_with("#7:coedge:0:1:bottom-cap"));
    assert!(bottom[1].as_str().ends_with("#7:coedge:0:0:bottom-cap"));
    assert!(top[0].as_str().ends_with("#7:coedge:0:0:top-cap"));
    assert!(top[1].as_str().ends_with("#7:coedge:0:1:top-cap"));
}

#[test]
fn ring_copy_preserves_coedge_identity_order() {
    let ids =
        copy_ring_coedges(&[cadmpeg_ir::ids::CoedgeId::mint("creo:brep:coedge#10:0")
            .expect("valid coedge identity")])
        .expect("ring copy");
    assert_eq!(ids[0].as_str(), "creo:brep:coedge#10:0");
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
        let definition = definition();
        let mut scan = crate::test_support::empty_container_scan();
        scan.features.entity_tables.push(generated_side_table());
        scan.surfaces
            .rows
            .push(surface_row(31, crate::surface::SurfaceKind::Plane, 7, 0));
        let section = section_of_one_side();

        assert!(sketch_profiles_cover_generated_extrusion_sides(
            &scan,
            &definition,
            7,
            &section
        ));

        let mut duplicate_profile = section.clone();
        let repeated_use = duplicate_profile.profiles[0][0].clone();
        duplicate_profile.profiles[0].push(repeated_use);
        assert!(!sketch_profiles_cover_generated_extrusion_sides(
            &scan,
            &definition,
            7,
            &duplicate_profile
        ));

        let duplicate = scan.surfaces.rows[0].clone();
        scan.surfaces.rows.push(duplicate);
        assert!(!sketch_profiles_cover_generated_extrusion_sides(
            &scan,
            &definition,
            7,
            &section
        ));
    };
}

#[test]
fn generated_side_coverage_accepts_explicit_rowless_results() {
    {
        let definition = definition();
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
            &scan,
            &definition,
            7,
            &section
        ));
    };
}
