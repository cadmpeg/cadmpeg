// SPDX-License-Identifier: Apache-2.0
//! What the design layer of an NX part leaves unread, charged once per part.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::report::loss::LossNote;

use super::operation::{Operands, Stated};
use super::parameters::Parameters;
use crate::loss::NxLossCode;
use crate::native::operation::{Definition, History, Operation, SketchEntityContent};
use crate::om::operation_state::OperationState;

#[derive(Default)]
struct Labels<'a>(BTreeMap<&'a str, usize>);

impl<'a> Labels<'a> {
    fn add(&mut self, operation: &'a Operation) {
        let count: &mut usize = self.0.entry(operation.label.as_str()).or_default();
        if let Some(next) = count.checked_add(1_usize) {
            *count = next;
        }
    }

    fn charge(&self, code: NxLossCode, unread: &str, losses: &mut Vec<LossNote>) {
        if self.0.is_empty() {
            return;
        }
        let labels = self
            .0
            .iter()
            .map(|(label, count)| format!("{label} ({count})"))
            .collect::<Vec<_>>()
            .join(", ");
        losses.push(code.note(format!("{unread}: {labels}.")));
    }
}

#[derive(Default)]
pub(super) struct Unread<'a> {
    native: Labels<'a>,
    unresolved: Labels<'a>,
    incomplete: Labels<'a>,
    sketch_entities: usize,
    sketches_without_constraints: usize,
    sketches_partly_read: usize,
}

impl<'a> Unread<'a> {
    pub(super) fn note(&mut self, operation: &'a Operation, stated: &Stated) {
        match &stated.operation {
            FeatureOperation::Native { .. } => {
                if operation.definition != Definition::HistoryNode {
                    self.native.add(operation);
                }
            }
            FeatureOperation::Unresolved { .. } => self.unresolved.add(operation),
            _ if stated.operands != Operands::Read => self.incomplete.add(operation),
            _ => {}
        }
        if let Definition::Sketch(sketch) = &operation.definition {
            let has_unread = !sketch.constraint_list_decoded || sketch.unread_constraint_count != 0;
            if has_unread {
                let target = if sketch.constraints.is_empty() {
                    &mut self.sketches_without_constraints
                } else {
                    &mut self.sketches_partly_read
                };
                if let Some(next) = target.checked_add(1_usize) {
                    *target = next;
                }
            }
            let entity_count = sketch
                .entities
                .iter()
                .filter(|entity| matches!(entity.content, SketchEntityContent::Native(_)))
                .count();
            if let Some(next) = self.sketch_entities.checked_add(entity_count) {
                self.sketch_entities = next;
            }
        }
    }

    pub(super) fn charge(
        &self,
        history: &History,
        parameters: &Parameters,
        losses: &mut Vec<LossNote>,
    ) {
        let unstated = history
            .operations
            .iter()
            .filter(|operation| {
                let state = operation.state;
                state.and_then(OperationState::suppressed).is_none()
            })
            .count();
        if unstated != 0 {
            losses.push(NxLossCode::FeatureSuppressionUnresolved.note(format!(
                "The decoder reads no suppression state of the {unstated} NX feature operation(s)."
            )));
        }
        let counted = |test: fn(OperationState) -> bool| {
            let states = history.operations.iter().filter_map(|record| record.state);
            states.filter(|state| test(*state)).count()
        };
        let failed = counted(OperationState::failed);
        let following = counted(OperationState::follows_current_feature);
        if failed != 0 || following != 0 {
            losses.push(NxLossCode::FeatureStateOmitted.note(format!(
                "{failed} NX feature operation(s) failed or give a warning, and {following} follow \
                 the current feature. The decoder states neither."
            )));
        }
        if !history.arrangements.is_empty() {
            losses.push(NxLossCode::ConfigurationStateUnresolved.note(format!(
                "The decoder reads no component suppression and no positioning of the {} NX \
                 arrangement(s).",
                history.arrangements.len()
            )));
        }
        if !parameters.unread.is_empty() {
            losses.push(NxLossCode::ExpressionParameterIncomplete.note(format!(
                "The decoder does not read the unit or a name of the formula of {} NX \
                 expression(s): {}.",
                parameters.unread.len(),
                parameters
                    .unread
                    .iter()
                    .map(ParameterId::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )));
        }
        self.native.charge(
            NxLossCode::FeatureNativeKindRetained,
            "The construction of these NX feature operations is not stated; their labels are retained as native",
            losses,
        );
        self.unresolved.charge(
            NxLossCode::FeatureFamilyConstructionUnresolved,
            "The decoder reads the family and no operand of these NX feature operations",
            losses,
        );
        self.incomplete.charge(
            NxLossCode::FeatureConstructionIncomplete,
            "The decoder does not read every operand of these NX feature operations",
            losses,
        );
        if self.sketch_entities != 0 {
            losses.push(NxLossCode::SketchNativeSemantics.note(format!(
                "{} NX sketch entit(ies) state their native class and no solved curve.",
                self.sketch_entities
            )));
        }
        match (self.sketches_without_constraints, self.sketches_partly_read) {
            (0, 0) => {}
            (unread, 0) => {
                losses.push(NxLossCode::SketchConstraintsUnread.note(format!(
                    "The decoder reads no constraint and no dimension of the {unread} NX sketch(es)."
                )));
            }
            (0, partial) => {
                losses.push(NxLossCode::SketchConstraintsUnread.note(format!(
                    "The decoder does not read every constraint or dimension of the {partial} NX sketch(es)."
                )));
            }
            (unread, partial) => {
                losses.push(NxLossCode::SketchConstraintsUnread.note(format!(
                    "The decoder reads no constraint and no dimension of {unread} NX sketch(es) and does not read every constraint or dimension of {partial} NX sketch(es)."
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests;
