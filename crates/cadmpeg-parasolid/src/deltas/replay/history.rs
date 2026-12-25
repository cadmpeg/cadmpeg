// SPDX-License-Identifier: Apache-2.0
//! What a partition's replayed main line states of its current nodes.

use std::collections::{BTreeMap, BTreeSet};

use super::{Delta, MainLine, MainLineError, ReplayError};
use crate::records::node_type::{BODY, EDGE, FACE, MEMBER_OF_GROUP, VERTEX};
use crate::records::{DeltasRecords, PrimaryRecords};

/// Why a partition and its Deltas stream state no history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryError {
    /// The stream yields no main line.
    Line(MainLineError),
    /// A main-line delta does not apply to the state at its mark.
    Replay(ReplayError),
    /// The state at the initial mark holds a BODY, FACE, EDGE, or VERTEX
    /// node.
    InitialTopology {
        /// Number of such nodes.
        count: usize,
    },
}

impl std::fmt::Display for HistoryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Line(error) => write!(formatter, "{error}"),
            Self::Replay(error) => write!(formatter, "{error}"),
            Self::InitialTopology { count } => write!(
                formatter,
                "the state at the initial mark holds {count} BODY, FACE, EDGE, or VERTEX node(s)"
            ),
        }
    }
}

impl std::error::Error for HistoryError {}

/// The place of a mark on the main line: `0` at the initial mark, and one
/// more at each following mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkOrdinal(usize);

/// A `MEMBER_OF_GROUP` node's image at the mark whose change creates it.
#[derive(Debug, Clone, Copy)]
struct Membership {
    created: MarkOrdinal,
    group: u32,
    owner: u32,
}

/// The history that a complete main-line replay states of one partition.
#[derive(Debug, Clone)]
pub struct PartitionHistory {
    created: BTreeMap<u32, MarkOrdinal>,
    memberships: BTreeMap<u32, Membership>,
    /// The surface of each FACE of the partition.
    surfaces: BTreeMap<u32, u32>,
    redundant: BTreeSet<u32>,
}

/// Whether a state that holds a node of type `kind` holds topology.
const fn is_topology(kind: u16) -> bool {
    matches!(kind, BODY | FACE | EDGE | VERTEX)
}

fn created_topology(delta: &Delta<'_>) -> usize {
    delta
        .content
        .removed
        .iter()
        .filter(|entry| is_topology(entry.kind()))
        .count()
}

fn restored_topology(delta: &Delta<'_>) -> usize {
    delta
        .content
        .restored
        .iter()
        .filter(|node| is_topology(node.kind()))
        .count()
}

impl PartitionHistory {
    /// Replay every main-line delta of `deltas` from `partition` to the
    /// initial mark.
    ///
    /// # Errors
    ///
    /// Returns [`HistoryError`] when the stream yields no main line, a delta
    /// is inconsistent with the state it applies to, or the initial state
    /// holds topology.
    pub fn read(
        partition: &PrimaryRecords<'_>,
        deltas: &DeltasRecords<'_>,
    ) -> Result<Self, HistoryError> {
        let line = MainLine::read(deltas).map_err(HistoryError::Line)?;
        let mut walk = line.replay(partition).map_err(HistoryError::Replay)?;
        let mut current: BTreeSet<u32> = partition.nodes().map(|node| node.index()).collect();
        let mut topology = partition
            .nodes()
            .filter(|node| is_topology(node.kind()))
            .count();
        let mut out = Self {
            created: BTreeMap::new(),
            memberships: BTreeMap::new(),
            surfaces: partition
                .nodes()
                .filter(|node| node.kind() == FACE)
                .filter_map(|node| Some((node.index(), node.pointer("surface")?)))
                .collect(),
            redundant: BTreeSet::new(),
        };
        let mut same_as_partition = true;
        for (applied, delta) in line.deltas.iter().enumerate() {
            let ordinal = MarkOrdinal(line.deltas.len() - applied);
            if same_as_partition || topology == 0 {
                out.redundant.insert(delta.mark.xmt());
            }
            for entry in &delta.content.removed {
                // An index that a step frees can name another node before it.
                let xmt = entry.index();
                if !current.remove(&xmt) {
                    continue;
                }
                out.created.insert(xmt, ordinal);
                if entry.kind() != MEMBER_OF_GROUP {
                    continue;
                }
                let targets = walk
                    .state()
                    .nodes
                    .get(&xmt)
                    .and_then(super::StateNode::pointer_targets);
                // The GROUP and the owner are the first two pointer fields of
                // every field list of the type.
                if let Some(&[group, owner, ..]) = targets.as_deref() {
                    out.memberships.insert(
                        xmt,
                        Membership {
                            created: ordinal,
                            group,
                            owner,
                        },
                    );
                }
            }
            walk.step().map_err(HistoryError::Replay)?;
            topology = topology + restored_topology(delta) - created_topology(delta);
            same_as_partition &= delta.is_empty();
        }
        if topology != 0 {
            return Err(HistoryError::InitialTopology { count: topology });
        }
        out.redundant.insert(walk.mark().xmt());
        Ok(out)
    }

    /// The mark whose change from its preceding mark creates the partition
    /// node at `xmt`. `None` where the partition holds no such node or the
    /// initial state holds it.
    #[must_use]
    pub fn created(&self, xmt: u32) -> Option<MarkOrdinal> {
        self.created.get(&xmt).copied()
    }

    /// The mark whose change creates the surface of the FACE at `face`.
    #[must_use]
    pub fn surface_created(&self, face: u32) -> Option<MarkOrdinal> {
        self.created(*self.surfaces.get(&face)?)
    }

    /// The mark whose change creates the `MEMBER_OF_GROUP` node at `member`,
    /// where the node's image at that mark names both the GROUP at `group`
    /// and the entity at `owner`.
    #[must_use]
    pub fn member_since(&self, member: u32, group: u32, owner: u32) -> Option<MarkOrdinal> {
        self.memberships
            .get(&member)
            .filter(|membership| (membership.group, membership.owner) == (group, owner))
            .map(|membership| membership.created)
    }

    /// The node indices of the main-line marks whose state is the partition
    /// or holds no BODY, FACE, EDGE, or VERTEX node.
    #[must_use]
    pub const fn redundant_marks(&self) -> &BTreeSet<u32> {
        &self.redundant
    }
}

#[cfg(test)]
mod tests;
