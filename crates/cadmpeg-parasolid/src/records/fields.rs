// SPDX-License-Identifier: Apache-2.0
//! Field encodings shared by partition and Deltas node instances.

/// The null real sentinel of the Parasolid format.
pub const NULL_REAL: f64 = -31_415_800_000_000.0;

/// The big-endian bytes of the null real sentinel.
pub const NULL_REAL_BYTES: [u8; 8] = NULL_REAL.to_be_bytes();

/// Whether `value` has the exact bit pattern of [`NULL_REAL`].
#[must_use]
pub const fn is_null_real(value: f64) -> bool {
    value.to_bits() == NULL_REAL.to_bits()
}

#[cfg(test)]
mod tests {
    use super::{is_null_real, NULL_REAL, NULL_REAL_BYTES};

    #[test]
    fn null_real_matches_big_endian_wire_bytes() {
        assert_eq!(
            NULL_REAL_BYTES,
            [0xc2, 0xbc, 0x92, 0x8f, 0x99, 0x6e, 0x00, 0x00]
        );
        assert!(is_null_real(NULL_REAL));
        assert!(!is_null_real(0.0));
        assert!(!is_null_real(-NULL_REAL));
    }
}
