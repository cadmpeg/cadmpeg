//! Construction marks on extended-prefix profile curves.

use crate::layout::current_extended_zero_tail_92_profile_curve as wide;
use crate::resolved_features::LEGACY_EXTENDED_SKETCH_MARKER;

use super::super::{
    current_extended_zero_tail_92_profile_curve, marker_is_selected_construction_line,
};

/// Value 2 on the zero-tail 92-byte profile curve is a profile arc or line.
/// Relation bytes follow the body, and no sketch marker begins at +92.
#[test]
fn a_zero_tail_profile_curve_is_not_a_selected_construction_line() {
    let mut payload = vec![0u8; wide::LEN + 16];
    payload[..LEGACY_EXTENDED_SKETCH_MARKER.len()].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    payload[wide::HEADER..wide::NATIVE_KIND].copy_from_slice(&wide::HEADER_VALUE);
    payload[wide::NATIVE_KIND..wide::NATIVE_KIND + 4].copy_from_slice(&2u32.to_le_bytes());
    payload[wide::PROFILE_LOCUS..wide::PROFILE_LOCUS + 4]
        .copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[wide::ROLE..wide::ROLE + 2].copy_from_slice(&1u16.to_le_bytes());
    payload[wide::STATE..wide::STATE + 2].copy_from_slice(&1u16.to_le_bytes());
    payload[wide::SELECTOR..wide::SELECTOR + 8]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[wide::STATE_SCALAR..wide::STATE_SCALAR + 8]
        .copy_from_slice(&wide::STATE_SCALAR_VALUE.to_le_bytes());
    payload[wide::ENDPOINT_FIRST..wide::ENDPOINT_FIRST + 2].copy_from_slice(&1u16.to_le_bytes());
    payload[wide::ENDPOINT_SECOND..wide::ENDPOINT_SECOND + 2].copy_from_slice(&2u16.to_le_bytes());
    payload[wide::ENDPOINT_SECOND + 2..wide::ENDPOINT_SECOND + 6]
        .copy_from_slice(&1u32.to_le_bytes());
    payload[wide::ENDPOINT_SECOND + 6..wide::ZERO_TAIL].copy_from_slice(&(-1.0f64).to_le_bytes());
    payload[wide::LEN..].fill(0x11);

    assert!(current_extended_zero_tail_92_profile_curve(&payload, 0));
    assert!(!marker_is_selected_construction_line(&payload, 0));
}
