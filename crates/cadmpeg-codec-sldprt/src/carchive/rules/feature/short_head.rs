//! The short head of a feature block after its children, and the bends a flat pattern writes
//! after its counted children.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::super::super::reader::Reader;
use super::tailat;

pub(super) const UI_BEND: &[&str] = &["moUiBend_c"];
/// The zero bytes between u32 `1` and the fixed bytes of a block's short head.
pub(super) const ZEROS: usize = 4;

/// The zero bytes (none or four) before a block's short head at the reader's position: u32 `1`,
/// four zero bytes and the block's `fixed` bytes before its tail record.
pub(super) fn lead(r: &Reader<'_>, fixed: usize) -> Option<usize> {
    for lead in [0_usize, 4] {
        let at = r.p.checked_add(lead)?;
        let zeros_at = at.checked_add(4)?;
        let tail_at = zeros_at.checked_add(ZEROS)?.checked_add(fixed)?;
        if r.zeros(r.p, lead)
            && r.eq(at, &[1, 0, 0, 0])
            && r.zeros(zeros_at, ZEROS)
            && tailat(r, tail_at).is_some()
        {
            return Some(lead);
        }
    }
    None
}
