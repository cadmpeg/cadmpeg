//! The short head of a feature block after its children, and the bends a flat pattern writes
//! after its counted children.

use super::super::super::reader::{Reader, Res};
use super::tailat;

/// The flat pattern bend class (`moUiBend_c`).
pub(super) const UI_BEND: &[&str] = &["moUiBend_c"];
/// The zero bytes between u32 `1` and the fixed bytes of a block's short head.
pub(super) const ZEROS: usize = 4;

/// The zero bytes (none or four) before a block's short head at the reader's position: u32 `1`,
/// four zero bytes and the block's `fixed` bytes before its tail record.
pub(super) fn lead(r: &Reader<'_>, fixed: usize) -> Res<Option<usize>> {
    for lead in [0, 4] {
        let at = r.p + lead;
        if r.zeros(r.p, lead)
            && r.eq(at, &[1, 0, 0, 0])
            && r.zeros(at + 4, ZEROS)
            && tailat(r, at + 4 + ZEROS + fixed)?.is_some()
        {
            return Ok(Some(lead));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
