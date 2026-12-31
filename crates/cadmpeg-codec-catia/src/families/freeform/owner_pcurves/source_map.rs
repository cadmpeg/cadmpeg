// SPDX-License-Identifier: Apache-2.0
//! Model-space fit bounds selected by an edge's complete parameter map.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::families::b2::records::B2EdgeNode;
use crate::families::consolidated::allocation::AllocationJournal;
use crate::families::consolidated::parameter_representation::class25_representations;
use crate::families::consolidated::records::class25::{self, Class25Accuracy};
use crate::wire::bytes::AllocationReference;
use crate::wire::records::SourceExtent;

use cadmpeg_ir::geometry::legacy_cache::FitTolerance;

#[derive(Clone, Copy)]
pub(super) struct Selection {
    pub(super) representations: [usize; 2],
    pub(super) selected: usize,
    pub(super) range: [f64; 2],
}

pub(super) fn fit_tolerance(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    journal: &AllocationJournal<'_>,
    node_index: usize,
    node: &B2EdgeNode,
    selection: Selection,
) -> Option<FitTolerance> {
    let curve = AllocationReference {
        value: node.curve_ref,
        encoding: node.reference_encodings[0],
    };
    let record = journal
        .resolve_reference(node_index, curve)
        .filter(|record| class25::is_class25_record(record))?;
    let origin = journal.index(record.source_index(), record.source_range().start)?;
    let payload = record.payload_bytes(data, sources)?;
    let map = class25::parse(&payload)?;
    let fit_tolerance = match map.accuracy {
        Class25Accuracy::Fitted { fit_tolerance, .. } => fit_tolerance.get(),
        Class25Accuracy::Elided { .. } => 0.0,
    };
    let representations = class25_representations(journal, origin, &map);
    let mut resolved = [0; 2];
    for (slot, representation) in resolved
        .iter_mut()
        .zip([representations.target, representations.source])
    {
        let representation = representation?;
        *slot = journal.index(
            representation.source_index(),
            representation.source_range().start,
        )?;
    }
    if resolved[0] == resolved[1] {
        return None;
    }
    let selected = resolved
        .iter()
        .position(|index| *index == selection.selected)?;
    let mut expected = selection.representations;
    expected.sort_unstable();
    resolved.sort_unstable();
    let range = [map.target_range, map.source.range()?][selected];
    (resolved == expected && range.endpoints() == selection.range)
        .then(|| FitTolerance::try_new(fit_tolerance).ok())
        .flatten()
}
