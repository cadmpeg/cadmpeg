// SPDX-License-Identifier: Apache-2.0
//! The value of a `CLSID_JDim` object (`docs/formats/solidedge.md` §7.1).

use cadmpeg_core::decode::View;

use crate::layout::{dimension, dimension_compact, dimension_early};

/// The offsets of one dimension layout: marker, target, repeated target and
/// value.
struct Form {
    marker: usize,
    marker_value: u32,
    target: usize,
    target_repeat: usize,
    value: usize,
}

/// Dimension layouts in read order.
const FORMS: [Form; 3] = [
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
        marker: dimension_early::MARKER,
        marker_value: dimension_early::MARKER_VALUE,
        target: dimension_early::TARGET,
        target_repeat: dimension_early::TARGET_REPEAT,
        value: dimension_early::VALUE,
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

    #[test]
    fn early_dimension_requires_marker_repeat_and_finite_value() {
        for length in [395, 402] {
            let mut bytes = vec![0; length];
            bytes[112..116].copy_from_slice(&1_u32.to_le_bytes());
            bytes[116..120].copy_from_slice(&83_u32.to_le_bytes());
            bytes[166..170].copy_from_slice(&83_u32.to_le_bytes());
            bytes[170..178].copy_from_slice(&0.125_f64.to_le_bytes());
            assert!((value(&bytes).expect("early dimension") - 0.125).abs() <= f64::EPSILON);
            bytes[166..170].copy_from_slice(&84_u32.to_le_bytes());
            assert!(value(&bytes).is_none());
            bytes[166..170].copy_from_slice(&83_u32.to_le_bytes());
            bytes[170..178].copy_from_slice(&f64::NAN.to_le_bytes());
            assert!(value(&bytes).is_none());
            bytes[170..178].copy_from_slice(&0.125_f64.to_le_bytes());
            bytes[112..116].fill(0);
            assert!(value(&bytes).is_none());
        }
    }
}
