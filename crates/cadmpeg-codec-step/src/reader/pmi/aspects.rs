// SPDX-License-Identifier: Apache-2.0
//! The geometry that shape aspects identify.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{CurveId, OccurrenceId, PointId, SurfaceId};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::TessellationId;

use super::super::source_entities::{topology_entities, SourceEntity};
use super::super::topology::TopologyData;
use super::super::{source_numeric_id, step_source_id, RecordExt, ValueExt};
use super::{
    introduced, is_datum_target_name, is_dimension_name, is_shape_aspect_name, references,
};
use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord};

/// One usage record that identifies items of an aspect.
struct Usage {
    id: u64,
    items: Vec<u64>,
}

/// One relationship record and the aspect at its other end.
#[derive(Clone, Copy)]
struct Link {
    id: u64,
    aspect: u64,
}

/// The carriers of the document by source instance.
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

    /// The points, curves and surfaces made from record `id`, and its mesh.
    fn of_record(&self, id: u64) -> impl Iterator<Item = SourceEntity> + '_ {
        let points = self.points.get(&id).into_iter().flatten();
        let curves = self.curves.get(&id).into_iter().flatten();
        let surfaces = self.surfaces.get(&id).into_iter().flatten();
        let mesh = TessellationId::from(ids::tessellation(kind!("mesh"), id));
        points
            .cloned()
            .map(SourceEntity::Point)
            .chain(curves.cloned().map(SourceEntity::Curve))
            .chain(surfaces.cloned().map(SourceEntity::Surface))
            .chain(
                self.meshes
                    .contains(&mesh)
                    .then_some(SourceEntity::Mesh(mesh)),
            )
    }
}

/// The shape aspects of an exchange and the geometry that each identifies.
pub(super) struct Aspects<'a> {
    pub(super) exchange: &'a Exchange,
    topology: &'a TopologyData,
    pub(super) carriers: Carriers,
    occurrences: BTreeSet<OccurrenceId>,
    usages: BTreeMap<u64, Vec<Usage>>,
    related: BTreeMap<u64, Vec<Link>>,
    relating: BTreeMap<u64, Vec<Link>>,
    target_features: BTreeMap<u64, Link>,
    claims: HashSet<u64>,
    charged: BTreeSet<u64>,
    assumed: BTreeSet<u64>,
    losses: Vec<LossNote>,
}

/// The component of an assembly that a resolution is in.
struct Place {
    location: u64,
    path: OccurrencePath,
}

/// What one resolution found, in the order that the source states it.
#[derive(Default)]
struct Found {
    targets: Vec<InstanceTarget<PmiTarget>>,
    /// The items and the aspects found, each with the location that it has.
    items: BTreeSet<(u64, Option<u64>)>,
    visited: BTreeSet<(u64, Option<u64>)>,
    unresolved: Vec<u64>,
    /// Whether a datum that only datum targets establish has no items.
    without_targets: bool,
}

impl<'a> Aspects<'a> {
    pub(super) fn new(
        exchange: &'a Exchange,
        topology: &'a TopologyData,
        ir: &CadIr,
        ctx: &DecodeContext<'_>,
    ) -> Result<Self, CodecError> {
        let mut usages = BTreeMap::<u64, Vec<Usage>>::new();
        let mut related = BTreeMap::<u64, Vec<Link>>::new();
        let mut relating = BTreeMap::<u64, Vec<Link>>::new();
        for (&id, record) in exchange.records() {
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
            carriers: Carriers::of(ir),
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
            assumed: BTreeSet::new(),
            losses: Vec::new(),
        })
    }

    /// Whether `id` names a shape aspect.
    pub(super) fn is_aspect(&self, id: u64) -> bool {
        is_aspect(self.exchange, id)
    }

    /// The items that `aspect` identifies, in source order. A part of it with
    /// no item is an unresolved target, and is charged.
    pub(super) fn resolve(
        &mut self,
        aspect: u64,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        self.find(aspect, Found::default(), ctx)
    }

    /// The items of the features that establish `datum`. A datum that only
    /// datum targets establish has none.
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
        for id in found.unresolved {
            found.targets.push(InstanceTarget::new(unresolved(id)));
            self.charge(id);
            self.claims.insert(id);
        }
        Ok(found.targets)
    }

    /// The items that usages of `aspect` identify, without those of its parts.
    pub(super) fn region(&mut self, aspect: u64) -> Vec<InstanceTarget<PmiTarget>> {
        let mut found = Found::default();
        self.own_items(aspect, None, &mut found);
        found.targets
    }

    /// The items of the feature on which the datum target `target` lies.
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

    /// The datum that the datum feature `feature` establishes.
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

    /// The datum that the datum target `target` establishes.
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

    /// The records read and the losses charged.
    pub(super) fn finish(self) -> (HashSet<u64>, Vec<LossNote>) {
        (self.claims, self.losses)
    }

    fn has_partial(&self, id: u64, matches: impl Fn(&str) -> bool) -> bool {
        self.exchange
            .records()
            .get(id)
            .is_some_and(|record| record.partials.iter().any(|part| matches(&part.name)))
    }

    /// Charges an aspect with no item. A usage that identifies no decoded item
    /// is charged by its own record.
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

    /// Collects the items of `aspect`, each in the instance that `place` names.
    /// Returns whether datum targets establish `aspect` or a part of it and
    /// `found` is without them.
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
                path: self.occurrence_path(component.location),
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

    /// The one datum that the datum feature `feature` names as related, when
    /// no other datum relates to `feature` in either direction and each item
    /// of each usage of the datum decodes.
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

    /// Adds the items that usages of `datum` identify as the items of the
    /// datum feature `feature`, which identifies none of its own, and charges
    /// the assumption.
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

    /// Adds the items that usages of `aspect` identify.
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

    /// The datums that the common datum `aspect` consists of, or `None` when it
    /// is another aspect.
    pub(super) fn members_of_common_datum(&self, aspect: u64) -> Option<Vec<u64>> {
        self.has_partial(aspect, |name| name == "COMMON_DATUM")
            .then(|| self.parts(aspect).iter().map(|link| link.aspect).collect())
    }

    /// The aspects that `aspect` consists of: the members of a composite, the
    /// feature of a datum, or the targets of a datum with no feature. A plain
    /// aspect with no item of its own is read as the aspects it relates to.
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

    /// The parts of `aspect` by relationships that name it in the other
    /// direction: aspects that identify items of their own.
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

    fn occurrence_path(&self, location: u64) -> OccurrencePath {
        let record = self.exchange.records().get(location);
        let multi = record.and_then(|record| {
            introduced(record, "MULTI_LEVEL_REFERENCE_DESIGNATOR", 6, 0).and_then(ValueExt::list)
        });
        let usages = match multi {
            Some(usages) => usages.iter().filter_map(ValueExt::reference).collect(),
            None => vec![location],
        };
        let mut steps = Vec::with_capacity(usages.len());
        let mut held = true;
        for usage in usages {
            let id = OccurrenceId::from(ids::product(kind!("occurrence"), usage));
            held &= self.occurrences.contains(&id);
            steps.push(PathStep {
                occurrence: if held {
                    StepRef::Occurrence(id)
                } else {
                    StepRef::Native(native_name(usage))
                },
                configuration: None,
            });
        }
        OccurrencePath(steps)
    }

    fn item_targets(&self, item: u64) -> Vec<PmiTarget> {
        topology_entities(item, self.topology)
            .chain(self.carriers.of_record(item))
            .map(PmiTarget::from)
            .collect()
    }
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

/// A target known by its instance name only.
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

/// The definition and the items of a `GEOMETRIC_ITEM_SPECIFIC_USAGE` or an
/// `ITEM_IDENTIFIED_REPRESENTATION_USAGE` that presents no annotation.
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

/// The relating and related aspects of a relationship that is no dimension
/// and no more specific relationship than aggregation.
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

/// The `FEATURE_FOR_DATUM_TARGET_RELATIONSHIP` of each datum target and the
/// feature it relates. Two relationships of one target select none.
fn datum_target_features(exchange: &Exchange) -> BTreeMap<u64, Link> {
    let mut features = BTreeMap::new();
    let mut repeated = BTreeSet::new();
    for (id, record) in exchange.entities("FEATURE_FOR_DATUM_TARGET_RELATIONSHIP") {
        let parameters = match record.partial("SHAPE_ASPECT_RELATIONSHIP") {
            Some(partial) => partial.parameters.as_slice(),
            None => record.parameters(),
        };
        let end = |index: usize| parameters.get(index).and_then(ValueExt::reference);
        if let (Some(aspect), Some(target)) = (end(2), end(3)) {
            if features.insert(target, Link { id, aspect }).is_some() {
                repeated.insert(target);
            }
        }
    }
    features.retain(|target, _| !repeated.contains(target));
    features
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
