// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::math::Point3;

#[test]
fn sketch_nurbs_refuses_nonpositive_weight_before_projection() {
    let error = cadmpeg_f3d_native::records::sketch_geometry::SketchNurbsPoles::from_wire(
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
        vec![1.0, 0.0],
    )
    .expect_err("nonpositive weight must be refused at admission");
    assert!(
        error.contains("weight is not positive and finite"),
        "{error}"
    );
}

/// Lines of the spatial sketch of a three-pole spline, whose first control
/// line ends at `end` and whose second control line has no decoded values.
fn control_lines([start, end]: [Point3; 2]) -> Vec<(Point3, Point3)> {
    use crate::design::sketches::SpatialSketchGeometry;
    use cadmpeg_f3d_native::records::sketch_geometry::{
        SketchCurveGeometry, SketchCurveIdentity, SketchNurbsGeometry, SketchNurbsPoles,
    };
    use cadmpeg_f3d_native::records::sketch_relations::{
        SketchRelationMember, SketchRelationReturnMember,
    };
    use cadmpeg_ir::math::Vector3;

    const SCOPE: &str = "f3d:Design/BulkStream.dat";
    let class = || {
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned())
            .expect("class tag")
    };
    let placement = cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            100,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .expect("frame"),
        id: format!("{SCOPE}:placement#100"),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("entity ID"),
        visibility: None,
        class_tag: class(),
        record_index: 100,
        paired_class_tag: class(),
    };
    let curve = |record_index: u32, geometry| SketchCurveIdentity {
        id: format!("{SCOPE}:curve#{record_index}"),
        record_index,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: class(),
        byte_offset: u64::from(record_index),
        geometry_offset: 133,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(record_index)).expect("identity"),
        secondary_id: 0,
        geometry,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let curves = [
        curve(
            101,
            SketchCurveGeometry::line(
                start,
                end,
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .ok(),
        ),
        curve(102, None),
        curve(
            103,
            Some(SketchCurveGeometry::nurbs_from_parts(
                None,
                class(),
                103,
                SketchNurbsGeometry::from_parts(
                    2,
                    1.0e-3,
                    8,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    SketchNurbsPoles::from_wire(POLES.to_vec(), vec![1.0; 3]).expect("poles"),
                )
                .expect("spline"),
            )),
        ),
    ];
    let relation = cadmpeg_f3d_native::records::sketch_relations::SketchRelation::try_new(
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
            id: format!("{SCOPE}:relation#105"),
            record_index: 105,
            class_tag: class(),
            byte_offset: 105,
            state_offset: 0,
            owner_reference: 42,
            owner_entity_id: None,
            auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                Vec::new(),
            ),
            rectangular_counted_reference_count: None,
            members: [101, 102, 103]
                .map(SketchRelationMember::from_index)
                .to_vec()
                .try_into()
                .expect("members"),
            owner_reference_offset: 0,
            definition:
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
                    0x8000_0000,
                    None,
                )
                .expect("spline group"),
            entity_genesis: None,
            return_members: [101, 102, 103]
                .map(SketchRelationReturnMember::from_index)
                .to_vec()
                .try_into()
                .expect("members"),
            raw_bytes: vec![0; 160],
        },
    )
    .expect("relation");
    crate::test_support::with_decode_context(|ctx| {
        crate::design::sketch_project::project_spatial_sketch_design(
            ctx,
            (&[placement], &std::collections::BTreeSet::new()),
            &[],
            &curves,
            &[],
            &[relation],
            crate::design::sketch_project::SpatialProfileSearch {
                linear_tolerance: super::EPS_POINT_PROJECTION,
                work: crate::design::sketch_project::SPATIAL_PROFILE_SEARCH_WORK,
            },
        )
    })
    .expect("spatial sketch")
    .entities
    .iter()
    .filter_map(|entity| match entity.geometry {
        SpatialSketchGeometry::Line { start, end } => Some((*start.as_raw(), *end.as_raw())),
        _ => None,
    })
    .collect()
}

const POLES: [Point3; 3] = [
    Point3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    },
    Point3 {
        x: 4.0,
        y: 0.0,
        z: 0.0,
    },
    Point3 {
        x: 4.0,
        y: 3.0,
        z: 5.0,
    },
];

#[test]
fn a_spline_group_keeps_a_line_within_the_linear_tolerance_of_its_poles() {
    for moved in [0, 1] {
        let first = |offset: f64| {
            let mut line = [POLES[0], POLES[1]];
            line[moved].x += offset;
            line
        };
        let near = first(0.5 * super::EPS_POINT_PROJECTION);
        assert_eq!(
            control_lines(near),
            [(near[0], near[1]), (POLES[1], POLES[2])],
            "{moved}"
        );
        let far = first(2.0 * super::EPS_POINT_PROJECTION);
        assert_eq!(control_lines(far), [(far[0], far[1])], "{moved}");
    }
}

#[test]
fn invalid_spatial_spline_degrades_to_native_entity() {
    use crate::design::sketches::SpatialSketchGeometry;
    use cadmpeg_f3d_native::records::sketch_geometry::{
        SketchCurveGeometry, SketchCurveIdentity, SketchNurbsGeometry, SketchNurbsPoles,
    };
    const SCOPE: &str = "f3d:Design/BulkStream.dat";
    let class = cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned())
        .expect("class tag");
    let placement = cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            100,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .expect("frame"),
        id: format!("{SCOPE}:placement#100"),
        scope_record_index: None,
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("entity ID"),
        visibility: None,
        class_tag: class.clone(),
        record_index: 100,
        paired_class_tag: class.clone(),
    };
    let bad = SketchNurbsGeometry::from_checked_parts(
        3,
        cadmpeg_ir::scalar::NonNegativeLength::new(1.0e-3).unwrap(),
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        SketchNurbsPoles::from_checked_points(
            vec![
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 1.0)).unwrap(),
            ],
            vec![1.0, 1.0],
        )
        .expect("poles"),
    )
    .expect("native geometry admits degree 3 with 2 poles");
    let curve = SketchCurveIdentity {
        id: format!("{SCOPE}:curve#101"),
        record_index: 101,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: class.clone(),
        byte_offset: 101,
        geometry_offset: 133,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(101).expect("identity"),
        secondary_id: 0,
        geometry: Some(SketchCurveGeometry::nurbs_from_parts(None, class, 101, bad)),
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    };
    let result = crate::test_support::with_decode_context(|ctx| {
        crate::design::sketch_project::project_spatial_sketch_design(
            ctx,
            (&[placement], &std::collections::BTreeSet::new()),
            &[],
            &[curve],
            &[],
            &[],
            crate::design::sketch_project::SpatialProfileSearch {
                linear_tolerance: super::EPS_POINT_PROJECTION,
                work: crate::design::sketch_project::SPATIAL_PROFILE_SEARCH_WORK,
            },
        )
    })
    .expect("invalid spatial spline must not abort decode");
    assert_eq!(
        result.entities[0].geometry,
        SpatialSketchGeometry::Native { kind: "nurbs" }
    );
}
