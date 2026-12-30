// SPDX-License-Identifier: Apache-2.0
//! Stored termination precedes the span of surviving generated faces.

use crate::container::ContainerScan;
use crate::decode::operation::{Extrude, ExtrudeExtent, Travel};
use crate::feature::dimensions::sweep_depth;
use crate::feature::rows::linear::{depth_choice, is_linear, DepthChoice};
use cadmpeg_ir::scalar::NonZeroLength;

use super::planes::end_cap_travel;

const EPS_DEPTH_AGREEMENT: f64 = 1.0e-9;

pub(in crate::decode) fn with_stored_extent(
    scan: &ContainerScan,
    feature_id: u32,
    mut extrude: Extrude,
) -> Extrude {
    if !is_linear(&scan.features.rows, feature_id) {
        return extrude;
    }
    let Some(choice) = depth_choice(&scan.features.rows, feature_id) else {
        extrude.extent = None;
        extrude.measured_from_section = false;
        return extrude;
    };
    let depth = sweep_depth(&scan.features.dimensions, feature_id)
        .and_then(|depth| NonZeroLength::new(depth.get()));
    let stated = match choice {
        DepthChoice::Blind => depth.map(ExtrudeExtent::OneSided),
        DepthChoice::Symmetric => depth.map(ExtrudeExtent::Symmetric),
        DepthChoice::ThroughAll => Some(ExtrudeExtent::ThroughAll),
    };
    let contradicted = extrude.extent.is_some_and(|measured| {
        !total_length(measured)
            .zip(depth)
            .is_some_and(|(length, depth)| {
                (length - depth.get()).abs() <= EPS_DEPTH_AGREEMENT * depth.get().max(1.0)
            })
    });
    if choice != DepthChoice::ThroughAll && contradicted {
        extrude.travel = Travel::Unread;
    }
    if let Some(direction) = depth.and_then(|depth| match choice {
        DepthChoice::Blind => end_cap_travel(scan, feature_id, depth.get(), false),
        DepthChoice::Symmetric => end_cap_travel(scan, feature_id, depth.get() * 0.5, true),
        DepthChoice::ThroughAll => None,
    }) {
        extrude.travel = Travel::new(direction);
    }
    extrude.extent = stated;
    extrude.measured_from_section = true;
    extrude
}

fn total_length(extent: ExtrudeExtent) -> Option<f64> {
    match extent {
        ExtrudeExtent::OneSided(length) | ExtrudeExtent::Symmetric(length) => Some(length.get()),
        ExtrudeExtent::TwoSided { first, second } => {
            let total = first.get() + second.get();
            total.is_finite().then_some(total)
        }
        ExtrudeExtent::ThroughAll => None,
    }
}

#[cfg(test)]
mod tests;
