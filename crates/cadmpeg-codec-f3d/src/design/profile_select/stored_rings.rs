// SPDX-License-Identifier: Apache-2.0
//! The loops that a selected sketch region stores, in a sketch-profile operand
//! or in the curve selections of a profile group.

use crate::design::sketches::SketchEntityUse;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveLoop, DesignProfileCurveSelection, DesignProfileRegionGroup,
};
use cadmpeg_f3d_native::records::topology::sketch_profile::{
    DesignSelectedRegion, DesignSketchProfileRegion,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use std::collections::HashSet;

/// One curve of a stored loop. A zero secondary identity names none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub(super) primary_id: u64,
    pub(super) secondary_id: u64,
    pub(super) reversed: bool,
    /// The piece ordinal and piece count of a stored curve.
    pub(super) piece: [u32; 2],
}

impl Entry {
    pub(super) fn identity(&self) -> (u64, u64) {
        (self.primary_id, self.secondary_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Loop {
    pub(super) entries: Vec<Entry>,
    pub(super) outer: bool,
}

pub(super) struct StoredRegion {
    pub(super) first: Vec<Loop>,
    pub(super) further: Vec<Vec<Loop>>,
}

impl StoredRegion {
    /// Beside further regions, the first region can store its exterior loop
    /// several times.
    pub(super) fn of_operand(region: &DesignSelectedRegion<'_>) -> Self {
        let mut first = Vec::<Loop>::new();
        for stored in operand_loops(&region.own) {
            if region.atomic.is_empty() || !stored.outer || !first.contains(&stored) {
                first.push(stored);
            }
        }
        Self {
            first,
            further: region
                .atomic
                .iter()
                .map(|loops| operand_loops(loops))
                .collect(),
        }
    }

    /// `None` when an entry has no readable direction.
    pub(super) fn of_selection(group: &DesignProfileRegionGroup) -> Option<Self> {
        Some(Self {
            first: selection_loops(&group.region)?,
            further: group
                .further
                .iter()
                .map(|loops| selection_loops(loops))
                .collect::<Option<_>>()?,
        })
    }

    /// Whether the further regions, if there are any, name every curve of the
    /// first region.
    pub(super) fn is_composed(&self) -> bool {
        if self.further.is_empty() {
            return true;
        }
        let further = self
            .further
            .iter()
            .flatten()
            .flat_map(|stored| &stored.entries)
            .map(Entry::identity)
            .collect::<HashSet<_>>();
        self.first
            .iter()
            .flat_map(|stored| &stored.entries)
            .all(|entry| further.contains(&entry.identity()))
    }
}

pub(super) fn operand_loops(loops: &[&DesignSketchProfileRegion]) -> Vec<Loop> {
    loops
        .iter()
        .map(|stored| Loop {
            entries: stored
                .members
                .iter()
                .map(|member| Entry {
                    primary_id: u64::from(member.curve_primary_id.get()),
                    secondary_id: member
                        .curve_secondary_id
                        .map_or(0, |secondary| u64::from(secondary.get())),
                    reversed: member.incidence_flag,
                    piece: member.incidence_values.map(u32::from),
                })
                .collect(),
            outer: !stored.hole,
        })
        .collect()
}

fn selection_loops(loops: &[DesignProfileCurveLoop]) -> Option<Vec<Loop>> {
    loops
        .iter()
        .map(|stored| {
            let entries = stored.entries.iter().map(|entry| {
                let [direction @ (0 | 1), ordinal, count] = entry.entry_fields else {
                    return None;
                };
                Some(Entry {
                    primary_id: entry.primary_id,
                    secondary_id: entry.secondary_id,
                    reversed: direction == 1,
                    piece: [ordinal, count],
                })
            });
            Some(Loop {
                entries: entries.collect::<Option<_>>()?,
                outer: stored.outer,
            })
        })
        .collect()
}

/// The curves of one stored loop, each with its traversal and its piece
/// ordinal and piece count.
pub(super) type Ring = Vec<(SketchEntityUse, [u32; 2])>;

/// The rings of the `loops` of one region, the exterior one first, with the
/// curve that `entity` finds for each entry. `None` when it finds none, or
/// when the loops do not have exactly one exterior.
pub(super) fn rings(
    loops: &[Loop],
    mut entity: impl FnMut(&Entry) -> Option<SketchEntityId>,
) -> Option<Vec<Ring>> {
    let mut exterior = None;
    let mut rings = Vec::new();
    for stored in loops {
        let ring = stored
            .entries
            .iter()
            .map(|entry| {
                let use_ = SketchEntityUse {
                    entity: entity(entry)?,
                    reversed: entry.reversed,
                };
                Some((use_, entry.piece))
            })
            .collect::<Option<Ring>>()?;
        if !stored.outer {
            rings.push(ring);
        } else if exterior.replace(ring).is_some() {
            return None;
        }
    }
    rings.insert(0, exterior?);
    Some(rings)
}

/// The selection of each member of a group, in member order. `None` if a
/// member has no selection or two selections name the same member.
pub(super) fn ordered_group_members<'a, M>(
    candidates: impl Iterator<Item = &'a M>,
    expected: impl ExactSizeIterator<Item = u32>,
    key: impl Fn(&M) -> (u32, u32),
) -> Option<Vec<&'a M>> {
    let mut by_member = std::collections::HashMap::new();
    for candidate in candidates {
        cadmpeg_core::decode::insert_unique(&mut by_member, key(candidate), candidate);
    }
    expected
        .enumerate()
        .map(|(ordinal, record_index)| {
            let ordinal = u32::try_from(ordinal).ok()?;
            by_member.get(&(ordinal, record_index)).copied().flatten()
        })
        .collect()
}

/// The curve selection of each member of `group`, in member order. `None` if
/// a member has no selection or two selections name the same member.
pub(super) fn member_selections<'a>(
    group: &DesignConstructionOperandGroup,
    selections: &'a [DesignProfileCurveSelection],
) -> Option<Vec<&'a DesignProfileCurveSelection>> {
    ordered_group_members(
        selections
            .iter()
            .filter(|selection| crate::design::scope_members::in_group(*selection, group)),
        group.members().iter().map(|member| member.value),
        |selection| (selection.group_member_ordinal, selection.record_index),
    )
}

#[cfg(test)]
mod tests;
