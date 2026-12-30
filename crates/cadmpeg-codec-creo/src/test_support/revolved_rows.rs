// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{PI, TAU};

pub(crate) const FRAME: [f64; 12] = [0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 4.0, -2.0, 3.0];

pub(crate) fn scalars(values: impl IntoIterator<Item = f64>) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in values {
        match value {
            0.0 => bytes.push(0x18),
            1.0 => bytes.push(0x0f),
            -1.0 => bytes.push(0x10),
            _ => {
                bytes.push(0xed);
                bytes.extend_from_slice(&value.to_be_bytes());
            }
        }
    }
    bytes
}

pub(crate) fn body(envelope: [f64; 10], frame: [f64; 12], suffix: &[f64]) -> Vec<u8> {
    let mut bytes = scalars(envelope);
    bytes.extend_from_slice(&[0xf7, 28, 0xe3]);
    bytes.extend(scalars(frame));
    bytes.extend(scalars(suffix.iter().copied()));
    bytes.push(0xe3);
    bytes
}

pub(crate) fn cone_envelope(negative: bool) -> [f64; 10] {
    let radius = 2.0 * 0.5_f64.tan();
    let (v0, v1, y0, y1) = if negative {
        (-2.0, 0.0, -4.0, -2.0)
    } else {
        (0.0, 2.0, -2.0, 0.0)
    };
    [
        0.0,
        v0,
        TAU,
        v1,
        4.0 - radius,
        y0,
        3.0 - radius,
        4.0 + radius,
        y1,
        3.0 + radius,
    ]
}

pub(crate) fn torus_envelope(major: f64) -> [f64; 10] {
    let extent = major + 0.5;
    [
        0.0,
        -PI,
        TAU,
        PI,
        4.0 - extent,
        -2.5,
        3.0 - extent,
        4.0 + extent,
        -1.5,
        3.0 + extent,
    ]
}
