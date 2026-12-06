// SPDX-License-Identifier: Apache-2.0
//! Scope (part 7): every setup machines a design scope; a record no setup
//! holds resolves from the one scope of the setups that use it; every
//! workpiece index, selection anchor, and occurrence path resolves from its
//! setup's scope, and each pick with no context resolves in that scope's
//! anchored state by the design rule (§5.8).

use std::collections::BTreeSet;

use super::records::{OwnerKey, ProcessRecords};
use super::walk::Walked;
use crate::design::dimension::{ParamRef, ParameterRef};
use crate::design::selection::{Anchor, OccurrencePath, PickContext};
use crate::report::check::Finding;
use crate::validate::design::evaluations::{check_position, check_resulting_position};
use crate::validate::design::index::DesignIndex;
use crate::validate::design::matching::Matchers;
use crate::validate::design::records::{MemberKey, PositionKey};
use crate::validate::design::selections::{self, ProcessPick};

pub(super) fn check_scope<'a>(
    records: &ProcessRecords<'a>,
    walked: &[Walked<'a>],
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    findings: &mut Vec<Finding>,
) {
    for setup in &records.ir.process.setups {
        let scope = setup.scope.as_str();
        if !records.design.scopes.contains_key(scope) {
            super::error(
                findings,
                setup.id.as_str(),
                crate::rule!(
                    "process.setup-scope-names-no-definition-design",
                    "setup's scope {scope} names no definition with a design scope"
                ),
            );
        }
    }
    let moved = records.design.moved_occurrences();
    let mut picks = Vec::new();
    for record in walked {
        check_record(
            records, record, moved, index, matchers, &mut picks, findings,
        );
    }
    super::as_process(findings, |findings| {
        selections::check_process_picks(index, matchers, &picks, findings);
    });
}

/// Setups whose operations use one machining feature list the same bodies
/// at each workpiece index that feature names, where each selection at that
/// index resolves to bodies (part 7).
fn check_shared_workpieces<'a>(
    records: &ProcessRecords<'a>,
    record: &Walked<'a>,
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    findings: &mut Vec<Finding>,
) {
    let OwnerKey::Feature(_) = record.owner else {
        return;
    };
    let setups = records.setups_of(record.owner);
    if setups.len() < 2 {
        return;
    }
    for (at, workpiece) in &record.found.workpieces {
        let Some(slot) = workpiece.and_then(|slot| usize::try_from(slot).ok()) else {
            continue;
        };
        let mut seen = None;
        let mut differ = false;
        for setup_id in &setups {
            let Some(setup) = records.setups.get(setup_id) else {
                break;
            };
            let Some(entry) = setup.workpieces.get(slot) else {
                break;
            };
            let Some(bodies) =
                selections::selected_bodies(index, matchers, &setup.scope, &entry.workpiece)
            else {
                break;
            };
            if seen.as_ref().is_some_and(|previous| previous != &bodies) {
                differ = true;
                break;
            }
            seen = Some(bodies);
        }
        if differ {
            super::error(
                findings,
                record.id,
                crate::rule!(
                    "process.setups-list-different-workpieces",
                    "setups that share the machining feature list different workpieces at index {slot} ({at})"
                ),
            );
        }
    }
}

fn check_record<'w, 'a>(
    records: &ProcessRecords<'a>,
    record: &'w Walked<'a>,
    moved: &BTreeSet<&str>,
    index: &DesignIndex<'a>,
    matchers: &Matchers<'a>,
    picks: &mut Vec<ProcessPick<'w>>,
    findings: &mut Vec<Finding>,
) {
    let id = record.id;
    let mut lists = BTreeSet::new();
    if !record
        .found
        .unplaced
        .iter()
        .all(|at| lists.insert(at.rsplit_once('/').map_or("", |(list, _)| list)))
    {
        super::error(
            findings,
            id,
            crate::rule!(
                "process.record-holds-several-workpiece-none",
                "a list of workpiece selections holds at most one whose `workpiece` is absent"
            ),
        );
    }
    let setups = records.setups_of(record.owner);
    check_shared_workpieces(records, record, index, matchers, findings);
    let shared = !matches!(record.owner, OwnerKey::Setup(_) | OwnerKey::Operation(_));
    if shared && record.arena != "parameters" {
        let scopes: BTreeSet<&str> = setups
            .iter()
            .filter_map(|setup| records.scope_of_setup(setup))
            .collect();
        if scopes.len() > 1 {
            super::error(
                findings,
                id,
                crate::rule!(
                    "process.setups-use-record-machine-several-scopes",
                    "the setups that use the record machine several scopes: {}",
                    scopes.into_iter().collect::<Vec<_>>().join(", ")
                ),
            );
        }
    }
    let through: Vec<&OccurrencePath> = record
        .found
        .references
        .iter()
        .filter_map(|(_, reference)| match reference {
            ParamRef::Design(ParameterRef {
                through: Some(path),
                ..
            }) => Some(path),
            _ => None,
        })
        .collect();
    if setups.is_empty() {
        if shared && (record.found.holds_selection() || !through.is_empty()) {
            super::error(
                findings,
                id,
                crate::rule!(
                    "process.no-setup-uses-record-holds-no",
                    "no setup uses the record, so it holds no selection and no `through` path"
                ),
            );
        }
        return;
    }
    for (at, workpiece) in &record.found.workpieces {
        let Some(index) = workpiece else { continue };
        for &setup in &setups {
            let count = records
                .setups
                .get(setup)
                .map_or(0, |setup| setup.workpieces.len());
            if usize::try_from(*index).map_or(true, |index| index >= count) {
                super::error(
                    findings,
                    id,
                    crate::rule!("process.workpiece-indexes-none-workpieces-setup", 
                        "workpiece {index} at {at} indexes none of the {count} workpieces of setup {setup}"
                    ),
                );
            }
        }
    }
    let Some(scope) = records.scope_of(record.owner) else {
        return;
    };
    for (at, anchor) in &record.found.anchors {
        match anchor {
            Anchor::Input => super::error(
                findings,
                id,
                crate::rule!("process.selection-anchored-input-process-selection-anchored", 
                    "selection at {at} is anchored `input`; a process selection is anchored `current` or `pinned`"
                ),
            ),
            Anchor::Pinned(position) => {
                let position = PositionKey::of(position);
                let exists = super::as_process(findings, |findings| {
                    check_position(&records.design, position, id, findings)
                        && check_resulting_position(&records.design, position, id, findings)
                });
                if exists {
                    let member = match position {
                        PositionKey::Start(container) => MemberKey::Container(container),
                        PositionKey::After(member) => member,
                    };
                    if records.design.scope_of(member) != Some(scope) {
                        super::error(
                            findings,
                            id,
                            crate::rule!("process.selection-pinned-not-setup-scope", 
                                "selection at {at} is pinned at {position}, which is not in the setup's scope {scope}"
                            ),
                        );
                    }
                }
            }
            Anchor::Current | Anchor::Native(_) => {}
        }
    }
    for path in through {
        check_path(records, scope, path, moved, id, findings);
    }
    if let Some(definition) = records.design.definitions.get(scope) {
        for (at, anchor, pick) in record.found.anchored_picks() {
            if pick.context.is_some() {
                continue;
            }
            let index = record
                .found
                .workpieces
                .iter()
                .filter(|(parent, _)| {
                    at.strip_prefix(parent.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
                })
                .max_by_key(|(parent, _)| parent.len())
                .and_then(|(_, index)| index.and_then(|index| usize::try_from(index).ok()));
            let workpieces = index.map_or_else(Vec::new, |index| {
                setups
                    .iter()
                    .filter_map(|setup_id| {
                        let setup = records.setups.get(setup_id)?;
                        Some((
                            setup.scope.as_str(),
                            &setup.workpieces.get(index)?.workpiece,
                        ))
                    })
                    .collect()
            });
            picks.push(ProcessPick {
                record: id,
                scope: &definition.id,
                anchor,
                pick,
                workpieces,
            });
        }
    }
    for (at, context) in &record.found.contexts {
        let what = format!("pick context at {at}");
        match context {
            PickContext::Occurrence(path) => {
                check_path(records, scope, path, moved, id, findings);
            }
            PickContext::Definition(definition) => {
                check_definition(records, definition.definition.as_str(), id, &what, findings);
            }
            PickContext::InContext {
                assembly,
                own,
                target,
            } => {
                let assembly = assembly.definition.as_str();
                if check_definition(records, assembly, id, &what, findings) {
                    for path in own.iter().chain(target) {
                        check_path(records, assembly, path, moved, id, findings);
                    }
                }
            }
        }
    }
}

fn check_definition(
    records: &ProcessRecords<'_>,
    definition: &str,
    id: &str,
    what: &str,
    findings: &mut Vec<Finding>,
) -> bool {
    let exists = records.design.definitions.contains_key(definition);
    if !exists {
        super::error(
            findings,
            id,
            crate::rule!(
                "process.names-no-product-definition",
                "{what} names {definition}, which is no product definition"
            ),
        );
    }
    exists
}

/// An occurrence path resolves from `from` (§8.1), under the design rule.
fn check_path(
    records: &ProcessRecords<'_>,
    from: &str,
    path: &OccurrencePath,
    moved: &BTreeSet<&str>,
    id: &str,
    findings: &mut Vec<Finding>,
) {
    super::as_process(findings, |findings| {
        selections::check_path(&records.design, Some(from), path, moved, id, findings);
    });
}

#[cfg(test)]
mod tests;
