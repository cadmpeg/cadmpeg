// SPDX-License-Identifier: Apache-2.0
//! The main line of each partition of a part (`siemens_nx.md` §7.2).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_parasolid::deltas::replay::history::PartitionHistory;
use cadmpeg_parasolid::records::deltas::DeltasEnd;
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::xt::graph::ParsedStreams;

use crate::parasolid::{Stream, StreamKind};

#[cfg(test)]
mod tests;

/// The replayed Deltas streams of a part, and the Deltas streams that do not
/// resolve in full, by stream ordinal. A stream whose main line replays and
/// whose later bytes are unread is in both.
#[derive(Debug, Clone, Default)]
pub(crate) struct MainLines {
    replayed: BTreeMap<usize, Replayed>,
    unresolved: BTreeMap<usize, String>,
}

#[derive(Debug, Clone)]
struct Replayed {
    partition: usize,
    history: PartitionHistory,
}

impl MainLines {
    /// Replays each Deltas stream of `streams` from the partition that
    /// `pairs` states for it.
    pub(super) fn read(
        streams: &[Stream],
        parsed: &ParsedStreams<'_>,
        pairs: &BTreeMap<usize, Vec<usize>>,
    ) -> Result<Self, CodecError> {
        let mut lines = Self::default();
        for (ordinal, stream) in streams.iter().enumerate() {
            if stream.kind() == StreamKind::Deltas {
                lines
                    .unresolved
                    .insert(ordinal, "no partition pairs with the stream".to_owned());
            }
        }
        for (&partition, deltas) in pairs {
            let &[ordinal] = deltas.as_slice() else {
                for &ordinal in deltas {
                    lines.unresolved.insert(
                        ordinal,
                        "its partition pairs with several Deltas streams".to_owned(),
                    );
                }
                continue;
            };
            let Some(records) = parsed.deltas(ordinal) else {
                continue;
            };
            let owned;
            let primary = match (parsed.primary(partition), streams.get(partition)) {
                (Some(primary), _) => Some(primary),
                (None, Some(stream)) => {
                    owned = PrimaryRecords::read(&stream.inflated)?;
                    owned.as_ref()
                }
                (None, None) => None,
            };
            let Some(primary) = primary else {
                lines
                    .unresolved
                    .insert(ordinal, "its partition does not frame".to_owned());
                continue;
            };
            match PartitionHistory::read(primary, records) {
                Ok(history) => {
                    lines
                        .replayed
                        .insert(ordinal, Replayed { partition, history });
                }
                Err(error) => {
                    lines.unresolved.insert(ordinal, error.to_string());
                    continue;
                }
            }
            match records.end() {
                DeltasEnd::Complete => {
                    lines.unresolved.remove(&ordinal);
                }
                DeltasEnd::Stopped { offset, .. } => {
                    lines.unresolved.insert(
                        ordinal,
                        format!(
                            "the main line replays to the initial mark, and the {} byte(s) from offset {offset} are unread",
                            records.suffix().len()
                        ),
                    );
                }
            }
        }
        Ok(lines)
    }

    /// Each Deltas stream that does not resolve in full, with the reason.
    pub(crate) fn unresolved(&self) -> &BTreeMap<usize, String> {
        &self.unresolved
    }

    /// The Deltas stream ordinal and node index of each mark whose state is
    /// its partition or holds no topology.
    pub(super) fn redundant_marks(&self) -> BTreeSet<(usize, u32)> {
        self.replayed
            .iter()
            .flat_map(|(&deltas, line)| {
                line.history
                    .redundant_marks()
                    .iter()
                    .map(move |&mark| (deltas, mark))
            })
            .collect()
    }

    /// The lines of a part whose one partition has `history`.
    #[cfg(test)]
    pub(super) fn of_partition(partition: usize, history: PartitionHistory) -> Self {
        Self {
            replayed: BTreeMap::from([(partition + 1, Replayed { partition, history })]),
            unresolved: BTreeMap::new(),
        }
    }

    /// The history of the partition stream at `partition`.
    pub(super) fn history(&self, partition: usize) -> Option<&PartitionHistory> {
        self.replayed
            .values()
            .find(|line| line.partition == partition)
            .map(|line| &line.history)
    }
}
