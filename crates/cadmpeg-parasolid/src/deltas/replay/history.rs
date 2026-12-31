// SPDX-License-Identifier: Apache-2.0
//! What a partition's replayed main line states of its current nodes.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use super::{Delta, MainLine, MainLineError, ReplayError, State};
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
    /// A replayed membership or topology count overflowed or underflowed.
    CountOverflow,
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
            Self::CountOverflow => {
                formatter.write_str("a replayed membership or topology count overflowed")
            }
        }
    }
}

impl std::error::Error for HistoryError {}

/// The place of a mark on the main line: `0` at the initial mark, and one
/// more at each following mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MarkOrdinal(usize);

/// The GROUP and the entity that a `MEMBER_OF_GROUP` node joins.
type Membership = (u32, u32);

/// The memberships that every state from the replay's mark to the current mark
/// holds, with the number of nodes that state each one.
struct Held(BTreeMap<Membership, usize>);

fn membership(state: &State<'_>, xmt: u32) -> Option<Membership> {
    let node = state.nodes.get(&xmt)?;
    if node.kind() != MEMBER_OF_GROUP {
        return None;
    }
    match *node.pointer_targets()? {
        [group, owner, ..] => Some((group, owner)),
        _ => None,
    }
}

impl Held {
    fn at_partition(state: &State<'_>) -> Result<Self, HistoryError> {
        let mut nodes: BTreeMap<Membership, usize> = BTreeMap::new();
        for membership in state.nodes.keys().filter_map(|&xmt| membership(state, xmt)) {
            let count = nodes.entry(membership).or_default();
            *count = count.checked_add(1).ok_or(HistoryError::CountOverflow)?;
        }
        Ok(Self(nodes))
    }

    /// Replace the nodes that state `left` with the nodes that state
    /// `entered`, and return the memberships that no node states any more.
    fn step(
        &mut self,
        left: &[Membership],
        entered: &[Membership],
    ) -> Result<Vec<Membership>, HistoryError> {
        for membership in entered {
            if let Some(nodes) = self.0.get_mut(membership) {
                *nodes = nodes.checked_add(1).ok_or(HistoryError::CountOverflow)?;
            }
        }
        let mut gone = Vec::new();
        for &membership in left {
            let Some(nodes) = self.0.get_mut(&membership) else {
                continue;
            };
            let next = nodes.checked_sub(1).ok_or(HistoryError::CountOverflow)?;
            *nodes = next;
            if next == 0 {
                self.0.remove(&membership);
                gone.push(membership);
            }
        }
        Ok(gone)
    }
}

/// The history that a complete main-line replay states of one partition.
#[derive(Debug, Clone)]
pub struct PartitionHistory {
    created: BTreeMap<u32, MarkOrdinal>,
    memberships: BTreeMap<Membership, MarkOrdinal>,
    surfaces: BTreeMap<u32, u32>,
    redundant: BTreeSet<u32>,
}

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
        let mut held = Held::at_partition(walk.state())?;
        let mut same_as_partition = true;
        for (applied, delta) in line.deltas.iter().enumerate() {
            let ordinal = MarkOrdinal(
                line.deltas
                    .len()
                    .checked_sub(applied)
                    .ok_or(HistoryError::CountOverflow)?,
            );
            if same_as_partition || topology == 0 {
                out.redundant.insert(delta.mark.xmt());
            }
            for entry in &delta.content.removed {
                let xmt = entry.index();
                if !current.remove(&xmt) {
                    continue;
                }
                out.created.insert(xmt, ordinal);
            }
            let touched: BTreeSet<u32> = delta.touched_xmt().collect();
            let memberships = |state: &State<'_>| -> Vec<Membership> {
                touched
                    .iter()
                    .filter_map(|&xmt| membership(state, xmt))
                    .collect()
            };
            let left = memberships(walk.state());
            walk.step().map_err(HistoryError::Replay)?;
            for membership in held.step(&left, &memberships(walk.state()))? {
                out.memberships.insert(membership, ordinal);
            }
            topology = topology
                .checked_add(restored_topology(delta))
                .and_then(|sum| sum.checked_sub(created_topology(delta)))
                .ok_or(HistoryError::CountOverflow)?;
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

    /// The mark whose change puts the entity at `owner` in the GROUP at
    /// `group`: that state and each later state hold a `MEMBER_OF_GROUP` node
    /// that names both. A later change can replace the node with another one.
    #[must_use]
    pub fn member_since(&self, group: u32, owner: u32) -> Option<MarkOrdinal> {
        let since = *self.memberships.get(&(group, owner))?;
        Some(since.max(self.created(group)?).max(self.created(owner)?))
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
