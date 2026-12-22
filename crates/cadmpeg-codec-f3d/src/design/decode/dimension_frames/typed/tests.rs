// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use crate::design::test_support::typed_dimension_frame::*;
use crate::layout::sketch_item_dimension_frame_linear as linear_measurement;
use crate::layout::sketch_item_dimension_frame_text as text_frame;
use crate::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_core::decode::View;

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
fn a_frame_of_each_frame_type_is_read() {
    for kind in [Kind::Linear, Kind::Angular, Kind::Diameter, Kind::Radial] {
        let frames = Frame::of_kind(kind).decode();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].annotation_bytes(), annotation(kind));
    }
}

#[test]
fn an_eleven_byte_reference_frame_is_no_typed_frame() {
    assert!(Frame {
        plain_references: true,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_paired_header_at_the_end_of_the_companion_keeps_the_native_dimension() {
    assert!(Frame {
        end_after_paired: Some(0),
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_paired_part_past_the_end_of_the_companion_keeps_the_native_dimension() {
    for length in [11, 138] {
        assert!(Frame {
            end_after_paired: Some(length),
            ..Frame::default()
        }
        .is_refused());
    }
    assert_eq!(
        Frame {
            end_after_paired: Some(139),
            ..Frame::default()
        }
        .decode()
        .len(),
        1
    );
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
fn each_property_block_form_is_read() {
    let empty = Frame {
        properties: Properties::Empty,
        ..Frame::default()
    }
    .decode();
    assert_eq!(empty.len(), 1);
    assert_eq!(empty[0].entity_genesis(), None);
    let genesis = Frame {
        properties: Properties::Genesis,
        ..Frame::default()
    }
    .decode();
    assert_eq!(genesis.len(), 1);
    assert_eq!(genesis[0].entity_genesis(), Some(GENESIS));
}

#[test]
fn a_frame_of_one_measured_member_is_read() {
    let frame = Frame {
        members: vec![FIRST],
        returns: vec![FIRST],
        ..Frame::default()
    };
    assert_eq!(frame.decode().len(), 1);
}

#[test]
fn two_operands_with_an_empty_property_block_are_no_typed_frame() {
    for kind in [Kind::Diameter, Kind::Radial] {
        assert!(Frame {
            properties: Properties::Empty,
            ..Frame::of_kind(kind)
        }
        .is_refused());
    }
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

#[test]
fn another_paired_flag_byte_keeps_the_native_dimension() {
    assert!(Frame {
        flag: 2,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn the_null_locus_names_record_zero_or_the_registered_asset_settings() {
    let registered = Frame {
        null_target: ASSET_SETTINGS_RECORD,
        ..Frame::default()
    };
    assert_eq!(registered.decode().len(), 1);
    let zero_unregistered = Frame {
        asset_settings: None,
        ..Frame::default()
    };
    assert_eq!(zero_unregistered.decode().len(), 1);
    assert!(Frame {
        null_target: ASSET_SETTINGS_RECORD,
        asset_settings: None,
        ..Frame::default()
    }
    .is_refused());
    assert!(Frame {
        null_type: POINT,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_asset_settings_record_that_is_sketch_geometry_is_no_null_locus() {
    assert!(Frame {
        null_target: FIRST,
        asset_settings: Some(FIRST),
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_head_off_its_fixed_values_keeps_the_native_dimension() {
    assert!(Frame {
        head_fill: 1,
        ..Frame::default()
    }
    .is_refused());
    assert!(Frame {
        marker: 0,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_operand_count_out_of_range_keeps_the_native_dimension() {
    assert!(Frame {
        members: Vec::new(),
        returns: Vec::new(),
        ..Frame::default()
    }
    .is_refused());
    assert!(Frame {
        members: vec![FIRST, SECOND, FIRST],
        returns: vec![SECOND, FIRST, FIRST],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_return_run_other_than_the_measured_members_keeps_the_native_dimension() {
    assert!(Frame {
        returns: vec![SECOND, SECOND],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_operand_whose_type_is_not_its_target_type_keeps_the_native_dimension() {
    assert!(Frame {
        operand_type: OWNER_TYPE,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_operand_that_is_no_decoded_sketch_geometry_keeps_the_native_dimension() {
    assert!(Frame {
        members: vec![FIRST, UNDECODED_POINT],
        returns: vec![UNDECODED_POINT, FIRST],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_owner_reference_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        owner_type: POINT,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_owner_reference_to_a_record_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        owner_type: SKETCH_TYPE,
        owner_registration: SKETCH_TYPE,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_owner_reference_to_an_owner_without_a_dimension_parameter_keeps_the_native_dimension() {
    assert!(Frame {
        owner: UNGOVERNED_OWNER,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_frame_in_the_payload_of_a_companion_of_no_dimension_keeps_the_native_dimension() {
    assert!(!Frame::default().is_refused());
    assert!(Frame {
        holding_companion: COMPANION + 1,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn an_owner_reference_to_no_decoded_owner_keeps_the_native_dimension() {
    assert!(Frame {
        owner: 999,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_member_count_other_than_the_measured_operands_keeps_the_native_dimension() {
    assert!(Frame {
        stored_member_count: Some(1),
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_return_member_whose_type_is_not_its_target_type_keeps_the_native_dimension() {
    assert!(Frame {
        return_type: OWNER_TYPE,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_primary_part_that_ends_on_a_nonzero_byte_keeps_the_native_dimension() {
    assert!(Frame {
        end_of_primary: 1,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_frame_type_of_another_dimension_kind_keeps_the_native_dimension() {
    assert!(Frame {
        primary_class: ANGULAR_CLASS,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_paired_record_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        paired_class: ANGULAR_CLASS,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_sketch_container_reference_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        container_type: POINT,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_container_reference_to_a_record_with_no_sketch_header_keeps_the_native_dimension() {
    assert!(Frame {
        container: HEADERLESS_SKETCH,
        closing_container: HEADERLESS_SKETCH,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_container_reference_to_a_sketch_header_of_another_type_keeps_the_native_dimension() {
    assert!(Frame {
        container: FIRST,
        closing_container: FIRST,
        container_type: POINT,
        sketch_headers: vec![SKETCH, FIRST],
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn two_different_sketch_container_references_keep_the_native_dimension() {
    assert!(Frame {
        closing_container: HEADERLESS_SKETCH,
        ..Frame::default()
    }
    .is_refused());
}

#[test]
fn a_paired_part_off_its_fixed_values_keeps_the_native_dimension() {
    for frame in [
        Frame {
            paired_head_fill: 1,
            ..Frame::default()
        },
        Frame {
            paired_fill: 1,
            ..Frame::default()
        },
        Frame {
            scale: 2.0,
            ..Frame::default()
        },
        Frame {
            after_flag: 1,
            ..Frame::default()
        },
    ] {
        assert!(frame.is_refused());
    }
}

/// The native-link findings that validation gives the annotation frames of
/// `native`.
fn frame_findings(native: crate::native::F3dNative) -> Vec<cadmpeg_ir::report::check::Finding> {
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
fn a_paired_part_past_the_owned_payload_keeps_the_native_dimension() {
    assert!(!Frame::default().is_refused());
    assert!(Frame {
        payload_shortfall: 1,
        ..Frame::default()
    }
    .is_refused());
}
