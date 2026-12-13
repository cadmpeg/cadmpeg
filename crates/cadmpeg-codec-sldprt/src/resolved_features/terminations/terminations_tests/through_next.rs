//! The complete traversal record of a legacy through-next extrusion.

use super::*;

#[test]
fn legacy_through_next_requires_the_complete_traversal_record() {
    let mut payload = vec![0; 104];
    payload[..2].copy_from_slice(&[3, 0]);
    payload[4] = 1;
    payload[18] = 2;
    payload[30..34].copy_from_slice(&[1, 0, 0, 1]);
    payload[92] = 1;
    assert!(compact_extrusion_through_next_at(&payload, 0));
    assert!(!compact_extrusion_through_next_at(&payload[..103], 0));
    for index in [2, 4, 8, 12, 16, 18, 26, 30, 34, 90, 94, 103] {
        let original = payload[index];
        payload[index] = original.wrapping_add(4);
        assert!(
            !compact_extrusion_through_next_at(&payload, 0),
            "byte {index}"
        );
        payload[index] = original;
    }
    payload[18] = 0;
    assert!(!compact_extrusion_blind_at(&payload, 0));
    payload[18] = 1;
    assert!(!compact_extrusion_through_all_at(&payload, 0));
}
