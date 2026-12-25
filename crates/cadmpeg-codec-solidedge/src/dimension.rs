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
