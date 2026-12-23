// SPDX-License-Identifier: Apache-2.0
//! The field and entity-token grammar of `catia.md` §7.3.2.

use cadmpeg_core::decode::test_support::work_charged;

use super::{null_references, EntityToken, Fields, Value};

/// A descriptor `E5 03000000 07 08 09`.
const DESCRIPTOR: [u8; 8] = [0xe5, 3, 0, 0, 0, 7, 8, 9];

fn values(payload: &[u8]) -> (Vec<Value<'_>>, Option<usize>) {
    let mut fields = Fields::new(payload, Some(0x40));
    let values = fields.by_ref().map(|field| field.value).collect();
    (values, fields.uncovered())
}

fn payload(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

type Token<'b> = (usize, u32, Option<u32>, Option<&'b [u8]>);

fn token<'b>(token: &EntityToken<'b>) -> Token<'b> {
    (
        token.offset,
        token.identity,
        token.entity(),
        token.descriptor,
    )
}

fn members<'b>(value: &Value<'b>) -> Vec<(Token<'b>, u32)> {
    let Value::List(list) = value else {
        panic!("a counted list");
    };
    list.members()
        .map(|member| (token(&member.entity), member.persistent_id))
        .collect()
}

#[test]
fn a_member_holds_an_entity_token_of_each_form() {
    let list = payload(&[
        &[0x40, 0x87, 0x81],
        &[0x86, 0x81],
        &[0x05, 0x87, 0x82],
        &DESCRIPTOR,
        &[0x88, 0x81],
        &[0x05],
        &DESCRIPTOR,
        &[0x81, 0x83],
        &[0x07, 0x81],
        &DESCRIPTOR,
        &[0x81],
        &[0x09],
        &DESCRIPTOR,
        &[0x81, 0x41, 0x81],
        &[0xfe],
    ]);
    let (read, uncovered) = values(&list);
    assert_eq!(uncovered, None);
    let bytes: &[u8] = &[7, 8, 9];
    let [value] = read.as_slice() else {
        panic!("one field");
    };
    assert_eq!(
        members(value),
        [
            ((3, 5, Some(5), None), 0),
            ((6, 6, Some(6), None), 1),
            ((16, 7, Some(0), Some(bytes)), 0),
            ((27, 0, Some(0), Some(bytes)), 2),
            ((30, 0, Some(0), Some(bytes)), 0),
            ((49, 0, Some(0), Some(bytes)), 0),
        ]
    );
}

#[test]
fn a_member_that_selects_a_field_names_no_entity() {
    let (read, uncovered) = values(&[0x40, 0x82, 0x81, 0x09, 0x86, 0x41, 0x81, 0xfe]);
    assert_eq!(uncovered, None);
    assert_eq!(members(&read[0]), [((4, 5, None, None), 0)]);
}

#[test]
fn a_descriptor_can_stand_before_a_single_and_a_record_field_value() {
    let bytes = payload(&[
        &[0x40],
        &DESCRIPTOR,
        &[0x85, 0x41, 0xfd],
        &DESCRIPTOR,
        &[0x81, 0x42, 0xfe],
    ]);
    let (read, uncovered) = values(&bytes);
    assert_eq!(uncovered, None);
    let bytes: &[u8] = &[7, 8, 9];
    assert!(matches!(
        read.as_slice(),
        [Value::Entity(single), Value::FieldOf { entity, .. }]
            if token(single) == (9, 4, Some(0), Some(bytes))
                && token(entity) == (20, 0, Some(0), Some(bytes))
    ));
}

#[test]
fn a_form_without_its_descriptor_or_its_field_is_no_entity() {
    for value in [&[0x07, 0x86][..], &[0x09, 0x86, 0xfe], &[0x06, 0x86]] {
        let bytes = payload(&[&[0x40, 0x85, 0x41], value, &[0xfe]]);
        assert_eq!(values(&bytes).1, Some(2), "{value:02x?}");
    }
}

#[test]
fn a_field_token_selects_an_entry_of_the_catalog() {
    let tag = [0x40, 0x85, 0xfe];
    let wide = [0x32, 0x0d, 0, 0, 0, 0x85, 0xfe];
    for bytes in [&tag[..], &wide] {
        assert_eq!(Fields::new(bytes, Some(13)).count(), 1);
        assert_eq!(Fields::new(bytes, Some(12)).count(), 0);
        assert_eq!(Fields::new(bytes, None).count(), 1);
    }
    assert_eq!(
        Fields::new(&[0x32, 0, 0, 0, 0, 0x85, 0xfe], None).count(),
        0
    );
}

#[test]
fn a_zero_token_before_a_field_opens_no_entity() {
    // The persistent identity, the prefixed entity, and the record of the
    // field value are zero tokens. The next byte of each is a field.
    let bytes = payload(&[
        &[0x40, 0x82, 0x81, 0x86, 0x81],
        &[0x90, 0x82, 0x81, 0x09],
        &DESCRIPTOR,
        &[0x81, 0x91, 0x81],
        &[0x92, 0xfd, 0x81, 0x93, 0xfe],
    ]);
    assert_eq!(null_references(&bytes), [4, 7, 17, 19, 22]);
}

/// Each `81 80 <count:u32le>` group opens a list that reads the groups after
/// it and fails at the end of the payload.
#[test]
fn failed_lists_share_one_allowance() {
    let mut bytes = [0x81, 0x80, 0x00, 0x50, 0, 0].repeat(1 << 14);
    bytes.push(0xfe);
    let limit = u64::try_from(4 * bytes.len()).expect("bounded fixture");
    for entry_count in [Some(0x60), None] {
        let (uncovered, work) = work_charged(|| {
            let mut fields = Fields::new(&bytes, entry_count);
            fields.by_ref().for_each(drop);
            fields.uncovered()
        });
        assert!(uncovered.is_some());
        assert!(work <= limit, "{work} member reads");
    }
}

#[test]
fn each_prefixed_member_is_charged() {
    let mut bytes = vec![0x40, 0x80, 0x00, 0x10, 0, 0, 0x81];
    bytes.extend([0x05, 0x82, 0x82].repeat(0x1000));
    bytes.push(0xfe);
    let (count, work) = work_charged(|| Fields::new(&bytes, None).count());
    assert_eq!((count, work), (1, 0x1000));
}

#[test]
fn a_nonzero_list_opener_applies_only_when_it_closes_the_payload() {
    // Count 5 with opener 2 closes cleanly as a five-item list.
    let mut closing = vec![0x40, 0x86, 0x83];
    for id in 2_u8..7 {
        closing.extend([0x81 + id, 0x81]);
    }
    closing.push(0xfe);
    let (read, uncovered) = values(&closing);
    assert_eq!(uncovered, None);
    let [value] = read.as_slice() else {
        panic!("one field");
    };
    assert_eq!(members(value).len(), 5);

    // An entity whose value happens to exceed the following field token does
    // not turn into a list when the retry still leaves bytes uncovered.
    let mut non_closing = vec![0x40, 0x86, 0x42];
    non_closing.extend([0x82, 0x81].repeat(5));
    non_closing.push(0x00);
    non_closing.push(0xfe);
    let (read, uncovered) = values(&non_closing);
    assert!(uncovered.is_some());
    assert!(matches!(read.first(), Some(Value::Entity(entity)) if entity.identity == 5));

    // A zero-length list does not accept a nonzero opener.
    let (read, uncovered) = values(&[0x40, 0x81, 0x85, 0xfe]);
    assert!(uncovered.is_some());
    assert!(matches!(read.first(), Some(Value::Entity(entity)) if entity.identity == 0));
}
