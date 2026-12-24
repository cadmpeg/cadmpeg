// SPDX-License-Identifier: Apache-2.0
use crate::records::sketch_relations::SketchRelationReturnMember;
use cadmpeg_ir::math::Point3;

#[test]
fn spline_segment_index_keeps_agreeing_points() {
    let points = [Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)];
    let mut segments = std::collections::HashMap::new();
    crate::design::sketch_project::record_spline_segment(&mut segments, "Design", 10, points);
    crate::design::sketch_project::record_spline_segment(&mut segments, "Design", 10, points);
    assert_eq!(segments.get(&("Design", 10)), Some(&Some(points)));
    crate::design::sketch_project::record_spline_segment(
        &mut segments,
        "Design",
        10,
        [Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
    );
    assert_eq!(segments.get(&("Design", 10)), Some(&None));
}

#[test]
fn spatial_spline_member_indices_reject_duplicates() {
    let members = [
        SketchRelationReturnMember::from_index(10),
        SketchRelationReturnMember::from_index(11),
    ];
    assert!(crate::design::sketch_project::distinct_return_member_indices(&members));
    let duplicates = [
        SketchRelationReturnMember::from_index(10),
        SketchRelationReturnMember::from_index(10),
    ];
    assert!(!crate::design::sketch_project::distinct_return_member_indices(&duplicates));
}

#[test]
fn sketch_nurbs_refuses_nonpositive_weight_before_projection() {
    let error = crate::records::sketch_geometry::SketchNurbsPoles::from_wire(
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
fn control_lines(end: Point3) -> Vec<(Point3, Point3)> {
    use crate::design::sketches::SpatialSketchGeometry;
    use crate::records::sketch_geometry::{
        SketchCurveGeometry, SketchCurveIdentity, SketchNurbsGeometry, SketchNurbsPoles,
    };
    use crate::records::sketch_relations::SketchRelationMember;
    use cadmpeg_ir::math::Vector3;

    const SCOPE: &str = "f3d:Design/BulkStream.dat";
    let class = || {
        crate::records::references::DesignClassTag::try_from("300".to_owned()).expect("class tag")
    };
    let placement = crate::records::sketch_placement::DesignSketchPlacement {
        display_name: None,
        frame: crate::records::sketch_placement::DesignSketchFrame::new(
            100,
            crate::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .expect("frame"),
        id: format!("{SCOPE}:placement#100"),
        scope_record_index: None,
        entity_id: crate::records::identity::DesignEntityId::try_from("Sketch_42".to_owned())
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
                POLES[0],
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
    let relation = crate::records::sketch_relations::SketchRelation::try_new(
        crate::records::sketch_relations::SketchRelationDraft {
            id: format!("{SCOPE}:relation#105"),
            record_index: 105,
            class_tag: class(),
            byte_offset: 105,
            state_offset: 0,
            owner_reference: 42,
            owner_entity_id: None,
            auxiliary_references: crate::records::identity::ReferenceRun::located(Vec::new()),
            rectangular_counted_reference_count: None,
            members: [101, 102, 103]
                .map(SketchRelationMember::from_index)
                .to_vec()
                .try_into()
                .expect("members"),
            owner_reference_offset: 0,
            definition: crate::records::sketch_relations::SketchRelationDefinition::new(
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
    let near = Point3::new(4.0_f64.next_up(), 0.0, 0.0);
    assert_eq!(
        control_lines(near),
        [(POLES[0], near), (POLES[1], POLES[2])]
    );
    let far = Point3::new(4.0 + 2.0 * super::EPS_POINT_PROJECTION, 0.0, 0.0);
    assert_eq!(control_lines(far), [(POLES[0], far)]);
}
