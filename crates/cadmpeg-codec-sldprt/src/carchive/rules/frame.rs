// SPDX-License-Identifier: Apache-2.0
//! The flagged frame that many objects store: a flag byte, twelve
//! little-endian f64 (a rotation and a translation) when it is `1` and three (a
//! translation) when it is `0`, then the scale f64 `1`.

use super::super::reader::{bad, Reader, Res, V};
use super::feature::f64s;

fn value_count(flag: u8) -> Option<usize> {
    match flag {
        0 => Some(3),
        1 => Some(12),
        _ => None,
    }
}

/// The twelve or three numbers of the frame at the read position. `what` names
/// the frame in an error.
pub(crate) fn frame(r: &mut Reader<'_>, what: &str) -> Res<Vec<V>> {
    let at = r.p;
    let Some(count) = value_count(r.u8()?) else {
        return Err(bad(format!("{what} flag at +{at}")));
    };
    let values = f64s(r, count)?;
    if r.f64()? != 1.0 {
        return Err(bad(format!("{what} scale at +{}", r.p - 8)));
    }
    Ok(values)
}

/// Where the frame at `at` ends, behind its scale, or `None` when no frame
/// stands there.
pub(crate) fn frame_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let scale = at + 1 + 8 * value_count(r.byte(at).ok()?)?;
    (r.pf64(scale).ok()? == 1.0).then_some(scale + 8)
}

#[cfg(test)]
mod tests;
