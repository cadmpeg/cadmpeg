// SPDX-License-Identifier: Apache-2.0
//! Setups, order, and programs (§7.1, §7.2, §7.3): every operation's setup,
//! modifier inputs, program steps, and stock taken from a previous setup.

use std::collections::BTreeSet;

use cadmpeg_core::graph::keyed_cycles;

use cadmpeg_ir::design::ids::OperationId;
use cadmpeg_ir::process::operation::OperationKind;
use cadmpeg_ir::process::stock::StockRule;
use cadmpeg_ir::queries::process::{program_targets, ProcessRecords, ProgramTarget};
use cadmpeg_ir::report::check::Finding;

pub(super) fn check_order(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    check_membership(records, findings);
    check_inputs(records, findings);
    check_programs(records, findings);
    check_previous_setups(records, findings);
}

/// Every operation is in exactly one setup: one listing in that setup's
/// steps, or an input of a modifier in that setup (§7.1).
fn check_membership(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    for (&operation, listings) in &records.listings {
        if !records.operations.contains_key(operation) {
            for setup in listings {
                super::error(
                    findings,
                    setup,
                    cadmpeg_ir::rule!(
                        "process.setup-step-names-no-operation",
                        "setup step names {operation}, which is no operation"
                    ),
                );
            }
        }
        if listings.len() > 1 {
            super::error(
                findings,
                operation,
                cadmpeg_ir::rule!(
                    "process.operation-listed-times-setup-steps-one",
                    "operation is listed {} times in setup steps; it is one step of one setup",
                    listings.len()
                ),
            );
        }
    }
    for operation in &records.ir.process.operations {
        let id = operation.id.as_str();
        match records.memberships.get(id).map(BTreeSet::len) {
            None | Some(0) => super::error(
                findings,
                id,
                cadmpeg_ir::rule!("process.operation-no-setup-no-setup-steps", 
                    "operation is in no setup: no setup's steps list it and no modifier in a setup takes it"
                ),
            ),
            Some(1) => {}
            Some(_) => {
                let setups: Vec<&str> = records.memberships[id].iter().copied().collect();
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("process.operation-setups-exactly-one", 
                        "operation is in setups {}; it is in exactly one",
                        setups.join(", ")
                    ),
                );
            }
        }
    }
}

/// Modifier inputs are nonempty, name operations, and form no cycle (§7.3).
fn check_inputs(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    let mut graph = Vec::new();
    for operation in &records.ir.process.operations {
        let OperationKind::Modifier { inputs, .. } = &operation.kind else {
            continue;
        };
        let id = operation.id.as_str();
        if inputs.is_empty() {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!("process.modifier-takes-no-input", "modifier takes no input"),
            );
        }
        for input in inputs {
            if !records.operations.contains_key(input.as_str()) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "process.modifier-input-no-operation",
                        "modifier input {} is no operation",
                        input.as_str()
                    ),
                );
            }
        }
        graph.push((id, inputs.iter().map(OperationId::as_str)));
    }
    for id in keyed_cycles(graph).members() {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.operation-own-input-through-modifier-inputs",
                "operation is its own input through modifier inputs"
            ),
        );
    }
}

/// Every program step names an existing setup or operation (§7.1).
fn check_programs(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    for program in &records.ir.process.programs {
        for target in program_targets(&program.steps) {
            let (exists, what, id) = match target {
                ProgramTarget::Setup(setup) => (
                    records.setups.contains_key(setup.as_str()),
                    "setup",
                    setup.as_str(),
                ),
                ProgramTarget::Operation(operation) => (
                    records.operations.contains_key(operation),
                    "operation",
                    operation,
                ),
            };
            if !exists {
                super::error(
                    findings,
                    program.id.as_str(),
                    cadmpeg_ir::rule!(
                        "process.program-step-names-no",
                        "program step names {id}, which is no {what}"
                    ),
                );
            }
        }
    }
}

/// `PreviousSetup` names an existing setup other than its own, and those
/// references form no cycle (§7.2).
fn check_previous_setups(records: &ProcessRecords<'_>, findings: &mut Vec<Finding>) {
    let mut graph = Vec::new();
    for setup in &records.ir.process.setups {
        let id = setup.id.as_str();
        let Some(StockRule::PreviousSetup(previous)) =
            setup.stock.as_ref().and_then(|stock| stock.value.as_ref())
        else {
            continue;
        };
        let previous = previous.as_str();
        if previous == id {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.setup-takes-stock-itself",
                    "setup takes its stock from itself"
                ),
            );
            continue;
        }
        if !records.setups.contains_key(previous) {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.setup-takes-stock-no-setup",
                    "setup takes its stock from {previous}, which is no setup"
                ),
            );
        }
        graph.push((id, [previous]));
    }
    for id in keyed_cycles(graph).members() {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.setup-takes-stock-itself-through-previous",
                "setup takes its stock from itself through previous setups"
            ),
        );
    }
}

#[cfg(test)]
mod tests;
