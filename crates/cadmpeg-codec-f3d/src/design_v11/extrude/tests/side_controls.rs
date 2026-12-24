// SPDX-License-Identifier: Apache-2.0
//! The losses of the side control fields in each reference spelling.

use super::*;
use crate::records::feature::extrude::{DesignExtrudeSideControls, DesignExtrudeWall};
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::test_support::typed_reference_scopes::{parse, typed_scope_frame};
use std::num::NonZeroU32;

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeSideControlAssumed;

/// A through-all Extrude on its first or on both sides, with control word `2`
/// on each.
fn controlled(sides: u32) -> DesignExtrudeScope {
    let both = sides == 2;
    let mut stored = stored(to(if both {
        DesignExtrudeExtent::TwoSidedThroughAll
    } else {
        DesignExtrudeExtent::OneSidedThroughAll
    }));
    let Some(DesignExtrudePrologue::ReferenceAware {
        direction_face_extend_values,
        side_extent_discriminators,
        side_extent_discriminator_offsets,
        ..
    }) = &mut stored.extrude_prologue
    else {
        panic!("reference-aware prologue")
    };
    *direction_face_extend_values = [sides, 2];
    *side_extent_discriminators = [4, if both { 4 } else { 0 }];
    *side_extent_discriminator_offsets = [77, 90];
    stored.extrude_side_controls = Some(DesignExtrudeSideControls {
        first: 2,
        second: if both { 2 } else { 0 },
        ..DesignExtrudeSideControls::default()
    });
    stored
}

fn messages(stated: &Stated) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(&stated.losses, &ASSUMED.kind())
}

fn keeps_the_word(stated: &Stated) -> bool {
    extrude(stated)
        .native_options
        .get(&cadmpeg_ir::codec_name!("f3d:first_side_control"))
        == Some(&NativeOption::Integer(Dimension::Literal(2)))
}

#[test]
fn the_plain_spelling_reads_control_word_two_without_a_loss() {
    for sides in [1, 2] {
        let stated = with(extrusion(controlled(sides))).stated();
        assert!(keeps_the_word(&stated));
        assert_eq!(messages(&stated), Vec::<&str>::new());
    }
}

#[test]
fn the_typed_spelling_charges_control_word_two() {
    let mut scope = parse(&typed_scope_frame(5, "Extrude")).expect("a typed scope");
    assert!(scope.has_typed_references());
    scope.id = format!("{STREAM}:design-parameter-scope#0");
    let DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() else {
        panic!("an Extrude scope")
    };
    *slot = Some(controlled(1));
    let stated = Document::new([scope]).stated();
    assert!(keeps_the_word(&stated));
    let [message] = messages(&stated)[..] else {
        panic!("one assumption: {:?}", stated.losses)
    };
    assert!(message.contains("typed-reference spelling (DR-4208)"));
}

/// A one-sided through-all prologue in the widened legacy lane.
fn legacy_through_all() -> DesignExtrudePrologue {
    DesignExtrudePrologue::LegacyShifted {
        operation_prefix_marker_offset: None,
        operation: DesignExtrudeOperation::Cut,
        operation_offset: 27,
        direction_face_extend_values: [1, 2],
        side_extent_discriminators: [4, 0],
        side_extent_discriminator_offsets: [116, 130],
        extent: Some(DesignExtrudeExtent::OneSidedThroughAll),
        distance_tail: None,
        direction_face_extend_offsets: [31, 35],
        direction_reversed: false,
        direction_reversed_offset: 39,
        solid_operation: true,
        solid_operation_offset: 40,
        start: DesignExtrudeStart::ProfilePlane,
        start_offset: 41,
    }
}

#[test]
fn the_legacy_shifted_spelling_charges_control_word_two() {
    let mut stored = controlled(1);
    stored.extrude_prologue = Some(legacy_through_all());
    let stated = with(extrusion(stored)).stated();
    assert!(keeps_the_word(&stated));
    let [message] = messages(&stated)[..] else {
        panic!("one assumption: {:?}", stated.losses)
    };
    assert!(message.contains("legacy shifted spelling (DR-4208)"));
}

#[test]
fn an_unread_legacy_word_is_charged_and_keeps_the_extent() {
    let mut stored = controlled(1);
    stored.extrude_prologue = Some(legacy_through_all());
    stored.extrude_side_controls = Some(DesignExtrudeSideControls {
        target_option: NonZeroU32::new(3),
        second_extent_word: NonZeroU32::new(7),
        ..DesignExtrudeSideControls::default()
    });
    let stated = with(extrusion(stored)).stated();
    assert_eq!(*limits(&stated).1, Limit::ThroughAll);
    for (key, value) in [
        (cadmpeg_ir::codec_name!("f3d:first_side_target_option"), 3),
        (cadmpeg_ir::codec_name!("f3d:second_side_extent_word"), 7),
    ] {
        assert_eq!(
            extrude(&stated).native_options.get(&key),
            Some(&NativeOption::Integer(Dimension::Literal(value)))
        );
    }
    let [message] = messages(&stated)[..] else {
        panic!("one assumption: {:?}", stated.losses)
    };
    assert!(message.contains("target option 3, second-side extent word 7"));
    assert!(message.contains("(DR-4683)"));
}

#[test]
fn a_thin_wall_behind_a_nonzero_second_side_field_is_charged() {
    let side = DesignExtrudeWall {
        location: DesignExtrudeWallLocation::Side1,
        location_offset: 0,
        owner: None,
    };
    for (sides, thin, charged) in [(2, true, true), (2, false, false), (1, true, false)] {
        let mut stored = controlled(sides);
        stored.extrude_walls = Some(DesignExtrudeWalls {
            thin,
            thin_offset: 0,
            sides: [side; 2],
        });
        let stated = with(extrusion(stored)).stated();
        let messages = messages(&stated);
        assert_eq!(messages.len(), usize::from(charged), "{messages:?}");
        assert!(messages
            .iter()
            .all(|message| message.contains("thin-wall block")));
    }
}
