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
        construction: false,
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
        construction: false,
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

/// A section of the lines 4, 5, and 6 whose saved rows 0, 1, and 2 are
/// `(-250, 0) (250, 0)`, `(250, 0) (250, 400)`, and `(250, 400) (-250, 400)`.
fn three_line_section(
    declared_order_rows: u8,
    first: [u8; 3],
    later: &[u8],
) -> crate::feature::definitions::FeatureDefinition {
    let mut payload = b"feat_defs_917\0\xe0\x00segtab_ptr\0\xf8\x03\xf7\x4d\xfb\xe2\
        \xe0\x01type\0\x02\xe0\x01dir\0\xf8\x03\x01\x00\xe4\
        \xe0\x01pointid\0\xf8\x02\x00\x01\xe0\x01cntrid\0\xf6\
        \xe0\x01arcorient\0\x00\xe0\x01verhor\0\x01\
        \xe0\x01radius\0\xf6\xe0\x01radius2\0\xf6\xe0\x01ext_id\0\x04\xf2\xf7\x4d\xe2\
        \x02\x00\x01\x00\x01\x02\xf6\x00\x00\xf6\xf6\x05\xe2\
        \x02\x01\x00\xe4\x02\x03\xf6\x00\x01\xf6\xf6\x06\xe2\
        \xe0\x00order_table\0\xf8"
        .to_vec();
    payload.push(declared_order_rows);
    payload.extend_from_slice(b"\xf7\x42\xfb\xe2");
    for (label, value) in [
        b"\xe0\x01ext_id\0".as_slice(),
        b"\xe0\x01int_id\0",
        b"\xe0\x01bitmask\0",
    ]
    .into_iter()
    .zip(first)
    {
        payload.extend_from_slice(label);
        payload.push(value);
    }
    payload.extend_from_slice(b"\xf1\xf7\x42\xe2");
    payload.extend_from_slice(later);
    payload.extend_from_slice(
        b"\xe0\x01order_rg_united\0\xf2\x00\
        \xe0\x00p_saved_result\0\xe3\xe0\x00entity(line)\0\
        \xe3\xf7\x50\x00\xf7\x51\xe2\xf1\xf7\x52\
        \x48\x6f\x40\x18\xe4\x2f\x6f\x40\x18\xe4\xf1\xf7\x53\
        \xe3\x01\xe2\x2f\x6f\x40\x18\xe4\x2f\x6f\x40\x2f\x79\x00\x18\
        \xe3\x02\xe2\x2f\x6f\x40\x2f\x79\x00\x18\x48\x6f\x40\x2f\x79\x00\x18\
        \xe0\x01next\0",
    );
    let mut definitions =
        crate::feature::definitions::definitions(&payload).expect("one section definition");
    assert_eq!(definitions.len(), 1);
    definitions.remove(0)
}

fn saved_line_of(
    definition: &crate::feature::definitions::FeatureDefinition,
    external_id: u32,
) -> Option<SectionGeometry> {
    let segment = definition
        .segments
        .as_ref()
        .and_then(|table| table.segment(external_id))
        .expect("section line");
    super::saved_section_line_geometry(definition, segment)
}

fn line(start: [f64; 2], end: [f64; 2]) -> Option<SectionGeometry> {
    SectionGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1])).ok()
}

#[test]
fn the_first_order_row_joins_the_first_saved_line_to_its_segment() {
    let definition = three_line_section(3, [4, 0, 2], b"\x05\x01\x00\xe2\x06\x02\x04");

    let first = line([-250.0, 0.0], [250.0, 0.0]);
    assert!(first.is_some());
    assert_eq!(saved_line_of(&definition, 4), first);
    assert_eq!(
        saved_line_of(&definition, 5),
        line([250.0, 0.0], [250.0, 400.0])
    );
    assert_eq!(
        saved_line_of(&definition, 6),
        line([250.0, 400.0], [-250.0, 400.0])
    );
    let saved = definition.saved_section.expect("saved section");
    let Some(crate::feature::definitions::FeatureSavedEntity::Line(row)) = saved.entities.first()
    else {
        panic!("first saved line");
    };
    assert_eq!(row.entity_id, 0);
    assert_eq!(row.references, [0x50, 0x51, 0x52, 0x53]);
}

#[test]
fn a_contradicted_first_order_row_leaves_all_saved_joins_unread() {
    let definition = three_line_section(
        4,
        [5, 1, 0],
        b"\x04\x00\x02\xe2\x05\x07\x01\xe2\x06\x02\x04",
    );

    assert!(!definition
        .order_table
        .as_ref()
        .is_some_and(crate::feature::definitions::FeatureOrderTable::is_complete));
    assert_eq!(saved_line_of(&definition, 4), None);
    assert_eq!(saved_line_of(&definition, 5), None);
    assert_eq!(saved_line_of(&definition, 6), None);
}

#[test]
fn the_missing_line_is_a_trimmed_line_that_no_order_row_names() {
    let order_row = |external_id, internal_id| crate::feature::definitions::FeatureOrderRow {
        external_id,
        internal_id,
        bitmask: 0,
        offset: 0,
    };
    let saved_line = |entity_id, [start, end]: [[f64; 2]; 2], offset| {
        crate::feature::definitions::FeatureSavedEntity::Line(
            crate::feature::definitions::FeatureSavedLine {
                entity_id,
                references: Vec::new(),
                attributes: Vec::new(),
                endpoints: [start, end].map(|[u, v]| [Some(u), Some(v), Some(0.0)]),
                body: Vec::new(),
                offset,
            },
        )
    };
    let segments = [4, 5, 6, 8, 9]
        .into_iter()
        .zip(40_usize..)
        .map(|(external_id, offset)| FeatureSegment {
            vertical_horizontal: Some(1),
            ..crate::test_support::feature_segment(
                FeatureSegmentKind::Line([1, 2]),
                external_id,
                offset,
            )
        })
        .collect();
    let mut definition = crate::feature::definitions::FeatureDefinition {
        segments: Some(crate::test_support::segment_table(segments)),
        trim_entities: Some(crate::feature::definitions::FeatureTrimEntityTable {
            declared_count: None,
            entity_ref: None,
            entry_ref: None,
            buckets: Vec::new(),
            rows: vec![crate::feature::definitions::FeatureTrimEntity {
                external_id: 5,
                mode: Some(0),
                vertices: [1, 2],
                kind: crate::feature::definitions::TrimEntityKind::Line,
                offset: 30,
            }],
            solved_external_ids: vec![5],
            offset: 28,
        }),
        order_table: Some(crate::test_support::order_table(vec![
            order_row(4, 0),
            order_row(6, 1),
            order_row(8, 2),
            order_row(9, 7),
        ])),
        saved_section: Some(crate::feature::definitions::FeatureSavedSection {
            entities: vec![
                saved_line(0, [[0.0, 0.0], [1.0, 0.0]], 1),
                saved_line(1, [[1.0, 0.0], [1.0, 1.0]], 2),
                saved_line(2, [[1.0, 1.0], [2.0, 1.0]], 3),
                saved_line(7, [[2.0, 1.0], [2.0, 0.0]], 4),
            ],
            offset: 0,
        }),
        ..blank_definition(5, Some(6))
    };
    assert_eq!(
        super::saved_section_missing_line_geometry(&definition),
        line([0.0, 0.0], [2.0, 0.0]).map(|geometry| (41, geometry))
    );

    definition.order_table = Some(crate::test_support::order_table(vec![
        order_row(5, 1),
        order_row(4, 0),
        order_row(6, 2),
        order_row(5, 7),
    ]));
    assert_eq!(
        super::saved_section_missing_line_geometry(&definition),
        None
    );
}

/// A repeated section of the lines 4, 5, and 6 of `three_line_section`. No
/// table and no saved row in it has a name.
fn repeated_three_line_section(
    first_segment: &[u8],
) -> crate::feature::definitions::FeatureDefinition {
    let mut payload = b"feat_defs_917\0\xe0\x00order_table\0\xf8\x01\xf7\x42\xfb\xe2\
        \xe0\x01ext_id\0\x04\xe0\x01int_id\0\x00\xe0\x01bitmask\0\x00\xf1\xf7\x42\xe2\
        \xe0\x01order_rg_united\0\
        \xe3S2D0001\0\xf8\x03\xf7\x4d\xfb\xe2\xf7\x4e"
        .to_vec();
    payload.extend_from_slice(first_segment);
    payload.extend_from_slice(
        b"\xf1\xf7\x1b\xe3\xe2\x00\xf6\xf2\xf7\x4d\xe2\
        \x02\x00\x01\x00\x01\x02\xf6\x00\x00\xf6\xf6\x05\xe2\
        \x02\x01\x00\xe4\x02\x03\xf6\x00\x01\xf6\xf6\x06\xe2\
        \xf8\x03\xf7\x42\xfb\xe2\xf7\x43\x04\x00\x02\xf1\xf7\x42\xe2\
        \x05\x01\x00\xe2\x06\x02\x04\xe2\
        \xe3\x00\xf7\x51\xe2\x48\x6f\x40\x18\xe4\x2f\x6f\x40\x18\xe4\
        \xe3\x01\xe2\x2f\x6f\x40\x18\xe4\x2f\x6f\x40\x2f\x79\x00\x18\
        \xe3\x02\xe2\x2f\x6f\x40\x2f\x79\x00\x18\x48\x6f\x40\x2f\x79\x00\x18\xe3",
    );
    let (_, mut repeated) =
        crate::feature::definitions::definitions_and_positional_replays(&payload)
            .expect("one named and one repeated section");
    assert_eq!(repeated.len(), 1);
    repeated.remove(0)
}

fn saved_line_ids(definition: &crate::feature::definitions::FeatureDefinition) -> Vec<u32> {
    definition
        .saved_section
        .iter()
        .flat_map(|section| &section.entities)
        .map(|entity| match entity {
            crate::feature::definitions::FeatureSavedEntity::Line(line) => line.entity_id,
            _ => panic!("saved line"),
        })
        .collect()
}

#[test]
fn the_first_saved_line_of_a_repeated_section_joins_the_first_segment() {
    let definition =
        repeated_three_line_section(b"\x02\x01\x00\xe4\x00\x01\xf6\x00\x01\xf6\xf6\x04\xe2");

    assert_eq!(saved_line_ids(&definition), [0, 1, 2]);
    let first = line([-250.0, 0.0], [250.0, 0.0]);
    assert!(first.is_some());
    assert_eq!(saved_line_of(&definition, 4), first);
    assert_eq!(
        saved_line_of(&definition, 5),
        line([250.0, 0.0], [250.0, 400.0])
    );
    assert_eq!(
        saved_line_of(&definition, 6),
        line([250.0, 400.0], [-250.0, 400.0])
    );
}

#[test]
fn an_unread_first_segment_leaves_only_its_saved_line_unread() {
    let definition =
        repeated_three_line_section(b"\x02\x01\x00\xe4\x00\x01\xf6\x00\x01\xf6\x04\xe2");

    let segments = definition.segments.as_ref().expect("segment table");
    assert!(!segments.is_complete());
    assert!(!segments.rows.contains_id(4));
    assert_eq!(saved_line_ids(&definition), [1, 2]);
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

#[test]
fn a_loose_line_at_a_corner_keeps_the_saved_loop() {
    let (sketch, mut geometries) = saved_profile_fixture();
    geometries.push((
        20,
        SectionGeometry::line(Point2::new(1.0, 1.0), Point2::new(3.0, 3.0)).expect("line"),
    ));
    let profiles = super::saved_profile_chains(&sketch, &geometries);
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[1].len(), 4);
}
