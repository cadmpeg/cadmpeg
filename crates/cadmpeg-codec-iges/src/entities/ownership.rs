// SPDX-License-Identifier: Apache-2.0
//! Source construction ownership survives failure of a neutral owner projection.

use crate::{
    directory::{DirectoryEntry, SeqIndex},
    parameter::ParameterRecord,
};
use cadmpeg_ir::{index::FastBuildHasher, CadIr, SourceGeometryRole};
use std::collections::{BTreeMap, BTreeSet, HashSet};

pub(crate) fn mark_supports(
    ir: &mut CadIr,
    directory: &[DirectoryEntry],
    parameters: &[ParameterRecord],
) {
    let records = SeqIndex::from_pairs(
        parameters.len(),
        parameters
            .iter()
            .map(|record| (record.directory_sequence, record)),
    );
    let mut supports = HashSet::with_hasher(FastBuildHasher::default());
    for owner in directory {
        let Some(record) = records.get(owner.sequence).copied() else {
            continue;
        };
        visit_support_fields(owner, record, &mut |index, _| {
            if let Some(target) = record
                .integer(index)
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0 && value % 2 == 1)
            {
                supports.insert(target);
            }
        });
    }
    for source in ir
        .geometry
        .surfaces
        .iter_mut()
        .filter_map(|surface| surface.source_object.as_mut())
        .chain(
            ir.geometry
                .curves
                .iter_mut()
                .filter_map(|curve| curve.source_object.as_mut()),
        )
        .chain(
            ir.geometry
                .points
                .iter_mut()
                .filter_map(|point| point.source_object.as_mut()),
        )
    {
        if source
            .object_id
            .as_str()
            .strip_prefix('D')
            .and_then(|value| value.parse::<u32>().ok())
            .is_some_and(|sequence| supports.contains(&sequence))
        {
            source.geometry_role = Some(SourceGeometryRole::Support);
        }
    }
}

/// The space that the target of a geometry pointer lies in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupportSpace {
    Model,
    /// The (u, v) space of a surface, where no distance is a length.
    Parameter,
}

/// Read only entity-defined geometry pointer slots, including a readable prefix
/// of a failed construction. Groups and presentation do not establish ownership.
fn visit_support_fields(
    owner: &DirectoryEntry,
    record: &ParameterRecord,
    visit: &mut impl FnMut(usize, SupportSpace),
) {
    let fixed: &[usize] = match (owner.entity_type, owner.form) {
        (108, -1..=1) => &[5],
        (118, 0 | 1) | (120, 0) => &[1, 2],
        (122 | 162 | 164 | 144, 0) | (162 | 510, 1) => &[1],
        (130, 0) if record.integer(2) == Some(3) => &[1, 3],
        (130, 0) => &[1],
        (140, 0) => &[5],
        (141, 0) => &[3],
        (142, 0) => &[2, 4],
        (143, 0) => &[2],
        (190 | 192 | 194 | 196 | 198, 0 | 1) => &[1],
        _ => &[],
    };
    for index in fixed {
        visit(*index, SupportSpace::Model);
    }
    match (owner.entity_type, owner.form) {
        (102, 0) => visit_fixed_items(record, 1, 2, 1, visit),
        (142, 0) => visit(3, SupportSpace::Parameter),
        (504, 1) => visit_fixed_items(record, 1, 2, 5, visit),
        (141, 0) => visit_variable_items(record, 4, 5, 3, 1, 0, visit),
        (508, 1) => visit_variable_items(record, 1, 2, 5, 2, 1, visit),
        _ => {}
    }
}

// Ownership needs a readable declaration, not proof that the whole owner fits.
// Every caller caps iteration against the physically present primary span.
fn declared_count(record: &ParameterRecord, index: usize) -> Option<usize> {
    record
        .integer(index)
        .and_then(|value| usize::try_from(value).ok())
}

fn visit_fixed_items(
    record: &ParameterRecord,
    count_index: usize,
    start: usize,
    stride: usize,
    visit: &mut impl FnMut(usize, SupportSpace),
) {
    let Some(available) = record.parameter_end().checked_sub(start) else {
        return;
    };
    let count = declared_count(record, count_index)
        .unwrap_or(0)
        .min(available.div_ceil(stride));
    for item in 0..count {
        visit(start + item * stride, SupportSpace::Model);
    }
}

fn visit_variable_items(
    record: &ParameterRecord,
    count_index: usize,
    mut start: usize,
    prefix: usize,
    pcurve_stride: usize,
    pointer_offset: usize,
    visit: &mut impl FnMut(usize, SupportSpace),
) {
    let count = declared_count(record, count_index)
        .unwrap_or(0)
        .min(record.parameter_end() / prefix);
    for _ in 0..count {
        let Some(available) = record.parameter_end().checked_sub(start) else {
            break;
        };
        if available < prefix {
            break;
        }
        visit(start + pointer_offset, SupportSpace::Model);
        let Some(pcurves) = declared_count(record, start + prefix - 1) else {
            break;
        };
        start += prefix;
        let available = (available - prefix) / pcurve_stride;
        for item in 0..pcurves.min(available) {
            visit(
                start + item * pcurve_stride + pcurve_stride - 1,
                SupportSpace::Parameter,
            );
        }
        if pcurves > available {
            break;
        }
        start += pcurves * pcurve_stride;
    }
}

/// The parameter curves that Types 141, 142, and 508 name.
pub(super) fn boundary_pcurve_sequences(
    directory: &[DirectoryEntry],
    records: &BTreeMap<u32, &ParameterRecord>,
) -> BTreeSet<u32> {
    let mut pcurves = BTreeSet::new();
    for owner in directory {
        let Some(record) = records.get(&owner.sequence).copied() else {
            continue;
        };
        visit_support_fields(owner, record, &mut |index, space| {
            if space == SupportSpace::Parameter {
                pcurves.extend(super::pointer(record, index));
            }
        });
    }
    pcurves
}

/// What the owners of circle and ellipse arcs state about the arc ends.
pub(super) struct ArcOwners {
    /// Curves in the (u, v) space of a surface.
    parametric: BTreeSet<u32>,
    /// Curves whose two ends their owner states as two places: a constituent
    /// of a Type 102 curve that has others, a model curve of a Type 141
    /// boundary that has others, and a Type 504 edge between two vertices.
    chained: BTreeSet<u32>,
}

impl ArcOwners {
    pub(super) fn new(
        directory: &[DirectoryEntry],
        records: &BTreeMap<u32, &ParameterRecord>,
    ) -> Self {
        let entries: BTreeMap<u32, &DirectoryEntry> = directory
            .iter()
            .map(|entry| (entry.sequence, entry))
            .collect();
        let mut chained = Vec::new();
        for owner in directory {
            let Some(record) = records.get(&owner.sequence).copied() else {
                continue;
            };
            match (owner.entity_type, owner.form) {
                (102 | 141, 0) => {
                    let curves = model_curves(owner, record, &entries);
                    if curves.len() > 1 {
                        chained.extend(curves.into_iter().map(|(_, curve)| curve));
                    }
                }
                (504, 1) => chained.extend(
                    model_curves(owner, record, &entries)
                        .into_iter()
                        .filter(|(index, _)| {
                            [index + 1, index + 2].map(|field| record.integer(field))
                                != [index + 3, index + 4].map(|field| record.integer(field))
                        })
                        .map(|(_, curve)| curve),
                ),
                _ => {}
            }
        }
        let pcurves = boundary_pcurve_sequences(directory, records);
        Self {
            parametric: with_constituents(pcurves, &entries, records),
            chained: with_constituents(chained, &entries, records),
        }
    }

    /// Whether the arc at `sequence` is one complete turn when its ends are
    /// closer than the Global minimum resolution. That resolution is a length,
    /// so it joins no ends in parameter space. An arc under half a turn in a
    /// chain of curves joins the two places that its neighbours reach.
    pub(super) fn closes(&self, sequence: u32, sweep: f64) -> bool {
        !self.parametric.contains(&sequence)
            && (sweep >= std::f64::consts::PI || !self.chained.contains(&sequence))
    }
}

/// The model-space curves that `owner` names, each with its Parameter index.
/// The surfaces, points, and connect points that it names are left out.
fn model_curves(
    owner: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &BTreeMap<u32, &DirectoryEntry>,
) -> Vec<(usize, u32)> {
    let mut curves = Vec::new();
    visit_support_fields(owner, record, &mut |index, space| {
        let target = super::pointer(record, index).filter(|target| {
            space == SupportSpace::Model
                && entries.get(target).is_some_and(|entry| {
                    matches!(
                        entry.entity_type,
                        100 | 102 | 104 | 106 | 110 | 112 | 126 | 130 | 142
                    )
                })
        });
        curves.extend(target.map(|target| (index, target)));
    });
    curves
}

/// `curves` and every curve that they are made of: the constituents of a
/// Type 102, the base of a Type 130, and the model curve of a Type 142.
fn with_constituents(
    curves: impl IntoIterator<Item = u32>,
    entries: &BTreeMap<u32, &DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
) -> BTreeSet<u32> {
    let mut pending: Vec<u32> = curves.into_iter().collect();
    let mut reached = BTreeSet::new();
    while let Some(sequence) = pending.pop() {
        if !reached.insert(sequence) {
            continue;
        }
        if let (Some(entry), Some(record)) = (entries.get(&sequence), records.get(&sequence)) {
            if matches!(entry.entity_type, 102 | 130 | 142) {
                pending.extend(
                    model_curves(entry, record, entries)
                        .into_iter()
                        .map(|(_, curve)| curve),
                );
            }
        }
    }
    reached
}

#[cfg(test)]
mod tests;
