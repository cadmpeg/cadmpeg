// SPDX-License-Identifier: Apache-2.0
//! Composite carrier dependency cycles.

use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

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
            cadmpeg_ir::rule!(
                "topology.composite-curve-graph-contains-cycle",
                "composite curve graph contains a cycle"
            ),
        );
    }
}

#[cfg(test)]
mod tests;
