// SPDX-License-Identifier: Apache-2.0
//! Feature-owned suffix scalars (§7.3).
//!
//! A feature's parameters are the `LENGTH`, `ANGLE`, and `Real` evaluations
//! its object record reaches. The second prefix field names each one. An
//! angle in this collection is read as degrees.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroI8;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{Dimension, ParameterRef};
use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::dressup::ChamferSize;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, InteriorAngle, Length, NonNegativeReal};

use super::tree::{Item, Tree};
use crate::ids::neutral_history_id;
use crate::loss::CatiaLossCode;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::feature_tree::compact_second_name;
use crate::native::{
    CatiaCatalog, CatiaEntitySuffixPayload, CatiaNative, CatiaObjectRecord,
    CatiaObjectRecordReference,
};

/// Scalars of one feature, and the operation fields those scalars fill.
pub(super) struct FeatureFacts {
    pub(super) name: Option<String>,
    pub(super) parameters: Vec<DesignParameter>,
    pub(super) span: Option<Span<Length>>,
    pub(super) chamfer_angle: Option<Dimension<InteriorAngle>>,
}

/// The feature parameters of `tree`, keyed by the feature identity history uses.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    native: &CatiaNative,
    tree: &Tree<'_>,
    scope: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<FeatureId, FeatureFacts>, CodecError> {
    let Some(index) = Index::new(native, tree) else {
        return Ok(BTreeMap::new());
    };
    let mut facts = BTreeMap::new();
    let mut listed = Vec::new();
    collect(&tree.group, &mut listed);
    for set in &tree.sets {
        collect(&set.members, &mut listed);
    }
    for (entity_id, class) in listed {
        let Some(built) = index.feature(ctx, tree.graph_offset, entity_id, class, scope)? else {
            continue;
        };
        facts.insert(built.0, built.1);
    }
    let angles = facts
        .values()
        .flat_map(|facts| &facts.parameters)
        .filter(|parameter| matches!(parameter.kind, Some(ValueKind::Quantity(Quantity::ANGLE))))
        .count();
    if angles != 0 {
        losses.push(CatiaLossCode::HistoryFeatureAngleUnitAssumed.note(format!(
            "{angles} feature-suffix angle magnitude(s) are read as degrees and transferred in radians"
        )));
    }
    Ok(facts)
}

/// Fill the operation fields `facts` establishes. A field that already holds
/// a value keeps it.
pub(super) fn bind(operation: &mut FeatureOperation, facts: &FeatureFacts) {
    match operation {
        FeatureOperation::Extrude(extrude) => {
            if extrude.span.is_none() {
                extrude.span.clone_from(&facts.span);
            }
        }
        FeatureOperation::Chamfer(chamfer) => {
            let Some(angle) = facts.chamfer_angle.clone() else {
                return;
            };
            if let Some(set) = chamfer.sets.first_mut() {
                if set.size.is_none() {
                    set.size = Some(ChamferSize::DistanceAngle {
                        distance: None,
                        angle: Some(angle),
                    });
                }
            }
        }
        _ => {}
    }
}

fn collect<'a>(items: &'a [Item<'a>], out: &mut Vec<(u32, &'a str)>) {
    for item in items {
        match item {
            Item::Feature { member, class } => out.push((member.entity_id, class)),
            Item::Unread { .. } => {}
            Item::Set(set) => collect(&set.members, out),
        }
    }
}

struct Index<'a> {
    entities: HashMap<u32, &'a CatiaEntityRecord>,
    objects: HashMap<u32, &'a CatiaObjectRecord>,
    catalog: Option<&'a CatiaCatalog>,
}

impl<'a> Index<'a> {
    fn new(native: &'a CatiaNative, tree: &Tree<'_>) -> Option<Self> {
        let graph = native
            .object_graphs
            .iter()
            .find(|graph| graph.id == tree.root.object_graph)?;
        let mut entities = HashMap::new();
        for record in &native.entity_records {
            if record.object_graph == graph.id {
                entities.entry(record.entity_id).or_insert(record);
            }
        }
        let mut objects = HashMap::new();
        for record in &graph.records {
            if let Some(entity_id) = record.entity_id() {
                objects.entry(entity_id).or_insert(record);
            }
        }
        let catalog = graph
            .catalog
            .as_deref()
            .and_then(|id| native.catalogs.iter().find(|catalog| catalog.id == id));
        Some(Self {
            entities,
            objects,
            catalog,
        })
    }

    fn feature(
        &self,
        ctx: &DecodeContext<'_>,
        graph_offset: u64,
        entity_id: u32,
        class: &str,
        scope: &ProductDefinitionId,
    ) -> Result<Option<(FeatureId, FeatureFacts)>, CodecError> {
        let mut found = self.walk(entity_id, class)?;
        let name = self.feature_name(entity_id, class);
        if found.is_empty() && name.is_none() {
            return Ok(None);
        }
        let span = span_binding(class, &found);
        let chamfer_angle = angle_binding(class, &found);
        found.sort_by(|left, right| {
            left.object_offset
                .cmp(&right.object_offset)
                .then(left.entity_offset.cmp(&right.entity_offset))
                .then(left.id.cmp(&right.id))
        });
        let roles = found
            .iter()
            .map(|item| item.role.clone())
            .collect::<Vec<_>>();
        let names = unique_names(&roles)?;
        let feature = feature_id(graph_offset, entity_id)?;
        let mut parameters = Vec::with_capacity(found.len());
        for (position, (item, name)) in found.iter().zip(names).enumerate() {
            ctx.charge_entities(1, "project a CATIA feature parameter")?;
            parameters.push(item.parameter(&feature, scope, position, name)?);
        }
        Ok(Some((
            feature,
            FeatureFacts {
                name,
                parameters,
                span,
                chamfer_angle,
            },
        )))
    }

    fn feature_name(&self, entity_id: u32, class: &str) -> Option<String> {
        let entity = self.entities.get(&entity_id)?;
        let catalog = self.catalog?;
        let second = compact_second_name(entity.definition_prefix(), catalog)?;
        stored_feature_name(class, &second)
    }

    fn walk(&self, feature_entity: u32, feature_class: &str) -> Result<Vec<Found>, CodecError> {
        let mut found = Vec::new();
        let mut seen = BTreeSet::new();
        let children = self.children(feature_entity);
        let mut drives = 0u8;
        for child in children {
            match child.kind {
                Child::Value => {
                    self.take(child.entity_id, feature_class, &mut seen, &mut found, None)?;
                }
                Child::NestedLimit => {
                    self.enter_limit(child.entity_id, &mut drives, &mut seen, &mut found)?;
                }
                Child::Ribbon => {
                    self.enter_ribbon(child.entity_id, feature_class, &mut seen, &mut found)?;
                }
                Child::Stop | Child::Other => {}
            }
        }
        Ok(found)
    }

    fn enter_limit(
        &self,
        entity_id: u32,
        drives: &mut u8,
        seen: &mut BTreeSet<u32>,
        found: &mut Vec<Found>,
    ) -> Result<(), CodecError> {
        if !seen.insert(entity_id) {
            return Ok(());
        }
        let children = self.children(entity_id);
        let (values, nested) =
            limit_members(&children.iter().map(|child| child.kind).collect::<Vec<_>>());
        let mut drove = false;
        for index in values {
            let child = &children[index];
            let role = self.role(child.entity_id);
            let drive = if !drove && is_span_role(&role) && self.is_length(child.entity_id) {
                drove = true;
                next_drive(drives)
            } else {
                None
            };
            self.take(child.entity_id, "", seen, found, drive)?;
        }
        if let Some(index) = nested {
            self.enter_limit(children[index].entity_id, drives, seen, found)?;
        }
        Ok(())
    }

    fn enter_ribbon(
        &self,
        entity_id: u32,
        feature_class: &str,
        seen: &mut BTreeSet<u32>,
        found: &mut Vec<Found>,
    ) -> Result<(), CodecError> {
        if !seen.insert(entity_id) {
            return Ok(());
        }
        for child in self.children(entity_id) {
            if child.kind == Child::Value {
                self.take(child.entity_id, feature_class, seen, found, None)?;
            }
        }
        Ok(())
    }

    fn take(
        &self,
        entity_id: u32,
        feature_class: &str,
        seen: &mut BTreeSet<u32>,
        found: &mut Vec<Found>,
        drive: Option<Drive>,
    ) -> Result<(), CodecError> {
        if !seen.insert(entity_id) {
            return Ok(());
        }
        let Some(entity) = self.entities.get(&entity_id) else {
            return Ok(());
        };
        let Some(stored) = suffix_scalar(entity) else {
            return Ok(());
        };
        let class = entity
            .compact_class
            .as_ref()
            .map_or("", |class| class.name.as_str());
        let Some(kind) = Kind::of(class) else {
            return Ok(());
        };
        let role = self.role(entity_id);
        let selected_angle = feature_class == "Chamfer"
            && kind == Kind::Angle
            && found.iter().all(|item| !item.selected_angle);
        found.push(Found {
            id: parameter_id(&entity.id)?,
            native_ref: entity.id.clone(),
            object_offset: self
                .objects
                .get(&entity_id)
                .map_or(0, |record| record.byte_offset),
            entity_offset: entity.byte_offset,
            role,
            kind,
            stored,
            drive,
            selected_angle,
        });
        Ok(())
    }

    fn children(&self, entity_id: u32) -> Vec<Classified> {
        let Some(object) = self.objects.get(&entity_id) else {
            return Vec::new();
        };
        object
            .references
            .iter()
            .filter_map(|reference| self.classify(reference))
            .collect()
    }

    fn classify(&self, reference: &CatiaObjectRecordReference) -> Option<Classified> {
        if reference.is_null() {
            return None;
        }
        let entity_id = reference.entity_id();
        let class = self
            .entities
            .get(&entity_id)?
            .compact_class
            .as_ref()?
            .name
            .clone();
        Some(Classified {
            entity_id,
            kind: child_kind(&class),
        })
    }

    fn is_length(&self, entity_id: u32) -> bool {
        self.entities
            .get(&entity_id)
            .and_then(|entity| entity.compact_class.as_ref())
            .is_some_and(|class| class.name == "LENGTH")
    }

    fn role(&self, entity_id: u32) -> String {
        let Some(entity) = self.entities.get(&entity_id) else {
            return String::new();
        };
        let class = entity
            .compact_class
            .as_ref()
            .map_or("", |class| class.name.as_str());
        self.catalog
            .and_then(|catalog| compact_second_name(entity.definition_prefix(), catalog))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| class.to_owned())
    }
}

struct Classified {
    entity_id: u32,
    kind: Child,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Child {
    Value,
    NestedLimit,
    Ribbon,
    Stop,
    Other,
}

fn child_kind(class: &str) -> Child {
    if matches!(class, "LENGTH" | "ANGLE" | "Real") {
        Child::Value
    } else if class == "Limit" {
        Child::NestedLimit
    } else if matches!(
        class,
        "ChamferRibbon" | "CstEdgeRibbon" | "RelationSymetric"
    ) {
        Child::Ribbon
    } else if matches!(class, "PRTSketch" | "SolveManager" | "Profile") {
        Child::Stop
    } else {
        Child::Other
    }
}

/// Value-class children that precede the first nested limit or stop, and that limit.
fn limit_members(children: &[Child]) -> (Vec<usize>, Option<usize>) {
    let mut values = Vec::new();
    for (index, child) in children.iter().enumerate() {
        match child {
            Child::Value => values.push(index),
            Child::NestedLimit => return (values, Some(index)),
            Child::Stop => return (values, None),
            Child::Ribbon | Child::Other => {}
        }
    }
    (values, None)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Length,
    Angle,
    Real,
}

impl Kind {
    fn of(class: &str) -> Option<Self> {
        Some(match class {
            "LENGTH" => Self::Length,
            "ANGLE" => Self::Angle,
            "Real" => Self::Real,
            _ => return None,
        })
    }

    fn quantity(self) -> Quantity {
        match self {
            Self::Length => Quantity::LENGTH,
            Self::Angle => Quantity::ANGLE,
            Self::Real => Quantity::REAL,
        }
    }

    fn unit(self) -> Option<UnitSymbol> {
        match self {
            Self::Length => Some(UnitSymbol::Mm),
            Self::Angle => Some(UnitSymbol::Deg),
            Self::Real => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drive {
    /// The outer limit, measured along the extrude direction.
    End,
    /// The nested limit, measured against the extrude direction.
    Start,
}

struct Found {
    id: ParameterId,
    native_ref: String,
    object_offset: u64,
    entity_offset: u64,
    role: String,
    kind: Kind,
    /// Suffix magnitude. An angle is in degrees.
    stored: f64,
    drive: Option<Drive>,
    selected_angle: bool,
}

impl Found {
    fn canonical(&self) -> f64 {
        match self.kind {
            Kind::Angle => degrees_to_radians(self.stored),
            Kind::Length | Kind::Real => self.stored,
        }
    }

    fn parameter(
        &self,
        feature: &FeatureId,
        scope: &ProductDefinitionId,
        position: usize,
        name: String,
    ) -> Result<DesignParameter, CodecError> {
        let value = FiniteReal::new(self.canonical()).ok_or(CodecError::malformed(
            "a feature parameter evaluation is not finite",
        ))?;
        let expression = literal(self.stored, self.kind.unit()).ok_or(CodecError::malformed(
            "a feature parameter evaluation is not finite",
        ))?;
        let name = NonBlankString::new(name)
            .ok_or(CodecError::malformed("a feature parameter name is blank"))?;
        Ok(DesignParameter {
            id: self.id.clone(),
            scope: scope.clone(),
            owner: Some(ParameterOwner::Feature(feature.clone())),
            position: u32::try_from(position).ok(),
            name: Some(name),
            value: Some(ParameterValue::Number(value)),
            definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(expression))),
            kind: Some(ValueKind::Quantity(self.kind.quantity())),
            unit: None,
            display: None,
            tolerance: None,
            decimals: None,
            comment: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: native_record_id(self.native_ref.clone()),
        })
    }
}

fn span_binding(class: &str, found: &[Found]) -> Option<Span<Length>> {
    if !matches!(class, "Pad" | "Pocket") {
        return None;
    }
    let end = found.iter().find(|item| item.drive == Some(Drive::End))?;
    let start = found.iter().find(|item| item.drive == Some(Drive::Start))?;
    Some(between_span(end.id.clone(), start.id.clone()))
}

fn angle_binding(class: &str, found: &[Found]) -> Option<Dimension<InteriorAngle>> {
    if class != "Chamfer" {
        return None;
    }
    let found = found.iter().find(|item| item.selected_angle)?;
    InteriorAngle::new(found.canonical())?;
    Some(Dimension::Parameter(found.id.clone()))
}

fn between_span(end: ParameterId, start: ParameterId) -> Span<Length> {
    Span::Between {
        start: Box::new(Limit::Amount(Dimension::Parameter(start))),
        end: Box::new(Limit::Amount(Dimension::Parameter(end))),
    }
}

fn degrees_to_radians(degrees: f64) -> f64 {
    degrees * std::f64::consts::PI / 180.0
}

fn is_span_role(role: &str) -> bool {
    role == "Length" || role == "Depth"
}

fn next_drive(assigned: &mut u8) -> Option<Drive> {
    let drive = match *assigned {
        0 => Drive::End,
        1 => Drive::Start,
        _ => return None,
    };
    *assigned += 1;
    Some(drive)
}

fn stored_feature_name(class_name: &str, second: &str) -> Option<String> {
    (second != class_name && !second.is_empty()).then(|| second.to_owned())
}

/// Keep the first spelling of a role and suffix each later copy.
fn unique_names(source: &[String]) -> Result<Vec<String>, CodecError> {
    let reserved = source.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let mut used = BTreeSet::new();
    let mut names = Vec::with_capacity(source.len());
    for source_name in source {
        if used.insert(source_name.clone()) {
            names.push(source_name.clone());
            continue;
        }
        let mut suffix = 1u32;
        let neutral = loop {
            let candidate = format!("{source_name}#{suffix}");
            suffix = suffix.checked_add(1).ok_or(CodecError::malformed(
                "a feature parameter name has no free suffix",
            ))?;
            if !reserved.contains(candidate.as_str()) && used.insert(candidate.clone()) {
                break candidate;
            }
        };
        names.push(neutral);
    }
    Ok(names)
}

fn feature_id(graph_offset: u64, entity_id: u32) -> Result<FeatureId, CodecError> {
    neutral_history_id(
        &crate::native::design_object_id(graph_offset, entity_id),
        &cadmpeg_ir::identity_component!("feature"),
    )
    .map(FeatureId::from)
}

fn parameter_id(entity_id: &str) -> Result<ParameterId, CodecError> {
    neutral_history_id(entity_id, &cadmpeg_ir::identity_component!("parameter"))
        .map(ParameterId::from)
}

fn literal(value: f64, unit: Option<UnitSymbol>) -> Option<Node<ParameterRef>> {
    let power = NonZeroI8::new(1)?;
    let node = Node::Number {
        value: NonNegativeReal::new(value.abs())?,
        unit: Unit(
            unit.map(|symbol| UnitFactor { symbol, power })
                .into_iter()
                .collect(),
        ),
    };
    Some(if value < 0.0 {
        Node::Unary {
            op: UnaryOp::Negate,
            operand: Box::new(node),
        }
    } else {
        node
    })
}

fn suffix_scalar(entity: &CatiaEntityRecord) -> Option<f64> {
    let CatiaEntitySuffixPayload::Evaluation { evaluation, .. } = &entity.suffix_value()?.payload
    else {
        return None;
    };
    let value = f64::from_bits(evaluation.bits()?);
    value.is_finite().then_some(value)
}

#[cfg(test)]
mod tests {
    use super::{
        between_span, degrees_to_radians, limit_members, stored_feature_name, unique_names, Child,
    };
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::ops::shared::{Limit, Span};

    #[test]
    fn a_limit_keeps_the_length_before_its_nested_limit() {
        let (values, nested) = limit_members(&[Child::Value, Child::NestedLimit, Child::Value]);
        assert_eq!(values, vec![0]);
        assert_eq!(nested, Some(1));
    }

    #[test]
    fn a_limit_keeps_values_before_a_sketch() {
        let (values, nested) = limit_members(&[
            Child::Value,
            Child::Other,
            Child::Value,
            Child::Stop,
            Child::Value,
        ]);
        assert_eq!(values, vec![0, 2]);
        assert_eq!(nested, None);
    }

    #[test]
    fn forty_five_degrees_is_a_quarter_turn() {
        let radians = degrees_to_radians(45.0);
        assert!((radians - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
    }

    #[test]
    fn the_feature_name_is_a_second_field_that_differs_from_the_class() {
        assert_eq!(stored_feature_name("Pad", "Pad"), None);
        assert_eq!(
            stored_feature_name("GSMPlane", "xy-plane").as_deref(),
            Some("xy-plane")
        );
    }

    #[test]
    fn a_repeated_role_keeps_the_first_spelling() {
        let names = unique_names(&[
            "Length".to_owned(),
            "Length".to_owned(),
            "Radius".to_owned(),
        ])
        .expect("names");
        assert_eq!(
            names,
            vec![
                "Length".to_owned(),
                "Length#1".to_owned(),
                "Radius".to_owned()
            ]
        );
    }

    #[test]
    fn the_outer_limit_is_the_span_end() {
        let end = ParameterId::mint("catia:outer:parameter#end").unwrap();
        let start = ParameterId::mint("catia:outer:parameter#start").unwrap();
        let Span::Between {
            start: start_limit,
            end: end_limit,
        } = between_span(end.clone(), start.clone())
        else {
            panic!("between");
        };
        assert_eq!(*end_limit, Limit::Amount(Dimension::Parameter(end)));
        assert_eq!(*start_limit, Limit::Amount(Dimension::Parameter(start)));
    }
}
