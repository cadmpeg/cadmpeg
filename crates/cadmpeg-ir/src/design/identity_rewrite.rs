// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by the design references that model-class
//! records hold.

use super::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, InputReference,
};
use super::dimension::Dimension;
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
        self.visit_typed_references(ctx, &mut |id, _| visitor(id))
    }
    fn visit_typed_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(
            &str,
            crate::schema::rewrite::typed::ReferenceKind,
        ) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self {
            value.visit_typed_references(ctx, visitor)?;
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
        self.visit_typed_references(ctx, &mut |id, _| visitor(id))
    }
    fn visit_typed_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(
            &str,
            crate::schema::rewrite::typed::ReferenceKind,
        ) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Literal(_) => Ok(()),
            Self::Parameter(parameter) | Self::Negated(parameter) => {
                parameter.visit_typed_references(ctx, visitor)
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
        self.visit_typed_references(ctx, &mut |id, _| visitor(id))
    }
    fn visit_typed_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(
            &str,
            crate::schema::rewrite::typed::ReferenceKind,
        ) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        for value in self.as_slice() {
            value.visit_typed_references(ctx, visitor)?;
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
        self.visit_typed_references(ctx, &mut |id, _| visitor(id))
    }
    fn visit_typed_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(
            &str,
            crate::schema::rewrite::typed::ReferenceKind,
        ) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Local(id) => id.visit_typed_references(ctx, visitor),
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
rewrite_enum_identity!(NativeOption, []; {Bool(value), Integer(value), Real(value), Length(value), Angle(value), Area(value), Text(value), Blank(value), Selection(value), OrderedSelection(value), Point(value), Vector(value), Frame(value), List(value)});

/// The parameter references and measure-selection identities of an expression:
/// the `Reference` and `Measure` leaves of its tree, walked on a work stack
/// since a tree is deeper than the ceiling that admits it, and the `Reference`
/// tokens of its source text.
impl RewriteIdentities for Expression {
    fn visit_identity_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        self.visit_typed_references(ctx, &mut |id, _| visitor(id))
    }
    fn visit_typed_references(
        &self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(
            &str,
            crate::schema::rewrite::typed::ReferenceKind,
        ) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            Self::Neutral(Neutral(root)) => {
                let mut pending = vec![root];
                while let Some(node) = pending.pop() {
                    match node {
                        Node::Reference(reference) => {
                            reference.visit_typed_references(ctx, visitor)?;
                        }
                        Node::Measure(measure) => {
                            if let super::expr::MeasureTarget::Selection(selection) = &measure.of {
                                selection.visit_typed_references(ctx, visitor)?;
                            }
                        }
                        _ => {}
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
                .try_for_each(|reference| reference.visit_typed_references(ctx, visitor)),
        }
    }
    fn rewrite_identities(
        mut self,
        ctx: &DecodeContext<'_>,
        map: &mut IdentityMap<'_>,
    ) -> Result<Self, CodecError> {
        match &mut self {
            Self::Neutral(Neutral(root)) => {
                let mut pending = vec![root];
                while let Some(node) = pending.pop() {
                    match node {
                        Node::Reference(reference) => {
                            *reference = reference.clone().rewrite_identities(ctx, map)?;
                        }
                        Node::Measure(measure) => {
                            if let super::expr::MeasureTarget::Selection(selection) =
                                &mut measure.of
                            {
                                *selection = selection.clone().rewrite_identities(ctx, map)?;
                            }
                        }
                        _ => {}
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
                        *reference = reference.clone().rewrite_identities(ctx, map)?;
                    }
                }
                for reference in unplaced {
                    *reference = reference.clone().rewrite_identities(ctx, map)?;
                }
            }
        }
        Ok(self)
    }
}

impl<T: crate::nodes::Nodes, P: crate::nodes::Nodes> crate::nodes::Nodes for Dimension<T, P> {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        match self {
            Self::Literal(value) => crate::nodes::Nodes::nodes(value, visit),
            Self::Parameter(value) | Self::Negated(value) => {
                crate::nodes::Nodes::nodes(value, visit);
            }
        }
    }
}

impl<R: crate::nodes::Nodes> crate::nodes::Nodes for Neutral<R> {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        let mut pending = vec![&mut self.0];
        while let Some(node) = pending.pop() {
            match &mut *node {
                Node::Number { value, unit: _ } => crate::nodes::Nodes::nodes(value, visit),
                Node::Reference(reference) => crate::nodes::Nodes::nodes(reference, visit),
                Node::Measure(measure) => crate::nodes::Nodes::nodes(measure, visit),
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

impl<R: crate::nodes::Nodes> crate::nodes::Nodes for ExpressionToken<R> {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        match self {
            Self::Text(value) => crate::nodes::Nodes::nodes(value, visit),
            Self::Reference(reference) => crate::nodes::Nodes::nodes(reference, visit),
        }
    }
}

impl<R: crate::nodes::Nodes> crate::nodes::Nodes for Expression<R> {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        match self {
            Self::Neutral(neutral) => crate::nodes::Nodes::nodes(neutral, visit),
            Self::Source {
                dialect,
                tokens,
                unplaced,
            } => {
                crate::nodes::Nodes::nodes(dialect, visit);
                crate::nodes::Nodes::nodes(tokens, visit);
                crate::nodes::Nodes::nodes(unplaced, visit);
            }
        }
    }
}

impl crate::nodes::Nodes for Ordered {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, _: &mut Visitor) {}
}
impl crate::nodes::Nodes for Unordered {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, _: &mut Visitor) {}
}

impl crate::nodes::Nodes for PickResolution {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        match self {
            Self::Alias => {}
            Self::Unresolved(unresolved) => unresolved.candidates.nodes(visit),
        }
    }
}

impl crate::nodes::Nodes for Picked {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        let mut pending = vec![self];
        while let Some(pick) = pending.pop() {
            if !visit.node(pick) {
                continue;
            }
            let Self {
                target,
                context,
                native,
                domain,
                witness,
                resolved,
                resolution,
            } = pick;
            target.nodes(visit);
            context.nodes(visit);
            native.nodes(visit);
            witness.nodes(visit);
            resolved.nodes(visit);
            resolution.nodes(visit);
            if let Some(domain) = domain {
                match domain {
                    PickDomain::EdgeInterval { start, end } => {
                        start.nodes(visit);
                        end.nodes(visit);
                    }
                    PickDomain::Limits { start, end } => {
                        pending.extend(start.iter_mut().map(Box::as_mut));
                        pending.extend(end.iter_mut().map(Box::as_mut));
                    }
                    PickDomain::Fragment(value) => value.nodes(visit),
                    PickDomain::Containing(value) => value.nodes(visit),
                }
            }
        }
    }
}

impl crate::nodes::Nodes for NativeOption {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        let mut pending = vec![self];
        while let Some(option) = pending.pop() {
            match option {
                Self::Bool(value) => value.nodes(visit),
                Self::Integer(value) => value.nodes(visit),
                Self::Real(value) => value.nodes(visit),
                Self::Length(value) => value.nodes(visit),
                Self::Angle(value) => value.nodes(visit),
                Self::Area(value) => value.nodes(visit),
                Self::Text(value) => value.nodes(visit),
                Self::Blank(value) => value.nodes(visit),
                Self::Selection(value) => value.nodes(visit),
                Self::OrderedSelection(value) => value.nodes(visit),
                Self::Point(value) => value.nodes(visit),
                Self::Vector(value) => value.nodes(visit),
                Self::Frame(value) => value.nodes(visit),
                Self::List(values) => pending.extend(values.iter_mut()),
            }
        }
    }
}

fn construction_nodes<'a, K, Visitor: crate::nodes::Visit>(
    construction: &'a mut Construction<K>,
    pending: &mut Vec<&'a mut AnyConstruction>,
    visit: &mut Visitor,
) where
    K: super::construction::ConstructionKind + 'static,
    K::Value: crate::nodes::Nodes,
{
    use crate::nodes::Nodes;
    if !visit.node(construction) {
        return;
    }
    let Construction {
        inputs,
        after,
        solution,
        mode,
        resolved,
        resolved_in,
    } = construction;
    visit.construction(
        !inputs.is_empty() || !after.is_empty(),
        resolved,
        resolved_in,
    );
    for input in inputs {
        let ConstructionInput {
            role,
            reference,
            value,
            reversed,
        } = input;
        role.nodes(visit);
        value.nodes(visit);
        reversed.nodes(visit);
        if let Some(reference) = reference {
            match reference {
                InputReference::Picks(selection) => selection.nodes(visit),
                InputReference::Built(nested) => pending.push(nested.as_mut()),
            }
        }
    }
    after.nodes(visit);
    solution.nodes(visit);
    mode.nodes(visit);
    resolved.nodes(visit);
    resolved_in.nodes(visit);
}

impl<K> crate::nodes::Nodes for Construction<K>
where
    K: super::construction::ConstructionKind + 'static,
    K::Value: crate::nodes::Nodes,
{
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        let mut pending = Vec::new();
        construction_nodes(self, &mut pending, visit);
        while let Some(nested) = pending.pop() {
            match nested {
                AnyConstruction::Point(value) => construction_nodes(value, &mut pending, visit),
                AnyConstruction::Direction(value) => {
                    construction_nodes(value, &mut pending, visit);
                }
                AnyConstruction::Axis(value) => construction_nodes(value, &mut pending, visit),
                AnyConstruction::Plane(value) => construction_nodes(value, &mut pending, visit),
                AnyConstruction::Frame(value) => construction_nodes(value, &mut pending, visit),
                AnyConstruction::Curve(value) => construction_nodes(value, &mut pending, visit),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design::expr::{Measure, MeasureKind, MeasureTarget, Neutral, Node};
    use crate::design::ids::FeatureId;
    use crate::design::selection::{Anchor, PickTarget, Picked, Selection};

    #[test]
    fn expression_rewrites_and_visits_measure_selection_identities() {
        let old = FeatureId::mint("test:design:feature#old").unwrap();
        let new = FeatureId::mint("test:design:feature#new").unwrap();
        let expr: Expression = Expression::Neutral(Neutral(Node::Measure(Box::new(Measure::new(
            MeasureKind::Length,
            MeasureTarget::Selection(Selection::one(
                Anchor::Current,
                Picked::new(PickTarget::Feature(old.clone())),
            )),
        )))));
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut visited = Vec::new();
        expr.visit_identity_references(&ctx, &mut |id| {
            visited.push(id.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(visited, vec![old.as_str().to_owned()]);

        let mut map = IdentityMap::new(|id: &str| {
            Ok(if id == old.as_str() {
                new.as_str().to_owned()
            } else {
                id.to_owned()
            })
        });
        let rewritten = expr.rewrite_identities(&ctx, &mut map).unwrap();
        drop(map);
        let Expression::Neutral(Neutral(ref root)) = rewritten else {
            panic!("expected Neutral expression");
        };
        let Node::Measure(measure) = root else {
            panic!("expected Measure node");
        };
        let MeasureTarget::Selection(selection) = &measure.of else {
            panic!("expected Selection target");
        };
        let crate::design::selection::Picks::Named(picks) = &selection.picks else {
            panic!("expected Named picks");
        };
        assert_eq!(picks.as_slice()[0].target, PickTarget::Feature(new));
    }
}
