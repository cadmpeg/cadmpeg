// SPDX-License-Identifier: Apache-2.0
//! Shared byte-scanning helpers for framed and prefixed NX OM records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::find_from;

/// Scans `bytes` for frames starting at each offset.
///
/// When `frame(start)` returns `Ok(Some((value, end)))`, any value is pushed
/// and scanning resumes at `end` (at least `start + 1`). When it returns
/// `Ok(None)`, scanning advances by one byte.
pub(super) fn try_frames<T, E>(
    bytes: &[u8],
    mut frame: impl FnMut(usize) -> Result<Option<(Option<T>, usize)>, E>,
) -> Result<Vec<T>, E> {
    let mut out = Vec::new();
    let mut start = 0_usize;
    while start < bytes.len() {
        let Some(next_start) = start.checked_add(1_usize) else {
            break;
        };
        match frame(start)? {
            Some((value, end)) => {
                out.extend(value);
                start = end.max(next_start);
            }
            None => start = next_start,
        }
    }
    Ok(out)
}

/// Infallible variant of [`try_frames`].
pub(super) fn frames<T>(
    bytes: &[u8],
    mut frame: impl FnMut(usize) -> Option<(Option<T>, usize)>,
) -> Vec<T> {
    try_frames(bytes, |start| {
        Ok::<_, std::convert::Infallible>(frame(start))
    })
    .unwrap_or_else(|never| match never {})
}

/// Yields every offset (including overlapping ones) where `prefix` occurs in
/// `bytes`.
pub(crate) fn prefix_matches<'a>(
    bytes: &'a [u8],
    prefix: &'a [u8],
) -> impl Iterator<Item = usize> + 'a {
    let mut from = Some(0_usize);
    std::iter::from_fn(move || {
        let at = find_from(bytes, prefix, from?)?;
        from = at.checked_add(1_usize);
        Some(at)
    })
}
