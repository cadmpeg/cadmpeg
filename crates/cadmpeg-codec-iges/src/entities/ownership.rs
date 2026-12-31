// SPDX-License-Identifier: Apache-2.0
//! Source construction ownership survives failure of a neutral owner projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::{
    directory::{DirectoryEntry, SeqIndex},
    parameter::{
        pointers::{
            CurveUses, ANALYTIC_LOCATION, BOUNDARY_SUPPORT, BOUNDED_SUPPORT,
            CURVE_ON_SURFACE_CURVE, CURVE_ON_SURFACE_PCURVE, CURVE_ON_SURFACE_SUPPORT,
            TRIMMED_SUPPORT,
        },
        ParameterRecord,
    },
};
use cadmpeg_ir::{identity_hash::FastBuildHasher, CadIr, SourceGeometryRole};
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
            if let Some(target) = super::pointer(record, index) {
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
        if super::geometry::SourceObjectId::parse(source.object_id.as_str())
            .map(super::geometry::SourceObjectId::sequence)
            .is_some_and(|sequence| supports.contains(&sequence))
        {
            source.geometry_role = Some(SourceGeometryRole::Support);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SupportSpace {
    Model,
    Parameter,
}

fn visit_support_fields(
    owner: &DirectoryEntry,
    record: &ParameterRecord,
    visit: &mut impl FnMut(usize, SupportSpace),
) {
    let fixed: &[usize] = match (owner.entity_type, owner.form) {
        (108, -1..=1) => &[5],
        (118, 0 | 1) | (120, 0) => &[1, 2],
        (122 | 162 | 164, 0) | (162 | 510, 1) => &[1],
        (144, 0) => &[TRIMMED_SUPPORT],
        (130, 0) if record.integer(2) == Some(3) => &[1, 3],
        (130, 0) => &[1],
        (140, 0) => &[5],
        (141, 0) => &[BOUNDARY_SUPPORT],
        (142, 0) => &[CURVE_ON_SURFACE_SUPPORT, CURVE_ON_SURFACE_CURVE],
        (143, 0) => &[BOUNDED_SUPPORT],
        (190 | 192 | 194 | 196 | 198, 0 | 1) => &[ANALYTIC_LOCATION],
        _ => &[],
    };
    for index in fixed {
        visit(*index, SupportSpace::Model);
    }
    match (owner.entity_type, owner.form) {
        (102, 0) => visit_fixed_items(record, 1, 2, 1, visit),
        (142, 0) => visit(CURVE_ON_SURFACE_PCURVE, SupportSpace::Parameter),
        (504, 1) => visit_fixed_items(record, 1, 2, 5, visit),
        (141, 0) => visit_curve_uses(record, CurveUses::BOUNDARY, 0, visit),
        (508, 1) => visit_curve_uses(record, CurveUses::LOOP, 1, visit),
        _ => {}
    }
}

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
    if stride == 0 || available == 0 {
        return;
    }
    let Some(max_items) = available
        .checked_sub(1)
        .and_then(|last| last.checked_div(stride))
        .and_then(|idx| idx.checked_add(1))
    else {
        return;
    };
    let count = declared_count(record, count_index)
        .unwrap_or(0)
        .min(max_items);
    for item in 0..count {
        let Some(step) = item.checked_mul(stride) else {
            break;
        };
        let Some(field) = start.checked_add(step) else {
            break;
        };
        visit(field, SupportSpace::Model);
    }
}

fn visit_curve_uses(
    record: &ParameterRecord,
    uses: CurveUses,
    carrier: usize,
    visit: &mut impl FnMut(usize, SupportSpace),
) {
    let end = record.parameter_end();
    let mut start = uses.first();
    for _ in 0..declared_count(record, uses.count).unwrap_or(0) {
        let Some(count) = uses.pcurve_count(start).filter(|count| *count < end) else {
            break;
        };
        let Some(carrier_field) = start.checked_add(carrier) else {
            break;
        };
        visit(carrier_field, SupportSpace::Model);
        let Some(pcurves) = declared_count(record, count) else {
            break;
        };
        for index in (0..pcurves).map_while(|item| uses.pcurve(start, item).filter(|at| *at < end))
        {
            visit(index, SupportSpace::Parameter);
        }
        let Some(next) = uses.next(start, pcurves) else {
            break;
        };
        start = next;
    }
}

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

pub(super) struct ArcOwners {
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
        let entries = crate::directory::seq_index(directory);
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
                            let field = |offset: usize| {
                                index.checked_add(offset).and_then(|at| record.integer(at))
                            };
                            [field(1), field(2)] != [field(3), field(4)]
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

    pub(super) fn closes(&self, sequence: u32, sweep: f64) -> bool {
        !self.parametric.contains(&sequence)
            && (sweep >= std::f64::consts::PI || !self.chained.contains(&sequence))
    }
}

fn model_curves(
    owner: &DirectoryEntry,
    record: &ParameterRecord,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> Vec<(usize, u32)> {
    let mut curves = Vec::new();
    visit_support_fields(owner, record, &mut |index, space| {
        let target = super::pointer(record, index).filter(|target| {
            space == SupportSpace::Model
                && entries.get(*target).is_some_and(|entry| {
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
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
) -> BTreeSet<u32> {
    let mut pending: Vec<u32> = curves.into_iter().collect();
    let mut reached = BTreeSet::new();
    while let Some(sequence) = pending.pop() {
        if !reached.insert(sequence) {
            continue;
        }
        if let (Some(entry), Some(record)) = (entries.get(sequence), records.get(&sequence)) {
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
