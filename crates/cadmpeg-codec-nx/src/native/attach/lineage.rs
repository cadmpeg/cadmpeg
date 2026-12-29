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

/// The operation that names a result GROUP in its body write.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Writer {
    pub(super) feature: FeatureId,
    pub(super) family: WriterFamily,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum WriterFamily {
    HolePackage,
    Hole,
    Other,
}

impl WriterFamily {
    pub(super) fn of_label(label: &str) -> Self {
        match label {
            "HOLE PACKAGE" => Self::HolePackage,
            "SIMPLE HOLE" | "CBORE_HOLE" | "CSUNK_HOLE" => Self::Hole,
            _ => Self::Other,
        }
    }
}

struct Claim {
    group: MarkOrdinal,
    member: MarkOrdinal,
    writer: Writer,
}

#[derive(Clone, Copy)]
struct Birth {
    entity: MarkOrdinal,
    surface: Option<MarkOrdinal>,
}

#[derive(Default)]
struct Claims {
    birth: Option<Birth>,
    claims: Vec<Option<Claim>>,
}

pub(super) fn lineages(
    uses: &[FeatureBodyWriteGroupPartitionUse],
    writers: &BTreeMap<&str, Writer>,
    members: &HashMap<&str, Option<&ParasolidGroupMember>>,
    lines: &MainLines,
) -> BTreeMap<String, EntityLineage> {
    let mut groups = BTreeMap::<(u32, u32), (BTreeSet<Option<&Writer>>, &[String])>::new();
    for use_ in uses {
        groups
            .entry((use_.partition_stream_ordinal, use_.group_node))
            .or_insert_with(|| (BTreeSet::new(), use_.parasolid_group_members.as_slice()))
            .0
            .insert(writers.get(use_.body_write.as_str()));
    }
    let mut entities = BTreeMap::<String, Claims>::new();
    for ((partition, _), (writers, member_ids)) in groups {
        let history = usize::try_from(partition)
            .ok()
            .and_then(|partition| lines.history(partition));
        let writer = match writers.into_iter().collect::<Vec<_>>().as_slice() {
            [Some(writer)] => Some(*writer),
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
                .push(history.and_then(|history| Claim::of(history, member, writer?)));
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
        writer: &Writer,
    ) -> Option<Self> {
        (member.target.current_xmt == Some(member.member_xmt)).then_some(())?;
        Some(Self {
            group: history.created(member.group_xmt)?,
            member: history.member_since(member.group_xmt, member.member_xmt)?,
            writer: writer.clone(),
        })
    }
}

impl Claims {
    fn lineage(self) -> Option<EntityLineage> {
        let birth = self.birth?;
        let claims = self.claims.into_iter().collect::<Option<Vec<_>>>()?;
        if claims.len() < 2 {
            return None;
        }
        let mut parts = BTreeMap::<MarkOrdinal, BTreeSet<Writer>>::new();
        let mut collectors = BTreeSet::new();
        for Claim {
            group,
            member,
            writer,
        } in claims
        {
            if group >= birth.entity && member == group {
                parts.entry(group).or_default().insert(writer);
            } else if group < birth.entity
                && member == birth.entity
                && birth.surface == Some(birth.entity)
            {
                collectors.insert(writer.feature);
            } else {
                return None;
            }
        }
        let maker = part_of_change(parts.remove(&birth.entity)?, &mut collectors)?;
        let modifiers = parts
            .into_values()
            .map(|writers| part_of_change(writers, &mut collectors))
            .collect::<Option<_>>()?;
        Some(EntityLineage {
            maker,
            modifiers,
            collectors,
        })
    }
}

/// The feature that makes or modifies an entity in one change. A
/// `HOLE PACKAGE` whose GROUP the change creates with the GROUP of a hole
/// operation collects the entity.
fn part_of_change(
    writers: BTreeSet<Writer>,
    collectors: &mut BTreeSet<FeatureId>,
) -> Option<FeatureId> {
    let (part, package) = match writers.into_iter().collect::<Vec<_>>().as_slice() {
        [writer] => (writer.feature.clone(), None),
        [one, other] => {
            let (hole, package) = match (one.family, other.family) {
                (WriterFamily::Hole, WriterFamily::HolePackage) => (one, other),
                (WriterFamily::HolePackage, WriterFamily::Hole) => (other, one),
                _ => return None,
            };
            (hole.feature.clone(), Some(package.feature.clone()))
        }
        _ => return None,
    };
    collectors.extend(package);
    Some(part)
}
