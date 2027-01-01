// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

use super::{ordinals, read};
use crate::design::test_support::synthetic_feature_timelines;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::item_name::{DesignItemName, DesignRelationKind};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;

const STREAM: &str = "f3d:FusionAssetName[Active]/Design1/BulkStream.dat";

fn scope(stream: &str, kind: DesignFeatureKind, record: u32) -> DesignParameterScope {
    DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#{record}"),
        kind,
        record,
    )
    .unwrap()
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
        &ordinals(&scopes, crate::design::test_support::order_of(&timelines)),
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

#[test]
fn a_stream_without_an_order_states_no_feature() {
    let other = STREAM.replace("Design1", "Design2");
    let scopes = [
        scope(STREAM, DesignFeatureKind::Extrude, 20),
        scope(&other, DesignFeatureKind::Extrude, 30),
        scope(&other, DesignFeatureKind::Extrude, 30),
    ];
    let timelines = synthetic_feature_timelines(&scopes[..2]);
    let features = read(
        &scopes,
        &ordinals(&scopes, crate::design::test_support::order_of(&timelines)),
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
        thread.companion_suppressed =
            stored.map(|value| cadmpeg_f3d_native::records::identity::Located {
                value,
                offset: thread.feature_ordinal_offset() + 62,
            });
        thread.configured_suppression = configured;
        let scopes = [thread];
        let timelines = synthetic_feature_timelines(&scopes);
        let features = read(
            &scopes,
            &ordinals(&scopes, crate::design::test_support::order_of(&timelines)),
            &[],
            &mut Vec::new(),
        );
        assert_eq!(
            features[0].suppressed, expected,
            "{stored:?} {configured:?}"
        );
    }
}

fn named(scope: DesignParameterScope) -> (String, bool) {
    let scopes = [scope];
    let timelines = synthetic_feature_timelines(&scopes);
    let mut losses = Vec::new();
    let features = read(
        &scopes,
        &ordinals(&scopes, crate::design::test_support::order_of(&timelines)),
        &[],
        &mut losses,
    );
    let composed = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::FeatureConstructionNameComposed.kind())
        .count();
    assert!(composed < 2);
    (features[0].name.clone(), composed == 1)
}

/// f3d.md "**Names of timeline items.**"
#[test]
fn an_item_whose_shown_words_are_not_stored_takes_a_composed_name_with_a_loss() {
    use DesignFeatureKind as Kind;
    for (kind, name, composed) in [
        (Kind::Extrude, "Extrude1", false),
        (Kind::WorkPlane, "Plane1", true),
        (Kind::WorkAxis, "Axis1", true),
        (Kind::WorkPoint, "Point1", true),
        (Kind::JointOrigin, "Joint Origin1", true),
        (Kind::CoordinateSystem, "User Coordinate System1", true),
        (Kind::Assemble, "Assemble1", true),
        (Kind::MotionLink, "MotionLink1", true),
        (Kind::Canvas, "Canvas1", false),
    ] {
        assert_eq!(named(scope(STREAM, kind, 20)), (name.to_owned(), composed));
    }
}

#[test]
fn an_assembly_item_takes_the_name_of_its_relation_record() {
    let mut joint = scope(STREAM, DesignFeatureKind::Assemble, 20);
    joint.item_name = Some(DesignItemName::Numbered {
        relation: DesignRelationKind::PinSlot,
        ordinal: Located {
            value: 7,
            offset: 90,
        },
    });
    assert_eq!(named(joint.clone()), ("Pin-Slot 7".to_owned(), true));
    joint.item_name = Some(DesignItemName::Stored(Located {
        value: "Hinge".to_owned(),
        offset: 90,
    }));
    assert_eq!(named(joint), ("Hinge".to_owned(), false));
}

#[test]
fn the_items_after_a_thread_companion_move_on_with_the_scopes() {
    use cadmpeg_f3d_native::records::feature::scope::DesignScopePayload;
    use cadmpeg_f3d_native::records::feature::thread::{
        DesignThreadConstruction, DesignThreadForm,
    };

    let mut construction: DesignThreadConstruction = json::from_value(cadmpeg_core::json!({
        "form": "standard_extended", "class": "6H", "designation_offset": 100,
        "designation": "M4x0.7", "nominal_size_text": "4", "nominal_size": 4.0,
        "profile": "ISO Metric profile", "major_diameter": 0.4,
        "minor_diameter": 0.33, "pitch_diameter": 0.36, "pitch": 0.07,
        "modeled": false, "angle": 60.0, "face_group_record_indices": [],
        "extended": {"external": false, "right_handed": true}
    }))
    .unwrap();
    construction.form = DesignThreadForm::CompactExtended(Located {
        value: std::num::NonZeroU32::new(10).unwrap(),
        offset: 0,
    });
    let thread = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#12"),
        DesignScopePayload::Thread(Some(construction)),
        12,
    )
    .unwrap();
    let scopes = [
        scope(STREAM, DesignFeatureKind::Hole, 10),
        thread,
        scope(STREAM, DesignFeatureKind::Extrude, 20),
    ];
    let timeline = crate::test_support::reverse_normal::timeline_in(STREAM, &[10, 20, 30]);
    let order = ordinals(&scopes, crate::design::test_support::order_of(&[timeline]));
    assert_eq!(order.item_position(STREAM, 12), Some(1));
    assert_eq!(order.item_position(STREAM, 20), Some(2));
    assert!(order.is_item(STREAM, 20));
    assert_eq!(order.items[&(STREAM, 30)], 3);
}

#[test]
fn each_assumption_on_the_state_bytes_of_a_tail_is_a_loss_that_names_its_feature() {
    use crate::loss::F3dLossCode;
    use cadmpeg_f3d_native::records::feature::scope::DesignScopeTailFlags;

    let clear = DesignScopeTailFlags {
        suppression: [false; 2],
        unevaluated: false,
        wide_state: None,
        state_offset: 0,
        no_result: false,
        rolled_back: false,
        no_result_offset: 3,
        envelope_offset: None,
    };
    let unevaluated = DesignScopeTailFlags {
        unevaluated: true,
        no_result: true,
        ..clear
    };
    let wide = DesignScopeTailFlags {
        suppression: [true, false],
        wide_state: Some([2, 0, 0].into()),
        no_result: true,
        ..clear
    };
    for (flags, code, text) in [
        (
            unevaluated,
            F3dLossCode::FeatureUnevaluatedStateAssumed,
            "active feature with no current result",
        ),
        (
            wide,
            F3dLossCode::FeatureStateByteAboveOne,
            "stores 2 at state byte 0;",
        ),
    ] {
        let notes = super::tail_flag_assumption_notes(&flags, "feature f3d:model:feature#7", false);
        let [note] = notes.as_slice() else {
            panic!("one note: {notes:?}")
        };
        assert_eq!(note.code, code.kind());
        assert!(
            note.message.starts_with("feature f3d:model:feature#7 ") && note.message.contains(text),
            "{}",
            note.message
        );
    }
    assert!(!unevaluated.suppressed());
    assert!(wide.suppressed());
    assert_eq!(wide.stored_state(), [2, 0, 0]);
    assert!(super::tail_flag_assumption_notes(&clear, "feature", false).is_empty());
}

#[test]
fn unreadable_feature_order_charges_a_decode_loss() {
    let scopes = [
        scope(STREAM, DesignFeatureKind::Sketch, 20),
        scope(STREAM, DesignFeatureKind::Extrude, 21),
    ];
    let order = ordinals(&scopes, crate::design::test_support::order_of(&[]));
    assert_eq!(order.unread_streams.len(), 1);
    let mut losses = Vec::new();
    let features = read(&scopes, &order, &[], &mut losses);
    assert!(features.is_empty());
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureOrderUnread.kind()));
}
