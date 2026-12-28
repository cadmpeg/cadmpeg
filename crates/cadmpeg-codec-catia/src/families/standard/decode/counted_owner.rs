// SPDX-License-Identifier: Apache-2.0
//! Counted-owner surface candidates from source-adjacent A5 chart sides.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{annotations::AnnotationStorage, AnnotationBuilder};

use super::face_carriers::{bind_owned_carriers, CarrierOwner};
use super::{has_unknown_surface, StandardConsolidatedSource};
use crate::families::b2::counted_owner_tail::CountedOwnerBounds;
use crate::families::standard::records::StandardFaceBounds;

pub(super) const CHART_PARAMETER_TOLERANCE: f64 = 1.0e-9;

pub(super) fn bind_counted_owner_surfaces(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    source: StandardConsolidatedSource<'_>,
    face_bounds: &[Option<StandardFaceBounds>],
    budget: &WorkBudget,
    carriers: &[crate::families::a5a8::records::FreeformSurface],
) -> Result<usize, CodecError> {
    if carriers.is_empty() || !has_unknown_surface(ir) {
        return Ok(0);
    }
    let charts =
        crate::families::consolidated::a5_chart::a5_chart_boundaries(source.data, source.records)
            .into_iter()
            .filter(|chart| {
                chart
                    .sides
                    .iter()
                    .map(|side| side.pos)
                    .collect::<HashSet<_>>()
                    .len()
                    == 4
            })
            .collect::<Vec<_>>();
    let owners = crate::families::b2::records::b2_adjacent_face_counted_owners_from_records(
        source.data,
        source.records,
    )
    .into_iter()
    .filter_map(|relation| {
        let bounds = relation
            .owner
            .tail
            .numeric_bounds(relation.owner.references.len())?;
        Some((relation.owner.source_index, bounds))
    })
    .collect::<Vec<_>>();
    if charts.is_empty() || owners.is_empty() {
        return Ok(0);
    }
    let carrier_indices = carriers
        .iter()
        .enumerate()
        .map(|(index, carrier)| (carrier.pos, index))
        .collect::<HashMap<_, _>>();
    let mut owner_carriers = Vec::new();
    for (source_index, owner) in &owners {
        let mut candidates = Vec::new();
        for chart in &charts {
            if !budget.charge() {
                return Ok(0);
            }
            if chart.source_index != *source_index || !chart_matches_owner(chart.bounds, *owner) {
                continue;
            }
            if let Some(&index) = carrier_indices.get(&chart.carrier_pos) {
                candidates.push(index);
            }
        }
        owner_carriers.push(CarrierOwner {
            bounds: owner.bounds,
            carriers: candidates,
        });
    }
    bind_owned_carriers(
        ctx,
        ir,
        annotations,
        face_bounds,
        &owner_carriers,
        carriers,
        budget,
    )
}

fn chart_matches_owner(chart: [[f64; 2]; 2], owner: CountedOwnerBounds) -> bool {
    (0..2).all(|axis| {
        [
            (chart[axis][0], owner.lower[axis]),
            (chart[axis][1], owner.upper[axis]),
        ]
        .into_iter()
        .all(|(a, b)| (a - b).abs() <= CHART_PARAMETER_TOLERANCE * a.abs().max(b.abs()).max(1.0))
    })
}
