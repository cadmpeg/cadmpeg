// SPDX-License-Identifier: Apache-2.0
//! The lineage of a current entity that several result GROUPs hold
//! (`siemens_nx.md` §7.1).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_parasolid::deltas::replay::history::{MarkOrdinal, PartitionHistory};

use super::result_member_identity;
use crate::native::features::FeatureBodyWriteGroupPartitionUse;
use crate::native::main_line::MainLines;
use crate::native::operation::EntityLineage;
use crate::native::parasolid::ParasolidGroupMember;

#[cfg(test)]
mod tests;

/// One GROUP that holds an entity.
struct Claim {
    /// The mark whose change creates the GROUP.
    group: MarkOrdinal,
    /// The mark whose change creates the entity's membership in the GROUP.
    member: MarkOrdinal,
    /// The one feature whose body writes name the GROUP.
    feature: FeatureId,
}

/// The mark whose change creates an entity, and the mark whose change
/// creates its surface where the entity is a face.
#[derive(Clone, Copy)]
struct Birth {
    entity: MarkOrdinal,
    surface: Option<MarkOrdinal>,
}

/// The claims of an entity. A claim is `None` where the records do not state
/// every part of it.
#[derive(Default)]
struct Claims {
    birth: Option<Birth>,
    claims: Vec<Option<Claim>>,
}

/// The lineage of each current entity that several GROUPs hold, by entity
/// identity, where the main line of the partition states it.
pub(super) fn lineages(
    uses: &[FeatureBodyWriteGroupPartitionUse],
    writers: &BTreeMap<&str, FeatureId>,
    members: &HashMap<&str, Option<&ParasolidGroupMember>>,
    lines: &MainLines,
) -> BTreeMap<String, EntityLineage> {
    let mut groups = BTreeMap::<(u32, u32), (BTreeSet<Option<&FeatureId>>, &[String])>::new();
    for use_ in uses {
        groups
            .entry((use_.partition_stream_ordinal, use_.group_node))
            .or_insert_with(|| (BTreeSet::new(), use_.parasolid_group_members.as_slice()))
            .0
            .insert(writers.get(use_.body_write.as_str()));
    }
    let mut entities = BTreeMap::<String, Claims>::new();
    for ((partition, _), (features, member_ids)) in groups {
        let history = usize::try_from(partition)
            .ok()
            .and_then(|partition| lines.history(partition));
        let feature = match features.into_iter().collect::<Vec<_>>().as_slice() {
            [Some(feature)] => Some(*feature),
            _ => None,
        };
        for member in member_ids
            .iter()
            .filter_map(|id| members.get(id.as_str()).copied().flatten())
        {
            let Some(identity) = result_member_identity(member) else {
                continue;
            };
            let entity = entities.entry(identity).or_default();
            entity.birth = history.and_then(|history| {
                Some(Birth {
                    entity: history.created(member.member_xmt)?,
                    surface: history.surface_created(member.member_xmt),
                })
            });
            entity
                .claims
                .push(history.and_then(|history| Claim::of(history, member, feature?)));
        }
    }
    entities
        .into_iter()
        .filter_map(|(identity, claims)| Some((identity, claims.lineage()?)))
        .collect()
}

impl Claim {
    fn of(
        history: &PartitionHistory,
        member: &ParasolidGroupMember,
        feature: &FeatureId,
    ) -> Option<Self> {
        (member.target.current_xmt == Some(member.member_xmt)).then_some(())?;
        Some(Self {
            group: history.created(member.group_xmt)?,
            member: history.member_since(
                member.list_record_xmt,
                member.group_xmt,
                member.member_xmt,
            )?,
            feature: feature.clone(),
        })
    }
}

impl Claims {
    /// One change creates the entity, one GROUP, and the entity's membership
    /// in it: the feature of that GROUP is the maker. A later change that
    /// creates another GROUP with the entity's membership in it modifies the
    /// entity. An older GROUP collects the entity where the change that
    /// creates the entity also creates its surface, so that the entity is no
    /// piece of an older face.
    fn lineage(self) -> Option<EntityLineage> {
        let birth = self.birth?;
        let claims = self.claims.into_iter().collect::<Option<Vec<_>>>()?;
        if claims.len() < 2 {
            return None;
        }
        let mut maker = None;
        let mut modifiers = BTreeMap::new();
        let mut collectors = BTreeSet::new();
        for Claim {
            group,
            member,
            feature,
        } in claims
        {
            if group == birth.entity && member == group {
                if maker.replace(feature).is_some() {
                    return None;
                }
            } else if group > birth.entity && member == group {
                if modifiers.insert(group, feature).is_some() {
                    return None;
                }
            } else if group < birth.entity
                && member == birth.entity
                && birth.surface == Some(birth.entity)
            {
                collectors.insert(feature);
            } else {
                return None;
            }
        }
        Some(EntityLineage {
            maker: maker?,
            modifiers: modifiers.into_values().collect(),
            collectors,
        })
    }
}
