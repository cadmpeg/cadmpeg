// SPDX-License-Identifier: Apache-2.0
//! The bend cylinders that a sheet-metal feature adds to the model.

use cadmpeg_f3d_native::history_records::states::scope_state_pair;
use cadmpeg_f3d_native::history_records::{
    same_axis_line, AsmHistoricalCylinder, AsmHistoricalTopology, AsmHistory,
};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;
use std::sync::Arc;

/// Sine bound matching cosine tolerance `1e-7`: `sqrt(eps * (2 - eps))`.
const PARALLEL_DIRECTION_SINE: f64 = 4.472_135_843_196_179e-4;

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
        let (history, state, previous) = scope_state_pair(scope, histories)?;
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

pub(super) fn coaxial_radii(
    first: &AsmHistoricalCylinder,
    second: &AsmHistoricalCylinder,
) -> Option<[f64; 2]> {
    let inner = first.radius.min(second.radius);
    let outer = first.radius.max(second.radius);
    (same_axis_line(first.axis_line()?, second.axis_line()?)
        && first.radius.is_finite()
        && second.radius.is_finite()
        && inner >= 0.0
        && outer > inner)
        .then_some([inner, outer])
}

pub(super) fn parallel_directions(left: Vector3, right: Vector3) -> bool {
    let (Some(left), Some(right)) = (
        UnitVector3::normalized(left),
        UnitVector3::normalized(right),
    ) else {
        return false;
    };
    parallel::directions(left, right, PARALLEL_DIRECTION_SINE).is_some()
}
