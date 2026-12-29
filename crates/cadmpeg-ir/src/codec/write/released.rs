// SPDX-License-Identifier: Apache-2.0
//! The removal of the records that a target does not hold.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::arenas::{Arena, Seed};
use crate::CadIr;

/// The records that a release changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReleasedRecords {
    /// The ids of the records that the release removed.
    pub dropped: BTreeSet<String>,
    /// The ids of the records that lost a member.
    pub marked: BTreeSet<String>,
    /// The ids that each changed record named and that went.
    needs: BTreeMap<String, BTreeSet<String>>,
}

impl ReleasedRecords {
    /// The part of the release that each group of `gone` caused, one for each
    /// group. A record that needs ids of two groups belongs to the first.
    #[must_use]
    pub fn shares(&self, gone: &[BTreeSet<String>]) -> Vec<Self> {
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (record, needed) in &self.needs {
            for id in needed {
                dependents.entry(id).or_default().push(record);
            }
        }
        let mut seen: BTreeSet<&str> = gone.iter().flatten().map(String::as_str).collect();
        gone.iter()
            .map(|group| {
                let mut share = Self::default();
                let mut open: Vec<&str> = group.iter().map(String::as_str).collect();
                while let Some(id) = open.pop() {
                    for record in dependents.get(id).into_iter().flatten() {
                        if !seen.insert(record) {
                            continue;
                        }
                        if self.dropped.contains(*record) {
                            share.dropped.insert((*record).to_owned());
                            open.push(record);
                        } else if self.marked.contains(*record) {
                            share.marked.insert((*record).to_owned());
                        }
                    }
                }
                share
            })
            .collect()
    }
}

/// Removes from `ir` each record whose id `gone` holds, and releases each id
/// of `gone` as §3.3 releases a given-up record: drops each record that needs
/// one, transitively, and marks each record that holds one. An id of `gone`
/// that no record of `ir` has is released in the same way. Returns the ids of
/// the records that it changed.
///
/// # Errors
///
/// A resource refusal for the walk of the records.
pub fn release_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    gone: BTreeSet<String>,
) -> Result<ReleasedRecords, CodecError> {
    if gone.is_empty() {
        return Ok(ReleasedRecords::default());
    }
    let seeds: Vec<Seed> = ir
        .arenas()
        .record_ids()
        .into_iter()
        .flat_map(|(arena, (_, ids))| {
            let gone = &gone;
            ids.into_iter()
                .filter(|id| gone.contains(*id))
                .map(move |id| Seed {
                    arena: Arena::Home {
                        home: arena.home().as_str(),
                        field: arena.key(),
                    },
                    id: id.to_owned(),
                })
        })
        .collect();
    let released = crate::give_up::drop_records_needing(ctx, ir, gone, seeds, Vec::new())?;
    Ok(ReleasedRecords {
        dropped: released.dropped,
        marked: released.marked,
        needs: released.needs,
    })
}

/// The ids of the records of each arena of `ir`, the native arenas
/// included.
#[must_use]
pub fn record_ids(ir: &CadIr) -> BTreeSet<String> {
    let native = ir
        .native
        .iter_any()
        .flat_map(|(_, namespace)| namespace.arenas().values().flatten())
        .map(|record| record.id().to_owned());
    ir.arenas()
        .record_ids()
        .into_values()
        .flat_map(|(_, ids)| ids)
        .map(str::to_owned)
        .chain(native)
        .collect()
}

/// The ids of the records that the stored states of `ir` hold, with the ids
/// of the states.
#[must_use]
pub fn state_record_ids(ir: &CadIr) -> BTreeSet<String> {
    ir.design
        .evaluations
        .iter()
        .flat_map(|state| {
            let held = state
                .content
                .iter()
                .flat_map(|content| content.delta.records.identities());
            std::iter::once(state.id.as_str()).chain(held)
        })
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn each_released_record_belongs_to_the_first_cause_that_reaches_it() {
        let released = ReleasedRecords {
            dropped: ids(&["a1", "a2", "both"]),
            marked: ids(&["mark"]),
            needs: BTreeMap::from([
                ("a1".to_owned(), ids(&["a"])),
                ("a2".to_owned(), ids(&["a1"])),
                ("both".to_owned(), ids(&["a2", "b"])),
                ("mark".to_owned(), ids(&["b"])),
            ]),
        };
        let shares = released.shares(&[ids(&["a"]), ids(&["b"]), ids(&["c"])]);
        assert_eq!(shares.len(), 3);
        assert_eq!(shares[0].dropped, ids(&["a1", "a2", "both"]));
        assert_eq!(shares[0].marked, ids(&[]));
        assert_eq!(shares[1].dropped, ids(&[]));
        assert_eq!(shares[1].marked, ids(&["mark"]));
        assert_eq!(shares[2], ReleasedRecords::default());
    }
}
