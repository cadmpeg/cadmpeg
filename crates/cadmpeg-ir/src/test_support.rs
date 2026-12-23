// SPDX-License-Identifier: Apache-2.0
//! Shared IR fixture builders for `#[cfg(test)]` suites.

use crate::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use crate::design::ids::FeatureId;
use crate::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use crate::ids::UnknownId;
use crate::process::technology::Technology;

/// Replace the surface of the cube's first face with an unknown surface,
/// optionally linking a preserved record, and return the face id and its
/// surface id. Leaves every loop/coedge/edge of the face intact.
pub(crate) fn make_first_face_surface_unknown(
    ir: &mut crate::CadIr,
    record: Option<UnknownId>,
) -> String {
    let face = &ir.geometry.faces[0];
    let surface_id = face.surface.as_str().to_owned();
    for s in &mut ir.geometry.surfaces {
        if s.id.as_str() == surface_id {
            s.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record });
            break;
        }
    }
    surface_id
}

/// A technology that states nothing.
pub(crate) fn empty_technology() -> Technology {
    Technology {
        feeds: std::collections::BTreeMap::new(),
        spindle: None,
        spindle_direction: None,
        coolant: None,
        stepover: None,
        stepdown: None,
        stock_to_leave_radial: None,
        stock_to_leave_axial: None,
        tolerance: None,
        cut_mode: None,
        stepdown_rule: None,
        stepover_rule: None,
        multiple_depths: None,
        finishing_stepdown: None,
        finishing_stepover: None,
        compensation: None,
        repeat_final_pass: None,
        closed_pass_overlap: None,
        corners: None,
        roughing_passes: None,
        finishing_passes: None,
        pass_transition: None,
        reduce_feed: None,
        pass_angle: None,
        roughing_pass_count: None,
        tabs: None,
        chamfer: None,
        jet_cut: None,
        rest: None,
        helix_rise: None,
        thread_hand: None,
        thread_depth: None,
        thread_infeed_angle: None,
        angular_stepover: None,
        axial_offset: None,
        intermediate_stepdown: None,
        stepdown_count: None,
        bottom_up: None,
        turning_side: None,
    }
}

pub(crate) mod admissibility;
pub(crate) mod depth;
pub(crate) mod edit;
pub(crate) mod evaluation_cycles;
pub(crate) mod evaluation_work;
pub(crate) mod nurbs;
pub(crate) mod round_trip;
pub(crate) mod sweep;
pub(crate) mod wire;

/// Run `run` in a decode session that admits `depth` levels of recursion.
pub(crate) fn with_depth_limit<T>(
    depth: u64,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |policy| policy.limits.max_recursion_depth = depth,
        run,
    )
}

/// A feature of `operation` that states nothing beside its identity.
pub(crate) fn bare_feature(id: FeatureId, operation: FeatureOperation) -> Feature {
    Feature {
        unstated: None,
        id,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation,
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: None,
    }
}
