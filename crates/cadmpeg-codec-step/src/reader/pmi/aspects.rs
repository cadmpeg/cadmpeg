// SPDX-License-Identifier: Apache-2.0
//! The geometry that shape aspects identify.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{unique_entries, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{CurveId, OccurrenceId, PointId, SurfaceId};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;

use super::super::source_entities::{source_entities, topology_entities, SourceEntity};
use super::super::topology::TopologyData;
use super::super::{
    entity_type, named_parameter, source_numeric_id, step_source_id, RecordExt, ValueExt,
};
use super::{
    introduced, is_datum_target_name, is_dimension_name, is_pmi_entity_name, is_shape_aspect_name,
    references,
};
use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord};

struct Usage {
    id: u64,
    items: Vec<u64>,
}

#[derive(Clone, Copy)]
struct Link {
    id: u64,
    aspect: u64,
}

#[derive(Default)]
pub(super) struct Carriers {
    points: BTreeMap<u64, Vec<PointId>>,
    pub(super) curves: BTreeMap<u64, Vec<CurveId>>,
    surfaces: BTreeMap<u64, Vec<SurfaceId>>,
    meshes: BTreeSet<TessellationId>,
}

impl Carriers {
    fn of(ir: &CadIr) -> Self {
        let mut carriers = Self::default();
        for point in &ir.geometry.points {
            if let Some(source) = source_numeric_id(point.id.as_str(), "point") {
                let ids = carriers.points.entry(source).or_default();
                ids.push(point.id.clone());
            }
        }
        for curve in &ir.geometry.curves {
            if let Some(source) = source_numeric_id(curve.id.as_str(), "curve") {
                let ids = carriers.curves.entry(source).or_default();
                ids.push(curve.id.clone());
            }
        }
        for surface in &ir.geometry.surfaces {
            if let Some(source) = source_numeric_id(surface.id.as_str(), "surface") {
                let ids = carriers.surfaces.entry(source).or_default();
                ids.push(surface.id.clone());
            }
        }
        let meshes = ir.model.tessellations.iter();
        carriers.meshes = meshes.map(|mesh| mesh.id.clone()).collect();
        carriers
    }

    fn of_record(&self, id: u64) -> impl Iterator<Item = SourceEntity> + '_ {
        let mesh = TessellationId::from(ids::tessellation(kind!("mesh"), id));
        source_entities(&self.points, id, SourceEntity::Point)
            .chain(source_entities(&self.curves, id, SourceEntity::Curve))
            .chain(source_entities(&self.surfaces, id, SourceEntity::Surface))
            .chain(
                self.meshes
                    .contains(&mesh)
                    .then_some(SourceEntity::Mesh(mesh)),
            )
    }
}

pub(in crate::reader) struct Aspects<'a> {
    pub(super) exchange: &'a Exchange,
    topology: &'a TopologyData,
    pub(super) carriers: Carriers,
    occurrences: BTreeSet<OccurrenceId>,
    usages: BTreeMap<u64, Vec<Usage>>,
    related: BTreeMap<u64, Vec<Link>>,
    relating: BTreeMap<u64, Vec<Link>>,
    target_features: HashMap<u64, Link>,
    claims: HashSet<u64>,
    charged: BTreeSet<u64>,
    missing_occurrences: BTreeSet<(u64, u64)>,
    assumed: BTreeSet<u64>,
    losses: Vec<LossNote>,
}

/// What an aspect identifies: the decoded entities, and the aspects and items
/// that decode as none.
pub(in crate::reader) struct Members {
    pub(in crate::reader) targets: Vec<InstanceTarget<SourceEntity>>,
    pub(in crate::reader) unresolved: Vec<u64>,
}

struct Place {
    location: u64,
    path: OccurrencePath,
}

#[derive(Default)]
struct Found {
    targets: Vec<InstanceTarget<SourceEntity>>,
    items: BTreeSet<(u64, Option<u64>)>,
    unread: Vec<u64>,
    visited: BTreeSet<(u64, Option<u64>)>,
    unresolved: Vec<u64>,
    without_targets: bool,
}

impl<'a> Aspects<'a> {
    pub(in crate::reader) fn new(
        exchange: &'a Exchange,
        topology: &'a TopologyData,
        ir: &CadIr,
        ctx: &DecodeContext<'_>,
    ) -> Result<Self, CodecError> {
        let mut usages = BTreeMap::<u64, Vec<Usage>>::new();
        let mut related = BTreeMap::<u64, Vec<Link>>::new();
        let mut relating = BTreeMap::<u64, Vec<Link>>::new();
        let states_aspects = exchange
            .has_entity_matching(|name| is_shape_aspect_name(name) || is_pmi_entity_name(name));
        for (&id, record) in states_aspects
            .then(|| exchange.records())
            .into_iter()
            .flatten()
        {
            if let Some((definition, items)) = item_usage(record, ctx)? {
                let rows = usages.entry(definition).or_default();
                rows.push(Usage { id, items });
            }
            let ends = aspect_relationship(record).filter(|(first, second)| {
                [first, second]
                    .into_iter()
                    .all(|id| is_aspect(exchange, *id))
            });
            if let Some((first, second)) = ends {
                let links = related.entry(first).or_default();
                links.push(Link { id, aspect: second });
                let links = relating.entry(second).or_default();
                links.push(Link { id, aspect: first });
            }
        }
        Ok(Self {
            exchange,
            topology,
            carriers: if states_aspects {
                Carriers::of(ir)
            } else {
                Carriers::default()
            },
            occurrences: ir
                .model
                .occurrences
                .iter()
                .map(|occurrence| occurrence.id.clone())
                .collect(),
            usages,
            related,
            relating,
            target_features: datum_target_features(exchange),
            claims: HashSet::new(),
            charged: BTreeSet::new(),
            missing_occurrences: BTreeSet::new(),
            assumed: BTreeSet::new(),
            losses: Vec::new(),
        })
    }

    pub(in crate::reader) fn is_aspect(&self, id: u64) -> bool {
        is_aspect(self.exchange, id)
    }

    pub(super) fn resolve(
        &mut self,
        aspect: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        self.find(aspect, Found::default(), ctx)
    }

    pub(in crate::reader) fn members(
        &mut self,
        aspect: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Members, CodecError> {
        let mut found = Found::default();
        self.collect(aspect, None, &mut found, ctx)?;
        let mut unresolved = found.unresolved;
        unresolved.append(&mut found.unread);
        Ok(Members {
            targets: found.targets,
            unresolved,
        })
    }

    pub(super) fn members_of_datum(
        &mut self,
        datum: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        let found = Found {
            without_targets: true,
            ..Found::default()
        };
        self.find(datum, found, ctx)
    }

    fn find(
        &mut self,
        aspect: u64,
        mut found: Found,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        self.collect(aspect, None, &mut found, ctx)?;
        let mut targets = pmi_targets(found.targets);
        for id in found.unresolved {
            targets.push(InstanceTarget::new(unresolved(id)));
            self.charge(id);
            self.claims.insert(id);
        }
        Ok(targets)
    }

    pub(super) fn region(&mut self, aspect: u64) -> Vec<InstanceTarget<PmiTarget>> {
        let mut found = Found::default();
        self.own_items(aspect, None, &mut found);
        pmi_targets(found.targets)
    }

    pub(super) fn target_feature(
        &mut self,
        target: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        let Some(link) = self.target_features.get(&target).copied() else {
            return Ok(Vec::new());
        };
        self.claims.insert(link.id);
        self.resolve(link.aspect, ctx)
    }

    pub(super) fn datum_of(&self, feature: u64) -> Option<u64> {
        if !self.has_partial(feature, |name| {
            name == "DATUM_FEATURE" || name.ends_with("_WITH_DATUM_FEATURE")
        }) {
            return None;
        }
        let links = self.related.get(&feature).into_iter().flatten();
        let mut datums = links
            .map(|link| link.aspect)
            .filter(|id| self.has_partial(*id, |name| name == "DATUM"));
        let datum = datums.next()?;
        datums.next().is_none().then_some(datum)
    }

    pub(super) fn datum_of_target(&mut self, target: u64) -> Option<u64> {
        let is_datum = |link: &&Link| self.has_partial(link.aspect, |name| name == "DATUM");
        let links = |map: &BTreeMap<u64, Vec<Link>>| {
            let links = map.get(&target).into_iter().flatten();
            links.filter(is_datum).copied().collect::<Vec<_>>()
        };
        let mut datums = links(&self.related);
        let assumed = datums.is_empty();
        if assumed {
            datums = links(&self.relating);
        }
        match datums[..] {
            [] => None,
            [datum] => {
                self.claims.insert(datum.id);
                if assumed && self.assumed.insert(target) {
                    self.losses
                        .push(StepLossCode::PmiAspectDirectionAssumed.note(format!(
                            "datum target #{target} relates to no datum; it establishes the datum #{} that relates to it the other way",
                            datum.aspect
                        )));
                }
                Some(datum.aspect)
            }
            _ => {
                self.losses
                    .push(StepLossCode::PmiDatumTargetParameterUnread.note(format!(
                        "datum target #{target} relates to {} datums; it names none",
                        datums.len()
                    )));
                None
            }
        }
    }

    /// The claims and losses since the last call.
    pub(in crate::reader) fn take_outcome(&mut self) -> (HashSet<u64>, Vec<LossNote>) {
        (
            std::mem::take(&mut self.claims),
            std::mem::take(&mut self.losses),
        )
    }

    /// The decoded occurrence of `owner`, an assembly usage or its
    /// `PRODUCT_DEFINITION_SHAPE`.
    pub(in crate::reader) fn occurrence(&self, owner: u64) -> Option<OccurrenceId> {
        let usage = self
            .exchange
            .records()
            .get(owner)
            .and_then(|record| named_parameter(record, "PRODUCT_DEFINITION_SHAPE", 2)?.reference())
            .unwrap_or(owner);
        self.occurrences.get(&occurrence_id(usage)).cloned()
    }

    fn has_partial(&self, id: u64, matches: impl Fn(&str) -> bool) -> bool {
        self.exchange
            .records()
            .get(id)
            .is_some_and(|record| record.partials.iter().any(|part| matches(&part.name)))
    }

    fn charge(&mut self, id: u64) {
        let usages = self.usages.get(&id).into_iter().flatten();
        let mut charged = usages.filter(|usage| self.charged.contains(&usage.id));
        if charged.next().is_some() || !self.charged.insert(id) {
            return;
        }
        let name = match self.exchange.records().get(id) {
            Some(record) => record.partials.first().name.as_str(),
            None => "unread record",
        };
        self.losses.push(
            StepLossCode::PmiAspectUnresolved
                .note(format!("{name} #{id} identifies no decoded geometric item")),
        );
    }

    fn collect(
        &mut self,
        aspect: u64,
        place: Option<&Place>,
        found: &mut Found,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        let location = place.map(|place| place.location);
        if !found.visited.insert((aspect, location)) {
            return Ok(false);
        }
        let _depth = ctx.enter_nested("step_pmi_composite_aspect_walk")?;
        let exchange = self.exchange;
        let Some(record) = exchange.records().get(aspect) else {
            found.unresolved.push(aspect);
            return Ok(false);
        };
        if let Some(component) = component_path(record) {
            let place = Place {
                location: component.location,
                path: self.occurrence_path(aspect, component.location),
            };
            let by_targets = self.collect(component.aspect, Some(&place), found, ctx)?;
            self.claims.insert(aspect);
            if self.has_partial(component.location, |name| {
                name == "MULTI_LEVEL_REFERENCE_DESIGNATOR"
            }) {
                self.claims.insert(component.location);
            }
            return Ok(by_targets);
        }
        if let Some(link) = self.target_features.get(&aspect).copied() {
            self.claims.insert(link.id);
            return self.collect(link.aspect, place, found, ctx);
        }
        let stated = found.targets.len() + found.unresolved.len();
        self.own_items(aspect, place, found);
        if place.is_some() {
            let added = found.targets.len() + found.unresolved.len() - stated;
            ctx.charge_entities(
                cadmpeg_core::decode::u64_from_index(added + 1),
                "STEP shape aspect of a component",
            )?;
        }
        let mut parts = self.parts(aspect);
        if parts.is_empty() && !self.usages.contains_key(&aspect) {
            parts = self.assumed_parts(aspect);
            if !parts.is_empty() && self.assumed.insert(aspect) {
                self.losses
                    .push(StepLossCode::PmiAspectDirectionAssumed.note(format!(
                    "shape aspect #{aspect} has no part in the direction that its relationships state; it takes the items of the {} aspects that relate to it the other way",
                    parts.len()
                )));
            }
        }
        if parts.is_empty() && !self.usages.contains_key(&aspect) {
            if let Some(datum) = self.sole_datum_with_items(aspect) {
                self.datum_items(aspect, datum, place, found);
                return Ok(false);
            }
        }
        let mut by_targets = found.without_targets
            && self.has_partial(aspect, |name| name == "DATUM")
            && parts
                .iter()
                .any(|link| self.has_partial(link.aspect, is_datum_target_name));
        for link in parts {
            self.claims.insert(link.id);
            if !by_targets || !self.has_partial(link.aspect, is_datum_target_name) {
                by_targets |= self.collect(link.aspect, place, found, ctx)?;
            }
        }
        if !by_targets && found.targets.len() + found.unresolved.len() == stated {
            found.unresolved.push(aspect);
        } else {
            self.claims.insert(aspect);
        }
        Ok(by_targets)
    }

    fn sole_datum_with_items(&self, feature: u64) -> Option<u64> {
        if !self.has_partial(feature, |name| {
            name == "DATUM_FEATURE" || name.ends_with("_WITH_DATUM_FEATURE")
        }) {
            return None;
        }
        let is_datum = |id: &u64| self.has_partial(*id, |name| name == "DATUM");
        let named = |map: &BTreeMap<u64, Vec<Link>>| {
            map.get(&feature)
                .into_iter()
                .flatten()
                .map(|link| link.aspect)
                .filter(is_datum)
                .collect::<BTreeSet<u64>>()
        };
        let related = named(&self.related);
        let all = related
            .union(&named(&self.relating))
            .copied()
            .collect::<Vec<u64>>();
        let [datum] = all[..] else {
            return None;
        };
        let usages = self.usages.get(&datum)?;
        let decodes = !usages.is_empty()
            && usages.iter().all(|usage| {
                !usage.items.is_empty()
                    && usage
                        .items
                        .iter()
                        .all(|item| !self.item_targets(*item).is_empty())
            });
        (related.contains(&datum) && decodes).then_some(datum)
    }

    fn datum_items(&mut self, feature: u64, datum: u64, place: Option<&Place>, found: &mut Found) {
        self.claims.insert(feature);
        if self.assumed.insert(feature) {
            self.losses
                .push(StepLossCode::PmiDatumFeatureItemsAssumed.note(format!(
                    "datum feature #{feature} identifies no item of its own; it takes the items that usages of the datum #{datum} identify"
                )));
        }
        self.own_items(datum, place, found);
    }

    fn own_items(&mut self, aspect: u64, place: Option<&Place>, found: &mut Found) {
        let usages = self.usages.remove(&aspect).unwrap_or_default();
        for usage in &usages {
            self.usage(usage, place, found);
        }
        if !usages.is_empty() {
            self.usages.insert(aspect, usages);
        }
    }

    fn usage(&mut self, usage: &Usage, place: Option<&Place>, found: &mut Found) {
        let location = place.map(|place| place.location);
        let mut complete = !usage.items.is_empty();
        let first = !self.charged.contains(&usage.id);
        for &item in &usage.items {
            let entities = self.item_targets(item);
            complete &= !entities.is_empty();
            if entities.is_empty() {
                found.unread.push(item);
                self.charged.insert(usage.id);
                if first {
                    self.losses
                        .push(StepLossCode::PmiAspectUnresolved.note(format!(
                        "item usage #{} identifies #{item}, which decodes as no topology, carrier or mesh",
                        usage.id
                    )));
                }
            } else if found.items.insert((item, location)) {
                found
                    .targets
                    .extend(entities.into_iter().map(|entity| InstanceTarget {
                        entity,
                        path: place.map(|place| place.path.clone()),
                        state: None,
                    }));
            }
        }
        if complete {
            self.claims.insert(usage.id);
        }
    }

    pub(super) fn members_of_common_datum(&self, aspect: u64) -> Option<Vec<u64>> {
        self.has_partial(aspect, |name| name == "COMMON_DATUM")
            .then(|| self.parts(aspect).iter().map(|link| link.aspect).collect())
    }

    fn parts(&self, aspect: u64) -> Vec<Link> {
        let related = self.related.get(&aspect).map_or(&[][..], Vec::as_slice);
        if self.has_partial(aspect, |name| name == "COMMON_DATUM") {
            return related.to_vec();
        }
        if self.has_partial(aspect, |name| name == "DATUM") {
            let links = self.relating.get(&aspect).into_iter().flatten();
            let links = links.chain(related).copied().collect::<Vec<_>>();
            for established_by in ["DATUM_FEATURE", "DATUM_TARGET"] {
                let parts = links
                    .iter()
                    .copied()
                    .filter(|link| {
                        self.has_partial(link.aspect, |name| name.contains(established_by))
                    })
                    .collect::<Vec<_>>();
                if !parts.is_empty() {
                    return parts;
                }
            }
            return Vec::new();
        }
        let composite = self.has_partial(aspect, is_composite_name);
        if !composite
            && (self.usages.contains_key(&aspect) || self.has_partial(aspect, is_derived_name))
        {
            return Vec::new();
        }
        related
            .iter()
            .copied()
            .filter(|link| !self.has_partial(link.aspect, |name| name == "DATUM"))
            .collect()
    }

    fn assumed_parts(&self, aspect: u64) -> Vec<Link> {
        if self.has_partial(aspect, |name| {
            is_derived_name(name) || name == "COMMON_DATUM"
        }) {
            return Vec::new();
        }
        let links = self.relating.get(&aspect).map_or(&[][..], Vec::as_slice);
        let part_of_composite = !self.has_partial(aspect, |name| name == "DATUM")
            && links
                .iter()
                .any(|link| self.has_partial(link.aspect, is_composite_name));
        if part_of_composite {
            return Vec::new();
        }
        links
            .iter()
            .copied()
            .filter(|link| {
                self.usages.contains_key(&link.aspect)
                    && !self.has_partial(link.aspect, |name| {
                        name == "COMMON_DATUM"
                            || name.contains("DATUM_TARGET")
                            || name.starts_with("DATUM") && name != "DATUM_FEATURE"
                    })
            })
            .collect()
    }

    fn occurrence_path(&mut self, aspect: u64, location: u64) -> OccurrencePath {
        let record = self.exchange.records().get(location);
        let multi = record.and_then(|record| {
            introduced(record, "MULTI_LEVEL_REFERENCE_DESIGNATOR", 6, 0).and_then(ValueExt::list)
        });
        let usages: Vec<u64> = match multi {
            Some(usages) => usages.iter().filter_map(ValueExt::reference).collect(),
            None => vec![location],
        };
        let mut steps = Vec::with_capacity(usages.len());
        let mut held = true;
        for usage in usages {
            let id = occurrence_id(usage);
            let present = self.occurrences.contains(&id);
            held &= present;
            if !held && self.missing_occurrences.insert((aspect, usage)) {
                self.losses.push(StepLossCode::PmiAspectUnresolved.note(format!(
                    "COMPONENT_PATH_SHAPE_ASPECT #{aspect} references occurrence #{usage}, which is not a decoded occurrence of the assembly"
                )));
            }
            steps.push(PathStep::new(if held {
                StepRef::Occurrence(id)
            } else {
                StepRef::Native(native_name(usage))
            }));
        }
        OccurrencePath(steps)
    }

    /// The entities that the record `item` decodes as. A geometric set is its
    /// members, and it decodes as none when one of them does.
    fn item_targets(&self, item: u64) -> Vec<SourceEntity> {
        let own = self.entities(item);
        if !own.is_empty() {
            return own;
        }
        let members = self.exchange.records().get(item).and_then(|record| {
            let set = entity_type(record, &["GEOMETRIC_SET", "GEOMETRIC_CURVE_SET"])?;
            named_parameter(record, set, 1)?.list()
        });
        let mut entities = Vec::new();
        for member in members.into_iter().flatten() {
            let found = member.reference().map(|member| self.entities(member));
            match found {
                Some(mut found) if !found.is_empty() => entities.append(&mut found),
                _ => return Vec::new(),
            }
        }
        entities
    }

    fn entities(&self, item: u64) -> Vec<SourceEntity> {
        topology_entities(item, self.topology)
            .chain(self.carriers.of_record(item))
            .collect()
    }
}

fn occurrence_id(usage: u64) -> OccurrenceId {
    ids::product(kind!("occurrence"), usage).into()
}

fn pmi_targets(targets: Vec<InstanceTarget<SourceEntity>>) -> Vec<InstanceTarget<PmiTarget>> {
    targets
        .into_iter()
        .map(|target| InstanceTarget {
            entity: target.entity.into(),
            path: target.path,
            state: target.state,
        })
        .collect()
}

impl From<SourceEntity> for PmiTarget {
    fn from(entity: SourceEntity) -> Self {
        match entity {
            SourceEntity::Body(body) => Self::Body { body },
            SourceEntity::Face(face) => Self::Face { face },
            SourceEntity::Edge(edge) => Self::Edge { edge },
            SourceEntity::Vertex(vertex) => Self::Vertex { vertex },
            SourceEntity::Point(point) => Self::Point { point },
            SourceEntity::Curve(curve) => Self::Curve { curve },
            SourceEntity::Surface(surface) => Self::Surface { surface },
            SourceEntity::Mesh(tessellation) => Self::Tessellation { tessellation },
        }
    }
}

fn is_aspect(exchange: &Exchange, id: u64) -> bool {
    exchange.records().get(id).is_some_and(|record| {
        record
            .partials
            .iter()
            .any(|partial| is_shape_aspect_name(&partial.name))
    })
}

pub(super) fn unresolved(id: u64) -> PmiTarget {
    PmiTarget::Unresolved {
        native: native_name(id),
    }
}

fn native_name(id: u64) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("step"),
        value: NativeNameValue::Text(step_source_id(id)),
    }
}

fn item_usage(
    record: &RawRecord,
    ctx: &DecodeContext<'_>,
) -> Result<Option<(u64, Vec<u64>)>, CodecError> {
    if record.partials.iter().any(|partial| {
        partial
            .name
            .starts_with("DRAUGHTING_MODEL_ITEM_ASSOCIATION")
    }) {
        return Ok(None);
    }
    let Some(parameters) = [
        "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
        "GEOMETRIC_ITEM_SPECIFIC_USAGE",
    ]
    .into_iter()
    .filter_map(|name| record.partial(name))
    .map(|partial| partial.parameters.as_slice())
    .find(|parameters| parameters.len() >= 5) else {
        return Ok(None);
    };
    let Some(definition) = parameters[2].reference() else {
        return Ok(None);
    };
    let items = references(&parameters[4], ctx).collect::<Result<Vec<_>, _>>()?;
    Ok(Some((definition, items)))
}

fn aspect_relationship(record: &RawRecord) -> Option<(u64, u64)> {
    let partial = record.partial("SHAPE_ASPECT_RELATIONSHIP")?;
    let specific = record.partials.iter().any(|partial| {
        is_dimension_name(&partial.name)
            || partial.name == "FEATURE_FOR_DATUM_TARGET_RELATIONSHIP"
            || partial.name == "SHAPE_ASPECT_DERIVING_RELATIONSHIP"
    });
    if specific {
        return None;
    }
    let relating = partial.parameters.get(2)?.reference()?;
    let related = partial.parameters.get(3)?.reference()?;
    Some((relating, related))
}

fn datum_target_features(exchange: &Exchange) -> HashMap<u64, Link> {
    let relations = exchange.entities("FEATURE_FOR_DATUM_TARGET_RELATIONSHIP");
    unique_entries(relations.filter_map(|(id, record)| {
        let parameters = match record.partial("SHAPE_ASPECT_RELATIONSHIP") {
            Some(partial) => partial.parameters.as_slice(),
            None => record.parameters(),
        };
        let end = |index: usize| parameters.get(index).and_then(ValueExt::reference);
        let aspect = end(2)?;
        Some((end(3)?, Link { id, aspect }))
    }))
}

struct ComponentPath {
    location: u64,
    aspect: u64,
}

fn component_path(record: &RawRecord) -> Option<ComponentPath> {
    let parameter = |index| introduced(record, "COMPONENT_PATH_SHAPE_ASPECT", 4, index);
    Some(ComponentPath {
        location: parameter(0)?.reference()?,
        aspect: parameter(1)?.reference()?,
    })
}

fn is_composite_name(name: &str) -> bool {
    matches!(
        name,
        "COMPOSITE_SHAPE_ASPECT"
            | "CONTINUOUS_SHAPE_ASPECT"
            | "ALL_AROUND_SHAPE_ASPECT"
            | "BETWEEN_SHAPE_ASPECT"
            | "COMPOSITE_GROUP_SHAPE_ASPECT"
            | "COMPOSITE_UNIT_SHAPE_ASPECT"
            | "COMMON_DATUM"
    )
}

/// ISO 10303-47 `derived_shape_aspect` and its subtypes: geometry that is
/// computed from the related aspects and is not those aspects.
fn is_derived_name(name: &str) -> bool {
    matches!(
        name,
        "DERIVED_SHAPE_ASPECT"
            | "APEX"
            | "CENTRE_OF_SYMMETRY"
            | "EXTENSION"
            | "GEOMETRIC_ALIGNMENT"
            | "GEOMETRIC_CONTACT"
            | "GEOMETRIC_INTERSECTION"
            | "PARALLEL_OFFSET"
            | "PERPENDICULAR_TO"
            | "TANGENT"
    )
}
