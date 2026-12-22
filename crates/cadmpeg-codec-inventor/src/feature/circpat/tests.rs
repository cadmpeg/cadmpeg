// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::scalar::Angle;

use super::{is_whole_turn, read_suppression, tail, tail_slots};
use crate::feature::tests::{reference, reference_list, segment, test_header};
use crate::feature::{
    PmDcPatternFamily, PmDcPatternFeature, PmDcPatternFeaturePayload, CIRCULAR_PATTERN_FEATURE_TYPE,
};
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::test_fixtures::{content_at, parse};

fn circular(slots: Vec<crate::pmdc::PmDcReference>) -> PmDcPatternFeature {
    Located::new(
        PmDcPatternFeaturePayload {
            save_version_major: 20,
            header: test_header(),
            state: -1,
            outline_value: 0,
            properties: reference_list(&[]),
            value: 0,
            participants: reference_list(&[5]),
            family: PmDcPatternFamily::Circular,
            property_slots: slots,
            control: 0,
            extension_values: Vec::new(),
        },
        RecordTypeId::from_bytes(CIRCULAR_PATTERN_FEATURE_TYPE),
        segment(),
        20,
    )
}

#[test]
fn a_whole_turn_is_a_full_circle() {
    assert!(is_whole_turn(Angle::FULL_TURN));
    assert!(!is_whole_turn(Angle::HALF_TURN));
    assert!(!is_whole_turn(
        Angle::new(Angle::FULL_TURN.get() - 1.0e-6).expect("angle")
    ));
}

#[test]
fn a_circular_record_reads_six_lead_references_before_its_tail() {
    let slots = [9, 10, 11, 12, 13, 14, 15, 16, 17]
        .into_iter()
        .map(reference)
        .collect::<Vec<_>>();
    let source = circular(slots);
    assert_eq!(tail(&source).len(), 3);
    assert_eq!(tail(&source)[0].index(), 15);
    assert_eq!(tail_slots(&source).collect::<Vec<_>>(), vec![6, 7, 8]);
}

fn suppression(count: u32, pairs: &[[u32; 2]]) -> Vec<u8> {
    let mut bytes = content_at(4, 20, &[]);
    bytes.extend_from_slice(&4u16.to_le_bytes());
    bytes.extend_from_slice(&0x3000u16.to_le_bytes());
    bytes.extend_from_slice(&count.to_le_bytes());
    if count != 0 {
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    for pair in pairs {
        bytes.extend_from_slice(&pair[0].to_le_bytes());
        bytes.extend_from_slice(&pair[1].to_le_bytes());
    }
    bytes
}

#[test]
fn an_empty_suppression_record_states_no_left_out_copy() {
    let pairs = parse(&suppression(0, &[]), |ctx, source| {
        read_suppression(ctx, source, 20)
    })
    .expect("read the suppression record");
    assert!(pairs.is_empty());
}

#[test]
fn a_suppression_record_reads_its_place_along_the_ring() {
    let pairs = parse(&suppression(2, &[[2, 1], [4, 1]]), |ctx, source| {
        read_suppression(ctx, source, 20)
    })
    .expect("read the suppression record");
    assert_eq!(pairs, vec![[2, 1], [4, 1]]);
}

#[test]
fn a_suppression_record_refuses_the_original_as_a_left_out_copy() {
    assert!(
        parse(&suppression(1, &[[1, 1]]), |ctx, source| read_suppression(
            ctx, source, 20
        ))
        .is_err()
    );
}

/// A list of references, as a record body states it.
fn list(values: &[u32]) -> Vec<u8> {
    let mut bytes = 2u16.to_le_bytes().to_vec();
    bytes.extend_from_slice(&0x3000u16.to_le_bytes());
    bytes.extend_from_slice(
        &u32::try_from(values.len())
            .expect("length fits")
            .to_le_bytes(),
    );
    if !values.is_empty() {
        bytes.extend_from_slice(
            &u32::try_from(values.len())
                .expect("length fits")
                .to_le_bytes(),
        );
        bytes.extend_from_slice(&0u32.to_le_bytes());
    }
    for value in values {
        bytes.extend_from_slice(&(value | 0x8000_0000).to_le_bytes());
    }
    bytes
}

#[test]
fn a_circular_record_parses_its_tail_to_the_end_of_the_payload() {
    let mut bytes = content_at(9, 20, &[]);
    bytes.extend_from_slice(&(-1i32).to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&list(&[]));
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&list(&[3]));
    for index in [21u32, 22, 23, 24, 25, 26] {
        bytes.extend_from_slice(&(index | 0x8000_0000).to_le_bytes());
    }
    bytes.push(0);
    for index in [31u32, 0, 32] {
        bytes.extend_from_slice(&(index | 0x8000_0000).to_le_bytes());
    }
    let record = parse(&bytes, |_, source| {
        crate::feature::parse_pattern_feature(source, 20, PmDcPatternFamily::Circular)
    })
    .expect("read the circular record");
    assert_eq!(record.family, PmDcPatternFamily::Circular);
    assert_eq!(record.control, 0);
    assert_eq!(record.participants.references().len(), 1);
    assert_eq!(
        record
            .property_slots
            .iter()
            .map(|reference| reference.index())
            .collect::<Vec<_>>(),
        vec![21, 22, 23, 24, 25, 26, 31, 0, 32]
    );
}

#[test]
fn a_circular_mode_record_reads_its_value_and_the_values_after_it() {
    let mut bytes = content_at(7, 20, &[]);
    bytes.extend_from_slice(&3i16.to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&0xffff_ffffu32.to_le_bytes());
    let record = parse(&bytes, |ctx, source| {
        crate::feature::parse_circular_pattern_mode(ctx, source, 20)
    })
    .expect("read the mode record");
    assert!(matches!(
        record.kind,
        crate::feature::PmDcFeaturePropertyKind::CircularPatternMode {
            type_value: 3,
            value: 2,
            ref values,
        } if values == &[0xffff_ffff]
    ));
}

#[test]
fn a_native_pattern_reports_the_missing_axis_boundary() {
    let source = circular(Vec::new());
    assert_eq!(
        super::native_reason(&source, |_| None),
        "its tail states no resolved work axis; a selected edge or face axis needs a resolved pick and witness line"
    );
}

#[test]
fn a_native_pattern_reports_the_control_guard_first() {
    let mut source = circular(Vec::new());
    source.edit(|payload| payload.control = 1);
    assert_eq!(
        super::native_reason(&source, |_| None),
        "its control byte states no field layout"
    );
}

#[test]
fn unqualified_tail_count_copies_are_checked_as_values() {
    let mut slots = vec![reference(0); 6];
    slots.push(crate::pmdc::PmDcReference::new(8, false).expect("count word"));
    slots.push(reference(19));
    let source = circular(slots);
    assert_eq!(tail_slots(&source).collect::<Vec<_>>(), vec![7]);
    assert!(super::count_copies_match(&source, 8));
    assert!(!super::count_copies_match(&source, 7));
}
