// SPDX-License-Identifier: Apache-2.0
//! Reconcile a stored hole placement with its generated axis.

use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::NonZeroLength;

use super::super::operation::{Hole, HoleExtent, HolePlacement};
use super::super::sketch::equations_coordinate::approximately_equal;
use crate::container::ContainerScan;
use crate::decode::feature_history::outputs::has_rejected_state;
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::hole_places::HolePlace;
use crate::loss::CreoLossCode;
use crate::vecmath::{add, dot, normalize, scale, sub};

fn same_point(first: [f64; 3], second: [f64; 3]) -> bool {
    first
        .into_iter()
        .zip(second)
        .all(|(first, second)| approximately_equal(first, second))
}

fn on_axis(found: &HolePlacement, stored: &HolePlace) -> bool {
    let (position, axis) = match found {
        HolePlacement::Directed {
            position,
            direction,
        } => (*position, *direction),
        HolePlacement::Axis { origin, axis } => (*origin, *axis),
    };
    let Some(axis) = normalize(Vector3::from(axis).into()) else {
        return false;
    };
    let direction = Vector3::from(stored.direction).into();
    let between = sub(position.get().into(), stored.position.get().into());
    let foot = add(
        stored.position.get().into(),
        scale(direction, dot(between, direction)),
    );
    approximately_equal(dot(axis, direction).abs(), 1.0) && same_point(position.get().into(), foot)
}

/// The depth from the stored start to the far end of the bore that was measured
/// from `position` along `direction`.
fn depth_from_start(
    depth: NonZeroLength,
    position: [f64; 3],
    direction: [f64; 3],
    stored: &HolePlace,
) -> Option<NonZeroLength> {
    let length = depth.get().abs();
    let start = stored.position.get().into();
    let sense = Vector3::from(stored.direction).into();
    let along = |end| dot(sub(end, start), sense);
    let far = along(position).max(along(add(position, scale(direction, length))));
    if approximately_equal(far, length) {
        return Some(depth);
    }
    NonZeroLength::new(far).filter(|_| far > 0.0 && !approximately_equal(far, 0.0))
}

fn apply(hole: &mut Hole, stored: &HolePlace) -> Option<CreoLossCode> {
    let agrees = match hole.placements.as_slice() {
        [] => true,
        [found] => on_axis(found, stored),
        _ => false,
    };
    if !agrees {
        return Some(CreoLossCode::FeatureHolePlacementConflict);
    }
    let mut dropped = false;
    // A depth without a start is a length of its own; only a directed bore was
    // measured from the start that the stored one replaces.
    if let [HolePlacement::Directed {
        position,
        direction,
    }] = hole.placements.as_slice()
    {
        let position = position.get().into();
        let direction = normalize(Vector3::from(*direction).into());
        if !same_point(position, stored.position.get().into()) {
            dropped |= hole.entry.take().is_some();
        }
        if let Some(depth) = hole.depth.take() {
            let previous = Some(depth);
            hole.depth = direction
                .and_then(|direction| depth_from_start(depth, position, direction, stored));
            dropped |= hole.depth.is_none();
            if hole.depth != previous && hole.extent != HoleExtent::ThroughAll {
                hole.extent = HoleExtent::Measured;
            }
        }
    }
    hole.placements = vec![HolePlacement::Directed {
        position: stored.position,
        direction: stored.direction,
    }];
    hole.direction_from_axis = false;
    dropped.then_some(CreoLossCode::FeatureHoleStartOperandsUnread)
}

pub(in crate::decode) fn with_stored_placement(
    scan: &ContainerScan<'_>,
    carriers: &SourceUnitCarriers,
    feature_id: u32,
    mut hole: Hole,
) -> Hole {
    if !scan.features.ids.contains(&feature_id)
        || has_rejected_state(scan, feature_id)
        || !scan
            .surfaces
            .rows
            .iter()
            .any(|row| row.feature_id == feature_id)
    {
        return hole;
    }
    let stored = cadmpeg_core::decode::exactly_one(
        scan.features
            .hole_places
            .iter()
            .filter(|place| place.feature_id == feature_id),
    );
    if let Some(code) = stored.and_then(|stored| apply(&mut hole, stored)) {
        let detail = match code {
            CreoLossCode::FeatureHolePlacementConflict => "stored placement and generated axis disagree; generated placement retained",
            _ => "the stored start is not the generated one; an entry face or a depth that belongs to the generated start is left out",
        };
        carriers.push_loss(
            code.note(format!("Hole feature {feature_id}: {detail}"))
                .with_entity(crate::identity::text(
                    &crate::identity::MODEL_FEATURE,
                    feature_id,
                )),
        );
    }
    hole
}

#[cfg(test)]
mod tests;
