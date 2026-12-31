// SPDX-License-Identifier: Apache-2.0
//! Composite carrier dependency cycles.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::queries::body_reach::composite_cycles;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

pub(super) fn check(ir: &CadIr, findings: &mut Vec<Finding>) {
    for cycle in composite_cycles(&ir.geometry.curves) {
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
