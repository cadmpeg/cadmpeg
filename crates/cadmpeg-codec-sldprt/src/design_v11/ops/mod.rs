// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, stated from its record.

mod body;
pub(super) mod datum;
mod dressup;
mod extrude;
mod hole;
mod pattern;
mod picks;
mod revolve;
mod surface;
mod swept;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::report::loss::LossNote;

use super::swept::{makes_body, Context};
use super::typed::listed;
use crate::loss::SldprtLossCode;
use crate::records::{self, FeatureContent};

/// What the readers of a part's operations state besides the operations.
#[derive(Default)]
pub(super) struct Out {
    datums: datum::Losses,
    extrudes: extrude::Losses,
    revolves: revolve::Losses,
    /// The circular patterns whose angle is read as the angle between
    /// neighbours.
    pattern_pitches: Vec<FeatureId>,
    /// The kind of each parameter that an operand binds.
    pub(super) bound: Vec<(ParameterId, ValueKind)>,
    /// The operands that a feature's record states and the operation does
    /// not.
    unread: Vec<(FeatureId, &'static str)>,
}

impl Out {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let mut notes = self.datums.notes();
        notes.extend(self.extrudes.notes());
        notes.extend(self.revolves.notes());
        if !self.pattern_pitches.is_empty() {
            let features = self.pattern_pitches.iter();
            notes.push(SldprtLossCode::DesignPatternAngleAssumed.note(format!(
                "{} circular patterns read an angle that is no full turn as the angle between \
                 neighbours: {}",
                self.pattern_pitches.len(),
                listed(features.map(|feature| feature.as_str().to_owned()))
            )));
        }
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
    /// Whether an earlier unsuppressed member makes or changes a body.
    body: bool,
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
        self.bind(name, ValueKind::Quantity(quantity), value)
    }

    /// [`Self::dimension`] of the kind `kind`.
    fn bind<Q>(&mut self, name: &str, kind: ValueKind, value: Q) -> Dimension<Q> {
        match self.context.entries.owned(&self.feature.id, name) {
            Some(parameter) => {
                self.out.bound.push((parameter.clone(), kind));
                Dimension::Parameter(parameter.clone())
            }
            None => Dimension::Literal(value),
        }
    }

    /// The operand that the dimension `D1` of the record holds, or its one
    /// dimension, where `parse` reads the text.
    fn size<Q>(
        &mut self,
        quantity: Quantity,
        parse: impl Fn(&str) -> Option<Q>,
        operand: &'static str,
    ) -> Option<Dimension<Q>> {
        let dimensions = self.dimensions();
        let held = match &dimensions[..] {
            [dimension] => Some(dimension),
            many => many.iter().find(|(name, _)| name == "D1"),
        };
        match held.and_then(|(name, text)| Some((name, parse(text)?))) {
            Some((name, value)) => Some(self.dimension(name, quantity, value)),
            None => {
                self.unread(operand);
                None
            }
        }
    }

    /// The operand that the dimension `name` of the record holds, where
    /// `parse` reads its text.
    fn named_size<Q>(
        &mut self,
        name: &str,
        quantity: Quantity,
        parse: impl Fn(&str) -> Option<Q>,
    ) -> Option<Dimension<Q>> {
        let value = parse(self.record.parameters.get(name)?)?;
        Some(self.dimension(name, quantity, value))
    }

    /// State that the record holds `operand`, which the operation does not
    /// state.
    fn unread(&mut self, operand: &'static str) {
        let unread = (self.feature.id.clone(), operand);
        if self.out.unread.last() != Some(&unread) {
            self.out.unread.push(unread);
        }
    }
}

/// State the operation of each `Unresolved` feature whose record a reader
/// reads, and mark the feature where an operand stays unread.
pub(super) fn project(features: &mut [Feature], context: &Context<'_>) -> Out {
    let mut out = Out::default();
    let mut body = false;
    for feature in features {
        let before = body;
        body |= makes_body(feature);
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
                body: before,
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

/// The operation of `family` that the record states; `None` for a sketch,
/// which `sketch::project` states, and for a datum whose record states neither
/// a reference nor a value.
fn read(family: OperationFamily, reader: Reader<'_>) -> Option<FeatureOperation> {
    match family {
        OperationFamily::Combine => Some(body::combine(reader)),
        OperationFamily::DeleteBodies => Some(body::delete_bodies(reader)),
        OperationFamily::DeleteFaces => Some(body::delete_faces(reader)),
        OperationFamily::Flex => Some(body::flex(reader)),
        OperationFamily::MoveFaces => Some(body::move_faces(reader)),
        OperationFamily::ReplaceFaces => Some(body::replace_faces(reader)),
        OperationFamily::Split => Some(body::split(reader)),
        OperationFamily::TransformBodies => Some(body::transform(reader)),
        OperationFamily::Datum => datum::read(
            reader.feature,
            reader.record,
            reader.context.read,
            &mut reader.out.datums,
        ),
        OperationFamily::Chamfer => Some(dressup::chamfer(reader)),
        OperationFamily::Dome => Some(dressup::dome(reader)),
        OperationFamily::Draft => Some(dressup::draft(reader)),
        OperationFamily::Emboss => Some(dressup::wrap(reader)),
        OperationFamily::Fillet => Some(dressup::fillet(reader)),
        OperationFamily::Shell => Some(dressup::shell(reader)),
        OperationFamily::Hole => Some(hole::hole(reader)),
        OperationFamily::Thread => Some(hole::thread(reader)),
        OperationFamily::Pattern => Some(pattern::read(reader)),
        OperationFamily::Extend => Some(surface::extend(reader)),
        OperationFamily::ImplicitSweep => Some(surface::ruled(reader)),
        OperationFamily::Knit => Some(surface::knit(reader)),
        OperationFamily::Offset => Some(surface::offset(reader)),
        OperationFamily::Patch => Some(surface::patch(reader)),
        OperationFamily::Thicken => Some(surface::thicken(reader)),
        OperationFamily::Curve => Some(surface::curve(reader)),
        OperationFamily::Extrude => Some(extrude::extrude(reader)),
        OperationFamily::Revolve => Some(revolve::revolve(reader)),
        OperationFamily::Loft => Some(swept::loft(reader)),
        OperationFamily::Rib => Some(swept::rib(reader)),
        OperationFamily::Sweep => Some(swept::sweep(reader)),
        _ => None,
    }
}
