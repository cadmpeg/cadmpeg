use super::*;
use crate::test_support::mesh_feature::reference;

fn scope(long: bool) -> Vec<u8> {
    let mut bytes = vec![0; 25];
    bytes[20] = 1;
    bytes[21..25].copy_from_slice(&42u32.to_le_bytes());
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&reference(12));
    bytes.extend_from_slice(&reference(11));
    bytes.extend_from_slice(&[255, 255, 255, 255, 0, 0]);
    if long {
        bytes.extend_from_slice(&9u32.to_le_bytes());
    }
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&reference(14));
    bytes.extend_from_slice(&reference(13));
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&36u32.to_le_bytes());
    for word in "00000000-0000-0000-0000-000000000000".encode_utf16() {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes
}

fn read(bytes: &[u8]) -> Result<MeshConversionScope, MeshOperationFraming> {
    crate::test_support::with_decode_context(|ctx| read_scope(ctx, bytes)).unwrap()
}

#[test]
fn conversion_lists_keep_input_and_output_order_in_both_envelopes() {
    for long in [false, true] {
        let parsed = read(&scope(long)).unwrap();
        assert_eq!(parsed.prefix_word, Some(42));
        assert_eq!(parsed.control, Some(3));
        assert_eq!(parsed.input_count, Some(2));
        assert_eq!(parsed.input_wrappers, [12, 11]);
        assert_eq!(parsed.output_wrappers, [14, 13]);
        assert_eq!(parsed.tail_control, long.then_some(9));
        assert_eq!(parsed.tail_error, None);
        assert!(parsed.deviations.is_empty());
    }
}

#[test]
fn conversion_input_count_is_physically_bounded_before_allocation() {
    let mut bytes = scope(false);
    bytes[29..33].copy_from_slice(&4_294_967_295u32.to_le_bytes());
    let parsed = read(&bytes).unwrap();
    assert_eq!(parsed.control, Some(3));
    assert_eq!(parsed.input_count, Some(4_294_967_295));
    assert!(parsed.input_wrappers.is_empty());
    assert_eq!(
        parsed.tail_error,
        Some(MeshOperationFraming("conversion input count"))
    );
}

#[test]
fn conversion_reserved_values_are_retained_as_deviations() {
    let mut bytes = scope(false);
    bytes[55..59].copy_from_slice(&7u32.to_le_bytes());
    bytes[59] = 6;
    let parsed = read(&bytes).unwrap();
    assert_eq!(
        parsed.deviations,
        [("conversion-tail-word", 7), ("conversion-tail-byte:0", 6)]
    );
    assert_eq!(parsed.output_wrappers, [14, 13]);
}
