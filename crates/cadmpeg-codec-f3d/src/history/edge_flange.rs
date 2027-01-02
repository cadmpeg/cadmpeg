// SPDX-License-Identifier: Apache-2.0

use super::added_cylinders::{coaxial_radii, parallel_directions, AddedCylinders};
use super::edge_operand_history::historical_edge_axis;
use super::topology_cache::TopologyQueryCache;
use cadmpeg_f3d_native::history_records::{AsmHistoricalCylinder, AsmHistory};
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::{math::Vector3, scalar::PositiveLength};

const PAIR_THICKNESS_REL_TOLERANCE: f64 = 1.0e-7;
const COMMON_RADIUS_REL_TOLERANCE: f64 = 1.0e-7;

pub(super) fn inside_radius_for_scope(
    scope: &DesignParameterScope,
    edge_slots: [i64; 2],
    thickness: f64,
    histories: &[AsmHistory],
) -> Option<PositiveLength> {
    let added = AddedCylinders::of_scope(scope, histories)?;
    let mut contexts = TopologyQueryCache::default();
    let axes = [
        historical_edge_axis(edge_slots[0], &added.before, &mut contexts)?.1,
        historical_edge_axis(edge_slots[1], &added.before, &mut contexts)?.1,
    ];
    common_inside_radius(added.iter(), axes, thickness)
}

fn common_inside_radius<'a>(
    cylinders: impl Iterator<Item = &'a AsmHistoricalCylinder>,
    axes: [Vector3; 2],
    thickness: f64,
) -> Option<PositiveLength> {
    if !thickness.is_finite() || thickness <= 0.0 || parallel_directions(axes[0], axes[1]) {
        return None;
    }
    let mut pairs: [[Option<&AsmHistoricalCylinder>; 2]; 2] = [[None; 2]; 2];
    for cylinder in cylinders {
        let matches = axes.map(|axis| parallel_directions(axis, cylinder.axis));
        let ordinal = match matches {
            [true, false] => 0,
            [false, true] => 1,
            _ => return None,
        };
        let pair = pairs.get_mut(ordinal)?;
        let slot = pair.iter_mut().find(|slot| slot.is_none())?;
        *slot = Some(cylinder);
    }
    let mut common: Option<f64> = None;
    for pair in pairs {
        let [Some(first), Some(second)] = pair else {
            return None;
        };
        let [inner, outer] = coaxial_radii(first, second)?;
        if inner == 0.0 {
            return None;
        }
        let thickness_tolerance = PAIR_THICKNESS_REL_TOLERANCE * (1.0 + outer.abs() + thickness);
        if ((outer - inner) - thickness).abs() > thickness_tolerance {
            return None;
        }
        if let Some(previous) = common {
            let radius_tolerance = COMMON_RADIUS_REL_TOLERANCE * (1.0 + inner.abs());
            if f64::abs(previous - inner) > radius_tolerance {
                return None;
            }
        } else {
            common = Some(inner);
        }
    }
    PositiveLength::new(common?)
}

#[cfg(test)]
mod tests;
