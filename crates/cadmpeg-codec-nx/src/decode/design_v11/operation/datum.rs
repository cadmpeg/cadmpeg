// SPDX-License-Identifier: Apache-2.0
//! The inputs of a datum that the decoder reads.

use std::collections::BTreeSet;

use cadmpeg_ir::design::construction::{
    AnyConstruction, Construction, ConstructionInput, InputReference, InputRole, Relation,
    ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::selection::{Anchor, DatumPart, PickTarget, Picked, Selection};
use cadmpeg_ir::scalar::{FinitePoint3, Length};

use super::{mark_dim_bound, picked_edge, picked_face, unread, Operands, ParameterIndex, Stated};
use crate::native::operation::{ConstructedDatum, DatumKind, NamedDatumTarget, Operation};
use crate::om::datum_definitions::{DatumCoordinate, DatumInput, DatumSense, DatumTarget};

struct Inputs<'a> {
    operation: &'a Operation,
    parameters: &'a ParameterIndex<'a>,
    bound: BTreeSet<String>,
    complete: bool,
}

pub(super) fn state(
    datum: &ConstructedDatum,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
) -> Stated {
    let mut reader = Inputs {
        operation,
        parameters,
        bound: BTreeSet::new(),
        complete: true,
    };
    let inputs = datum
        .inputs
        .iter()
        .map(|input| reader.input(input))
        .collect::<Vec<_>>();
    let element = match &datum.kind {
        DatumKind::Plane(resolved) => {
            DatumElement::Plane(Construction::new(inputs, resolved.clone()))
        }
        DatumKind::Axis(resolved) => {
            DatumElement::Axis(Construction::new(inputs, resolved.clone()))
        }
        DatumKind::Point(resolved) => {
            DatumElement::Points(vec![Construction::new(inputs, *resolved)])
        }
        DatumKind::CoordinateSystem(resolved) => {
            DatumElement::Frame(Construction::new(inputs, resolved.clone()))
        }
    };
    Stated {
        operation: FeatureOperation::Datum(Box::new(Datum::new(element))),
        operands: if reader.complete {
            Operands::Read
        } else {
            Operands::InputUnread
        },
        bound: reader.bound,
    }
}

const fn role(subject: Subject, relation: Relation) -> InputRole {
    InputRole { subject, relation }
}

fn picks(target: PickTarget) -> InputReference {
    InputReference::Picks(Selection::one(Anchor::Input, Picked::new(target)))
}

impl Inputs<'_> {
    fn input(&mut self, input: &DatumInput<NamedDatumTarget>) -> ConstructionInput {
        let value = input.offset.as_ref().and_then(|offset| {
            let distance = self
                .parameters
                .length_dim(&offset.expression, offset.against);
            if let Some(distance) = &distance {
                mark_dim_bound(&mut self.bound, self.operation, distance);
            }
            distance.map(ScalarDimension::Length)
        });
        self.complete &= value.is_some() == input.offset.is_some();
        self.complete &= input.sense != DatumSense::Unread;
        self.complete &= input.target.is_ok();
        let reference = match &input.target {
            Ok(target) => self.reference(target),
            Err(_) => InputReference::Picks(unread()),
        };
        // An offset without its distance says nothing of the reference.
        let stated = value.is_some() || input.offset.is_none();
        ConstructionInput {
            role: stated.then(|| role(input.subject, input.relation.clone())),
            reference: Some(reference),
            value,
            reversed: match input.sense {
                DatumSense::Reversed(reversed) => Some(reversed),
                DatumSense::Same | DatumSense::Unread => None,
            },
            ..ConstructionInput::new()
        }
    }

    fn reference(&mut self, target: &NamedDatumTarget) -> InputReference {
        match target {
            DatumTarget::Face(face) => picks(PickTarget::Entity(picked_face(face))),
            DatumTarget::Edge(edge) => picks(PickTarget::Entity(picked_edge(edge))),
            DatumTarget::Datum { operation, part } => picks(PickTarget::Datum {
                feature: operation.clone(),
                part: part.map(DatumPart::Principal),
            }),
            DatumTarget::Direction(direction) => InputReference::Built(Box::new(
                AnyConstruction::Direction(Construction::new(Vec::new(), Some(*direction))),
            )),
            DatumTarget::Point(point) => InputReference::Built(Box::new(AnyConstruction::Point(
                Construction::new(Vec::new(), Some(*point)),
            ))),
            DatumTarget::PointOnEdge { edge, position } => {
                // The role of its parameter on the edge is not known.
                self.complete = false;
                let on_edge = ConstructionInput {
                    role: Some(role(Subject::Whole, Relation::Coincident)),
                    reference: Some(picks(PickTarget::Entity(picked_edge(edge)))),
                    ..ConstructionInput::new()
                };
                point(on_edge, *position)
            }
            DatumTarget::PointAt {
                coordinates,
                position,
            } => point(self.coordinates(coordinates), *position),
        }
    }

    fn coordinates(&mut self, coordinates: &[DatumCoordinate; 3]) -> ConstructionInput {
        let [x, y, z] = coordinates
            .each_ref()
            .map(|coordinate| self.coordinate(coordinate));
        let value = x.zip(y).zip(z);
        self.complete &= value.is_some();
        ConstructionInput {
            role: Some(role(Subject::Whole, Relation::Coordinates)),
            value: value.map(|((x, y), z)| ScalarDimension::Position { x, y, z }),
            ..ConstructionInput::new()
        }
    }

    fn coordinate(&mut self, coordinate: &DatumCoordinate) -> Option<Dimension<Length>> {
        if let Some(name) = &coordinate.expression {
            if let Some(length) = self.parameters.length_dim(name, false) {
                mark_dim_bound(&mut self.bound, self.operation, &length);
                return Some(length);
            }
            // An expression without the unit of a length cannot drive it.
            self.complete = false;
        }
        Length::new(coordinate.value).map(Dimension::Literal)
    }
}

fn point(input: ConstructionInput, position: FinitePoint3) -> InputReference {
    InputReference::Built(Box::new(AnyConstruction::Point(Construction::new(
        vec![input],
        Some(position),
    ))))
}

#[cfg(test)]
mod tests;
