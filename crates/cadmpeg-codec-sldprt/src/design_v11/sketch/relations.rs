// SPDX-License-Identifier: Apache-2.0
//! The relation that a relation record of a planar sketch states.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::curve_points::CurvePoints;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, Contact, DistanceAxis, Operand, Planar, PlanarCurve, SketchPatternDirection,
    SketchPatternLayout, SketchRelation,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, StatedRelation, Statement, StoredOperand,
};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::Angle;

use super::{Context, Sketches};
use crate::design_read::parameters::Parameter;
use crate::design_read::relations::{
    SketchConstraint, SketchConstraintDefinitionInput as Kind, SketchNativeOperand,
};

pub(super) type Binding = (ParameterId, Quantity, Option<DesignParameter>);

#[derive(Default)]
pub(super) struct Minted {
    pub(super) parameters: Vec<DesignParameter>,
    kinds: HashMap<ParameterId, ValueKind>,
    names: HashSet<NonBlankString>,
}

impl Minted {
    /// Enters `binding` of a dimension that is `driving` in the tables of the
    /// sketches.
    pub(super) fn bind(
        &mut self,
        (parameter, quantity, made): Binding,
        driving: Option<bool>,
        context: &Context<'_>,
        out: &mut Sketches,
    ) {
        if driving == Some(false) && context.entries.contains(&parameter) {
            out.references.insert(parameter.clone());
        }
        out.bound.insert(parameter, quantity);
        if let Some(made) = made {
            self.push(made);
        }
    }

    fn push(&mut self, parameter: DesignParameter) {
        if let Some(kind) = &parameter.kind {
            self.kinds.insert(parameter.id.clone(), kind.clone());
        }
        self.names.extend(parameter.name.clone());
        self.parameters.push(parameter);
    }
}

pub(super) struct Relations<'a> {
    pub(super) context: &'a Context<'a>,
    pub(super) owner: &'a FeatureId,
    pub(super) points: &'a CurvePoints<'a>,
    pub(super) curves: HashMap<&'a SketchEntityId, &'a PlanarCurve>,
    pub(super) records: HashMap<&'a str, &'a SketchEntityId>,
    pub(super) at: &'a Anchor,
}

impl SketchPlaces<Planar> for Relations<'_> {
    fn entity(&self, entity: &SketchEntityId) -> Operand<Planar> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, curve: &SketchEntityId, point: CurvePoint) -> Option<Operand<Planar>> {
        let (entity, _) = self.points.at(curve, point)?;
        Some(Operand::Entity(entity.clone()))
    }

    fn position(&mut self, (entity, point): Place<'_, SketchEntityId>) -> Option<[f64; 2]> {
        if let Some(point) = point {
            let (_, at) = self.points.at(entity, point)?;
            return Some([at.u, at.v]);
        }
        match self.curves.get(entity)? {
            PlanarCurve::Point(at) => Some([at.u, at.v]),
            _ => None,
        }
    }

    fn class(&self, entity: &SketchEntityId) -> Option<EntityClass> {
        self.curves
            .get(entity)
            .map(|curve| EntityClass::from(*curve))
    }

    fn bounded(&self, entity: &SketchEntityId) -> Option<bool> {
        self.curves.get(entity).map(|curve| curve.is_bounded())
    }
}

impl Relations<'_> {
    pub(super) fn relation(
        &mut self,
        constraint: &SketchConstraint,
        (name, stated): (&str, &StatedRelation<'_, Planar>),
        minted: &Minted,
    ) -> (Statement<Planar>, Option<Binding>, bool) {
        let kind = constraint.definition.kind();
        let (value, binding, unbound) = self.value(constraint, stated.quantity(), minted);
        let driven = constraint.driving == Some(false);
        let typed = stated.typed(self, value.as_ref(), driven);
        let statement = typed.unwrap_or_else(|| {
            let stored = match kind {
                Kind::Native { operands, .. } => {
                    let operands = operands.iter().map(StoredOperand::from);
                    let codec = cadmpeg_ir::codec_id!("sldprt");
                    StoredOperand::operands(&codec, self.at, operands, |operand| {
                        self.record(operand).map(Operand::Entity)
                    })
                }
                _ => Vec::new(),
            };
            let values = value.into_iter().collect();
            let native = stated.native(native_name(name), stored, self, values);
            Statement::Relations(native, Vec::new())
        });
        (statement, binding, unbound)
    }

    fn value(
        &self,
        constraint: &SketchConstraint,
        quantity: Option<Quantity>,
        minted: &Minted,
    ) -> (Option<ScalarDimension>, Option<Binding>, bool) {
        let kind = constraint.definition.kind();
        if let Kind::ArcAngle { angle, .. } | Kind::EllipseAngle { angle, .. } = kind {
            let angle = Dimension::Literal(Angle::from(*angle));
            return (Some(ScalarDimension::Angle(angle)), None, false);
        }
        let class = class_quantity(kind);
        let Some(parameter) = kind.parameter() else {
            return (None, None, class.is_some());
        };
        let source = self.context.records.parameter(parameter);
        let quantity = match kind {
            Kind::Native { .. } => class.or_else(|| source.and_then(Parameter::quantity)),
            _ => Some(quantity.unwrap_or(Quantity::LENGTH)),
        };
        let Some(quantity) = quantity else {
            return (None, None, true);
        };
        let binding = binding(
            self.context,
            self.owner,
            (parameter, quantity),
            constraint.driving,
            minted,
        );
        let Some(binding) = binding else {
            let value = source
                .and_then(|source| source.stored(quantity))
                .and_then(|value| ScalarDimension::literal(value, quantity));
            return (value, None, true);
        };
        let value = ScalarDimension::bound(binding.0.clone(), quantity);
        (value, Some(binding), false)
    }

    fn record(&self, operand: &StoredOperand<'_>) -> Option<SketchEntityId> {
        if operand.kind.as_str().ends_with(":unresolved") {
            return None;
        }
        self.records.get(operand.record?).map(|id| (*id).clone())
    }
}

/// The parameter of the dimension `parameter` of a sketch that `owner` owns:
/// the one of the design, or a driven one that a reference dimension mints.
pub(super) fn binding(
    context: &Context<'_>,
    owner: &FeatureId,
    (parameter, quantity): (&ParameterId, Quantity),
    driving: Option<bool>,
    minted: &Minted,
) -> Option<Binding> {
    use cadmpeg_ir::design::parameter::{dimension_binding, DimensionBinding};
    if context.entries.contains(parameter) {
        let agrees = match context.entries.held(parameter) {
            None | Some((ValueKind::Native(_), _)) => true,
            Some((kind, _)) => {
                dimension_binding(Some(kind), quantity, false) == DimensionBinding::Parameter
            }
        };
        return agrees.then(|| (parameter.clone(), quantity, None));
    }
    match dimension_binding(
        minted.kinds.get(parameter),
        quantity,
        driving == Some(false),
    ) {
        DimensionBinding::Parameter => return Some((parameter.clone(), quantity, None)),
        DimensionBinding::Unbound => return None,
        DimensionBinding::Mint => {}
    }
    let source = context.records.parameter(parameter);
    let name = source
        .and_then(|source| NonBlankString::new(source.name.clone()))
        .filter(|name| {
            context.entries.owned(owner, name.as_str()).is_none() && !minted.names.contains(name)
        });
    let made = crate::design_v11::driven::parameter(
        parameter,
        source,
        quantity,
        context.scope,
        owner,
        name,
    );
    Some((parameter.clone(), quantity, Some(made)))
}

/// The native relation families of a dimension whose quantity their class
/// states: a distance or a circle's size is a length, an angle dimension an
/// angle (`docs/formats/sldprt.md`).
const NATIVE_LENGTH_DIMENSIONS: [&str; 6] = [
    "sgPntPntDist",
    "sgPntLineDist",
    "sgLLDist",
    "sgPntPntHorDist",
    "sgPntPntVertDist",
    "sgCircleDim",
];
const NATIVE_ANGLE_DIMENSIONS: [&str; 1] = ["sgAnglDim"];

fn class_quantity(kind: &Kind) -> Option<Quantity> {
    let Kind::Native { native_kind, .. } = kind else {
        return None;
    };
    if NATIVE_LENGTH_DIMENSIONS.contains(&native_kind.as_str()) {
        Some(Quantity::LENGTH)
    } else if NATIVE_ANGLE_DIMENSIONS.contains(&native_kind.as_str()) {
        Some(Quantity::ANGLE)
    } else {
        None
    }
}

pub(super) fn native_name(name: &str) -> NonBlankString {
    cadmpeg_core::nonblank_literal!("sldprt").qualify(name)
}

pub(super) fn native_options(kind: &Kind) -> NativeOptions {
    let Kind::Native {
        native_flags,
        native_properties,
        operands,
        ..
    } = kind
    else {
        return NativeOptions::new();
    };
    stored_options(native_properties, *native_flags, operands)
}

/// What the row of a native relation stores beside its code and the records that it names.
pub(in crate::design_v11) fn stored_options(
    native_properties: &BTreeMap<String, String>,
    native_flags: Option<u64>,
    operands: &[SketchNativeOperand],
) -> NativeOptions {
    let mut options = NativeOptions::new();
    let mut state = |name: &str, value| {
        if let Some((name, value)) =
            CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name).zip(value)
        {
            options.insert(name, value);
        }
    };
    for (name, value) in native_properties {
        state(name, Some(NativeOption::text(value)));
    }
    state("native_flags", native_flags.map(NativeOption::unsigned));
    options.extend(operand_options(operands));
    options
}

pub(super) fn operand_options(operands: &[SketchNativeOperand]) -> NativeOptions {
    StoredOperand::options(
        &cadmpeg_ir::codec_id!("sldprt"),
        operands.iter().map(StoredOperand::from),
    )
}

macro_rules! visit_relation_entities {
    ($relation:expr, $visit:expr, [$($op:tt)*]) => {{
        use SketchRelation as R;
        let f = $visit;
        let op = |o: $($op)* Operand<Planar>, f: &mut dyn FnMut($($op)* SketchEntityId)| {
            if let Operand::Entity(id) = o { f(id); }
        };
        let contact = |c: $($op)* Option<Contact<Planar>>, f: &mut dyn FnMut($($op)* SketchEntityId)| match c {
            Some(Contact::Via(id)) => f(id),
            Some(Contact::Ends([a, b])) => { f(a); f(b); }
            None => {}
        };
        match $relation {
            R::Coincident { a, b } | R::Concentric { a, b } | R::Collinear { a, b }
            | R::Parallel { a, b } | R::Perpendicular { a, b } => { op(a, f); op(b, f); }
            R::Tangent { a, b, contact: c } | R::Curvature { a, b, contact: c } => {
                op(a, f); op(b, f); contact(c, f);
            }
            R::Horizontal { a, b } | R::Vertical { a, b } => { op(a, f); if let Some(b) = b { op(b, f); } }
            R::Midpoint { point, of } => { f(point); op(of, f); }
            R::Symmetric { a, b, about } => { op(a, f); op(b, f); op(about, f); }
            R::Equal { members: ops } | R::Native { operands: ops, .. } => for o in ops { op(o, f); },
            R::EqualDistance { first: [a, b], second: [c, d] } => {
                for o in [a, b, c, d] { op(o, f); }
            }
            R::Fixed { of } => op(of, f),
            R::Distance { a, b, along, .. } => {
                op(a, f); op(b, f);
                if let Some(DistanceAxis::Along(axis)) = along { op(axis, f); }
            }
            R::Angle { between, .. } => match between {
                AngleOperands::Between([a, b]) => { op(a, f); op(b, f); }
                AngleOperands::Sweep(id) => f(id),
                AngleOperands::Points([a, b, c]) => { f(a); f(b); f(c); }
            },
            R::Radial { of, .. } | R::Weight { pole: of, .. } => f(of),
            R::Length { of, .. } | R::FixedLength { of } | R::FixedAngle { of } => for id in of { f(id); },
            R::Offset(o) => for [s, r] in $($op)* o.pairs { f(s); f(r); },
            R::Pattern(p) => {
                for id in $($op)* p.seeds { f(id); }
                match $($op)* p.layout {
                    SketchPatternLayout::Linear { directions } => for d in directions {
                        if let Some(SketchPatternDirection::Along { line, .. }) = $($op)* d.direction {
                            op(line, f);
                        }
                    },
                    SketchPatternLayout::Circular { center, .. } => op(center, f),
                    SketchPatternLayout::Native(_) => {}
                }
                for inst in $($op)* p.instances { for id in $($op)* inst.entities { f(id); } }
            }
            R::Polygon(p) => {
                f($($op)* p.center);
                for id in $($op)* p.edges { f(id); }
                if let Some(c) = $($op)* p.circle { f(c); }
            }
            R::Slot(s) => {
                for id in $($op)* s.centers { f(id); }
                for id in $($op)* s.edges { f(id); }
            }
            R::Pierce { point, curve } => { f(point); op(curve, f); }
        }
    }};
}

pub(super) fn for_each_entity(
    relation: &SketchRelation<Planar>,
    mut f: impl FnMut(&SketchEntityId),
) {
    visit_relation_entities!(relation, &mut f, [&]);
}

pub(super) fn for_each_entity_mut(
    relation: &mut SketchRelation<Planar>,
    mut f: impl FnMut(&mut SketchEntityId),
) {
    visit_relation_entities!(relation, &mut f, [&mut]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::design_read::DesignRead;
    use crate::design_v11::parameters::{Decoded, Entries, Readings};
    use crate::design_v11::sketch::records::Records;
    use crate::design_v11::tree::Timeline;
    use crate::records::FeatureHistory;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_test_support::ids::mint;

    #[test]
    fn length_dimension_does_not_bind_existing_angle_parameter() {
        let mut feature = crate::test_support::records::history_feature(
            "feat-1",
            "Sketch1",
            "Sketch",
            Some("moProfileFeature_c"),
        );
        feature
            .parameters
            .insert(cadmpeg_core::nonblank_literal!("D1"), "15deg".to_owned());
        let histories = vec![FeatureHistory {
            id: "hist-1".to_owned(),
            part_name: None,
            properties: std::collections::BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features: vec![feature],
        }];
        let mut timeline = Timeline::default();
        let owner = mint::<FeatureId>("synthetic:test:feature#sk1");
        timeline
            .features
            .push(cadmpeg_ir::design::feature::Feature::new(
                owner.clone(),
                cadmpeg_ir::design::feature::FeatureDefinition::new(
                    cadmpeg_ir::design::feature::FeatureOperation::Sketch(mint(
                        "synthetic:test:sketch#sk1",
                    )),
                ),
            ));
        timeline
            .features_by_record
            .insert("feat-1".to_owned(), owner.clone());
        let mut entries = Entries::new(&histories, &histories, &timeline).unwrap();
        let decoded = Decoded::new(
            &[],
            &[],
            &crate::resolved_features::assembly::ConfigurationMaps::new(),
        );
        let readings = Readings::new(decoded, None, None, HashMap::new());
        entries.hold(&readings);
        let param_id = entries
            .owned(&owner, "D1")
            .expect("D1 entry exists")
            .clone();
        assert_eq!(
            entries.held(&param_id).map(|(k, _)| k),
            Some(&cadmpeg_ir::design::units::ValueKind::Quantity(
                Quantity::ANGLE
            ))
        );
        let read = DesignRead::default();
        let records = Records::of(&read);
        let scope = mint::<cadmpeg_ir::ids::ProductDefinitionId>("synthetic:test:pd#root");
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let context = Context {
            ctx: &ctx,
            records: &records,
            entries: &entries,
            scope: &scope,
            supports: &HashMap::new(),
            outside_profile: &HashSet::new(),
            geometry: &cadmpeg_ir::brep::Topology::default(),
            linear: 1e-6,
        };
        let bound = binding(
            &context,
            &owner,
            (&param_id, Quantity::LENGTH),
            Some(true),
            &Minted::default(),
        );
        assert!(
            bound.is_none(),
            "expected None for mismatched Angle vs Length, got {bound:?}"
        );
    }
}
