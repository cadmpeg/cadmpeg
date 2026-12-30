// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::sketches::{
    SpatialSketchConstraintDefinition, SpatialSketchEntity, SpatialSketchGeometry,
};
use cadmpeg_ir::scalar::{Angle, PositiveLength};

fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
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
    }
}

fn curve(
    record_index: u32,
    primary_id: u64,
    geometry: Option<SketchCurveGeometry>,
) -> SketchCurveIdentity {
    SketchCurveIdentity {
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
        geometry,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    }
}

fn relation(state: u64, members: [u32; 2]) -> SketchRelation {
    SketchRelation::try_new(
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
            id: "f3d:Design/BulkStream.dat:relation#205".into(),
            record_index: 205,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "303".to_owned(),
            )
            .unwrap(),
            byte_offset: 205,
            state_offset: 0,
            owner_reference: 42,
            owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("Sketch_42").unwrap()),
            auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                Vec::new(),
            ),
            rectangular_counted_reference_count: None,
            members: members
                .map(SketchRelationMember::from_index)
                .to_vec()
                .try_into()
                .expect("uniform member resolution"),
            owner_reference_offset: 0,
            definition:
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
                    state, None,
                )
                .expect("valid relation definition"),
            entity_genesis: None,
            return_members: members
                .map(SketchRelationReturnMember::from_index)
                .to_vec()
                .try_into()
                .expect("uniform member resolution"),
            raw_bytes: vec![0; 160],
        },
    )
    .unwrap()
}

/// Every curve record of a spatial sketch is one entity of it: an ellipse in
/// model space, and a native entity where the record gives no spatial curve.
/// A relation names that entity.
#[test]
fn every_curve_of_a_spatial_sketch_is_an_entity() {
    let placement = placement();
    let ellipse = |range| {
        SketchCurveGeometry::ellipse(
            Point3::new(1.0, 2.0, 3.0),
            [Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0)],
            [4.0, 2.0],
            range,
        )
        .unwrap()
    };
    let short_line = SketchCurveGeometry::line(
        Point3::new(1.0, 2.0, 3.0),
        Point3::new(1.0, 2.0, 3.000_000_000_000_1),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let curves = [
        curve(201, 1, Some(ellipse([0.0, std::f64::consts::TAU]))),
        curve(202, 2, Some(ellipse([0.5, 1.5]))),
        curve(203, 3, None),
        curve(204, 4, Some(short_line)),
    ];
    let relation = relation(0x100, [202, 203]);

    let SpatialSketchDesign {
        sketches, entities, ..
    } = crate::test_support::with_decode_context(|decode_ctx| {
        project_spatial_sketch_design(
            decode_ctx,
            (
                std::slice::from_ref(&placement),
                &std::collections::BTreeSet::new(),
            ),
            &[],
            &curves,
            &[],
            &[],
            SpatialProfileSearch {
                linear_tolerance: 1.0e-6,
                work: SPATIAL_PROFILE_SEARCH_WORK,
            },
        )
    })
    .expect("spatial sketch projects");

    let [sketch] = sketches.as_slice() else {
        panic!("one spatial sketch, got {sketches:?}");
    };
    let id = |primary| cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch.id, primary, 0);
    let geometry = |primary| {
        &entities
            .iter()
            .find(|entity| entity.id() == &id(primary))
            .expect("an entity of the curve")
            .geometry
    };
    let model_ellipse = |range| {
        SpatialSketchGeometry::ellipse(
            Point3::new(13.0, 21.0, 32.0),
            [Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0)],
            [
                PositiveLength::new(4.0).unwrap(),
                PositiveLength::new(2.0).unwrap(),
            ],
            range,
        )
        .unwrap()
    };
    assert_eq!(entities.len(), curves.len());
    assert_eq!(geometry(1), &model_ellipse(None));
    assert_eq!(
        geometry(2),
        &model_ellipse(Some([Angle::new(0.5).unwrap(), Angle::new(1.5).unwrap()]))
    );
    assert_eq!(
        geometry(3),
        &SpatialSketchGeometry::Native { kind: "curve" }
    );
    assert_eq!(geometry(4), &SpatialSketchGeometry::Native { kind: "line" });
    let [profile] = sketch.profiles.as_slice() else {
        panic!("the full ellipse is one profile, got {:?}", sketch.profiles);
    };
    assert_eq!(profile.boundary[0].entity, id(1));

    let constraints = project_spatial_sketch_constraints(
        &[placement],
        &[relation],
        &[],
        &curves,
        &[],
        &entities,
        0.0,
    );
    let [constraint] = constraints.as_slice() else {
        panic!("one constraint, got {constraints:?}");
    };
    assert_eq!(
        constraint.definition,
        SpatialSketchConstraintDefinition::Tangent {
            first: id(2),
            second: id(3),
        }
    );
}

#[test]
fn a_spatial_arc_that_runs_down_is_stated_about_the_opposite_normal() {
    let center = Point3::new(1.0, 2.0, 3.0);
    let [x, y, z] = [
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    ];
    let angles = |range: [f64; 2]| range.map(|angle| Angle::new(angle).unwrap());
    let arc = |normal, range| {
        SpatialSketchGeometry::arc(
            center,
            normal,
            x,
            cadmpeg_ir::scalar::Length::new(4.0).unwrap(),
            angles(range),
        )
        .unwrap()
    };
    assert_eq!(arc(z, [1.5, 0.5]), arc(z.scale(-1.0), [-1.5, -0.5]));

    let ellipse = |minor, range| {
        SpatialSketchGeometry::ellipse(
            center,
            [x, minor],
            [
                PositiveLength::new(4.0).unwrap(),
                PositiveLength::new(2.0).unwrap(),
            ],
            Some(angles(range)),
        )
        .unwrap()
    };
    assert_eq!(ellipse(y, [1.5, 0.5]), ellipse(y.scale(-1.0), [-1.5, -0.5]));
}

#[test]
fn a_concentric_relation_of_a_spatial_sketch_names_its_circles() {
    let placement = placement();
    let sketch = crate::record_ids::neutral_spatial_sketch_id(&placement);
    let curves = [curve(201, 1, None), curve(202, 2, None)];
    let circles = |second_center: Point3| {
        [
            (1, Point3::new(1.0, 2.0, 3.0), 4.0),
            (2, second_center, 2.0),
        ]
        .map(|(primary, center, radius)| {
            SpatialSketchEntity::new(
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch, primary, 0),
                sketch.clone(),
                SpatialSketchGeometry::circle(
                    center,
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    cadmpeg_ir::scalar::Length::new(radius).unwrap(),
                )
                .unwrap(),
            )
            .with_native_ref(Some(format!(
                "f3d:Design/BulkStream.dat:curve#{}",
                200 + primary
            )))
        })
    };
    let constraints = |entities: &[SpatialSketchEntity]| {
        project_spatial_sketch_constraints(
            std::slice::from_ref(&placement),
            &[relation(0x4, [201, 202])],
            &[],
            &curves,
            &[],
            entities,
            0.0,
        )
    };
    let entities = circles(Point3::new(1.0, 2.0, 3.0));
    let [constraint] = &constraints(&entities)[..] else {
        panic!("one concentric relation");
    };
    assert_eq!(
        constraint.definition,
        SpatialSketchConstraintDefinition::Concentric {
            first: entities[0].id().clone(),
            second: entities[1].id().clone(),
        }
    );
    assert!(constraints(&circles(Point3::new(1.0, 2.0, 4.0))).is_empty());
}

#[test]
fn a_later_non_spatial_placement_with_the_same_owner_does_not_hide_a_spatial_constraint() {
    let spatial = placement();
    let mut non_spatial = placement();
    non_spatial.id = "f3d:Design/BulkStream.dat:placement#999".to_owned();
    non_spatial.record_index = 999;
    let sketch = crate::record_ids::neutral_spatial_sketch_id(&spatial);
    let curves = [curve(201, 1, None), curve(202, 2, None)];
    let entities = [
        (1, Point3::new(1.0, 2.0, 3.0), 4.0),
        (2, Point3::new(1.0, 2.0, 3.0), 2.0),
    ]
    .map(|(primary, center, radius)| {
        SpatialSketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch, primary, 0),
            sketch.clone(),
            SpatialSketchGeometry::circle(
                center,
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                cadmpeg_ir::scalar::Length::new(radius).unwrap(),
            )
            .unwrap(),
        )
        .with_native_ref(Some(format!(
            "f3d:Design/BulkStream.dat:curve#{}",
            200 + primary
        )))
    });
    let constraints = project_spatial_sketch_constraints(
        &[spatial, non_spatial],
        &[relation(0x4, [201, 202])],
        &[],
        &curves,
        &[],
        &entities,
        0.0,
    );
    assert_eq!(constraints.len(), 1);
}

#[test]
fn spatial_midpoint_accepts_arc() {
    let placement = placement();
    let sketch = crate::record_ids::neutral_spatial_sketch_id(&placement);
    let point = SketchPoint::try_from(
        cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
            owner_reference: Some(42),
            coordinates: cadmpeg_ir::math::Point2::new(0.0, 5.0),
            ..crate::design::test_support::sketch_point_draft(
                "f3d:Design/BulkStream.dat:point#201".to_owned(),
                201,
            )
        },
    )
    .unwrap();
    let arc_curve = curve(202, 2, None);
    let entities = [
        SpatialSketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, 201),
            sketch.clone(),
            SpatialSketchGeometry::point(Point3::new(0.0, 5.0, 0.0)).unwrap(),
        )
        .with_native_ref(Some(point.id.clone())),
        SpatialSketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch, 2, 0),
            sketch.clone(),
            SpatialSketchGeometry::arc(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                cadmpeg_ir::scalar::Length::new(5.0).unwrap(),
                [
                    Angle::new(0.0).unwrap(),
                    Angle::new(std::f64::consts::PI).unwrap(),
                ],
            )
            .unwrap(),
        )
        .with_native_ref(Some(arc_curve.id.clone())),
    ];
    let constraints = project_spatial_sketch_constraints(
        &[placement],
        &[relation(0x1000, [201, 202])],
        &[point],
        &[arc_curve],
        &[],
        &entities,
        0.0,
    );
    assert!(matches!(
        constraints.as_slice(),
        [constraint] if matches!(
            constraint.definition,
            SpatialSketchConstraintDefinition::Midpoint { .. }
        )
    ));
}

#[test]
fn spatial_midpoint_of_a_line_far_from_the_origin_stays_finite() {
    const FAR: f64 = 1.0e308;
    let placement = placement();
    let sketch = crate::record_ids::neutral_spatial_sketch_id(&placement);
    let point = SketchPoint::try_from(
        cadmpeg_f3d_native::records::sketch_geometry::SketchPointDraft {
            owner_reference: Some(42),
            coordinates: cadmpeg_ir::math::Point2::new(FAR, 5.0),
            ..crate::design::test_support::sketch_point_draft(
                "f3d:Design/BulkStream.dat:point#201".to_owned(),
                201,
            )
        },
    )
    .unwrap();
    let line_curve = curve(202, 2, None);
    let entities = [
        SpatialSketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_point_id(&sketch, 201),
            sketch.clone(),
            SpatialSketchGeometry::point(Point3::new(FAR, 5.0, 0.0)).unwrap(),
        )
        .with_native_ref(Some(point.id.clone())),
        SpatialSketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch, 2, 0),
            sketch.clone(),
            SpatialSketchGeometry::line(Point3::new(FAR, 0.0, 0.0), Point3::new(FAR, 10.0, 0.0))
                .unwrap(),
        )
        .with_native_ref(Some(line_curve.id.clone())),
    ];
    let constraints = project_spatial_sketch_constraints(
        &[placement],
        &[relation(0x1000, [201, 202])],
        &[point],
        &[line_curve],
        &[],
        &entities,
        0.0,
    );
    assert!(matches!(
        constraints.as_slice(),
        [constraint] if matches!(
            constraint.definition,
            SpatialSketchConstraintDefinition::Midpoint { .. }
        )
    ));
}
