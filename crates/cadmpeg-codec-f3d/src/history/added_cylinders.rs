// SPDX-License-Identifier: Apache-2.0
//! The bend cylinders that a sheet-metal feature adds to the model.

use super::EPS_HISTORY_PARALLEL_DIRECTIONS_E7;
use crate::history_records::states::{
    effective_scope_previous_history_state_id, unique_history_state_pair,
};
use crate::history_records::{
    same_axis_line, AsmHistoricalCylinder, AsmHistoricalTopology, AsmHistory,
};
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::math::Vector3;
use std::sync::Arc;

/// The states before and after one feature, for the cylinders it adds.
pub(super) struct AddedCylinders<'a> {
    pub(super) before: Arc<AsmHistoricalTopology>,
    after: Arc<AsmHistoricalTopology>,
    inserted_surfaces: &'a [i64],
}

impl<'a> AddedCylinders<'a> {
    pub(super) fn of_scope(
        scope: &DesignParameterScope,
        histories: &'a [AsmHistory],
    ) -> Option<Self> {
        let (history, state, previous) = unique_history_state_pair(
            histories,
            scope.history_state_id()?,
            effective_scope_previous_history_state_id(scope, histories)?,
        )?;
        Some(Self {
            before: history.topology(previous)?,
            after: history.topology(state)?,
            inserted_surfaces: &state.transition.as_ref()?.topology.surfaces.inserted,
        })
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &AsmHistoricalCylinder> {
        self.after
            .surface_cylinders
            .iter()
            .filter(|cylinder| self.inserted_surfaces.contains(&cylinder.surface))
    }
}

/// The inner and the outer radius of two cylinders about one axis line. The
/// inner radius can be zero.
pub(super) fn coaxial_radii(
    first: &AsmHistoricalCylinder,
    second: &AsmHistoricalCylinder,
) -> Option<[f64; 2]> {
    let inner = first.radius.min(second.radius);
    let outer = first.radius.max(second.radius);
    (same_axis_line((first.origin, first.axis), (second.origin, second.axis))
        && first.radius.is_finite()
        && second.radius.is_finite()
        && inner >= 0.0
        && outer > inner)
        .then_some([inner, outer])
}

pub(super) fn parallel_directions(left: Vector3, right: Vector3) -> bool {
    let left_length = left.norm();
    let right_length = right.norm();
    if !(left_length.is_finite()
        && left_length > 0.0
        && right_length.is_finite()
        && right_length > 0.0)
    {
        return false;
    }
    let dot = left
        .scale(1.0 / left_length)
        .dot(right.scale(1.0 / right_length));
    dot.is_finite() && (dot.abs() - 1.0).abs() <= EPS_HISTORY_PARALLEL_DIRECTIONS_E7
}
