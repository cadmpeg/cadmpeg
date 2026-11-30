// SPDX-License-Identifier: Apache-2.0
//! What the design layer of an NX part leaves unread, charged once per part.

use std::collections::BTreeMap;

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::report::loss::LossNote;

use super::operation::{Operands, Stated};
use super::parameters::Parameters;
use crate::loss::NxLossCode;
use crate::native::operation::{Definition, History, Operation};

/// Operation labels, each with the number of operations it names.
#[derive(Default)]
struct Labels<'a>(BTreeMap<&'a str, usize>);

impl<'a> Labels<'a> {
    fn add(&mut self, operation: &'a Operation) {
        *self.0.entry(operation.label.as_str()).or_default() += 1;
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

/// The unread operations and sketch entities of one history.
#[derive(Default)]
pub(super) struct Unread<'a> {
    native: Labels<'a>,
    unresolved: Labels<'a>,
    incomplete: Labels<'a>,
    text_placements: Vec<&'a str>,
    sketch_entities: usize,
}

impl<'a> Unread<'a> {
    /// Notes what `stated` leaves unread of `operation`. A history node holds
    /// no construction to read.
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
        match &operation.definition {
            Definition::Sketch(sketch) => self.sketch_entities += sketch.entities.len(),
            Definition::TextCurve { .. } => self.text_placements.push(operation.id.as_str()),
            _ => {}
        }
    }

    /// Charges what was noted, and the states and values of `history` and
    /// `parameters` that the decoder does not read.
    pub(super) fn charge(
        &self,
        history: &History,
        parameters: &Parameters,
        losses: &mut Vec<LossNote>,
    ) {
        if !history.operations.is_empty() {
            losses.push(NxLossCode::FeatureSuppressionUnresolved.note(format!(
                "The decoder reads no suppression state of the {} NX feature operation(s).",
                history.operations.len()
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
            "The label of these NX feature operations assigns no construction",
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
        if !self.text_placements.is_empty() {
            losses.push(NxLossCode::FeatureTextPlacementAssumed.note(format!(
                "The decoder reads no placement of {} NX text operation(s) and states each on a \
                 plane, not along a curve: {}.",
                self.text_placements.len(),
                self.text_placements.join(", ")
            )));
        }
        if self.sketch_entities != 0 {
            losses.push(NxLossCode::SketchNativeSemantics.note(format!(
                "{} NX sketch entit(ies) state their native class and no solved curve.",
                self.sketch_entities
            )));
        }
    }
}

#[cfg(test)]
mod tests;
