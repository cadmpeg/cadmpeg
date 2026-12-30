// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;

fn empty_section_scan() -> crate::container::ContainerScan<'static> {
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
            section_3d: None,
            dimensions: None,
            relations: None,
            saved_section: Some(crate::feature::definitions::FeatureSavedSection {
                entities: Vec::new(),
                offset: 0,
            }),
            offset: 0,
        });
    scan
}

#[test]
fn empty_section_transfer_preserves_the_section() {
    let scan = empty_section_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| {
        super::transfer_sketches(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut carriers,
        )
    })
    .expect("transfer the sketches");
    let [section] = carriers.sections() else {
        panic!("one section expected");
    };
    assert_eq!(section.id.as_str(), "creo:model:sketch#7");
    assert!(carriers.features().is_empty());
}

#[test]
fn a_saved_spline_without_a_unique_identifier_is_one_section_curve() {
    let spline = |entity_id, offset| {
        crate::feature::definitions::FeatureSavedEntity::Spline(
            crate::feature::definitions::FeatureSavedSpline {
                entity_id,
                declared_point_count: Some(2),
                interpolation_points: vec![[2.0, 0.0, 0.0], [2.0, 1.0, 0.0]],
                interpolation_points_body: Vec::new(),
                endpoint_tangents: Some(crate::feature::definitions::DecodedField {
                    value: [[0.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
                    body: Vec::new(),
                }),
                parameters: Some(crate::feature::definitions::DecodedField {
                    value: vec![0.0, 1.0],
                    body: Vec::new(),
                }),
                offset,
            },
        )
    };
    let mut scan = empty_section_scan();
    scan.features.definitions[0]
        .saved_section
        .as_mut()
        .expect("saved section")
        .entities = vec![spline(None, 10), spline(Some(4), 20), spline(Some(4), 30)];
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| {
        super::transfer_sketches(
            ctx,
            &scan,
            &mut cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut carriers,
        )
    })
    .expect("transfer the sketches");
    let [section] = carriers.sections() else {
        panic!("one section expected");
    };
    assert_eq!(
        section
            .curves
            .iter()
            .map(|curve| curve.stored.id.as_str())
            .collect::<Vec<_>>(),
        [
            "creo:featdefs:saved_spline#7:saved:offset:10",
            "creo:featdefs:saved_spline#7:saved:offset:20",
            "creo:featdefs:saved_spline#7:saved:offset:30",
        ]
    );
}

#[test]
fn an_incomplete_saved_spline_of_an_unplaced_section_is_reported() {
    let mut scan = empty_section_scan();
    scan.features.definitions[0]
        .saved_section
        .as_mut()
        .expect("saved section")
        .entities = vec![crate::feature::definitions::FeatureSavedEntity::Spline(
        crate::feature::definitions::FeatureSavedSpline {
            entity_id: Some(4),
            declared_point_count: Some(5),
            interpolation_points: [0.0, 1.0, 2.0, 3.0].map(|u| [u, u * u, 0.0]).to_vec(),
            interpolation_points_body: Vec::new(),
            endpoint_tangents: None,
            parameters: None,
            offset: 10,
        },
    )];
    assert!(scan.features.section_transforms.is_empty());
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::transfer_sketches(
            ctx,
            &scan,
            &mut cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer the sketches");
    let code = crate::loss::CreoLossCode::SectionSplineUnresolved.kind();
    assert_eq!(losses.iter().filter(|loss| loss.code == code).count(), 1);
}

fn equation_scan() -> (crate::container::ContainerScan<'static>, usize) {
    let mut scan = empty_section_scan();
    let definition = &mut scan.features.definitions[0];
    definition.offset = 1000;
    definition.saved_section = None;
    definition.body = vec![0; 20];
    definition.body.extend_from_slice(b"eqtn_arr\0\xf2\xf8\x02\xf7\x80\x9f\xfb\xe2\xe0\x01id\0\x00\xe0\x05fcn_id\0\x02\xe0\x08arg_arr\0\xf8\x02\x11\x12\xe0\x01aux_data\0\xf6\xf1\xf7\x80\x9f\xe2");
    let row_start = definition.body.len();
    definition
        .body
        .extend_from_slice(b"\x01\x04\x11\x12\xf6\xf2\xf7\x39\x99\x88\xe0\x02scale\0\x99\x88");
    (scan, row_start)
}

#[test]
fn native_equation_row_uses_definition_source_base() {
    let (scan, row_start) = equation_scan();
    crate::decode::with_service_context(|ctx| {
        let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
        let records =
            crate::decode::records::sketch_records(ctx, &scan, &mut carriers).expect("records");
        let record = json::to_value(&records[0]).expect("native record");
        assert_eq!(record["equations"].as_array().expect("equations").len(), 1);
        assert_eq!(record["equations"][0]["offset"], 1000 + row_start);
    });
}

#[test]
fn equation_annotation_uses_definition_source_base() {
    let (scan, row_start) = equation_scan();
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    crate::decode::with_service_context(|ctx| {
        super::transfer_sketches(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer");
    let annotations = annotations.build();
    let equations = annotations
        .provenance
        .values()
        .filter(|note| note.tag.as_deref() == Some("section_native_equation_constraint"))
        .collect::<Vec<_>>();
    assert_eq!(equations.len(), 1);
    assert_eq!(
        equations[0].offset,
        Some(cadmpeg_core::decode::u64_from_index(1000 + row_start))
    );
}

#[test]
fn definition_body_position_refuses_out_of_bounds_and_source_overflow() {
    let (mut scan, _) = equation_scan();
    let definition = &mut scan.features.definitions[0];
    assert!(matches!(
        definition.body_position(definition.body.len()),
        Err(CodecError::Malformed(_))
    ));
    definition.offset = usize::MAX;
    assert!(matches!(
        definition.body_position(1).expect("body position").source(),
        Err(CodecError::Malformed(_))
    ));
}

fn retained_circle_scan() -> crate::container::ContainerScan<'static> {
    let mut scan = empty_section_scan();
    let definition = &mut scan.features.definitions[0];
    definition.identity = crate::feature::definitions::DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(917),
        owner_feature_id: Some(7),
    };
    definition.saved_section = None;
    definition.segments = Some(crate::feature::definitions::FeatureSegmentTable {
        declared_count: 1,
        entity_ref: None,
        rows: std::iter::once(crate::feature::segment_rows::SegmentRow::Circle(
            crate::feature::definitions::FeatureCircleSegment {
                construction: false,
                center_id: 0,
                radius_ref: 0,
                external_id: 11,
                offset: 0,
            },
        ))
        .collect(),
        offset: 0,
    });
    let entry =
        |entity_id, class_id, source_entity_id| crate::feature::entity::FeatureEntityTableEntry {
            payload: crate::feature::entity::entry_payload(class_id, source_entity_id, None, None),
            entity_id,
            prefixed: false,
            offset: 0,
            end_offset: 0,
        };
    scan.features.entity_tables.push(
        crate::feature::entity::FeatureEntityTable::new(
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
        .with_surface_ids([29, 30, 32]),
    );
    for (id, kind) in [
        (29, crate::surface::SurfaceKind::Plane),
        (30, crate::surface::SurfaceKind::Plane),
        (32, crate::surface::SurfaceKind::Cylinder),
    ] {
        scan.surfaces.rows.push(crate::surface::SurfaceRow {
            id,
            kind,
            feature_id: 7,
            reversed: false,
            boundary_type: crate::surface::BoundaryType::Code01,
            next_surface: 0,
            offset: 0,
        });
    }
    scan
}

fn assert_retained_circle_is_the_profile(scan: &crate::container::ContainerScan<'_>) {
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::transfer_sketches(
            ctx,
            scan,
            &mut cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut carriers,
        )
    })
    .expect("transfer the sketches");
    let [section] = carriers.sections() else {
        panic!("one section expected");
    };
    let circle = section
        .curves
        .iter()
        .find(|curve| curve.stored.id.as_str().ends_with(":11"))
        .expect("circle 11");
    assert_eq!(circle.stored.construction, Some(false));
    assert!(section
        .profiles
        .iter()
        .flatten()
        .any(|used| used.entity == circle.stored.id));
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::FeatureSweepProfileInferred.kind()));
}

#[test]
fn a_solved_retained_table_circle_is_the_profile() {
    let mut scan = retained_circle_scan();
    let row = |variable_type, value| crate::feature::definitions::FeatureVariableRow {
        variable_type,
        key: 0,
        value: crate::feature::definitions::ScalarLane::Value(value),
        value_body: Vec::new(),
        guess: crate::feature::definitions::ScalarLane::Undefined,
        guess_body: Vec::new(),
        known: None,
        homogeneity: None,
        uvar_id: None,
        offset: 0,
    };
    scan.features.definitions[0].variables =
        Some(crate::feature::definitions::FeatureVariableTable {
            declared_count: 3,
            entity_ref: None,
            rows: vec![
                row(crate::feature::definitions::VariableType::U, 0.0),
                row(crate::feature::definitions::VariableType::V, 0.0),
                row(crate::feature::definitions::VariableType::Radius, 2.0),
            ],
            rows_end: 0,
            offset: 0,
        });
    assert_retained_circle_is_the_profile(&scan);
}

#[test]
fn a_saved_retained_table_circle_is_the_profile() {
    let mut scan = retained_circle_scan();
    let definition = &mut scan.features.definitions[0];
    definition.order_table = Some(crate::feature::definitions::FeatureOrderTable {
        declared_count: 1,
        entity_ref: None,
        rows: vec![crate::feature::definitions::FeatureOrderRow {
            external_id: 11,
            internal_id: 1,
            bitmask: 0,
            offset: 0,
        }],
        offset: 0,
    });
    definition.saved_section = Some(crate::feature::definitions::FeatureSavedSection {
        entities: vec![crate::feature::definitions::FeatureSavedEntity::Circle(
            crate::feature::definitions::FeatureSavedCircle {
                entity_id: 1,
                center: [Some(0.0), Some(0.0), Some(0.0)],
                radius: Some(2.0),
                body: Vec::new(),
                offset: 0,
            },
        )],
        offset: 0,
    });
    assert_retained_circle_is_the_profile(&scan);
}

#[test]
fn dropped_duplicate_relation_constraint_emits_a_loss_note() {
    let mut scan = empty_section_scan();
    let definition = &mut scan.features.definitions[0];
    definition.saved_section = None;
    let relation = |offset| crate::feature::definitions::FeatureRelation {
        relation_id: 1,
        used: 1,
        operands: Vec::new(),
        operand_vectors: None,
        sign: 1,
        dimension_id: None,
        relation_type: 1,
        body: Vec::new(),
        offset,
    };
    definition.relations = Some(crate::feature::definitions::FeatureRelationTable {
        declared_count: 2,
        entity_ref: None,
        rows: vec![relation(10), relation(20)],
        rows_end: Some(30),
        skamps: None,
        triples: None,
        offset: 0,
    });
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::transfer_sketches(
            ctx,
            &scan,
            &mut cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer the sketches");
    assert!(
        !losses.is_empty(),
        "expected a loss note when duplicate relation constraints are dropped"
    );
}

/// The curves of a repeated section whose unnamed `segtab` has `first_row` as
/// its only row. The section has the points 0 `(0, 2)`, 1 `(2, 0)`, and 2
/// `(0, 0)`, and the radius 0 has the value 2.
fn first_unnamed_row_curves(first_row: &[u8]) -> Vec<crate::decode::section::SectionEntity> {
    let mut payload = b"\xe3S2D0007\0\xf8\x01\xf7\x4d\xfb\xe2\xf7\x4e".to_vec();
    payload.extend_from_slice(first_row);
    payload.extend_from_slice(b"\xf1\xf7\x1b\xe3\xe2\x00\xf6\xf2\xf7\x4d\xe2");
    let (_, mut repeated) =
        crate::feature::definitions::definitions_and_positional_replays(&payload)
            .expect("one repeated section");
    assert_eq!(repeated.len(), 1);

    let mut scan = empty_section_scan();
    let definition = &mut scan.features.definitions[0];
    definition.saved_section = None;
    definition.segments = repeated.remove(0).segments;
    let rows = [
        (1, 0, 0.0),
        (2, 0, 2.0),
        (1, 1, 2.0),
        (2, 1, 0.0),
        (1, 2, 0.0),
        (2, 2, 0.0),
        (3, 0, 2.0),
    ]
    .map(|(variable_type, key, value)| {
        crate::test_support::variable_row(variable_type, key, Some(value))
    });
    definition.variables = Some(crate::feature::definitions::FeatureVariableTable {
        declared_count: 7,
        entity_ref: None,
        rows: rows.into(),
        rows_end: 0,
        offset: 0,
    });
    let mut carriers = crate::decode::source_carriers::SourceUnitCarriers::default();
    crate::decode::with_service_context(|ctx| {
        super::transfer_sketches(
            ctx,
            &scan,
            &mut cadmpeg_ir::document::CadIr::empty(),
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut Vec::new(),
            &mut carriers,
        )
    })
    .expect("transfer the sketches");
    let [section] = carriers.sections() else {
        panic!("one section expected");
    };
    section
        .curves
        .iter()
        .map(|curve| curve.stored.clone())
        .collect()
}

#[test]
fn the_first_unnamed_arc_row_is_a_sketch_arc() {
    let curves =
        first_unnamed_row_curves(b"\xc0\x80\x03\xf6\x00\xe4\x00\x01\x02\x00\xf6\x00\xf6\x0b\xe2");
    let [arc] = curves.as_slice() else {
        panic!("one curve expected");
    };
    assert!(arc.id.as_str().ends_with(":11"));
    let crate::decode::section::SectionGeometry::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = &arc.geometry
    else {
        panic!("arc expected");
    };
    assert_eq!([center.u, center.v], [0.0, 0.0]);
    assert!((radius.get() - 2.0).abs() < 1.0e-12);
    // Counterclockwise from the first point (0, 2) to the second (2, 0).
    assert!((start_angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert!((end_angle.get() - std::f64::consts::TAU).abs() < 1.0e-12);
}

#[test]
fn a_first_unnamed_arc_row_with_another_orientation_has_no_arc_geometry() {
    let curves =
        first_unnamed_row_curves(b"\xc0\x80\x03\xf6\x00\xe4\x00\x01\x02\x01\xf6\x00\xf6\x0b\xe2");
    let [arc] = curves.as_slice() else {
        panic!("one curve expected");
    };
    assert!(matches!(
        arc.geometry,
        crate::decode::section::SectionGeometry::Native { .. }
    ));
}

#[test]
fn the_first_unnamed_circle_row_is_a_sketch_circle() {
    let curves =
        first_unnamed_row_curves(b"\xc0\x80\x0a\x00\xe5\xf6\xe4\x02\x00\x00\x00\xf6\x0b\xe2");
    let [circle] = curves.as_slice() else {
        panic!("one curve expected");
    };
    assert!(circle.id.as_str().ends_with(":11"));
    let crate::decode::section::SectionGeometry::Circle { center, radius } = &circle.geometry
    else {
        panic!("circle expected");
    };
    assert_eq!([center.u, center.v], [0.0, 0.0]);
    assert!((radius.get() - 2.0).abs() < 1.0e-12);
}

#[test]
fn a_first_unnamed_circle_row_without_its_radius_has_no_circle_geometry() {
    let curves =
        first_unnamed_row_curves(b"\xc0\x80\x0a\x00\xe5\xf6\xe4\x02\x00\x00\x05\xf6\x0b\xe2");
    let [circle] = curves.as_slice() else {
        panic!("one curve expected");
    };
    assert!(matches!(
        circle.geometry,
        crate::decode::section::SectionGeometry::Native { .. }
    ));
}

mod construction;
