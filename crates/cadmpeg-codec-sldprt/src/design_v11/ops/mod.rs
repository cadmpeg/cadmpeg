// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, stated from its record.

mod body;
pub(super) mod datum;
mod dressup;
mod hole;
mod pattern;
mod picks;
mod swept;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::report::loss::LossNote;

use super::swept::Context;
use super::typed::listed;
use crate::loss::SldprtLossCode;
use crate::records::{self, FeatureContent};

/// What the readers of a part's operations state besides the operations.
#[derive(Default)]
pub(super) struct Out {
    datums: datum::Losses,
    /// The quantity of each parameter that an operand binds.
    pub(super) bound: Vec<(ParameterId, Quantity)>,
    /// The operands that a feature's record states and the operation does
    /// not.
    unread: Vec<(FeatureId, &'static str)>,
}

impl Out {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let mut notes = self.datums.notes();
        let mut operands = Vec::<(&str, Vec<&FeatureId>)>::new();
        for (feature, operand) in &self.unread {
            match operands.iter_mut().find(|(known, _)| known == operand) {
                Some((_, features)) => features.push(feature),
                None => operands.push((operand, vec![feature])),
            }
        }
        if !operands.is_empty() {
            let operands = operands
                .iter()
                .map(|(operand, features)| {
                    let features = features.iter().map(|feature| feature.as_str().to_owned());
                    format!("{operand}: {}", listed(features))
                })
                .collect::<Vec<_>>();
            notes.push(SldprtLossCode::DesignOperandUnread.note(format!(
                "operands of features that the decoder does not read: {}",
                operands.join("; ")
            )));
        }
        notes
    }
}

/// A feature, its record, and what its operands are read from.
pub(super) struct Reader<'a> {
    feature: &'a Feature,
    record: &'a records::Feature,
    context: &'a Context<'a>,
    out: &'a mut Out,
}

impl Reader<'_> {
    /// The dimensions of the record, each name with its text, in the order
    /// the record lists them.
    fn dimensions(&self) -> Vec<(String, String)> {
        self.record
            .content
            .iter()
            .filter_map(|content| match content {
                FeatureContent::Dimension(name) => {
                    let text = self.record.parameters.get(name.as_str())?;
                    Some((name.clone(), text.clone()))
                }
                FeatureContent::Feature(_) | FeatureContent::Text(_) => None,
            })
            .collect()
    }

    /// The operand that the dimension `name` holds: its parameter, else the
    /// `value` of its text.
    fn dimension<Q>(&mut self, name: &str, quantity: Quantity, value: Q) -> Dimension<Q> {
        match self.context.entries.owned(&self.feature.id, name) {
            Some(parameter) => {
                self.out.bound.push((parameter.clone(), quantity));
                Dimension::Parameter(parameter.clone())
            }
            None => Dimension::Literal(value),
        }
    }

    /// State that the record holds `operand`, which the operation does not
    /// state.
    fn unread(&mut self, operand: &'static str) {
        self.out.unread.push((self.feature.id.clone(), operand));
    }
}

/// State the operation of each `Unresolved` feature whose record a reader
/// reads, and mark the feature where an operand stays unread.
pub(super) fn project(features: &mut [Feature], context: &Context<'_>) -> Out {
    let mut out = Out::default();
    for feature in features {
        let FeatureOperation::Unresolved { family, .. } = feature.definition.operation else {
            continue;
        };
        let Some(record) = context.read.record(feature) else {
            continue;
        };
        let unread = out.unread.len();
        let operation = read(
            family,
            Reader {
                feature,
                record,
                context,
                out: &mut out,
            },
        );
        if let Some(operation) = operation {
            feature.definition.operation = operation;
            if out.unread.len() > unread {
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
            }
        }
    }
    out
}

/// The operation of `family` that the record states, `None` where the
/// family's projection states it from the v10 records.
fn read(family: OperationFamily, reader: Reader<'_>) -> Option<FeatureOperation> {
    match family {
        OperationFamily::Combine
        | OperationFamily::DeleteBodies
        | OperationFamily::DeleteFaces
        | OperationFamily::Extend
        | OperationFamily::Flex
        | OperationFamily::ImplicitSweep
        | OperationFamily::Knit
        | OperationFamily::MoveFaces
        | OperationFamily::Offset
        | OperationFamily::Patch
        | OperationFamily::ReplaceFaces
        | OperationFamily::Split
        | OperationFamily::Thicken
        | OperationFamily::TransformBodies => body::read(reader.record, reader.context.read),
        OperationFamily::Datum => datum::read(
            reader.feature,
            reader.record,
            reader.context.read,
            &mut reader.out.datums,
        ),
        OperationFamily::Chamfer => dressup::chamfer(reader),
        OperationFamily::Fillet => dressup::fillet(reader),
        OperationFamily::Hole | OperationFamily::Thread => {
            hole::read(reader.record, reader.context.read)
        }
        OperationFamily::Pattern => pattern::read(reader.record, reader.context.read),
        OperationFamily::Curve
        | OperationFamily::Extrude
        | OperationFamily::Loft
        | OperationFamily::Revolve
        | OperationFamily::Rib
        | OperationFamily::Sweep => swept::read(reader.record, reader.context.read),
        _ => None,
    }
}
