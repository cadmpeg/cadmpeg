// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

use crate::test_support::typed_local_reference;
use crate::test_support::zip_fixture::{design_stream_archive, manifest_archive};
use crate::test_support::{counted_reference_record, put_reference};
use cadmpeg_core::serde_erase::json;

use super::{
    decode_parameters, parse_admitted_legacy_parameter_owner, parse_design_parameter_record,
    parse_parameter_owner, parse_text_parameter_owner, LegacyOwnerForm, ParsedParameterOwner,
};
use crate::design::test_support::{parameter_owner_frame, parameter_record};
use crate::test_support::lp_utf16;
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_f3d_native::records::{
    parameters::{DesignParameterCompanion, DesignParameterKind, DesignParameterOwner},
    recipes::{ConstructionRecipe, ConstructionRecipeKind},
};

mod comment_field;
mod compact_null_owner;
mod count_forms;
mod expression_flags;
mod header_flag;
mod registered_tail;
mod standalone_thread;
mod tail_forms;
mod text_owner;
mod typed_legacy_form;
mod unparsed_frames;

fn parse_legacy_parameter_owner_68(
    frame: &[u8],
    evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
    frame_start: u64,
) -> Option<ParsedParameterOwner> {
    let form = LegacyOwnerForm::Bytes68;
    parse_admitted_legacy_parameter_owner(frame, evaluated, frame_start, false, form)
}

fn parse_legacy_parameter_owner_88(
    frame: &[u8],
    evaluated: cadmpeg_f3d_native::records::identity::Located<f64>,
    frame_start: u64,
) -> Option<ParsedParameterOwner> {
    let form = LegacyOwnerForm::Bytes88;
    parse_admitted_legacy_parameter_owner(frame, evaluated, frame_start, false, form)
}

fn parameter_type_metadata() -> Vec<u8> {
    crate::test_support::streams_fixture::design_metastream_with_records(
        &[(
            "B0556F58-EE09-46A7-B18F-E296F48E5B13",
            "A7AEA631-985B-4DD1-8CE2-DE2C-14B54081",
            3,
            "CommonData",
            &[19],
        )],
        &[],
    )
}

fn owned_dimension_record() -> Vec<u8> {
    parameter_record(
        Some(0xee),
        "40.00 mm",
        "Linear Dimension-2",
        Some("mm"),
        "d1",
        4.0,
    )
}

fn widen_discriminator(frame: &mut Vec<u8>, discriminator: u64) {
    frame[22..30].copy_from_slice(&discriminator.to_le_bytes());
    frame.splice(22..22, [0; 4]);
}

fn text_envelope(text: &str) -> Vec<u8> {
    let mut envelope = vec![0];
    lp_utf16(&mut envelope, text);
    envelope
}

#[derive(Clone, Copy)]
pub(super) struct CompactParameter<'a> {
    pub(super) class_tag: &'a [u8; 3],
    pub(super) record_index: u32,
    pub(super) owner: Option<u32>,
    pub(super) source_ordinal: u32,
    pub(super) expression: &'a str,
    pub(super) expression_trailer: [u8; 5],
    pub(super) source_kind: &'a str,
    pub(super) unit: Option<&'a str>,
    pub(super) name: &'a str,
    pub(super) evaluated_value: f64,
    pub(super) collection: u8,
}

pub(super) fn push_parameter_body(out: &mut Vec<u8>, param: &CompactParameter<'_>) {
    match param.owner {
        Some(owner) => {
            out.push(1);
            out.extend_from_slice(&owner.to_le_bytes());
            out.extend_from_slice(&[0; 6]);
        }
        None => out.push(0),
    }
    lp_utf16(out, param.expression);
    out.extend_from_slice(&param.expression_trailer);
    lp_utf16(out, param.source_kind);
    if let Some(unit) = param.unit {
        lp_utf16(out, unit);
    } else {
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    lp_utf16(out, param.name);
    out.extend_from_slice(&param.evaluated_value.to_le_bytes());
    out.extend_from_slice(&[0, 1, param.collection, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
}

pub(super) fn compact_parameter_record(param: CompactParameter<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(param.class_tag);
    out.extend_from_slice(&param.record_index.to_le_bytes());
    out.extend_from_slice(&[0; 15]);
    out.extend_from_slice(&param.source_ordinal.to_le_bytes());
    push_parameter_body(&mut out, &param);
    out
}

fn compact_owned_parameter_record(
    owner_record_index: u32,
    source_ordinal: u32,
    expression: &str,
    source_kind: &str,
    unit: Option<&str>,
    name: &str,
    evaluated_value: f64,
) -> Vec<u8> {
    compact_parameter_record(CompactParameter {
        class_tag: b"328",
        record_index: owner_record_index + 1,
        owner: Some(owner_record_index),
        source_ordinal,
        expression,
        expression_trailer: [0; 5],
        source_kind,
        unit,
        name,
        evaluated_value,
        collection: 19,
    })
}

fn class_287_parameter_record(source_kind: &str, name: &str) -> Vec<u8> {
    class_287_parameter_record_with_expression_trailer(source_kind, name, [0; 5])
}

fn class_287_parameter_record_with_expression_trailer(
    source_kind: &str,
    name: &str,
    expression_trailer: [u8; 5],
) -> Vec<u8> {
    compact_parameter_record(CompactParameter {
        class_tag: b"287",
        record_index: 887,
        owner: Some(886),
        source_ordinal: 20,
        expression: "0.4375 in",
        expression_trailer,
        source_kind,
        unit: Some("in"),
        name,
        evaluated_value: 1.11125,
        collection: 175,
    })
}

#[test]
fn a_unit_token_holds_at_most_64_units() {
    let parse = |length: usize| {
        let unit = "a".repeat(length);
        let record = compact_owned_parameter_record(5, 0, "1", "d1", Some(&unit), "n", 1.0);
        super::parse_design_parameter_record(&record).is_some()
    };
    assert!(parse(64));
    assert!(!parse(65));
}

#[test]
fn parameter_variants_have_exact_string_and_scalar_boundaries() {
    let user = parse_design_parameter_record(&parameter_record(
        None,
        "60 mm",
        "User Parameter",
        Some("mm"),
        "Width",
        6.0,
    ))
    .unwrap();
    assert_eq!(user.kind(), DesignParameterKind::User);
    assert_eq!(user.owner_record_index(), None);
    assert_eq!(user.unit().map(|field| field.value.as_str()), Some("mm"));
    assert_eq!(user.evaluated_value().get(), 6.0);

    let feature = parse_design_parameter_record(&parameter_record(
        Some(44),
        "Width / 2",
        "AlongDistance",
        Some("mm"),
        "d12",
        3.0,
    ))
    .unwrap();
    assert_eq!(feature.kind(), DesignParameterKind::Feature);
    assert_eq!(feature.owner_record_index(), Some(44));
    assert_eq!(feature.expression(), "Width / 2");

    let boolean = parse_design_parameter_record(&parameter_record(
        None,
        "1",
        "User Parameter",
        None,
        "OnOff",
        1.0,
    ))
    .unwrap();
    assert_eq!(boolean.unit(), None);
    assert_eq!(boolean.name(), "OnOff");

    let mut tangency = parameter_record(Some(24409), "1", "TangencyWeight", Some(""), "d81", 1.0);
    tangency[22..30].copy_from_slice(&6u64.to_le_bytes());
    let tangency = parse_design_parameter_record(&tangency).expect("prefixed unitless parameter");
    assert_eq!(
        tangency
            .family_discriminator()
            .map(|value| value.value.code()),
        Some(6)
    );
    assert_eq!(tangency.unit(), None);
    assert_eq!(tangency.name(), "d81");
    assert_eq!(tangency.evaluated_value().get(), 1.0);

    let mut earlier_tangency =
        parameter_record(Some(24409), "1", "TangencyWeight", Some(""), "d81", 1.0);
    earlier_tangency[22..30].copy_from_slice(&0u64.to_le_bytes());
    assert_eq!(
        parse_design_parameter_record(&earlier_tangency)
            .expect("earlier tangency parameter")
            .family_discriminator()
            .map(|value| value.value.code()),
        Some(0)
    );

    let mut scale_factor = parameter_record(Some(1331), "1", "ScaleFactor", None, "scale", 1.0);
    let scale_factor_tail = scale_factor.len() - 12;
    scale_factor[scale_factor_tail + 2] = 16;
    let scale_factor =
        parse_design_parameter_record(&scale_factor).expect("scale-factor parameter");
    assert_eq!(
        scale_factor
            .family_discriminator()
            .map(|value| value.value.code()),
        Some(5)
    );
    assert_eq!(scale_factor.owner_record_index(), Some(1331));
    assert_eq!(scale_factor.unit(), None);
    assert_eq!(scale_factor.evaluated_value().get(), 1.0);

    for discriminator in [1u64, 2, 3, 4, 5] {
        let mut earlier_distance = parameter_record(
            Some(44),
            "Width / 2",
            "AlongDistance",
            Some("mm"),
            "d12",
            3.0,
        );
        earlier_distance[22..30].copy_from_slice(&discriminator.to_le_bytes());
        assert_eq!(
            parse_design_parameter_record(&earlier_distance)
                .expect("earlier feature parameter")
                .family_discriminator()
                .map(|value| u64::from(value.value.code())),
            Some(discriminator)
        );
    }

    let mut invalid_tangency = earlier_tangency;
    invalid_tangency[22..30].copy_from_slice(&7u64.to_le_bytes());
    assert!(parse_design_parameter_record(&invalid_tangency).is_none());

    let mut revised_distance = parameter_record(
        Some(44),
        "Width / 2",
        "AlongDistance",
        Some("mm"),
        "d12",
        3.0,
    );
    revised_distance[22..30].copy_from_slice(&6u64.to_le_bytes());
    let tail = revised_distance.len() - 12;
    revised_distance[tail + 2] = 16;
    assert_eq!(
        parse_design_parameter_record(&revised_distance)
            .expect("revision-six feature parameter")
            .family_discriminator()
            .map(|value| value.value.code()),
        Some(6)
    );

    let mut current_distance = revised_distance.clone();
    current_distance[22..30].copy_from_slice(&5u64.to_le_bytes());
    assert_eq!(
        parse_design_parameter_record(&current_distance)
            .expect("discriminator-five feature parameter")
            .family_discriminator()
            .map(|value| value.value.code()),
        Some(5)
    );

    let mut invalid_distance = revised_distance.clone();
    invalid_distance[22..30].copy_from_slice(&7u64.to_le_bytes());
    assert!(parse_design_parameter_record(&invalid_distance).is_none());

    let mut sheet_metal =
        parameter_record(Some(301), "50.00 mm", "FlangeHeight", Some("mm"), "d2", 5.0);
    sheet_metal[22..30].copy_from_slice(&6u64.to_le_bytes());
    let (_, expression_end) =
        cadmpeg_f3d_native::bytes::lp_utf16_bounded(&sheet_metal, 46, 1..=256)
            .expect("sheet-metal expression");
    sheet_metal.insert(expression_end + 9, 0);
    let tail = sheet_metal.len() - 12;
    sheet_metal[tail + 2] = 16;
    let sheet_metal = parse_design_parameter_record(&sheet_metal)
        .expect("sheet-metal parameter with ten-byte expression trailer");
    assert_eq!(sheet_metal.source_kind(), "FlangeHeight");
    assert_eq!(sheet_metal.owner_record_index(), Some(301));
    assert_eq!(sheet_metal.evaluated_value().get(), 5.0);
}

#[test]
fn duplicate_parameter_index_keeps_the_first_serialized_frame() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut bulk = parameter_record(Some(44), "first", "AlongDistance", Some("mm"), "d71", 1.0);
    let second = parameter_record(Some(44), "second", "AlongDistance", Some("mm"), "d71", 2.0);
    bulk.extend_from_slice(&second);

    // This archive has no MetaStream, so no primary index names a live sibling.
    let archive = manifest_archive(&[(stream, &bulk)]);

    let parameters = with_scan(&archive, decode_parameters).unwrap();
    let [parameter] = parameters.parameters.as_slice() else {
        panic!("expected one canonical parameter");
    };
    assert_eq!(parameter.record_index, 71);
    assert_eq!(parameter.byte_offset(), 0);
    assert_eq!(parameter.expression(), "first");
    assert_eq!(parameter.evaluated_value().get(), 1.0);
}

#[test]
fn primary_index_names_the_later_parameter_frame() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let first = parameter_record(Some(44), "first", "AlongDistance", Some("mm"), "d71", 1.0);
    let second = parameter_record(Some(44), "second", "AlongDistance", Some("mm"), "d71", 2.0);
    let primary_offset = u64::try_from(first.len()).unwrap();
    let mut bulk = first;
    bulk.extend_from_slice(&second);
    let meta = crate::test_support::streams_fixture::design_metastream_with_records(
        &[(super::PARAMETER_TAIL_TYPE_GUID, "", 1, "CommonData", &[19])],
        &[(71, primary_offset)],
    );
    let archive = design_stream_archive(stream, &bulk, &meta);
    let parameters = with_scan(&archive, decode_parameters).unwrap();
    let [parameter] = parameters.parameters.as_slice() else {
        panic!(
            "expected one canonical parameter, got {}",
            parameters.parameters.len()
        );
    };
    assert_eq!(parameter.record_index, 71);
    assert_eq!(parameter.byte_offset(), primary_offset);
    assert_eq!(parameter.expression(), "second");
    assert_eq!(parameter.evaluated_value().get(), 2.0);
}

fn compact_parameter_owner_frame() -> Vec<u8> {
    let mut frame = counted_reference_record(103, *b"406", 6653, 1, 6644);
    frame[35..39].copy_from_slice(&0u32.to_le_bytes());
    frame[40..48].copy_from_slice(&8.2f64.to_le_bytes());
    put_reference(&mut frame, 48, 6654);
    frame[59..63].copy_from_slice(&4u32.to_le_bytes());
    put_reference(&mut frame, 67, 6644);
    put_reference(&mut frame, 80, 6655);
    put_reference(&mut frame, 92, 6644);
    frame
}

fn compact_variant_parameter_owner_frame() -> Vec<u8> {
    let mut frame = compact_parameter_owner_frame();
    frame[4..7].copy_from_slice(b"299");
    frame[78] = 1;
    frame[79] = 0;
    frame
}

fn legacy_parameter_owner_68_frame(class_tag: &str) -> Vec<u8> {
    let mut frame = vec![0; 68];
    frame[0..4].copy_from_slice(&3u32.to_le_bytes());
    frame[4..7].copy_from_slice(class_tag.as_bytes());
    frame[7..11].copy_from_slice(&100u32.to_le_bytes());
    frame[19] = 1;
    frame[33] = 1;
    frame[34..38].copy_from_slice(&101u32.to_le_bytes());
    frame[44..48].copy_from_slice(&290u32.to_le_bytes());
    frame[55] = 1;
    frame[56..60].copy_from_slice(&102u32.to_le_bytes());
    frame
}

fn legacy_parameter_owner_88_frame(class_tag: &str) -> Vec<u8> {
    let mut frame = legacy_parameter_owner_68_frame(class_tag);
    frame.resize(88, 0);
    frame[48..52].fill(0);
    frame[52] = 1;
    frame[53..57].copy_from_slice(&77u32.to_le_bytes());
    frame[65] = 1;
    frame[66..70].copy_from_slice(&102u32.to_le_bytes());
    frame[77] = 1;
    frame[78..82].copy_from_slice(&77u32.to_le_bytes());
    frame
}

fn counted_parameter_owner_frame() -> Vec<u8> {
    let mut frame = counted_reference_record(101, *b"316", 44, 1, 12);
    frame[35..39].copy_from_slice(&2u32.to_le_bytes());
    put_reference(&mut frame, 40, 6);
    put_reference(&mut frame, 45, 45);
    frame[56..60].copy_from_slice(&9u32.to_le_bytes());
    put_reference(&mut frame, 64, 12);
    frame[75] = 1;
    frame[76] = 1;
    put_reference(&mut frame, 78, 46);
    put_reference(&mut frame, 90, 12);
    frame
}

fn compact_typed_counted_parameter_owner_frame() -> Vec<u8> {
    let mut frame = counted_reference_record(100, *b"320", 44, 1, 12);
    put_reference(&mut frame, 40, 19);
    put_reference(&mut frame, 45, 46);
    frame[56..60].copy_from_slice(&9u32.to_le_bytes());
    put_reference(&mut frame, 64, 12);
    put_reference(&mut frame, 77, 45);
    put_reference(&mut frame, 89, 12);
    frame
}

fn compact_counted_parameter_owner_frame() -> Vec<u8> {
    let mut frame = counted_reference_record(99, *b"457", 44, 1, 12);
    frame[35..39].copy_from_slice(&2u32.to_le_bytes());
    frame[40..44].copy_from_slice(&6u32.to_le_bytes());
    put_reference(&mut frame, 44, 45);
    frame[55..59].copy_from_slice(&9u32.to_le_bytes());
    put_reference(&mut frame, 63, 12);
    put_reference(&mut frame, 76, 46);
    put_reference(&mut frame, 88, 12);
    frame
}

fn tagged_scalar_parameter_owner_frame() -> Vec<u8> {
    let mut frame = counted_reference_record(107, *b"406", 44, 1, 12);
    frame[35..39].copy_from_slice(&2u32.to_le_bytes());
    frame[39] = 1;
    frame[44..52].copy_from_slice(&6.0f64.to_le_bytes());
    put_reference(&mut frame, 52, 45);
    frame[63..67].copy_from_slice(&9u32.to_le_bytes());
    put_reference(&mut frame, 71, 12);
    put_reference(&mut frame, 84, 46);
    put_reference(&mut frame, 96, 12);
    frame
}

fn tagged_scalar_variant_parameter_owner_frame() -> Vec<u8> {
    let mut frame = counted_reference_record(108, *b"299", 44, 1, 12);
    frame[35..39].copy_from_slice(&1u32.to_le_bytes());
    frame[39] = 1;
    frame[44..52].copy_from_slice(&0.8f64.to_le_bytes());
    put_reference(&mut frame, 52, 45);
    frame[63..67].copy_from_slice(&73u32.to_le_bytes());
    put_reference(&mut frame, 71, 12);
    frame[82] = 1;
    put_reference(&mut frame, 85, 46);
    put_reference(&mut frame, 97, 12);
    frame
}

#[test]
fn legacy_parameter_owner_68_uses_parameter_scalar_and_zero_scope() {
    let parsed = parse_legacy_parameter_owner_68(
        &legacy_parameter_owner_68_frame("284"),
        cadmpeg_f3d_native::records::identity::Located {
            value: 0.0,
            offset: 700,
        },
        0,
    )
    .expect("legacy 68-byte parameter owner")
    .into_record("Design/BulkStream.dat", 0)
    .unwrap();
    assert_eq!(parsed.frame_length(), 68);
    assert_eq!(parsed.class_tag().as_str(), "284");
    assert_eq!(parsed.record_index(), 100);
    assert_eq!(parsed.parameter_record_index(), 101);
    assert_eq!(parsed.companion_record_index(), 102);
    assert_eq!(parsed.scope_record_index(), 0);
    assert_eq!(parsed.local_ordinal(), 0);
    assert_eq!(
        json::from_value::<cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire>(
            json::to_value(&parsed).unwrap()
        )
        .unwrap()
        .owned_ordinal,
        290
    );
    assert_eq!(parsed.evaluated_value().get(), 0.0);

    for class_tag in ["268", "282", "289", "292", "297", "299", "325", "336"] {
        assert!(
            parse_legacy_parameter_owner_68(
                &legacy_parameter_owner_68_frame(class_tag),
                cadmpeg_f3d_native::records::identity::Located {
                    value: 1.25,
                    offset: 700
                },
                0
            )
            .and_then(|parsed| parsed.into_record("Design/BulkStream.dat", 0))
            .is_some(),
            "class {class_tag}"
        );
    }
}

#[test]
fn legacy_parameter_owner_88_repeats_a_nonzero_scope_without_a_scalar_lane() {
    let parsed = parse_legacy_parameter_owner_88(
        &legacy_parameter_owner_88_frame("284"),
        cadmpeg_f3d_native::records::identity::Located {
            value: 2.5,
            offset: 700,
        },
        0,
    )
    .expect("legacy 88-byte parameter owner")
    .into_record("Design/BulkStream.dat", 0)
    .unwrap();
    assert_eq!(parsed.frame_length(), 88);
    assert_eq!(parsed.scope_record_index(), 77);
    assert_eq!(parsed.local_ordinal(), 0);
    assert_eq!(
        json::from_value::<cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire>(
            json::to_value(&parsed).unwrap()
        )
        .unwrap()
        .owned_ordinal,
        290
    );
    assert_eq!(parsed.parameter_record_index(), 101);
    assert_eq!(parsed.companion_record_index(), 102);
    assert_eq!(parsed.evaluated_value().get(), 2.5);

    for class_tag in ["282", "336", "325", "297"] {
        assert!(
            parse_legacy_parameter_owner_88(
                &legacy_parameter_owner_88_frame(class_tag),
                cadmpeg_f3d_native::records::identity::Located {
                    value: 2.5,
                    offset: 700
                },
                0
            )
            .is_some(),
            "class {class_tag} must use the admitted 88-byte owner grammar"
        );
    }
    assert!(parse_legacy_parameter_owner_88(
        &legacy_parameter_owner_88_frame("268"),
        cadmpeg_f3d_native::records::identity::Located {
            value: 2.5,
            offset: 700
        },
        0
    )
    .is_none());

    let mut mismatched = legacy_parameter_owner_88_frame("284");
    mismatched[78..82].copy_from_slice(&78u32.to_le_bytes());
    assert!(parse_legacy_parameter_owner_88(
        &mismatched,
        cadmpeg_f3d_native::records::identity::Located {
            value: 2.5,
            offset: 700
        },
        0
    )
    .is_none());
}

fn without_variant_padding(mut frame: Vec<u8>) -> Vec<u8> {
    frame.remove(frame.len() - 24);
    frame
}

#[test]
fn every_parsed_parameter_owner_frame_is_a_valid_owner_record() {
    let frames = [
        parameter_owner_frame(),
        compact_parameter_owner_frame(),
        compact_variant_parameter_owner_frame(),
        counted_parameter_owner_frame(),
        compact_typed_counted_parameter_owner_frame(),
        compact_counted_parameter_owner_frame(),
        tagged_scalar_parameter_owner_frame(),
        tagged_scalar_variant_parameter_owner_frame(),
        without_variant_padding(parameter_owner_frame()),
        without_variant_padding(counted_parameter_owner_frame()),
        without_variant_padding(tagged_scalar_variant_parameter_owner_frame()),
    ];
    for frame in frames {
        let parsed = parse_parameter_owner(&frame).expect("owner frame");
        let (length, variant) = (parsed.frame_length, parsed.variant);
        let super::FrameRelative(value_offset) = parsed.evaluated_value_offset;
        let owner = parsed
            .into_record("Design/BulkStream.dat", 1000)
            .unwrap_or_else(|| panic!("{length}-byte owner with variant {variant:?}"));
        assert_eq!(owner.frame_length(), length);
        assert_eq!(
            i128::from(owner.evaluated_value_offset()),
            1000 + value_offset
        );
    }
}

#[test]
fn a_bad_owner_record_is_listed_and_the_other_owners_are_read() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let parameter = |record_index: u32, owner: u32, byte_offset: u64| {
        let frame = typed_parameter_record(record_index, Some(owner), "Distance");
        crate::design::decode::parameters::parse_design_parameter_record(&frame)
            .map(|parsed| {
                let mut parsed = parsed;
                parsed.id =
                    cadmpeg_f3d_native::ids::native_design_parameter_id(stream, byte_offset);
                parsed
            })
            .expect("parameter frame")
    };
    let header = |record_index: u32, byte_offset: u64, ordinal: usize| {
        cadmpeg_f3d_native::records::decal::DesignRecordHeader {
            id: cadmpeg_f3d_native::ids::native_design_record_header_id(stream, ordinal),
            record_index,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "292".to_owned(),
            )
            .unwrap(),
            byte_offset,
        }
    };
    let mut bulk = parameter_owner_frame();
    let mut paired = [0; 11];
    paired[0..4].copy_from_slice(&3u32.to_le_bytes());
    paired[4..7].copy_from_slice(b"293");
    paired[7..11].copy_from_slice(&44u32.to_le_bytes());
    bulk.extend_from_slice(&paired);
    let lone = bulk.len();
    let mut unpaired = paired;
    unpaired[7..11].copy_from_slice(&54u32.to_le_bytes());
    bulk.extend_from_slice(&unpaired);
    let lone = u64::try_from(lone).unwrap();

    let good = parameter(45, 44, 200);
    let unpaired = parameter(55, 54, 300);
    let repeated = parameter(65, 64, 400);
    let unheaded = parameter(75, 74, 500);
    let headers = [
        header(44, 0, 0),
        header(54, lone, 1),
        header(64, 0, 2),
        header(64, lone, 3),
    ];
    let parameters = [good, unpaired.clone(), repeated.clone(), unheaded.clone()];
    let owners = with_scan(&manifest_archive(&[(stream, &bulk)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(scan, &parameters, &headers)
    })
    .expect("a bad owner does not stop the decode");

    assert_eq!(owners.owners.len(), 1);
    assert_eq!(owners.owners[0].record_index(), 44);
    assert_eq!(owners.unparsed, [repeated.id]);
}

#[test]
fn parameter_owner_uses_the_paired_same_index_header_as_its_boundary() {
    fn paired_header() -> [u8; 11] {
        let mut header = [0; 11];
        header[0..4].copy_from_slice(&3u32.to_le_bytes());
        header[4..7].copy_from_slice(b"293");
        header[7..11].copy_from_slice(&44u32.to_le_bytes());
        header
    }

    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let parameter = cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: cadmpeg_f3d_native::ids::native_design_parameter_id(stream, 200),
            byte_offset: 200,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("305".to_owned())
                .unwrap(),
            record_index: 45,
            source_ordinal: 0,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Distance".into(),
                Some(44),
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code0,
                    offset: 222,
                }),
            )
            .unwrap(),
            expression: "6 cm".into(),
            expression_offset: 240,
            source_kind_offset: 260,

            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "cm".into(),
                offset: 280,
            }),
            name: "distance".into(),
            name_offset: 300,
            evaluated_value: 6.0,
            evaluated_value_offset: 320,
        },
    )
    .unwrap();
    let header = cadmpeg_f3d_native::records::decal::DesignRecordHeader {
        id: cadmpeg_f3d_native::ids::native_design_record_header_id(stream, 0),
        record_index: 44,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "292".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
    };

    let mut exact = parameter_owner_frame();
    exact.extend_from_slice(&paired_header());
    let owners = with_scan(&manifest_archive(&[(stream, &exact)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&header),
        )
    })
    .expect("exact owner frame");
    let [owner] = owners.owners.as_slice() else {
        panic!("expected one parameter owner");
    };
    assert_eq!(owner.frame_length(), 104);
    assert!(owners.unparsed.is_empty());
    assert_eq!(owner.evaluated_value_offset(), 40);

    let text = parameter
        .clone()
        .with_text_value(Some(cadmpeg_f3d_native::records::identity::RecordedValue {
            value: "AB".into(),
            offset: 270,
        }))
        .unwrap();
    let owners = with_scan(&manifest_archive(&[(stream, &exact)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            std::slice::from_ref(&text),
            std::slice::from_ref(&header),
        )
    })
    .expect("text parameter owner");
    assert!(owners.owners.is_empty());
    assert_eq!(owners.unparsed, [text.id.clone()]);

    let mut text_frame = parameter_owner_frame();
    text_frame.splice(39..48, text_envelope("AB"));
    text_frame.extend_from_slice(&paired_header());
    let owners = with_scan(&manifest_archive(&[(stream, &text_frame)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            std::slice::from_ref(&text),
            std::slice::from_ref(&header),
        )
    })
    .expect("text owner frame");
    let [owner] = owners.owners.as_slice() else {
        panic!("expected the text parameter owner");
    };
    assert!(owners.unparsed.is_empty());
    assert_eq!(owner.scope_record_index(), 12);
    assert_eq!(owner.text_value(), Some("AB"));
    assert_eq!(owner.evaluated_value_offset(), 320);

    let mut compact = without_variant_padding(parameter_owner_frame());
    compact.extend_from_slice(&paired_header());
    let owners = with_scan(&manifest_archive(&[(stream, &compact)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&header),
        )
    })
    .expect("owner frame whose variant ends its scope lane");
    let [owner] = owners.owners.as_slice() else {
        panic!("expected one compact parameter owner");
    };
    assert_eq!(owner.frame_length(), 103);
    assert!(owners.unparsed.is_empty());
    assert_eq!(owner.evaluated_value_offset(), 40);

    let unresolved = with_scan(&manifest_archive(&[(stream, &[])]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            std::slice::from_ref(&parameter),
            &[],
        )
    })
    .expect("missing owner frame is retained as an unresolved binding");
    assert!(unresolved.owners.is_empty());
    assert!(unresolved.unparsed.is_empty());

    let mut lone = paired_header().to_vec();
    lone.extend_from_slice(&[0; 19]);
    let lone_owners = with_scan(&manifest_archive(&[(stream, &lone)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&header),
        )
    })
    .expect("the lone paired record of an omitted owner frame is not an owner");
    assert!(lone_owners.owners.is_empty());
    assert!(lone_owners.unparsed.is_empty());

    let mut extended = parameter_owner_frame();
    extended.push(0);
    extended.extend_from_slice(&paired_header());
    let unsupported = with_scan(&manifest_archive(&[(stream, &extended)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            std::slice::from_ref(&parameter),
            std::slice::from_ref(&header),
        )
    })
    .expect("unsupported owner bindings do not prevent decoding");
    assert!(unsupported.owners.is_empty());
    assert_eq!(unsupported.unparsed, [parameter.id.clone()]);

    let supported_at = u64::try_from(extended.len()).unwrap();
    let mut supported_frame = parameter_owner_frame();
    supported_frame[7..11].copy_from_slice(&54u32.to_le_bytes());
    supported_frame[49..53].copy_from_slice(&55u32.to_le_bytes());
    supported_frame[82..86].copy_from_slice(&56u32.to_le_bytes());
    extended.extend_from_slice(&supported_frame);
    let mut supported_pair = paired_header();
    supported_pair[7..11].copy_from_slice(&54u32.to_le_bytes());
    extended.extend_from_slice(&supported_pair);
    let supported_parameter = parse_design_parameter_record(&compact_owned_parameter_record(
        54,
        1,
        "6 cm",
        "Distance",
        Some("cm"),
        "span",
        6.0,
    ))
    .unwrap();
    let supported_header = cadmpeg_f3d_native::records::decal::DesignRecordHeader {
        id: cadmpeg_f3d_native::ids::native_design_record_header_id(stream, supported_at),
        record_index: 54,
        class_tag: header.class_tag.clone(),
        byte_offset: supported_at,
    };
    let native_parameters = [parameter, supported_parameter];
    let decoded = with_scan(&manifest_archive(&[(stream, &extended)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            &native_parameters,
            &[header, supported_header],
        )
    })
    .expect("a supported owner after an unsupported owner still decodes");
    assert_eq!(decoded.unparsed, [native_parameters[0].id.clone()]);
    let stated = crate::design::parameters::read(
        &crate::design::parameters::Inputs {
            parameters: &native_parameters,
            owners: &decoded.owners,
            ..Default::default()
        },
        &mut Vec::new(),
    );
    assert!(stated.iter().any(|parameter| {
        parameter.record == native_parameters[0].id
            && native_parameters[0].owner_record_index()
                == match parameter.owner {
                    crate::design::parameters::Owner::Unresolved(record) => Some(record),
                    _ => None,
                }
    }));
    assert_eq!(decoded.owners.len(), 1);
    assert_eq!(decoded.owners[0].record_index(), 54);
    assert_eq!(decoded.owners[0].parameter_record_index(), 55);
    assert_eq!(decoded.owners[0].evaluated_value().get(), 6.0);
}

#[test]
fn parameter_companion_orders_recipes_by_payload_byte_offset() {
    let stream = "f3d:Design/BulkStream.dat";
    let parameter = cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: format!("{stream}:design-parameter#20"),
            byte_offset: 1,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "305".to_owned(),
            )
            .unwrap(),
            record_index: 20,
            source_ordinal: 0,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Linear Dimension-1".into(),
                Some(21),
                None,
            )
            .unwrap(),
            expression: "distance".into(),
            expression_offset: 40,
            source_kind_offset: 60,

            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 70,
            }),
            name: "d1".into(),
            name_offset: 80,
            evaluated_value: 2.0,
            evaluated_value_offset: 90,
        },
    )
    .unwrap();
    let owner = DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: format!("{stream}:design-parameter-owner#21"),
            byte_offset: 0,
            frame_length: 104,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "292".to_owned(),
            )
            .unwrap(),
            record_index: 21,
            scope_record_index: 10,
            local_ordinal: 0,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap(),
            evaluated_value_offset: 40,
            parameter_record_index: 20,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 22,
        },
    )
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!("{stream}:design-parameter-companion#22"),
        10,
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("408".to_owned())
            .unwrap(),
        22,
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        52,
    );
    let recipe = |record_index, byte_offset| ConstructionRecipe {
        id: format!("{stream}:construction-recipe#{record_index}"),
        byte_offset,
        kind: ConstructionRecipeKind::Edge,
        design: None,
        recipe_index: 0,
        record_index: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
            value: record_index,
            offset: 0,
        }),
    };
    let recipes = [recipe(31, 100), recipe(30, 80)];

    let bound = super::bind_parameter_companion_payloads(
        vec![companion],
        &super::ParameterCompanionInputs {
            parameters: std::slice::from_ref(&parameter),
            owners: std::slice::from_ref(&owner),
            scopes: &[],
            entities: &[],
            headers: &[],
            recipes: &recipes,
            stream_lengths: &std::collections::HashMap::from([(stream.to_owned(), 200)]),
        },
    );

    let payload = bound[0].payload().expect("bound payload");
    assert_eq!(payload.byte_offset(), 68);
    assert_eq!(payload.byte_length(), 132);
    assert_eq!(
        payload.owned_recipe_ids(),
        [
            format!("{stream}:construction-recipe#30"),
            format!("{stream}:construction-recipe#31"),
        ]
    );
}

#[test]
fn parameter_source_rejects_an_owner_on_a_document_parameter() {
    let mut owned_document = parameter_record(Some(2), "1", "Distance", None, "d1", 1.0);
    owned_document[46 + 4 + 2 + 8] = 1;
    assert!(parse_design_parameter_record(&owned_document).is_none());
    let compact_user = compact_owned_parameter_record(2, 0, "1", "User Parameter", None, "d1", 1.0);
    assert!(parse_design_parameter_record(&compact_user).is_none());
    let legacy_user = class_287_parameter_record("User Parameter", "d1");
    assert!(parse_design_parameter_record(&legacy_user).is_none());
}

#[test]
fn parameter_owner_value_offset_is_localized_once() {
    let parsed = parse_parameter_owner(&parameter_owner_frame()).unwrap();
    assert_eq!(parsed.evaluated_value_offset, super::FrameRelative(40));
    let owner = parsed.into_record("Design/BulkStream.dat", 1000).unwrap();
    assert_eq!(owner.byte_offset(), 1000);
    assert_eq!(owner.evaluated_value_offset(), 1040);
    assert!(parse_parameter_owner(&parameter_owner_frame())
        .unwrap()
        .into_record("Design/BulkStream.dat", u64::MAX)
        .is_none());
    for owner in [
        parse_legacy_parameter_owner_68(
            &legacy_parameter_owner_68_frame("284"),
            cadmpeg_f3d_native::records::identity::Located {
                value: 2.5,
                offset: 700,
            },
            0,
        )
        .unwrap(),
        parse_legacy_parameter_owner_88(
            &legacy_parameter_owner_88_frame("284"),
            cadmpeg_f3d_native::records::identity::Located {
                value: 2.5,
                offset: 700,
            },
            0,
        )
        .unwrap(),
    ] {
        let owner = owner.into_record("Design/BulkStream.dat", 0).unwrap();
        assert_eq!(owner.evaluated_value_offset(), 700);
    }
}

#[test]
fn frame_relative_offsets_refuse_to_saturate_at_the_end_of_the_address_space() {
    use crate::design::decode::parameters::FrameRelative;

    assert_eq!(FrameRelative(1).absolute(u64::MAX), None);

    let payload = parameter_record(None, "1", "User Parameter", None, "p", 1.0);
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    assert!(super::parse_design_parameter(&payload)
        .expect("parsed parameter")
        .into_record(stream, u64::MAX)
        .is_none());

    let parsed = super::parse_design_parameter(&payload).expect("parsed parameter");
    assert!(super::locate_design_parameter(parsed, stream, usize::MAX).is_none());
}

const TYPED_PARAMETER_TAIL_TYPE: &str = "B0556F58-EE09-46A7-B18F-E296F48E5B13";
const TYPED_OWNER_TYPE: &str = "0F1E2D3C-4B5A-6978-8796-A5B4C3D2E1F0";

fn typed_parameter_record(record_index: u32, owner: Option<u32>, source_kind: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(b"331");
    out.extend_from_slice(&record_index.to_le_bytes());
    out.extend_from_slice(&[0; 15]);
    out.extend_from_slice(&8u32.to_le_bytes());
    let trailer: [u8; 5] = match owner {
        Some(owner) => {
            typed_local_reference(&mut out, u64::from(owner), TYPED_OWNER_TYPE);
            [0; 5]
        }
        None => {
            out.push(0);
            [0, 0, 0, 0, 1]
        }
    };
    lp_utf16(&mut out, "3 mm");
    out.extend_from_slice(&trailer);
    lp_utf16(&mut out, source_kind);
    lp_utf16(&mut out, "mm");
    lp_utf16(&mut out, "d1");
    out.extend_from_slice(&0.3f64.to_le_bytes());
    out.push(0);
    typed_local_reference(&mut out, 167, TYPED_PARAMETER_TAIL_TYPE);
    out
}

#[test]
fn wide_owned_parameter_accepts_eleven_zero_bytes_after_expression() {
    let mut frame = parameter_record(Some(1), "5 mm", "AlongDistance", Some("mm"), "d1", 1.0);
    frame[22..30].copy_from_slice(&6u64.to_le_bytes());
    let tail_at = frame.len() - 10;
    frame[tail_at] = 16;
    frame.splice(22..22, [0; 4]);
    let expression_end = 50 + 4 + 2 * "5 mm".len();
    frame.splice(expression_end..expression_end, [0; 2]);

    let parameter = parse_design_parameter_record(&frame).expect("wide owned parameter");
    assert_eq!(parameter.owner_record_index(), Some(1));
    assert_eq!(parameter.expression(), "5 mm");
    assert_eq!(parameter.source_kind(), "AlongDistance");
    let wire = json::to_value(&parameter).unwrap();
    assert_eq!(wire["source_kind_offset"], 77);
    assert_eq!(parameter.name(), "d1");
    assert_eq!(parameter.evaluated_value().get(), 1.0);

    for refused_at in [expression_end + 7, expression_end + 10] {
        let mut nonzero = frame.clone();
        nonzero[refused_at] = 1;
        assert!(parse_design_parameter_record(&nonzero).is_none());
    }
    let mut longer = frame.clone();
    longer.insert(expression_end, 0);
    assert!(parse_design_parameter_record(&longer).is_none());

    let mut narrow = frame.clone();
    narrow.drain(22..26);
    assert!(parse_design_parameter_record(&narrow).is_none());
    let mut scale = parameter_record(Some(1), "1", "ScaleFactor", None, "d1", 1.0);
    let tail_at = scale.len() - 10;
    scale[tail_at] = 16;
    scale.splice(22..22, [0; 4]);
    assert!(parse_design_parameter_record(&scale).is_some());
    let expression_end = 50 + 4 + 2;
    scale.splice(expression_end..expression_end, [0; 2]);
    let parameter = parse_design_parameter_record(&scale).expect("discriminator-5 wide parameter");
    assert_eq!(parameter.source_kind(), "ScaleFactor");
    assert_eq!(parameter.owner_record_index(), Some(1));
    scale[26..30].copy_from_slice(&4u32.to_le_bytes());
    let parameter = parse_design_parameter_record(&scale).expect("discriminator-4 wide parameter");
    assert_eq!(parameter.source_kind(), "ScaleFactor");
    assert_eq!(parameter.owner_record_index(), Some(1));
    scale[26..30].copy_from_slice(&3u32.to_le_bytes());
    assert!(parse_design_parameter_record(&scale).is_none());
}

#[test]
fn discriminated_expression_trailer_carries_flag_bytes() {
    let with_trailer = |owner: Option<u32>, source_kind: &str, flags: [u8; 5]| {
        let mut frame = parameter_record(owner, "4.00 mm", source_kind, Some("mm"), "d14", 0.4);
        frame[22..30].copy_from_slice(&4u64.to_le_bytes());
        let expression_at = if owner.is_some() { 46 } else { 36 };
        let (_, expression_end) =
            cadmpeg_f3d_native::bytes::lp_utf16_bounded(&frame, expression_at, 1..=256)
                .expect("expression");
        frame[expression_end + 4..expression_end + 9].copy_from_slice(&flags);
        frame
    };
    for flags in [
        [1, 0, 0, 0, 0],
        [0, 1, 0, 0, 0],
        [0, 0, 1, 0, 0],
        [0, 1, 1, 0, 0],
    ] {
        let parameter =
            parse_design_parameter_record(&with_trailer(Some(344), "Linear Dimension-10", flags))
                .expect("owned parameter with trailer flags");
        assert_eq!(parameter.owner_record_index(), Some(344));
        assert_eq!(parameter.kind(), DesignParameterKind::Dimension);
    }
    for flags in [[0, 0, 0, 1, 0], [1, 0, 0, 1, 0], [0, 0, 1, 1, 0], [0; 5]] {
        let parameter =
            parse_design_parameter_record(&with_trailer(None, "Linear Dimension-12", flags))
                .expect("owner-less dimension parameter with trailer flags");
        assert_eq!(parameter.owner_record_index(), None);
        assert_eq!(parameter.kind(), DesignParameterKind::Dimension);
    }
    assert!(parse_design_parameter_record(&with_trailer(
        Some(344),
        "AlongDistance",
        [0, 2, 0, 0, 0]
    ))
    .is_none());
    assert!(parse_design_parameter_record(&with_trailer(
        Some(344),
        "AlongDistance",
        [0, 0, 0, 0, 1]
    ))
    .is_none());
    let unflagged = parse_design_parameter_record(&with_trailer(None, "User Parameter", [0; 5]))
        .expect("null-owner parameter without the document flag");
    assert_ne!(unflagged.kind(), DesignParameterKind::User);
    let user =
        parse_design_parameter_record(&with_trailer(None, "User Parameter", [0, 0, 0, 1, 1]))
            .expect("document parameter with trailer flags");
    assert_eq!(user.kind(), DesignParameterKind::User);
}

#[test]
fn discriminated_thread_length_parameter_recovers_its_owner() {
    let mut bytes = parameter_record(
        Some(945),
        "10.00 mm",
        "ThreadLength",
        Some("mm"),
        "d18",
        1.0,
    );
    bytes[4..7].copy_from_slice(b"286");
    bytes[7..11].copy_from_slice(&944u32.to_le_bytes());
    bytes[22..30].copy_from_slice(&5u64.to_le_bytes());
    bytes[31..35].copy_from_slice(&18u32.to_le_bytes());
    let parameter = parse_design_parameter_record(&bytes).expect("thread length parameter");
    assert_eq!(parameter.source_kind(), "ThreadLength");
    assert_eq!(parameter.owner_record_index(), Some(945));
    assert_eq!(parameter.evaluated_value().get(), 1.0);
}

#[test]
fn an_instance_number_states_a_dimension_in_every_language() {
    for (source_kind, kind) in [
        ("Linear Dimension-2", DesignParameterKind::Dimension),
        ("Lineare Bemaßung-2", DesignParameterKind::Dimension),
        ("AlongDistance", DesignParameterKind::Feature),
        ("C-Pattern1-Count", DesignParameterKind::Feature),
    ] {
        let frame = parameter_record(Some(238), "40.00 mm", source_kind, Some("mm"), "d1", 4.0);
        let parameter = parse_design_parameter_record(&frame).expect("owned parameter");
        assert_eq!(parameter.kind(), kind, "{source_kind}");
    }
}

#[test]
fn an_owner_that_links_back_to_another_parameter_does_not_refuse_the_file() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let make_param = |index: u32, name: &str| {
        let byte_offset = u64::from(index) * 100;
        cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
            cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
                id: cadmpeg_f3d_native::ids::native_design_parameter_id(stream, byte_offset),
                byte_offset,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "305".to_owned(),
                )
                .unwrap(),
                record_index: index,
                source_ordinal: 0,
                source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                    "Distance".into(),
                    Some(44),
                    Some(cadmpeg_f3d_native::records::identity::Located {
                        value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code0,
                        offset: byte_offset + 22,
                    }),
                )
                .unwrap(),
                expression: "6 cm".into(),
                expression_offset: byte_offset + 40,
                source_kind_offset: byte_offset + 60,
                unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                    value: "cm".into(),
                    offset: byte_offset + 80,
                }),
                name: name.into(),
                name_offset: byte_offset + 100,
                evaluated_value: 6.0,
                evaluated_value_offset: byte_offset + 120,
            },
        )
        .unwrap()
    };
    let first = make_param(45, "first");
    let second = make_param(46, "second");
    let second_id = second.id.clone();
    let header = cadmpeg_f3d_native::records::decal::DesignRecordHeader {
        id: cadmpeg_f3d_native::ids::native_design_record_header_id(stream, 0),
        record_index: 44,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "292".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
    };
    let mut exact = parameter_owner_frame();
    exact.extend_from_slice(&3u32.to_le_bytes());
    exact.extend_from_slice(b"293");
    exact.extend_from_slice(&44u32.to_le_bytes());
    let owners = with_scan(&manifest_archive(&[(stream, &exact)]), |scan| {
        crate::design::decode::parameters::decode_parameter_owners(
            scan,
            &[first, second],
            std::slice::from_ref(&header),
        )
    })
    .unwrap_or_else(|err| panic!("unexpected refusal: {err:?}"));
    assert_eq!(owners.owners.len(), 1);
    assert_eq!(owners.owners[0].record_index(), 44);
    assert_eq!(owners.owners[0].parameter_record_index(), 45);
    assert_eq!(owners.unparsed, [second_id]);
}

#[test]
fn a_parameter_companion_with_a_nonzero_byte_in_its_zero_run_reports_a_loss() {
    let stream = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let mut companion = vec![0u8; 58];
    companion[0..4].copy_from_slice(&3u32.to_le_bytes());
    companion[4..7].copy_from_slice(b"256");
    companion[7..11].copy_from_slice(&46u32.to_le_bytes());
    companion[31] = 1;
    companion[32..36].copy_from_slice(&44u32.to_le_bytes());
    companion[42..50].copy_from_slice(&1u64.to_le_bytes());
    // Corrupt one byte in the 20-byte zero run.
    companion[15] = 1;
    let owner = DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: cadmpeg_f3d_native::ids::native_design_parameter_owner_id(stream, 0),
            byte_offset: 0,
            frame_length: 104,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "292".to_owned(),
            )
            .unwrap(),
            record_index: 44,
            scope_record_index: 12,
            local_ordinal: 0,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(6.0).unwrap(),
            evaluated_value_offset: 40,
            parameter_record_index: 45,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 46,
        },
    )
    .unwrap();
    let header = cadmpeg_f3d_native::records::decal::DesignRecordHeader {
        id: cadmpeg_f3d_native::ids::native_design_record_header_id(stream, 0),
        record_index: 46,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "256".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
    };
    let header_slice = [header];
    let headers =
        crate::design::decode::operands::face_sources::indexed_operand_headers(&header_slice);
    let (companions, unread) = with_scan(&manifest_archive(&[(stream, &companion)]), |scan| {
        super::decode_parameter_companions(scan, &[owner], &headers)
    })
    .unwrap();
    assert!(companions.is_empty());
    let note = crate::loss::F3dLossCode::ParameterCompanionUnread.note_records(&unread, "");
    assert!(
        note.message.contains(&format!("record 46 of {stream}")),
        "expected companion record 46 in loss message, got: {}",
        note.message
    );
}
