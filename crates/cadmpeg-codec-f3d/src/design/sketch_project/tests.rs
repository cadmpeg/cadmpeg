// SPDX-License-Identifier: Apache-2.0

#![allow(clippy::cloned_ref_to_slice_refs)]
use super::{
    project_spatial_sketch_constraints, project_spatial_sketch_design, SketchProjectInputs,
    SpatialSketchDesign,
};
use crate::design::constraints::project_sketch_constraints;
use crate::design::dimensions::exact_atomic_constraint;
use crate::design::dimensions::point_lies_on_sketch_geometry;
use crate::design::geometry::point_on_sketch_curve;
use crate::design::geometry::sketch_entity_endpoints;
use crate::design::sketch_project::{SpatialProfileSearch, SPATIAL_PROFILE_SEARCH_WORK};
use crate::design::sketches::SketchConstraintDefinition;
use crate::design::sketches::SketchEntity;
use crate::design::sketches::SketchGeometry;
use crate::design::test_support::project_sketch_design;
use cadmpeg_f3d_native::ids::neutral_sketch_curve_id;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchPoint, SketchSurface,
};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::sketch_relations::{
    SketchConstraintKind, SketchRelation, SketchRelationMember, SketchRelationReturnMember,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const EPS_POINT_PROJECTION: f64 = 1.0e-6;

#[test]
fn fixture_text_styles_project_only_representable_states() {
    for case in crate::test_support::sketch_text::text_fixture_records() {
        let text = case.decode();
        let placement = DesignSketchPlacement {
            display_name: None,
            frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
                0,
                cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
            )
            .unwrap(),
            id: "f3d:Design/BulkStream.dat:placement#0".into(),
            scope_record_index: None,
            entity_id: format!("Sketch_{}", text.owner_reference)
                .try_into()
                .unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 1,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
        };
        let (_, entities) = crate::test_support::with_decode_context(|ctx| {
            project_sketch_design(
                ctx,
                &SketchProjectInputs::new(&[placement], &[], &[], &[], &[text]),
                EPS_POINT_PROJECTION,
            )
        })
        .unwrap();
        assert_eq!(
            entities.len(),
            usize::from(case.neutral_state),
            "{}",
            case.label
        );
    }
}

#[test]
fn text_of_a_model_space_sketch_has_no_planar_sketch_to_reference() {
    for (depth, planar) in [(5.0, false), (0.0, true)] {
        let text = crate::test_support::sketch_text::neutral_text_record();
        let owner = text.owner_reference;
        let placement = DesignSketchPlacement {
            display_name: None,
            frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
                0,
                cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
            )
            .unwrap(),
            id: "f3d:Design/BulkStream.dat:placement#0".into(),
            scope_record_index: None,
            entity_id: format!("Sketch_{owner}").try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 1,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
        };
        let point = SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
            id: "f3d:Design/BulkStream.dat:point#14".into(),
            record_index: 14,
            owner_reference: Some(owner),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("413".to_owned())
                .unwrap(),
            byte_offset: 14,
            coordinate_offset: 0,
            companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
                incident_curves: Vec::new(),
            },
            record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
                std::num::NonZeroU64::new(14).unwrap(),
                cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector4State0,
                None,
                depth,
            ),
            paired_reference: 15,
            coordinates: Point2::new(0.0, 0.0),
        })
        .unwrap();
        let design = crate::test_support::with_decode_context(|ctx| {
            project_sketch_design(
                ctx,
                &SketchProjectInputs::new(&[placement], &[point], &[], &[], &[text]),
                EPS_POINT_PROJECTION,
            )
        })
        .unwrap();
        let (sketches, entities) = design;
        assert_eq!(!sketches.is_empty(), planar);
        for entity in &entities {
            assert!(sketches.iter().any(|sketch| sketch.id == entity.sketch));
        }
        if !planar {
            assert!(entities.is_empty());
        }
    }
}

#[test]
fn text_frame_curves_are_construction_geometry_not_profiles() {
    let placement = DesignSketchPlacement {
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: "f3d:BulkStream.dat:placement#0".into(),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,
        display_name: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "256".to_owned(),
        )
        .unwrap(),
        record_index: 1,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "257".to_owned(),
        )
        .unwrap(),
    };
    let curve =
        |record_index, primary_id, start: (f64, f64), end: (f64, f64)| SketchCurveIdentity {
            id: format!("f3d:BulkStream.dat:curve#{record_index}"),
            record_index,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "375".to_owned(),
            )
            .unwrap(),
            byte_offset: u64::from(record_index),
            geometry_offset: 0,
            entity_genesis: Some(0),
            primary_id: std::num::NonZeroU64::new(primary_id).unwrap(),
            secondary_id: 0,
            geometry: Some(
                SketchCurveGeometry::line(
                    Point3::new(start.0, start.1, 0.0),
                    Point3::new(end.0, end.1, 0.0),
                    Vector3::new(end.0 - start.0, end.1 - start.1, 0.0)
                        .unit()
                        .unwrap(),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            ),
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        };
    let curves = vec![
        curve(10, 10, (0.0, 0.0), (10.0, 0.0)),
        curve(11, 11, (10.0, 0.0), (10.0, 10.0)),
        curve(12, 12, (10.0, 10.0), (0.0, 10.0)),
        curve(13, 13, (0.0, 10.0), (0.0, 0.0)),
    ];
    let point = SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
        id: "f3d:BulkStream.dat:point#14".into(),
        record_index: 14,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("413".to_owned()).unwrap(),
        byte_offset: 14,
        coordinate_offset: 0,
        companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(14).unwrap(),
            cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector4State0,
            None,
            0.0,
        ),
        paired_reference: 15,
        coordinates: Point2::new(0.0, 0.0),
    })
    .unwrap();
    let text = crate::test_support::sketch_text::neutral_text_record();
    let relation = SketchRelation::try_new(cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
        id: "f3d:BulkStream.dat:relation#30".into(),
        record_index: 30,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("377".to_owned()).unwrap(),
        byte_offset: 30,
        state_offset: 0,
        owner_reference: 42,
        owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("Sketch_42").unwrap()),
        auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
            vec![20]
                .into_iter()
                .map(|value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 })
                .collect(),
        ),
        rectangular_counted_reference_count: None,
        members: (vec![
            SketchRelationMember::from_index(20),
            SketchRelationMember::from_index(10),
            SketchRelationMember::from_index(11),
            SketchRelationMember::from_index(12),
            SketchRelationMember::from_index(13),
        ])
        .try_into()
        .expect("uniform member resolution"),
        owner_reference_offset: 0,
        definition: cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x100_0000_0000,
            Some(
                cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition::TextFrame {
                    text_reference: 20,
                },
            ),
        )
        .expect("valid relation definition"),
        entity_genesis: Some(0),
        return_members: (vec![
            SketchRelationReturnMember::from_index(10),
            SketchRelationReturnMember::from_index(11),
            SketchRelationReturnMember::from_index(12),
            SketchRelationReturnMember::from_index(13),
        ])
        .try_into()
        .expect("uniform member resolution"),
        raw_bytes: vec![0; 160],
    })
    .unwrap();

    let (sketches, entities) = crate::test_support::with_decode_context(|decode_ctx| {
        project_sketch_design(
            decode_ctx,
            &SketchProjectInputs::new(&[placement], &[point], &curves, &[relation], &[text]),
            EPS_POINT_PROJECTION,
        )
    })
    .expect("sketch lanes pair");
    assert_eq!(sketches.len(), 1);
    assert!(sketches[0].profiles.is_empty());
    assert_eq!(entities.len(), 6);
    assert!(entities
        .iter()
        .filter(|entity| entity
            .native_ref
            .as_deref()
            .is_some_and(|id| id.contains(":curve#")))
        .all(|entity| entity.construction));
    assert!(entities
        .iter()
        .any(|entity| matches!(entity.geometry, SketchGeometry::Text(_)) && !entity.construction));
    assert!(entities.iter().any(|entity| {
        entity.native_ref.as_deref() == Some("f3d:BulkStream.dat:point#14") && !entity.construction
    }));
}

#[test]
fn point_closure_does_not_mark_construction_geometry() {
    let placement = DesignSketchPlacement {
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: "f3d:BulkStream.dat:placement#0".into(),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,
        display_name: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "256".to_owned(),
        )
        .unwrap(),
        record_index: 1,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "257".to_owned(),
        )
        .unwrap(),
    };
    let point = SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
        id: "f3d:BulkStream.dat:point#10".into(),
        record_index: 10,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("413".to_owned()).unwrap(),
        byte_offset: 10,
        coordinate_offset: 0,
        companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(10).unwrap(),
            cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector4State0,
            None,
            0.0,
        ),
        paired_reference: 11,
        coordinates: Point2::new(0.0, 0.0),
    })
    .unwrap();
    let standalone_point =
        SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
            id: "f3d:BulkStream.dat:point#11".into(),
            record_index: 11,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("413".to_owned())
                .unwrap(),
            byte_offset: 11,
            coordinate_offset: 0,
            companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
                incident_curves: Vec::new(),
            },
            record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
                std::num::NonZeroU64::new(11).unwrap(),
                cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector2State1,
                None,
                0.0,
            ),
            paired_reference: 12,
            coordinates: Point2::new(2.0, 0.0),
        })
        .unwrap();
    let curve = SketchCurveIdentity {
        id: "f3d:BulkStream.dat:curve#20".into(),
        record_index: 20,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "375".to_owned(),
        )
        .unwrap(),
        byte_offset: 20,
        geometry_offset: 0,
        entity_genesis: Some(0),
        primary_id: std::num::NonZeroU64::new(20).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };

    let (sketches, entities) = crate::test_support::with_decode_context(|decode_ctx| {
        project_sketch_design(
            decode_ctx,
            &SketchProjectInputs::new(&[placement], &[point, standalone_point], &[curve], &[], &[]),
            EPS_POINT_PROJECTION,
        )
    })
    .expect("sketch lanes pair");
    assert_eq!(sketches.len(), 1);
    assert!(sketches[0].profiles.is_empty());
    assert_eq!(entities.len(), 3);
    assert!(entities.iter().all(|entity| !entity.construction));
}

#[test]
fn placed_sketch_projects_signed_normal_and_nonclamped_curves() {
    let placement = DesignSketchPlacement {
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            100,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeExplicit(
                cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::try_from([
                    [0.0, 0.0, 1.0, 1.0],
                    [1.0, 0.0, 0.0, 2.0],
                    [0.0, 1.0, 0.0, 3.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
                .unwrap(),
            ),
        )
        .unwrap(),

        id: "f3d:native:placement#0".into(),
        scope_record_index: Some(177),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_172".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,
        display_name: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "356".to_owned(),
        )
        .unwrap(),
        record_index: 185,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "259".to_owned(),
        )
        .unwrap(),
    };
    let point = SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
        id: "f3d:native:point#175".into(),
        record_index: 175,
        owner_reference: Some(172),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned()).unwrap(),
        byte_offset: 400,
        coordinate_offset: 89,
        companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(10).unwrap(),
            cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector0State0,
            None,
            0.0,
        ),
        paired_reference: 0,
        coordinates: Point2::new(2.5, 4.0),
    })
    .unwrap();
    let line = SketchCurveIdentity {
        id: "f3d:native:curve#217".into(),
        record_index: 217,
        owner_reference: Some(172),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "301".to_owned(),
        )
        .unwrap(),
        byte_offset: 500,
        geometry_offset: 100,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(20).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(1.0, 2.0, 0.0),
                Point3::new(4.0, 6.0, 0.0),
                Vector3::new(0.6, 0.8, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let clockwise_arc = SketchCurveIdentity {
        id: "f3d:native:curve#220".into(),
        record_index: 220,
        owner_reference: Some(172),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "305".to_owned(),
        )
        .unwrap(),
        byte_offset: 800,
        geometry_offset: 100,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(22).unwrap(),
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::arc(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
                0.0,
                std::f64::consts::FRAC_PI_2,
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let nonclamped_nurbs = SketchCurveIdentity {
        id: "f3d:native:curve#218".into(),
        record_index: 218,
        owner_reference: Some(172),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "303".to_owned(),
        )
        .unwrap(),
        byte_offset: 700,
        geometry_offset: 100,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(21).unwrap(),
        secondary_id: 0,
        geometry: Some(SketchCurveGeometry::nurbs_from_parts(
            None,
            cadmpeg_f3d_native::records::references::DesignClassTag::try_from("304".to_owned())
                .unwrap(),
            219,
            cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsGeometry::from_parts(
                2,
                1.0e-6,
                8,
                vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
                cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsPoles::from_wire(
                    vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(2.0, 0.0, 0.0),
                        Point3::new(2.0, 2.0, 0.0),
                        Point3::new(4.0, 2.0, 0.0),
                    ],
                    vec![],
                )
                .unwrap(),
            )
            .unwrap(),
        )),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };

    let placements = vec![placement];
    let points = vec![point];
    let curves = vec![line, nonclamped_nurbs, clockwise_arc];
    let (sketches, entities) = crate::test_support::with_decode_context(|decode_ctx| {
        project_sketch_design(
            decode_ctx,
            &SketchProjectInputs::new(&placements, &points, &curves, &[], &[]),
            1.0e-6,
        )
    })
    .expect("sketch lanes pair");
    assert_eq!(sketches.len(), 1);
    assert_eq!(
        (
            sketches[0].frame.origin.get(),
            sketches[0].frame.normal.get(),
            sketches[0].frame.u_axis.get(),
        ),
        (
            Point3::new(10.0, 20.0, 30.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
    );
    assert_eq!(entities.len(), 4);
    assert!(entities.iter().any(|entity| matches!(entity.geometry,
        SketchGeometry::Curve(PlanarCurve::Point(position)) if position == Point2::new(2.5, 4.0)
    )));
    assert!(entities.iter().any(|entity| matches!(entity.geometry,
        SketchGeometry::Curve(PlanarCurve::Line { start, end })
            if start == Point2::new(1.0, 2.0) && end == Point2::new(4.0, 6.0)
    )));
    assert!(entities.iter().any(|entity| matches!(entity.geometry,
        SketchGeometry::Curve(PlanarCurve::Arc { start: start_angle, end: end_angle, .. })
            if start_angle.get() == 0.0
                && end_angle.get() == -std::f64::consts::FRAC_PI_2
    )));
    let nurbs = entities
        .iter()
        .find(|entity| entity.native_ref.as_deref() == Some("f3d:native:curve#218"))
        .expect("non-clamped NURBS projects");
    let endpoints = crate::test_support::with_decode_context(|decode_ctx| {
        sketch_entity_endpoints(nurbs, decode_ctx)
    })
    .unwrap()
    .expect("non-clamped NURBS endpoints");
    assert_eq!(endpoints, [Point2::new(1.0, 0.0), Point2::new(3.0, 2.0)]);
    assert!(point_on_sketch_curve(
        Point2::new(2.0, 1.0),
        &nurbs.geometry,
        EPS_CONTAINMENT_DISTANCE,
    ));
    assert!(point_lies_on_sketch_geometry(
        Point2::new(2.0, 1.0),
        &nurbs.geometry,
        0.0,
    ));

    let relation = |record_index, member| {
        SketchRelation::try_new(
            cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
                id: format!("f3d:native:relation#{record_index}"),
                record_index,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "302".to_owned(),
                )
                .unwrap(),
                byte_offset: 600,
                state_offset: 70,
                owner_reference: 172,
                owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_172").unwrap()),
                auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                    Vec::new(),
                ),
                rectangular_counted_reference_count: None,
                members: (vec![member]
                    .into_iter()
                    .map(SketchRelationMember::from_index)
                    .collect::<Vec<_>>())
                .try_into()
                .expect("uniform member resolution"),
                owner_reference_offset: 55,
                definition:
                    cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
                        0x40, None,
                    )
                    .expect("valid relation definition"),
                entity_genesis: None,
                return_members: (vec![member]
                    .into_iter()
                    .map(SketchRelationReturnMember::from_index)
                    .collect::<Vec<_>>())
                .try_into()
                .expect("uniform member resolution"),
                raw_bytes: vec![0; 160],
            },
        )
        .unwrap()
    };
    let mut curve_point_coincidence = relation(702, 217);
    let mut members = curve_point_coincidence.members().to_vec();
    members.push(SketchRelationMember {
        reference: cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Index(
            175,
        ),
        offset: 40,
        relation_ordinal: None,
    });
    curve_point_coincidence
        .try_edit(|draft| draft.members = members.try_into().expect("uniform member resolution"))
        .unwrap();
    let mut returned = curve_point_coincidence.return_members().to_vec();
    returned.push(SketchRelationReturnMember::from_index(175));
    curve_point_coincidence
        .try_edit(|draft| {
            draft.return_members = returned.try_into().expect("uniform member resolution");
        })
        .unwrap();
    curve_point_coincidence.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            1,
            curve_point_coincidence.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    let mut midpoint = curve_point_coincidence.clone();
    midpoint.record_index = 703;
    midpoint.id = "f3d:native:relation#703".into();
    midpoint.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x1000,
            midpoint.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    let mut curvature = curve_point_coincidence.clone();
    curvature.record_index = 704;
    curvature.id = "f3d:native:relation#704".into();
    curvature.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x200,
            curvature.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    let mut spline_group = relation(705, 218);
    spline_group
        .try_edit(|draft| {
            draft.members = ([(218, 25), (217, 40)]
                .into_iter()
                .map(|(record_index, offset)| {
                    cadmpeg_f3d_native::records::sketch_relations::SketchRelationMember {
                        reference: cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Index(
                            record_index,
                        ),
                        offset,
                        relation_ordinal: Some(0),
                    }
                })
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    spline_group
        .try_edit(|draft| {
            draft.return_members = ([(217, 80), (218, 95)]
                .into_iter()
                .map(|(record_index, offset)| {
                    cadmpeg_f3d_native::records::sketch_relations::SketchRelationReturnMember {
                        reference: cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Index(
                            record_index,
                        ),
                        offset,
                    }
                })
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    spline_group.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x8000_0000,
            spline_group.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    let mut horizontal_point = relation(701, 175);
    horizontal_point
        .try_edit(|draft| {
            draft.auxiliary_references =
                cadmpeg_f3d_native::records::identity::ReferenceRun::located(vec![
                    cadmpeg_f3d_native::records::identity::Located {
                        value: 999,
                        offset: 0,
                    },
                ]);
        })
        .unwrap();
    horizontal_point
        .try_edit(|draft| {
            draft.return_members = (vec![
                SketchRelationReturnMember::from_index(175),
                SketchRelationReturnMember::from_index(175),
            ])
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    horizontal_point.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x1_0000_0040,
            horizontal_point.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    let constraints = crate::test_support::with_decode_context(|decode_ctx| {
        project_sketch_constraints(
            decode_ctx,
            &placements,
            &[],
            (&points, &curves, &[]),
            &[
                relation(700, 217),
                horizontal_point,
                curve_point_coincidence,
                midpoint,
                curvature,
                spline_group,
            ],
            &entities,
            1.0e-6,
        )
    })
    .unwrap();
    assert!(matches!(
        &constraints[0].definition,
        SketchConstraintDefinition::Horizontal { .. }
    ));
    assert!(matches!(
        &constraints[1].definition,
        SketchConstraintDefinition::Native {
            ref native_kind,
            native_state: Some(0x1_0000_0040),
            ref entities,
            ref operands,
            ..
        } if native_kind == "horizontal+unknown_bits"
            && entities.len() == 3
            && entities.iter().all(|entity| entity == &entities[0])
                    && operands.iter().map(|operand| (operand.field.as_ref().map(|field| field.name.as_str()), operand.native_kind.as_str(), operand.object_index)).collect::<Vec<_>>()
                == [
                    (Some("member"), "point", Some(175)),
                    (Some("auxiliary"), "record", Some(999)),
                    (Some("return"), "point", Some(175)),
                    (Some("return"), "point", Some(175)),
                ]
    ));
    assert!(matches!(
        &constraints[2].definition,
        SketchConstraintDefinition::Coincident { ref entities } if entities.len() == 2
    ));
    assert!(matches!(
        &constraints[3].definition,
        SketchConstraintDefinition::Midpoint { .. }
    ));
    assert!(matches!(
        &constraints[4].definition,
        SketchConstraintDefinition::Native {
            ref native_kind,
            ref entities,
            ..
        } if native_kind == "curvature" && entities.len() == 4
    ));
    assert!(matches!(
        &constraints[5].definition,
        SketchConstraintDefinition::SplineGroup { ref entities }
            if entities == &[
                neutral_sketch_curve_id(&sketches[0].id, 20, 0),
                neutral_sketch_curve_id(&sketches[0].id, 21, 0),
            ]
    ));
    let line = entities
        .iter()
        .find(|entity| {
            matches!(
                entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Line { .. })
            )
        })
        .unwrap();
    let point = entities
        .iter()
        .find(|entity| {
            matches!(
                entity.geometry,
                SketchGeometry::Curve(PlanarCurve::Point(_))
            )
        })
        .unwrap();
    let other_point = SketchEntity::new(
        SketchEntityId::mint("generated:test:point#other").unwrap(),
        point.sketch.clone(),
        point.geometry.clone(),
    )
    .with_construction(point.construction)
    .with_native_ref(point.native_ref.clone());
    assert!(matches!(
        exact_atomic_constraint(
            SketchConstraintKind::Horizontal,
            &[point, &other_point],
            0.0
        ),
        Some(SketchConstraintDefinition::SameCoordinate { relation })
            if relation.fixed() == cadmpeg_ir::design::stated_relation::FixedCoordinate::V
    ));
    assert!(matches!(
        exact_atomic_constraint(SketchConstraintKind::Vertical, &[point, &other_point], 0.0),
        Some(SketchConstraintDefinition::SameCoordinate { relation })
            if relation.fixed() == cadmpeg_ir::design::stated_relation::FixedCoordinate::U
    ));
    assert!(
        exact_atomic_constraint(SketchConstraintKind::Horizontal, &[point, point], 0.0).is_none()
    );
    assert!(matches!(
        exact_atomic_constraint(SketchConstraintKind::Midpoint, &[line, point], 0.0),
        Some(SketchConstraintDefinition::Midpoint { .. })
    ));
    for kind in [
        SketchConstraintKind::Tangent,
        SketchConstraintKind::Curvature,
        SketchConstraintKind::Equal,
    ] {
        assert!(exact_atomic_constraint(kind, &[line, point], 0.0).is_none());
    }
    let other_line = SketchEntity::new(
        SketchEntityId::mint("generated:test:line#other").unwrap(),
        line.sketch.clone(),
        line.geometry.clone(),
    )
    .with_construction(line.construction)
    .with_native_ref(line.native_ref.clone());
    assert!(matches!(
        exact_atomic_constraint(SketchConstraintKind::Tangent, &[line, &other_line], 0.0),
        Some(SketchConstraintDefinition::Tangent { .. })
    ));
    assert!(matches!(
        exact_atomic_constraint(SketchConstraintKind::Curvature, &[line, &other_line], 0.0),
        Some(SketchConstraintDefinition::Curvature { .. })
    ));
    assert!(matches!(
        exact_atomic_constraint(SketchConstraintKind::Equal, &[line, &other_line], 0.0),
        Some(SketchConstraintDefinition::Equal { .. })
    ));
    for kind in [
        SketchConstraintKind::Colinear,
        SketchConstraintKind::EqualLength,
        SketchConstraintKind::Parallel,
        SketchConstraintKind::Perpendicular,
        SketchConstraintKind::Tangent,
        SketchConstraintKind::Curvature,
        SketchConstraintKind::Equal,
    ] {
        assert!(exact_atomic_constraint(kind, &[line, line], 0.0).is_none());
    }
}

#[test]
fn nonplanar_sketch_curves_project_in_model_space() {
    use crate::design::sketches::SpatialSketchGeometry;

    let placement = DesignSketchPlacement {
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            100,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeExplicit(
                cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::try_from([
                    [0.0, 0.0, 1.0, 1.0],
                    [1.0, 0.0, 0.0, 2.0],
                    [0.0, 1.0, 0.0, 3.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
                .unwrap(),
            ),
        )
        .unwrap(),

        id: "f3d:Design/BulkStream.dat:placement#100".into(),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,
        display_name: None,

        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "300".to_owned(),
        )
        .unwrap(),
        record_index: 100,

        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "259".to_owned(),
        )
        .unwrap(),
    };
    let curve = |record_index, primary_id, geometry| SketchCurveIdentity {
        id: format!("f3d:Design/BulkStream.dat:curve#{record_index}"),
        record_index,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "301".to_owned(),
        )
        .unwrap(),
        byte_offset: u64::from(record_index),
        geometry_offset: 100,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(primary_id).unwrap(),
        secondary_id: 0,
        geometry: Some(geometry),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let mut curves = vec![
        curve(
            101,
            1,
            SketchCurveGeometry::line(
                Point3::new(1.0, 2.0, 3.0),
                Point3::new(4.0, 5.0, 6.0),
                Vector3::new(1.0, 1.0, 1.0).unit().unwrap(),
                Vector3::new(1.0, -1.0, 0.0).unit().unwrap(),
            )
            .unwrap(),
        ),
        curve(
            102,
            2,
            SketchCurveGeometry::arc(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                2.0,
                0.0,
                std::f64::consts::TAU,
            )
            .unwrap(),
        ),
        curve(
            108,
            7,
            SketchCurveGeometry::line(
                Point3::new(1.0, 2.0, 0.0),
                Point3::new(4.0, 2.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
    ];
    curves.push(SketchCurveIdentity {
        id: "f3d:Design/BulkStream.dat:curve#103".into(),
        record_index: 103,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "301".to_owned(),
        )
        .unwrap(),
        byte_offset: 103,
        geometry_offset: 100,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(3).unwrap(),
        secondary_id: 0,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    });
    curves.push(curve(
        104,
        4,
        SketchCurveGeometry::nurbs_from_parts(
            None,
            cadmpeg_f3d_native::records::references::DesignClassTag::try_from("302".to_owned())
                .unwrap(),
            104,
            cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsGeometry::from_parts(
                1,
                1.0e-8,
                8,
                vec![0.0, 0.0, 1.0, 1.0],
                cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsPoles::from_wire(
                    vec![Point3::new(2.0, 3.0, 4.0), Point3::new(5.0, 6.0, 7.0)],
                    vec![1.0, 1.0],
                )
                .unwrap(),
            )
            .unwrap(),
        ),
    ));
    let relation = SketchRelation::try_new(
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
            id: "f3d:Design/BulkStream.dat:relation#105".into(),
            record_index: 105,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "303".to_owned(),
            )
            .unwrap(),
            byte_offset: 105,
            state_offset: 0,
            owner_reference: 42,
            owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("Sketch_42").unwrap()),
            auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                Vec::new(),
            ),
            rectangular_counted_reference_count: None,
            members: (vec![
                SketchRelationMember::from_index(104),
                SketchRelationMember::from_index(103),
            ])
            .try_into()
            .expect("uniform member resolution"),
            owner_reference_offset: 0,
            definition:
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
                    0x8000_0000,
                    None,
                )
                .expect("valid relation definition"),
            entity_genesis: None,
            return_members: (vec![
                SketchRelationReturnMember::from_index(103),
                SketchRelationReturnMember::from_index(104),
            ])
            .try_into()
            .expect("uniform member resolution"),
            raw_bytes: vec![0; 160],
        },
    )
    .unwrap();
    let point = SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
        id: "f3d:Design/BulkStream.dat:point#106".into(),
        record_index: 106,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("305".to_owned()).unwrap(),
        byte_offset: 106,
        coordinate_offset: 0,
        companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(5).unwrap(),
            cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector0State0,
            None,
            4.5,
        ),
        paired_reference: 0,
        coordinates: Point2::new(2.5, 3.5),
    })
    .unwrap();
    let mut midpoint_relation = relation.clone();
    midpoint_relation.id = "f3d:Design/BulkStream.dat:relation#106".into();
    midpoint_relation.record_index = 106;
    midpoint_relation.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x1000,
            midpoint_relation.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    midpoint_relation
        .try_edit(|draft| {
            draft.members = (vec![106, 101]
                .into_iter()
                .map(SketchRelationMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    midpoint_relation
        .try_edit(|draft| {
            draft.return_members = (vec![101, 106]
                .into_iter()
                .map(SketchRelationReturnMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    let mut coincident_point = point.clone();
    coincident_point.id = "f3d:Design/BulkStream.dat:point#107".into();
    coincident_point.record_index = 107;
    coincident_point.byte_offset = 107;
    let mut form = coincident_point.record_form().clone().into_raw();
    let cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::Version11 {
        persistent_id,
        ..
    } = &mut form
    else {
        panic!("point fixture has a version-11 record form");
    };
    *persistent_id = std::num::NonZeroU64::new(6).unwrap();
    coincident_point.try_set_record_form(form).unwrap();
    let mut coincident_relation = relation.clone();
    coincident_relation.id = "f3d:Design/BulkStream.dat:relation#107".into();
    coincident_relation.record_index = 107;
    coincident_relation.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            1,
            coincident_relation.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    coincident_relation
        .try_edit(|draft| {
            draft.members = (vec![106, 107]
                .into_iter()
                .map(SketchRelationMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    coincident_relation
        .try_edit(|draft| {
            draft.return_members = (vec![106, 107]
                .into_iter()
                .map(SketchRelationReturnMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    let mut horizontal_relation = relation.clone();
    horizontal_relation.id = "f3d:Design/BulkStream.dat:relation#108".into();
    horizontal_relation.record_index = 108;
    horizontal_relation.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x40,
            horizontal_relation.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    horizontal_relation
        .try_edit(|draft| {
            draft.members = (vec![SketchRelationMember::from_index(108)])
                .try_into()
                .expect("uniform member resolution");
        })
        .unwrap();
    horizontal_relation
        .try_edit(|draft| {
            draft.return_members = (vec![SketchRelationReturnMember::from_index(108)])
                .try_into()
                .expect("uniform member resolution");
        })
        .unwrap();
    let surface = SketchSurface {
        id: "f3d:Design/BulkStream.dat:surface#109".into(),
        record_index: 109,
        owner_reference: Some(42),
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "306".to_owned(),
        )
        .unwrap(),
        byte_offset: 109,
        entity_genesis: None,
        persistent_id: std::num::NonZeroU64::new(8).unwrap(),
        geometry: cadmpeg_f3d_native::records::sketch_geometry::SketchSurfaceGeometry::from_parts(
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                vec![Point3::new(1.0, 2.0, 0.0), Point3::new(1.0, 5.0, 0.0)],
                vec![Point3::new(4.0, 2.0, 0.0), Point3::new(4.0, 5.0, 0.0)],
            ],
        )
        .unwrap(),
    };
    let mut point_on_surface_relation = relation.clone();
    point_on_surface_relation.id = "f3d:Design/BulkStream.dat:relation#109".into();
    point_on_surface_relation.record_index = 109;
    point_on_surface_relation.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            1,
            point_on_surface_relation.definition.pattern().cloned(),
        )
        .expect("valid relation definition");
    point_on_surface_relation
        .try_edit(|draft| {
            draft.members = (vec![106, 109]
                .into_iter()
                .map(SketchRelationMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();
    point_on_surface_relation
        .try_edit(|draft| {
            draft.return_members = (vec![106, 109]
                .into_iter()
                .map(SketchRelationReturnMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution");
        })
        .unwrap();

    let points = [point, coincident_point];
    let relations = [
        relation,
        midpoint_relation,
        coincident_relation,
        horizontal_relation,
        point_on_surface_relation,
    ];
    let (planar_sketches, planar_entities) =
        crate::test_support::with_decode_context(|decode_ctx| {
            project_sketch_design(
                decode_ctx,
                &SketchProjectInputs::new(&[placement.clone()], &points, &curves, &[], &[]),
                1.0e-6,
            )
        })
        .expect("sketch lanes pair");
    assert!(planar_sketches.is_empty());
    assert!(planar_entities.is_empty());
    let surfaces = [surface];
    let SpatialSketchDesign {
        sketches, entities, ..
    } = crate::test_support::with_decode_context(|decode_ctx| {
        project_spatial_sketch_design(
            decode_ctx,
            (&[placement.clone()], &std::collections::BTreeSet::new()),
            &points,
            &curves,
            &surfaces,
            &relations,
            SpatialProfileSearch {
                linear_tolerance: 1.0e-6,
                work: SPATIAL_PROFILE_SEARCH_WORK,
            },
        )
    })
    .unwrap();
    assert_eq!(sketches.len(), 1);
    assert_eq!(entities.len(), 8);
    assert!(entities.iter().any(|entity| matches!(entity.geometry,
        SpatialSketchGeometry::Line { start, end }
            if start == Point3::new(13.0, 21.0, 32.0)
                && end == Point3::new(16.0, 24.0, 35.0)
    )));
    assert!(entities.iter().any(|entity| matches!(entity.geometry,
        SpatialSketchGeometry::Line { start, end }
            if start == Point3::new(14.0, 22.0, 33.0)
                && end == Point3::new(17.0, 25.0, 36.0)
    )));
    assert!(entities.iter().any(|entity| matches!(entity.geometry,
        SpatialSketchGeometry::Line { start, end }
            if start == Point3::new(10.0, 21.0, 32.0)
                && end == Point3::new(10.0, 24.0, 32.0)
    )));
    let constraints = project_spatial_sketch_constraints(
        &[placement],
        &relations,
        &points,
        &curves,
        &surfaces,
        &entities,
        0.0,
    );
    assert!(matches!(
        constraints.first().map(|constraint| &constraint.definition), Some(crate::design::sketches::SpatialSketchConstraintDefinition::SplineGroup { entities }) if entities == &[
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketches[0].id, 3, 0),
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketches[0].id, 4, 0),
        ]
    ));
    assert!(matches!(
        constraints.get(1).map(|constraint| &constraint.definition),
        Some(crate::design::sketches::SpatialSketchConstraintDefinition::Midpoint { .. })
    ));
    assert!(matches!(
        constraints.get(2).map(|constraint| &constraint.definition),
        Some(crate::design::sketches::SpatialSketchConstraintDefinition::Coincident { .. })
    ));
    assert!(matches!(
        constraints.get(3).map(|constraint| &constraint.definition), Some(crate::design::sketches::SpatialSketchConstraintDefinition::ParallelToDirection {
                entity,
                direction,
            }) if entity == &cadmpeg_f3d_native::ids::neutral_sketch_curve_id(
            &sketches[0].id,
            7,
            0,
        ) && *direction.as_raw() == Vector3::new(0.0, 1.0, 0.0)
    ));
    assert!(matches!(
        constraints.get(4).map(|constraint| &constraint.definition),
        Some(crate::design::sketches::SpatialSketchConstraintDefinition::PointOnSurface { .. })
    ));
    assert!(entities.iter().any(|entity| matches!(entity.geometry,
        SpatialSketchGeometry::Circle {
            center,
            normal,
            reference_direction,
            radius: actual_radius,
        } if actual_radius.get() == 2.0 && center == Point3::new(13.0, 21.0, 32.0)
            && *normal.as_raw() == Vector3::new(0.0, 1.0, 0.0)
            && *reference_direction.as_raw() == Vector3::new(0.0, 0.0, 1.0)
    )));
}

#[test]
fn surface_only_owner_preserves_planar_and_spatial_projection_policies() {
    let placement = DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::MemberCompact {
                paired_byte_offset: 34,
            },
        )
        .unwrap(),
        id: "f3d:design:design-sketch-placement#1".into(),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_201".to_owned(),
        )
        .unwrap(),
        visibility: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "256".to_owned(),
        )
        .unwrap(),
        record_index: 1,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "257".to_owned(),
        )
        .unwrap(),
    };
    let surface = SketchSurface {
        id: "f3d:design:surface#2".into(),
        record_index: 2,
        owner_reference: Some(201),
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "306".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
        entity_genesis: None,
        persistent_id: std::num::NonZeroU64::new(2).unwrap(),
        geometry: cadmpeg_f3d_native::records::sketch_geometry::SketchSurfaceGeometry::from_parts(
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
        )
        .unwrap(),
    };
    let placements = [placement];
    let (planar, planar_entities) = crate::test_support::with_decode_context(|decode_ctx| {
        project_sketch_design(
            decode_ctx,
            &SketchProjectInputs::new(&placements, &[], &[], &[], &[]),
            EPS_POINT_PROJECTION,
        )
    })
    .expect("sketch lanes pair");
    let SpatialSketchDesign {
        sketches: spatial,
        entities: spatial_entities,
        ..
    } = crate::test_support::with_decode_context(|decode_ctx| {
        project_spatial_sketch_design(
            decode_ctx,
            (&placements, &std::collections::BTreeSet::new()),
            &[],
            &[],
            &[surface],
            &[],
            SpatialProfileSearch {
                linear_tolerance: EPS_POINT_PROJECTION,
                work: SPATIAL_PROFILE_SEARCH_WORK,
            },
        )
    })
    .expect("valid spatial surface fixture");
    assert_eq!(planar.len(), 1);
    assert!(planar_entities.is_empty());
    assert_eq!(spatial.len(), 1);
    assert_eq!(spatial_entities.len(), 1);
}

#[test]
fn shared_curve_identity_pairs_project_distinct_entities() {
    let placement = DesignSketchPlacement {
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            100,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeExplicit(
                cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::try_from([
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
                .unwrap(),
            ),
        )
        .unwrap(),
        id: "f3d:Design/BulkStream.dat:placement#100".into(),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("valid entity ID"),
        visibility: None,
        display_name: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "300".to_owned(),
        )
        .unwrap(),
        record_index: 100,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "259".to_owned(),
        )
        .unwrap(),
    };
    let line = |record_index: u32,
                primary_id: u64,
                start: Point3,
                end: Point3,
                direction: Vector3,
                normal: Vector3| {
        SketchCurveIdentity {
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            id: format!("f3d:Design/BulkStream.dat:curve#{record_index}"),
            record_index,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "308".to_owned(),
            )
            .unwrap(),
            byte_offset: u64::from(record_index),
            geometry_offset: 133,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(primary_id).unwrap(),
            secondary_id: 0,
            geometry: Some(SketchCurveGeometry::line(start, end, direction, normal).unwrap()),
            fixed: None,
        }
    };
    let planar_curves = vec![
        line(
            101,
            5,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
        line(
            102,
            5,
            Point3::new(0.0, 3.0, 0.0),
            Point3::new(0.0, 5.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
        line(
            103,
            6,
            Point3::new(0.0, 5.0, 0.0),
            Point3::new(4.0, 5.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ),
    ];
    let (sketches, entities) = crate::test_support::with_decode_context(|decode_ctx| {
        project_sketch_design(
            decode_ctx,
            &SketchProjectInputs::new(&[placement.clone()], &[], &planar_curves, &[], &[]),
            EPS_POINT_PROJECTION,
        )
    })
    .expect("planar sketch projects");
    assert_eq!(sketches.len(), 1);
    assert_eq!(entities.len(), 3);
    let planar_ids = entities
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(planar_ids.len(), 3);
    assert!(planar_ids.contains(&neutral_sketch_curve_id(&sketches[0].id, 6, 0)));
    assert!(!planar_ids.contains(&neutral_sketch_curve_id(&sketches[0].id, 5, 0)));

    let mut spatial_curves = planar_curves;
    spatial_curves.push(line(
        104,
        7,
        Point3::new(4.0, 5.0, 0.0),
        Point3::new(4.0, 5.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    ));
    let SpatialSketchDesign {
        sketches: spatial_sketches,
        entities: spatial_entities,
        ..
    } = crate::test_support::with_decode_context(|decode_ctx| {
        project_spatial_sketch_design(
            decode_ctx,
            (&[placement], &std::collections::BTreeSet::new()),
            &[],
            &spatial_curves,
            &[],
            &[],
            SpatialProfileSearch {
                linear_tolerance: EPS_POINT_PROJECTION,
                work: SPATIAL_PROFILE_SEARCH_WORK,
            },
        )
    })
    .expect("spatial sketch projects");
    assert_eq!(spatial_sketches.len(), 1);
    assert_eq!(spatial_entities.len(), 4);
    let spatial_ids = spatial_entities
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<std::collections::HashSet<_>>();
    assert_eq!(spatial_ids.len(), 4);
    assert!(
        spatial_ids.contains(&cadmpeg_f3d_native::ids::neutral_sketch_curve_id(
            &spatial_sketches[0].id,
            6,
            0
        ))
    );
    assert!(
        !spatial_ids.contains(&cadmpeg_f3d_native::ids::neutral_sketch_curve_id(
            &spatial_sketches[0].id,
            5,
            0
        ))
    );
}

const EPS_CONTAINMENT_DISTANCE: f64 = 1.0e-9;

mod capped_search;
mod depth_tolerance;
mod ellipse_projection;
mod line_projection;
mod spatial_curves;
mod spline_projection;

#[test]
fn sketch_curve_construction_flags_exclude_profiles() {
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let placement = DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: format!("{scope}:placement#0"),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .unwrap(),
        visibility: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "256".to_owned(),
        )
        .unwrap(),
        record_index: 1,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "257".to_owned(),
        )
        .unwrap(),
    };
    let line = |start: (f64, f64), end: (f64, f64)| {
        SketchCurveGeometry::line(
            Point3::new(start.0, start.1, 0.0),
            Point3::new(end.0, end.1, 0.0),
            Vector3::new(end.0 - start.0, end.1 - start.1, 0.0)
                .unit()
                .unwrap(),
            Vector3::new(0.0, 0.0, 1.0),
        )
        .unwrap()
    };
    let arc = SketchCurveGeometry::arc(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        2.0,
        0.0,
        std::f64::consts::FRAC_PI_2,
    )
    .unwrap();
    let nurbs = SketchCurveGeometry::nurbs_from_parts(
        None,
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("304".to_owned())
            .unwrap(),
        219,
        cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsGeometry::from_parts(
            2,
            1.0e-6,
            8,
            vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsPoles::from_wire(
                vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(2.0, 0.0, 0.0),
                    Point3::new(2.0, 2.0, 0.0),
                    Point3::new(4.0, 2.0, 0.0),
                ],
                vec![],
            )
            .unwrap(),
        )
        .unwrap(),
    );
    let curve = |record_index: u32, geometry, construction| SketchCurveIdentity {
        id: format!("{scope}:curve#{record_index}"),
        record_index,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "375".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        secondary_id: 0,
        geometry: Some(geometry),
        planar_z_noise: None,
        tail_marker: None,
        construction,
        fixed: None,
    };
    let curves = vec![
        curve(10, line((0.0, 0.0), (10.0, 0.0)), Some(true)),
        curve(11, line((10.0, 0.0), (10.0, 10.0)), Some(false)),
        curve(12, line((10.0, 10.0), (0.0, 10.0)), None),
        curve(13, arc.clone(), Some(true)),
        curve(14, arc, Some(false)),
        curve(15, nurbs, None),
    ];
    let (_, entities) = crate::test_support::with_decode_context(|ctx| {
        project_sketch_design(
            ctx,
            &SketchProjectInputs::new(&[placement.clone()], &[], &curves, &[], &[]),
            EPS_POINT_PROJECTION,
        )
    })
    .unwrap();
    for (index, expected) in [
        (10, true),
        (11, false),
        (12, false),
        (13, true),
        (14, false),
        (15, false),
    ] {
        let native = format!("{scope}:curve#{index}");
        let entity = entities
            .iter()
            .find(|entity| entity.native_ref.as_deref() == Some(native.as_str()))
            .unwrap();
        assert_eq!(entity.construction, expected, "curve {index}");
    }
    let mut square = vec![
        curve(20, line((0.0, 0.0), (10.0, 0.0)), Some(false)),
        curve(21, line((10.0, 0.0), (10.0, 10.0)), Some(false)),
        curve(22, line((10.0, 10.0), (0.0, 10.0)), Some(false)),
        curve(23, line((0.0, 10.0), (0.0, 0.0)), Some(false)),
    ];
    let project = |curves: &[SketchCurveIdentity]| {
        crate::test_support::with_decode_context(|ctx| {
            project_sketch_design(
                ctx,
                &SketchProjectInputs::new(&[placement.clone()], &[], curves, &[], &[]),
                EPS_POINT_PROJECTION,
            )
        })
        .unwrap()
    };
    let (sketches, _) = project(&square);
    assert_eq!(sketches.len(), 1);
    assert_eq!(sketches[0].profiles.len(), 1);
    square[0].construction = Some(true);
    let (sketches, entities) = project(&square);
    assert_eq!(sketches.len(), 1);
    assert!(sketches[0].profiles.is_empty());
    for (index, expected) in [(20, true), (21, false)] {
        let native = format!("{scope}:curve#{index}");
        let entity = entities
            .iter()
            .find(|entity| entity.native_ref.as_deref() == Some(native.as_str()))
            .unwrap();
        assert_eq!(entity.construction, expected, "curve {index}");
    }
}

#[test]
fn point_repeating_an_earlier_point_tag_takes_the_record_index_key() {
    let placement = DesignSketchPlacement {
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: "f3d:BulkStream.dat:placement#0".into(),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("valid entity ID"),
        visibility: None,
        display_name: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "256".to_owned(),
        )
        .unwrap(),
        record_index: 1,
        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "257".to_owned(),
        )
        .unwrap(),
    };
    let point = |record_index: u32, tag: u64, incident: Vec<u32>| {
        SketchPoint::try_from(cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
            id: format!("f3d:BulkStream.dat:point#{record_index}"),
            record_index,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("413".to_owned())
                .unwrap(),
            byte_offset: u64::from(record_index),
            coordinate_offset: 0,
            companion: cadmpeg_f3d_native::records::sketch_geometry::SketchPointCompanion {
                incident_curves: incident,
            },
            record_form: cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::version11(
                std::num::NonZeroU64::new(tag).unwrap(),
                cadmpeg_f3d_native::records::sketch_geometry::SketchPointClosure::Selector4State0,
                None,
                0.0,
            ),
            paired_reference: record_index + 1,
            coordinates: Point2::new(f64::from(record_index), 0.0),
        })
        .unwrap()
    };
    let points = [
        point(10, 7, vec![20, 21]),
        point(12, 8, vec![22]),
        point(14, 7, vec![22]),
    ];
    let (_, entities) = crate::test_support::with_decode_context(|ctx| {
        project_sketch_design(
            ctx,
            &SketchProjectInputs::new(std::slice::from_ref(&placement), &points, &[], &[], &[]),
            EPS_POINT_PROJECTION,
        )
    })
    .unwrap();
    let sketch = entities[0].sketch.clone();
    let mut expected = vec![
        cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, 7),
        cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, 8),
        cadmpeg_f3d_native::ids::neutral_sketch_record_id(&sketch, 14),
    ];
    expected.sort();
    let ids = entities
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();
    assert_eq!(ids, expected);

    // A point off the sketch plane makes the Sketch a spatial one.
    let mut points = points;
    let mut form = points[1].record_form().clone().into_raw();
    let cadmpeg_f3d_native::records::sketch_geometry::SketchPointRecordForm::Version11 {
        depth,
        ..
    } = &mut form
    else {
        panic!("point fixture has a version-11 record form");
    };
    *depth = 1.0;
    points[1].try_set_record_form(form).unwrap();
    let projected = crate::test_support::with_decode_context(|ctx| {
        project_spatial_sketch_design(
            ctx,
            (
                std::slice::from_ref(&placement),
                &std::collections::BTreeSet::new(),
            ),
            &points,
            &[],
            &[],
            &[],
            SpatialProfileSearch {
                linear_tolerance: EPS_POINT_PROJECTION,
                work: SPATIAL_PROFILE_SEARCH_WORK,
            },
        )
    })
    .unwrap();
    let sketch = projected.entities[0].sketch.clone();
    let mut expected = vec![
        cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, 7),
        cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, 8),
        cadmpeg_f3d_native::ids::neutral_sketch_record_id(&sketch, 14),
    ];
    expected.sort();
    let ids = projected
        .entities
        .iter()
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();
    assert_eq!(ids, expected);
}
