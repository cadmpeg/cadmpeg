// SPDX-License-Identifier: Apache-2.0
//! Editing sessions over a document (§4 of the CADIR v11 specification).
//!
//! The edit helpers are the methods of an [`Editor`], which [`Editor::new`]
//! opens over a document with the findings validation reports on it. Each
//! changes one canonical fact and keeps
//! every cache that depends on it honest: [`Editor::set_dimension`],
//! [`Editor::set_parameter_expression`], and
//! [`Editor::set_feature_definition`] mark the dependent states `Stale`,
//! recompute the dependent caches they can, and clear the rest;
//! [`Editor::insert_member`] and [`Editor::remove_member`] add a member with
//! its records and delete one with what it owns, keeping every position
//! valid; and [`Editor::set_active_configuration`] exchanges the current
//! geometry of one scope for another configuration's state. An edit whose
//! result holds more Error findings of a rule on a record than the document
//! held before it is refused, and the document is left unchanged, so no edit
//! adds an Error. An Error the document held before the edit refuses nothing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::feature::FeatureDefinition;
use cadmpeg_ir::design::ids::{ConfigurationId, ContainerId, FeatureId, ParameterId};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::Design;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::queries::EditError;
use cadmpeg_ir::report::check::{Finding, ValidationReport};
use cadmpeg_ir::report::strictness::Strictness;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::CadIr;

use cadmpeg_ir::changes::Literal;
/// An editing session over a document, holding the findings validation
/// (part 10) reports on it. The document changes only through its methods
/// while it lives, and each refuses an edit whose result holds an Error
/// finding the document did not hold, leaving the document unchanged.
#[derive(Debug)]
pub struct Editor<'a> {
    document: &'a mut CadIr,
    findings: Vec<Finding>,
}

impl<'a> Editor<'a> {
    /// Validates the document and returns an [`Editor`] over it, which holds
    /// the findings (§4). An Error the document holds refuses no edit.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::Refused`] where a finding reaches the requested
    /// floor, [`EditError::ResourceLimit`] where validation reaches a
    /// resource ceiling, and [`EditError::Validation`] for another failure.
    pub fn new(document: &'a mut CadIr, strictness: &Strictness) -> Result<Self, EditError> {
        let report = validate(document)?;
        if report
            .findings
            .iter()
            .any(|finding| strictness.refuses_finding(finding))
        {
            return Err(EditError::Refused(report));
        }
        Ok(Editor {
            document,
            findings: report.findings,
        })
    }
}

fn validate(document: &CadIr) -> Result<ValidationReport, EditError> {
    crate::validate::validate_neutral(document).map_err(|error| match error {
        cadmpeg_core::CodecError::ResourceLimit(limit) => EditError::ResourceLimit(limit),
        error => EditError::Validation(error.to_string()),
    })
}

fn findings(document: &CadIr) -> Result<Vec<Finding>, EditError> {
    validate(document).map(|report| report.findings)
}

pub(crate) fn added_errors(before: &[Finding], after: &[Finding]) -> Vec<Finding> {
    let rule = |finding: &Finding| (finding.rule.clone(), finding.entity.clone());
    let mut held = std::collections::BTreeMap::<_, usize>::new();
    for finding in before
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
    {
        let slot = held.entry(rule(finding)).or_default();
        if let Some(next) = slot.checked_add(1_usize) {
            *slot = next;
        }
    }
    let mut added = Vec::new();
    for finding in after
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
    {
        match held.get_mut(&rule(finding)) {
            Some(count) if *count > 0 => {
                if let Some(next) = count.checked_sub(1_usize) {
                    *count = next;
                }
            }
            _ => added.push(finding.clone()),
        }
    }
    added
}

impl Editor<'_> {
    /// The document the editor holds.
    #[must_use]
    pub fn document(&self) -> &CadIr {
        self.document
    }

    /// The findings validation reports on the document as it now stands.
    #[must_use]
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    fn apply<T>(
        &mut self,
        edit: impl FnOnce(&mut CadIr) -> Result<T, EditError>,
    ) -> Result<T, EditError> {
        let mut next = self.document.clone();
        let done = edit(&mut next)?;
        let findings = findings(&next)?;
        let added = added_errors(&self.findings, &findings);
        if !added.is_empty() {
            return Err(EditError::Invalid(added));
        }
        *self.document = next;
        self.findings = findings;
        Ok(done)
    }

    /// Runs `edit` on one clone of the document and validates once. Commits
    /// and returns `Some(result)` when no Error finding is added; otherwise
    /// leaves the document unchanged and returns `None`.
    ///
    /// # Errors
    ///
    /// As [`Editor::new`].
    pub fn apply_batch<T>(
        &mut self,
        edit: impl FnOnce(&mut CadIr) -> T,
    ) -> Result<Option<T>, EditError> {
        let mut next = self.document.clone();
        let done = edit(&mut next);
        let findings = findings(&next)?;
        if added_errors(&self.findings, &findings).is_empty() {
            *self.document = next;
            self.findings = findings;
            Ok(Some(done))
        } else {
            Ok(None)
        }
    }

    /// Sets a parameter's value to a literal: its base definition becomes a
    /// one-literal expression (§4). It writes no configuration's or
    /// arrangement's override; each override of the parameter is then
    /// recomputed, or removed where it states no expression and its value is
    /// cleared. Every evaluation and current state that depends on the
    /// parameter is marked `Stale`, and every dependent cache is recomputed
    /// or cleared.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::DrivenParameter`] for a parameter that is
    /// `Driven`, `Assigned`, or whose expression has references, with what
    /// drives it; [`EditError::KindMismatch`] for a literal that is not a
    /// value of the parameter's kind (a number of another quantity, a number
    /// with a unit or a fraction for an integer kind, another variant, or any
    /// value for a `Native` kind); [`EditError::UnknownParameter`] for a
    /// parameter the design does not hold; and [`EditError::Invalid`] where
    /// the edit adds an Error finding.
    pub fn set_dimension(
        &mut self,
        parameter: &ParameterId,
        value: Literal,
    ) -> Result<(), EditError> {
        self.apply(|document| document.set_dimension(parameter, value))
    }

    /// Replaces a parameter's definition with an expression (§4). Then every
    /// evaluation and current state that depends on the parameter is marked
    /// `Stale`, and every dependent cache is recomputed or cleared.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::KindMismatch`] for a neutral expression that does
    /// not type-check by §5.13 (every `if` branch included, `min` and `max`
    /// with at least two arguments), whose root or whose value does not have
    /// the parameter's kind, or that holds the law parameter or a bend
    /// variable; [`EditError::UnknownParameter`] for a parameter, or a
    /// referenced parameter, that the design does not hold; and
    /// [`EditError::Invalid`] where the edit adds an Error finding. An
    /// integer-kind expression whose value is not whole is not refused: it
    /// has no cache (§5.13).
    pub fn set_parameter_expression(
        &mut self,
        parameter: &ParameterId,
        expression: cadmpeg_ir::design::expr::Expression,
    ) -> Result<(), EditError> {
        self.apply(|document| document.set_parameter_expression(parameter, expression))
    }

    /// Replaces a feature's definition (§4). Then every evaluation and
    /// current state that depends on the feature is marked `Stale`, and
    /// every dependent cache is recomputed or cleared.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownFeature`] for a feature the design does
    /// not hold, and [`EditError::Invalid`] where the edit adds an Error
    /// finding.
    pub fn set_feature_definition(
        &mut self,
        feature: &FeatureId,
        definition: FeatureDefinition,
    ) -> Result<(), EditError> {
        self.apply(|document| document.set_feature_definition(feature, definition))
    }

    /// Adds `records` to the document and makes their one new member a
    /// member of `container`, at `index` where it is ordered (§4).
    /// `records` holds one feature, or one container with its members and
    /// theirs, and the records they own: their sketches and spatial sketches
    /// with their entities and constraints, the sheets their `Spreadsheet`
    /// operations name, and the parameters and programs they own. Every
    /// evaluation and current state at or after the member's position is
    /// marked `Stale`, and so is every one that depends on a feature at or
    /// after it. A folder that holds the index grows to hold the member, and
    /// a later folder moves with the members after it.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::NotOneMember`] where `records` holds anything
    /// else, [`EditError::DuplicateId`] where the document already holds one
    /// of their ids, [`EditError::UnknownContainer`] for a container the
    /// design does not hold, [`EditError::IndexOutOfRange`] for an index past
    /// the end of an ordered container, [`EditError::Unstated`] for a
    /// container that states no order, and [`EditError::Invalid`] where the
    /// edit adds an Error finding.
    pub fn insert_member(
        &mut self,
        container: &ContainerId,
        index: usize,
        records: Design,
    ) -> Result<(), EditError> {
        self.apply(|document| document.insert_member(container, index, records))
    }

    /// Deletes `member` from the document with what it owns (§4): where it is
    /// a container, every member under it; the sketches and spatial sketches
    /// a deleted feature owns, with their entities and constraints; the sheet
    /// a deleted feature's `Spreadsheet` operation names; the parameters a
    /// deleted feature or container owns, and the programs a deleted feature
    /// owns; and every override keyed by a deleted record. It marks `Stale`
    /// every evaluation and current state at or after the member's position
    /// in an ordered container, and every one that depends on a feature at
    /// or after it; in an unordered container, every one that depends on a
    /// deleted member. It deletes the evaluations keyed by a deleted member
    /// and rebases the evaluations and process states based on them, and
    /// strips from each kept state's name table the names that mention a
    /// deleted record. In an ordered container every other position that
    /// names a deleted member retargets to the position before the member,
    /// and a rollback before it moves to the member after it. In an
    /// unordered container, and for a current state inside a removed
    /// container, the current state at the position is deleted with the part
    /// of its extent no other body holds, after what was based on it is
    /// rebased; selections pinned to a deleted member's result are anchored
    /// `Current`; each model-class record that targets only deleted geometry
    /// or deleted evaluations is deleted, with the tessellations a removed
    /// `Stored` feature names; and presentation layers lose the deleted
    /// entities. Every pick whose `resolved` lists a deleted record loses
    /// that cache.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::NotAMember`] for a member in no container,
    /// [`EditError::Referenced`] with the referring records where a record
    /// the removal keeps names a record it deletes by id,
    /// [`EditError::CreatesOccurrences`] where a feature it deletes creates
    /// an occurrence (§6.7, Existence), [`EditError::Unstated`] where a container that states no order holds
    /// the member or is deleted, and [`EditError::Invalid`] where the edit
    /// adds an Error finding.
    pub fn remove_member(&mut self, member: &Member) -> Result<(), EditError> {
        self.apply(|document| document.remove_member(member))
    }

    /// Makes `configuration` the active configuration of `scope`'s design
    /// (§4, §5.5).
    ///
    /// For each current state of that scope it writes the outgoing extent
    /// (its bodies and the records they reach, their names and owners, and
    /// its poses) into an evaluation of the outgoing configuration at the
    /// state's position, and installs the incoming configuration's
    /// evaluation of that position in its place: its records into
    /// `CadIr.geometry`, its names into `Design.names`, its bodies' owners
    /// into the product definitions' `bodies`, and its poses into the current
    /// state, which lists the installed bodies; that evaluation is removed.
    /// The outgoing records that no other body reaches leave the geometry,
    /// with their names and owners. Where the document holds no evaluation
    /// of that position for `configuration`, the current state is kept and
    /// marked `Stale`. Evaluations based on an exchanged current state are
    /// rebased onto the outgoing evaluation, and those based on an installed
    /// evaluation onto the current state, so their resolved states are
    /// unchanged. Each construction of the scope's design whose `resolved`
    /// is a cache moves it into `resolved_in` under the outgoing
    /// configuration, and takes the incoming configuration's entry. Other
    /// scopes, and the scope's other records, are untouched.
    ///
    /// At an unstated rollback, the incoming evaluation at the container's
    /// end is used when there is no evaluation at the rollback position.
    ///
    /// # Errors
    ///
    /// Returns [`EditError::UnknownScope`] for a definition with no scope,
    /// [`EditError::UnknownConfiguration`] for a configuration that is not
    /// one of the scope's, [`EditError::Unstated`] for a marked scope, and
    /// [`EditError::Invalid`] where the edit adds an Error finding.
    pub fn set_active_configuration(
        &mut self,
        scope: &ProductDefinitionId,
        configuration: &ConfigurationId,
    ) -> Result<(), EditError> {
        self.apply(|document| document.set_active_configuration(scope, configuration))
    }
}

#[cfg(test)]
mod tests;
