// SPDX-License-Identifier: Apache-2.0
//! Hem gap length forms.

use super::added_cylinders::{coaxial_radii, parallel_directions, AddedCylinders};
use super::cache::SnapshotCache;
use super::edge_operand_history::historical_edge_axis;
use super::EPS_HISTORY_HEM_GAP_LENGTH_FORM_E7;
use crate::history_records::{AsmHistoricalCylinder, AsmHistory};
use crate::records::feature::sheet_metal::DesignHemGapForm;

/// Distinguish Flat and Open Hem forms from the inserted coaxial bend carriers.
/// Where the edge of the hem has no axis, every inserted cylinder is a
/// candidate.
pub(super) fn hem_gap_length_form_for_scope(
    scope: &crate::records::feature::scope::DesignParameterScope,
    edge_slot: i64,
    histories: &[AsmHistory],
) -> Option<DesignHemGapForm> {
    let added = AddedCylinders::of_scope(scope, histories)?;
    let edge_direction =
        historical_edge_axis(edge_slot, &added.before, &mut SnapshotCache::default())
            .map(|(_, direction)| direction);
    hem_gap_length_form(added.iter().filter(|cylinder| {
        edge_direction.is_none_or(|direction| parallel_directions(direction, cylinder.axis))
    }))
}

pub(super) fn hem_gap_length_form<'a>(
    mut cylinders: impl Iterator<Item = &'a AsmHistoricalCylinder>,
) -> Option<DesignHemGapForm> {
    let (Some(first), Some(second), None) = (cylinders.next(), cylinders.next(), cylinders.next())
    else {
        return None;
    };
    let [inner, outer] = coaxial_radii(first, second)?;
    let thickness = outer - inner;
    let tolerance = EPS_HISTORY_HEM_GAP_LENGTH_FORM_E7 * (1.0 + outer.abs() + inner.abs());
    if (2.0 * inner - thickness).abs() <= tolerance {
        Some(DesignHemGapForm::Open)
    } else if 2.0 * inner < thickness - tolerance {
        Some(DesignHemGapForm::Flat)
    } else {
        None
    }
}
