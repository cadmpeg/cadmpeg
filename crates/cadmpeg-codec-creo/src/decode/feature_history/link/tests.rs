// SPDX-License-Identifier: Apache-2.0

use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::Operation;
use std::collections::{BTreeMap, BTreeSet};

use super::super::link::{
    link_feature_sketch_history, ordered_family_surface_bindings_for_feature, profile_segment_ids,
    retained_table_circle_profile_source, retained_table_circle_source,
    section_entity_is_generated_profile,
};

fn section_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(7),
                owner_feature_id: None,
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: Some(crate::feature::definitions::FeatureSection3d {
                sketch_plane_entity_id: None,
                sketch_plane_flip: None,
                reference_planes: crate::feature::definitions::ReferencePlanes::Named(Vec::new()),
                reference_plane_datum_geometry_id: None,
                orientation: crate::feature::definitions::FeatureSectionOrientation::default(),
                dimension_ids: Vec::new(),
                offset: 20,
            }),
            dimensions: None,
            relations: None,
            saved_section: None,
            offset: 10,
        });
    scan.features.section_transforms.push(
        crate::placement::FeatureSectionTransform::new(
            7,
            Some(2),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            20,
        )
        .expect("valid section frame"),
    );
    scan
}

fn feature(id: &str) -> FeatureRecord {
    FeatureRecord::new(
        cadmpeg_ir::design::ids::FeatureId::mint(id).expect("identity grammar"),
        Operation::Native {
            kind: "test".into(),
        },
    )
}

fn feature_ids<const N: usize>(ids: [&str; N]) -> BTreeSet<cadmpeg_ir::design::ids::FeatureId> {
    ids.into_iter()
        .map(|id| cadmpeg_ir::design::ids::FeatureId::mint(id).expect("identity grammar"))
        .collect()
}

#[test]
fn history_link_rejects_duplicate_owner_feature_ids() {
    let scan = section_scan();
    let mut features = [
        feature("creo:model:feature#2"),
        feature("creo:model:feature#2"),
    ];
    let ids = feature_ids(["creo:model:feature#2", "creo:model:sketch_feature#7"]);

    link_feature_sketch_history(&scan, &ids, &mut features).expect("history link");

    assert!(features
        .iter()
        .all(|feature| feature.dependencies.is_empty()));
}

#[test]
fn history_link_records_sketch_dependency() {
    let scan = section_scan();
    let mut features = [feature("creo:model:feature#2")];
    let ids = feature_ids(["creo:model:sketch_feature#7"]);

    link_feature_sketch_history(&scan, &ids, &mut features).expect("history link");

    assert_eq!(
        features[0].dependencies,
        ids.into_iter().collect::<Vec<_>>()
    );
}

#[test]
fn rowless_generated_profile_requires_a_framed_side_table() {
    let entry =
        |entity_id, class_id, source_entity_id| crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),

            entity_id,
            prefixed: false,
            offset: 0,
            end_offset: 0,
        };
    let table = crate::feature::entity::FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(29, 204, None),
            entry(30, 203, None),
            entry(31, 200, Some(11)),
            entry(32, 200, Some(13)),
        ],
        &std::collections::BTreeSet::new(),
        0,
    )
    .with_surface_ids([29, 30, 32]);
    let row = |id| crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 7,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    };
    let rows = vec![row(29), row(30), row(32)];
    assert!(section_entity_is_generated_profile(
        true,
        Some(7),
        11,
        &[crate::surface::SurfaceKind::Plane],
        std::slice::from_ref(&table),
        &rows,
    ));

    let mut malformed = table;
    malformed.entries.pop();
    assert!(!section_entity_is_generated_profile(
        true,
        Some(7),
        11,
        &[crate::surface::SurfaceKind::Plane],
        std::slice::from_ref(&malformed),
        &rows,
    ));
}

#[test]
fn rowless_generated_profile_rejects_duplicate_entity_ids() {
    let entry =
        |entity_id, class_id, source_entity_id| crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),
            entity_id,
            prefixed: false,
            offset: 0,
            end_offset: 0,
        };
    let mut table = crate::feature::entity::FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(29, 204, None),
            entry(30, 203, None),
            entry(31, 200, Some(11)),
            entry(32, 200, Some(13)),
        ],
        &std::collections::BTreeSet::new(),
        0,
    )
    .with_surface_ids([29, 30, 32]);
    let row = |id| crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 7,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    };
    let rows = [row(29), row(30), row(32)];
    assert!(section_entity_is_generated_profile(
        true,
        Some(7),
        11,
        &[crate::surface::SurfaceKind::Plane],
        std::slice::from_ref(&table),
        &rows,
    ));
    table.entries[0].entity_id = 30;
    let table = table.with_surface_ids([30, 32]);
    assert!(!section_entity_is_generated_profile(
        true,
        Some(7),
        11,
        &[crate::surface::SurfaceKind::Plane],
        &[table],
        &rows,
    ));
}

fn two_cap_circular_profile_fixture() -> (
    crate::feature::entity::FeatureEntityTable,
    [crate::surface::SurfaceRow; 3],
) {
    let entry =
        |entity_id, class_id, source_entity_id| crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),
            entity_id,
            prefixed: false,
            offset: 0,
            end_offset: 0,
        };
    let table = crate::feature::entity::FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(29, 204, None),
            entry(30, 203, None),
            entry(31, 200, Some(11)),
            entry(32, 200, None),
        ],
        &std::collections::BTreeSet::new(),
        0,
    )
    .with_surface_ids([29, 30, 32]);
    let row = |id, kind| crate::surface::SurfaceRow {
        id,
        kind,
        feature_id: 7,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    };
    (
        table,
        [
            row(29, crate::surface::SurfaceKind::Plane),
            row(30, crate::surface::SurfaceKind::Plane),
            row(32, crate::surface::SurfaceKind::Cylinder),
        ],
    )
}

fn circular_profile_admitted(
    tables: &[crate::feature::entity::FeatureEntityTable],
    rows: &[crate::surface::SurfaceRow],
) -> bool {
    section_entity_is_generated_profile(
        true,
        Some(7),
        11,
        &[crate::surface::SurfaceKind::Cylinder],
        tables,
        rows,
    )
}

#[test]
fn two_cap_circular_profile_binds_the_owned_source() {
    let (table, rows) = two_cap_circular_profile_fixture();
    assert!(circular_profile_admitted(
        std::slice::from_ref(&table),
        &rows
    ));
    for (complete, owner, source) in [
        (false, Some(7), 11),
        (true, None, 11),
        (true, Some(8), 11),
        (true, Some(7), 12),
    ] {
        assert!(!section_entity_is_generated_profile(
            complete,
            owner,
            source,
            &[crate::surface::SurfaceKind::Cylinder],
            std::slice::from_ref(&table),
            &rows,
        ));
    }
}

#[test]
fn two_cap_circular_profile_requires_unique_owned_carriers() {
    let (table, rows) = two_cap_circular_profile_fixture();
    for (index, _) in rows.iter().enumerate() {
        let mut foreign = rows.clone();
        foreign[index].feature_id = 8;
        assert!(!circular_profile_admitted(
            std::slice::from_ref(&table),
            &foreign
        ));
    }
    let mut duplicate = rows.to_vec();
    duplicate.push(rows[0].clone());
    assert!(!circular_profile_admitted(
        std::slice::from_ref(&table),
        &duplicate
    ));
    let mut wrong_family = rows;
    wrong_family[2].kind = crate::surface::SurfaceKind::Plane;
    assert!(!circular_profile_admitted(
        std::slice::from_ref(&table),
        &wrong_family
    ));
}

#[test]
fn two_cap_circular_profile_rejects_competing_or_mixed_tables() {
    let (mut table, rows) = two_cap_circular_profile_fixture();
    assert!(!circular_profile_admitted(
        &[table.clone(), table.clone()],
        &rows
    ));
    table
        .entries
        .push(crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(200, Some(12), None, None),
            entity_id: 33,
            prefixed: false,
            offset: 0,
            end_offset: 0,
        });
    assert!(!circular_profile_admitted(
        std::slice::from_ref(&table),
        &rows
    ));
    let (mut table, rows) = two_cap_circular_profile_fixture();
    table.entries[1].entity_id = table.entries[0].entity_id;
    assert!(!circular_profile_admitted(
        std::slice::from_ref(&table),
        &rows
    ));
}

fn ordered_binding_fixture() -> (
    crate::feature::entity::FeatureEntityTable,
    crate::feature::definitions::FeatureOrderTable,
    [crate::surface::SurfaceRow; 1],
) {
    let table = crate::feature::entity::FeatureEntityTable::new(
        17,
        100,
        vec![crate::feature::entity::FeatureEntityTableEntry {
            entity_id: 43,
            payload: crate::feature::entity::entry_payload(200, Some(9), None, None),
            prefixed: false,
            offset: 0,
            end_offset: 0,
        }],
        &std::collections::BTreeSet::new(),
        0,
    )
    .with_surface_ids([43]);
    let order = crate::feature::definitions::FeatureOrderTable {
        declared_count: 1,
        has_prototype: false,
        entity_ref: Some(3),
        rows: vec![crate::feature::definitions::FeatureOrderRow {
            external_id: 9,
            internal_id: 1,
            bitmask: 0,
            offset: 0,
        }],
        offset: 0,
    };
    let rows = [crate::surface::SurfaceRow {
        id: 43,
        kind: crate::surface::SurfaceKind::TorusOrSphere,
        feature_id: 17,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    }];
    (table, order, rows)
}

#[test]
fn ordered_generated_surface_binding_keeps_identity() {
    let (table, order, rows) = ordered_binding_fixture();
    let bindings = {
        ordered_family_surface_bindings_for_feature(
            &rows,
            17,
            &[table],
            &order,
            [9],
            crate::surface::SurfaceKind::TorusOrSphere,
        )
    };
    assert_eq!(bindings, BTreeMap::from([(9, 43)]));
}

#[test]
fn profile_segment_ids_match_profile_entities() {
    let segment = crate::feature::definitions::FeatureSegment {
        kind: crate::feature::definitions::FeatureSegmentKind::Line([1, 2]),
        directions: [None; 3],
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id: 9,
        body: Vec::new(),
        offset: 0,
    };
    let profiles = [vec![crate::decode::section::SectionUse {
        entity: cadmpeg_ir::design::ids::SketchEntityId::mint(
            "creo:featdefs:sketch_entity#2:9".to_string(),
        )
        .expect("profile entity identity"),
        reversed: false,
    }]];
    assert_eq!(
        profile_segment_ids(2, &[&segment], &profiles),
        std::collections::BTreeSet::from([9]),
    );
}

fn retained_circle_fixture() -> (
    crate::feature::entity::FeatureEntityTable,
    [crate::surface::SurfaceRow; 3],
) {
    let entry =
        |entity_id, class_id, source_entity_id| crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),
            entity_id,
            prefixed: false,
            offset: 0,
            end_offset: 0,
        };
    let (_, rows) = two_cap_circular_profile_fixture();
    let table = crate::feature::entity::FeatureEntityTable::new(
        7,
        29,
        vec![
            entry(29, 204, None),
            entry(30, 203, None),
            entry(41, 200, Some(3)),
            entry(42, 200, Some(4)),
            entry(31, 200, Some(11)),
            entry(32, 200, None),
        ],
        &std::collections::BTreeSet::new(),
        0,
    )
    .with_surface_ids([29, 30, 32]);
    (table, rows)
}

#[test]
fn retained_table_circle_binds_the_one_source_the_section_holds() {
    let (table, rows) = retained_circle_fixture();
    let tables = std::slice::from_ref(&table);
    let section = std::collections::BTreeSet::from([0, 11]);
    assert_eq!(
        retained_table_circle_source(7, &section, tables, &rows),
        Some(11)
    );
    // The strict two-cap and rowless forms do not admit this table.
    assert!(!circular_profile_admitted(tables, &rows));
}

#[test]
fn retained_table_circle_refuses_an_unproven_source() {
    let (table, rows) = retained_circle_fixture();
    let tables = std::slice::from_ref(&table);
    let ids = |ids: &[u32]| {
        ids.iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
    };
    // A second source the section holds competes for the cylinder.
    assert_eq!(
        retained_table_circle_source(7, &ids(&[3, 11]), tables, &rows),
        None
    );
    // The source the section holds is the only one named.
    assert_eq!(
        retained_table_circle_source(7, &ids(&[3]), tables, &rows),
        Some(3)
    );
    // No source is in the section.
    assert_eq!(
        retained_table_circle_source(7, &ids(&[0]), tables, &rows),
        None
    );
    // A second source-less entry leaves the cylinder unselected.
    let mut competing = table.clone();
    competing.entries[2] = competing.entries[5].clone();
    competing.entries[2].entity_id = 41;
    assert_eq!(
        retained_table_circle_source(7, &ids(&[11]), std::slice::from_ref(&competing), &rows),
        None
    );
    // A materialized retired source is not a retained state.
    let materialized = table.clone().with_surface_ids([29, 30, 32, 41]);
    assert_eq!(
        retained_table_circle_source(7, &ids(&[11]), std::slice::from_ref(&materialized), &rows),
        None
    );
}

fn circle_section_definition(
    owner_feature_id: Option<u32>,
    declared_count: u32,
) -> crate::feature::definitions::FeatureDefinition {
    crate::feature::definitions::FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(917),
            owner_feature_id,
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: Some(crate::feature::definitions::FeatureSegmentTable {
            declared_count,
            has_elided_prototype: false,
            entity_ref: None,
            rows: std::iter::once(crate::feature::segment_rows::SegmentRow::Circle(
                crate::feature::definitions::FeatureCircleSegment {
                    center_id: 0,
                    radius_ref: 0,
                    external_id: 11,
                    offset: 0,
                },
            ))
            .collect(),
            offset: 0,
        }),
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: None,
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 0,
    }
}

#[test]
fn retained_table_circle_reads_the_complete_owned_section() {
    let (table, rows) = retained_circle_fixture();
    let tables = std::slice::from_ref(&table);
    let admitted = |complete, owner| {
        retained_table_circle_profile_source(
            complete,
            &circle_section_definition(owner, 1),
            tables,
            &rows,
        )
    };
    assert_eq!(admitted(true, Some(7)), Some(11));
    assert_eq!(admitted(false, Some(7)), None);
    assert_eq!(admitted(true, None), None);
    assert_eq!(admitted(true, Some(8)), None);
}
