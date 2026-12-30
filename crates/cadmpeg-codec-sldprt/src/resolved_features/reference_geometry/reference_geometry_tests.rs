//! Tests for the `reference_geometry` module.

use super::super::{CLASS_MARKER, NAME_MARKER};
use super::{
    compact_reference_plane_frame, explicit_reference_plane_frame, orthonormal_frame,
    reference_axes, reference_plane_frame_key, reference_points, resolved_reference_point,
    sketch_block_identity_normalization_origin,
};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName};
use crate::resolved_features::scalars::named_lanes;
use crate::resolved_features::stream_votes::StreamVotes;
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use crate::test_support::name_record;
use crate::test_support::put_f64_fields;
use crate::test_support::records::{history_feature, input_class};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_test_support::bytes::set_fields;

const REFERENCE_POINT_NAME_END: usize = NAME_MARKER.len() + 1 + 12;

fn reference_point_lane(layout: usize, form: u16, point: [f64; 3]) -> FeatureInputLane {
    let name = "Point1";
    let name_end = REFERENCE_POINT_NAME_END;
    let point_start = name_end + layout;
    let mut payload = vec![0; point_start + 34];
    let record = name_record(name);
    payload[..record.len()].copy_from_slice(&record);
    payload[name_end..name_end + 8].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0xc0]);
    payload[name_end + 8..name_end + 12].copy_from_slice(&2080_u32.to_le_bytes());
    for (index, value) in point.into_iter().enumerate() {
        let start = point_start + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }
    payload[point_start + 24..point_start + 26].copy_from_slice(&form.to_le_bytes());
    FeatureInputLane {
        native_payload: payload.into(),
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(2080),
            value: name.into(),
        }],
        ..bare_lane("lane")
    }
}

fn reference_point_history() -> FeatureHistory {
    history(vec![Feature {
        source_id: FeatureSource::from_value(2080),
        ..history_feature("point", "Point1", "3DPoint", Some("moRefPoint_c"))
    }])
}

fn reference_axis_lane(x: f64) -> FeatureInputLane {
    let mut payload = name_record("Axis1");
    for value in [x, 0.0, 0.0, x, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 1.0_f64] {
        payload.extend(value.to_le_bytes());
    }
    let mut lane = reference_point_lane(243, 4, [0.0; 3]);
    lane.names[0].value = "Axis1".into();
    lane.native_payload = payload.into();
    lane
}

#[test]
fn an_axis_data_object_can_store_a_direction_from_its_second_point_to_its_first() {
    let mut history = reference_point_history();
    history.features[0].name = "Axis1".into();
    history.features[0].input_class = Some("moRefAxis_c".into());
    for (declared, along) in [(true, -1.0), (true, 1.0), (false, -1.0)] {
        let name = name_record("Axis1");
        let mut payload = name.clone();
        let class = "moLineAxisData_c";
        payload.extend([0xff, 0xff, 1, 0, 16, 0]);
        payload.extend(class.as_bytes());
        for value in [0.0, 0.0, -0.5, 0.0, 0.0, 0.5, -1.0, 0.0, 0.0, 0.0, along] {
            payload.extend(f64::to_le_bytes(value));
        }
        let mut lane = reference_axis_lane(0.0);
        lane.native_payload = payload.into();
        if declared {
            let at = name.len().try_into().unwrap();
            lane.classes = vec![input_class("class", "lane", at, class)];
        }
        let read = reference_axes(
            std::slice::from_ref(&history),
            &[lane],
            &std::collections::HashMap::new(),
            &mut StreamVotes::default(),
        );
        let line = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, along));
        let line = declared.then_some(line);
        assert_eq!(read.get("point").and_then(|axis| axis.line), line);
    }
}

fn in_slots(lanes: [FeatureInputLane; 2]) -> [FeatureInputLane; 2] {
    let mut slot = 0;
    lanes.map(|lane| {
        let own = FeatureInputLane {
            id: format!("lane-{slot}"),
            configuration: Some(slot.to_string()),
            ..lane
        };
        slot += 1;
        own
    })
}

#[test]
fn a_datum_takes_the_place_of_the_active_configuration() {
    let points = in_slots([[0.0; 3], [0.0, 0.0, 0.005]].map(|at| reference_point_lane(243, 4, at)));
    let axes = in_slots([0.001, 0.002].map(reference_axis_lane));
    let mut axis = reference_point_history();
    axis.features[0].name = "Axis1".into();
    axis.features[0].input_class = Some("moRefAxis_c".into());
    for (active, z, x) in [(Some(0), 0.0, 1.0), (Some(1), 5.0, 2.0), (None, 0.0, 1.0)] {
        let mut votes = StreamVotes::new(active);
        let read = reference_points(&[reference_point_history()], &points, &mut votes);
        assert_eq!(read["point"], Point3::new(0.0, 0.0, z));
        assert_eq!(votes.loss().is_some(), active.is_none());

        let mut votes = StreamVotes::new(active);
        let read = reference_axes(
            std::slice::from_ref(&axis),
            &axes,
            &std::collections::HashMap::new(),
            &mut votes,
        );
        let line = (Point3::new(x, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(read["point"].line, Some(line));
        assert_eq!(votes.loss().is_some(), active.is_none());
    }
}

#[test]
fn a_frame_is_orthonormal_where_the_second_axis_almost_repeats_the_first() {
    let x = Vector3::new(1.0 + 4.0e-10, 0.0, 0.0);
    let y = Vector3::new(1.0e-3_f64.cos(), 1.0e-3_f64.sin(), 0.0);
    let (_, x, y, _) = orthonormal_frame(Point3::new(0.0, 0.0, 0.0), x, y).unwrap();
    assert!(x.dot(y).abs() < 1.0e-12, "{}", x.dot(y));
    assert!((x.norm() - 1.0).abs() < 1.0e-15);
}

#[test]
fn an_orthonormal_frame_is_perpendicular_for_the_near_parallel_pair() {
    let s = 1.0 / 3.0_f64.sqrt();
    let x = Vector3::new(s, s, s);
    let y = Vector3::new(s + 1.0e-12, s, s);
    let (_, x, y, _) = orthonormal_frame(Point3::new(0.0, 0.0, 0.0), x, y).expect("frame");
    let dot = x.dot(y).abs();
    assert!(dot <= 1.0e-15, "|dot| = {dot}");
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
fn sketch_block_identity_normalization_is_inverted_for_placement() {
    let mut payload = vec![0; 300];
    payload.extend_from_slice(CLASS_MARKER);
    payload.extend_from_slice(&7_u16.to_le_bytes());
    payload.extend_from_slice(b"sgBlock");
    let body = payload.len();
    payload.resize(body + 192, 0);
    set_fields(
        &mut payload[body..],
        "@4 u32:28 ff ff @13 ff*4 @21 00 00 80 bf",
    );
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
        crate::resolved_features::reference_geometry::sketch_block_placement(
            &history.features[0],
            &history,
            &named_lanes(std::slice::from_ref(lane)),
        )
    };
    assert!(placement(&lane).is_some());
    let mut ambiguous = lane.clone();
    ambiguous.names.push(ambiguous.names[0].clone());
    assert!(
        crate::resolved_features::reference_geometry::sketch_block_placement(
            &history.features[0],
            &history,
            &named_lanes(&[lane.clone(), ambiguous]),
        )
        .is_none()
    );
    let mut conflicting = lane.clone();
    conflicting.native_payload[body + 72..body + 80].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(
        crate::resolved_features::reference_geometry::sketch_block_placement(
            &history.features[0],
            &history,
            &named_lanes(&[lane.clone(), conflicting]),
        )
        .is_none()
    );
    lane.native_payload[body + 184..body + 192].copy_from_slice(&1_u64.to_le_bytes());
    assert!(placement(&lane).is_none());
    lane.native_payload[body + 184..body + 192].copy_from_slice(&0_u64.to_le_bytes());
    lane.native_payload[body + 72..body + 80].copy_from_slice(&0.0_f64.to_le_bytes());
    assert!(placement(&lane).is_none());
    lane.native_payload = vec![0; payload.len()].into();
    assert!(placement(&lane).is_none());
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
fn ambiguous_reference_plane_frame_encodings_are_withheld() {
    let mut payload = vec![0; 260];
    let matrix = 3;
    put_f64_fields(
        &mut payload,
        matrix,
        &[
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
            (145, 1.0),
        ],
    );
    payload[matrix + 48] = 1;

    let compact = 165;
    put_f64_fields(
        &mut payload,
        compact,
        &[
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
        ],
    );
    payload[compact + 64] = 0;
    payload[compact + 81] = 0;

    assert!(compact_reference_plane_frame(&payload).is_some());
    assert_eq!(explicit_reference_plane_frame(&payload), Err(()));
}

#[test]
fn ranges_overlap_orders_ends_past_usize_max_beyond_every_offset() {
    use super::ranges_overlap;

    assert!(ranges_overlap(0, 4, 3, 4));
    assert!(!ranges_overlap(0, 3, 3, 4));
    assert!(!ranges_overlap(3, 4, 0, 3));
    assert!(ranges_overlap(usize::MAX, 1, 1, usize::MAX));
    assert!(ranges_overlap(1, usize::MAX, usize::MAX, 1));
    assert!(!ranges_overlap(0, usize::MAX, usize::MAX, 1));
}
mod coordinate_systems;
mod offset_planes;
mod plane_frames;
