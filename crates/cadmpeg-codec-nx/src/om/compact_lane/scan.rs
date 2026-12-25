// SPDX-License-Identifier: Apache-2.0
//! Complete counted and ABR lane admission.

use super::{AbrLane, CountedLane, ABR_TERMINATOR, COUNTED_PREFIX, COUNTED_TERMINATOR};
use crate::om::compact::{CountedIndexMembers, LocatedCompactIndex, NullableCompactIndex};
use cadmpeg_core::CodecError;

/// Decode fixed-width `ABR` block-reference lanes from contiguous column storage.
pub(crate) fn abr_lanes(bytes: &[u8]) -> Vec<AbrLane> {
    let mut lanes = Vec::new();
    let mut start = 0;
    while start < bytes.len() {
        if bytes[start] != 0x11 {
            start += 1;
            continue;
        }
        let mut at = start + 1;
        let tokens = (|| {
            let mut slots = [None; 16];
            for slot in &mut slots {
                let token = NullableCompactIndex::read(bytes, at)?;
                at += token.raw().len();
                *slot = token.atom.map(Into::into);
            }
            Some(slots)
        })();
        let Some(tokens) = tokens else {
            start += 1;
            continue;
        };
        let Some(end) = at.checked_add(ABR_TERMINATOR.len()) else {
            start += 1;
            continue;
        };
        if bytes.get(at..end) == Some(&ABR_TERMINATOR) {
            if let Some(lane) = AbrLane::<(), usize>::new(tokens, start) {
                lanes.push(lane);
            }
            start = end;
        } else {
            start += 1;
        }
    }
    lanes
}

/// Decode complete counted compact-index lanes from one bounded store block.
///
/// A lane is `01, count:u8, anchor, member[count-2], 01 11`, with
/// `count >= 3`. Compact indices use the ordinary direct/extended encoding;
/// null indices reject the candidate atomically.
pub(crate) fn counted_lanes(bytes: &[u8]) -> Result<Vec<CountedLane>, CodecError> {
    let decode = |start: usize| -> Result<Option<(CountedLane, usize)>, CodecError> {
        let Some((anchor, members_start, member_count, end)) = (|| {
            (bytes.get(start) == Some(&0x01)).then_some(())?;
            let declared_count = *bytes.get(start + 1)?;
            (declared_count >= 3).then_some(())?;
            let anchor = LocatedCompactIndex::read(bytes, start + usize::from(COUNTED_PREFIX))?;
            let members_start = anchor.offset + anchor.atom.raw().len();
            let mut at = members_start;
            for _ in 0..usize::from(declared_count) - 2 {
                at += LocatedCompactIndex::read(bytes, at)?.atom.raw().len();
            }
            let end = at.checked_add(COUNTED_TERMINATOR.len())?;
            (bytes.get(at..end) == Some(&COUNTED_TERMINATOR)).then_some(())?;
            Some((anchor, members_start, usize::from(declared_count) - 2, end))
        })() else {
            return Ok(None);
        };
        let mut members = Vec::new();
        let mut at = members_start;
        for _ in 0..member_count {
            let Some(token) = LocatedCompactIndex::read(bytes, at) else {
                return Ok(None);
            };
            at += token.atom.raw().len();
            members.push(token.atom.into());
        }
        Ok(CountedIndexMembers::new(members)
            .ok()
            .and_then(|members| CountedLane::<(), usize>::new(anchor.atom.into(), members, start))
            .map(|lane| (lane, end)))
    };
    let mut lanes = Vec::new();
    let mut start = 0;
    while start + 4 <= bytes.len() {
        if let Some((lane, end)) = decode(start)? {
            lanes.push(lane);
            start = end;
        } else {
            start += 1;
        }
    }
    Ok(lanes)
}
