// SPDX-License-Identifier: Apache-2.0

use super::value;

/// The object lengths of §7.1 with the offset of the target and the distance
/// to its repeat.
const LAYOUTS: [(usize, usize, usize); 17] = [
    (466, 148, 50),
    (459, 148, 50),
    (455, 144, 50),
    (450, 140, 50),
    (434, 128, 50),
    (423, 124, 50),
    (410, 120, 50),
    (402, 116, 50),
    (395, 116, 50),
    (358, 108, 50),
    (348, 104, 50),
    (341, 104, 50),
    (263, 104, 50),
    (325, 96, 42),
    (317, 96, 34),
    (296, 92, 34),
    (289, 92, 34),
];

fn object(len: usize, target: usize, repeat: usize, stored: f64) -> Vec<u8> {
    let mut bytes = vec![0; len];
    bytes[target - 4..target].copy_from_slice(&1_u32.to_le_bytes());
    bytes[target..target + 4].copy_from_slice(&77_u32.to_le_bytes());
    bytes[target + 4..target + 8].copy_from_slice(&28_u32.to_le_bytes());
    let again = target + repeat;
    bytes[again..again + 4].copy_from_slice(&77_u32.to_le_bytes());
    bytes[again + 4..again + 12].copy_from_slice(&stored.to_le_bytes());
    bytes
}

#[test]
fn each_dimension_layout_states_its_value() {
    for (len, target, repeat) in LAYOUTS {
        assert_eq!(
            value(&object(len, target, repeat, 0.0125)),
            Some(0.0125),
            "{len}"
        );
    }
}

#[test]
fn a_dimension_without_a_repeated_target_states_no_value() {
    for (len, target, repeat) in LAYOUTS {
        let whole = object(len, target, repeat, 0.0125);
        let mut other = whole.clone();
        other[target + repeat] = 78;
        assert_eq!(value(&other), None, "{len}");
        let mut unnamed = whole;
        unnamed[target] = 0;
        unnamed[target + repeat] = 0;
        assert_eq!(value(&unnamed), None, "{len}");
    }
}

#[test]
fn a_317_byte_dimension_can_use_the_offsets_of_the_402_byte_layout() {
    assert_eq!(value(&object(317, 116, 50, 0.25)), Some(0.25));
}

#[test]
fn a_short_layout_is_read_at_its_own_lengths_only() {
    assert_eq!(value(&object(349, 104, 50, 0.0125)), None);
    assert_eq!(value(&object(318, 96, 34, 0.0125)), None);
}
