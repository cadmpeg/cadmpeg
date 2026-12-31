// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use crate::design::test_support::typed_dimension_frame::*;
use crate::layout::sketch_item_dimension_frame_linear as linear_measurement;
use crate::layout::sketch_item_dimension_frame_text as text_frame;
use cadmpeg_core::decode::View;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;

#[test]
fn a_typed_reference_frame_reads_its_operands_owner_and_sketch() {
    let frames = Frame::default().decode();
    let [frame] = frames.as_slice() else {
        panic!("one typed frame: {frames:?}");
    };
    let geometry = frame
        .operands()
        .iter()
        .map(|operand| operand.geometry_record_index.map(NonZeroU32::get))
        .collect::<Vec<_>>();
    assert_eq!(geometry, [None, Some(FIRST), Some(SECOND)]);
    assert_eq!(
        frame
            .operands()
            .iter()
            .map(|operand| operand.role)
            .collect::<Vec<_>>(),
        [3, 1, 1]
    );
    assert_eq!(frame.governing_owner_record_index, OWNER);
    assert_eq!(frame.governing_companion_record_index, COMPANION);
    assert_eq!(frame.companion_record_index, Some(COMPANION));
    assert_eq!(frame.owner_reference, SKETCH);
    assert_eq!(frame.typed_paired_flag(), Some(0));
    assert_eq!(frame.annotation_bytes(), annotation(Kind::Linear));
    assert_eq!(
        View::f64_le_at(frame.annotation_bytes(), linear_measurement::VALUE),
        Some(1.0)
    );
    assert_eq!(
        frame.annotation_bytes()[linear_measurement::LEN + text_frame::STYLE_BYTE],
        0
    );
    assert_eq!(frame.byte_offset(), 16);
}

#[test]
fn a_typed_frame_states_its_offsets_on_the_wire() {
    let frames = Frame::default().decode();
    let value = cadmpeg_core::serde_erase::json::to_value(&frames[0]).unwrap();
    let operands = &value["operands"];
    assert_eq!(operands[1]["geometry_reference_offset"], 16 + 24 + 55 + 1);
    assert_eq!(operands[1]["role_offset"], 16 + 24 + 55 + 51);
    assert_eq!(value["typed_paired_flag"], 0);
    let owner = value["governing_owner_reference_offset"].as_u64().unwrap();
    assert_eq!(
        value["return_member_offsets"],
        cadmpeg_core::json!([owner + 55, owner + 106])
    );
    let back: DesignDimensionAnnotationFrame =
        cadmpeg_core::serde_erase::json::from_value(value).unwrap();
    assert_eq!(back, frames[0]);
}

#[test]
fn a_source_kind_instance_is_the_kind_and_a_numeric_suffix() {
    assert!(super::is_source_kind_instance(
        "Linear Dimension-2",
        "Linear Dimension"
    ));
    assert!(super::is_source_kind_instance(
        "Linear Dimension-12",
        "Linear Dimension"
    ));
    for source_kind in [
        "Linear Dimension",
        "Linear Dimension-",
        "Linear Dimension-2a",
        "Linear Dimension 2",
        "Angular Dimension-2",
    ] {
        assert!(!super::is_source_kind_instance(
            source_kind,
            "Linear Dimension"
        ));
    }
}

#[test]
fn the_paired_flag_byte_one_is_read_and_charged() {
    let frames = Frame {
        flag: 1,
        ..Frame::default()
    }
    .decode();
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].typed_paired_flag(), Some(1));
    let flagged = Frame {
        flag: 1,
        ..Frame::default()
    };
    assert_eq!(
        flagged.losses(),
        [crate::loss::F3dLossCode::DimensionPairedFlagAssumed.kind()]
    );
    assert!(Frame::default().losses().is_empty());
}

#[test]
fn paired_flag_notes_name_each_frame_up_to_the_bound() {
    let ids = (0..=super::PAIRED_FLAG_NOTES)
        .map(|ordinal| format!("frame#{ordinal}"))
        .collect::<Vec<_>>();
    let flagged = ids.iter().map(String::as_str).collect::<Vec<_>>();
    let mut losses = Vec::new();
    super::charge_paired_flags(&flagged[..super::PAIRED_FLAG_NOTES], &mut losses);
    assert_eq!(losses.len(), super::PAIRED_FLAG_NOTES);
    assert!(losses
        .iter()
        .zip(&flagged)
        .all(|(loss, id)| loss.message.contains(&format!("frame {id} "))));
    losses.clear();
    super::charge_paired_flags(&flagged, &mut losses);
    assert_eq!(losses.len(), super::PAIRED_FLAG_NOTES + 1);
    assert!(losses[super::PAIRED_FLAG_NOTES]
        .message
        .starts_with("1 further typed-reference dimension frame(s)"));
}

fn frame_findings(
    native: cadmpeg_f3d_native::native::F3dNative,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    let frames = native
        .design_dimension_annotation_frames
        .iter()
        .map(|frame| frame.id.clone())
        .collect::<Vec<_>>();
    let mut ir = cadmpeg_ir::CadIr::empty();
    crate::test_support::native_fixture::add_empty_f3d_native(&mut ir);
    crate::test_support::native_fixture::update_f3d_native(&mut ir, |stored| *stored = native);
    crate::test_support::with_decode_context(|decode| {
        crate::validate::validate_native(decode, &ir).unwrap()
    })
    .into_iter()
    .filter(|finding| {
        finding.check == cadmpeg_ir::report::check::Check::NativeLinks
            && finding
                .entity
                .as_ref()
                .is_some_and(|entity| frames.contains(entity))
    })
    .collect()
}

#[test]
fn a_typed_frame_that_the_reader_admits_passes_native_validation() {
    for frame in [
        Frame::of_kind(Kind::Linear),
        Frame::of_kind(Kind::Angular),
        Frame::of_kind(Kind::Diameter),
        Frame::of_kind(Kind::Radial),
        Frame {
            flag: 1,
            ..Frame::default()
        },
        Frame {
            holding_companion: None,
            ..Frame::default()
        },
        Frame {
            payload_shortfall: 1,
            ..Frame::default()
        },
    ] {
        let native = frame.native();
        assert_eq!(native.design_dimension_annotation_frames.len(), 1);
        let findings = frame_findings(native);
        assert!(findings.is_empty(), "{findings:#?}");
    }
    let mut native = Frame::default().native();
    native.design_dimension_annotation_frames[0].owner_reference = UNDECODED_POINT;
    assert_eq!(frame_findings(native).len(), 1);
}

#[test]
fn a_frame_states_the_dimension_companion_whose_payload_holds_it() {
    let another = Some(COMPANION + 1);
    for (holding_companion, payload_shortfall, stated) in [
        (Some(COMPANION), 0, Some(COMPANION)),
        (another, 0, None),
        (None, 0, None),
        (Some(COMPANION), 1, None),
    ] {
        let frames = Frame {
            holding_companion,
            payload_shortfall,
            ..Frame::default()
        }
        .decode();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].governing_companion_record_index, COMPANION);
        assert_eq!(frames[0].companion_record_index, stated);
    }
}

#[test]
fn a_paired_part_ends_at_or_before_the_parameter_owner() {
    for (length, read) in [(0, 0), (11, 0), (138, 0), (139, 1)] {
        let frame = Frame {
            end_after_paired: Some(length),
            ..Frame::default()
        };
        assert_eq!(frame.decode().len(), read, "{length}");
    }
}

#[test]
fn a_typed_frame_after_its_parameter_owner_fails_native_validation() {
    let frame = Frame {
        holding_companion: None,
        ..Frame::default()
    };
    let (_, owner_offset, paired_offset) = frame.stream();
    for (length, findings) in [(0, 1), (138, 1), (139, 0)] {
        let mut native = frame.native();
        native.design_parameter_owners = vec![owner(
            OWNER,
            paired_offset + length,
            parameter(owner_offset, Kind::Linear).record_index,
            COMPANION,
        )];
        assert_eq!(frame_findings(native).len(), findings, "{length}");
    }
}

#[test]
fn a_frame_outside_each_payload_needs_a_record_index_row() {
    for (indexed, holding_companion, read) in [
        (false, Some(COMPANION), 1),
        (false, None, 0),
        (true, None, 1),
    ] {
        let frame = Frame {
            holding_companion,
            indexed,
            ..Frame::default()
        };
        assert_eq!(frame.decode().len(), read);
    }
}

#[test]
fn only_a_frame_outside_each_payload_must_precede_its_parameter_owner() {
    for (holding_companion, read) in [(Some(COMPANION), 1), (None, 0)] {
        let frame = Frame {
            holding_companion,
            owner_at: Some(0),
            ..Frame::default()
        };
        assert_eq!(frame.decode().len(), read);
    }
}

#[test]
fn a_frame_outside_each_payload_is_the_only_record_of_its_dimension() {
    let held = &[Some(COMPANION)][..];
    for (holding_companion, copy, stated, holders) in [
        (Some(COMPANION), Some(FRAME + 1), false, held),
        (Some(COMPANION), None, true, held),
        (None, None, false, &[None]),
        (None, Some(FRAME + 1), false, &[]),
        (None, None, true, &[]),
    ] {
        let frame = Frame {
            holding_companion,
            copy,
            stated,
            payload_shortfall: copy.map_or(0, |_| Frame::default().length()),
            ..Frame::default()
        };
        let found = frame
            .decode()
            .iter()
            .map(|frame| frame.companion_record_index)
            .collect::<Vec<_>>();
        assert_eq!(found, holders);
    }
}

#[test]
fn a_paired_part_of_another_record_is_not_the_part_of_a_frame() {
    let frame = Frame {
        holding_companion: None,
        paired_record: Some(FRAME + 1),
        ..Frame::default()
    };
    assert_eq!(frame.decode(), Vec::new());
}

#[test]
fn only_a_frame_in_the_payload_of_a_dimension_companion_follows_a_position() {
    for (holding_companion, count) in [(Some(COMPANION), 1), (None, 0)] {
        let frames = Frame {
            holding_companion,
            ..Frame::default()
        }
        .decode();
        assert_eq!(frames.len(), 1);
        assert_eq!(super::payload_followers(&frames).count(), count);
    }
}

#[test]
fn dimension_class_tag_and_frame_parsers_require_three_digits_without_leading_zero() {
    let tag_bytes = |tag: &[u8]| {
        let mut out = Vec::new();
        out.extend_from_slice(&u32::try_from(tag.len()).unwrap().to_le_bytes());
        out.extend_from_slice(tag);
        out
    };
    assert_eq!(
        super::dimension_class_tag(&tag_bytes(b"256"), 0),
        Some(("256", 7))
    );
    for rejected in [&b"abc"[..], &b"12"[..], &b"1234"[..], &b"012"[..]] {
        assert!(
            super::dimension_class_tag(&tag_bytes(rejected), 0).is_none(),
            "dimension_class_tag should reject {rejected:?}"
        );
        let mut plain = tag_bytes(rejected);
        plain.extend_from_slice(&[0; 64]);
        let empty = std::collections::HashSet::new();
        let refs = super::super::FrameReferences {
            geometry_indices: &empty,
            sketch_entities: &empty,
            null_locus: super::super::NullLocus(
                super::super::AssetSettingsRegistration::Unregistered,
            ),
        };
        assert!(
            super::super::parse_dimension_annotation_frame(
                &plain,
                0,
                plain.len(),
                None,
                &std::collections::HashMap::new(),
                refs,
            )
            .is_none(),
            "plain frame parser should reject tag {rejected:?}"
        );
    }
    assert_eq!(
        Frame {
            primary_class: LINEAR_CLASS,
            ..Frame::default()
        }
        .decode()
        .len(),
        1
    );
    for rejected in [*b"abc", *b"012"] {
        assert!(
            Frame {
                primary_class: rejected,
                ..Frame::default()
            }
            .decode()
            .is_empty(),
            "typed frame parser should reject tag {rejected:?}"
        );
    }
}
