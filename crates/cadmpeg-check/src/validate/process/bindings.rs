// SPDX-License-Identifier: Apache-2.0
//! Bindings (§5.14, §7.7): every `Choice`'s parameters, every `ParamRef`,
//! and the dependencies among process parameters.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::graph::keyed_cycles;

use super::walk::Walked;
use cadmpeg_ir::design::dimension::{ParamRef, ParameterRef, RefTarget};
use cadmpeg_ir::queries::process::ProcessRecords;
use cadmpeg_ir::report::check::Finding;

pub(super) fn check_bindings(
    records: &ProcessRecords<'_>,
    walked: &[Walked<'_>],
    findings: &mut Vec<Finding>,
) {
    let mut graph: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for record in walked {
        let id = record.id;
        if let Some(error) = &record.found.error {
            super::error(
                findings,
                id,
                cadmpeg_ir::rule!(
                    "process.record-cannot-be-walked",
                    "record cannot be walked: {error}"
                ),
            );
        }
        for choice in &record.found.choices {
            let at = super::walk::format_at(&choice.at);
            for parameter in &choice.parameters {
                if !records.parameters.contains_key(parameter.as_str()) {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!(
                            "process.choice-names-no-process-parameter",
                            "`Choice` at {at} names {parameter}, which is no process parameter"
                        ),
                    );
                }
            }
            if choice.parameters.is_empty() && !choice.has_value {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "process.choice-names-no-parameter-states-no",
                        "`Choice` at {at} names no parameter and states no value"
                    ),
                );
            }
        }
        // A process parameter's references are its expression's, which the
        // design layer's expression rules resolve (§5.13); only its
        // dependencies are read here.
        let expression = record.arena == "parameters";
        for (at, reference) in &record.found.references {
            let at = super::walk::format_at(at);
            if expression {
                if let ParamRef::Process(parameter) = reference {
                    graph.entry(id).or_default().insert(parameter.as_str());
                }
                continue;
            }
            match reference {
                ParamRef::Process(parameter) => {
                    if !records.has_parameter(parameter) {
                        super::error(
                            findings,
                            id,
                            cadmpeg_ir::rule!(
                                "process.reference-names-no-process-parameter",
                                "reference at {at} names {}, which is no process parameter",
                                parameter.as_str()
                            ),
                        );
                    }
                }
                ParamRef::Design(ParameterRef {
                    target: RefTarget::Parameter(parameter),
                    ..
                }) => {
                    let exists = records.design.parameters.contains_key(parameter.as_str());
                    if !exists {
                        super::error(
                            findings,
                            id,
                            cadmpeg_ir::rule!(
                                "process.reference-names-no-design-parameter",
                                "reference at {at} names {}, which is no design parameter",
                                parameter.as_str()
                            ),
                        );
                    }
                }
                ParamRef::Design(ParameterRef {
                    target: RefTarget::External { definition, .. },
                    ..
                }) => {
                    if !records.design.definitions.contains_key(definition.as_str()) {
                        super::error(
                            findings,
                            id,
                            cadmpeg_ir::rule!("process.reference-names-parameter-no-product-definition", 
                                "reference at {at} names a parameter of {}, which is no product definition",
                                definition.as_str()
                            ),
                        );
                    }
                }
            }
        }
    }
    for id in keyed_cycles(graph).members() {
        super::warning(
            findings,
            id,
            cadmpeg_ir::rule!(
                "process.process-parameter-depends-itself-through-expression",
                "process parameter depends on itself through its expression"
            ),
        );
    }
}

#[cfg(test)]
mod tests;
