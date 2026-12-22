// SPDX-License-Identifier: Apache-2.0
//! The selections, constructions, bound dimensions, and references a design
//! record holds.
//!
//! [`Walk`] visits a record and every value inside it that can hold a
//! selection, a construction, an expression, or a dimension, and collects
//! each selection and construction it reaches, each dimension that binds a
//! parameter, with the dimension's value type, and each record it names by a
//! typed id. The ids that a rule of their own resolves (picks, dimensions,
//! expressions, occurrence paths, and a sketch's own entities) are not among
//! those references. Every impl destructures its
//! type exhaustively, so a field or variant added to a design type is walked
//! or skipped by name, never silently. The family modules hold one impl per
//! design type that reaches a selection or a dimension; this module holds the
//! impls of the selection, construction, expression, and dimension types
//! themselves.

/// Implements [`Walk`] for each listed type. An entry states the type's fields,
/// or its variants, as the patterns that destructure it: the walk visits every
/// name a pattern binds, in written order, and `_` skips a field.
macro_rules! collect_fields {
    ($($shape:ident $type:ty $(where $param:ident $(: $bound:path)?)? { $($body:tt)* })*) => {$(
        impl<$($param $(: $bound)?)?> Walk for $type {
            fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
                crate::walk_bound::walk_bound!(self, into, $shape { $($body)* })
            }
        }
    )*};
}
mod assembly;
mod body;
mod datum;
mod dressup;
mod root;
mod shared;
mod sheet_metal;
mod sketch;
mod surface;
mod swept;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, DepthGuard};
use cadmpeg_core::CodecError;

use crate::assets::AssetId;
use crate::design::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, ConstructionKind, FrameValue,
    InputReference, PostStep, ScalarDimension,
};
use crate::design::dimension::Dimension;
use crate::design::expr::{Expression, MeasureTarget, Neutral, Node};
use crate::design::ids::SpreadsheetId;
use crate::design::ids::{ArrangementId, ContainerId, ParameterProgramId, SheetMetalRuleId};
use crate::design::ids::{ConfigurationId, FeatureId, ParameterId};
use crate::design::ids::{SketchId, SpatialSketchId};
use crate::design::selection::{
    Anchor, MemberOrder, Members, PickDomain, Picked, Picks, Propagation, RuleTerm, Selection,
    SelectionRule,
};
use crate::design::units::Quantity;
use crate::ids::{AppearanceId, OccurrenceId, PhysicalMaterialId, ProductDefinitionId};
use crate::scalar::Angle;
use crate::tessellation::TessellationId;

use super::dimensions::{value_type, Bound, ValueType};

/// A value that can hold selections, constructions, dimensions, or references.
pub(super) trait Walk {
    /// Collects every selection, construction, bound dimension, and reference
    /// this value holds into `into`, outermost first.
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError>;
}

/// Where an expression occurs inside a walked feature operation or sheet-metal
/// rule.
#[derive(Clone, Copy)]
pub(super) enum ExpressionPlace<'a> {
    /// A `Law::Expression`, with the quantity of its law's value type where
    /// that type is a quantity.
    Law(Option<Quantity>),
    /// An `AngleRange.value`, with the quantity its rule's `yields` states.
    BendAllowance(Option<Quantity>),
    /// A pattern instance's expression for the seed parameter it names.
    Seed(&'a str),
}

/// The kind of record a reference names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Named {
    Appearance,
    Arrangement,
    Asset,
    Configuration,
    Container,
    Definition,
    Feature,
    Material,
    Occurrence,
    Parameter,
    Program,
    Rule,
    /// The design scope of a definition.
    Scope,
    Sketch,
    SpatialSketch,
    Spreadsheet,
    Tessellation,
}

/// One record that a design record names.
#[derive(Clone, Copy)]
pub(super) struct Reference<'a> {
    pub(super) kind: Named,
    pub(super) id: &'a str,
}

/// The selections, constructions, expressions, and references one walk
/// reaches.
pub(super) struct Collect<'a, 'c> {
    ctx: &'c DecodeContext<'c>,
    /// The selections, construction references included, in walk order.
    pub(super) selections: Vec<SelectionView<'a>>,
    /// The constructions, nested ones included, in walk order.
    pub(super) constructions: Vec<ConstructionView<'a>>,
    /// Native option frames, including frames in lists.
    pub(super) native_frames: Vec<&'a FrameValue>,
    /// The expressions held inside feature operations and sheet-metal rules.
    pub(super) expressions: Vec<(ExpressionPlace<'a>, &'a Expression)>,
    /// The dimensions that bind a parameter.
    pub(super) dimensions: Vec<BoundDimension<'a>>,
    /// The operands an operation needs and the record does not state.
    pub(super) unread: Vec<&'static str>,
    /// The records the walked value names.
    pub(super) references: Vec<Reference<'a>>,
    /// Whether the walk is inside an assembly context's participants.
    in_participants: bool,
    /// Whether the walk is inside the angle of a rotation step.
    in_rotation: bool,
}

impl<'a, 'c> Collect<'a, 'c> {
    pub(super) const fn new(ctx: &'c DecodeContext<'c>) -> Self {
        Self {
            ctx,
            selections: Vec::new(),
            constructions: Vec::new(),
            native_frames: Vec::new(),
            expressions: Vec::new(),
            dimensions: Vec::new(),
            unread: Vec::new(),
            references: Vec::new(),
            in_participants: false,
            in_rotation: false,
        }
    }

    pub(super) fn push_expression(
        &mut self,
        place: ExpressionPlace<'a>,
        expression: &'a Expression,
    ) {
        self.expressions.push((place, expression));
    }

    /// Walks `value`, an operand that only a feature marked `unstated` leaves
    /// out.
    fn operand<T: Walk>(
        &mut self,
        value: Option<&'a T>,
        operand: &'static str,
    ) -> Result<(), CodecError> {
        if let Some(value) = value {
            return value.walk(self);
        }
        self.unread.push(operand);
        Ok(())
    }

    /// Records the definition whose design scope a record names.
    fn scope(&mut self, definition: &'a ProductDefinitionId) {
        self.references.push(Reference {
            kind: Named::Scope,
            id: definition.as_str(),
        });
    }

    /// Walks the angle of a rotation step.
    fn rotation(&mut self, angle: &'a Dimension<Angle>) -> Result<(), CodecError> {
        self.in_rotation = true;
        let walked = angle.walk(self);
        self.in_rotation = false;
        walked
    }

    /// Enters one level of a recursive design type.
    fn enter(&self, operation: &'static str) -> Result<DepthGuard<'c>, CodecError> {
        self.ctx.enter_nested(operation)
    }
}

/// One dimension that binds a parameter, with its value type.
pub(super) struct BoundDimension<'a> {
    /// The bound parameter.
    pub(super) parameter: &'a ParameterId,
    /// Whether the binding is `Negated`.
    pub(super) negated: bool,
    /// The dimension's value type.
    pub(super) value: ValueType,
    /// Whether the dimension is the angle of a rotation step, which a turn
    /// more or less leaves the same.
    pub(super) rotation: bool,
}

/// One selection, with its order marker erased.
pub(super) struct SelectionView<'a> {
    /// The state the picks resolve in.
    pub(super) at: &'a Anchor,
    /// The picks, or the rule that gives them.
    pub(super) picks: PicksView<'a>,
    /// Whether the picks preserve source order.
    pub(super) ordered: bool,
    /// Whether the selection is one of an assembly context's participants.
    pub(super) participants: bool,
}

/// The members of a selection, with the order marker erased.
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

/// One rule term, with the order marker erased.
pub(super) struct TermView<'a> {
    /// The rule.
    pub(super) rule: &'a SelectionRule,
    /// The seeds.
    pub(super) seeds: &'a [Picked],
    /// The propagation.
    pub(super) propagation: Option<&'a Propagation>,
}

impl<'a> SelectionView<'a> {
    /// Every pick of the selection: listed picks, seeds, the picks a rule
    /// names, its cached result, and the limiting picks of each domain.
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
        let mut all = Vec::with_capacity(stack.len());
        while let Some(pick) = stack.pop() {
            all.push(pick);
            if let Some(PickDomain::Limits { start, end }) = &pick.domain {
                stack.extend(start.as_deref());
                stack.extend(end.as_deref());
            }
        }
        all.reverse();
        all
    }
}

/// The picks a rule names beside its seeds.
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

/// The kind of element a construction builds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Point,
    Direction,
    Axis,
    Plane,
    Frame,
    Curve,
}

impl Kind {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Direction => "direction",
            Self::Axis => "axis",
            Self::Plane => "plane",
            Self::Frame => "frame",
            Self::Curve => "curve",
        }
    }
}

/// One construction, by its kind.
#[derive(Clone, Copy)]
pub(super) enum ConstructionView<'a> {
    Point(&'a Construction<kinds::Point>),
    Direction(&'a Construction<kinds::Direction>),
    Axis(&'a Construction<kinds::Axis>),
    Plane(&'a Construction<kinds::Plane>),
    Frame(&'a Construction<kinds::Frame>),
    Curve(&'a Construction<kinds::Curve>),
}

macro_rules! each_kind {
    ($view:expr, $construction:ident => $body:expr) => {
        match $view {
            ConstructionView::Point($construction) => $body,
            ConstructionView::Direction($construction) => $body,
            ConstructionView::Axis($construction) => $body,
            ConstructionView::Plane($construction) => $body,
            ConstructionView::Frame($construction) => $body,
            ConstructionView::Curve($construction) => $body,
        }
    };
}

impl<'a> ConstructionView<'a> {
    pub(super) const fn kind(self) -> Kind {
        match self {
            Self::Point(_) => Kind::Point,
            Self::Direction(_) => Kind::Direction,
            Self::Axis(_) => Kind::Axis,
            Self::Plane(_) => Kind::Plane,
            Self::Frame(_) => Kind::Frame,
            Self::Curve(_) => Kind::Curve,
        }
    }

    pub(super) fn inputs(self) -> &'a [ConstructionInput] {
        each_kind!(self, construction => &construction.inputs)
    }

    pub(super) fn after(self) -> &'a [PostStep] {
        each_kind!(self, construction => &construction.after)
    }

    pub(super) fn solution(self) -> Option<u32> {
        each_kind!(self, construction => construction.solution)
    }

    pub(super) fn has_resolved(self) -> bool {
        each_kind!(self, construction => construction.resolved.is_some())
    }

    pub(super) fn resolved_in(self) -> Vec<&'a ConfigurationId> {
        each_kind!(self, construction => construction.resolved_in.keys().collect())
    }
}

/// A construction kind whose constructions the walk can view.
pub(super) trait Viewed: ConstructionKind + Sized {
    fn view(construction: &Construction<Self>) -> ConstructionView<'_>;
}

macro_rules! viewed {
    ($($kind:ident),*) => {$(
        impl Viewed for kinds::$kind {
            fn view(construction: &Construction<Self>) -> ConstructionView<'_> {
                ConstructionView::$kind(construction)
            }
        }
    )*};
}

viewed!(Point, Direction, Axis, Plane, Frame, Curve);

impl<K: Viewed> Walk for Construction<K> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let _depth = into.enter("construction")?;
        let Self {
            inputs,
            after,
            solution: _,
            mode,
            resolved: _,
            resolved_in: _,
        } = self;
        after.walk(into)?;
        into.constructions.push(K::view(self));
        for input in inputs {
            input.walk(into)?;
        }
        mode.walk(into)
    }
}

collect_fields! {
    struct ConstructionInput { role: _, value, reference, reversed: _ }
}

impl Walk for InputReference {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Picks(selection) => selection.walk(into),
            Self::Built(construction) => construction.walk(into),
        }
    }
}

impl Walk for AnyConstruction {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Point(construction) => construction.walk(into),
            Self::Direction(construction) => construction.walk(into),
            Self::Axis(construction) => construction.walk(into),
            Self::Plane(construction) => construction.walk(into),
            Self::Frame(construction) => construction.walk(into),
            Self::Curve(construction) => construction.walk(into),
        }
    }
}

impl<O: MemberOrder> Walk for Selection<O> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            at,
            picks,
            native: _,
        } = self;
        let picks = match picks {
            Picks::Unread => PicksView::Unread,
            Picks::Named(picks) => PicksView::Named(picks.as_slice()),
            Picks::Rule {
                terms,
                excluded,
                resolved,
            } => {
                for term in terms.iter().chain(excluded) {
                    term.propagation.walk(into)?;
                }
                PicksView::Rule {
                    terms: terms.iter().map(term_view).collect(),
                    excluded: excluded.iter().map(term_view).collect(),
                    resolved: resolved.as_ref().map(Members::as_slice),
                }
            }
        };
        into.selections.push(SelectionView {
            at,
            picks,
            ordered: !O::SORTED,
            participants: into.in_participants,
        });
        Ok(())
    }
}

/// A pick outside a selection is checked by the record that holds it.
impl Walk for Picked {
    fn walk<'a>(&'a self, _: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        Ok(())
    }
}

impl<R> Walk for Expression<R> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Neutral(neutral) => neutral.walk(into),
            Self::Source { .. } => Ok(()),
        }
    }
}

impl<R> Walk for Neutral<R> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let mut stack: Vec<&'a Node<R>> = vec![&self.0];
        while let Some(node) = stack.pop() {
            if let Node::Measure(measure) = node {
                if let MeasureTarget::Selection(selection) = &measure.of {
                    selection.walk(into)?;
                }
                continue;
            }
            let operands: Vec<_> = node.operands().collect();
            stack.extend(operands.into_iter().rev());
        }
        Ok(())
    }
}

impl Walk for PostStep {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Flip(f0) => f0.walk(into),
            Self::Translate { axis: _, distance } => distance.walk(into),
            Self::Rotate { axis: _, angle } => into.rotation(angle),
            Self::AxisRotate { axis, angle } => {
                axis.walk(into)?;
                into.rotation(angle)
            }
            Self::Fixed(_) => Ok(()),
        }
    }
}

impl Walk for ScalarDimension {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Length(f0) => f0.walk(into),
            Self::Angle(f0) => f0.walk(into),
            Self::Ratio(f0) => f0.walk(into),
            Self::Uv { u, v } => {
                u.walk(into)?;
                v.walk(into)?;
                Ok(())
            }
            Self::Position { x, y, z } => {
                x.walk(into)?;
                y.walk(into)?;
                z.walk(into)?;
                Ok(())
            }
            Self::Components { x, y, z } => {
                x.walk(into)?;
                y.walk(into)?;
                z.walk(into)?;
                Ok(())
            }
            Self::PlaneEquation { a, b, c, d } => {
                a.walk(into)?;
                b.walk(into)?;
                c.walk(into)?;
                d.walk(into)?;
                Ok(())
            }
            Self::ParameterRatio(f0) => f0.walk(into),
        }
    }
}

impl Walk for Propagation {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::Connected {
                continuity: _,
                angle,
                gap,
            } => {
                angle.walk(into)?;
                gap.walk(into)
            }
            Self::Off | Self::Minimal | Self::Native(_) => Ok(()),
        }
    }
}

impl<T: Bound> Walk for Dimension<T> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let (parameter, negated) = match self {
            Self::Literal(_) => return Ok(()),
            Self::Parameter(parameter) => (parameter, false),
            Self::Negated(parameter) => (parameter, true),
        };
        into.dimensions.push(BoundDimension {
            parameter,
            negated,
            value: value_type::<T>(),
            rotation: into.in_rotation,
        });
        Ok(())
    }
}

macro_rules! references {
    ($($id:ty => $kind:ident),* $(,)?) => {$(
        impl Walk for $id {
            fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
                into.references.push(Reference {
                    kind: Named::$kind,
                    id: self.as_str(),
                });
                Ok(())
            }
        }
    )*};
}

references! {
    AppearanceId => Appearance,
    ArrangementId => Arrangement,
    AssetId => Asset,
    ConfigurationId => Configuration,
    ContainerId => Container,
    FeatureId => Feature,
    OccurrenceId => Occurrence,
    ParameterId => Parameter,
    ParameterProgramId => Program,
    PhysicalMaterialId => Material,
    ProductDefinitionId => Definition,
    SheetMetalRuleId => Rule,
    SketchId => Sketch,
    SpatialSketchId => SpatialSketch,
    SpreadsheetId => Spreadsheet,
    TessellationId => Tessellation,
}

impl Walk for bool {
    fn walk<'a>(&'a self, _: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        Ok(())
    }
}

impl<T: Walk> Walk for Option<T> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        self.as_ref().map_or(Ok(()), |value| value.walk(into))
    }
}

impl<T: Walk + ?Sized> Walk for Box<T> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        (**self).walk(into)
    }
}

impl<T: Walk> Walk for [T] {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        self.iter().try_for_each(|value| value.walk(into))
    }
}

impl<T: Walk> Walk for Vec<T> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        self.as_slice().walk(into)
    }
}

impl<T: Walk, const N: usize> Walk for [T; N] {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        self.as_slice().walk(into)
    }
}

impl<T: Walk> Walk for BTreeSet<T> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        self.iter().try_for_each(|value| value.walk(into))
    }
}

impl<K, V: Walk> Walk for BTreeMap<K, V> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        self.values().try_for_each(|value| value.walk(into))
    }
}

impl<T: Walk, O> Walk for Members<T, O> {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        self.as_slice().walk(into)
    }
}
