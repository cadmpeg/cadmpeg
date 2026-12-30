// SPDX-License-Identifier: Apache-2.0
//! Complete counted and ABR lane admission.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{AbrLane, CountedLane, ABR_TERMINATOR, COUNTED_PREFIX, COUNTED_TERMINATOR};
use crate::om::compact::{CountedIndexMembers, LocatedCompactIndex, NullableCompactIndex};
use cadmpeg_core::CodecError;

pub(crate) fn abr_lanes(bytes: &[u8]) -> Vec<AbrLane> {
    crate::om::scan::frames(bytes, |start| {
        if bytes[start] != 0x11 {
            return None;
        }
        let mut at = start.checked_add(1_usize)?;
        let mut tokens = [None; 16];
        for slot in &mut tokens {
            let token = NullableCompactIndex::read(bytes, at)?;
            at = at.checked_add(token.raw().len())?;
            *slot = token.atom.map(Into::into);
        }
        let end = at.checked_add(ABR_TERMINATOR.len())?;
        (bytes.get(at..end) == Some(&ABR_TERMINATOR))
            .then(|| (AbrLane::<(), usize>::new(tokens, start), end))
    })
}

pub(crate) fn counted_lanes(bytes: &[u8]) -> Result<Vec<CountedLane>, CodecError> {
    crate::om::scan::try_frames(bytes, |start| {
        let lane = (|| {
            (bytes.get(start) == Some(&0x01)).then_some(())?;
            let declared_count = *bytes.get(start.checked_add(1_usize)?)?;
            (declared_count >= 3).then_some(())?;
            let anchor =
                LocatedCompactIndex::read(bytes, start.checked_add(usize::from(COUNTED_PREFIX))?)?;
            let mut at = anchor.offset.checked_add(anchor.atom.raw().len())?;
            let member_count = usize::from(declared_count).checked_sub(2_usize)?;
            let mut members = Vec::new();
            for _ in 0..member_count {
                let token = LocatedCompactIndex::read(bytes, at)?;
                at = at.checked_add(token.atom.raw().len())?;
                members.push(token.atom.into());
            }
            let end = at.checked_add(COUNTED_TERMINATOR.len())?;
            (bytes.get(at..end) == Some(&COUNTED_TERMINATOR)).then_some(())?;
            let lane = CountedIndexMembers::new(members).ok().and_then(|members| {
                CountedLane::<(), usize>::new(anchor.atom.into(), members, start)
            })?;
            Some((Some(lane), end))
        })();
        Ok(lane)
    })
}
