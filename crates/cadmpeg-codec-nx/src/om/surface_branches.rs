// SPDX-License-Identifier: Apache-2.0
//! Surface construction branch framing domains.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::branch_items::{read_branch_frame, BranchItems};
use super::discriminators::SurfaceBranchMode;
use super::operation_record::OperationPayload;
use super::reference_index::{token_offsets, PayloadIndexToken};
use cadmpeg_core::decode::u64_from_index;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::WireCode)]
#[serde(try_from = "u8", into = "u8")]
#[repr(u8)]
#[wire(repr = u8, error = "surface family must be 0x14 or 0x50")]
pub(crate) enum SurfaceFamily {
    Form14 = 0x14,
    Form50 = 0x50,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(crate) struct SurfaceSuffix(cadmpeg_ir::native::bytes::NativeBytes);

impl SurfaceSuffix {
    pub(crate) fn new(bytes: Vec<u8>) -> Result<Self, &'static str> {
        if !(1..=5).contains(&bytes.len()) {
            return Err("surface suffix must contain 1 through 5 bytes");
        }
        Ok(Self(bytes.into()))
    }

    #[cfg(test)]
    pub(crate) fn into_vec(self) -> Vec<u8> {
        self.0.into_inner()
    }
}

impl<'de> Deserialize<'de> for SurfaceSuffix {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bytes = super::operation_core::deserialize_validated_bytes(deserializer, |bytes| {
            (1..=5)
                .contains(&bytes.len())
                .then_some(())
                .ok_or("surface suffix must contain 1 through 5 bytes")
        })?;
        Ok(Self(bytes))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceBranch<B> {
    offset: u64,
    member_start: u64,
    terminal_offset: u64,
    end_offset: u64,
    mode: SurfaceBranchMode,
    witnessed: bool,
    members: BranchItems<(PayloadIndexToken, B)>,
    terminal: (PayloadIndexToken, B),
    suffix: SurfaceSuffix,
}

impl<B> SurfaceBranch<B> {
    pub(crate) fn new(
        offset: u64,
        mode: SurfaceBranchMode,
        witnessed: bool,
        members: BranchItems<(PayloadIndexToken, B)>,
        terminal: (PayloadIndexToken, B),
        suffix: SurfaceSuffix,
    ) -> Result<Self, &'static str> {
        let member_start = offset
            .checked_add(3)
            .ok_or("source_offset: surface branch frame overflows")?;
        let token_bytes =
            super::branch_items::byte_len_sum(members.as_slice(), |(t, _)| t.raw().len());
        let state_bytes = if witnessed {
            u64::from(members.declared_count())
                .checked_add(5)
                .ok_or("source_offset: surface branch frame overflows")?
        } else {
            5
        };
        let terminal_relative = 3_u64
            .checked_add(token_bytes)
            .and_then(|v| v.checked_add(state_bytes))
            .and_then(|v| v.checked_add(3))
            .ok_or("source_offset: surface branch frame overflows")?;
        let terminal_offset = offset
            .checked_add(terminal_relative)
            .ok_or("source_offset: surface branch frame overflows")?;
        let end_offset = terminal_offset
            .checked_add(u64_from_index(terminal.0.raw().len()))
            .and_then(|v| v.checked_add(1))
            .and_then(|v| v.checked_add(u64_from_index(suffix.0.len())))
            .ok_or("source_offset: surface branch frame overflows")?;
        Ok(Self {
            offset,
            member_start,
            terminal_offset,
            end_offset,
            mode,
            witnessed,
            members,
            terminal,
            suffix,
        })
    }

    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }
    pub(crate) fn mode(&self) -> SurfaceBranchMode {
        self.mode
    }
    pub(crate) fn witnessed(&self) -> bool {
        self.witnessed
    }
    pub(crate) fn members(&self) -> &BranchItems<(PayloadIndexToken, B)> {
        &self.members
    }
    pub(crate) fn terminal(&self) -> &(PayloadIndexToken, B) {
        &self.terminal
    }
    pub(crate) fn suffix(&self) -> &SurfaceSuffix {
        &self.suffix
    }

    pub(crate) fn member_offsets(&self) -> impl Iterator<Item = u64> + '_ {
        token_offsets(self.members.as_slice(), self.member_start, |(token, _)| {
            token.raw().len()
        })
    }

    pub(crate) fn terminal_offset(&self) -> u64 {
        self.terminal_offset
    }

    pub(crate) fn end_offset(&self) -> u64 {
        self.end_offset
    }
}

impl SurfaceBranch<()> {
    pub(crate) fn resolve<B>(
        self,
        file_base: u64,
        mut target: impl FnMut(PayloadIndexToken) -> B,
    ) -> Option<SurfaceBranch<B>> {
        let members = self.members.resolve_tokens(&mut target);
        let terminal = (self.terminal.0, target(self.terminal.0));
        SurfaceBranch::new(
            self.offset.checked_add(file_base)?,
            self.mode,
            self.witnessed,
            members,
            terminal,
            self.suffix,
        )
        .ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceFeaturePayloadBranches {
    pub(crate) family: SurfaceFamily,
    pub(crate) header_code: u8,
    branches: Vec<SurfaceBranch<()>>,
}

impl SurfaceFeaturePayloadBranches {
    pub(crate) fn into_branches(self) -> Vec<SurfaceBranch<()>> {
        self.branches
    }
}

struct BranchGroupFrame {
    mode: SurfaceBranchMode,
    witnessed: bool,
    members: BranchItems<(PayloadIndexToken, ())>,
    terminal: PayloadIndexToken,
    end: usize,
}

fn branch_group_frame(payload: &[u8], at: usize) -> Option<BranchGroupFrame> {
    let frame = read_branch_frame(payload, at, |bytes, cursor, declared_count| {
        let (witnessed, lane, end) = super::branch_items::read_state_lane(bytes, cursor)?;
        if witnessed.is_some_and(|count| count != declared_count)
            || !lane.iter().all(|&byte| byte == 0)
        {
            return None;
        }
        Some((witnessed.is_some(), end))
    })?;
    Some(BranchGroupFrame {
        mode: SurfaceBranchMode::try_from(frame.mode).ok()?,
        witnessed: frame.lane,
        members: frame.members.map_indexed(|_, token| (token, ())),
        terminal: frame.terminal,
        end: frame.end,
    })
}

struct BranchPathSearch<'a> {
    payload: &'a [u8],
    terminator: &'a [u8],
    group_ends: BTreeMap<usize, Option<usize>>,
    path_counts: BTreeMap<(usize, u8), u8>,
}

impl<'a> BranchPathSearch<'a> {
    fn new(payload: &'a [u8], terminator: &'a [u8]) -> Self {
        Self {
            payload,
            terminator,
            group_ends: BTreeMap::new(),
            path_counts: BTreeMap::new(),
        }
    }

    fn group_end(&mut self, at: usize) -> Option<usize> {
        *self
            .group_ends
            .entry(at)
            .or_insert_with(|| branch_group_frame(self.payload, at).map(|frame| frame.end))
    }

    fn terminates_at(&self, at: usize) -> bool {
        at.checked_add(self.terminator.len())
            .and_then(|stop| self.payload.get(at..stop))
            == Some(self.terminator)
    }

    fn path_count(&mut self, at: usize, remaining: u8) -> u8 {
        if let Some(&count) = self.path_counts.get(&(at, remaining)) {
            return count;
        }
        let count = self.uncached_path_count(at, remaining);
        self.path_counts.insert((at, remaining), count);
        count
    }

    fn uncached_path_count(&mut self, at: usize, remaining: u8) -> u8 {
        if remaining == 0 {
            return 0;
        }
        let Some(end) = self.group_end(at) else {
            return 0;
        };
        let mut count = 0_u8;
        for suffix_len in 1..=5_usize {
            let Some(next) = end.checked_add(suffix_len) else {
                continue;
            };
            if next > self.payload.len() {
                continue;
            }
            let continuations = if remaining == 1 {
                u8::from(self.terminates_at(next))
            } else {
                let Some(next_rem) = remaining.checked_sub(1) else {
                    continue;
                };
                self.path_count(next, next_rem)
            };
            count = count.checked_add(continuations).map_or(2, |n| n.min(2));
            if count == 2 {
                break;
            }
        }
        count
    }

    fn unique_path(
        &self,
        payload_offset: usize,
        mut at: usize,
        mut remaining: u8,
    ) -> Option<Vec<SurfaceBranch<()>>> {
        let mut path = Vec::with_capacity(usize::from(remaining));
        while remaining > 0 {
            let frame = branch_group_frame(self.payload, at)?;
            let next = (1..=5_usize)
                .filter_map(|suffix_len| frame.end.checked_add(suffix_len))
                .find(|&next| {
                    next <= self.payload.len()
                        && if remaining == 1 {
                            self.terminates_at(next)
                        } else {
                            remaining
                                .checked_sub(1)
                                .is_some_and(|r| self.path_counts.get(&(next, r)) == Some(&1))
                        }
                })?;
            let offset = u64_from_index(payload_offset).checked_add(u64_from_index(at))?;
            let suffix = SurfaceSuffix::new(self.payload.get(frame.end..next)?.to_vec()).ok()?;
            path.push(
                SurfaceBranch::new(
                    offset,
                    frame.mode,
                    frame.witnessed,
                    frame.members,
                    (frame.terminal, ()),
                    suffix,
                )
                .ok()?,
            );
            at = next;
            remaining = remaining.checked_sub(1)?;
        }
        Some(path)
    }
}

pub(crate) fn surface_feature_payload_branches(
    record: OperationPayload<'_>,
) -> Option<SurfaceFeaturePayloadBranches> {
    const SKIN_TERMINATOR: [u8; 11] = [
        0x00, 0x00, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00, 0xff, 0xff, 0x01,
    ];
    const STUDIO_TERMINATOR: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0x01];
    let terminator = match record.name() {
        "SKIN" => &SKIN_TERMINATOR[..],
        "Studio Surface" => &STUDIO_TERMINATOR[..],
        _ => return None,
    };
    let mut search = BranchPathSearch::new(record.payload(), terminator);
    super::unique_candidate(
        record
            .payload()
            .len()
            .checked_sub(6)
            .into_iter()
            .flat_map(|last| 0..last)
            .filter_map(|start| {
                if start
                    .checked_add(2)
                    .and_then(|stop| record.payload().get(start..stop))
                    != Some(&[0xa0, 0x5a])
                {
                    return None;
                }
                let family = start
                    .checked_add(2)
                    .and_then(|i| record.payload().get(i))
                    .copied()
                    .and_then(|byte| SurfaceFamily::try_from(byte).ok())?;
                let header_code = start
                    .checked_add(3)
                    .and_then(|i| record.payload().get(i))
                    .copied()?;
                if start.checked_add(4).and_then(|i| record.payload().get(i)) != Some(&0x01) {
                    return None;
                }
                let Some(declared_group_count @ 1..) = start
                    .checked_add(5)
                    .and_then(|i| record.payload().get(i))
                    .copied()
                else {
                    return None;
                };
                let body_start = start.checked_add(6)?;
                if search.path_count(body_start, declared_group_count) != 1 {
                    return None;
                }
                let branches = search.unique_path(
                    record.payload_offset(),
                    body_start,
                    declared_group_count,
                )?;
                Some(SurfaceFeaturePayloadBranches {
                    family,
                    header_code,
                    branches,
                })
            }),
    )
}

#[cfg(test)]
mod tests {
    use super::{surface_feature_payload_branches, BranchPathSearch, SurfaceFamily, SurfaceSuffix};
    use crate::om::operation_record::OperationPayload;
    use crate::test_support::test_wire::assert_canonical_wire;
    use cadmpeg_core::serde_erase::json;

    const SKIN_TERMINATOR: [u8; 11] = [
        0x00, 0x00, 0x00, 0x01, 0x03, 0x00, 0x00, 0x00, 0xff, 0xff, 0x01,
    ];

    fn rejoining_branch_payload(levels: u8, terminated: bool) -> Vec<u8> {
        let mut payload = vec![0xa0, 0x5a, 0x14, 0x13, 0x01, levels + 1];
        payload.extend([0x40, 0x01, 0x02, 0xf0, 0x10, 0, 0, 0, 0, 0]);
        payload.extend([0xff, 0x01, 0x02, 0xf0, 0x20, 0x00]);
        for _ in 0..levels {
            payload.extend([0x00, 0x40, 0x01, 0xf2]);
            payload.extend([0xf1, 0x40, 0x01, 0xf0, 0xf1, 0xf0, 0x11]);
            for value in 0..238_u8 {
                payload.extend([0xf0, value]);
            }
            payload.extend([0, 0, 0, 0, 0, 0xff, 0x01, 0x02, 0xf0, 0x22, 0x00]);
        }
        payload.push(0x00);
        if terminated {
            payload.extend(SKIN_TERMINATOR);
        } else {
            payload.extend([0; SKIN_TERMINATOR.len()]);
        }
        payload
    }

    #[test]
    fn rejoining_branch_groups_are_searched_once_per_offset() {
        const LEVELS: u8 = 20;
        let payload = rejoining_branch_payload(LEVELS, false);
        crate::test_support::with_decode_context(|_ctx| {
            let mut search = BranchPathSearch::new(&payload, &SKIN_TERMINATOR);
            assert_eq!(search.path_count(6, LEVELS + 1), 0);
            assert!(search.path_counts.len() <= 5 * usize::from(LEVELS + 1));

            let record = OperationPayload::new(&payload, 0, "SKIN").unwrap();
            assert!(surface_feature_payload_branches(record).is_none());
        });
    }

    #[test]
    fn rejoining_branch_groups_keep_path_count_semantics() {
        crate::test_support::with_decode_context(|_ctx| {
            let single = rejoining_branch_payload(0, true);
            let record = OperationPayload::new(&single, 100, "SKIN").unwrap();
            let group = surface_feature_payload_branches(record).expect("one root group");
            let branches = group.into_branches();
            assert_eq!(branches.len(), 1);
            assert_eq!(branches[0].offset(), 106);
            assert_eq!(branches[0].terminal().0.value(), 0x20);
            assert_eq!(branches[0].suffix().clone().into_vec(), [0x00]);

            for levels in [1, 20] {
                let payload = rejoining_branch_payload(levels, true);
                let mut search = BranchPathSearch::new(&payload, &SKIN_TERMINATOR);
                assert_eq!(search.path_count(6, levels + 1), 2);
                let record = OperationPayload::new(&payload, 0, "SKIN").unwrap();
                assert!(surface_feature_payload_branches(record).is_none());
            }
        });
    }

    #[test]
    fn surface_family_preserves_exact_numeric_domain() {
        for byte in u8::MIN..=u8::MAX {
            let wire = byte.to_string();
            let decoded = serde_json::from_str::<SurfaceFamily>(&wire);
            if matches!(byte, 0x14 | 0x50) {
                assert_eq!(json::to_string(&decoded.unwrap()).unwrap(), wire);
            } else {
                assert!(decoded.unwrap_err().to_string().contains("family"));
            }
        }
    }

    #[test]
    fn surface_suffix_preserves_opaque_bytes_and_rejects_invalid_lengths() {
        for wire in [
            "\"ff\"",
            "\"00ff\"",
            "\"010203\"",
            "\"000102ff\"",
            "\"ff00010203\"",
        ] {
            let decoded = assert_canonical_wire::<SurfaceSuffix>(wire);
            assert!((1..=5).contains(&decoded.into_vec().len()));
        }
        for wire in ["\"\"", "\"000102030405\""] {
            assert!(serde_json::from_str::<SurfaceSuffix>(wire)
                .unwrap_err()
                .to_string()
                .contains("suffix"));
        }
    }
}
