// SPDX-License-Identifier: Apache-2.0
//! The values that a feature owns (§7.3).
//!
//! A feature's parameters are the values that its operand reading reaches,
//! and those that no feature reaches and whose owner chain reaches the
//! feature before another one. The second prefix field names each one. An
//! `ANGLE` is in degrees.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::num::NonZeroI8;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::ParameterRef;
use cadmpeg_ir::design::expr::{Expression, Neutral, Node, UnaryOp};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::NameTable;
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitFactor, UnitSymbol, ValueKind};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal};

use super::definitions::support_element;
use super::names::{Names, Stated};
use super::operands::{listed_reads, sketch_curves, BodyIdentities, Open, Reader};
use super::placements::{Placements, Sketched};
use super::tree::{Item, SetKind, Tree};
use super::{classes, Records};
use crate::appearance::SelectedFaces;
use crate::chain_walk::{ChainStep, ChainStops};
use crate::formula::record::Parameter;
use crate::ids::neutral_history_id;
use crate::native::display::record_key;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::CatiaNative;
use crate::operation::{
    Operands, Operation, OwnedScalar, Record as OperationRecord, ScalarKind as Kind,
};
use crate::sketch::record::SketchRecord;

/// Scalars of one feature, and the operands of its operation.
pub(super) struct FeatureFacts {
    pub(super) name: Option<String>,
    pub(super) parameters: Vec<DesignParameter>,
    pub(super) operands: Operands,
}

/// The parameters of `feature`, in the order of `scalars`.
fn owned_parameters<'a>(
    ctx: &DecodeContext<'_>,
    scalars: impl Iterator<Item = &'a OwnedScalar> + Clone,
    feature: &FeatureId,
    scope: &ProductDefinitionId,
) -> Result<Vec<DesignParameter>, CodecError> {
    let roles = scalars
        .clone()
        .map(|scalar| scalar.role.clone())
        .collect::<Vec<_>>();
    let names = unique_names(&roles)?;
    scalars
        .zip(names)
        .enumerate()
        .map(|(position, (scalar, name))| {
            ctx.charge_entities(1, "project a CATIA feature parameter")?;
            scalar.parameter(feature, scope, position, name)
        })
        .collect()
}

/// One value that a feature owns, and its place in the source.
pub(super) struct Found {
    pub(super) scalar: OwnedScalar,
    pub(super) object_offset: u64,
    pub(super) entity_offset: u64,
}

/// What the features of a tree state.
pub(super) struct Read {
    pub(super) facts: BTreeMap<FeatureId, FeatureFacts>,
    /// The features that own the stated values that are not among `facts`.
    pub(super) owners: BTreeMap<ParameterId, FeatureId>,
    /// The names of the current faces.
    pub(super) names: NameTable,
    /// The current faces that each selection record of a face names.
    pub(super) selected: SelectedFaces,
}

/// The parameters and the operands of the features that `tree` lists and of
/// the features that the operations of `records` nest in them, keyed by the
/// feature identity history uses, the names of the faces of `geometry`, and the
/// faces that each selection record of a face names.
pub(super) fn read<'n>(
    ctx: &DecodeContext<'_>,
    records: &Records<'_, 'n>,
    native: &'n CatiaNative,
    geometry: &Topology,
    tree: &Tree<'n>,
    scope: &ProductDefinitionId,
    losses: &mut Vec<LossNote>,
) -> Result<Read, CodecError> {
    let operations = records.operations;
    let graph = tree.root.object_graph.as_str();
    let named = records.named;
    let entities = native
        .entity_records
        .iter()
        .filter(|record| record.object_graph == graph)
        .collect::<Vec<_>>();
    let mut listed = Vec::new();
    collect(&tree.group, &mut listed);
    for set in &tree.sets {
        collect(&set.members, &mut listed);
    }
    let members = listed.len();
    collect(&tree.nested, &mut listed);
    collect_nested(&entities, tree.graph_offset, operations, &mut listed)?;
    let sketches = operations
        .iter()
        .filter_map(|record| match &record.operation {
            Operation::Sketch(sketch) => Some((&record.id, &**sketch)),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    let mut names = Names::new(
        ctx,
        named,
        graph,
        records.reports,
        &listed_sketches(&listed, tree.graph_offset, &sketches)?,
        &entities
            .iter()
            .map(|entity| (entity.id.as_str(), entity.entity_id))
            .collect(),
        stated_features(tree, &entities, &listed, operations)?,
    );
    names.place(geometry);
    let sketched = sketched_planes(named, graph, tree.graph_offset, &listed, &sketches)?;
    let mut reader = Reader {
        ctx,
        named,
        places: Placements::new(named, graph, sketched, records.symbols, records.elements),
        graph,
        graph_offset: tree.graph_offset,
        scope,
        sketches: &sketches,
        identities: body_identities(tree),
        curves: sketch_curves(&sketches),
        reads: listed_reads(entities.len()),
        read_refused: std::cell::Cell::new(false),
        reached: BTreeSet::new(),
        entered: BTreeSet::new(),
        elements: BTreeMap::new(),
        open: Open::default(),
        names,
    };
    let mut read = Vec::with_capacity(listed.len());
    for (entity_id, class) in &listed {
        read.push(reader.feature(*entity_id, class)?);
    }
    let owners = relation_owners(named, tree, records.parameters, &listed)?;
    let mut owned = owned_values(named, graph, &entities, &listed, &reader.reached);
    let mut facts = BTreeMap::new();
    for (position, ((entity_id, _), (operands, mut found))) in
        listed.into_iter().zip(read).enumerate()
    {
        for value in owned.remove(&entity_id).unwrap_or_default() {
            reader.take(value, &mut found)?;
        }
        found.sort_by(|left, right| {
            left.object_offset
                .cmp(&right.object_offset)
                .then(left.entity_offset.cmp(&right.entity_offset))
                .then(left.scalar.id.cmp(&right.scalar.id))
        });
        let feature = feature_id(tree.graph_offset, entity_id)?;
        let scalars = found.iter().map(|item| &item.scalar);
        let name = named.record(graph, entity_id).and_then(|record| {
            if position < members {
                record.display_name()
            } else {
                record.alias()
            }
        });
        let built = FeatureFacts {
            name: name.map(str::to_owned),
            parameters: owned_parameters(ctx, scalars, &feature, scope)?,
            operands,
        };
        facts.insert(feature, built);
    }
    let selected = reader
        .names
        .selected_faces()?
        .into_iter()
        .map(|(entity_id, faces)| (record_key(tree.graph_offset, entity_id), faces))
        .collect();
    let names = reader.names.current()?;
    reader.open.push_to(losses);
    reader.names.push_to(losses);
    Ok(Read {
        facts,
        owners,
        names,
        selected,
    })
}

/// The feature that the owner chain of each stated parameter reaches first,
/// where the parameter is no member of a parameter set.
fn relation_owners(
    named: &NamedRecords<'_>,
    tree: &Tree<'_>,
    parameters: &[Parameter],
    features: &[(u32, &str)],
) -> Result<BTreeMap<ParameterId, FeatureId>, CodecError> {
    let graph = tree.root.object_graph.as_str();
    let stated = parameters
        .iter()
        .filter(|parameter| !parameter.user)
        .filter_map(|parameter| Some((parameter.native_ref.as_deref()?, &parameter.id)))
        .collect::<HashMap<_, _>>();
    let owner = |id: u32| named.record(graph, id)?.object.owner_entity_id();
    let mut stops = owner_stops(named, graph, features);
    let mut owners = BTreeMap::new();
    for record in named
        .graphs()
        .iter()
        .filter(|it| it.id == graph)
        .flat_map(|it| named.records(it))
    {
        let Some(parameter) = stated.get(record.entity.id.as_str()) else {
            continue;
        };
        if let Some(feature) = owner(record.entity.entity_id).and_then(|id| stops.stop(id)) {
            owners.insert(
                (*parameter).clone(),
                feature_id(tree.graph_offset, feature)?,
            );
        }
    }
    Ok(owners)
}

/// The owner chain of an entity, one step at a time.
type OwnerStep<'s> = Box<dyn FnMut(u32) -> ChainStep<u32> + 's>;

/// The first of `features` on the owner chain from each entity.
fn owner_stops<'s>(
    named: &'s NamedRecords<'_>,
    graph: &'s str,
    features: &[(u32, &str)],
) -> ChainStops<u32, OwnerStep<'s>> {
    let listed = features.iter().map(|(id, _)| *id).collect::<BTreeSet<_>>();
    ChainStops::new(Box::new(move |id: u32| {
        if listed.contains(&id) {
            ChainStep::Stop
        } else {
            named
                .record(graph, id)
                .and_then(|record| record.object.owner_entity_id())
                .map_or(ChainStep::End, ChainStep::Next)
        }
    }))
}

/// The persistent identities that the `_FtrList` of each body of `tree` states.
fn body_identities(tree: &Tree<'_>) -> BodyIdentities {
    let mut identities = BodyIdentities::default();
    let mut open = tree.sets.iter().collect::<Vec<_>>();
    while let Some(set) = open.pop() {
        for item in &set.members {
            if let Item::Set(nested) = item {
                open.push(nested);
            }
        }
        if set.kind != SetKind::Body {
            continue;
        }
        let features = set.members.iter().filter_map(|item| match item {
            Item::Feature { entity_id, .. } => Some(*entity_id),
            Item::Unread { .. } | Item::Set(_) => None,
        });
        let members = set.container.members().unwrap_or_default().iter();
        identities.add(
            set.container.entity_id,
            features,
            members.map(|member| (member.entity_id, member.persistent_id)),
        );
    }
    identities
}

/// The sketches that `listed` holds, by their entity.
fn listed_sketches<'a>(
    listed: &[(u32, &str)],
    graph_offset: u64,
    sketches: &BTreeMap<&FeatureId, &'a SketchRecord>,
) -> Result<BTreeMap<u32, &'a SketchRecord>, CodecError> {
    let mut found = BTreeMap::new();
    for (entity_id, _) in listed {
        if let Some(sketch) = sketches.get(&feature_id(graph_offset, *entity_id)?) {
            found.insert(*entity_id, *sketch);
        }
    }
    Ok(found)
}

/// The features that the design states: those that `listed` holds and those
/// of `operations`.
fn stated_features(
    tree: &Tree<'_>,
    entities: &[&CatiaEntityRecord],
    listed: &[(u32, &str)],
    operations: &[OperationRecord],
) -> Result<Stated, CodecError> {
    let mut stated = Stated::default();
    for (entity_id, _) in listed {
        let feature = feature_id(tree.graph_offset, *entity_id)?;
        stated.features.insert(*entity_id, feature);
    }
    let operations = operations
        .iter()
        .map(|record| &record.id)
        .collect::<BTreeSet<_>>();
    for entity in entities.iter().filter(|it| it.compact_class.is_some()) {
        let feature = feature_id(tree.graph_offset, entity.entity_id)?;
        if operations.contains(&feature) {
            stated.features.insert(entity.entity_id, feature);
        }
    }
    let mut open = tree.sets.iter().collect::<Vec<_>>();
    let mut set = 0;
    while let Some(listing) = open.pop() {
        let body = listing.kind == SetKind::Body;
        let mut listed = Vec::new();
        for (position, item) in listing.members.iter().enumerate() {
            match item {
                Item::Set(nested) => open.push(nested),
                Item::Feature { .. } | Item::Unread { .. } => {
                    if body {
                        let feature = feature_id(tree.graph_offset, item.entity_id())?;
                        stated.places.insert(feature, (set, position));
                        listed.push(item.entity_id());
                    }
                }
            }
        }
        if body {
            stated.bodies.push(listed);
        }
        set += 1;
    }
    Ok(stated)
}

/// The frame of the first listed sketch on each plane that a sketch lies on. A
/// sketch with the normal of the plane comes first.
fn sketched_planes(
    named: &NamedRecords<'_>,
    graph: &str,
    graph_offset: u64,
    listed: &[(u32, &str)],
    sketches: &BTreeMap<&FeatureId, &SketchRecord>,
) -> Result<BTreeMap<u32, Sketched>, CodecError> {
    let mut planes = BTreeMap::<u32, Sketched>::new();
    for (entity_id, _) in listed.iter().filter(|(_, class)| classes::is_sketch(class)) {
        let frame = sketches
            .get(&feature_id(graph_offset, *entity_id)?)
            .and_then(|sketch| sketch.frame);
        let plane = named
            .record(graph, *entity_id)
            .and_then(|record| named.target(record, "AbsoluteAxis"))
            .and_then(support_element);
        if let Some(((plane, same_normal), frame)) = plane.zip(frame) {
            let sketched = Sketched { frame, same_normal };
            planes
                .entry(plane)
                .and_modify(|first| {
                    if same_normal && !first.same_normal {
                        *first = sketched;
                    }
                })
                .or_insert(sketched);
        }
    }
    Ok(planes)
}

fn collect<'a>(items: &'a [Item<'a>], out: &mut Vec<(u32, &'a str)>) {
    for item in items {
        match item {
            Item::Feature {
                entity_id, class, ..
            } => out.push((*entity_id, class)),
            Item::Unread { .. } => {}
            Item::Set(set) => collect(&set.members, out),
        }
    }
}

/// Add each sketch and plane of `operations` that `listed` does not hold.
fn collect_nested<'a>(
    entities: &[&'a CatiaEntityRecord],
    graph_offset: u64,
    operations: &[OperationRecord],
    listed: &mut Vec<(u32, &'a str)>,
) -> Result<(), CodecError> {
    let operations = operations
        .iter()
        .map(|record| &record.id)
        .collect::<BTreeSet<_>>();
    let mut known = listed.iter().map(|(id, _)| *id).collect::<BTreeSet<_>>();
    let first = listed.len();
    for entity in entities {
        let Some(class) = entity.compact_class.as_ref() else {
            continue;
        };
        let class = class.name.as_str();
        let nests = classes::is_sketch(class)
            || classes::PLANES.contains(&class)
            || classes::PRINCIPAL_PLANES.contains(&class);
        if nests
            && !known.contains(&entity.entity_id)
            && operations.contains(&feature_id(graph_offset, entity.entity_id)?)
        {
            known.insert(entity.entity_id);
            listed.push((entity.entity_id, class));
        }
    }
    listed[first..].sort_unstable();
    Ok(())
}

/// The value records that no feature `reached` and whose owner chain reaches
/// each feature before another one.
fn owned_values<'n, 'a>(
    named: &'n NamedRecords<'a>,
    graph: &str,
    entities: &[&CatiaEntityRecord],
    features: &[(u32, &str)],
    reached: &BTreeSet<u32>,
) -> HashMap<u32, Vec<&'n NamedRecord<'a>>> {
    let owner = |id: u32| named.record(graph, id)?.object.owner_entity_id();
    let mut stops = owner_stops(named, graph, features);
    let mut owned = HashMap::<u32, Vec<&'n NamedRecord<'a>>>::new();
    for entity in entities {
        if reached.contains(&entity.entity_id) {
            continue;
        }
        let Some(value) = named
            .record(graph, entity.entity_id)
            .filter(|record| scalar_kind(record).is_some())
        else {
            continue;
        };
        if let Some(feature) = owner(entity.entity_id).and_then(|owner| stops.stop(owner)) {
            owned.entry(feature).or_default().push(value);
        }
    }
    owned
}

/// The kind of the value that `record` stores: its class, or the class field
/// of its suffix value.
pub(super) fn scalar_kind(record: &NamedRecord<'_>) -> Option<Kind> {
    Kind::of(record.class()).or_else(|| Kind::of(&record.value()?.class?.value))
}

impl Kind {
    fn of(class: &str) -> Option<Self> {
        Some(match class {
            "LENGTH" => Self::Length,
            "ANGLE" => Self::Angle,
            "Real" => Self::Real,
            "Integer" => Self::Integer,
            _ => return None,
        })
    }

    fn value(self) -> ValueKind {
        match self {
            Self::Length => ValueKind::Quantity(Quantity::LENGTH),
            Self::Angle => ValueKind::Quantity(Quantity::ANGLE),
            Self::Real => ValueKind::Quantity(Quantity::REAL),
            Self::Integer => ValueKind::Integer,
        }
    }

    fn unit(self) -> Option<UnitSymbol> {
        match self {
            Self::Length => Some(UnitSymbol::Mm),
            Self::Angle => Some(UnitSymbol::Deg),
            Self::Real | Self::Integer => None,
        }
    }
}

impl OwnedScalar {
    fn canonical(&self) -> f64 {
        match self.kind {
            Kind::Angle => degrees_to_radians(self.stored),
            Kind::Length | Kind::Real | Kind::Integer => self.stored,
        }
    }

    fn parameter(
        &self,
        feature: &FeatureId,
        scope: &ProductDefinitionId,
        position: usize,
        name: String,
    ) -> Result<DesignParameter, CodecError> {
        let value = match self.kind {
            Kind::Integer => ParameterValue::Integer(
                cadmpeg_core::convert::truncate_f64_to_i64(self.stored).ok_or(
                    CodecError::malformed("a feature parameter evaluation is not an integer"),
                )?,
            ),
            Kind::Length | Kind::Angle | Kind::Real => {
                ParameterValue::Number(FiniteReal::new(self.canonical()).ok_or(
                    CodecError::malformed("a feature parameter evaluation is not finite"),
                )?)
            }
        };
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
            value: Some(value),
            definition: ParameterDefinition::Expression(Expression::Neutral(Neutral(expression))),
            kind: Some(self.kind.value()),
            unit: None,
            display: None,
            tolerance: self.tolerance.clone(),
            decimals: None,
            comment: None,
            native_options: self.options.clone(),
            source_settings: BTreeMap::new(),
            native_ref: native_record_id(self.native_ref.clone()),
        })
    }
}

pub(crate) fn degrees_to_radians(degrees: f64) -> f64 {
    degrees * std::f64::consts::PI / 180.0
}

/// Keep the first spelling of a role and suffix each later copy.
fn unique_names(source: &[String]) -> Result<Vec<String>, CodecError> {
    let reserved = source.iter().map(String::as_str).collect::<BTreeSet<_>>();
    let mut used = BTreeSet::new();
    // The first suffix that no earlier copy of a spelling took or passed over.
    let mut free = BTreeMap::<&str, u32>::new();
    let mut names = Vec::with_capacity(source.len());
    for source_name in source {
        if used.insert(source_name.clone()) {
            names.push(source_name.clone());
            continue;
        }
        let suffix = free.entry(source_name).or_insert(1);
        let neutral = loop {
            let candidate = format!("{source_name}#{suffix}");
            *suffix = suffix.checked_add(1).ok_or(CodecError::malformed(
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

pub(super) fn feature_id(graph_offset: u64, entity_id: u32) -> Result<FeatureId, CodecError> {
    neutral_history_id(
        &crate::native::design_object_id(graph_offset, entity_id),
        &cadmpeg_ir::identity_component!("feature"),
    )
    .map(FeatureId::from)
}

pub(super) fn parameter_id(entity_id: &str) -> Result<ParameterId, CodecError> {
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

#[cfg(test)]
mod tests {
    use super::{degrees_to_radians, unique_names};

    #[test]
    fn forty_five_degrees_is_a_quarter_turn() {
        let radians = degrees_to_radians(45.0);
        assert!((radians - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
    }

    #[test]
    fn a_later_copy_takes_the_next_suffix_that_no_source_name_has() {
        let source = ["A", "A", "A#2", "A", "B", "A", "B", "A#2"].map(str::to_owned);
        assert_eq!(
            unique_names(&source).expect("names"),
            ["A", "A#1", "A#2", "A#3", "B", "A#4", "B#1", "A#2#1"]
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
}
