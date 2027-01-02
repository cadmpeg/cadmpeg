// SPDX-License-Identifier: Apache-2.0
//! The operands of an extrude that the decoder reads.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeDraft};
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, SolidOutput, SymmetricMeasure, Targets, Thickness, ThinWall,
};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::Length;

use super::{
    feature_boolean, mark_dim_bound, picked_face, resolved_construction, unread, Operands,
    ParameterIndex, Stated,
};
use crate::native::operation::{Extrude as ExtrudeRecord, NamedDatumTarget, Operation};
use crate::om::datum_definitions::extrudes::{DirectionSource, ThinOffsets};
use crate::om::datum_definitions::DatumTarget;
use crate::om::feature_constructions::{ResolvedExtrudeLimit, ResolvedExtrudeLimits};

struct Operand<'a> {
    value: &'a ExtrudeRecord,
    operation: &'a Operation,
    parameters: &'a ParameterIndex<'a>,
    bound: BTreeSet<String>,
    /// Each selection names what it selects.
    named: bool,
}

pub(super) fn state(
    value: &ExtrudeRecord,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
    emitted_sketches: &BTreeSet<SketchId>,
) -> Stated {
    let mut operand = Operand {
        value,
        operation,
        parameters,
        bound: BTreeSet::new(),
        named: true,
    };
    let native = value
        .profile
        .clone()
        .and_then(|profile| vec![profile].try_into().ok());
    let profile = Selection {
        native,
        ..Selection::new(Anchor::Input, operand.profile(emitted_sketches))
    };
    let direction = operand.direction(emitted_sketches);
    let span = operand.span();
    let boolean = value
        .boolean
        .map(|mode| feature_boolean(mode, operation))
        .or_else(|| value.new_body.then_some(Boolean::NewBody));
    if let Some(Boolean::Apply {
        targets: Some(Targets::Selected(targets)),
        ..
    }) = &boolean
    {
        operand.named &= is_named(targets);
    }
    let body = match &value.wall {
        Some(offsets) => Some(BodyForm::Thin(ThinWall::new(operand.thickness(offsets)))),
        None => value.form.clone(),
    };
    let draft = value.taper.as_ref().and_then(|angle| {
        let angle = parameters.angle_dim(angle, false)?;
        mark_dim_bound(&mut operand.bound, operation, &angle);
        Some(ExtrudeDraft {
            end: Some(angle),
            ..ExtrudeDraft::new()
        })
    });
    let stated = value.operands_read
        && direction.is_some()
        && span.is_some()
        && boolean.is_some()
        && body.is_some()
        && draft.is_some() == value.taper.is_some();
    let operands = match (stated, operand.named) {
        (true, true) => Operands::Read,
        (true, false) => Operands::InputUnread,
        (false, _) => Operands::PartlyRead,
    };
    Stated {
        operation: FeatureOperation::Extrude(Box::new(Extrude {
            direction,
            span,
            draft,
            ..Extrude::new(
                profile,
                SolidOutput {
                    body,
                    boolean,
                    ..SolidOutput::new()
                },
            )
        })),
        operands,
        bound: operand.bound,
    }
}

const fn is_named<O: MemberOrder>(selection: &Selection<O>) -> bool {
    !matches!(selection.picks, Picks::Unread)
}

impl Operand<'_> {
    fn profile<O: MemberOrder>(&mut self, emitted_sketches: &BTreeSet<SketchId>) -> Picks<O> {
        let curves = self
            .value
            .curves
            .iter()
            .map(|curve| Picked::new(PickTarget::SketchEntity(curve.clone())))
            .collect::<Vec<_>>();
        let picks = Some(curves)
            .filter(|curves| !curves.is_empty())
            .and_then(|curves| Members::new(curves).ok())
            .or_else(|| {
                let sketch = self.value.sketch.as_ref()?;
                emitted_sketches
                    .contains(sketch)
                    .then(|| Members::one(Picked::new(PickTarget::Sketch(sketch.clone()))))
            });
        self.named &= picks.is_some();
        picks.map_or(Picks::Unread, Picks::Named)
    }

    fn direction(&mut self, emitted_sketches: &BTreeSet<SketchId>) -> Option<ExtrudeDirection> {
        let vector = self.value.direction?;
        let source = self.value.source.as_ref();
        let source = source.filter(|source| match source {
            DirectionSource::Sketch { sketch, .. } => emitted_sketches.contains(sketch),
            DirectionSource::Fixed | DirectionSource::Face { .. } => true,
        });
        let inputs = match source {
            Some(DirectionSource::Fixed) => Vec::new(),
            Some(DirectionSource::Sketch { sketch, against })
                if self.value.sketch.as_ref() == Some(sketch) =>
            {
                return Some(ExtrudeDirection::ProfileNormal {
                    reversed: Some(Dimension::Literal(*against)),
                });
            }
            Some(DirectionSource::Sketch { sketch, against }) => {
                vec![normal_of(PickTarget::Sketch(sketch.clone()), *against)]
            }
            Some(DirectionSource::Face { face, against }) => {
                vec![normal_of(PickTarget::Entity(picked_face(face)), *against)]
            }
            None => {
                self.named = false;
                return Some(along(resolved_construction(Some(vector))));
            }
        };
        Some(along(Construction::new(inputs, Some(vector))))
    }

    fn span(&mut self) -> Option<Span<Length>> {
        let value = self.value;
        match value.limits.as_ref()? {
            ResolvedExtrudeLimits::Between { start, end } => {
                let [start_face, end_face] = &value.until;
                let start = self.limit(start, start_face.as_ref(), true)?;
                let end = self.limit(end, end_face.as_ref(), false)?;
                Some(Span::between(start, end))
            }
            ResolvedExtrudeLimits::SymmetricTotal(total_expression) => {
                let amount = self.parameters.nonzero_length_dim(total_expression)?;
                mark_dim_bound(&mut self.bound, self.operation, &amount);
                Some(Span::symmetric(amount, SymmetricMeasure::Total))
            }
        }
    }

    fn limit(
        &mut self,
        limit: &ResolvedExtrudeLimit,
        face: Option<&NamedDatumTarget>,
        against: bool,
    ) -> Option<Limit<Length>> {
        Some(match limit {
            ResolvedExtrudeLimit::Distance(name) => {
                let dim = self.parameters.length_dim(name, against)?;
                mark_dim_bound(&mut self.bound, self.operation, &dim);
                Limit::Amount(dim)
            }
            ResolvedExtrudeLimit::ThroughAll => Limit::ThroughAll,
            ResolvedExtrudeLimit::Next => Limit::Next,
            ResolvedExtrudeLimit::Selected => {
                let target = face.map_or_else(unread, until);
                self.named &= is_named(&target);
                Limit::ToGeometry {
                    target,
                    offset: None,
                    extend: None,
                    far: None,
                }
            }
        })
    }

    /// The thickness of a wall with one offset of 0 is the other offset. Which
    /// side of the profile an offset is on is not known.
    fn thickness(&mut self, offsets: &ThinOffsets) -> Thickness {
        let ThinOffsets { start, end } = offsets;
        let is_zero = |name: &str| {
            let parameter = self.parameters.unique(name, Quantity::LENGTH);
            parameter.and_then(ParameterIndex::cached_number) == Some(0.0)
        };
        let offset = match (is_zero(start), is_zero(end)) {
            (true, false) => Some(end),
            (false, true) => Some(start),
            _ => None,
        };
        let offset = offset.and_then(|name| self.parameters.positive_abs_length_dim(name));
        if let Some((value, _)) = offset {
            mark_dim_bound(&mut self.bound, self.operation, &value);
            return Thickness::OneSide {
                value: Some(value),
                side: None,
            };
        }
        NonBlankString::new(format!("start {start}, end {end}")).map_or(
            Thickness::OneSide {
                value: None,
                side: None,
            },
            Thickness::Native,
        )
    }
}

fn along(
    direction: Construction<cadmpeg_ir::design::construction::kinds::Direction>,
) -> ExtrudeDirection {
    ExtrudeDirection::Along {
        direction: Box::new(direction),
        lengths_along_normal: None,
    }
}

/// The direction along the normal of `target`, or against it.
fn normal_of(target: PickTarget, against: bool) -> ConstructionInput {
    let pick = Selection::one(Anchor::Input, Picked::new(target));
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Parallel,
        }),
        reference: Some(InputReference::Picks(pick)),
        reversed: Some(against),
        ..ConstructionInput::new()
    }
}

fn until(target: &NamedDatumTarget) -> SetSelection {
    let target = match target {
        DatumTarget::Face(face) => PickTarget::Entity(picked_face(face)),
        DatumTarget::Datum { operation, part } => PickTarget::Datum {
            feature: operation.clone(),
            part: part.map(cadmpeg_ir::design::selection::DatumPart::Principal),
        },
        _ => return unread(),
    };
    Selection::one(Anchor::Input, Picked::new(target))
}

#[cfg(test)]
mod tests;
