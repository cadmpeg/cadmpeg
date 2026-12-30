// SPDX-License-Identifier: Apache-2.0
//! Phase visibility, design-option resolution, group exclusions, nesting
//! validation, and relative transform computation.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::transform::Transform;

use crate::space;

use super::{DesignOptionSetRecord, GroupRecord, LevelRecord, PlacementData};

/// Maximum nesting depth allowed for shared family instances, attached links,
/// and nested model groups before declaring a cycle.
// resource-cap: MAX_NESTING_DEPTH = 2
pub(crate) const MAX_NESTING_DEPTH: usize = 64;

/// Orthonormality and determinant tolerance for `GeoLocation.m_Trf`.
const SITE_ROTATION_TOL: f64 = 1.0e-6;

/// Tolerance above a building storey elevation (feet) used when assigning an
/// unassociated element to its storey.
pub(crate) const STOREY_SNAP_ABOVE_FEET: f64 = 0.33;

/// Phase lifecycle status relative to the active/export phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PhaseStatus {
    New,
    Existing,
    Demolished,
    Future,
}

impl PhaseStatus {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Existing => "existing",
            Self::Demolished => "demolished",
            Self::Future => "future",
        }
    }

    pub(crate) const fn is_visible(self) -> bool {
        matches!(self, Self::New | Self::Existing)
    }
}

/// Evaluates whether a non-spatial element exists in the active phase (the
/// last phase in `order`).
pub(crate) fn element_phase_status(
    order: &[u64],
    created_phase_id: Option<u64>,
    demolished_phase_id: Option<u64>,
) -> Option<PhaseStatus> {
    let active_idx = order.len().checked_sub(1)?;
    let created_id = created_phase_id?;
    let created_idx = order.iter().position(|&id| id == created_id)?;
    if created_idx > active_idx {
        return Some(PhaseStatus::Future);
    }
    if let Some(demolished_id) = demolished_phase_id {
        if let Some(demolished_idx) = order.iter().position(|&id| id == demolished_id) {
            if demolished_idx <= active_idx {
                return Some(PhaseStatus::Demolished);
            }
        }
    }
    if created_idx == active_idx {
        Some(PhaseStatus::New)
    } else {
        Some(PhaseStatus::Existing)
    }
}

/// Evaluates whether a room (`RoomElem`) is visible in the active phase.
///
/// Rooms compare `RoomElem.m_phaseId` directly against the active phase.
/// Rooms with an unset phase or a phase absent from `order` remain visible.
pub(crate) fn room_phase_visible(order: &[u64], room_phase_id: Option<u64>) -> bool {
    let Some(&active_id) = order.last() else {
        return true;
    };
    let Some(pid) = room_phase_id else {
        return true;
    };
    if !order.contains(&pid) {
        return true;
    }
    pid == active_id
}

/// Resolved state of all design option sets in the document.
#[derive(Debug, Default)]
pub(crate) struct ResolvedDesignOptions {
    pub(crate) primary_options: BTreeSet<u64>,
    pub(crate) non_primary_options: BTreeSet<u64>,
    pub(crate) unresolved_sets: Vec<u64>,
}

/// Classifies every design option into primary, non-primary, or unresolved.
pub(crate) fn resolve_design_options(
    sets: &BTreeMap<u64, DesignOptionSetRecord>,
) -> ResolvedDesignOptions {
    let mut out = ResolvedDesignOptions::default();
    for (&set_id, set) in sets {
        let Some(main_id) = set.main_option_id else {
            out.unresolved_sets.push(set_id);
            continue;
        };
        if !set.option_ids.is_empty() && !set.option_ids.contains(&main_id) {
            out.unresolved_sets.push(set_id);
            continue;
        }
        out.primary_options.insert(main_id);
        for &opt_id in &set.option_ids {
            if opt_id != main_id {
                out.non_primary_options.insert(opt_id);
            }
        }
    }
    out
}

/// Returns active (non-excluded, non-deleted, non-removed) member element IDs
/// for an `ElementGroup`.
pub(crate) fn active_group_members(group: &GroupRecord) -> Vec<u64> {
    let mut out = Vec::with_capacity(group.members.len());
    for (pos, &(member_id, member_index)) in group.members.iter().enumerate() {
        let Some(idx) = member_index.or_else(|| i64::try_from(pos).ok()) else {
            continue;
        };
        if group.excluded_indices.contains(&idx)
            || group.deleted_indices.contains(&idx)
            || group.removed_indices.contains(&idx)
        {
            continue;
        }
        out.push(member_id);
    }
    out
}

/// Validates parent-child nesting links, rejecting cycles and chains deeper
/// than [`MAX_NESTING_DEPTH`]. Returns `(accepted_parent_map, rejected_cycle_ids)`.
pub(crate) fn validate_nesting(
    candidate_parents: &BTreeMap<u64, u64>,
) -> (BTreeMap<u64, u64>, Vec<u64>) {
    let mut accepted = BTreeMap::new();
    let mut cycles = Vec::new();
    for (&child, &parent) in candidate_parents {
        let mut cur = parent;
        let mut ok = cur != child;
        if ok {
            let mut steps = 0_usize;
            while let Some(&next) = candidate_parents.get(&cur) {
                steps += 1;
                if next == child || steps >= MAX_NESTING_DEPTH {
                    ok = false;
                    break;
                }
                cur = next;
            }
        }
        if ok {
            accepted.insert(child, parent);
        } else {
            cycles.push(child);
        }
    }
    (accepted, cycles)
}

/// Computes `parent_world^-1 * child_world` so placing `child` under `parent`
/// yields `child_world` exactly once when transforms compose.
pub(crate) fn relative_transform(
    parent_world: Transform,
    child_world: Transform,
) -> Option<Transform> {
    let inv = space::inverse(parent_world)?;
    space::compose(inv, child_world)
}

/// Returns mutually confirmed nested shared `FamilyInstance` links
/// (`child_id -> outer_id`), rejecting cycles and one-sided references.
pub(crate) fn confirmed_nested_instances(
    placement: &PlacementData,
) -> (BTreeMap<u64, u64>, Vec<u64>, Vec<u64>) {
    let mut candidates = BTreeMap::new();
    let mut one_sided = Vec::new();
    for (&child_id, rec) in &placement.family_instances {
        let Some(outer_id) = rec.super_instance_id else {
            continue;
        };
        let Some(outer) = placement.family_instances.get(&outer_id) else {
            one_sided.push(child_id);
            continue;
        };
        if outer.sub_instance_ids.contains(&child_id) {
            candidates.insert(child_id, outer_id);
        } else {
            one_sided.push(child_id);
        }
    }
    let (accepted, cycles) = validate_nesting(&candidates);
    (accepted, one_sided, cycles)
}

/// Resolves the active site internal-origin offset in shared coordinates (feet)
/// and internal x-axis turn angle (radians) from `GeoLocation.m_Trf`
/// (`p_internal = M * p_shared + m_or`).
pub(crate) fn active_site_shared_pose(
    rows: [[f64; 3]; 3],
    origin_ft: [f64; 3],
) -> Option<([f64; 3], f64)> {
    if !rows.iter().flatten().all(|v| v.is_finite()) || !origin_ft.iter().all(|v| v.is_finite()) {
        return None;
    }
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    for (i, ri) in rows.iter().enumerate() {
        for (j, rj) in rows.iter().enumerate() {
            let want = if i == j { 1.0 } else { 0.0 };
            if (dot(*ri, *rj) - want).abs() > SITE_ROTATION_TOL {
                return None;
            }
        }
    }
    let det = rows[0][0] * (rows[1][1] * rows[2][2] - rows[1][2] * rows[2][1])
        - rows[0][1] * (rows[1][0] * rows[2][2] - rows[1][2] * rows[2][0])
        + rows[0][2] * (rows[1][0] * rows[2][1] - rows[1][1] * rows[2][0]);
    if (det - 1.0).abs() > SITE_ROTATION_TOL {
        return None;
    }
    // `-M^T * m_or` maps internal origin back into shared coordinates (feet).
    let pos = [0, 1, 2].map(|i| {
        let v =
            -(rows[0][i] * origin_ft[0] + rows[1][i] * origin_ft[1] + rows[2][i] * origin_ft[2]);
        if v == 0.0 {
            0.0
        } else {
            v
        }
    });
    let turn_rad = libm::atan2(rows[0][1], rows[0][0]);
    Some((pos, turn_rad))
}

/// Assigns an element without an explicit level to the highest building storey
/// at or below `z_ft + STOREY_SNAP_ABOVE_FEET`, falling back to the lowest
/// building storey (or any level when no level is flagged as a building storey).
pub(crate) fn fallback_level_for_elevation(
    levels: &BTreeMap<u64, LevelRecord>,
    z_ft: f64,
) -> Option<u64> {
    if !z_ft.is_finite() {
        return None;
    }
    let mut storey_candidates: Vec<(f64, u64)> = levels
        .values()
        .filter(|l| l.is_building_story == Some(true))
        .filter_map(|l| Some((l.elevation_ft?, l.id)))
        .collect();
    if storey_candidates.is_empty() {
        storey_candidates = levels
            .values()
            .filter_map(|l| Some((l.elevation_ft?, l.id)))
            .collect();
    }
    storey_candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let best_below = storey_candidates
        .iter()
        .rev()
        .find(|&&(elev, _)| elev <= z_ft + STOREY_SNAP_ABOVE_FEET)
        .map(|&(_, id)| id);
    best_below.or_else(|| storey_candidates.first().map(|&(_, id)| id))
}
