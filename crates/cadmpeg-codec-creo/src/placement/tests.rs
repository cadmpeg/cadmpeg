// SPDX-License-Identifier: Apache-2.0
use crate::test_support::blank_definition;
use crate::test_support::positional_cylinder_frame;
use crate::test_support::surface_row;

use crate::test_support::build_prt;
use cadmpeg_ir::scalar::PositiveLength;

use crate::container::{self};

use super::{
    generated_cylinder_section_transform, generated_planar_section_transform,
    generated_planar_table_shape, plane_equation, resolve, FeatureSectionTransform,
    PlacementSources,
};
use crate::datum::DatumPlaneRecord;
use crate::feature::definitions::ReferencePlanes;
use crate::feature::definitions::{
    BinaryFlag, FeatureDefinition, FeatureParameterFrameKind, FeatureParameterFrameOwner,
    FeatureSegmentKind,
};
use crate::feature::entity::FeatureEntityTable;
use crate::surface::{OutlinePlane, PlaneLocalSystem, SurfaceKind, SurfaceRow};
use crate::vecmath::normalize;

use crate::feature::definitions::FeatureVariableTable;
use crate::feature::definitions::{
    FeatureParameterFrame, FeatureSection3d, FeatureSectionOrientation, FeatureSectionPoint,
    FeatureSectionReferencePlane, FeatureSegment, FeatureSegmentTable,
};
use crate::feature::entity::FeatureEntityTableEntry;
use crate::surface::SurfaceParameterRecord;

const NO_SOURCES: PlacementSources<'static> = PlacementSources {
    feature_rows: &[],
    datums: &[],
    surface_rows: &[],
    model_planes: &[],
    outline_planes: &[],
    plane_envelopes: &[],
    surface_parameters: &[],
    geometry_tables: &[],
    affected_ids: &[],
};

fn positional_reference(
    plane_entity_id: u32,
    segment_id: u32,
    reference_flip: BinaryFlag,
) -> FeatureSectionReferencePlane {
    FeatureSectionReferencePlane {
        plane_entity_id,
        reference_type: Some(5),
        external_reference_id: None,
        segment_id: Some(segment_id),
        sub_index: None,
        reference_flip: Some(reference_flip),
        line: None,
    }
}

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

fn finite_frame(values: [f64; 12]) -> cadmpeg_ir::scalar::FiniteVector<12> {
    cadmpeg_ir::scalar::FiniteVector::new(values).expect("finite frame fixture")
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
        plane_equation(
            7,
            &PlacementSources {
                datums: &[datum(7, crate::axis::Axis::Y, 2.0)],
                model_planes: &[model],
                ..NO_SOURCES
            }
        ),
        None
    );

    let outline = OutlinePlane {
        surface_id: 7,
        origin: [0.0, 2.0, 0.0],
        u_axis: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
        normal: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
        offset: 12,
    };
    assert_eq!(
        plane_equation(
            7,
            &PlacementSources {
                datums: &[datum(7, crate::axis::Axis::Y, 2.0)],
                outline_planes: &[outline],
                ..NO_SOURCES
            }
        ),
        None
    );
}

#[test]
fn resolves_perpendicular_datum_frame() {
    let definition = FeatureDefinition {
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(2),
            sketch_plane_flip: Some(BinaryFlag::Clear),
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![3, 4]),
            reference_plane_datum_geometry_id: Some(4),
            orientation: FeatureSectionOrientation::default(),
            dimension_ids: Vec::new(),
            offset: 100,
        }),
        offset: 90,
        ..blank_definition(42, Some(42))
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
                ..NO_SOURCES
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
    let mut definition = blank_definition(42, Some(42));
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(2),
        sketch_plane_flip: Some(BinaryFlag::Clear),
        reference_planes: ReferencePlanes::Positional(vec![
            positional_reference(3, 3, BinaryFlag::Clear),
            positional_reference(4, 4, BinaryFlag::Set),
        ]),
        offset: 100,
        ..crate::test_support::blank_section()
    });

    let transforms = resolve(
        &[definition],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 2.0),
                datum(3, crate::axis::Axis::X, 1.0),
                datum(4, crate::axis::Axis::Z, 3.0),
            ],
            ..NO_SOURCES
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
    let mut definition = blank_definition(42, Some(42));
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(2),
        sketch_plane_flip: Some(BinaryFlag::Clear),
        reference_planes: ReferencePlanes::Positional(vec![
            positional_reference(4, 4, BinaryFlag::Clear),
            positional_reference(4, 5, BinaryFlag::Set),
        ]),
        offset: 100,
        ..crate::test_support::blank_section()
    });

    assert!(resolve(
        &[definition],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 2.0),
                datum(3, crate::axis::Axis::X, 1.0),
                datum(4, crate::axis::Axis::Z, 3.0),
            ],
            ..NO_SOURCES
        },
        &[],
    )
    .is_empty());
}

#[test]
fn a_section_without_one_reference_row_takes_its_own_frame() {
    let mut definition = blank_definition(42, Some(42));
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(2),
        reference_planes: ReferencePlanes::Positional(vec![
            positional_reference(4, 4, BinaryFlag::Clear),
            positional_reference(4, 5, BinaryFlag::Set),
        ]),
        offset: 100,
        ..crate::test_support::blank_section()
    });
    definition.parameter_frames = vec![FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::SectionLocation,
        body: Vec::new(),
        decoded_values: Some(finite_frame([
            0.0, 0.6, 0.8, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 7.0, -11.0, 13.0,
        ])),
        offset: 1,
    }];
    let transforms = resolve(
        &[definition],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 2.0),
                datum(4, crate::axis::Axis::Z, 3.0),
            ],
            ..NO_SOURCES
        },
        &[],
    );
    assert_eq!(transforms.len(), 1);
    assert_eq!(transforms[0].origin(), [7.0, -11.0, 13.0]);
}

#[test]
fn a_parent_plane_stated_twice_with_opposite_normals_is_one_plane() {
    let face = |x| OutlinePlane {
        surface_id: 50,
        origin: [x, 0.0, 0.0],
        u_axis: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
        normal: cadmpeg_ir::scalar::UnitVector3::X_AXIS.reversed(),
        offset: 12,
    };
    let table = FeatureEntityTable::new(
        20,
        29,
        vec![FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(0, None, None, None),
            entity_id: 90,
            prefixed: false,
            offset: 1,
            end_offset: 2,
        }],
        &std::collections::BTreeSet::new(),
        0,
    );
    assert_eq!(table.single_generated_datum(), Some(90));
    let equation = |face: OutlinePlane| {
        super::generated_datum_plane_equation(
            90,
            4,
            [0.0, 0.0, 1.0],
            &PlacementSources {
                datums: &[
                    datum(2, crate::axis::Axis::X, 2.0),
                    datum(4, crate::axis::Axis::Z, 3.0),
                ],
                surface_rows: &[surface_row(50, SurfaceKind::Plane, 1, 200)],
                outline_planes: &[face],
                geometry_tables: &[crate::feature::rows::FeatureGeometryTable {
                    feature_id: 20,
                    kind: crate::feature::rows::FeatureGeometryTableKind::DatumIds(Some(vec![90])),
                    count: 1,
                    entity_class: 0,
                    offset: 0,
                }],
                affected_ids: &[crate::feature::rows::FeatureAffectedIds {
                    feature_id: 20,
                    kind: crate::feature::rows::AffectedIdKind::Parents,
                    ids: vec![3, 1],
                    offset: 0,
                }],
                ..NO_SOURCES
            },
            std::slice::from_ref(&table),
        )
    };
    let stated = equation(face(2.0)).expect("the datum and the face state one plane");
    assert_eq!((stated.normal, stated.offset), ([1.0, 0.0, 0.0], 2.0));
    assert!(equation(face(5.0)).is_none());
}

#[test]
fn a_box_with_an_undecided_axis_holds_no_plane() {
    let held = |second| crate::surface::sole_held_axis([Some(true), second, Some(false)]);
    assert_eq!(held(Some(false)), Some(0));
    assert_eq!(held(None), None);
    assert_eq!(held(Some(true)), None);
}

#[test]
fn parallel_reference_uses_only_a_unique_valid_owned_local_frame() {
    let mut definition = blank_definition(42, Some(42));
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
        ..NO_SOURCES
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
fn resolves_oblique_reference_from_an_earlier_extruded_line() {
    let source = FeatureDefinition {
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
            offset: 20,
            ..crate::test_support::segment_table(vec![FeatureSegment {
                construction: false,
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
        }),
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(2),
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![4]),
            reference_plane_datum_geometry_id: Some(4),
            offset: 30,
            ..crate::test_support::blank_section()
        }),
        offset: 5,
        ..blank_definition(917, Some(40))
    };
    let dependent = FeatureDefinition {
        section_3d: Some(FeatureSection3d {
            sketch_plane_entity_id: Some(799),
            reference_planes: crate::feature::definitions::ReferencePlanes::Named(vec![43]),
            reference_plane_datum_geometry_id: Some(43),
            offset: 40,
            ..crate::test_support::blank_section()
        }),
        offset: 35,
        ..blank_definition(579, Some(579))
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
            ..NO_SOURCES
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

    let stored_first = resolve(
        &[dependent.clone(), source.clone()],
        &PlacementSources {
            datums: &[
                datum(2, crate::axis::Axis::X, 0.0),
                datum(4, crate::axis::Axis::Z, 0.0),
                datum(799, crate::axis::Axis::Z, 1.0),
            ],
            surface_rows: std::slice::from_ref(&generated_plane),
            ..NO_SOURCES
        },
        &[],
    );
    assert_eq!(stored_first, transforms, "the stored order does not matter");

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
            ..NO_SOURCES
        },
        &[],
    );
    assert_eq!(ambiguous.len(), 1);
    assert_eq!(ambiguous[0].definition_id, 917);
}

#[test]
fn resolves_section_frame_from_two_generated_arc_cylinders() {
    let segment = |external_id, center_id| FeatureSegment {
        construction: false,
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
            offset: 110,
            ..crate::test_support::segment_table(vec![segment(252, 1), segment(255, 2)])
        }),
        offset: 90,
        ..blank_definition(917, Some(40))
    };
    let rows = [
        surface_row(819, SurfaceKind::Cylinder, 40, 200),
        surface_row(822, SurfaceKind::Cylinder, 40, 220),
    ];
    let parameters = |surface_id, origin, offset| SurfaceParameterRecord {
        body_offset: offset + 1,
        ..crate::test_support::resolved_surface_parameters(
            surface_id,
            offset,
            crate::surface::InlineSurfaceCarrier::Cylinder {
                frame: positional_cylinder_frame(
                    origin,
                    [0.0, 1.0, 0.0],
                    [1.0, 0.0, 0.0],
                    0.75,
                    Some(34.0),
                ),
                split_bounds: None,
            },
        )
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
        surface_rows: &rows,
        surface_parameters: &parameters,
        ..NO_SOURCES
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
        *frame = positional_cylinder_frame(
            origin,
            frame.frame().axis(),
            frame.frame().ref_direction(),
            frame.radius().get(),
            frame.length().map(PositiveLength::get),
        );
    }
    let crate::surface::SurfaceParameterCarrier::Resolved(
        crate::surface::InlineSurfaceCarrier::Cylinder { frame, .. },
    ) = &mut far_divergent[1].carrier
    else {
        panic!("second cylinder frame");
    };
    *frame = positional_cylinder_frame(
        frame.frame().origin(),
        [0.1, 0.99_f64.sqrt(), 0.0],
        [0.99_f64.sqrt(), -0.1, 0.0],
        frame.radius().get(),
        frame.length().map(PositiveLength::get),
    );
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
        construction: false,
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
            offset: 110,
            ..crate::test_support::segment_table(vec![
                line(4, [1, 2]),
                line(5, [2, 3]),
                line(6, [3, 4]),
                line(7, [4, 1]),
            ])
        }),
        offset: 90,
        ..blank_definition(917, Some(10))
    };
    let outline = |surface_id, origin, normal: [f64; 3]| OutlinePlane {
        surface_id,
        origin,
        normal: cadmpeg_ir::scalar::UnitVector3::new(cadmpeg_ir::math::Vector3::from(normal))
            .expect("unit normal"),
        u_axis: if normal[0] == 1.0 {
            cadmpeg_ir::scalar::UnitVector3::Y_AXIS
        } else {
            cadmpeg_ir::scalar::UnitVector3::X_AXIS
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
        outline_planes: &outlines,
        ..NO_SOURCES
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
        orientation: FeatureSectionOrientation {
            section_flip: Some(BinaryFlag::Set),
            reference_flip: Some(BinaryFlag::Clear),
            ..FeatureSectionOrientation::default()
        },
        offset: 200,
        ..crate::test_support::blank_section()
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
            line: None,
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

    let mut unselected_plane_definition = oriented_definition.clone();
    unselected_plane_definition
        .section_3d
        .as_mut()
        .expect("test section")
        .sketch_plane_entity_id = None;
    assert_eq!(
        resolve(&[unselected_plane_definition], &sources, &tables),
        resolve(&[oriented_definition.clone()], &sources, &tables),
    );

    let reference_row = FeatureSectionReferencePlane {
        plane_entity_id: 1,
        reference_type: Some(5),
        external_reference_id: None,
        segment_id: None,
        sub_index: None,
        reference_flip: Some(BinaryFlag::Clear),
        line: None,
    };
    let mut repeated_reference_definition = oriented_definition.clone();
    let repeated_reference_section = repeated_reference_definition
        .section_3d
        .as_mut()
        .expect("test section");
    repeated_reference_section.sketch_plane_entity_id = Some(18);
    repeated_reference_section.reference_plane_datum_geometry_id = Some(25);
    repeated_reference_section.reference_planes = ReferencePlanes::Positional(vec![
        FeatureSectionReferencePlane {
            plane_entity_id: 25,
            ..reference_row.clone()
        },
        FeatureSectionReferencePlane {
            plane_entity_id: 25,
            ..reference_row
        },
    ]);
    assert_eq!(
        resolve(&[repeated_reference_definition], &sources, &tables),
        resolve(&[oriented_definition.clone()], &sources, &tables),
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
    definition.identity = blank_definition(42, Some(42)).identity;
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
    let sources = NO_SOURCES;
    let resolved = resolve(&[definition], &sources, &[]);
    let [fallback] = resolved.as_slice() else {
        panic!("reconstructed section frame");
    };
    assert_ne!(fallback, &stored_axes);
    assert_eq!(fallback.u_axis(), [1.0, 0.0, 0.0]);
    assert_eq!(fallback.v_axis(), [0.0, 0.0, 1.0]);
    assert_eq!(fallback.normal(), [0.0, -1.0, 0.0]);
}

#[test]
fn zero_offset_standard_section_plane_equation_rejects_mixed_nonzero_offset_row() {
    let header = b"place_instruction_ptrs\0\xf8\x02\xf7\x42\xfb\xe2";
    // Row 1: kind 20127, exact zero offset (0x18), null dim/ref, g1 = 5, null g2, m1=0, m2=0.
    let zero_row: &[u8] = &[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0x18, 0xf6, 0xf6, 0x05, 0xf6, 0x00, 0x00,
    ];
    // Row 2: same except non-zero offset 5.0 (0x2f 0x14 0x00).
    let nonzero_row: &[u8] = &[
        0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0x2f, 0x14, 0x00, 0xf6, 0xf6, 0x05, 0xf6,
        0x00, 0x00,
    ];
    // Row 3: undecodable scalar offset (0xff).
    let unread_row: &[u8] = &[0xf1, 0xf7, 0x42, 0xe3, 0xea, 0x9f, 0x4e, 0x00, 0xff];
    let entry = |entity_id, class_id| FeatureEntityTableEntry {
        payload: crate::feature::entity::entry_payload(class_id, None, None, None),
        entity_id,
        prefixed: false,
        offset: usize::try_from(entity_id).expect("small fixture ID"),
        end_offset: usize::try_from(entity_id).expect("small fixture ID") + 1,
    };
    let entity_tables = [FeatureEntityTable::new(
        42,
        79,
        vec![
            entry(13, 204),
            entry(18, 203),
            entry(23, 200),
            entry(24, 200),
        ],
        &std::collections::BTreeSet::new(),
        200,
    )];
    let geometry_tables = [crate::feature::rows::FeatureGeometryTable {
        feature_id: 42,
        kind: crate::feature::rows::FeatureGeometryTableKind::DatumIds(Some(vec![7])),
        count: 1,
        entity_class: 0,
        offset: 0,
    }];
    let cap_plane = PlaneLocalSystem {
        surface_id: 18,
        body: Vec::new(),
        slots: [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 10.0].map(Some),
        layout: Some(crate::scalar::PlaneSupportFrameLayout::DirectNormalTriples),
        classification: crate::surface::LocalSystemClassification::Unclassified,
        row_offset: 10,
        offset: 11,
    };
    let datums = [datum(19, crate::axis::Axis::Z, 0.0)];
    let sources = PlacementSources {
        geometry_tables: &geometry_tables,
        model_planes: &[cap_plane],
        datums: &datums,
        ..NO_SOURCES
    };
    let section = FeatureSection3d {
        sketch_plane_entity_id: Some(7),
        ..crate::test_support::blank_section()
    };
    let reference = super::SignedPlaneEquation {
        normal: [0.0, 1.0, 0.0],
        offset: 0.0,
    };
    let mut only_zero = header.to_vec();
    only_zero.extend_from_slice(zero_row);
    let mut def = blank_definition(42, Some(42));
    def.body = only_zero;
    assert!(super::zero_offset_standard_section_plane_equation(
        &def,
        &section,
        5,
        reference,
        &sources,
        &entity_tables,
    )
    .is_some());

    for extra in [nonzero_row, unread_row] {
        let mut mixed = header.to_vec();
        mixed.extend_from_slice(zero_row);
        mixed.extend_from_slice(extra);
        def.body = mixed;
        assert!(super::zero_offset_standard_section_plane_equation(
            &def,
            &section,
            5,
            reference,
            &sources,
            &entity_tables,
        )
        .is_none());
    }
}

#[test]
fn the_box_of_a_face_with_a_matrix_column_frame_holds_no_plane() {
    let envelope = crate::surface::PlaneEnvelopeRecord {
        surface_id: 18,
        body: Vec::new(),
        envelope: crate::surface::PlaneEnvelope::Standard {
            bounds_2d: [[None; 2]; 2],
            corners_3d: [
                [Some(-2.0), Some(8.0), Some(-3.0)],
                [Some(2.0), Some(8.0), Some(3.0)],
            ],
        },
        corner_coordinate_equal: [Some(false), Some(true), Some(false)],
        scalar_tokens: Vec::new(),
        row_offset: 10,
        offset: 11,
    };
    let oblique = PlaneLocalSystem {
        surface_id: 18,
        body: Vec::new(),
        slots: [0.6, 0.0, 0.8, 0.0, 1.0, 0.0, -0.8, 0.0, 0.6, 3.0, 4.0, 8.0].map(Some),
        layout: Some(crate::scalar::PlaneSupportFrameLayout::RotationColumns),
        classification: crate::surface::LocalSystemClassification::Unclassified,
        row_offset: 10,
        offset: 11,
    };
    assert!(crate::surface::uses_matrix_column_frame(&oblique));
    let datums = [datum(18, crate::axis::Axis::Y, 8.0)];
    let envelopes = [envelope];
    let boxed = PlacementSources {
        plane_envelopes: &envelopes,
        ..NO_SOURCES
    };
    assert_eq!(super::surface_plane_equations(18, &boxed).len(), 1);
    let models = [oblique];
    let framed = PlacementSources {
        datums: &datums,
        model_planes: &models,
        ..boxed
    };
    assert!(super::surface_plane_equations(18, &framed).is_empty());
}
