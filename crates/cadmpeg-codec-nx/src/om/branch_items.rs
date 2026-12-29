// SPDX-License-Identifier: Apache-2.0
//! Explicit entries of a byte-counted branch lane with one implicit slot.

use serde::{Deserialize, Deserializer, Serialize};

use super::compact::CountedIndexMembers;
use super::reference_index::PayloadIndexToken;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BranchItems<T>(CountedIndexMembers<T, 1>);

impl<T: Serialize> Serialize for BranchItems<T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.as_slice().serialize(serializer)
    }
}

pub(crate) fn byte_len_sum<T>(items: &[T], width: fn(&T) -> usize) -> u64 {
    items
        .iter()
        .map(|item| cadmpeg_core::decode::u64_from_index(width(item)))
        .sum()
}

impl<T> BranchItems<T> {
    pub(crate) fn new(items: Vec<T>) -> Result<Self, &'static str> {
        CountedIndexMembers::new(items)
            .map(Self)
            .map_err(|_| "branch items must contain 1 through 254 entries")
    }

    pub(crate) fn declared_count(&self) -> u8 {
        self.0.declared_count()
    }

    pub(crate) fn len(&self) -> usize {
        self.0.as_slice().len()
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        self.0.as_slice()
    }

    pub(crate) fn into_vec(self) -> Vec<T> {
        self.0.into_iter().collect()
    }

    pub(crate) fn map_indexed<U>(self, mut f: impl FnMut(usize, T) -> U) -> BranchItems<U> {
        let mut i = 0;
        BranchItems(self.0.map(|item| {
            let out = f(i, item);
            i += 1;
            out
        }))
    }

    pub(crate) fn byte_len_sum(&self, width: fn(&T) -> usize) -> u64 {
        byte_len_sum(self.0.as_slice(), width)
    }
}

impl BranchItems<(PayloadIndexToken, ())> {
    pub(crate) fn resolve_tokens<B>(
        self,
        mut target: impl FnMut(PayloadIndexToken) -> B,
    ) -> BranchItems<(PayloadIndexToken, B)> {
        BranchItems(self.0.map(|(token, ())| (token, target(token))))
    }
}

impl BranchItems<PayloadIndexToken> {
    pub(crate) fn read(payload: &[u8], at: usize) -> Option<(Self, usize)> {
        let (&count, rest) = payload.get(at..)?.strip_prefix(&[0x01])?.split_first()?;
        let mut unread = rest;
        let mut items = Vec::new();
        for _ in 1..count {
            let token = PayloadIndexToken::read(unread)?;
            unread = unread.get(token.raw().len()..)?;
            items.push(token);
        }
        Some((Self::new(items).ok()?, payload.len() - unread.len()))
    }
}

pub(crate) fn read_terminal(payload: &[u8], at: usize) -> Option<(PayloadIndexToken, usize)> {
    let unread = payload.get(at..)?.strip_prefix(&[0xff, 0x01, 0x02])?;
    let terminal = PayloadIndexToken::read(unread)?;
    let unread = unread.get(terminal.raw().len()..)?.strip_prefix(&[0x00])?;
    Some((terminal, payload.len() - unread.len()))
}

pub(crate) fn read_state_lane(payload: &[u8], at: usize) -> Option<(Option<u8>, &[u8], usize)> {
    let (witnessed, start) = match payload.get(at) {
        Some(&0x01) => (
            Some(payload.get(at + 1).copied().filter(|&c| c >= 2)?),
            at + 2,
        ),
        Some(_) => (None, at),
        None => return None,
    };
    let end = start.checked_add(witnessed.map_or(5, |count| usize::from(count) + 3))?;
    Some((witnessed, payload.get(start..end)?, end))
}

pub(crate) struct BranchFrame<L> {
    pub(crate) mode: u8,
    pub(crate) members: BranchItems<PayloadIndexToken>,
    pub(crate) lane: L,
    pub(crate) terminal: PayloadIndexToken,
    pub(crate) end: usize,
}

pub(crate) fn read_branch_frame<'a, L>(
    payload: &'a [u8],
    at: usize,
    read_lane: impl FnOnce(&'a [u8], usize, u8) -> Option<(L, usize)>,
) -> Option<BranchFrame<L>> {
    let mode = *payload.get(at)?;
    let (members, cursor) = BranchItems::read(payload, at + 1)?;
    let (lane, cursor) = read_lane(payload, cursor, members.declared_count())?;
    let (terminal, end) = read_terminal(payload, cursor)?;
    Some(BranchFrame {
        mode,
        members,
        lane,
        terminal,
        end,
    })
}

impl<T> AsRef<[T]> for BranchItems<T> {
    fn as_ref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> TryFrom<Vec<T>> for BranchItems<T> {
    type Error = &'static str;
    fn try_from(items: Vec<T>) -> Result<Self, Self::Error> {
        Self::new(items)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for BranchItems<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(Vec::deserialize(deserializer)?).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::BranchItems;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn branch_count_includes_one_implicit_slot_and_fits_a_byte() {
        for len in [1, 254] {
            let items = BranchItems::new(vec![0; len]).unwrap();
            assert_eq!(usize::from(items.declared_count()), len + 1);
            let mapped = items.map_indexed(|index, _| index);
            assert_eq!(mapped.len(), len);
            assert_eq!(usize::from(mapped.declared_count()), len + 1);
        }
        for len in [0, 255] {
            assert!(BranchItems::new(vec![0; len]).is_err());
            let json = json::to_string(&vec![0; len]).unwrap();
            assert!(serde_json::from_str::<BranchItems<u8>>(&json).is_err());
        }
    }
}
