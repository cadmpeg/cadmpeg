// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by the design references that model-class
//! records hold.

use super::construction::{
    kinds, AnyConstruction, Construction, ConstructionInput, InputReference,
};
use super::dimension::{Dimension, DimensionStructName};
use super::expr::{Expression, ExpressionToken, Neutral, Node};
use super::names::CodecId;
use super::options::NativeOption;
use super::refs::ConfigurationRef;
use super::selection::{
    Keyed, MemberOrder, Members, Ordered, PickDomain, PickResolution, Picked, Unordered,
    UnresolvedPick,
};
use crate::nodes::Go as _;
use crate::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use serde::Serialize;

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

/// The values below one that a walk takes up, in the form of the walk.
trait Below {
    type Value;
    fn below(self) -> Vec<Self::Value>;
    fn unbox(self) -> Self::Value;
}

impl<R> Below for &mut Node<R> {
    type Value = Self;
    fn below(self) -> Vec<Self> {
        self.operands_mut().collect()
    }
    fn unbox(self) -> Self {
        self
    }
}

impl<R> Below for &Node<R> {
    type Value = Self;
    fn below(self) -> Vec<Self> {
        self.operands().collect()
    }
    fn unbox(self) -> Self {
        self
    }
}

impl<'a, T> Below for &'a mut Box<T> {
    type Value = &'a mut T;
    fn below(self) -> Vec<&'a mut T> {
        vec![self]
    }
    fn unbox(self) -> &'a mut T {
        self
    }
}

impl<'a, T> Below for &'a Box<T> {
    type Value = &'a T;
    fn below(self) -> Vec<&'a T> {
        vec![self]
    }
    fn unbox(self) -> &'a T {
        self
    }
}

walks!(
    [T: crate::nodes::Nodes + Serialize + DimensionStructName, P: crate::nodes::Nodes + Serialize]
    Dimension<T, P>,
    this,
    visit => {
        match this {
            Dimension::Literal(value) => {
                visit.dimension(T::DIMENSION_STRUCT, "literal", &|| json(value));
                value.go(visit);
            }
            Dimension::Parameter(value) => {
                visit.dimension(T::DIMENSION_STRUCT, "parameter", &|| json(value));
                value.go(visit);
            }
            Dimension::Negated(value) => {
                visit.dimension(T::DIMENSION_STRUCT, "negated", &|| json(value));
                value.go(visit);
            }
        }
    }
);

fn json<T: Serialize>(value: &T) -> Option<serde_json::Value> {
    cadmpeg_core::serde_erase::serialize_to_json_value(&|adapter| value.serialize(adapter)).ok()
}

walks!([R: crate::nodes::Nodes] Neutral<R>, this, visit => {
    let Neutral(root) = this;
    let mut pending = vec![root];
    while let Some(node) = pending.pop() {
        match node {
            Node::Number { value, unit: _ } => value.go(visit),
            Node::Reference(reference) => reference.go(visit),
            Node::Measure(measure) => measure.go(visit),
            other @ (Node::Constant(_)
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
            | Node::If { .. }) => pending.extend(other.below()),
        }
    }
});

walks!([R: crate::nodes::Nodes] ExpressionToken<R>, this, visit => {
    match this {
        ExpressionToken::Text(value) => value.go(visit),
        ExpressionToken::Reference(reference) => reference.go(visit),
    }
});

walks!([R: crate::nodes::Nodes] Expression<R>, this, visit => {
    match this {
        Expression::Neutral(neutral) => neutral.go(visit),
        Expression::Source {
            dialect,
            tokens,
            unplaced,
        } => {
            step!(visit, "dialect", dialect);
            step!(visit, "tokens", tokens);
            step!(visit, "unplaced", unplaced);
        }
    }
});

walks!([] Ordered, this, visit => {});
walks!([] Unordered, this, visit => {});

walks!([] PickResolution, this, visit => {
    match this {
        PickResolution::Alias => {}
        PickResolution::Unresolved(unresolved) => {
            let UnresolvedPick {
                reason: _,
                candidates,
            } = unresolved;
            step!(visit, "candidates", candidates);
        }
    }
});

walks!([] Picked, this, visit => {
    let mut pending = vec![(visit.mark(), this)];
    while let Some((way, pick)) = pending.pop() {
        visit.resume(way);
        if !visit.node(pick) {
            continue;
        }
        let Picked {
            target,
            context,
            native,
            domain,
            witness,
            resolved,
            resolution,
        } = pick;
        step!(visit, "target", target);
        step!(visit, "context", context);
        step!(visit, "native", native);
        step!(visit, "witness", witness);
        step!(visit, "resolved", resolved);
        step!(visit, "resolution", resolution);
        if let Some(domain) = domain {
            visit.enter(&"domain");
            match domain {
                PickDomain::EdgeInterval { start, end } => {
                    step!(visit, "start", start);
                    step!(visit, "end", end);
                }
                PickDomain::Limits { start, end } => {
                    for (name, limit) in [("start", start), ("end", end)] {
                        if let Some(limit) = limit {
                            visit.enter(&name);
                            pending.push((visit.mark(), limit.unbox()));
                            visit.leave();
                        }
                    }
                }
                PickDomain::Fragment(value) => value.go(visit),
                PickDomain::Containing(value) => value.go(visit),
            }
            visit.leave();
        }
    }
});

walks!([] NativeOption, this, visit => {
    let mut pending = vec![(visit.mark(), this)];
    while let Some((way, option)) = pending.pop() {
        visit.resume(way);
        match option {
            NativeOption::Bool(value) => step!(visit, "bool", value),
            NativeOption::Integer(value) => step!(visit, "integer", value),
            NativeOption::Real(value) => step!(visit, "real", value),
            NativeOption::Length(value) => step!(visit, "length", value),
            NativeOption::Angle(value) => step!(visit, "angle", value),
            NativeOption::Area(value) => step!(visit, "area", value),
            NativeOption::Text(value) => step!(visit, "text", value),
            NativeOption::Blank(value) => step!(visit, "blank", value),
            NativeOption::Selection(value) => step!(visit, "selection", value),
            NativeOption::OrderedSelection(value) => step!(visit, "ordered_selection", value),
            NativeOption::Point(value) => step!(visit, "point", value),
            NativeOption::Vector(value) => step!(visit, "vector", value),
            NativeOption::Frame(value) => step!(visit, "frame", value),
            NativeOption::List(values) => {
                visit.enter(&"list");
                for (index, value) in IntoIterator::into_iter(values).enumerate() {
                    visit.enter(&index);
                    pending.push((visit.mark(), value));
                    visit.leave();
                }
                visit.leave();
            }
        }
    }
});

/// Walks one construction, and keeps the constructions built inside it.
macro_rules! construction {
    ($construction:ident, $pending:ident, $visit:ident) => {
        if $visit.node($construction) {
            let Construction {
                inputs,
                after,
                solution,
                mode,
                resolved,
                resolved_in,
            } = $construction;
            $visit.construction(
                !inputs.is_empty() || !after.is_empty(),
                resolved,
                resolved_in,
            );
            for (index, input) in inputs.into_iter().enumerate() {
                let ConstructionInput {
                    role,
                    reference,
                    value,
                    reversed,
                } = input;
                $visit.enter(&"inputs");
                $visit.enter(&index);
                step!($visit, "role", role);
                step!($visit, "value", value);
                step!($visit, "reversed", reversed);
                if let Some(reference) = reference {
                    $visit.enter(&"reference");
                    match reference {
                        InputReference::Picks(selection) => selection.go($visit),
                        InputReference::Built(nested) => {
                            $pending.push(($visit.mark(), nested.unbox()));
                        }
                    }
                    $visit.leave();
                }
                $visit.leave();
                $visit.leave();
            }
            step!($visit, "after", after);
            step!($visit, "solution", solution);
            step!($visit, "mode", mode);
            step!($visit, "resolved", resolved);
            step!($visit, "resolved_in", resolved_in);
        }
    };
}

walks!(
    [K: super::construction::ConstructionKind<Value: crate::nodes::Nodes> + 'static]
    Construction<K>,
    this,
    visit => {
        let mut pending = Vec::new();
        construction!(this, pending, visit);
        while let Some((way, nested)) = pending.pop() {
            visit.resume(way);
            match nested {
                AnyConstruction::Point(value) => construction!(value, pending, visit),
                AnyConstruction::Direction(value) => construction!(value, pending, visit),
                AnyConstruction::Axis(value) => construction!(value, pending, visit),
                AnyConstruction::Plane(value) => construction!(value, pending, visit),
                AnyConstruction::Frame(value) => construction!(value, pending, visit),
                AnyConstruction::Curve(value) => construction!(value, pending, visit),
            }
        }
    }
);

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
