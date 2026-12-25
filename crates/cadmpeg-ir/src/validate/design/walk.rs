// SPDX-License-Identifier: Apache-2.0
//! The selections, constructions, bound dimensions, and references that one
//! design record holds, collected on one walk of the record
//! ([`crate::design::walk`]).

use cadmpeg_core::CodecError;

use crate::design::construction::{Construction, ConstructionKind, ConstructionView, FrameValue};
use crate::design::dimension::{Bound, Dimension};
use crate::design::expr::Expression;
use crate::design::ids::ParameterId;
use crate::design::options::NativeOptions;
use crate::design::selection::{
    Anchor, MemberOrder, Members, PickDomain, Picked, Picks, Propagation, RuleTerm, Selection,
    SelectionRule, SetSelection,
};
use crate::design::walk::{ExpressionPlace, Reference, Visit};
use crate::scalar::Angle;

use super::dimensions::{value_type, ValueType};

#[derive(Default)]
pub(super) struct Collect<'a> {
    pub(super) selections: Vec<SelectionView<'a>>,
    pub(super) constructions: Vec<ConstructionView<'a>>,
    pub(super) native_frames: Vec<&'a FrameValue>,
    pub(super) dimensions: Vec<BoundDimension<'a>>,
    pub(super) unread: Vec<&'static str>,
    pub(super) repeated_keys: Vec<&'a str>,
    pub(super) references: Vec<Reference<'a>>,
}

impl<'a> Collect<'a> {
    fn bound<T: Bound>(&mut self, dimension: &'a Dimension<T>, rotation: bool) {
        let (parameter, negated) = match dimension {
            Dimension::Literal(_) => return,
            Dimension::Parameter(parameter) => (parameter, false),
            Dimension::Negated(parameter) => (parameter, true),
        };
        self.dimensions.push(BoundDimension {
            parameter,
            negated,
            value: value_type::<T>(),
            rotation,
        });
    }
}

impl<'a> Visit<'a> for Collect<'a> {
    fn selection<O: MemberOrder>(&mut self, selection: &'a Selection<O>) -> Result<(), CodecError> {
        self.selections.push(SelectionView::of(selection, false));
        Ok(())
    }

    fn participants(&mut self, selection: &'a SetSelection) -> Result<(), CodecError> {
        self.selections.push(SelectionView::of(selection, true));
        Ok(())
    }

    fn construction<K: ConstructionKind>(
        &mut self,
        construction: &'a Construction<K>,
    ) -> Result<(), CodecError> {
        self.constructions.push(K::view(construction));
        Ok(())
    }

    fn dimension<T: Bound>(&mut self, dimension: &'a Dimension<T>) -> Result<(), CodecError> {
        self.bound(dimension, false);
        Ok(())
    }

    fn rotation(&mut self, angle: &'a Dimension<Angle>) -> Result<(), CodecError> {
        self.bound(angle, true);
        Ok(())
    }

    fn reference(&mut self, reference: Reference<'a>) -> Result<(), CodecError> {
        self.references.push(reference);
        Ok(())
    }

    fn frame(&mut self, frame: &'a FrameValue) -> Result<(), CodecError> {
        self.native_frames.push(frame);
        Ok(())
    }

    fn options(
        &mut self,
        native: &'a NativeOptions,
        settings: &'a NativeOptions,
    ) -> Result<(), CodecError> {
        self.repeated_keys.extend(
            native
                .keys()
                .filter(|key| settings.contains_key(*key))
                .map(crate::design::names::CodecName::as_str),
        );
        Ok(())
    }

    fn absent(&mut self, operand: &'static str) -> Result<(), CodecError> {
        self.unread.push(operand);
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Expressions<'a>(pub(super) Vec<(ExpressionPlace<'a>, &'a Expression)>);

impl<'a> Visit<'a> for Expressions<'a> {
    fn expression(
        &mut self,
        place: ExpressionPlace<'a>,
        expression: &'a Expression,
    ) -> Result<(), CodecError> {
        self.0.push((place, expression));
        Ok(())
    }
}

pub(super) struct BoundDimension<'a> {
    pub(super) parameter: &'a ParameterId,
    pub(super) negated: bool,
    pub(super) value: ValueType,
    pub(super) rotation: bool,
}

pub(super) struct SelectionView<'a> {
    pub(super) at: &'a Anchor,
    pub(super) picks: PicksView<'a>,
    pub(super) ordered: bool,
    pub(super) participants: bool,
}

pub(super) enum PicksView<'a> {
    /// The decoder did not read the members.
    Unread,
    /// A list of picks.
    Named(&'a [Picked]),
    /// A rule.
    Rule {
        /// The united terms.
        terms: Vec<TermView<'a>>,
        /// The removed terms.
        excluded: Vec<TermView<'a>>,
        /// The rule's cached result.
        resolved: Option<&'a [Picked]>,
    },
}

pub(super) struct TermView<'a> {
    pub(super) rule: &'a SelectionRule,
    pub(super) seeds: &'a [Picked],
    pub(super) propagation: Option<&'a Propagation>,
}

impl<'a> SelectionView<'a> {
    fn of<O: MemberOrder>(selection: &'a Selection<O>, participants: bool) -> Self {
        let picks = match &selection.picks {
            Picks::Unread => PicksView::Unread,
            Picks::Named(picks) => PicksView::Named(picks.as_slice()),
            Picks::Rule {
                terms,
                excluded,
                resolved,
            } => PicksView::Rule {
                terms: terms.iter().map(term_view).collect(),
                excluded: excluded.iter().map(term_view).collect(),
                resolved: resolved.as_ref().map(Members::as_slice),
            },
        };
        Self {
            at: &selection.at,
            picks,
            ordered: !O::SORTED,
            participants,
        }
    }

    pub(super) fn picks(&self) -> Vec<&'a Picked> {
        let mut stack: Vec<&'a Picked> = Vec::new();
        match &self.picks {
            PicksView::Unread => {}
            PicksView::Named(picks) => stack.extend(picks.iter()),
            PicksView::Rule {
                terms,
                excluded,
                resolved,
            } => {
                for term in terms.iter().chain(excluded) {
                    stack.extend(term.seeds);
                    stack.extend(rule_picks(term.rule));
                }
                stack.extend(resolved.iter().flat_map(|picks| picks.iter()));
            }
        }
        with_limits(stack)
    }
}

pub(super) fn with_limits(mut picks: Vec<&Picked>) -> Vec<&Picked> {
    let mut all = Vec::with_capacity(picks.len());
    while let Some(pick) = picks.pop() {
        all.push(pick);
        if let Some(PickDomain::Limits { start, end }) = &pick.domain {
            picks.extend(start.as_deref());
            picks.extend(end.as_deref());
        }
    }
    all.reverse();
    all
}

pub(super) fn rule_picks(rule: &SelectionRule) -> impl Iterator<Item = &Picked> {
    let (one, many): (Option<&Picked>, &[Picked]) = match rule {
        SelectionRule::Chain { end } => (end.as_deref(), &[]),
        SelectionRule::Region { boundary } => (None, boundary.as_slice()),
        SelectionRule::Intersection { with } => (None, with.as_slice()),
        SelectionRule::Explicit
        | SelectionRule::All { .. }
        | SelectionRule::Of { .. }
        | SelectionRule::LoopEdges
        | SelectionRule::Boundary
        | SelectionRule::Affected
        | SelectionRule::Native(_) => (None, &[]),
    };
    one.into_iter().chain(many)
}

fn term_view<O: MemberOrder>(term: &RuleTerm<O>) -> TermView<'_> {
    TermView {
        rule: &term.rule,
        seeds: term.seeds.as_slice(),
        propagation: term.propagation.as_ref(),
    }
}

#[cfg(test)]
mod tests;
