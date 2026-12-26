//! Coordinate-system frames and route admission tests.

use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureSource, ObjectId,
};
use crate::resolved_features::stream_votes::StreamVotes;
use crate::resolved_features::{
    datums::Datums,
    reference_geometry::{coordinate_systems, resolved_coordinate_system},
};
use crate::test_support::history::history;
use crate::test_support::name_record;
use crate::test_support::records::history_feature;
use cadmpeg_ir::math::{Point3, Vector3};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;

#[test]
fn coordinate_system_enrichment_refuses_path_nesting_limit() {
    let mut record = coordinate_system_record(
        "lane",
        [0.125, -0.25, 0.5],
        &[[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        [0, 0, 0],
    );
    let prefix = record.origin;
    record.lane.native_payload[prefix + 73..prefix + 80].fill(0xff);
    record.lane.native_payload[prefix + 80..prefix + 84].copy_from_slice(&1u32.to_le_bytes());
    record.lane.native_payload[prefix + 84..prefix + 92].fill(0);
    record.lane.native_payload[prefix + 85] = 2;
    let marker = prefix + 92;
    record.lane.native_payload[marker..marker + 16]
        .copy_from_slice(&crate::resolved_features::selections::COMPACT_EDGE_VECTOR_MARKER);
    record.lane.native_payload[marker + 16..marker + 18].fill(0);
    let entry = marker + 18;
    record.lane.native_payload[entry..entry + 4].copy_from_slice(&[1, 0x80, 0, 0]);
    record.lane.native_payload[entry + 4..entry + 16]
        .copy_from_slice(&[0x38, 0x80, 0x3b, 0, 0x68, 1, 0, 0, 0xbc, 2, 0, 0]);
    record.lane.native_payload[entry + 16..entry + 20].copy_from_slice(&10u32.to_le_bytes());
    let lanes = [record.lane];
    let histories = [coordinate_system_history()];
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) =
        DecodeContext::from_root_bytes(&lanes[0].native_payload, &arena, &policy).unwrap();
    let error =
        coordinate_systems(&ctx, &histories, &lanes, &mut StreamVotes::default()).unwrap_err();
    assert!(matches!(error, CodecError::ResourceLimit(limit)
        if limit.dimension == ResourceDimension::RecursionDepth
            && limit.operation == "decode SLDPRT sparse component path"));
}

struct CoordinateSystemRecord {
    lane: FeatureInputLane,
    origin: usize,
    axes: Vec<usize>,
    tail: usize,
}

fn coordinate_system_record(
    lane_id: &str,
    origin: [f64; 3],
    axes: &[[f64; 3]],
    flips: [u8; 3],
) -> CoordinateSystemRecord {
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    const GENERATION: u32 = 7000;
    let name = "CS1";
    let mut payload = name_record(name);
    payload.extend_from_slice(&[0; 16]);

    let origin_offset = payload.len();
    payload.resize(origin_offset + 151, 0);
    payload[origin_offset..origin_offset + 10]
        .copy_from_slice(&[0x2f, 0x80, 0x02, 0, 0, 0, 0, 0, 0, 0]);
    payload[origin_offset + 45..origin_offset + 61].fill(0xff);
    payload[origin_offset + 69..origin_offset + 73].copy_from_slice(&70u32.to_le_bytes());
    payload[origin_offset + 73..origin_offset + 77].copy_from_slice(&123u32.to_le_bytes());
    payload[origin_offset + 79..origin_offset + 81].copy_from_slice(&1u16.to_le_bytes());
    payload[origin_offset + 87..origin_offset + 91].copy_from_slice(&700u32.to_le_bytes());
    payload[origin_offset + 103..origin_offset + 111].copy_from_slice(&HANDLES);
    payload[origin_offset + 115..origin_offset + 119].copy_from_slice(&GENERATION.to_le_bytes());
    for (index, value) in origin.into_iter().enumerate() {
        let start = origin_offset + 127 + index * 8;
        payload[start..start + 8].copy_from_slice(&value.to_le_bytes());
    }

    let mut axis_offsets = Vec::new();
    for (index, direction) in axes.iter().enumerate() {
        payload.extend_from_slice(&[0xa0 + u8::try_from(index).unwrap(), 0x81, 0x01, 0]);
        let axis = payload.len();
        axis_offsets.push(axis);
        payload.resize(axis + 113, 0);
        payload[axis..axis + 8].copy_from_slice(&HANDLES);
        payload[axis + 12..axis + 16].copy_from_slice(&GENERATION.to_le_bytes());
        payload[axis + 32..axis + 40].copy_from_slice(&1.0f64.to_le_bytes());
        for (component, value) in direction.iter().enumerate() {
            let first = axis + 64 + component * 8;
            let repeated = axis + 89 + component * 8;
            payload[first..first + 8].copy_from_slice(&value.to_le_bytes());
            payload[repeated..repeated + 8].copy_from_slice(&value.to_le_bytes());
        }
    }
    let tail = payload.len();
    payload.extend_from_slice(&flips);
    for value in origin {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    payload.extend_from_slice(&[0xfd, 0x9a]);

    CoordinateSystemRecord {
        lane: FeatureInputLane {
            id: lane_id.into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: vec![FeatureInputName {
                id: format!("{lane_id}-name"),
                parent: lane_id.into(),
                ordinal: 0,
                offset: 0,
                object_id: ObjectId::from_value(500),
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
        },
        origin: origin_offset,
        axes: axis_offsets,
        tail,
    }
}

fn coordinate_system_history() -> FeatureHistory {
    history(vec![Feature {
        source_id: FeatureSource::from_value(500),
        ..history_feature(
            "coordinate-system",
            "CS1",
            "Coordinate System",
            Some("moCoordSys_c"),
        )
    }])
}

#[test]
fn solved_coordinate_system_projects_orthogonalized_flipped_frame() {
    let record = coordinate_system_record(
        "lane",
        [0.125, -0.25, 0.5],
        &[[1.0, 0.0, 0.0], [0.2, 0.979_795_897_113_271_2, 0.0]],
        [1, 1, 0],
    );
    let histories = vec![coordinate_system_history()];
    let datums = Datums {
        frames: coordinate_systems(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &histories,
            &[record.lane],
            &mut StreamVotes::default(),
        )
        .unwrap(),
        ..Datums::default()
    };
    let axes = (
        Point3::new(125.0, -250.0, 500.0),
        Vector3::new(-1.0, 0.0, 0.0),
        Vector3::new(0.0, -1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    assert_eq!(datums.frames["coordinate-system"], axes);
}

#[test]
fn solved_coordinate_system_constructs_y_from_one_offset_line_axis() {
    let path_arena = cadmpeg_core::decode::DecodeArena::new();
    let (path_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &path_arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut record =
        coordinate_system_record("lane", [0.0, 0.0, 0.0], &[[1.0, 0.0, 0.0]], [1, 1, 0]);
    let axis = record.axes[0];
    for (component, value) in [2.0_f64, 3.0, 0.0].into_iter().enumerate() {
        let offset = axis + 40 + component * 8;
        record.lane.native_payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    assert_eq!(
        resolved_coordinate_system(&path_ctx, &record.lane.native_payload).unwrap(),
        Some((
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        ))
    );

    record
        .lane
        .native_payload
        .splice(record.tail..record.tail, [0, 0]);
    assert!(
        resolved_coordinate_system(&path_ctx, &record.lane.native_payload)
            .unwrap()
            .is_some()
    );
    record.lane.native_payload[record.tail] = 1;
    assert_eq!(
        resolved_coordinate_system(&path_ctx, &record.lane.native_payload).unwrap(),
        None
    );
}

#[test]
fn streams_that_place_a_coordinate_system_apart_leave_the_active_one() {
    let mut lanes = [("0", 0.0), ("1", 0.001)].map(|(slot, x)| {
        let axes = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let record = coordinate_system_record(slot, [x, 0.0, 0.0], &axes, [0; 3]);
        FeatureInputLane {
            configuration: Some(slot.into()),
            ..record.lane
        }
    });
    let mut read = |votes: &mut StreamVotes| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        lanes.reverse();
        let frames = coordinate_systems(&ctx, &[coordinate_system_history()], &lanes, votes);
        frames.unwrap()["coordinate-system"].0.x
    };
    for (slot, x) in [(0, 0.0), (1, 1.0)] {
        let mut votes = StreamVotes::new(Some(slot));
        assert_eq!([read(&mut votes), read(&mut votes)], [x; 2]);
        assert!(votes.loss().is_none());
    }
    let mut votes = StreamVotes::default();
    read(&mut votes);
    assert!(votes.loss().is_some());
}

fn numerical_coordinate_system_lane(
    lane_id: &str,
    origin: [f64; 3],
    repeated_origin: [f64; 3],
    translation_flag: u32,
    rotation_flag: u32,
    angles: [f64; 3],
    truncate_bytes: usize,
) -> FeatureInputLane {
    let name = "CS1";
    let mut payload = name_record(name);
    let name_end = payload.len();
    payload.resize(name_end + 366, 0);
    payload[name_end + 7] = 0x40;
    payload[name_end + 8..name_end + 12].copy_from_slice(&500_u32.to_le_bytes());
    for (i, v) in origin.into_iter().enumerate() {
        let at = name_end + 259 + 8 * i;
        payload[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    payload[name_end + 283..name_end + 287].copy_from_slice(&4_u32.to_le_bytes());
    payload[name_end + 299..name_end + 301].copy_from_slice(&1_u16.to_le_bytes());
    payload[name_end + 301..name_end + 303].copy_from_slice(&2_u16.to_le_bytes());
    for (i, v) in repeated_origin.into_iter().enumerate() {
        let at = name_end + 310 + 8 * i;
        payload[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    payload[name_end + 334..name_end + 338].copy_from_slice(&translation_flag.to_le_bytes());
    payload[name_end + 338..name_end + 342].copy_from_slice(&rotation_flag.to_le_bytes());
    for (i, v) in angles.into_iter().enumerate() {
        let at = name_end + 342 + 8 * i;
        payload[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    if truncate_bytes > 0 {
        payload.truncate(payload.len() - truncate_bytes);
    }
    FeatureInputLane {
        id: lane_id.into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![FeatureInputName {
            id: format!("{lane_id}-name"),
            parent: lane_id.into(),
            ordinal: 0,
            offset: 0,
            object_id: ObjectId::from_value(500),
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

#[test]
fn numerical_coordinate_system_resolves_translation_and_z_rotation() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let histories = vec![coordinate_system_history()];

    let translated = numerical_coordinate_system_lane(
        "lane",
        [0.018, -0.006, 0.012],
        [0.018, -0.006, 0.012],
        1,
        0,
        [0.0, 0.0, 0.0],
        0,
    );
    let frames =
        coordinate_systems(&ctx, &histories, &[translated], &mut StreamVotes::default()).unwrap();
    assert_eq!(
        frames["coordinate-system"],
        (
            Point3::new(18.0, -6.0, 12.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
        )
    );

    let angle = std::f64::consts::FRAC_PI_6;
    let rotated = numerical_coordinate_system_lane(
        "lane",
        [0.025, 0.015, 0.010],
        [0.025, 0.015, 0.010],
        1,
        1,
        [0.0, 0.0, angle],
        0,
    );
    let frames =
        coordinate_systems(&ctx, &histories, &[rotated], &mut StreamVotes::default()).unwrap();
    let (origin, x, y, z) = frames["coordinate-system"];
    assert!((origin.x - 25.0).abs() < 1e-9);
    assert!((origin.y - 15.0).abs() < 1e-9);
    assert!((origin.z - 10.0).abs() < 1e-9);
    assert!((x.x - angle.cos()).abs() < 1e-12 && (x.y - angle.sin()).abs() < 1e-12 && x.z == 0.0);
    assert!((y.x + angle.sin()).abs() < 1e-12 && (y.y - angle.cos()).abs() < 1e-12 && y.z == 0.0);
    assert_eq!(z, Vector3::new(0.0, 0.0, 1.0));
}

#[test]
fn numerical_coordinate_system_leaves_unsupported_or_malformed_frames_unresolved() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let histories = vec![coordinate_system_history()];

    // Nonzero rx or ry must stay unresolved rather than guessing Euler order.
    let rx_nonzero =
        numerical_coordinate_system_lane("lane", [0.0; 3], [0.0; 3], 1, 1, [0.25, 0.0, 0.0], 0);
    assert!(
        coordinate_systems(&ctx, &histories, &[rx_nonzero], &mut StreamVotes::default())
            .unwrap()
            .is_empty()
    );

    // Zero rotation flag with nonzero angle stays unresolved.
    let flag_mismatch =
        numerical_coordinate_system_lane("lane", [0.0; 3], [0.0; 3], 1, 0, [0.0, 0.0, 0.25], 0);
    assert!(coordinate_systems(
        &ctx,
        &histories,
        &[flag_mismatch],
        &mut StreamVotes::default()
    )
    .unwrap()
    .is_empty());

    // Mismatched repeated origin stays unresolved.
    let bad_origin = numerical_coordinate_system_lane(
        "lane",
        [0.01, 0.0, 0.0],
        [0.02, 0.0, 0.0],
        1,
        0,
        [0.0; 3],
        0,
    );
    assert!(
        coordinate_systems(&ctx, &histories, &[bad_origin], &mut StreamVotes::default())
            .unwrap()
            .is_empty()
    );

    // Truncated record stays unresolved.
    let truncated = numerical_coordinate_system_lane("lane", [0.0; 3], [0.0; 3], 1, 0, [0.0; 3], 8);
    assert!(
        coordinate_systems(&ctx, &histories, &[truncated], &mut StreamVotes::default())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn numerical_coordinate_system_unsupported_lane_blocks_combined_frame() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let histories = vec![coordinate_system_history()];

    let supported = numerical_coordinate_system_lane(
        "lane-1",
        [0.01, 0.02, 0.0],
        [0.01, 0.02, 0.0],
        1,
        1,
        [0.0, 0.0, std::f64::consts::FRAC_PI_6],
        0,
    );
    let unsupported = numerical_coordinate_system_lane(
        "lane-2",
        [0.01, 0.02, 0.0],
        [0.01, 0.02, 0.0],
        1,
        1,
        [0.25, 0.0, 0.0],
        0,
    );
    assert!(coordinate_systems(
        &ctx,
        &histories,
        &[supported.clone(), unsupported.clone()],
        &mut StreamVotes::default()
    )
    .unwrap()
    .is_empty());
    assert!(coordinate_systems(
        &ctx,
        &histories,
        &[unsupported, supported.clone()],
        &mut StreamVotes::default()
    )
    .unwrap()
    .is_empty());

    // A lane whose record does not carry a numerical coordinate system does not block a supported lane.
    let absent = FeatureInputLane {
        id: "lane-empty".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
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
    let combined = coordinate_systems(
        &ctx,
        &histories,
        &[supported, absent],
        &mut StreamVotes::default(),
    )
    .unwrap();
    assert!(combined.contains_key("coordinate-system"));
}
