// SPDX-License-Identifier: Apache-2.0

use super::{saved_section_arc, saved_section_arc_carrier, section_arc_geometry, BTreeMap};
use crate::decode::section::SectionGeometry;
use crate::feature::definitions::{FeatureSegment, FeatureSegmentKind};
use crate::test_support::blank_definition;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_test_support::ids::mint;

fn saved_profile_fixture() -> (SketchId, Vec<(u32, SectionGeometry)>) {
    let sketch = mint::<SketchId>("creo:model:sketch#917");
    let mut geometries = Vec::new();
    geometries.push((
        30,
        SectionGeometry::arc(
            Point2::new(8.0, 8.0),
            Length::new(2.0).expect("radius"),
            Angle::new(0.0).expect("start angle"),
            Angle::new(std::f64::consts::TAU).expect("end angle"),
        )
        .expect("circle"),
    ));
    for (index, (start, end)) in [
        ([0.0, 0.0], [1.0, 0.0]),
        ([1.0, 0.0], [1.0, 1.0]),
        ([1.0, 1.0], [0.0, 1.0]),
        ([0.0, 1.0], [0.0, 0.0]),
    ]
    .into_iter()
    .enumerate()
    {
        geometries.push((
            10 + u32::try_from(index).expect("fixture value fits u32"),
            SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                .expect("line"),
        ));
    }
    (sketch, geometries)
}

#[test]
fn saved_profile_collections_preserve_circle_and_line_order() {
    let (sketch, geometries) = saved_profile_fixture();
    let profiles = super::saved_profile_chains(&sketch, &geometries);
    assert_eq!(profiles.len(), 2);
    assert_eq!(
        profiles[0][0].entity.as_str(),
        "creo:featdefs:sketch_entity#917:30"
    );
    assert_eq!(profiles[1].len(), 4);
    assert_eq!(
        profiles[1][0].entity.as_str(),
        "creo:featdefs:sketch_entity#917:10"
    );
}

#[test]
fn numerical_ranges_section_arc_radius_agreement_has_no_length_floor() {
    let segment = FeatureSegment {
        kind: FeatureSegmentKind::Arc([1, 2]),
        directions: [None; 3],
        center_id: Some(3),
        arc_orientation: Some(0),
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id: 4,
        body: Vec::new(),
        offset: 9,
    };
    for radius in [1e-10, 1.0, 1e100] {
        for (factor, accepted) in [(1.0, true), (5.0, false)] {
            let points =
                BTreeMap::from([(1, [radius, 0.]), (2, [0., factor * radius]), (3, [0., 0.])]);
            assert_eq!(section_arc_geometry(&points, &segment).is_some(), accepted);
        }
    }
}

#[test]
fn numerical_ranges_saved_section_arc_rejects_different_tiny_radii() {
    for factor in [1.0, 5.0] {
        let radius = 1e-10;
        let (definition, segment) = saved_arc_carrier_definition(
            [Some(0.); 3],
            None,
            [
                [Some(radius), Some(0.), Some(0.)],
                [Some(0.), Some(radius * factor), Some(0.)],
            ],
        );
        assert_eq!(
            saved_section_arc_carrier(&definition, &segment).is_some(),
            factor == 1.0
        );
    }
}

#[test]
fn numerical_ranges_saved_arc_entity_checks_endpoint_radii() {
    use crate::feature::definitions::{FeatureSavedArc, FeatureSavedEntity};
    const RADIUS: f64 = 1e-10;
    for (factor, accepted) in [(1.0, true), (5.0, false)] {
        let arc = FeatureSavedEntity::Arc(FeatureSavedArc {
            entity_id: 30,
            center: [Some(0.); 3],
            radius: Some(RADIUS),
            endpoints: [
                [Some(RADIUS), Some(0.), Some(0.)],
                [Some(0.), Some(RADIUS * factor), Some(0.)],
            ],
            parameters: [None; 2],
            body: Vec::new(),
            offset: 0,
        });
        assert_eq!(
            super::saved_section_entity_geometry(&arc).is_some(),
            accepted
        );
    }
}

#[test]
fn a_rounded_section_corner_uses_a_quarter_turn_from_its_first_point() {
    let mut segment = crate::test_support::feature_segment(FeatureSegmentKind::Arc([1, 2]), 9, 0);
    segment.center_id = Some(3);
    segment.arc_orientation = Some(0);
    let points = BTreeMap::from([(1, [2.0, 1.0]), (2, [1.0, 2.0]), (3, [1.0, 1.0])]);
    let geometry = section_arc_geometry(&points, &segment).expect("rounded corner");
    let SectionGeometry::Arc {
        start_angle,
        end_angle,
        ..
    } = &geometry
    else {
        panic!("circular corner");
    };
    assert_eq!(start_angle.get(), 0.0);
    assert!((end_angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    let mut outline = vec![(9, geometry)];
    for (id, start, end) in [
        (10, [1.0, 2.0], [0.0, 2.0]),
        (11, [0.0, 2.0], [0.0, 0.0]),
        (12, [0.0, 0.0], [2.0, 0.0]),
        (13, [2.0, 0.0], [2.0, 1.0]),
    ] {
        outline.push((
            id,
            SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
                .expect("outline line"),
        ));
    }
    let sketch = SketchId::mint("creo:model:sketch#917".to_string()).expect("sketch");
    let profiles = super::saved_profile_chains(&sketch, &outline);
    let [profile] = profiles.as_slice() else {
        panic!("one closed outline");
    };
    assert_eq!(profile.len(), 5);
    assert!(profile.iter().all(|entity| !entity.reversed));
    for orientation in [None, Some(1)] {
        segment.arc_orientation = orientation;
        assert_eq!(section_arc_geometry(&points, &segment), None);
    }
}

#[test]
fn saved_arc_parameters_must_match_the_ordered_endpoints_modulo_a_turn() {
    use crate::feature::definitions::{FeatureSavedArc, FeatureSavedEntity};
    let arc = |parameters| {
        FeatureSavedEntity::Arc(FeatureSavedArc {
            entity_id: 30,
            center: [Some(0.0); 3],
            radius: Some(1.0),
            endpoints: UNIT_ENDPOINTS,
            parameters,
            body: Vec::new(),
            offset: 0,
        })
    };
    for parameters in [
        [None; 2],
        [Some(0.0), Some(std::f64::consts::FRAC_PI_2)],
        [
            Some(std::f64::consts::TAU),
            Some(-3.0 * std::f64::consts::FRAC_PI_2),
        ],
    ] {
        let (_, geometry, _) =
            super::saved_section_entity_geometry(&arc(parameters)).expect("stated arc");
        let SectionGeometry::Arc {
            start_angle,
            end_angle,
            ..
        } = geometry
        else {
            panic!("arc");
        };
        assert_eq!(start_angle.get(), 0.0);
        assert_eq!(end_angle.get(), std::f64::consts::FRAC_PI_2);
    }
    for parameters in [
        [Some(std::f64::consts::FRAC_PI_2), Some(0.0)],
        [Some(0.01), None],
        [None, Some(0.01)],
        [Some(f64::INFINITY), None],
    ] {
        assert_eq!(super::saved_section_entity_geometry(&arc(parameters)), None);
    }
}

const UNIT_ENDPOINTS: [[Option<f64>; 3]; 2] = [
    [Some(1.0), Some(0.0), Some(0.0)],
    [Some(0.0), Some(1.0), Some(0.0)],
];

#[test]
fn a_saved_arc_entity_takes_a_missing_radius_or_center_coordinate_from_its_ends() {
    use crate::feature::definitions::{FeatureSavedArc, FeatureSavedEntity};
    let geometry = |center, radius| {
        super::saved_section_entity_geometry(&FeatureSavedEntity::Arc(FeatureSavedArc {
            entity_id: 30,
            center,
            radius,
            endpoints: UNIT_ENDPOINTS,
            parameters: [None; 2],
            body: Vec::new(),
            offset: 0,
        }))
    };
    let complete = geometry([Some(0.0); 3], Some(1.0));
    assert!(complete.is_some());
    for (center, radius) in [
        ([Some(0.0); 3], None),
        ([None, Some(0.0), None], None),
        ([Some(0.0), None, None], Some(1.0)),
    ] {
        assert_eq!(geometry(center, radius), complete);
    }
    assert_eq!(geometry([None; 3], Some(1.0)), None);
}

fn saved_arc_carrier_definition(
    center: [Option<f64>; 3],
    radius: Option<f64>,
    endpoints: [[Option<f64>; 3]; 2],
) -> (
    crate::feature::definitions::FeatureDefinition,
    FeatureSegment,
) {
    use crate::feature::definitions::{
        FeatureDefinition, FeatureOrderRow, FeatureOrderTable, FeatureSavedArc, FeatureSavedEntity,
        FeatureSavedSection,
    };
    let segment = FeatureSegment {
        kind: FeatureSegmentKind::Arc([1, 2]),
        directions: [None; 3],
        center_id: Some(3),
        arc_orientation: Some(0),
        vertical_horizontal: None,
        radius_ref: None,
        radius2_ref: None,
        external_id: 4,
        body: Vec::new(),
        offset: 9,
    };
    let definition = FeatureDefinition {
        order_table: Some(FeatureOrderTable {
            offset: 8,
            ..crate::test_support::order_table(vec![FeatureOrderRow {
                external_id: 4,
                internal_id: 30,
                bitmask: 0,
                offset: 10,
            }])
        }),
        saved_section: Some(FeatureSavedSection {
            entities: vec![FeatureSavedEntity::Arc(FeatureSavedArc {
                entity_id: 30,
                center,
                radius,
                endpoints,
                parameters: [None; 2],
                body: Vec::new(),
                offset: 20,
            })],
            offset: 18,
        }),
        ..blank_definition(5, Some(6))
    };
    (definition, segment)
}

#[test]
fn saved_arc_nonfinite_stored_radius_is_not_a_carrier() {
    let (definition, segment) =
        saved_arc_carrier_definition([Some(0.0); 3], Some(f64::INFINITY), UNIT_ENDPOINTS);
    assert!(saved_section_arc_carrier(&definition, &segment).is_none());
}

#[test]
fn saved_arc_reading_requires_the_joined_segment_sense_and_agreeing_angles() {
    let (mut definition, mut segment) =
        saved_arc_carrier_definition([Some(0.0); 3], Some(1.0), UNIT_ENDPOINTS);
    for (orientation, parameters, readable) in [
        (
            Some(0),
            [Some(0.0), Some(std::f64::consts::FRAC_PI_2)],
            true,
        ),
        (
            Some(0),
            [Some(std::f64::consts::FRAC_PI_2), Some(0.0)],
            false,
        ),
        (Some(1), [None; 2], false),
        (None, [None; 2], false),
    ] {
        segment.arc_orientation = orientation;
        definition.segments = Some(crate::test_support::segment_table(vec![segment.clone()]));
        let entity = definition
            .saved_section
            .as_mut()
            .expect("saved section")
            .entities
            .first_mut()
            .expect("saved entity");
        let crate::feature::definitions::FeatureSavedEntity::Arc(arc) = entity else {
            panic!("arc");
        };
        arc.parameters = parameters;
        let entity = definition
            .saved_section
            .as_ref()
            .expect("saved section")
            .entities
            .first()
            .expect("saved entity");
        assert_eq!(
            super::definition_saved_geometry(&definition, entity).is_some(),
            readable
        );
        assert_eq!(saved_section_arc(&definition, &segment).is_some(), readable);
        assert_eq!(
            saved_section_arc_carrier(&definition, &segment).is_some(),
            readable
        );
    }
}

#[test]
fn saved_arc_nonfinite_stored_center_is_not_a_carrier() {
    let (definition, segment) = saved_arc_carrier_definition(
        [Some(f64::NAN), Some(0.0), Some(0.0)],
        Some(2.0),
        UNIT_ENDPOINTS,
    );
    assert!(saved_section_arc_carrier(&definition, &segment).is_none());
}

#[test]
fn saved_arc_overflowing_endpoint_radius_is_not_geometry() {
    let (mut definition, segment) =
        saved_arc_carrier_definition([Some(0.0); 3], Some(2.0), UNIT_ENDPOINTS);
    let Some(crate::feature::definitions::FeatureSavedEntity::Arc(arc)) = definition
        .saved_section
        .as_mut()
        .and_then(|section| section.entities.first_mut())
    else {
        panic!("saved arc fixture");
    };
    arc.endpoints[0] = [Some(f64::MAX), Some(f64::MAX), Some(0.0)];
    arc.endpoints[1] = [Some(0.0), Some(2.0), Some(0.0)];
    assert!(saved_section_arc(&definition, &segment).is_none());
}

#[test]
fn two_full_turns_of_one_circle_agree() {
    for (saved_radius, agree) in [(2.0, true), (3.0, false)] {
        let start = [Some(saved_radius), Some(0.0), Some(0.0)];
        let (definition, segment) =
            saved_arc_carrier_definition([Some(0.0); 3], Some(saved_radius), [start; 2]);
        let points = BTreeMap::from([(1, [2.0, 0.0]), (2, [2.0, 0.0]), (3, [0.0, 0.0])]);
        let geometry = super::resolved_section_segment_geometry(&definition, &points, &segment);
        assert_eq!(geometry.is_some(), agree);
        assert!(geometry.is_none_or(|geometry| super::is_full_circle_geometry(&geometry)));
    }
}
