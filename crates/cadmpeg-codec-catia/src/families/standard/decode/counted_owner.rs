// SPDX-License-Identifier: Apache-2.0
//! Counted-owner surface candidates from source-adjacent A5 chart sides.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::{annotations::AnnotationStorage, AnnotationBuilder};

use super::face_carriers::{bind_owned_carriers, CarrierOwner, StatedBounds};
use super::{has_unknown_surface, StandardConsolidatedSource};
use crate::families::b2::counted_owner_tail::CountedOwnerBounds;

pub(super) const CHART_PARAMETER_TOLERANCE: f64 = 1.0e-9;

pub(super) fn bind_counted_owner_surfaces(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder<impl AnnotationStorage>,
    source: StandardConsolidatedSource<'_>,
    face_bounds: &StatedBounds<'_>,
    budget: &WorkBudget,
    (carriers, refusal): (
        &[crate::families::a5a8::records::FreeformSurface],
        &mut crate::nurbs::LaneRefusals,
    ),
) -> Result<usize, CodecError> {
    if carriers.is_empty() || !has_unknown_surface(ir) {
        return Ok(0);
    }
    // The native decode reports the charts that do not read, on every route.
    let charts =
        crate::families::consolidated::a5_chart::a5_chart_boundaries(source.data, source.records)
            .0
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

#[cfg(test)]
mod tests {
    use super::{bind_counted_owner_surfaces, StatedBounds};
    use crate::face_family::FaceFamilies;
    use crate::families::standard::decode::StandardConsolidatedSource;
    use crate::wire::records::consolidated_records;
    use cadmpeg_core::decode::WorkBudget;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::AnnotationBuilder;

    fn chart_side(increment: u8, operand: u8, control: u8, scalars: &[f64]) -> Vec<u8> {
        let mut payload = vec![operand * 4 + 1, control];
        for value in scalars {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        let mut frame = vec![
            0xb2,
            3,
            0x18,
            u8::try_from(payload.len()).expect("short side"),
            increment * 4 + 1,
        ];
        frame.extend(payload);
        frame
    }

    #[test]
    fn bind_counted_owner_surfaces_marks_budget_exhausted_at_charge_limit() {
        let mut bytes = crate::test_support::test_a5a8::a5_surface_stream();
        bytes.extend(chart_side(2, 2, 0x15, &[1.0]));
        bytes.extend(chart_side(7, 9, 0x05, &[1.0, 1.0]));
        bytes.extend(chart_side(2, 11, 0x80, &[-0.5, 0.0, 0.5, 0.0]));
        bytes.extend(chart_side(7, 18, 0x00, &[-0.5, 0.5, 0.5, 1.0, -1.0, 0.0]));

        // Append a valid adjacent-face B2 counted owner with a 62-byte numeric tail.
        bytes.extend_from_slice(&[0xb2, 0x03, 0x5f, 0x04, 0x05, 0x82, 0x07, 0x0b, 0x03]);
        bytes.extend_from_slice(&[0xb2, 0x03, 0x30, 0x02, 0x05, 0x80, 0x01]);
        bytes.extend_from_slice(&[0xb2, 0x03, 0x37, 0x02, 0x05, 0x81, 0x05]);
        let mut tail = vec![0x86, 0x41, 1, 2, 0x0d];
        for value in [0.0_f64, -1.0, 2.0, 3.0] {
            tail.extend_from_slice(&value.to_le_bytes());
        }
        tail.push(1);
        for value in [-2.0_f32, 2.0, -3.0, 3.0, -4.0, 4.0] {
            tail.extend_from_slice(&value.to_le_bytes());
        }
        let mut payload = vec![
            0x8d, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x03, 0x05,
        ];
        payload.extend_from_slice(&tail);
        bytes.extend_from_slice(&[
            0xb2,
            0x03,
            0x62,
            u8::try_from(payload.len()).expect("len"),
            0x05,
        ]);
        bytes.extend_from_slice(&payload);

        let records = consolidated_records(&bytes);
        let mut ir = CadIr::empty();
        ir.geometry.surfaces.push(Surface::new(
            SurfaceId::mint("catia:test:unknown#0").expect("surf"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None }),
        ));
        let mut annotations = AnnotationBuilder::new();
        let budget = WorkBudget::new(0);
        let bound = crate::test_support::with_service_context(|ctx| {
            let mut refusal = crate::nurbs::LaneRefusals::new();
            let carriers = crate::families::a5a8::records::a5_surfaces_from_records(
                ctx,
                &bytes,
                &records,
                crate::families::a5a8::records::A5SurfaceScope::Standard,
                &mut refusal,
            )
            .expect("a5 carriers");
            bind_counted_owner_surfaces(
                ctx,
                &mut ir,
                &mut annotations,
                StandardConsolidatedSource {
                    data: &bytes,
                    records: &records,
                },
                &StatedBounds {
                    families: &FaceFamilies::default(),
                    of_rows: &[],
                },
                &budget,
                (&carriers, &mut refusal),
            )
            .expect("bind succeeds")
        });
        assert_eq!(bound, 0);
        assert!(budget.exhausted());
    }
}
