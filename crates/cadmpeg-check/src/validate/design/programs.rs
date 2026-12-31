// SPDX-License-Identifier: Apache-2.0
//! Parameter programs (§5.14): owners, stages, and the parameters each
//! program assigns.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::parameter::ParameterDefinition;
use cadmpeg_ir::design::program::{ParameterProgram, ProgramBody, Statement};
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};
use cadmpeg_ir::report::check::Finding;

pub(super) fn check_programs(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &index.ir.design;
    let mut programs: BTreeMap<&str, &ParameterProgram> = BTreeMap::new();
    for program in &design.programs {
        programs.entry(program.id.as_str()).or_insert(program);
    }
    let mut assigned: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for parameter in &design.parameters {
        if let ParameterDefinition::Assigned(program) = &parameter.definition {
            if programs.contains_key(program.as_str()) {
                assigned
                    .entry(program.as_str())
                    .or_default()
                    .push(parameter.id.as_str());
            } else {
                super::missing_record(
                    findings,
                    parameter.id.as_str(),
                    program.as_str(),
                    cadmpeg_ir::rule!(
                        "design.parameter-assigned-no-program-design",
                        "parameter is assigned by {}, which is no program of the design",
                        program.as_str()
                    ),
                );
            }
        }
    }
    for program in &design.programs {
        check_owner(index, program, findings);
        let ProgramBody::Neutral(statements) = &program.body else {
            continue;
        };
        let id = program.id.as_str();
        check_external_references(id, statements, findings);
        let targets = assign_targets(statements);
        let mut named = BTreeSet::new();
        for target in targets {
            let RefTarget::Parameter(parameter) = &target.target else {
                continue;
            };
            named.insert(parameter.as_str());
            let assigns_here = index.parameters.get(parameter.as_str()).is_some_and(|record| {
                matches!(&record.definition, ParameterDefinition::Assigned(by) if by.as_str() == id)
            });
            if !assigns_here {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.program-assigns-definition-not-assigned-program",
                        "program assigns {}, whose definition is not `assigned` by this program",
                        target_text(target)
                    ),
                );
            }
        }
        for parameter in assigned.get(id).into_iter().flatten() {
            if !named.contains(parameter) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!(
                        "design.program-assigns-no-path",
                        "program assigns {parameter} on no path"
                    ),
                );
            }
        }
    }
}

fn check_owner(index: &DesignRecords<'_>, program: &ParameterProgram, findings: &mut Vec<Finding>) {
    let id = program.id.as_str();
    let Some(owner) = &program.owner else {
        return;
    };
    let owner = owner.as_str();
    let scope = program.scope.as_str();
    if !index.features.contains_key(owner) {
        super::missing_record(
            findings,
            id,
            owner,
            cadmpeg_ir::rule!(
                "design.program-owner-no-feature-design",
                "program's owner {owner} is no feature of the design"
            ),
        );
    } else if index.scope_of(MemberKey::Feature(owner)) != Some(scope) {
        super::missing_record(
            findings,
            id,
            owner,
            cadmpeg_ir::rule!(
                "design.program-owner-no-feature-scope",
                "program's owner {owner} is no feature of its scope {scope}"
            ),
        );
    }
    if let Some(stage) = &program.stage {
        super::error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.program-owner-states-stage",
                "program has an owner and states the stage {stage:?}"
            ),
        );
    }
}

/// No statement of a `Neutral` program holds an `External` reference, as an
/// `Assign` target or in a value or condition: a program that assigns an
/// unread parameter is `Source`, and one that reads it references the
/// parameter the decoder mints for it (§5.13).
fn check_external_references(id: &str, statements: &[Statement], findings: &mut Vec<Finding>) {
    let mut pending: Vec<&Statement> = statements.iter().rev().collect();
    while let Some(statement) = pending.pop() {
        let (place, references) = match statement {
            Statement::Assign { target, value } => {
                if matches!(target.target, RefTarget::External { .. }) {
                    super::error(
                        findings,
                        id,
                        cadmpeg_ir::rule!("design.program-assigns-document-does-not-hold", 
                            "program assigns {}, which the document does not hold; its body is `source`",
                            target_text(target)
                        ),
                    );
                }
                ("an assigned value", value.0.references())
            }
            Statement::If {
                condition,
                then,
                otherwise,
            } => {
                pending.extend(otherwise.iter().rev());
                pending.extend(then.iter().rev());
                ("a condition", condition.0.references())
            }
        };
        for reference in references {
            if matches!(reference.target, RefTarget::External { .. }) {
                super::error(
                    findings,
                    id,
                    cadmpeg_ir::rule!("design.program-reads-document-does-not-hold", 
                        "program reads {} in {place}, which the document does not hold; it reads a minted parameter",
                        target_text(reference)
                    ),
                );
            }
        }
    }
}

fn target_text(target: &ParameterRef) -> String {
    match &target.target {
        RefTarget::Parameter(parameter) if target.through.is_none() => {
            parameter.as_str().to_owned()
        }
        RefTarget::Parameter(parameter) => {
            format!("{} through an occurrence path", parameter.as_str())
        }
        RefTarget::External { definition, name } => {
            format!("{name} of the external definition {}", definition.as_str())
        }
    }
}

pub(super) fn assign_targets(statements: &[Statement]) -> Vec<&ParameterRef> {
    let mut targets = Vec::new();
    let mut pending: Vec<&Statement> = statements.iter().rev().collect();
    while let Some(statement) = pending.pop() {
        match statement {
            Statement::Assign { target, .. } => targets.push(target),
            Statement::If {
                then, otherwise, ..
            } => {
                pending.extend(otherwise.iter().rev());
                pending.extend(then.iter().rev());
            }
        }
    }
    targets
}
