// SPDX-License-Identifier: Apache-2.0
//! Cable routes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::error;
use super::selections::check_path;
use cadmpeg_ir::design::route::CableRoute;
use cadmpeg_ir::queries::design::DesignRecords;
use cadmpeg_ir::report::check::Finding;

pub(super) fn check(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let moved = index.moved_occurrences();
    for route in &index.ir.design.cable_routes {
        let id = route.id.as_str();
        for anchor in &route.anchors {
            let scope = Some(route.scope.as_str());
            check_path(index, scope, &anchor.path, moved, id, findings);
        }
        if route.anchors.len() < 2 {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.cable-route-fewer-two-anchors",
                    "a cable route passes fewer than two anchors"
                ),
            );
            continue;
        }
        if let Some(defect) = count_defect(route) {
            error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "design.cable-route-list-disagrees-anchors",
                    "a cable route with {} anchors states {defect}",
                    route.anchors.len()
                ),
            );
        }
    }
}

fn count_defect(route: &CableRoute) -> Option<String> {
    let anchors = route.anchors.len();
    let lengths = route.span_lengths.len();
    if lengths != 0 && lengths.checked_add(1_usize) != Some(anchors) {
        return Some(format!("{lengths} span lengths"));
    }
    let installed = route.installed.as_ref()?;
    if installed.spans.len().checked_add(1_usize) != Some(anchors) {
        return Some(format!("{} installed spans", installed.spans.len()));
    }
    if installed.anchors.len() != anchors {
        return Some(format!("{} installed anchors", installed.anchors.len()));
    }
    let directions = installed.directions.len();
    (directions != 0 && directions != anchors).then(|| format!("{directions} installed directions"))
}

#[cfg(test)]
mod tests {
    use crate::validate::design::fixture::{assert_finding, assert_no_finding, with_scope_records};

    /// Part 10: a route has one span between each two consecutive anchors.
    #[test]
    fn a_route_states_one_span_per_pair_of_anchors() {
        let ir = with_scope_records();
        assert_no_finding(&ir, "design.cable-route-fewer-two-anchors");
        assert_no_finding(&ir, "design.cable-route-list-disagrees-anchors");

        let mut lengths = ir.clone();
        let route = &mut lengths.design.cable_routes[0];
        route.span_lengths.push(route.span_lengths[0]);
        assert_finding(&lengths, "design.cable-route-list-disagrees-anchors");

        let mut installed = ir.clone();
        let cable = installed.design.cable_routes[0].installed.as_mut();
        cable.unwrap().directions.pop();
        assert_finding(&installed, "design.cable-route-list-disagrees-anchors");

        let mut single = ir;
        single.design.cable_routes[0].anchors.pop();
        assert_finding(&single, "design.cable-route-fewer-two-anchors");
    }
}
