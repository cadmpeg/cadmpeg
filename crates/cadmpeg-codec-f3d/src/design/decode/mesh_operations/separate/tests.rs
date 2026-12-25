use super::*;

fn reference(target: u64) -> Vec<u8> {
    let mut bytes = vec![1];
    bytes.extend_from_slice(&target.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

/// The bytes before the source group reference, with a nonzero last word.
const SETTINGS: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0];

fn scope() -> Vec<u8> {
    let mut bytes = vec![0; 21];
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend(reference(41));
    bytes.extend(reference(42));
    bytes.extend_from_slice(&SETTINGS);
    bytes.extend(reference(57));
    bytes.push(0);
    crate::test_support::lp_utf16(&mut bytes, "12345678-1357-2468-9876-123456789abc");
    bytes.extend_from_slice(&[0; 3]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend(reference(57));
    bytes.extend(reference(96));
    bytes
}

fn read(bytes: &[u8]) -> SeparateScope<'_> {
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(&[], &[]);
    let meta = crate::metastream::parse(&metadata, "synthetic metadata").unwrap();
    let records = crate::design::decode::mesh_operations::tests::index_records(
        bytes,
        std::sync::Arc::new(meta),
    );
    crate::test_support::with_decode_context(|ctx| {
        read_scope(ctx, &records, View::over_retained(bytes))
    })
    .unwrap()
}

#[test]
fn separate_null_typed_zero_nonlocal_and_duplicate_slots_keep_positions() {
    let mut bytes = scope();
    bytes.splice(25..36, [0]);
    let parsed = read(&bytes);
    assert_eq!(parsed.outputs.slots[0].value, SlotValue::Null);
    assert_eq!(parsed.outputs.slots[1].target(), Some(42));
    assert_eq!(parsed.settings, SETTINGS);
    let mut bytes = scope();
    bytes[37..45].copy_from_slice(&41u64.to_le_bytes());
    assert_eq!(read(&bytes).outputs.slots[1].target(), Some(41));
    bytes[26..34].fill(0);
    assert!(matches!(
        read(&bytes).outputs.slots[0].value,
        SlotValue::Invalid(_)
    ));
    assert_eq!(read(&bytes).settings, SETTINGS);
    let mut bytes = scope();
    let mut typed = reference(41);
    let mut guid = Vec::new();
    crate::test_support::lp_ascii(&mut guid, "abcdefab-cdef-abcd-efab-cdefabcdefab");
    typed.splice(9..9, guid);
    bytes.splice(25..36, typed);
    for length in 26..76 {
        assert!(
            matches!(
                read(&bytes[..length]).outputs.slots[0].value,
                SlotValue::Unread(_)
            ),
            "typed prefix length {length}"
        );
    }
    assert!(matches!(
        read(&bytes).outputs.slots[0].value,
        SlotValue::Present {
            inline_type: Some("abcdefab-cdef-abcd-efab-cdefabcdefab"),
            ..
        }
    ));
    assert_eq!(read(&bytes).settings, SETTINGS);
    let mut invalid_guid = bytes.clone();
    invalid_guid[38] = b'Z';
    assert!(matches!(
        read(&invalid_guid).outputs.slots[0].value,
        SlotValue::Invalid(_)
    ));
    let mut invalid_marker = bytes;
    invalid_marker[74] = 9;
    assert!(matches!(
        read(&invalid_marker).outputs.slots[0].value,
        SlotValue::Invalid(_)
    ));
    let mut bytes = scope();
    let mut cross = reference(41);
    cross.pop();
    cross.push(1);
    cross.extend_from_slice(&9u32.to_le_bytes());
    bytes.splice(25..36, cross);
    assert!(matches!(
        read(&bytes).outputs.slots[0].value,
        SlotValue::Invalid(_)
    ));
    assert_eq!(read(&bytes).outputs.slots[1].target(), Some(42));
}

#[test]
fn separate_temporary_slots_do_not_consume_retained_budget() {
    let bytes = scope();
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(&[], &[]);
    let meta = crate::metastream::parse(&metadata, "synthetic metadata").unwrap();
    let records = crate::design::decode::mesh_operations::tests::index_records(
        &bytes,
        std::sync::Arc::new(meta),
    );
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    let result = crate::test_support::with_decode_policy(&policy, |ctx| {
        read_scope(ctx, &records, View::over_retained(&bytes))
    });
    assert!(result.is_ok());
}

#[test]
fn separate_malformed_first_slot_keeps_partial_result_without_retained_slot_charge() {
    let mut bytes = vec![0; 21];
    bytes.extend_from_slice(&10_000u32.to_le_bytes());
    bytes.extend_from_slice(&[2; 10_000]);
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(&[], &[]);
    let meta = crate::metastream::parse(&metadata, "synthetic metadata").unwrap();
    let records = crate::design::decode::mesh_operations::tests::index_records(
        &bytes,
        std::sync::Arc::new(meta),
    );
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    policy.limits.max_entities = 1;
    let parsed = crate::test_support::with_decode_policy(&policy, |ctx| {
        read_scope(ctx, &records, View::over_retained(&bytes))
    })
    .unwrap();
    assert_eq!(parsed.outputs.declared, Some(10_000));
    assert_eq!(parsed.outputs.slots.len(), 1);
    assert!(matches!(
        parsed.outputs.slots[0].value,
        SlotValue::Invalid(_)
    ));
    assert_eq!(parsed.outputs.slots[0].raw, &bytes[25..]);
    assert_eq!(parsed.outputs.unread, Some((0, 25, 10_000)));
}

#[test]
fn separate_actual_slots_obey_entity_budget() {
    let mut bytes = vec![0; 21];
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0, 0]);
    let metadata = crate::test_support::streams_fixture::design_metastream_with_records(&[], &[]);
    let meta = crate::metastream::parse(&metadata, "synthetic metadata").unwrap();
    let records = crate::design::decode::mesh_operations::tests::index_records(
        &bytes,
        std::sync::Arc::new(meta),
    );
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = 1;
    let result = crate::test_support::with_decode_policy(&policy, |ctx| {
        read_scope(ctx, &records, View::over_retained(&bytes))
    });
    assert!(matches!(result, Err(CodecError::ResourceLimit(_))));
}
