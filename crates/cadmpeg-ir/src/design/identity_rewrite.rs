// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by the design references that model-class
//! records hold.

use super::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, InputReference,
};
use super::dimension::{Dimension, ParameterRef};
use super::expr::{Expression, ExpressionToken, Neutral, Node};
use super::names::CodecId;
use super::options::NativeOption;
use super::refs::ConfigurationRef;
use super::selection::{
    Keyed, MemberOrder, Members, Ordered, PickDomain, PickResolution, Picked, Unordered,
    UnresolvedPick,
};
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

impl<T: Ord + RewriteIdentities> RewriteIdentities for std::collections::BTreeSet<T> {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self {
            value.visit_identity_references(ctx, visitor)?;
        }
        Ok(())
    }

    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let _depth = ctx.enter_nested("rewrite structured name set")?;
        let mut values = Self::new();
        for value in self {
            if !values.insert(value.rewrite_identities(ctx, map)?) {
                return Err(CodecError::malformed(
                    "rewritten name set repeats an identity",
                ));
            }
        }
        Ok(values)
    }
}

impl<T, P: RewriteIdentities> RewriteIdentities for Dimension<T, P> {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Literal(_) => Ok(()),
            Self::Parameter(parameter) | Self::Negated(parameter) => {
                parameter.visit_identity_references(ctx, visitor)
            }
        }
    }

    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        Ok(match self {
            Self::Literal(value) => Self::Literal(value),
            Self::Parameter(parameter) => Self::Parameter(parameter.rewrite_identities(ctx, map)?),
            Self::Negated(parameter) => Self::Negated(parameter.rewrite_identities(ctx, map)?),
        })
    }
}

impl<T: Keyed + RewriteIdentities, O: MemberOrder> RewriteIdentities for Members<T, O> {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self.as_slice() {
            value.visit_identity_references(ctx, visitor)?;
        }
        Ok(())
    }

    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        Self::new(self.into_vec().rewrite_identities(ctx, map)?).map_err(CodecError::malformed)
    }
}

rewrite_scalar!(CodecId);

impl RewriteIdentities for ConfigurationRef {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Local(id) => id.visit_identity_references(ctx, visitor),
            Self::Named(_) => Ok(()),
        }
    }
    fn rewrite_identities(
        self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        Ok(match self {
            Self::Local(id) => Self::Local(id.rewrite_identities(ctx, map)?),
            literal @ Self::Named(_) => literal,
        })
    }
}

rewrite_record_identity!(Picked, []; {target, context, native, domain, witness, resolved, resolution});
rewrite_enum_identity!(PickResolution, []; {Alias, Unresolved(value)});
rewrite_record_identity!(UnresolvedPick, []; {candidates}; literal {reason});

rewrite_record_identity!(Construction<kinds::Point>, []; {inputs, after, solution, mode, resolved, resolved_in});
rewrite_record_identity!(Construction<kinds::Direction>, []; {inputs, after, solution, mode, resolved, resolved_in});
rewrite_record_identity!(Construction<kinds::Axis>, []; {inputs, after, solution, mode, resolved, resolved_in});
rewrite_record_identity!(Construction<kinds::Plane>, []; {inputs, after, solution, mode, resolved, resolved_in});
rewrite_record_identity!(Construction<kinds::Frame>, []; {inputs, after, solution, mode, resolved, resolved_in});
rewrite_record_identity!(Construction<kinds::Curve>, []; {inputs, after, solution, mode, resolved, resolved_in});
rewrite_enum_identity!(NativeOption, []; {Bool(value), Integer(value), Real(value), Length(value), Angle(value), Text(value), Blank(value), Selection(value), OrderedSelection(value), Point(value), Vector(value), Frame(value), List(value)});

/// The parameter references of an expression: the `Reference` leaves of its
/// tree, walked on a work stack since a tree is deeper than the ceiling that
/// admits it, and the `Reference` tokens of its source text. A measure's
/// selection is design content, which has no identity rewrite.
impl RewriteIdentities for Expression {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Neutral(Neutral(root)) => {
                let mut pending = vec![root];
                while let Some(node) = pending.pop() {
                    if let Node::Reference(reference) = node {
                        reference.visit_identity_references(ctx, visitor)?;
                    }
                    pending.extend(node.operands());
                }
                Ok(())
            }
            Self::Source {
                dialect: _,
                tokens,
                unplaced,
            } => tokens
                .iter()
                .filter_map(ExpressionToken::reference)
                .chain(unplaced)
                .try_for_each(|reference| reference.visit_identity_references(ctx, visitor)),
        }
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        let mut rewrite = |reference: &mut ParameterRef| -> Result<(), CodecError> {
            *reference = reference.clone().rewrite_identities(ctx, map)?;
            Ok(())
        };
        match &mut self {
            Self::Neutral(Neutral(root)) => {
                let mut pending = vec![root];
                while let Some(node) = pending.pop() {
                    if let Node::Reference(reference) = node {
                        rewrite(reference)?;
                    }
                    pending.extend(node.operands_mut());
                }
            }
            Self::Source {
                dialect: _,
                tokens,
                unplaced,
            } => {
                for token in tokens {
                    if let ExpressionToken::Reference(reference) = token {
                        rewrite(reference)?;
                    }
                }
                unplaced.iter_mut().try_for_each(rewrite)?;
            }
        }
        Ok(self)
    }
}

impl<T: crate::one_zero::OneZero, P: crate::one_zero::OneZero> crate::one_zero::OneZero
    for Dimension<T, P>
{
    fn one_zero(&mut self) {
        match self {
            Self::Literal(value) => crate::one_zero::OneZero::one_zero(value),
            Self::Parameter(value) | Self::Negated(value) => {
                crate::one_zero::OneZero::one_zero(value);
            }
        }
    }
}

impl<R: crate::one_zero::OneZero> crate::one_zero::OneZero for Neutral<R> {
    fn one_zero(&mut self) {
        let mut pending = vec![&mut self.0];
        while let Some(node) = pending.pop() {
            match &mut *node {
                Node::Number { value, unit: _ } => crate::one_zero::OneZero::one_zero(value),
                Node::Reference(reference) => crate::one_zero::OneZero::one_zero(reference),
                Node::Measure(measure) => crate::one_zero::OneZero::one_zero(measure),
                Node::Constant(_)
                | Node::Boolean(_)
                | Node::Text(_)
                | Node::LawParameter
                | Node::Bend(_)
                | Node::Unary { .. }
                | Node::Binary { .. }
                | Node::Sum { .. }
                | Node::Product { .. }
                | Node::All(_)
                | Node::Any(_)
                | Node::Call { .. }
                | Node::If { .. } => {}
            }
            pending.extend(node.operands_mut());
        }
    }
}

impl<R: crate::one_zero::OneZero> crate::one_zero::OneZero for ExpressionToken<R> {
    fn one_zero(&mut self) {
        match self {
            Self::Text(value) => crate::one_zero::OneZero::one_zero(value),
            Self::Reference(reference) => crate::one_zero::OneZero::one_zero(reference),
        }
    }
}

impl<R: crate::one_zero::OneZero> crate::one_zero::OneZero for Expression<R> {
    fn one_zero(&mut self) {
        match self {
            Self::Neutral(neutral) => crate::one_zero::OneZero::one_zero(neutral),
            Self::Source {
                dialect,
                tokens,
                unplaced,
            } => {
                crate::one_zero::OneZero::one_zero(dialect);
                crate::one_zero::OneZero::one_zero(tokens);
                crate::one_zero::OneZero::one_zero(unplaced);
            }
        }
    }
}

impl crate::one_zero::OneZero for Ordered {
    fn one_zero(&mut self) {}
}
impl crate::one_zero::OneZero for Unordered {
    fn one_zero(&mut self) {}
}

impl crate::one_zero::OneZero for PickResolution {
    fn one_zero(&mut self) {
        match self {
            Self::Alias => {}
            Self::Unresolved(unresolved) => unresolved.candidates.one_zero(),
        }
    }
}

impl crate::one_zero::OneZero for Picked {
    fn one_zero(&mut self) {
        let mut pending = vec![self];
        while let Some(pick) = pending.pop() {
            let Self {
                target,
                context,
                native,
                domain,
                witness,
                resolved,
                resolution,
            } = pick;
            target.one_zero();
            context.one_zero();
            native.one_zero();
            witness.one_zero();
            resolved.one_zero();
            resolution.one_zero();
            if let Some(domain) = domain {
                match domain {
                    PickDomain::EdgeInterval { start, end } => {
                        start.one_zero();
                        end.one_zero();
                    }
                    PickDomain::Limits { start, end } => {
                        pending.extend(start.iter_mut().map(Box::as_mut));
                        pending.extend(end.iter_mut().map(Box::as_mut));
                    }
                    PickDomain::Fragment(value) => value.one_zero(),
                    PickDomain::Containing(value) => value.one_zero(),
                }
            }
        }
    }
}

impl crate::one_zero::OneZero for NativeOption {
    fn one_zero(&mut self) {
        let mut pending = vec![self];
        while let Some(option) = pending.pop() {
            match option {
                Self::Bool(value) => value.one_zero(),
                Self::Integer(value) => value.one_zero(),
                Self::Real(value) => value.one_zero(),
                Self::Length(value) => value.one_zero(),
                Self::Angle(value) => value.one_zero(),
                Self::Text(value) => value.one_zero(),
                Self::Blank(value) => value.one_zero(),
                Self::Selection(value) => value.one_zero(),
                Self::OrderedSelection(value) => value.one_zero(),
                Self::Point(value) => value.one_zero(),
                Self::Vector(value) => value.one_zero(),
                Self::Frame(value) => value.one_zero(),
                Self::List(values) => pending.extend(values.iter_mut()),
            }
        }
    }
}

fn one_zero_construction_fields<'a, K>(
    construction: &'a mut Construction<K>,
    pending: &mut Vec<&'a mut AnyConstruction>,
) where
    K: super::construction::ConstructionKind,
    K::Value: crate::one_zero::OneZero,
{
    use crate::one_zero::OneZero;
    let Construction {
        inputs,
        after,
        solution,
        mode,
        resolved,
        resolved_in,
    } = construction;
    for input in inputs {
        let ConstructionInput {
            role,
            reference,
            value,
            reversed,
        } = input;
        role.one_zero();
        value.one_zero();
        reversed.one_zero();
        if let Some(reference) = reference {
            match reference {
                InputReference::Picks(selection) => selection.one_zero(),
                InputReference::Built(nested) => pending.push(nested.as_mut()),
            }
        }
    }
    after.one_zero();
    solution.one_zero();
    mode.one_zero();
    resolved.one_zero();
    resolved_in.one_zero();
}

impl<K> crate::one_zero::OneZero for Construction<K>
where
    K: super::construction::ConstructionKind,
    K::Value: crate::one_zero::OneZero,
{
    fn one_zero(&mut self) {
        let mut pending = Vec::new();
        one_zero_construction_fields(self, &mut pending);
        while let Some(nested) = pending.pop() {
            match nested {
                AnyConstruction::Point(value) => one_zero_construction_fields(value, &mut pending),
                AnyConstruction::Direction(value) => {
                    one_zero_construction_fields(value, &mut pending);
                }
                AnyConstruction::Axis(value) => one_zero_construction_fields(value, &mut pending),
                AnyConstruction::Plane(value) => one_zero_construction_fields(value, &mut pending),
                AnyConstruction::Frame(value) => one_zero_construction_fields(value, &mut pending),
                AnyConstruction::Curve(value) => one_zero_construction_fields(value, &mut pending),
            }
        }
    }
}
