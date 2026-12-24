// SPDX-License-Identifier: Apache-2.0
//! The value of a `CLSID_JDim` object (`docs/formats/solidedge.md` §7.1).

use cadmpeg_core::decode::View;

use crate::layout::{
    dimension, dimension_compact, dimension_legacy_289, dimension_legacy_325, dimension_older_358,
    dimension_older_402, dimension_older_410, dimension_older_423, dimension_older_434,
    dimension_older_450,
};

/// The offsets of one dimension layout: marker, target, repeated target and
/// value.
struct Form {
    marker: usize,
    marker_value: u32,
    target: usize,
    target_repeat: usize,
    value: usize,
}

/// The layouts, in the order they are tried: `p` = 148, 144, 128, 124, 116.
const FORMS: [Form; 5] = [
    Form {
        marker: dimension::MARKER,
        marker_value: dimension::MARKER_VALUE,
        target: dimension::TARGET,
        target_repeat: dimension::TARGET_REPEAT,
        value: dimension::VALUE,
    },
    Form {
        marker: dimension_compact::MARKER,
        marker_value: dimension_compact::MARKER_VALUE,
        target: dimension_compact::TARGET,
        target_repeat: dimension_compact::TARGET_REPEAT,
        value: dimension_compact::VALUE,
    },
    Form {
        marker: dimension_older_434::MARKER,
        marker_value: dimension_older_434::MARKER_VALUE,
        target: dimension_older_434::TARGET,
        target_repeat: dimension_older_434::TARGET_REPEAT,
        value: dimension_older_434::VALUE,
    },
    Form {
        marker: dimension_older_423::MARKER,
        marker_value: dimension_older_423::MARKER_VALUE,
        target: dimension_older_423::TARGET,
        target_repeat: dimension_older_423::TARGET_REPEAT,
        value: dimension_older_423::VALUE,
    },
    Form {
        marker: dimension_older_402::MARKER,
        marker_value: dimension_older_402::MARKER_VALUE,
        target: dimension_older_402::TARGET,
        target_repeat: dimension_older_402::TARGET_REPEAT,
        value: dimension_older_402::VALUE,
    },
];

fn read(bytes: &[u8], form: &Form) -> Option<f64> {
    if View::u32_le_at(bytes, form.marker)? != form.marker_value {
        return None;
    }
    let target = View::u32_le_at(bytes, form.target)?;
    if target == 0 || View::u32_le_at(bytes, form.target_repeat)? != target {
        return None;
    }
    View::f64_le_at(bytes, form.value).filter(|value| value.is_finite())
}

/// The value of a dimension object's bytes, or `None` where no layout holds.
pub(crate) fn value(bytes: &[u8]) -> Option<f64> {
    FORMS.iter().find_map(|form| read(bytes, form)).or_else(|| {
        let form = match bytes.len() {
            450 => Form {
                marker: dimension_older_450::MARKER,
                marker_value: dimension_older_450::MARKER_VALUE,
                target: dimension_older_450::TARGET,
                target_repeat: dimension_older_450::TARGET_REPEAT,
                value: dimension_older_450::VALUE,
            },
            410 => Form {
                marker: dimension_older_410::MARKER,
                marker_value: dimension_older_410::MARKER_VALUE,
                target: dimension_older_410::TARGET,
                target_repeat: dimension_older_410::TARGET_REPEAT,
                value: dimension_older_410::VALUE,
            },
            358 => Form {
                marker: dimension_older_358::MARKER,
                marker_value: dimension_older_358::MARKER_VALUE,
                target: dimension_older_358::TARGET,
                target_repeat: dimension_older_358::TARGET_REPEAT,
                value: dimension_older_358::VALUE,
            },
            325 | 332 => Form {
                marker: dimension_legacy_325::MARKER,
                marker_value: dimension_legacy_325::MARKER_VALUE,
                target: dimension_legacy_325::TARGET,
                target_repeat: dimension_legacy_325::TARGET_REPEAT,
                value: dimension_legacy_325::VALUE,
            },
            289 | 296 => Form {
                marker: dimension_legacy_289::MARKER,
                marker_value: dimension_legacy_289::MARKER_VALUE,
                target: dimension_legacy_289::TARGET,
                target_repeat: dimension_legacy_289::TARGET_REPEAT,
                value: dimension_legacy_289::VALUE,
            },
            _ => return None,
        };
        read(bytes, &form)
    })
}

#[cfg(test)]
mod tests {
    use super::value;

    /// A `size`-byte dimension object with the target at `p` (§7.1).
    fn object(size: usize, p: usize, repeat: u32, stored: f64) -> Vec<u8> {
        let mut bytes = vec![0; size];
        bytes[p - 4..p].copy_from_slice(&1_u32.to_le_bytes());
        bytes[p..p + 4].copy_from_slice(&0x2a_u32.to_le_bytes());
        bytes[p + 50..p + 54].copy_from_slice(&repeat.to_le_bytes());
        bytes[p + 54..p + 62].copy_from_slice(&stored.to_le_bytes());
        bytes
    }

    const LAYOUTS: [(usize, usize); 7] = [
        (466, 148),
        (459, 148),
        (455, 144),
        (434, 128),
        (423, 124),
        (402, 116),
        (395, 116),
    ];

    #[test]
    fn every_layout_holds_the_value_after_the_repeated_target() {
        for (size, p) in LAYOUTS {
            assert_eq!(value(&object(size, p, 0x2a, 0.0125)), Some(0.0125));
        }
    }

    #[test]
    fn a_target_that_does_not_repeat_holds_no_value() {
        for (size, p) in LAYOUTS {
            assert_eq!(value(&object(size, p, 0x2b, 0.0125)), None);
        }
    }
    fn assert_legacy_form(size: usize, target: usize, repeat: usize) {
        let mut bytes = vec![0; size];
        bytes[target - 4..target].copy_from_slice(&1_u32.to_le_bytes());
        bytes[target..target + 4].copy_from_slice(&42_u32.to_le_bytes());
        bytes[repeat..repeat + 4].copy_from_slice(&42_u32.to_le_bytes());
        bytes[repeat + 4..repeat + 12].copy_from_slice(&0.0125_f64.to_le_bytes());
        assert_eq!(value(&bytes), Some(0.0125));
        for length in [size - 1, size + 1] {
            let mut changed = bytes.clone();
            changed.resize(length, 0);
            assert_eq!(value(&changed), None);
        }
        for stored in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut changed = bytes.clone();
            changed[repeat + 4..repeat + 12].copy_from_slice(&stored.to_le_bytes());
            assert_eq!(value(&changed), None);
        }
        let mut changed = bytes.clone();
        changed[target..target + 4].fill(0);
        changed[repeat..repeat + 4].fill(0);
        assert_eq!(value(&changed), None);
        bytes[repeat..repeat + 4].copy_from_slice(&43_u32.to_le_bytes());
        assert_eq!(value(&bytes), None);
        bytes[repeat..repeat + 4].copy_from_slice(&42_u32.to_le_bytes());
        bytes[target - 4..target].fill(0);
        assert_eq!(value(&bytes), None);
    }

    #[test]
    fn longer_legacy_dimensions_hold_the_value_at_the_shorter_form_offsets() {
        assert_legacy_form(332, 96, 138);
        assert_legacy_form(296, 92, 126);
    }

    #[test]
    fn legacy_325_dimension_requires_its_length_marker_targets_and_finite_value() {
        assert_legacy_form(325, 96, 138);
    }

    #[test]
    fn legacy_289_dimension_requires_its_length_marker_targets_and_finite_value() {
        assert_legacy_form(289, 92, 126);
    }

    #[test]
    fn older_fixed_length_dimensions_require_length_marker_targets_and_finite_value() {
        for (size, p) in [(450, 140), (410, 120), (358, 108)] {
            let bytes = object(size, p, 0x2a, 0.0125);
            assert_eq!(value(&bytes), Some(0.0125));
            for length in [size - 1, size + 1] {
                let mut changed = bytes.clone();
                changed.resize(length, 0);
                assert_eq!(value(&changed), None);
            }
            for stored in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
                let mut changed = bytes.clone();
                changed[p + 54..p + 62].copy_from_slice(&stored.to_le_bytes());
                assert_eq!(value(&changed), None);
            }
            let mut changed = bytes.clone();
            changed[p..p + 4].fill(0);
            changed[p + 50..p + 54].fill(0);
            assert_eq!(value(&changed), None);
            assert_eq!(value(&object(size, p, 0x2b, 0.0125)), None);
            let mut changed = bytes;
            changed[p - 4..p].fill(0);
            assert_eq!(value(&changed), None);
        }
    }
}
