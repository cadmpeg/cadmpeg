// SPDX-License-Identifier: Apache-2.0

use crate::test_support::build_prt;
use cadmpeg_ir::scalar::PositiveLength;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::container::{self};
use crate::CreoCodec;

use super::{
    definition_local_plane_equation, generated_cylinder_section_transform,
    generated_planar_section_transform, generated_planar_table_shape, plane_equation, resolve,
    FeatureSectionTransform, PlacementSources, SignedPlaneEquation, EPS_PLACEMENT_GEOMETRY,
};
use crate::datum::DatumPlaneRecord;
use crate::feature::definitions::ReferencePlanes;
use crate::feature::definitions::{
    BinaryFlag, FeatureDefinition, FeatureParameterFrameKind, FeatureParameterFrameOwner,
    FeatureSegmentKind,
};
use crate::feature::entity::FeatureEntityTable;
use crate::feature::rows::{AffectedIdKind, FeatureAffectedIds, FeatureGeometryTable};
use crate::surface::{
    OutlinePlane, PlaneEnvelope, PlaneEnvelopeRecord, PlaneLocalSystem, SurfaceKind, SurfaceRow,
};
use crate::vecmath::normalize;

use crate::feature::definitions::FeatureVariableTable;
use crate::feature::definitions::{
    FeatureParameterFrame, FeatureSection3d, FeatureSectionOrientation, FeatureSectionPoint,
    FeatureSectionReferencePlane, FeatureSegment, FeatureSegmentTable,
};
use crate::feature::entity::FeatureEntityTableEntry;
use crate::feature::rows::FeatureGeometryTableKind;
use crate::surface::{PositionalCylinderFrame, SurfaceBodyBoundary, SurfaceParameterRecord};

#[test]
fn generated_planar_table_shape_rejects_duplicate_entity_ids() {
    let entry = |entity_id, class_id, source_entity_id| FeatureEntityTableEntry {
        payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),
        entity_id,
        prefixed: false,
        offset: usize::try_from(entity_id).expect("small fixture ID"),
        end_offset: usize::try_from(entity_id).expect("small fixture ID") + 1,
    };
    let table = FeatureEntityTable::new(
        10,
        79,
        vec![
            entry(13, 204, None),
            entry(18, 203, None),
            entry(23, 200, Some(4)),
        ],
        &std::collections::BTreeSet::new(),
        200,
    );
    assert!(generated_planar_table_shape(&table));
    let duplicate = FeatureEntityTable::new(
        10,
        79,
        vec![
            entry(13, 204, None),
            entry(18, 203, None),
            entry(13, 200, Some(4)),
        ],
        &std::collections::BTreeSet::new(),
        200,
    );
    assert!(!generated_planar_table_shape(&duplicate));
}

#[test]
fn normalization_rejects_overflowed_feature_frame_vectors() {
    assert_eq!(normalize([f64::MAX, f64::MAX, 0.0]), None);
    let normalized = normalize([0.0, 3.0, 4.0]).expect("finite vector");
    assert!(normalized[0].abs() < 1.0e-12);
    assert!((normalized[1] - 0.6).abs() < 1.0e-12);
    assert!((normalized[2] - 0.8).abs() < 1.0e-12);
}

fn datum(id: u32, axis: crate::axis::Axis, offset: f64) -> DatumPlaneRecord {
    DatumPlaneRecord::new(
        id,
        id.saturating_sub(1),
        crate::datum::DatumPlane::new(axis, offset).expect("valid datum fixture"),
        offset,
        [[Some(0.0); 2]; 2],
        usize::try_from(id).expect("fixture id fits usize"),
    )
    .expect("valid datum fixture")
}

fn blank_definition() -> FeatureDefinition {
    FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(42),
            owner_feature_id: Some(42),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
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
fn placement_without_reference_sources_resolves_nothing() {
    let mut definition = blank_definition();
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(2),
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Named(vec![3]),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 10,
    });
    let sources = PlacementSources {
        datums: &[],
        surface_rows: &[],
        model_planes: &[],
        outline_planes: &[],
        plane_envelopes: &[],
        surface_parameters: &[],
        geometry_tables: &[],
        affected_ids: &[],
    };
    assert!(resolve(&[definition], &sources, &[]).is_empty());
}

#[test]
fn only_the_section_location_frame_supplies_the_section_plane() {
    let mut definition = blank_definition();
    let placement_record = FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::PlacementRecord,
        body: Vec::new(),
        decoded_values: Some(finite_frame([
            0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ])),
        offset: 1,
    };
    definition.parameter_frames = vec![placement_record.clone()];
    assert_eq!(definition_local_plane_equation(&definition), None);

    definition.parameter_frames.push(FeatureParameterFrame {
        owner: FeatureParameterFrameOwner::SectionLocation,
        decoded_values: Some(finite_frame([
            0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0, 0.0,
        ])),
        offset: 2,
        ..placement_record
    });
    assert_eq!(
        definition_local_plane_equation(&definition),
        Some(SignedPlaneEquation {
            normal: [1.0, 0.0, 0.0],
            offset: 2.0
        })
    );
}

#[test]
fn unique_complete_local_system_supplies_section_plane_equation() {
    let mut definition = blank_definition();
    definition.parameter_frames = vec![FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::SectionLocation,
        body: Vec::new(),
        decoded_values: Some(finite_frame([
            0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 3.0, 4.0, 5.0,
        ])),
        offset: 1,
    }];

    assert_eq!(
        definition_local_plane_equation(&definition),
        Some(SignedPlaneEquation {
            normal: [1.0, 0.0, 0.0],
            offset: 3.0
        })
    );

    definition.parameter_frames.push(FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::SectionLocation,
        body: Vec::new(),
        decoded_values: None,
        offset: 2,
    });
    assert_eq!(
        definition_local_plane_equation(&definition),
        Some(SignedPlaneEquation {
            normal: [1.0, 0.0, 0.0],
            offset: 3.0
        })
    );

    definition.parameter_frames.push(FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::SectionLocation,
        body: Vec::new(),
        decoded_values: Some(finite_frame([0.0; 12])),
        offset: 3,
    });
    assert_eq!(definition_local_plane_equation(&definition), None);
}

fn finite_frame(values: [f64; 12]) -> cadmpeg_ir::units::FiniteVector<12> {
    cadmpeg_ir::units::FiniteVector::new(values).expect("finite frame fixture")
}

#[test]
fn checked_local_system_rejects_nonfinite_values() {
    assert!(cadmpeg_ir::units::FiniteVector::new([
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        0.0,
        0.0,
        0.0,
        1.0,
        f64::NAN,
        0.0,
        0.0,
    ])
    .is_none());
}

#[test]
fn unresolved_local_system_does_not_hide_a_complete_outline_plane() {
    let unresolved = PlaneLocalSystem {
        surface_id: 7,
        body: Vec::new(),
        slots: [None; 12],
        layout: None,
        classification: crate::surface::LocalSystemClassification::Unclassified,
        row_offset: 10,
        offset: 11,
    };
    let outline = OutlinePlane {
        surface_id: 7,
        origin: [0.0, 0.0, 3.0],
        u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
        normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
        offset: 12,
    };

    assert_eq!(
        plane_equation(7, &[], &[unresolved], &[outline]),
        Some(SignedPlaneEquation {
            normal: [0.0, 0.0, 1.0],
            offset: 3.0
        })
    );
}

#[test]
fn plane_namespace_collision_withholds_equation() {
    let model = PlaneLocalSystem {
        surface_id: 7,
        body: Vec::new(),
        slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 0.0].map(Some),
        layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
        classification: crate::surface::LocalSystemClassification::Unclassified,
        row_offset: 10,
        offset: 11,
    };
    assert_eq!(
        plane_equation(7, &[datum(7, crate::axis::Axis::Y, 2.0)], &[model], &[]),
        None
    );

    let outline = OutlinePlane {
        surface_id: 7,
        origin: [0.0, 2.0, 0.0],
        u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
        normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
        offset: 12,
    };
    assert_eq!(
        plane_equation(7, &[datum(7, crate::axis::Axis::Y, 2.0)], &[], &[outline]),
        None
    );
}

#[test]
fn resolves_perpendicular_datum_frame() {
    let definition = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(42),
            owner_feature_id: Some(42),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(2),
            sketch_plane_flip: Some(BinaryFlag::Clear),
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![3, 4]),
            reference_plane_datum_geometry_id: Some(4),
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 100,
        }),
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 90,
    };
    assert_eq!(
        resolve(
            &[definition],
            &PlacementSources {
                datums: &[
                    datum(2, crate::axis::Axis::X, 2.0),
                    datum(3, crate::axis::Axis::X, 1.0),
                    datum(4, crate::axis::Axis::Z, 3.0),
                ],
                surface_rows: &[],
                model_planes: &[],
                outline_planes: &[],
                plane_envelopes: &[],
                surface_parameters: &[],
                geometry_tables: &[],
                affected_ids: &[],
            },
            &[],
        ),
        vec![FeatureSectionTransform::new(
            42,
            Some(42),
            [2.0, 0.0, 3.0],
            [0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
            100
        )
        .expect("valid section frame")]
    );
}

#[test]
fn resolves_reference_flip_from_selected_positional_row() {
    let mut definition = blank_definition();
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(2),
        sketch_plane_flip: Some(BinaryFlag::Clear),
        reference_planes: ReferencePlanes::Positional(vec![
            FeatureSectionReferencePlane {
                plane_entity_id: 3,
                reference_type: Some(5),
                external_reference_id: None,
                segment_id: Some(3),
                sub_index: None,
                reference_flip: Some(BinaryFlag::Clear),
            },
            FeatureSectionReferencePlane {
                plane_entity_id: 4,
                reference_type: Some(5),
                external_reference_id: None,
                segment_id: Some(4),
                sub_index: None,
                reference_flip: Some(BinaryFlag::Set),
            },
        ]),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 100,
    });

    let transforms = resolve(
        &[definition],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 2.0),
                datum(3, crate::axis::Axis::X, 1.0),
                datum(4, crate::axis::Axis::Z, 3.0),
            ],
            surface_rows: &[],
            model_planes: &[],
            outline_planes: &[],
            plane_envelopes: &[],
            surface_parameters: &[],
            geometry_tables: &[],
            affected_ids: &[],
        },
        &[],
    );

    assert_eq!(transforms.len(), 1);
    assert_eq!(transforms[0].origin(), [2.0, 0.0, 3.0]);
    assert_eq!(transforms[0].u_axis(), [0.0, 0.0, -1.0]);
    assert_eq!(transforms[0].v_axis(), [0.0, 1.0, 0.0]);
    assert_eq!(transforms[0].normal(), [1.0, 0.0, 0.0]);
}

#[test]
fn rejects_duplicate_selected_positional_reference_rows() {
    let mut definition = blank_definition();
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(2),
        sketch_plane_flip: Some(BinaryFlag::Clear),
        reference_planes: ReferencePlanes::Positional(vec![
            FeatureSectionReferencePlane {
                plane_entity_id: 4,
                reference_type: Some(5),
                external_reference_id: None,
                segment_id: Some(4),
                sub_index: None,
                reference_flip: Some(BinaryFlag::Clear),
            },
            FeatureSectionReferencePlane {
                plane_entity_id: 4,
                reference_type: Some(5),
                external_reference_id: None,
                segment_id: Some(5),
                sub_index: None,
                reference_flip: Some(BinaryFlag::Set),
            },
        ]),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 100,
    });

    assert!(resolve(
        &[definition],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 2.0),
                datum(3, crate::axis::Axis::X, 1.0),
                datum(4, crate::axis::Axis::Z, 3.0),
            ],
            surface_rows: &[],
            model_planes: &[],
            outline_planes: &[],
            plane_envelopes: &[],
            surface_parameters: &[],
            geometry_tables: &[],
            affected_ids: &[],
        },
        &[],
    )
    .is_empty());
}

#[test]
fn resolves_section_from_complete_local_frame_when_references_are_unresolved() {
    let mut definition = blank_definition();
    definition.parameter_frames = vec![FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::SectionLocation,
        body: Vec::new(),
        decoded_values: Some(finite_frame([
            0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -3.0, -4.0, 0.0,
        ])),
        offset: 1,
    }];
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(348),
        sketch_plane_flip: Some(BinaryFlag::Clear),
        reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![2, 274]),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 100,
    });

    assert_eq!(
        resolve(
            &[definition],
            &PlacementSources {
                datums: &[],
                surface_rows: &[],
                model_planes: &[],
                outline_planes: &[],
                plane_envelopes: &[],
                surface_parameters: &[],
                geometry_tables: &[],
                affected_ids: &[],
            },
            &[],
        ),
        vec![FeatureSectionTransform::new(
            42,
            Some(42),
            [-3.0, -4.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0],
            100
        )
        .expect("valid section frame")]
    );
}

#[test]
fn parallel_reference_uses_only_a_unique_valid_owned_local_frame() {
    let mut definition = blank_definition();
    definition.identity = crate::feature::definitions::DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(7301),
        owner_feature_id: Some(7301),
    };
    definition.parameter_frames = vec![FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::SectionLocation,
        body: Vec::new(),
        decoded_values: Some(finite_frame([
            0.0, 0.6, 0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 7.0, -11.0, 13.0,
        ])),
        offset: 1,
    }];
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(20001),
        sketch_plane_flip: Some(BinaryFlag::Clear),
        reference_planes: ReferencePlanes::Named(vec![20002]),
        reference_plane_datum_geometry_id: Some(20002),
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 100,
    });
    let datums = [
        datum(20001, crate::axis::Axis::X, 0.0),
        datum(20002, crate::axis::Axis::X, 1.0),
    ];
    let sources = PlacementSources {
        datums: &datums,
        surface_rows: &[],
        model_planes: &[],
        outline_planes: &[],
        plane_envelopes: &[],
        surface_parameters: &[],
        geometry_tables: &[],
        affected_ids: &[],
    };
    let expected = FeatureSectionTransform::new(
        7301,
        Some(7301),
        [7.0, -11.0, 13.0],
        [0.0, 0.6, 0.8],
        [0.0, -0.8, 0.6],
        100,
    )
    .expect("local fixture frame");
    assert_eq!(
        resolve(&[definition.clone()], &sources, &[]),
        vec![expected]
    );

    let mut missing_owner = definition.clone();
    missing_owner.identity = crate::feature::definitions::DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(7301),
        owner_feature_id: None,
    };
    assert!(resolve(&[missing_owner], &sources, &[]).is_empty());

    let mut missing_frame = definition.clone();
    missing_frame.parameter_frames.clear();
    assert!(resolve(&[missing_frame], &sources, &[]).is_empty());

    let mut duplicate_frame = definition.clone();
    duplicate_frame
        .parameter_frames
        .push(definition.parameter_frames[0].clone());
    assert!(resolve(&[duplicate_frame], &sources, &[]).is_empty());

    let mut incomplete = definition.clone();
    incomplete.parameter_frames[0].decoded_values = None;
    assert!(resolve(&[incomplete], &sources, &[]).is_empty());

    for (x, z) in [
        ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ([0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
        ([1.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    ] {
        let mut invalid = definition.clone();
        invalid.parameter_frames[0].decoded_values = Some(finite_frame([
            x[0], x[1], x[2], 0.0, 0.0, 0.0, z[0], z[1], z[2], 7.0, -11.0, 13.0,
        ]));
        assert!(resolve(&[invalid], &sources, &[]).is_empty());
    }
}

#[test]
fn resolves_generated_section_from_declared_cap_pair() {
    let definition = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(917),
            owner_feature_id: Some(40),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(42),
            sketch_plane_flip: None,
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![191]),
            reference_plane_datum_geometry_id: Some(2),
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 100,
        }),
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 90,
    };
    let rows = [43, 92].map(|id| SurfaceRow {
        id,
        kind: SurfaceKind::Plane,
        feature_id: 40,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture id fits usize"),
    });
    let outlines = [
        OutlinePlane {
            surface_id: 43,
            origin: [0.0, 0.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 43,
        },
        OutlinePlane {
            surface_id: 92,
            origin: [0.0, 38.0, 0.0],
            normal: cadmpeg_ir::units::UnitVector3::Y_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
            offset: 92,
        },
    ];
    let geometry_tables = [FeatureGeometryTable {
        feature_id: 40,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![42])),
        count: 1,
        entity_class: 1,
        offset: 80,
    }];
    let entries = [(43, 204), (92, 203)].map(|(entity_id, class_id)| {
        crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(class_id, None, None, None),

            entity_id,
            prefixed: false,
            offset: usize::try_from(entity_id).expect("fixture id fits usize"),
            end_offset: usize::try_from(entity_id + 1).expect("fixture id fits usize"),
        }
    });
    let entity_tables = [
        FeatureEntityTable::new(
            40,
            80,
            vec![crate::feature::entity::FeatureEntityTableEntry {
                entity_id: 700,
                payload: crate::feature::entity::entry_payload(7, None, None, None),
                prefixed: false,
                offset: 60,
                end_offset: 61,
            }],
            &std::collections::BTreeSet::new(),
            50,
        )
        .with_surface_ids([]),
        FeatureEntityTable::new(
            40,
            80,
            entries.to_vec(),
            &std::collections::BTreeSet::new(),
            70,
        )
        .with_surface_ids([43, 92]),
    ];

    assert_eq!(
        resolve(
            &[definition],
            &PlacementSources {
                datums: &[
                    datum(2, crate::axis::Axis::X, 0.0),
                    datum(191, crate::axis::Axis::X, 8.0),
                ],
                surface_rows: &rows,
                model_planes: &[],
                outline_planes: &outlines,
                plane_envelopes: &[],
                surface_parameters: &[],
                geometry_tables: &geometry_tables,
                affected_ids: &[],
            },
            &entity_tables,
        ),
        vec![FeatureSectionTransform::new(
            917,
            Some(40),
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            100
        )
        .expect("valid section frame")]
    );
}

#[test]
fn resolves_oblique_reference_from_an_earlier_extruded_line() {
    let source = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(917),
            owner_feature_id: Some(40),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: Some(crate::feature::definitions::test_support::with_points(
            FeatureVariableTable {
                rows_end: 0,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                offset: 10,
            },
            vec![
                FeatureSectionPoint {
                    point_id: 8,
                    u: Some(0.0),
                    v: Some(0.0),
                },
                FeatureSectionPoint {
                    point_id: 9,
                    u: Some(1.0),
                    v: Some(0.0),
                },
            ],
        )),
        segments: Some(FeatureSegmentTable {
            declared_count: 1,
            has_elided_prototype: false,
            entity_ref: None,
            rows: (vec![FeatureSegment {
                kind: FeatureSegmentKind::Line([8, 9]),
                directions: [None; 3],
                center_id: None,
                arc_orientation: None,
                vertical_horizontal: None,
                radius_ref: None,
                radius2_ref: None,
                external_id: 43,
                body: Vec::new(),
                offset: 20,
            }])
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
            offset: 20,
        }),
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(2),
            sketch_plane_flip: None,
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![4]),
            reference_plane_datum_geometry_id: Some(4),
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 30,
        }),
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 5,
    };
    let dependent = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(579),
            owner_feature_id: Some(579),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(799),
            sketch_plane_flip: None,
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![43]),
            reference_plane_datum_geometry_id: Some(43),
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 40,
        }),
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 35,
    };
    let generated_plane = SurfaceRow {
        id: 43,
        kind: SurfaceKind::Plane,
        feature_id: 40,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code01,
        next_surface: 0,
        offset: 50,
    };

    let transforms = resolve(
        &[source.clone(), dependent.clone()],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 0.0),
                datum(4, crate::axis::Axis::Z, 0.0),
                datum(799, crate::axis::Axis::Z, 1.0),
            ],
            surface_rows: std::slice::from_ref(&generated_plane),
            model_planes: &[],
            outline_planes: &[],
            plane_envelopes: &[],
            surface_parameters: &[],
            geometry_tables: &[],
            affected_ids: &[],
        },
        &[],
    );

    assert_eq!(transforms.len(), 2);
    assert_eq!(transforms[1].definition_id, 579);
    assert_eq!(transforms[1].feature_id, Some(579));
    assert_eq!(transforms[1].origin(), [0.0, 0.0, 1.0]);
    assert_eq!(transforms[1].u_axis(), [0.0, 1.0, 0.0]);
    assert_eq!(transforms[1].v_axis(), [-1.0, 0.0, 0.0]);
    assert_eq!(transforms[1].normal(), [0.0, 0.0, 1.0]);

    let duplicate_plane = SurfaceRow {
        offset: 51,
        ..generated_plane
    };
    let ambiguous = resolve(
        &[source, dependent],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 0.0),
                datum(4, crate::axis::Axis::Z, 0.0),
                datum(799, crate::axis::Axis::Z, 1.0),
            ],
            surface_rows: &[generated_plane, duplicate_plane],
            model_planes: &[],
            outline_planes: &[],
            plane_envelopes: &[],
            surface_parameters: &[],
            geometry_tables: &[],
            affected_ids: &[],
        },
        &[],
    );
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].definition_id, 917);
}

#[test]
fn resolves_orientation_from_an_outline_plane_carrier() {
    let definition = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(42),
            owner_feature_id: Some(42),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(2),
            sketch_plane_flip: Some(BinaryFlag::Clear),
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![4]),
            reference_plane_datum_geometry_id: Some(4),
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 100,
        }),
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 90,
    };
    let reference = OutlinePlane {
        surface_id: 4,
        origin: [0.0, 0.0, 3.0],
        normal: cadmpeg_ir::units::UnitVector3::Z_AXIS,
        u_axis: cadmpeg_ir::units::UnitVector3::X_AXIS,
        offset: 70,
    };

    let transforms = resolve(
        &[definition],
        &PlacementSources {
            datums: &[datum(2, crate::axis::Axis::X, 2.0)],
            surface_rows: &[],
            model_planes: &[],
            outline_planes: &[reference],
            plane_envelopes: &[],
            surface_parameters: &[],
            geometry_tables: &[],
            affected_ids: &[],
        },
        &[],
    );
    assert_eq!(transforms.len(), 1);
    assert_eq!(transforms[0].origin(), [2.0, 0.0, 3.0]);
    assert_eq!(transforms[0].u_axis(), [0.0, 0.0, 1.0]);
    assert_eq!(transforms[0].v_axis(), [0.0, -1.0, 0.0]);
}

#[test]
fn resolves_generated_sketch_datum_from_unique_parent_relation() {
    let definition = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(80),
            owner_feature_id: Some(40),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(42),
            sketch_plane_flip: None,
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![90]),
            reference_plane_datum_geometry_id: Some(2),
            orientation: FeatureSectionOrientation {
                section_flip: Some(BinaryFlag::Set),
                reference_type: Some(5),
                segment_id: None,
                reference_flip: Some(BinaryFlag::Clear),
            },
            dimension_ids: Vec::new(),
            offset: 100,
        }),
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 90,
    };
    let geometry_table = FeatureGeometryTable {
        feature_id: 40,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![42])),
        count: 1,
        entity_class: 87,
        offset: 20,
    };
    let parents = FeatureAffectedIds {
        feature_id: 11,
        kind: AffectedIdKind::Parents,
        ids: vec![1, 3],
        offset: 40,
    };
    let sources = PlacementSources {
        datums: &[
            datum(2, crate::axis::Axis::X, 0.0),
            datum(4, crate::axis::Axis::Y, 0.0),
        ],
        surface_rows: &[],
        model_planes: &[],
        outline_planes: &[],
        plane_envelopes: &[],
        surface_parameters: &[],
        geometry_tables: &[geometry_table],
        affected_ids: &[parents],
    };
    assert!(resolve(std::slice::from_ref(&definition), &sources, &[]).is_empty());
    let datum_entry = FeatureEntityTableEntry {
        payload: crate::feature::entity::entry_payload(0, None, None, None),
        entity_id: 42,
        prefixed: false,
        offset: 50,
        end_offset: 51,
    };
    let unrelated_table = FeatureEntityTable::new(
        11,
        29,
        vec![FeatureEntityTableEntry {
            entity_id: 43,
            ..datum_entry.clone()
        }],
        &std::collections::BTreeSet::new(),
        50,
    );
    assert!(resolve(
        std::slice::from_ref(&definition),
        &sources,
        &[unrelated_table]
    )
    .is_empty());
    let surface_table = FeatureEntityTable::new(
        11,
        29,
        vec![datum_entry.clone()],
        &std::collections::BTreeSet::from([42]),
        50,
    );
    assert!(resolve(
        std::slice::from_ref(&definition),
        &sources,
        &[surface_table]
    )
    .is_empty());
    let other_class_table = FeatureEntityTable::new(
        11,
        29,
        vec![FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(200, None, None, None),
            ..datum_entry.clone()
        }],
        &std::collections::BTreeSet::new(),
        50,
    );
    assert!(resolve(
        std::slice::from_ref(&definition),
        &sources,
        &[other_class_table]
    )
    .is_empty());
    for class in [29, 64] {
        let datum_table = FeatureEntityTable::new(
            11,
            class,
            vec![datum_entry.clone()],
            &std::collections::BTreeSet::new(),
            50,
        );
        let transforms = resolve(std::slice::from_ref(&definition), &sources, &[datum_table]);
        assert_eq!(transforms.len(), 1);
        assert_eq!(transforms[0].normal(), [0.0, -1.0, 0.0]);
        assert_eq!(transforms[0].u_axis(), [1.0, 0.0, 0.0]);
        assert_eq!(transforms[0].v_axis(), [0.0, 0.0, 1.0]);
    }
}

#[test]
fn resolves_generated_plane_from_contextually_unambiguous_envelope_axis() {
    let definition = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(80),
            owner_feature_id: Some(40),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: None,
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(42),
            sketch_plane_flip: None,
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![90]),
            reference_plane_datum_geometry_id: Some(2),
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 100,
        }),
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 90,
    };
    let geometry_table = FeatureGeometryTable {
        feature_id: 40,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![42])),
        count: 1,
        entity_class: 87,
        offset: 20,
    };
    let parents = FeatureAffectedIds {
        feature_id: 40,
        kind: AffectedIdKind::Parents,
        ids: vec![1, 3],
        offset: 40,
    };
    let row = SurfaceRow {
        id: 7,
        kind: SurfaceKind::Plane,
        feature_id: 3,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code01,
        next_surface: 0,
        offset: 50,
    };
    let envelope = PlaneEnvelopeRecord {
        surface_id: 7,
        body: Vec::new(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[Some(0.0); 2]; 2],
            corners_3d: [
                [Some(0.0), Some(-1.0), Some(3.0)],
                [Some(0.0), Some(1.0), Some(3.0)],
            ],
        },
        corner_coordinate_equal: [Some(true), Some(false), Some(true)],
        scalar_tokens: Vec::new(),
        row_offset: 50,
        offset: 60,
    };

    let datum_table = FeatureEntityTable::new(
        40,
        29,
        vec![FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(0, None, None, None),
            entity_id: 42,
            prefixed: false,
            offset: 70,
            end_offset: 71,
        }],
        &std::collections::BTreeSet::new(),
        70,
    );
    let sources = PlacementSources {
        datums: &[datum(2, crate::axis::Axis::X, 0.0)],
        surface_rows: &[row],
        model_planes: &[],
        outline_planes: &[],
        plane_envelopes: &[envelope],
        surface_parameters: &[],
        geometry_tables: &[geometry_table],
        affected_ids: &[parents],
    };
    assert!(resolve(std::slice::from_ref(&definition), &sources, &[]).is_empty());
    let transforms = resolve(&[definition], &sources, &[datum_table]);
    assert_eq!(transforms.len(), 1);
    assert_eq!(transforms[0].origin(), [0.0, 0.0, 3.0]);
    assert_eq!(transforms[0].normal(), [0.0, 0.0, 1.0]);
}

#[test]
fn resolves_section_frame_from_two_generated_arc_cylinders() {
    let segment = |external_id, center_id| FeatureSegment {
        kind: FeatureSegmentKind::Arc([0; 2]),
        directions: [None; 3],
        center_id: Some(center_id),
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: usize::try_from(external_id).expect("fixture index fits usize"),
    };
    let definition = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(917),
            owner_feature_id: Some(40),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: Some(crate::feature::definitions::test_support::with_points(
            FeatureVariableTable {
                rows_end: 0,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                offset: 100,
            },
            vec![
                FeatureSectionPoint {
                    point_id: 1,
                    u: Some(-12.5),
                    v: Some(0.0),
                },
                FeatureSectionPoint {
                    point_id: 2,
                    u: Some(12.5),
                    v: Some(0.0),
                },
            ],
        )),
        segments: Some(FeatureSegmentTable {
            declared_count: 2,
            has_elided_prototype: false,
            entity_ref: None,
            rows: (vec![segment(252, 1), segment(255, 2)])
                .into_iter()
                .map(crate::feature::segment_rows::SegmentRow::Ordinary)
                .collect(),
            offset: 110,
        }),
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: None,
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 90,
    };
    let rows = [
        SurfaceRow {
            id: 819,
            kind: SurfaceKind::Cylinder,
            feature_id: 40,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 200,
        },
        SurfaceRow {
            id: 822,
            kind: SurfaceKind::Cylinder,
            feature_id: 40,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code00,
            next_surface: 0,
            offset: 220,
        },
    ];
    let parameters = |surface_id, origin, offset| SurfaceParameterRecord {
        surface_id,
        body: Vec::new(),
        scalar_tokens: Vec::new(),
        opaque_spans: Vec::new(),
        scalar_frames: Vec::new(),
        carrier: crate::surface::SurfaceParameterCarrier::Resolved(
            crate::surface::InlineSurfaceCarrier::Cylinder {
                frame: PositionalCylinderFrame::new(
                    origin,
                    [0.0, 1.0, 0.0],
                    [1.0, 0.0, 0.0],
                    0.75,
                    Some(34.0),
                )
                .expect("valid positional cylinder frame"),
                split_bounds: None,
            },
        ),
        boundary: SurfaceBodyBoundary::CompoundClose,
        offset,
        type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
        body_offset: offset + 1,
    };
    let parameters = [
        parameters(819, [-12.5, 4.0, 0.0], 200),
        parameters(822, [12.5, 4.0, 0.0], 220),
    ];
    let entry = |entity_id, source_entity_id, offset| FeatureEntityTableEntry {
        entity_id,
        payload: crate::feature::entity::entry_payload(200, Some(source_entity_id), None, None),
        prefixed: false,
        offset,
        end_offset: offset + 1,
    };
    let tables = [FeatureEntityTable::new(
        40,
        2,
        vec![entry(819, 252, 300), entry(822, 255, 310)],
        &std::collections::BTreeSet::new(),
        290,
    )
    .with_surface_ids([819, 822])];
    let sources = PlacementSources {
        datums: &[],
        surface_rows: &rows,
        model_planes: &[],
        outline_planes: &[],
        plane_envelopes: &[],
        surface_parameters: &parameters,
        geometry_tables: &[],
        affected_ids: &[],
    };

    assert_eq!(
        generated_cylinder_section_transform(&definition, &sources, &tables),
        Some(
            FeatureSectionTransform::new(
                917,
                Some(40),
                [0.0, 4.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0],
                200
            )
            .expect("valid section frame")
        )
    );

    let mut far_divergent = parameters.clone();
    for record in &mut far_divergent {
        let crate::surface::SurfaceParameterCarrier::Resolved(
            crate::surface::InlineSurfaceCarrier::Cylinder { frame, .. },
        ) = &mut record.carrier
        else {
            panic!("cylinder frame");
        };
        let mut origin = frame.frame().origin();
        origin[0] += 1.0e12;
        *frame = PositionalCylinderFrame::new(
            origin,
            frame.frame().axis(),
            frame.frame().ref_direction(),
            frame.radius().get(),
            frame.length().map(PositiveLength::get),
        )
        .expect("valid positional cylinder frame");
    }
    let crate::surface::SurfaceParameterCarrier::Resolved(
        crate::surface::InlineSurfaceCarrier::Cylinder { frame, .. },
    ) = &mut far_divergent[1].carrier
    else {
        panic!("second cylinder frame");
    };
    *frame = PositionalCylinderFrame::new(
        frame.frame().origin(),
        [0.1, 0.99_f64.sqrt(), 0.0],
        [0.99_f64.sqrt(), -0.1, 0.0],
        frame.radius().get(),
        frame.length().map(PositiveLength::get),
    )
    .expect("valid positional cylinder frame");
    let divergent_sources = PlacementSources {
        surface_parameters: &far_divergent,
        ..sources
    };
    assert!(
        generated_cylinder_section_transform(&definition, &divergent_sources, &tables).is_none()
    );
    let mut wrong_class = tables.clone();
    wrong_class[0].entries[0].payload = crate::feature::entity::EntryPayload::Plain {
        class: crate::feature::entity::PlainClass::new(201).expect("201 is not the source class"),
    };
    assert!(generated_cylinder_section_transform(&definition, &sources, &wrong_class).is_none());
    let mut non_surface = tables;
    let last_surface_id = non_surface[0]
        .entries
        .iter()
        .rev()
        .map(|entry| entry.entity_id)
        .find(|id| non_surface[0].surface_ids().contains(id));
    if let Some(id) = last_surface_id {
        non_surface[0].unmark_surface_id(id);
    }
    assert!(generated_cylinder_section_transform(&definition, &sources, &non_surface).is_none());
}

#[test]
fn resolves_section_frame_from_complete_generated_planar_prism() {
    let line = |external_id, point_ids| FeatureSegment {
        kind: FeatureSegmentKind::Line(point_ids),
        directions: [None; 3],
        center_id: None,
        arc_orientation: None,
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id,
        body: Vec::new(),
        offset: usize::try_from(external_id).expect("fixture index fits usize"),
    };
    let definition = FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(917),
            owner_feature_id: Some(10),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: Some(crate::feature::definitions::test_support::with_points(
            FeatureVariableTable {
                rows_end: 0,
                declared_count: 0,
                entity_ref: None,
                rows: Vec::new(),
                offset: 100,
            },
            vec![
                FeatureSectionPoint {
                    point_id: 1,
                    u: Some(-20.0),
                    v: Some(-6.0),
                },
                FeatureSectionPoint {
                    point_id: 2,
                    u: Some(20.0),
                    v: Some(-6.0),
                },
                FeatureSectionPoint {
                    point_id: 3,
                    u: Some(20.0),
                    v: Some(6.0),
                },
                FeatureSectionPoint {
                    point_id: 4,
                    u: Some(-20.0),
                    v: Some(6.0),
                },
            ],
        )),
        segments: Some(FeatureSegmentTable {
            declared_count: 4,
            has_elided_prototype: false,
            entity_ref: None,
            rows: (vec![
                line(4, [1, 2]),
                line(5, [2, 3]),
                line(6, [3, 4]),
                line(7, [4, 1]),
            ])
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Ordinary)
            .collect(),
            offset: 110,
        }),
        trim_entities: None,
        trim_vertices: None,
        order_table: None,
        section_3d: None,
        dimensions: None,
        relations: None,
        saved_section: None,
        offset: 90,
    };
    let outline = |surface_id, origin, normal: [f64; 3]| OutlinePlane {
        surface_id,
        origin,
        normal: cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::from(normal))
            .expect("unit normal"),
        u_axis: if normal[0] == 1.0 {
            cadmpeg_ir::units::UnitVector3::Y_AXIS
        } else {
            cadmpeg_ir::units::UnitVector3::X_AXIS
        },
        offset: usize::try_from(surface_id).expect("fixture index fits usize"),
    };
    let outlines = [
        outline(13, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        outline(18, [0.0, 48.0, 0.0], [0.0, 1.0, 0.0]),
        outline(23, [0.0, 0.0, 6.0], [0.0, 0.0, 1.0]),
        outline(25, [20.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        outline(27, [0.0, 0.0, -6.0], [0.0, 0.0, 1.0]),
        outline(29, [-20.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let entry = |entity_id, class_id, source_entity_id| FeatureEntityTableEntry {
        payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),

        entity_id,
        prefixed: false,
        offset: usize::try_from(entity_id).expect("fixture index fits usize"),
        end_offset: usize::try_from(entity_id).expect("fixture index fits usize") + 1,
    };
    let tables = [FeatureEntityTable::new(
        10,
        79,
        vec![
            entry(13, 204, None),
            entry(18, 203, None),
            entry(23, 200, Some(4)),
            entry(25, 200, Some(5)),
            entry(27, 200, Some(6)),
            entry(29, 200, Some(7)),
        ],
        &std::collections::BTreeSet::new(),
        200,
    )
    .with_surface_ids([13, 18, 23, 25, 27, 29])];
    let sources = PlacementSources {
        datums: &[],
        surface_rows: &[],
        model_planes: &[],
        outline_planes: &outlines,
        plane_envelopes: &[],
        surface_parameters: &[],
        geometry_tables: &[],
        affected_ids: &[],
    };

    assert_eq!(
        generated_planar_section_transform(&definition, &sources, &tables),
        Some(
            FeatureSectionTransform::new(
                917,
                Some(10),
                [0.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0],
                200
            )
            .expect("valid section frame")
        )
    );

    let mut oriented_definition = definition;
    oriented_definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(999),
        sketch_plane_flip: None,
        reference_planes: crate::feature::definitions::ReferencePlanes::Named(Vec::new()),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation {
            section_flip: Some(BinaryFlag::Set),
            reference_flip: Some(BinaryFlag::Clear),
            ..FeatureSectionOrientation::default()
        },
        dimension_ids: Vec::new(),
        offset: 200,
    });
    assert_eq!(
        resolve(&[oriented_definition.clone()], &sources, &tables),
        vec![FeatureSectionTransform::new(
            917,
            Some(10),
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            200
        )
        .expect("valid section frame")]
    );

    let mut row_flipped_definition = oriented_definition.clone();
    let row_flipped_section = row_flipped_definition
        .section_3d
        .as_mut()
        .expect("test section");
    row_flipped_section.orientation.section_flip = Some(BinaryFlag::Clear);
    row_flipped_section.reference_planes =
        ReferencePlanes::Positional(vec![FeatureSectionReferencePlane {
            plane_entity_id: 1,
            reference_type: Some(5),
            external_reference_id: None,
            segment_id: None,
            sub_index: None,
            reference_flip: Some(BinaryFlag::Set),
        }]);
    assert_eq!(
        resolve(&[row_flipped_definition], &sources, &tables),
        vec![FeatureSectionTransform::new(
            917,
            Some(10),
            [0.0, 0.0, 0.0],
            [-1.0, -0.0, -0.0],
            [0.0, 0.0, 1.0],
            200
        )
        .expect("valid section frame")]
    );

    let mut doubly_flipped_definition = oriented_definition;
    doubly_flipped_definition
        .section_3d
        .as_mut()
        .expect("test section")
        .sketch_plane_flip = Some(BinaryFlag::Set);
    assert_eq!(
        resolve(&[doubly_flipped_definition], &sources, &tables),
        vec![FeatureSectionTransform::new(
            917,
            Some(10),
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            200
        )
        .expect("valid section frame")]
    );
}

#[test]
fn scan_decodes_featdefs_gsec3d_placement_references() {
    let payload = b"feat_defs_40\0\xe0\x00gsec3d_ptr\0\
        plane_id\0\x83\x01plane_flip\0\x01\
        \xe0\x00ref_planes\0\xf8\x02\xf7\x05\xf7\x81\x00\xfb\xe2\
        \xe0\x01plane_id\0\x09\
        \xe0\x01flip\0\x01\xe0\x01ref_type\0\x02\
        \xe0\x01seg_id\0\x81\x2c\xe0\x01flip_flag\0\x00\
        dim_id_tab\0\xf3\xf8\x02\x07\x81\x01"
        .to_vec();
    let data = build_prt("c", &[("FeatDefs", payload)]);
    let scan = container::scan_bytes_ok(data.clone());

    let section = scan.features.definitions[0]
        .section_3d
        .as_ref()
        .expect("gsec3d");
    assert_eq!(section.sketch_plane_entity_id, Some(769));
    assert_eq!(
        section.sketch_plane_flip,
        Some(crate::feature::definitions::BinaryFlag::Set)
    );
    assert_eq!(
        section.reference_planes.entity_ids().collect::<Vec<_>>(),
        vec![5, 256]
    );
    assert_eq!(section.reference_plane_datum_geometry_id, Some(9));
    assert_eq!(
        section.orientation.section_flip,
        Some(crate::feature::definitions::BinaryFlag::Set)
    );
    assert_eq!(section.orientation.reference_type, Some(2));
    assert_eq!(section.orientation.segment_id, Some(300));
    assert_eq!(
        section.orientation.reference_flip,
        Some(crate::feature::definitions::BinaryFlag::Clear)
    );
    assert_eq!(section.dimension_ids, vec![7, 257]);

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode");
    let sketches = &result.ir().native.namespace_any("creo").unwrap().arenas()["sketches"];
    assert_eq!(sketches.len(), 1);
    assert_eq!(sketches[0].fields().unwrap()["source_section"], "FeatDefs");
    let placement = &sketches[0].fields().unwrap()["section_3d"];
    assert_eq!(placement["sketch_plane_entity_id"], 769);
    assert_eq!(placement["sketch_plane_flip"], true);
    assert_eq!(placement["reference_plane_entity_ids"][0], 5);
    assert_eq!(placement["reference_plane_entity_ids"][1], 256);
    assert_eq!(placement["reference_plane_datum_geometry_id"], 9);
    assert_eq!(placement["orientation"]["section_flip"], true);
    assert_eq!(placement["orientation"]["reference_type"], 2);
    assert_eq!(placement["orientation"]["segment_id"], 300);
    assert_eq!(placement["orientation"]["reference_flip"], false);
    assert_eq!(placement["dimension_ids"][0], 7);
    assert_eq!(placement["dimension_ids"][1], 257);
}

#[test]
fn named_gsec3d_fields_stop_at_the_next_record() {
    let mut payload = b"feat_defs_40\0\xe0\x00gsec3d_ptr\0".to_vec();
    payload
        .extend_from_slice(b"\xe0\x00gsec3d_ptr\0plane_id\0\x83\x01\xe0\x00p_saved_result\0\xe3");
    let scan = container::scan_bytes_ok(build_prt("c", &[("FeatDefs", payload)]));

    let section = scan.features.definitions[0]
        .section_3d
        .as_ref()
        .expect("first gsec3d");
    assert_eq!(section.sketch_plane_entity_id, None);
}

#[test]
fn named_gsec3d_fields_extend_to_the_placement_close() {
    let mut payload =
        b"feat_defs_40\0\xe0\x00gsec3d_ptr\0\xe0\x00ref_planes\0\xf8\x01\xf7\x05\xfb\xe2".to_vec();
    payload.resize(payload.len() + 300, 0);
    payload
        .extend_from_slice(b"\xe0\x01plane_id\0\x09plane_id\0\x83\x01\xe0\x00p_saved_result\0\xe3");
    let scan = container::scan_bytes_ok(build_prt("c", &[("FeatDefs", payload)]));

    let section = scan.features.definitions[0]
        .section_3d
        .as_ref()
        .expect("gsec3d");
    assert_eq!(section.sketch_plane_entity_id, Some(769));
    assert_eq!(
        section.reference_planes.entity_ids().collect::<Vec<_>>(),
        vec![5]
    );
    assert_eq!(section.reference_plane_datum_geometry_id, Some(9));
}

#[test]
fn section_frame_admission_rejects_invalid_numeric_components() {
    let origin = [0.0; 3];
    let u_axis = [1.0, 0.0, 0.0];
    let v_axis = [0.0, 1.0, 0.0];
    for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        for component in 0..3 {
            let mut invalid_origin = origin;
            invalid_origin[component] = invalid;
            assert!(
                FeatureSectionTransform::new(1, None, invalid_origin, u_axis, v_axis, 0).is_none()
            );
            let mut invalid_u = u_axis;
            invalid_u[component] = invalid;
            assert!(FeatureSectionTransform::new(1, None, origin, invalid_u, v_axis, 0).is_none());
            let mut invalid_v = v_axis;
            invalid_v[component] = invalid;
            assert!(FeatureSectionTransform::new(1, None, origin, u_axis, invalid_v, 0).is_none());
        }
    }
    assert!(FeatureSectionTransform::new(1, None, origin, [0.0; 3], v_axis, 0).is_none());
    assert!(FeatureSectionTransform::new(1, None, origin, u_axis, [0.0; 3], 0).is_none());
    assert!(FeatureSectionTransform::new(1, None, origin, [2.0, 0.0, 0.0], v_axis, 0).is_none());
    assert!(FeatureSectionTransform::new(1, None, origin, u_axis, [0.0, 2.0, 0.0], 0).is_none());
    assert!(FeatureSectionTransform::new(1, None, origin, u_axis, u_axis, 0).is_none());
}

#[test]
fn section_frame_derives_normal_from_rotated_axes() {
    let diagonal = 0.5_f64.sqrt();
    let u_axis = [diagonal, -diagonal, 0.0];
    let v_axis = [0.0, 0.0, -1.0];
    let frame = FeatureSectionTransform::new(1, None, [1.0, 2.0, 3.0], u_axis, v_axis, 0)
        .expect("orthonormal frame");
    assert_eq!(
        frame.normal(),
        <[f64; 3]>::from(
            cadmpeg_ir::math::Vector3::from(u_axis).cross(cadmpeg_ir::math::Vector3::from(v_axis))
        )
    );
    assert_eq!(frame.normal(), [diagonal, diagonal, 0.0]);
}

#[test]
fn section_frame_preserves_reconstructed_frame_tolerance() {
    let u_axis = [(1.0 + EPS_PLACEMENT_GEOMETRY * 0.5).sqrt(), 0.0, 0.0];
    assert!(FeatureSectionTransform::new(1, None, [0.0; 3], u_axis, [0.0, 1.0, 0.0], 0).is_some());
    assert!(FeatureSectionTransform::new(
        1,
        None,
        [0.0; 3],
        [f64::MAX, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        0
    )
    .is_none());
}

#[test]
fn placement_reference_candidates_reject_foreign_namespaces_and_mixed_rows() {
    let row = |reference_type| FeatureSectionReferencePlane {
        plane_entity_id: 815,
        reference_type,
        external_reference_id: None,
        segment_id: Some(21),
        sub_index: None,
        reference_flip: Some(BinaryFlag::Clear),
    };
    let mut section = FeatureSection3d {
        sketch_plane_entity_id: None,
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Positional(vec![row(Some(5))]),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 0,
    };
    assert_eq!(super::unique_carrier_reference_id(&section), Some(815));
    for foreign in [Some(6), Some(21), Some(25), None] {
        section.reference_planes = ReferencePlanes::Positional(vec![row(foreign)]);
        assert_eq!(super::unique_carrier_reference_id(&section), None);
        section.reference_planes = ReferencePlanes::Positional(vec![row(Some(5)), row(foreign)]);
        assert_eq!(super::unique_carrier_reference_id(&section), None);
    }
}

#[test]
fn placement_reference_candidates_reject_unproved_qualifiers() {
    let row = FeatureSectionReferencePlane {
        plane_entity_id: 4,
        reference_type: Some(5),
        external_reference_id: None,
        segment_id: Some(0),
        sub_index: None,
        reference_flip: Some(BinaryFlag::Clear),
    };
    let mut section = FeatureSection3d {
        sketch_plane_entity_id: None,
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Positional(Vec::new()),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 0,
    };
    for qualified in [
        FeatureSectionReferencePlane {
            external_reference_id: Some(0),
            ..row.clone()
        },
        FeatureSectionReferencePlane {
            sub_index: Some(0),
            ..row.clone()
        },
    ] {
        section.reference_planes = ReferencePlanes::Positional(vec![row.clone(), qualified]);
        assert_eq!(super::unique_carrier_reference_id(&section), None);
    }
}

#[test]
fn placement_reference_candidates_keep_explicit_target_and_raw_class_identity_separate() {
    let mut section = FeatureSection3d {
        sketch_plane_entity_id: None,
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Named(vec![173]),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 0,
    };
    assert_eq!(
        section.reference_planes.entity_ids().collect::<Vec<_>>(),
        vec![173]
    );
    assert_eq!(super::unique_carrier_reference_id(&section), None);
    section.reference_plane_datum_geometry_id = Some(4);
    assert_eq!(super::unique_carrier_reference_id(&section), Some(4));
    assert_eq!(
        section.reference_planes.entity_ids().collect::<Vec<_>>(),
        vec![173]
    );
}

#[test]
fn reference_normal_places_an_asymmetric_profile_on_positive_u() {
    let mut definition = blank_definition();
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(2),
        sketch_plane_flip: Some(BinaryFlag::Clear),
        reference_planes: ReferencePlanes::Named(vec![4]),
        reference_plane_datum_geometry_id: Some(4),
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 100,
    });
    let datums = [
        datum(2, crate::axis::Axis::X, 7.0),
        datum(4, crate::axis::Axis::Z, 11.0),
    ];
    let sources = PlacementSources {
        datums: &datums,
        surface_rows: &[],
        model_planes: &[],
        outline_planes: &[],
        plane_envelopes: &[],
        surface_parameters: &[],
        geometry_tables: &[],
        affected_ids: &[],
    };
    let frames = resolve(&[definition], &sources, &[]);
    assert_eq!(frames.len(), 1);
    let frame = &frames[0];
    assert_eq!(frame.u_axis(), [0.0, 0.0, 1.0]);
    assert_eq!(frame.v_axis(), [0.0, -1.0, 0.0]);
    assert_eq!(frame.normal(), [1.0, 0.0, 0.0]);
    let profile = [[1.0, 2.0], [6.0, 2.0], [3.0, 5.0], [1.0, 2.0]];
    let placed = profile.map(|point| {
        std::array::from_fn::<_, 3, _>(|axis| {
            frame.origin()[axis] + point[0] * frame.u_axis()[axis] + point[1] * frame.v_axis()[axis]
        })
    });
    assert_eq!(
        placed,
        [
            [7.0, -2.0, 12.0],
            [7.0, -2.0, 17.0],
            [7.0, -5.0, 14.0],
            [7.0, -2.0, 12.0]
        ]
    );
}

#[test]
fn complete_saved_section_frame_keeps_its_axes_with_reference_flips() {
    for flip in [0, 1] {
        let mut payload = b"feat_defs_40\0\xe0\x00gsec3d_ptr\0\
            plane_id\0\x09plane_flip\0"
            .to_vec();
        payload.push(flip);
        payload.extend_from_slice(
            b"\xe0\x01flip\0\x01\
            \xe0\x00p_saved_result\0\xe0\x02local_sys\0\xf9\x04\x03\
            \x0f\x18\xe6\x0f\x18\x10\x18\xe6\
            \xe0\x00rigid_data\0",
        );
        let scan = container::scan_bytes_ok(build_prt("c", &[("FeatDefs", payload)]));
        let mut definition = scan
            .features
            .definitions
            .first()
            .expect("definition")
            .clone();
        definition.identity = blank_definition().identity;
        let sources = PlacementSources {
            datums: &[],
            surface_rows: &[],
            model_planes: &[],
            outline_planes: &[],
            plane_envelopes: &[],
            surface_parameters: &[],
            geometry_tables: &[],
            affected_ids: &[],
        };
        let section = definition.section_3d.as_ref().expect("section");
        assert_eq!(
            section.sketch_plane_flip,
            Some(if flip == 0 {
                BinaryFlag::Clear
            } else {
                BinaryFlag::Set
            })
        );
        let expected = FeatureSectionTransform::new(
            definition.identity.id(),
            definition.identity.owner_feature_id(),
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            section.offset,
        )
        .expect("right-handed frame");
        assert_eq!(
            resolve(&[definition.clone()], &sources, &[]),
            vec![expected]
        );
        let frame = definition.parameter_frames.first().expect("frame").clone();
        definition.parameter_frames.push(frame);
        assert!(resolve(&[definition], &sources, &[]).is_empty());
    }
}

#[test]
fn left_handed_saved_section_frame_falls_back_to_reconstruction() {
    let payload = b"feat_defs_40\0\xe0\x00gsec3d_ptr\0\
        plane_id\0\x09plane_flip\0\x01\xe0\x01flip\0\x01\
        \xe0\x00p_saved_result\0\xe0\x02local_sys\0\xf9\x04\x03\
        \xe4\x0f\x0f\x0f\x0f\x0d\x0f\x0d\x0f\x0f\x0f\x0f\
        \xe0\x00rigid_data\0"
        .to_vec();
    let scan = container::scan_bytes_ok(build_prt("c", &[("FeatDefs", payload)]));
    let mut definition = scan
        .features
        .definitions
        .first()
        .expect("definition")
        .clone();
    definition.identity = blank_definition().identity;
    let frame = definition.parameter_frames.first().expect("frame");
    assert_eq!(
        frame
            .decoded_values
            .expect("decoded left-handed frame")
            .get(),
        [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0]
    );
    let section = definition.section_3d.as_ref().expect("section");
    assert!(super::complete_section_frame(&definition, section).is_none());
    let stored_axes = FeatureSectionTransform::new(
        definition.identity.id(),
        definition.identity.owner_feature_id(),
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        section.offset,
    )
    .expect("stored in-plane axes");
    let sources = PlacementSources {
        datums: &[],
        surface_rows: &[],
        model_planes: &[],
        outline_planes: &[],
        plane_envelopes: &[],
        surface_parameters: &[],
        geometry_tables: &[],
        affected_ids: &[],
    };
    let resolved = resolve(&[definition], &sources, &[]);
    let [fallback] = resolved.as_slice() else {
        panic!("reconstructed section frame");
    };
    assert_ne!(fallback, &stored_axes);
    assert_eq!(fallback.u_axis(), [1.0, 0.0, 0.0]);
    assert_eq!(fallback.v_axis(), [0.0, 0.0, 1.0]);
    assert_eq!(fallback.normal(), [0.0, -1.0, 0.0]);
}
