//! Tests for the `reference_geometry` module.

use super::super::curves::SketchPlaneUAxisSource;
use super::super::datums::Datums;
use super::super::{CLASS_MARKER, NAME_MARKER};
use super::{
    angled_reference_plane_frame_candidates, compact_offset_plane_source,
    compact_reference_plane_frame, constraint_midplane_frame, constraint_reference_plane_frame,
    explicit_reference_axis_frame, explicit_reference_plane_frame, fixed_reference_plane_frame,
    legacy_reference_axis_triads, matrix_reference_plane_frame,
    offset_plane_reference_frame_matches, offset_reference_plane_frame_pair,
    plane_intersection_axis_frame, plane_intersection_axis_sources,
    reconcile_reference_plane_frame_with_source, reference_plane_frame_key,
    resolved_reference_point, sketch_block_identity_normalization_origin,
    sketch_block_record_origin, MINIMAL_REFERENCE_PLANE_FRAME_LEN,
};
use crate::layout::constructed_reference_plane_fixed_frame as fixed_plane;
use crate::layout::constructed_reference_plane_matrix_frame as matrix_plane;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputClass, FeatureInputLane, FeatureInputName,
};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::{BTreeMap, HashMap};

const REFERENCE_POINT_NAME_END: usize = NAME_MARKER.len() + 1 + 12;

fn reference_point_lane(layout: usize, form: u16, point: [f64; 3]) -> FeatureInputLane {
    let name = "Point1";
    let name_end = REFERENCE_POINT_NAME_END;
    let point_start = name_end + layout;
    let mut payload = vec![0; point_start + 34];
    payload[..NAME_MARKER.len()].copy_from_slice(NAME_MARKER);
    payload[NAME_MARKER.len()] = u8::try_from(name.encode_utf16().count()).unwrap();
    for (index, code_unit) in name.encode_utf16().enumerate() {
        let start = NAME_MARKER.len() + 1 + index * 2;
        payload[start..start + 2].copy_from_slice(&code_unit.to_le_bytes());
    }
    payload[name_end..name_end + 8].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0xc0]);
    payload[name_end + 8..name_end + 12].copy_from_slice(&2080_u32.to_le_bytes());
    for (index, value) in point.into_iter().enumerate() {
        let start = point_start + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[point_start + 24..point_start + 26].copy_from_slice(&form.to_le_bytes());
    FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(2080),
            value: name.into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

fn reference_point_history() -> FeatureHistory {
    FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![Feature {
            id: "point".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(2080),
            ordinal: 0,
            name: "Point1".into(),
            kind: "3DPoint".into(),
            input_class: Some("moRefPoint_c".into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }
}

#[test]
fn solved_reference_point_layouts_project_to_a_datum_point() {
    for (layout, form) in [(243, 4), (247, 4), (247, 5), (259, 5)] {
        let lane = reference_point_lane(layout, form, [0.125, -0.25, 0.0]);
        let histories = vec![reference_point_history()];
        let datums = Datums {
            points: super::reference_points(&histories, &[lane]),
            ..Datums::default()
        };
        assert_eq!(datums.points["point"], Point3::new(125.0, -250.0, 0.0));
    }

    let mut lanes = [
        reference_point_lane(243, 5, [0.125, -0.25, 0.0]),
        reference_point_lane(259, 5, [0.5, -0.25, 0.0]),
    ];
    lanes[1].id = "lane-2".into();
    lanes[1].names[0].parent = "lane-2".into();
    assert!(super::reference_points(&[reference_point_history()], &lanes).is_empty());
}

#[test]
fn solved_reference_point_requires_one_complete_layout() {
    let mut lane = reference_point_lane(259, 5, [0.125, -0.25, 0.5]);
    let name = lane.names[0].clone();
    let end = lane.native_payload.len();
    assert_eq!(
        resolved_reference_point(&lane.native_payload, &name, end),
        Some(Point3::new(125.0, -250.0, 500.0))
    );
    assert_eq!(
        resolved_reference_point(&lane.native_payload, &name, end - 1),
        None
    );

    lane.native_payload[REFERENCE_POINT_NAME_END + 8..REFERENCE_POINT_NAME_END + 12]
        .copy_from_slice(&2081_u32.to_le_bytes());
    assert_eq!(
        resolved_reference_point(&lane.native_payload, &name, end),
        None
    );
    lane.native_payload[REFERENCE_POINT_NAME_END + 8..REFERENCE_POINT_NAME_END + 12]
        .copy_from_slice(&2080_u32.to_le_bytes());
    lane.native_payload[REFERENCE_POINT_NAME_END + 259..REFERENCE_POINT_NAME_END + 259 + 8]
        .copy_from_slice(&f64::NAN.to_le_bytes());
    assert_eq!(
        resolved_reference_point(&lane.native_payload, &name, end),
        None
    );

    let mut lane = reference_point_lane(243, 5, [0.0, 0.0, 3.0]);
    lane.native_payload
        .resize(REFERENCE_POINT_NAME_END + 259 + 34, 0);
    let second = REFERENCE_POINT_NAME_END + 259;
    for (index, value) in [3.0_f64, f64::from_bits(5), 0.0].into_iter().enumerate() {
        let start = second + index * 8;
        lane.native_payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    lane.native_payload[second + 24..second + 26].copy_from_slice(&5_u16.to_le_bytes());
    assert_eq!(
        resolved_reference_point(
            &lane.native_payload,
            &lane.names[0],
            lane.native_payload.len()
        ),
        None
    );
}

#[test]
fn the_middle_reference_point_layout_requires_its_form_and_its_whole_record() {
    let read = |lane: &FeatureInputLane, end: usize| {
        resolved_reference_point(&lane.native_payload, &lane.names[0], end)
    };
    let mut lane = reference_point_lane(247, 4, [0.125, -0.25, 0.5]);
    let end = lane.native_payload.len();
    assert_eq!(read(&lane, end), Some(Point3::new(125.0, -250.0, 500.0)));
    assert_eq!(read(&lane, end - 1), None);

    let form = REFERENCE_POINT_NAME_END + 271;
    lane.native_payload[form..form + 2].copy_from_slice(&6_u16.to_le_bytes());
    assert_eq!(read(&lane, end), None);
}

#[test]
fn a_reference_point_header_has_either_schema_byte_and_no_other() {
    let mut lane = reference_point_lane(259, 5, [0.125, -0.25, 0.5]);
    let end = lane.native_payload.len();
    for (schema, expected) in [
        (0xc0, Some(Point3::new(125.0, -250.0, 500.0))),
        (0x40, Some(Point3::new(125.0, -250.0, 500.0))),
        (0x80, None),
        (0, None),
    ] {
        lane.native_payload[REFERENCE_POINT_NAME_END + 7] = schema;
        assert_eq!(
            resolved_reference_point(&lane.native_payload, &lane.names[0], end),
            expected
        );
    }

    lane.native_payload[REFERENCE_POINT_NAME_END + 7] = 0x40;
    lane.native_payload[REFERENCE_POINT_NAME_END + 6] = 1;
    assert_eq!(
        resolved_reference_point(&lane.native_payload, &lane.names[0], end),
        None
    );
}

#[test]
fn a_reference_point_that_two_layouts_place_apart_has_no_position() {
    let mut lane = reference_point_lane(247, 4, [0.0, -0.25, 0.5]);
    let end = REFERENCE_POINT_NAME_END + 293;
    lane.native_payload.resize(end, 0);
    let read = |lane: &FeatureInputLane| {
        resolved_reference_point(&lane.native_payload, &lane.names[0], end)
    };
    assert_eq!(read(&lane), Some(Point3::new(0.0, -250.0, 500.0)));

    let long_form = REFERENCE_POINT_NAME_END + 283;
    lane.native_payload[long_form..long_form + 2].copy_from_slice(&5_u16.to_le_bytes());
    assert_eq!(read(&lane), None);
}

#[test]
fn sketch_block_terminal_identity_carries_its_origin() {
    let mut payload = vec![0; 100];
    payload[8..12].copy_from_slice(&[0xff; 4]);
    payload[20..26].copy_from_slice(&[0x02, 0, 0, 0, 0, 0]);
    payload[26..28].copy_from_slice(&17_u16.to_le_bytes());
    payload[48..52].copy_from_slice(&[0, 0, 1, 0]);
    payload[52..54].copy_from_slice(&[0x73, 0x81]);
    for (index, value) in [0.125_f64, -0.25, 0.0].into_iter().enumerate() {
        let start = 54 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert_eq!(
        sketch_block_record_origin(&payload, 0, payload.len()),
        Some(Point3::new(125.0, -250.0, 0.0))
    );

    payload[52..].fill(0);
    payload[52..56].copy_from_slice(CLASS_MARKER);
    payload[56..58].copy_from_slice(&17_u16.to_le_bytes());
    payload[58..75].copy_from_slice(b"moAbsolutePoint_c");
    for (index, value) in [-1.0_f64, -0.125, 0.0].into_iter().enumerate() {
        let start = 75 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert_eq!(
        sketch_block_record_origin(&payload, 0, payload.len()),
        Some(Point3::new(-1000.0, -125.0, 0.0))
    );
    assert_eq!(sketch_block_record_origin(&payload, 0, 98), None);
}

#[test]
fn sketch_block_identity_normalization_is_inverted_for_placement() {
    let mut payload = vec![0; 300];
    payload.extend_from_slice(CLASS_MARKER);
    payload.extend_from_slice(&7_u16.to_le_bytes());
    payload.extend_from_slice(b"sgBlock");
    let body = payload.len();
    payload.resize(body + 192, 0);
    payload[body + 4..body + 8].copy_from_slice(&28_u32.to_le_bytes());
    payload[body + 8..body + 10].copy_from_slice(&[0xff, 0xff]);
    payload[body + 13..body + 17].copy_from_slice(&[0xff; 4]);
    payload[body + 21..body + 25].copy_from_slice(&[0, 0, 0x80, 0xbf]);
    for (index, value) in [1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
        .into_iter()
        .enumerate()
    {
        let start = body + 72 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[body + 144..body + 152].copy_from_slice(&1_u64.to_le_bytes());
    for (index, value) in [-0.21_f64, 0.661, 0.0].into_iter().enumerate() {
        let start = body + 152 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[body + 176..body + 184].copy_from_slice(&1.0_f64.to_le_bytes());

    assert_eq!(
        sketch_block_identity_normalization_origin(&payload, 200, payload.len(), 28),
        Some(Point3::new(210.0, -661.0, 0.0))
    );
    assert_eq!(
        sketch_block_identity_normalization_origin(&payload, 200, payload.len(), 29),
        None
    );
    assert_eq!(
        sketch_block_identity_normalization_origin(&payload, 200, payload.len() - 1, 28),
        None
    );

    let mut history = reference_point_history();
    let feature = &mut history.features[0];
    feature.source_id = FeatureSource::from_value(28);
    feature.input_class = Some("moSketchBlockInst_c".into());
    feature.properties.insert(
        cadmpeg_core::nonblank_literal!("BlockOrigin"),
        "210mm,-661mm,0mm".into(),
    );
    let mut lane = reference_point_lane(243, 4, [0.0; 3]);
    lane.names[0].offset = 200;
    lane.names[0].object_id = ObjectId::from_value(28);
    lane.native_payload = payload.clone().into();
    let placement = |lane: &FeatureInputLane| {
        crate::history::project::sketch::sketch_block_placement(
            &history.features[0],
            &history,
            std::slice::from_ref(lane),
        )
    };
    assert!(placement(&lane).is_some());
    let mut ambiguous = lane.clone();
    ambiguous.names.push(ambiguous.names[0].clone());
    assert!(crate::history::project::sketch::sketch_block_placement(
        &history.features[0],
        &history,
        &[lane.clone(), ambiguous],
    )
    .is_none());
    let mut conflicting = lane.clone();
    conflicting.native_payload[body + 72..body + 80].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(crate::history::project::sketch::sketch_block_placement(
        &history.features[0],
        &history,
        &[lane.clone(), conflicting],
    )
    .is_none());
    lane.native_payload[body + 184..body + 192].copy_from_slice(&1_u64.to_le_bytes());
    assert!(placement(&lane).is_none());
    lane.native_payload[body + 184..body + 192].copy_from_slice(&0_u64.to_le_bytes());
    lane.native_payload[body + 72..body + 80].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(placement(&lane).is_none());
    lane.native_payload = vec![0; payload.len()].into();
    assert!(placement(&lane).is_none());
}

#[test]
fn plane_intersection_axis_requires_two_complete_known_references() {
    let record = |source: u32, object: u8, selector: u8| {
        let mut bytes = vec![0; 46];
        bytes[..4].copy_from_slice(&source.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x6255_5715u32.to_le_bytes());
        bytes[14..16].copy_from_slice(&[1, 0]);
        bytes[22] = object;
        bytes[30] = selector;
        bytes[38..46].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff]);
        bytes
    };
    let mut payload = record(17, 0xb6, 3);
    payload.extend_from_slice(&record(23, 0x98, 0));
    let known = [17, 23].into_iter().collect();
    assert_eq!(
        plane_intersection_axis_sources(&payload, &known),
        Some([17, 23])
    );

    payload.pop();
    assert_eq!(plane_intersection_axis_sources(&payload, &known), None);
    let incomplete = record(17, 0xb6, 3);
    assert_eq!(plane_intersection_axis_sources(&incomplete, &known), None);
}

#[test]
fn legacy_reference_axis_triad_requires_consecutive_native_records() {
    let feature = |ordinal: u32, source: u32, class: &str| Feature {
        id: format!("feature-{ordinal}"),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal,
        name: String::new(),
        kind: String::new(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::default(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    let mut features = (0..3)
        .map(|index| feature(10 + index, 40 + index, "moRefPlane_c"))
        .chain((0..3).map(|index| feature(13 + index, 43 + index, "moRefAxis_c")))
        .collect::<Vec<_>>();
    assert_eq!(
        legacy_reference_axis_triads(&features),
        vec![super::ReferenceAxisTriad(
            [3, 4, 5],
            [[40, 41], [40, 42], [42, 41]]
        )]
    );

    features.insert(3, feature(99, 4, "moRefPlane_c"));
    assert_eq!(
        legacy_reference_axis_triads(&features),
        vec![super::ReferenceAxisTriad(
            [4, 5, 6],
            [[40, 41], [40, 42], [42, 41]]
        )]
    );

    features[5].source_id = FeatureSource::from_value(99);
    assert!(legacy_reference_axis_triads(&features).is_empty());
}

#[test]
fn plane_intersection_axis_uses_the_closest_point_to_the_origin() {
    let first = (
        Point3::new(2.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    let second = (
        Point3::new(0.0, -3.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    assert_eq!(
        plane_intersection_axis_frame(first, second),
        Some((Point3::new(2.0, -3.0, 0.0), Vector3::new(0.0, 0.0, 1.0),))
    );

    let parallel = (
        Point3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    assert_eq!(plane_intersection_axis_frame(first, parallel), None);
}

#[test]
fn explicit_reference_axis_requires_redundant_collinear_witnesses() {
    let mut record = vec![0; 88];
    for (offset, value) in [
        (0, 0.25_f64),
        (8, -0.4),
        (16, 0.1),
        (24, 0.25),
        (32, 0.6),
        (40, 0.1),
        (48, 0.0),
        (56, -0.5),
        (64, 0.0),
        (72, 1.0),
        (80, 0.0),
    ] {
        record[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let mut payload = vec![0xaa; 17];
    payload.extend_from_slice(&record);
    payload.extend_from_slice(&[0xbb; 11]);
    assert_eq!(
        explicit_reference_axis_frame(&payload),
        Some((Point3::new(250.0, 0.0, 100.0), Vector3::new(0.0, 1.0, 0.0),))
    );

    record[24..32].copy_from_slice(&0.5_f64.to_le_bytes());
    assert_eq!(explicit_reference_axis_frame(&record), None);
}

#[test]
fn explicit_reference_axis_ignores_shifted_window_of_axis_along_z() {
    // A line from the origin along +Z: the zeros around the scalars let a window one scalar
    // later read a second unit-direction frame along +Y. Only the first agrees with its
    // parameters, which are the end-point coordinates along the direction.
    let mut payload = vec![0xaa; 24];
    for value in [
        0.0_f64, 0.0, 0.0, 0.0, 0.0, 0.01, -0.0, 0.01, 0.0, 0.0, 1.0, 0.0, 0.0,
    ] {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    assert_eq!(
        explicit_reference_axis_frame(&payload),
        Some((Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0)))
    );
}

#[test]
fn explicit_reference_axis_does_not_rank_unanchored_candidates() {
    let frame = |origin_x: f64, first_scalar: f64, second_scalar: f64| {
        let mut record = vec![0; 88];
        for (offset, value) in [
            (0, origin_x),
            (8, -0.4),
            (16, 0.1),
            (24, origin_x),
            (32, 0.6),
            (40, 0.1),
            (48, first_scalar),
            (56, second_scalar),
            (64, 0.0),
            (72, 1.0),
            (80, 0.0),
        ] {
            record[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        record
    };
    let mut payload = frame(0.25, 0.0, -0.5);
    payload.extend_from_slice(&[0xff; 88]);
    payload.extend_from_slice(&frame(0.35, 1.0, 1.0));
    assert_eq!(explicit_reference_axis_frame(&payload), None);
}

#[test]
fn two_points_axis_data_frame_is_anchored_after_class_name() {
    let class_name = b"moTwoPtsAxisData_c";
    let class_offset = 16;
    let body = class_offset + CLASS_MARKER.len() + 2 + class_name.len();
    let mut payload = vec![0; body + 88];
    payload[class_offset..class_offset + CLASS_MARKER.len()].copy_from_slice(CLASS_MARKER);
    payload[class_offset + CLASS_MARKER.len()..class_offset + CLASS_MARKER.len() + 2]
        .copy_from_slice(&u16::try_from(class_name.len()).unwrap().to_le_bytes());
    payload[class_offset + CLASS_MARKER.len() + 2..body].copy_from_slice(class_name);
    for (offset, value) in [
        (0, 0.25_f64),
        (8, -0.4),
        (16, 0.1),
        (24, 0.25),
        (32, 0.6),
        (40, 0.1),
        (48, 0.0),
        (56, 1.0),
        (64, 0.0),
        (72, 1.0),
        (80, 0.0),
    ] {
        payload[body + offset..body + offset + 8].copy_from_slice(&value.to_le_bytes());
    }

    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![Feature {
            id: "axis".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(2080),
            ordinal: 0,
            name: "Axis1".into(),
            kind: String::new(),
            input_class: Some("moRefAxis_c".into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: vec![FeatureInputClass {
            id: "class".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: cadmpeg_core::decode::u64_from_index(class_offset),
            name: String::from_utf8(class_name.to_vec()).unwrap(),
        }],
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(2080),
            value: "Axis1".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };

    let axes = super::reference_axes(&histories, &[lane], &HashMap::new());

    assert_eq!(
        axes["axis"].line,
        Some((Point3::new(250.0, 0.0, 100.0), Vector3::new(0.0, 1.0, 0.0)))
    );
}

#[test]
fn line_axis_data_frame_is_anchored_after_class_name() {
    let mut payload = vec![0; 16];
    let class = declare(&mut payload, "moLineAxisData_c");
    payload.extend(line_axis_frame(-1.0));
    for value in [0.0_f64, 0.35, 0.055] {
        payload.extend(value.to_le_bytes());
    }
    let axes = axis_lines(payload, &[(class, "moLineAxisData_c")], &[(0, "Axis1")]);
    assert_eq!(
        axes[0],
        Some((Point3::new(0.0, 350.0, 0.0), Vector3::new(0.0, 0.0, -1.0)))
    );
}

fn axis_feature(id: &str, name: &str, source: u32) -> Feature {
    Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(source),
        ordinal: 0,
        name: name.into(),
        kind: String::new(),
        input_class: Some("moRefAxis_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

/// The lines of the axes named at `names` (offset, name) of a lane whose classes are `classes`
/// (offset, class name).
fn axis_lines(
    payload: Vec<u8>,
    classes: &[(usize, &str)],
    names: &[(usize, &str)],
) -> Vec<Option<(Point3, Vector3)>> {
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: names
            .iter()
            .zip(2080..)
            .map(|(&(_, name), source)| axis_feature(name, name, source))
            .collect(),
    }];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: classes
            .iter()
            .map(|&(offset, name)| FeatureInputClass {
                id: format!("class {offset}"),
                parent: "lane".into(),
                ordinal: 0,
                offset: cadmpeg_core::decode::u64_from_index(offset),
                name: name.to_owned(),
            })
            .collect(),
        names: names
            .iter()
            .zip(2080..)
            .map(|(&(offset, name), source)| FeatureInputName {
                id: format!("name {offset}"),
                parent: "lane".into(),
                ordinal: 0,
                offset: cadmpeg_core::decode::u64_from_index(offset),
                object_id: ObjectId::from_value(source),
                value: name.into(),
            })
            .collect(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let axes = super::reference_axes(&histories, &[lane], &HashMap::new());
    names
        .iter()
        .map(|&(_, name)| axes.get(name)?.line)
        .collect()
}

/// Appends a class declaration for `class_name` to `payload` and returns its offset.
fn declare(payload: &mut Vec<u8>, class_name: &str) -> usize {
    let offset = payload.len();
    payload.extend(CLASS_MARKER);
    payload.extend(u16::try_from(class_name.len()).unwrap().to_le_bytes());
    payload.extend(class_name.as_bytes());
    offset
}

fn line_axis_frame(direction_z: f64) -> Vec<u8> {
    [
        0.0_f64,
        0.35,
        0.055,
        0.0,
        0.35,
        0.045,
        -0.0,
        0.01,
        0.0,
        0.0,
        direction_z,
    ]
    .iter()
    .flat_map(|value| value.to_le_bytes())
    .collect()
}

#[test]
fn a_line_axis_whose_own_frame_does_not_read_keeps_the_interval_scan() {
    let mut payload = vec![0; 16];
    let class = declare(&mut payload, "moLineAxisData_c");
    payload.extend(line_axis_frame(1.0));
    payload.extend([0xff; 8]);
    payload.extend(line_axis_frame(-1.0));
    let axes = axis_lines(payload, &[(class, "moLineAxisData_c")], &[(0, "Axis1")]);
    assert_eq!(
        axes[0],
        Some((Point3::new(0.0, 350.0, 0.0), Vector3::new(0.0, 0.0, -1.0)))
    );
}

#[test]
fn an_axis_data_frame_is_read_within_its_axis_interval() {
    let mut payload = vec![0; 16];
    let class = declare(&mut payload, "moTwoPtsAxisData_c");
    let next = payload.len() + 40;
    payload.extend(line_axis_frame(-1.0));
    let axes = axis_lines(
        payload,
        &[(class, "moTwoPtsAxisData_c")],
        &[(0, "Axis1"), (next, "Axis2")],
    );
    assert_eq!(axes[0], None);
}

#[test]
fn intersecting_reference_axis_pair_completes_legacy_triad() {
    let frames = [
        Some((Point3::new(0.0, 85.0, 0.0), Vector3::new(1.0, 0.0, 0.0))),
        None,
        Some((Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, -1.0, 0.0))),
    ];

    assert_eq!(
        super::complete_reference_axis_triad(frames),
        Some((
            1,
            (Point3::new(0.0, 85.0, 0.0), Vector3::new(0.0, 0.0, -1.0),),
        ))
    );
}

#[test]
fn skew_reference_axes_do_not_complete_legacy_triad() {
    let frames = [
        Some((Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))),
        None,
        Some((Point3::new(0.0, 1.0, 1.0), Vector3::new(0.0, 1.0, 0.0))),
    ];

    assert_eq!(super::complete_reference_axis_triad(frames), None);
}

#[test]
fn fixed_reference_plane_uses_all_three_stored_basis_vectors() {
    let mut frame = [0; fixed_plane::LEN];
    for (offset, value) in [
        (0, 0.374_f64),
        (8, -0.25),
        (16, 0.125),
        (24, 1.0),
        (32, 0.0),
        (40, 0.0),
        (49, 0.0),
        (57, 0.0),
        (65, 1.0),
        (73, 0.0),
        (81, 1.0),
        (89, 0.0),
    ] {
        frame[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    frame[48] = 1;
    assert_eq!(
        fixed_reference_plane_frame(&frame),
        Some((
            Point3::new(374.0, -250.0, 125.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ))
    );

    frame[73..81].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(fixed_reference_plane_frame(&frame), None);
    assert_eq!(fixed_reference_plane_frame(&frame[..96]), None);

    frame[81..89].fill(0);
    frame[89..97].fill(0);
    assert_eq!(
        explicit_reference_plane_frame(&frame),
        Ok(Some((
            Point3::new(374.0, -250.0, 125.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )))
    );
}

#[test]
fn reference_plane_frame_identity_canonicalizes_signed_zero() {
    let positive = (
        Point3::new(0.0, 1.0, 2.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let negative = (
        Point3::new(-0.0, 1.0, 2.0),
        Vector3::new(1.0, -0.0, 0.0),
        Vector3::new(0.0, -0.0, 1.0),
    );

    assert_eq!(
        reference_plane_frame_key(&positive),
        reference_plane_frame_key(&negative)
    );
}

#[test]
fn offset_plane_frame_pair_stores_result_before_reference() {
    let frame = |origin_x: f64| {
        let mut bytes = [0; fixed_plane::LEN];
        for (offset, value) in [
            (0, origin_x / 1000.0),
            (8, 0.0),
            (16, 0.0),
            (24, 1.0),
            (32, 0.0),
            (40, 0.0),
            (49, 0.0),
            (57, 0.0),
            (65, 1.0),
            (73, 0.0),
            (81, 1.0),
            (89, 0.0),
        ] {
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[48] = 1;
        bytes
    };
    let mut payload = frame(-37.0).to_vec();
    payload.extend([0; 13]);
    payload.extend(frame(0.0));

    assert_eq!(
        offset_reference_plane_frame_pair(&payload, cadmpeg_ir::scalar::Length::new(37.0).unwrap()),
        Some((
            (
                Point3::new(-37.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ),
            (
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ),
        ))
    );
    payload[65..73].copy_from_slice(&(-1.0_f64).to_le_bytes());
    assert!(offset_reference_plane_frame_pair(
        &payload,
        cadmpeg_ir::scalar::Length::new(37.0).unwrap()
    )
    .is_some());
    assert_eq!(
        offset_reference_plane_frame_pair(&payload, cadmpeg_ir::scalar::Length::new(38.0).unwrap()),
        None
    );

    let mut antiparallel = frame(-37.0).to_vec();
    antiparallel[24..32].copy_from_slice(&(-1.0_f64).to_le_bytes());
    antiparallel.extend([0; 13]);
    antiparallel.extend(frame(0.0));
    assert!(offset_reference_plane_frame_pair(
        &antiparallel,
        cadmpeg_ir::scalar::Length::new(37.0).unwrap()
    )
    .is_some());
}

#[test]
fn offset_plane_frame_pair_uses_matrix_axes_instead_of_fixed_prefixes() {
    let frame = |origin_x: f64| {
        let mut bytes = [0; matrix_plane::LEN];
        for (offset, value) in [
            (0, origin_x),
            (24, 1.0),
            (49, 0.0),
            (57, 0.0),
            (65, 1.0),
            (73, 0.0),
            (81, 1.0),
            (89, 0.0),
            (97, -1.0),
            (105, 0.0),
            (113, 0.0),
        ] {
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        bytes[48] = 1;
        bytes
    };
    let mut payload = frame(-0.037).to_vec();
    payload.extend([0; 13]);
    payload.extend(frame(0.0));

    assert_eq!(
        offset_reference_plane_frame_pair(&payload, cadmpeg_ir::scalar::Length::new(37.0).unwrap()),
        Some((
            (
                Point3::new(-37.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
            ),
            (
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
            ),
        ))
    );
}

#[test]
fn offset_plane_frame_pair_accepts_ordered_mixed_frame_layouts() {
    let mut result = [0; MINIMAL_REFERENCE_PLANE_FRAME_LEN];
    for (offset, value) in [
        (0, 0.0_f64),
        (8, 0.0),
        (16, 0.210),
        (24, 0.0),
        (32, 0.0),
        (40, 1.0),
        (57, -0.0),
        (65, -0.210),
        (73, 1.0),
    ] {
        result[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    result[56] = 0x80;
    let mut reference = [0; 82];
    for (offset, value) in [
        (0, 0.0_f64),
        (8, 0.0),
        (16, 0.235),
        (24, 0.0),
        (32, 0.0),
        (40, 1.0),
        (48, 0.0),
        (56, 0.0),
        (65, 0.0),
        (73, 1.0),
    ] {
        reference[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let mut payload = result.to_vec();
    payload.extend([0xff; 19]);
    payload.extend(reference);

    assert_eq!(
        offset_reference_plane_frame_pair(&payload, cadmpeg_ir::scalar::Length::new(25.0).unwrap()),
        Some((
            (
                Point3::new(0.0, 0.0, 210.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            (
                Point3::new(0.0, 0.0, 235.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
        ))
    );
}

#[test]
fn tangent_plane_frame_is_anchored_to_its_constraint_class() {
    const CLASS: &str = "moConstraintPerpPlnTanOneCylinderRefplaneData_c";
    let root = 7;
    let mut payload = vec![0xaa; root];
    payload.extend(CLASS_MARKER);
    payload.extend(u16::try_from(CLASS.len()).unwrap().to_le_bytes());
    payload.extend(CLASS.as_bytes());
    let body = payload.len();
    payload.resize(body + fixed_plane::LEN, 0);
    for (relative, value) in [
        (0, 0.0125_f64),
        (24, 1.0),
        (49, 0.0),
        (57, 0.0),
        (65, 1.0),
        (73, 0.0),
        (81, 1.0),
        (89, 0.0),
    ] {
        payload[body + relative..body + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[body + 48] = 1;

    assert_eq!(
        constraint_reference_plane_frame(&payload, root, CLASS),
        Some((
            Point3::new(12.5, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ))
    );
    assert_eq!(
        constraint_reference_plane_frame(&payload, root, "moRefPlane_c"),
        None
    );
}

/// A `moFaceRefPlnData_c` body with flag `1`: the origin in metres, the
/// normal, the flag and the row-major matrix whose columns are `u`, `v` and
/// `normal` (`sldprt.md` §2).
fn face_plane_matrix_body(origin: [f64; 3], u: [f64; 3], v: [f64; 3], normal: [f64; 3]) -> Vec<u8> {
    let mut body = vec![0; matrix_plane::LEN];
    let rows = [0, 1, 2].map(|row| [u[row], v[row], normal[row]]);
    for (offset, values) in [
        (matrix_plane::ORIGIN, origin),
        (matrix_plane::NORMAL, normal),
        (matrix_plane::BASIS_MATRIX, rows[0]),
        (matrix_plane::BASIS_MATRIX + 24, rows[1]),
        (matrix_plane::BASIS_MATRIX + 48, rows[2]),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            let at = offset + index * 8;
            body[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    body[matrix_plane::FRAME_MARKER] = 1;
    body
}

/// A `moFaceRefPlnData_c` body with flag `0`: the origin in metres, the
/// normal `(0, 0, 1)`, the flag, the negated origin and the scale `1`.
fn face_plane_minimal_body(origin: [f64; 3]) -> Vec<u8> {
    use crate::layout::constructed_reference_plane_minimal_frame as minimal_plane;
    let mut body = vec![0; minimal_plane::LEN];
    for (offset, values) in [
        (minimal_plane::ORIGIN, origin),
        (minimal_plane::NORMAL, [0.0, 0.0, 1.0]),
        (minimal_plane::TRANSLATION, origin.map(|value| -value)),
    ] {
        for (index, value) in values.into_iter().enumerate() {
            let at = offset + index * 8;
            body[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    body[minimal_plane::SCALE..minimal_plane::SCALE + 8].copy_from_slice(&1.0f64.to_le_bytes());
    body
}

#[test]
fn offset_plane_face_reference_owns_a_matrix_plane_frame() {
    const CLASS: &str = "moFaceRefPlnData_c";
    let root = 11;
    let mut payload = vec![0xaa; root];
    payload.extend(CLASS_MARKER);
    payload.extend(u16::try_from(CLASS.len()).unwrap().to_le_bytes());
    payload.extend(CLASS.as_bytes());
    payload.extend(face_plane_matrix_body(
        [0.0025, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));

    assert_eq!(
        constraint_reference_plane_frame(&payload, root, CLASS),
        Some((
            Point3::new(2.5, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ))
    );
}

#[test]
fn fixed_reference_plane_accepts_repeated_normal_axis_form() {
    const CLASS: &str = "moFixedRefPlnData_c";
    let payload_for = |first_axis: [f64; 3], second_axis: [f64; 3]| {
        let root = 7;
        let mut payload = vec![0xaa; root];
        payload.extend(CLASS_MARKER);
        payload.extend(u16::try_from(CLASS.len()).unwrap().to_le_bytes());
        payload.extend(CLASS.as_bytes());
        let body = payload.len();
        payload.resize(body + fixed_plane::LEN, 0);
        for (offset, value) in [(0, 0.0025_f64), (24, 0.0), (32, 1.0), (40, 0.0)] {
            payload[body + offset..body + offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        for (axis_offset, axis) in [
            (fixed_plane::U_AXIS, first_axis),
            (fixed_plane::V_AXIS, second_axis),
        ] {
            for (index, value) in axis.into_iter().enumerate() {
                let offset = body + axis_offset + index * 8;
                payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
            }
        }
        payload[body + fixed_plane::FRAME_MARKER] = 1;
        (payload, root)
    };

    for (first_axis, second_axis, expected) in [
        (
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            Vector3::new(1.0, 0.0, 0.0),
        ),
        (
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            Vector3::new(0.0, 0.0, 1.0),
        ),
    ] {
        let (payload, root) = payload_for(first_axis, second_axis);
        assert_eq!(
            constraint_reference_plane_frame(&payload, root, CLASS),
            Some((
                Point3::new(2.5, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                expected,
            ))
        );
    }
}

#[test]
fn named_reference_plane_data_classes_anchor_frame_lengths() {
    let payload_for = |class: &str, frame: &[u8]| {
        let root = 7;
        let mut payload = vec![0xaa; root];
        payload.extend(CLASS_MARKER);
        payload.extend(u16::try_from(class.len()).unwrap().to_le_bytes());
        payload.extend(class.as_bytes());
        payload.extend_from_slice(frame);
        (payload, root)
    };

    let mut fixed = [0; fixed_plane::LEN];
    for (offset, value) in [
        (0, 0.0125_f64),
        (24, 1.0),
        (49, 0.0),
        (57, 0.0),
        (65, 1.0),
        (73, 0.0),
        (81, 1.0),
        (89, 0.0),
    ] {
        fixed[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    fixed[48] = 1;
    for class in [
        "moConstraintCoincLineParallelPlaneRefplaneData_c",
        "moFacePtRefPlnData_c",
        "moFixedRefPlnData_c",
    ] {
        let (payload, root) = payload_for(class, &fixed);
        assert_eq!(
            constraint_reference_plane_frame(&payload, root, class),
            Some((
                Point3::new(12.5, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )),
            "{class}"
        );
    }

    let mut matrix = [0; 121];
    for (offset, value) in [
        (0, 0.0125_f64),
        (24, 1.0),
        (49, 0.0),
        (57, 0.0),
        (65, 1.0),
        (73, 1.0),
        (81, 0.0),
        (89, 0.0),
        (97, 0.0),
        (105, 1.0),
        (113, 0.0),
    ] {
        matrix[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    matrix[48] = 1;
    let class = "moConstraintCoincLineAtAnglePlaneRefplaneData_c";
    let (payload, root) = payload_for(class, &matrix);
    assert_eq!(
        constraint_reference_plane_frame(&payload, root, class),
        Some((
            Point3::new(12.5, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        ))
    );

    let mut minimal = [0; MINIMAL_REFERENCE_PLANE_FRAME_LEN];
    for (offset, value) in [
        (0, 0.0125_f64),
        (8, -0.002),
        (16, 0.003),
        (24, 0.0),
        (32, 0.0),
        (40, 1.0),
        (49, -0.0125),
        (57, 0.002),
        (65, -0.003),
        (73, 1.0),
    ] {
        minimal[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    let (payload, root) = payload_for("moDefaultRefPlnData_c", &minimal);
    assert_eq!(
        constraint_reference_plane_frame(&payload, root, "moDefaultRefPlnData_c"),
        Some((
            Point3::new(12.5, -2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ))
    );
}

#[test]
fn offset_plane_reference_matches_parallel_frame_at_declared_distance() {
    let reference = (
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let offset = (
        Point3::new(0.0, 0.0, 6.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    assert!(offset_plane_reference_frame_matches(reference, offset, 6.0));
    assert!(!offset_plane_reference_frame_matches(
        reference, offset, 5.0
    ));
    assert!(!offset_plane_reference_frame_matches(
        reference,
        (Point3::new(1.0, 0.0, 6.0), offset.1, offset.2,),
        6.0,
    ));
}

#[test]
fn constraint_midplane_uses_its_normal_form_with_opaque_prefix() {
    const CLASS: &str = "moConstraintMidPlaneRefplaneData_c";
    let mut payload = vec![0xaa; 19];
    payload.extend(CLASS_MARKER);
    payload.extend(u16::try_from(CLASS.len()).unwrap().to_le_bytes());
    payload.extend(CLASS.as_bytes());
    payload.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    payload.extend(1.0e-16f64.to_le_bytes());
    payload.extend(0.145f64.to_le_bytes());
    payload.extend(0.0f64.to_le_bytes());
    payload.extend(0.0f64.to_le_bytes());
    payload.extend(1.0f64.to_le_bytes());
    assert_eq!(
        constraint_midplane_frame(&payload).unwrap(),
        Some((
            Point3::new(0.0, 0.0, 145.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ))
    );

    let normal = payload.len() - 24;
    payload[normal..normal + 8].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(constraint_midplane_frame(&payload).unwrap(), None);
}

#[test]
fn a_classless_reference_plane_marks_a_constructed_midplane_axis() {
    const CLASS: &[u8] = b"moConstraintMidPlaneRefplaneData_c";
    let class_offset = 16;
    let body = class_offset + CLASS_MARKER.len() + 2 + CLASS.len();
    let mut payload = vec![0; body + 48 + 16];
    payload[class_offset..class_offset + CLASS_MARKER.len()].copy_from_slice(CLASS_MARKER);
    payload[class_offset + CLASS_MARKER.len()..class_offset + CLASS_MARKER.len() + 2]
        .copy_from_slice(&u16::try_from(CLASS.len()).unwrap().to_le_bytes());
    payload[class_offset + CLASS_MARKER.len() + 2..body].copy_from_slice(CLASS);
    for (relative, value) in [
        (8, 1.0e-16_f64),
        (16, 0.145),
        (24, 0.0),
        (32, 0.0),
        (40, 1.0),
    ] {
        payload[body + relative..body + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    let histories = vec![FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![Feature {
            id: "plane".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(2080),
            ordinal: 0,
            name: "MidPlane".into(),
            kind: "Plane".into(),
            input_class: None,
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    }];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(2080),
            value: "MidPlane".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };

    let planes = super::reference_planes(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &histories,
        &[lane],
        None,
    )
    .unwrap();

    let plane = &planes["plane"];
    assert_eq!(
        plane.frame,
        Some((
            Point3::new(0.0, 0.0, 145.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ))
    );
    assert!(plane.constructed);
}

#[test]
fn explicit_plane_basis_precedes_equivalent_constraint_orientation() {
    let explicit = (
        Point3::new(12.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    let equivalent_constraint = (
        Point3::new(12.0, 4.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    assert_eq!(
        reconcile_reference_plane_frame_with_source(Some(explicit), Some(equivalent_constraint))
            .map(|(frame, _)| frame),
        Some(explicit)
    );

    let conflicting_constraint = (
        Point3::new(13.0, 0.0, 0.0),
        equivalent_constraint.1,
        equivalent_constraint.2,
    );
    assert_eq!(
        reconcile_reference_plane_frame_with_source(Some(explicit), Some(conflicting_constraint))
            .map(|(frame, _)| frame),
        Some(conflicting_constraint)
    );
}

#[test]
fn midplane_constraint_marks_only_its_constructed_axis() {
    let constraint = (
        Point3::new(12.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    let explicit = (
        Point3::new(12.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    assert_eq!(
        reconcile_reference_plane_frame_with_source(None, Some(constraint)),
        Some((constraint, SketchPlaneUAxisSource::ConstructedMidPlane))
    );
    assert_eq!(
        reconcile_reference_plane_frame_with_source(Some(explicit), Some(constraint)),
        Some((explicit, SketchPlaneUAxisSource::Native))
    );
}

#[test]
fn angled_reference_plane_requires_its_redundant_normal_and_basis() {
    let root = 11;
    let mut payload = vec![0; root + 121];
    let inverse_sqrt_two = std::f64::consts::FRAC_1_SQRT_2;
    for (relative, value) in [
        (0, inverse_sqrt_two),
        (8, inverse_sqrt_two),
        (17, 1.0),
        (25, 0.0),
        (33, 0.0),
        (41, 0.0),
        (49, inverse_sqrt_two),
        (57, inverse_sqrt_two),
        (65, 0.0),
        (73, -inverse_sqrt_two),
        (81, inverse_sqrt_two),
        (113, 1.0),
    ] {
        payload[root + relative..root + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[root + 16] = 1;
    assert_eq!(
        angled_reference_plane_frame_candidates(&payload)
            .next()
            .unwrap()
            .1,
        (
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, inverse_sqrt_two, inverse_sqrt_two),
            Vector3::new(1.0, 0.0, 0.0),
        )
    );

    payload[root + 8..root + 16].copy_from_slice(&(-inverse_sqrt_two).to_le_bytes());
    assert!(angled_reference_plane_frame_candidates(&payload)
        .next()
        .is_none());
}

#[test]
fn angled_reference_plane_does_not_reinterpret_a_complete_fixed_frame() {
    let mut payload = vec![0; 153];
    for (offset, value) in [
        (24, 0.0_f64),
        (32, -1.0),
        (40, 0.0),
        (49, -1.0),
        (57, 0.0),
        (65, 0.0),
        (73, 0.0),
        (81, 0.0),
        (89, -1.0),
        (97, 0.0),
        (105, -1.0),
        (113, 0.0),
        (145, 1.0),
    ] {
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[48] = 1;
    assert!(fixed_reference_plane_frame(&payload[..97]).is_some());
    assert!(angled_reference_plane_frame_candidates(&payload)
        .next()
        .is_none());
}

#[test]
fn matrix_reference_plane_uses_basis_columns() {
    let root = 9;
    let mut payload = vec![0; root + 121];
    let sine = 0.390_731_128_489_273_27_f64;
    let cosine = 0.920_504_853_452_440_5_f64;
    for (relative, value) in [
        (0, 0.008_400_719_262_519_38),
        (8, 0.019_790_854_349_227_484),
        (16, 0.0),
        (24, sine),
        (32, cosine),
        (40, 0.0),
        (49, cosine),
        (57, 0.0),
        (65, sine),
        (73, -sine),
        (81, 0.0),
        (89, cosine),
        (97, 0.0),
        (105, -1.0),
        (113, 0.0),
    ] {
        payload[root + relative..root + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[root + 48] = 1;
    assert_eq!(
        matrix_reference_plane_frame(&payload),
        Some((
            Point3::new(
                0.008_400_719_262_519_38 * 1000.0,
                0.019_790_854_349_227_484 * 1000.0,
                0.0,
            ),
            Vector3::new(sine, cosine, 0.0),
            Vector3::new(cosine, -sine, 0.0),
        ))
    );

    payload[root + 113..root + 121].copy_from_slice(&1.0f64.to_le_bytes());
    assert_eq!(matrix_reference_plane_frame(&payload), None);
}

#[test]
fn matrix_reference_plane_owns_its_fixed_frame_prefix() {
    let root = 9;
    let mut payload = vec![0; root + matrix_plane::LEN];
    for (relative, value) in [
        (24, 1.0_f64),
        (49, 0.0),
        (57, 0.0),
        (65, 1.0),
        (73, 0.0),
        (81, 1.0),
        (89, 0.0),
        (97, -1.0),
        (105, 0.0),
        (113, 0.0),
    ] {
        payload[root + relative..root + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[root + 48] = 1;

    assert_eq!(
        fixed_reference_plane_frame(&payload[root..root + fixed_plane::LEN]),
        Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ))
    );
    assert_eq!(
        explicit_reference_plane_frame(&payload),
        Ok(Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        )))
    );
}

#[test]
fn ambiguous_reference_plane_frame_encodings_are_withheld() {
    let mut payload = vec![0; 260];
    let matrix = 3;
    for (relative, value) in [
        (0, 0.035_f64),
        (8, 0.0),
        (16, 0.0),
        (24, 1.0),
        (32, 0.0),
        (40, 0.0),
        (49, 0.0),
        (57, 0.0),
        (65, 1.0),
        (73, 0.0),
        (81, 1.0),
        (89, 0.0),
        (97, -1.0),
        (105, 0.0),
        (113, 0.0),
    ] {
        payload[matrix + relative..matrix + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[matrix + 48] = 1;

    let compact = 165;
    for (relative, value) in [
        (0, 0.0_f64),
        (8, 0.0),
        (16, 0.0),
        (24, 0.0),
        (32, 0.0),
        (40, 1.0),
        (48, 0.0),
        (56, 0.0),
        (65, 0.0),
        (73, 1.0),
    ] {
        payload[compact + relative..compact + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[compact + 64] = 0;
    payload[compact + 81] = 0;

    assert!(compact_reference_plane_frame(&payload).is_some());
    assert_eq!(explicit_reference_plane_frame(&payload), Err(()));
}

#[test]
fn compact_reference_plane_solves_omitted_basis_components() {
    let root = 7;
    let mut payload = vec![0xaa; root + 82];
    for (relative, value) in [
        (0, 0.001_f64),
        (8, -0.002),
        (16, 0.003),
        (24, 0.0),
        (32, 0.0),
        (40, 1.0),
        (48, 0.0),
        (56, 0.0),
        (65, 0.0),
        (73, 1.0),
    ] {
        payload[root + relative..root + relative + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[root + 64] = 0;
    payload[root + 81] = 0;
    assert_eq!(
        compact_reference_plane_frame(&payload),
        Some((
            Point3::new(1.0, -2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        ))
    );

    payload[root + 73..root + 81].copy_from_slice(&0.5f64.to_le_bytes());
    assert_eq!(compact_reference_plane_frame(&payload), None);
}

#[test]
fn compact_offset_plane_source_requires_the_reference_record() {
    let mut payload = Vec::new();
    payload.extend(3u32.to_le_bytes());
    payload.extend([
        0x02, 0x00, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x2d, 0x80, 0x2b, 0x80,
    ]);
    assert_eq!(compact_offset_plane_source(&payload), Some(3));
    payload[19] ^= 1;
    assert_eq!(compact_offset_plane_source(&payload), None);
}
#[test]
fn ranges_overlap_orders_ends_past_usize_max_beyond_every_offset() {
    use super::ranges_overlap;

    assert!(ranges_overlap(0, 4, 3, 4));
    assert!(!ranges_overlap(0, 3, 3, 4));
    assert!(!ranges_overlap(3, 4, 0, 3));
    // [1, usize::MAX + 1) contains usize::MAX; a saturated end excluded it.
    assert!(ranges_overlap(usize::MAX, 1, 1, usize::MAX));
    assert!(ranges_overlap(1, usize::MAX, usize::MAX, 1));
    assert!(!ranges_overlap(0, usize::MAX, usize::MAX, 1));
}
mod coordinate_systems;
mod offset_planes;
mod plane_frames;

/// The walk readings `tags` and `stop` as one value.
fn classes(
    tags: Option<&HashMap<u16, String>>,
    stop: Option<crate::carchive::WalkStop>,
) -> super::WalkedClasses<'_> {
    super::WalkedClasses { tags, stop }
}

/// The face frame of the whole of `payload`, read with `classes`.
fn face_plane(payload: &[u8], classes: super::WalkedClasses<'_>) -> Option<super::FacePlane> {
    super::profile_face_plane_frame(payload, [0, payload.len()], classes)
}

/// The first matrix column is the u-axis: on a face whose normal is `+X`
/// with u-axis `(0, 0, -1)`, the first matrix row is `(0, 0, 1)`. A body that
/// reads no frame is skipped, and frames that differ give none.
#[test]
fn profile_face_plane_reads_the_matrix_and_the_minimal_forms() {
    use super::{FacePlane, WalkedClasses};
    const DECLARATION: &[u8] = b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c";
    let none = WalkedClasses::default();
    let declared = |body: &[u8]| [DECLARATION, body].concat();
    let side = face_plane_matrix_body(
        [0.03, 0.0, 0.0],
        [0.0, 0.0, -1.0],
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
    );
    let side_frame = (
        Point3::new(30.0, 0.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, -1.0),
    );
    let stored = |frame| {
        Some(FacePlane {
            frame,
            class_assumed: false,
        })
    };
    let payload = declared(&side);
    assert_eq!(face_plane(&payload, none), stored(side_frame));
    assert_eq!(face_plane(&payload[..payload.len() - 1], none), None);
    let top = declared(&face_plane_minimal_body([0.0, 0.0, 0.015]));
    let top_frame = (
        Point3::new(0.0, 0.0, 15.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    assert_eq!(face_plane(&top, none), stored(top_frame));
    assert_eq!(
        face_plane(&[payload.clone(), payload.clone()].concat(), none),
        stored(side_frame)
    );
    assert_eq!(face_plane(&[payload.clone(), top].concat(), none), None);
    let mut unflagged = payload.clone();
    unflagged[DECLARATION.len() + matrix_plane::FRAME_MARKER] = 2;
    assert_eq!(face_plane(&unflagged, none), None);
    assert_eq!(
        face_plane(&[unflagged, payload].concat(), none),
        stored(side_frame)
    );
}

/// A body behind six zero bytes and a class token is the class's where the
/// walk's class map gives the token's index the class. Where the walk stopped
/// before the class declaration, a token at or after the stop whose index is
/// at or above the map counter at the stop is taken for the class, unless a
/// declared body reads a frame; a walk that reached the end of its stream
/// gives no such token.
#[test]
fn profile_face_plane_reads_tokens_by_the_walked_class_map() {
    use super::FacePlane;
    use crate::carchive::WalkStop;
    const INDEX: u16 = 0x123;
    let body = face_plane_minimal_body([0.0, 0.0, 0.015]);
    let written =
        |index: u16, body: &[u8]| [&[0u8; 6][..], &(0x8000 | index).to_le_bytes(), body].concat();
    let token = |index: u16| written(index, &body);
    let frame = (
        Point3::new(0.0, 0.0, 15.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let read = |class_assumed| {
        Some(FacePlane {
            frame,
            class_assumed,
        })
    };
    let tags = |entries: &[(u16, &str)]| {
        entries
            .iter()
            .map(|&(index, class)| (index, class.to_owned()))
            .collect::<HashMap<_, _>>()
    };
    let stop = |at, counter| Some(WalkStop { at, counter });
    let payload = token(INDEX);
    let named = tags(&[(INDEX, "moFaceRefPlnData_c")]);
    assert_eq!(
        face_plane(&payload, classes(Some(&named), None)),
        read(false)
    );
    let other = tags(&[
        (INDEX, "moFixedRefPlnData_c"),
        (0x200, "moFaceRefPlnData_c"),
    ]);
    assert_eq!(face_plane(&payload, classes(Some(&other), None)), None);
    let walked = tags(&[(0x100, "moCompFace_c")]);
    assert_eq!(face_plane(&payload, classes(Some(&walked), None)), None);
    assert_eq!(face_plane(&payload, classes(None, None)), None);
    for (at, counter, expected) in [
        (0, 0x110, read(true)),
        (0, u32::from(INDEX), read(true)),
        (0, u32::from(INDEX) + 1, None),
        (9, 0x110, None),
    ] {
        assert_eq!(
            face_plane(&payload, classes(Some(&walked), stop(at, counter))),
            expected,
            "stop at {at}, counter {counter:#x}"
        );
    }
    assert_eq!(face_plane(&payload, classes(None, stop(0, 0))), read(true));
    let after_stop = classes(Some(&walked), stop(0, 0x110));
    let declaration = &b"\xff\xff\x01\x00\x12\x00moFaceRefPlnData_c"[..];
    let agreeing = [declaration, &body, &token(0x300)].concat();
    assert_eq!(face_plane(&agreeing, after_stop), read(false));
    let differing = [
        declaration,
        &face_plane_minimal_body([0.0, 0.0, 0.02]),
        &token(0x300),
    ]
    .concat();
    assert_eq!(
        face_plane(&differing, after_stop),
        Some(FacePlane {
            frame: (
                Point3::new(0.0, 0.0, 20.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            ),
            class_assumed: false,
        })
    );
    let conflicting = [
        token(0x300),
        written(0x301, &face_plane_minimal_body([0.0, 0.0, 0.02])),
    ]
    .concat();
    assert_eq!(face_plane(&conflicting, after_stop), None);
}
