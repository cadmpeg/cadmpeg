// SPDX-License-Identifier: Apache-2.0
//! The value of a `CLSID_JDim` object (`docs/formats/solidedge.md` §7.1).

use cadmpeg_core::decode::View;

use crate::layout::{
    dimension, dimension_compact, dimension_older_402, dimension_older_423, dimension_older_434,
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
    FORMS.iter().find_map(|form| read(bytes, form))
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
}
