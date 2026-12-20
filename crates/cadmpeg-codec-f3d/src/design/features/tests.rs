// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

use super::{ordinals, read, stateless_scope_is_suppressed};
use crate::design::test_support::synthetic_feature_timelines;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::sketch_placement::DesignSketchPlacement;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn scope(stream: &str, kind: DesignFeatureKind, record: u32) -> DesignParameterScope {
    DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#{record}"),
        kind,
        record,
    )
}

#[test]
fn a_sketch_takes_the_display_name_of_the_placement_that_names_its_scope() {
    let placement: DesignSketchPlacement = json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:sketch-placement#0"), "entity_id": "0_35", "byte_offset": 100,
        "class_tag": "305", "record_index": 5, "frame_length": 201,
        "transform": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]],
        "paired_class_tag": "306", "paired_byte_offset": 301,
        "scope_record_index": 20, "display_name": "Mounting holes"
    }))
    .unwrap();
    let scopes = [
        scope(STREAM, DesignFeatureKind::Sketch, 20),
        scope(STREAM, DesignFeatureKind::Sketch, 21),
    ];
    let timelines = synthetic_feature_timelines(&scopes);
    let features = read(
        &scopes,
        &ordinals(&scopes, &timelines),
        std::slice::from_ref(&placement),
        &mut Vec::new(),
    );
    let [named, other] = features.as_slice() else {
        panic!("two features: {features:#?}")
    };
    assert_eq!(named.name, "Mounting holes");
    assert_eq!(
        named.sketch,
        Some((
            crate::record_ids::neutral_sketch_id(&placement),
            crate::record_ids::neutral_spatial_sketch_id(&placement),
        ))
    );
    assert_eq!(other.sketch, None);
    assert_ne!(other.name, "Mounting holes");
}

/// A stream that states no order leaves the features of the other streams.
#[test]
fn a_stream_without_an_order_states_no_feature() {
    let other = STREAM.replace("Design1", "Design2");
    // Two scopes of one record state no order.
    let scopes = [
        scope(STREAM, DesignFeatureKind::Extrude, 20),
        scope(&other, DesignFeatureKind::Extrude, 30),
        scope(&other, DesignFeatureKind::Extrude, 30),
    ];
    let timelines = synthetic_feature_timelines(&scopes[..2]);
    let features = read(
        &scopes,
        &ordinals(&scopes, &timelines),
        &[],
        &mut Vec::new(),
    );
    let records = features
        .iter()
        .map(|feature| feature.scope.record_index)
        .collect::<Vec<_>>();
    assert_eq!(records, [20]);
}

/// The stored state of a scope decides before the state that the active
/// configuration row supplies, and that before the reading of a scope that
/// stores neither a state nor a history state (f3d.md §1.2).
#[test]
fn the_active_row_supplies_the_suppression_that_the_records_do_not_store() {
    for (stored, configured, expected) in [
        (None, None, true),
        (None, Some(false), false),
        (None, Some(true), true),
        (Some(true), Some(false), true),
        (Some(false), Some(true), false),
    ] {
        let mut thread = scope(STREAM, DesignFeatureKind::Thread, 20);
        thread.companion_suppressed = stored.map(|value| crate::records::identity::Located {
            value,
            offset: thread.feature_ordinal_offset() + 62,
        });
        thread.configured_suppression = configured;
        let scopes = [thread];
        let timelines = synthetic_feature_timelines(&scopes);
        let features = read(
            &scopes,
            &ordinals(&scopes, &timelines),
            &[],
            &mut Vec::new(),
        );
        assert_eq!(
            features[0].suppressed, expected,
            "{stored:?} {configured:?}"
        );
    }
}

#[test]
fn a_scope_without_states_is_suppressed_in_the_families_that_change_a_body() {
    for family in [
        crate::design::DesignFeatureFamily::Extrude,
        crate::design::DesignFeatureFamily::Fillet,
        crate::design::DesignFeatureFamily::Chamfer,
        crate::design::DesignFeatureFamily::Hole,
        crate::design::DesignFeatureFamily::Thread,
        crate::design::DesignFeatureFamily::Combine,
    ] {
        assert!(stateless_scope_is_suppressed(family));
    }
    for family in [
        crate::design::DesignFeatureFamily::Sketch,
        crate::design::DesignFeatureFamily::Mirror,
    ] {
        assert!(!stateless_scope_is_suppressed(family));
    }
}
