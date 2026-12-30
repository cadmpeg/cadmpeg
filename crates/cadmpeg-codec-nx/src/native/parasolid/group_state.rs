// SPDX-License-Identifier: Apache-2.0

use super::{GroupMemberTarget, ParasolidGroupMember};
use cadmpeg_parasolid::records::group::{MembershipKind, MembershipRecord};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::native) struct BrokenGroupChain {
    pub(in crate::native) stream_ordinal: u32,
    pub(in crate::native) group_node_id: u32,
}

pub(super) struct GroupState {
    records: BTreeMap<u32, Option<MembershipKind>>,
    ambiguous_group_nodes: BTreeSet<u32>,
}

impl GroupState {
    pub(super) fn from_records(records: &[MembershipRecord]) -> Self {
        let index = cadmpeg_core::decode::unique_btree_index(
            records
                .iter()
                .map(|record| (u32::from(record.xmt), record.kind)),
        );
        let mut ambiguous_group_nodes = BTreeSet::new();
        for record in records {
            if let MembershipKind::Group { node_id, .. } = record.kind {
                if index
                    .get(&u32::from(record.xmt))
                    .copied()
                    .flatten()
                    .is_none()
                {
                    ambiguous_group_nodes.insert(node_id);
                }
            }
        }
        Self {
            records: index,
            ambiguous_group_nodes,
        }
    }

    pub(super) fn append_members(
        &self,
        stream_ordinal: u32,
        members: &mut Vec<ParasolidGroupMember>,
        broken: &mut Vec<BrokenGroupChain>,
    ) {
        let unique_record = |xmt| self.records.get(&xmt).copied().flatten();
        let groups_by_node = cadmpeg_core::decode::unique_btree_index(
            self.records.iter().filter_map(|(&xmt, kind)| {
                let Some(MembershipKind::Group {
                    node_id,
                    selector,
                    first_member,
                }) = kind
                else {
                    return None;
                };
                Some((*node_id, (xmt, *first_member, *selector)))
            }),
        );
        for &group_node_id in &self.ambiguous_group_nodes {
            if !groups_by_node.contains_key(&group_node_id) {
                broken.push(BrokenGroupChain {
                    stream_ordinal,
                    group_node_id,
                });
            }
        }
        for (&group_node_id, unique) in &groups_by_node {
            let ambiguous = self.ambiguous_group_nodes.contains(&group_node_id);
            let Some((group_xmt, head, selector)) = *unique else {
                broken.push(BrokenGroupChain {
                    stream_ordinal,
                    group_node_id,
                });
                continue;
            };
            if ambiguous {
                broken.push(BrokenGroupChain {
                    stream_ordinal,
                    group_node_id,
                });
            }
            let mut chain = Vec::new();

            let mut seen = BTreeSet::new();

            let mut current = head;
            let mut expected_previous = 1;
            let mut complete = true;
            while current != 1 {
                if seen.contains(&current) {
                    complete = false;
                    break;
                }

                seen.insert(current);
                let Some(MembershipKind::Member {
                    owning_group,
                    owner,
                    next_member,
                    previous_member,
                }) = unique_record(current)
                else {
                    complete = false;
                    break;
                };
                if owning_group != group_xmt || previous_member != expected_previous {
                    complete = false;
                    break;
                }
                let Some(target) =
                    unique_record(owner).and_then(GroupMemberTarget::from_membership)
                else {
                    complete = false;
                    break;
                };
                if !target.matches_selector(selector) {
                    complete = false;
                    break;
                }
                chain.push((current, owner, target));
                expected_previous = current;
                current = next_member;
            }
            if !complete {
                if !ambiguous {
                    broken.push(BrokenGroupChain {
                        stream_ordinal,
                        group_node_id,
                    });
                }
                continue;
            }
            if chain.is_empty() {
                continue;
            }
            for (ordinal, (list_record_xmt, member_xmt, target)) in chain.into_iter().enumerate() {
                let Ok(ordinal_u32) = u32::try_from(ordinal) else {
                    continue;
                };
                members.push(ParasolidGroupMember {
                    id: format!("nx:s{stream_ordinal}:parasolid-group-member#{group_node_id}-{group_xmt}-{ordinal}"),
                    primary_stream_ordinal: stream_ordinal,
                    group_xmt,
                    group_node_id,
                    ordinal: ordinal_u32,
                    list_record_xmt,
                    member_xmt,
                    target,
                });
            }
        }
    }
}
