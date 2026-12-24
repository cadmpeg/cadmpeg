// SPDX-License-Identifier: Apache-2.0
//! Composite carrier dependency cycles.

use crate::document::CadIr;
use crate::geometry::{CurveGeometry, SolvedCurveGeometry};
use crate::report::{
    check::{Check, Finding},
    Severity,
};
use cadmpeg_core::graph::keyed_cycles;

pub(super) fn check(ir: &CadIr, findings: &mut Vec<Finding>) {
    let composites = ir.geometry.curves.iter().filter_map(|curve| {
        let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) =
            &curve.geometry
        else {
            return None;
        };
        let joined = segments.iter().map(|segment| segment.curve.as_str());
        Some((curve.id.as_str(), joined))
    });
    for cycle in keyed_cycles(composites).sets {
        crate::validate::record_related_finding(
            findings,
            Check::ReferentialIntegrity,
            Severity::Error,
            cycle[0],
            &cycle[1..],
            crate::rule!(
                "topology.composite-curve-graph-contains-cycle",
                "composite curve graph contains a cycle"
            ),
        );
    }
}

#[cfg(test)]
mod tests;
