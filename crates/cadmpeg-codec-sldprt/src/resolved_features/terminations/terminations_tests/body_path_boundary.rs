use super::{
    enrich_history_combine_selections, Feature, FeatureInputLane, FeatureInputName, FeatureSource,
    ObjectId,
};
use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::test_support::history::bare_feature;
use crate::test_support::history::history;
use crate::test_support::records::feature_lane;
use crate::test_support::records::input_name;

#[test]
fn ambiguous_combine_owner_does_not_substitute_inner_paths_or_count_repeated_lanes() {
    let mut payload = vec![0; 400];
    for (marker, local_id) in [(100usize, 1u32), (200, 2)] {
        payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 3, 0, 0]);
        payload[marker..marker + 16].copy_from_slice(&MARKER_VALUE);
        payload[marker + 18..marker + 20].copy_from_slice(&0x8032u16.to_le_bytes());
        payload[marker + 22..marker + 34].copy_from_slice(&[1; 12]);
        payload[marker + 34..marker + 38].copy_from_slice(&local_id.to_le_bytes());
    }
    payload.extend_from_slice(&[
        0x06, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0xa4, 0xec, 0x12, 0x00, 0x7d, 0xc3, 0x94,
        0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x00, 0x00,
        0x31, 0x83, 0x00, 0x00, 0x0f, 0x82, 0x12, 0x02, 0xe2, 0x01, 0x00, 0x00, 0x2e, 0x73, 0x26,
        0x66, 0xba, 0x82, 0x00, 0x00, 0x0f, 0x82, 0x12, 0x02, 0xe0, 0x01, 0x00, 0x00, 0xee, 0x72,
        0x26, 0x66, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x31, 0x83, 0x00, 0x00, 0x0f,
        0x82, 0x12, 0x02, 0xe2, 0x01, 0x00, 0x00, 0x2e, 0x73, 0x26, 0x66, 0x31, 0x83, 0x00, 0x00,
        0x0f, 0x82, 0x12, 0x02, 0x70, 0x01, 0x00, 0x00, 0x37, 0x6c, 0x26, 0x66, 0x0d, 0x82, 0x00,
        0x00, 0x0f, 0x82, 0x12, 0x02, 0x37, 0x00, 0x00, 0x00, 0x63, 0x1b, 0xa8, 0x65, 0x05, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x31, 0x83, 0x00, 0x00, 0x0f,
        0x82, 0x12, 0x02, 0xe2, 0x01, 0x00, 0x00, 0x2e, 0x73, 0x26, 0x66, 0xac, 0x85, 0x00, 0x00,
        0x0f, 0x82, 0x12, 0x02, 0xde, 0x01, 0x00, 0x00, 0xd2, 0x72, 0x26, 0x66, 0x03, 0x00, 0x00,
        0x00,
    ]);
    let mut histories = vec![history(vec![Feature {
        name: "Combine".into(),
        source_id: FeatureSource::from_value(119),
        kind: "Combine".into(),
        input_class: Some("moCombineBodies_c".into()),
        ..bare_feature("combine")
    }])];
    let lanes = [FeatureInputLane {
        names: vec![FeatureInputName {
            object_id: ObjectId::from_value(119),
            ..input_name("combine-name", "lane#35", 0, "Combine")
        }],
        ..feature_lane("lane#35", payload)
    }];

    let mut repeated = lanes[0].clone();
    repeated.id = "lane#36".into();
    repeated.names[0].parent = "lane#36".into();
    let lanes = [lanes[0].clone(), repeated];
    assert_eq!(
        enrich_history_combine_selections(
            &mut histories,
            &lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default()
        )
        .unwrap(),
        1
    );
    assert!(histories[0].features[0].properties.is_empty());
    histories[0].features[0]
        .properties
        .insert(cadmpeg_core::nonblank_literal!("Operation"), "Cut".into());
    histories[0].features[0].properties.insert(
        cadmpeg_core::nonblank_literal!("Target"),
        "independent:target".into(),
    );
    let expected = histories[0].features[0].properties.clone();
    assert_eq!(
        enrich_history_combine_selections(
            &mut histories,
            &lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default()
        )
        .unwrap(),
        1
    );
    assert_eq!(histories[0].features[0].properties, expected);
}
