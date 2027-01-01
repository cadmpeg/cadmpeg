// SPDX-License-Identifier: Apache-2.0
//! The planar and spatial sketches of a Fusion design (§6.1), restated from
//! the decoder's sketch records. Each sketch is the operation of the feature
//! that owns it. A sketch whose owner has no item of a listing timeline is
//! placed before the item that stores it as a result, else before the first
//! timeline item, or in an unordered `Group` where the document has no
//! timeline (§5.2). A construction plane, axis, or point
//! of a document without timeline items is a member of that group.
//!
//! A point entity that lies at the start, end, or center of a curve holds
//! that role on the curve when its record names the curve's record, or, where
//! no such point lies there, when its record names no curve record; a loss
//! names each point of a curve where two such point entities tie. A relation
//! on such a point of a curve names that point entity, else a point entity
//! minted there. The stored sketch origin point is the operand
//! `Frame(Origin)` and no entity (§6.1); a line whose middle is the origin
//! names the point entity that a coincidence holds there, else one minted
//! there with its coincidence. A native relation states each
//! operand its record holds. A dimension that binds no parameter of its scope states the value
//! that its parameter record stores, and a reference dimension binds a
//! `Driven` parameter minted for it. Text states its frame, path, or anchor.
//! An unrepresentable entity states its native kind; a loss names each.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::scalar::scalar_close;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{unique_index, DecodeContext, ResourceLimit};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameValue, InputReference, ScalarDimension,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::{
    Derivation, DerivationMode, EntityDefinition, EntityForm, Planar, PlanarCurve, Sketch,
    SketchConstraint, SketchEntity, SketchPlane, SketchRelation, SketchSolve, Spatial,
    SpatialSketch,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::design::stated_relation::{StatedRelation, Statement};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::{IdentityKeyTail, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use self::points::Points;
use self::poles::Poles;
use super::parameters::OwnerPlace;
use super::timeline;
use crate::design::features::Feature as Stored;
use crate::design::parameters::{Parameter, Value as StoredValue};
use crate::design::sketches;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchDerivation, SketchPointClosure};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;

mod points;
mod poles;
mod relations;
pub(super) mod source_picks;
mod spatial;
mod text;

#[derive(Default)]
pub(super) struct Sketches {
    pub(super) records: Vec<Sketch>,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    pub(super) spatial: Vec<SpatialSketch>,
    pub(super) spatial_entities: Vec<SketchEntity<Spatial>>,
    pub(super) spatial_constraints: Vec<SketchConstraint<Spatial>>,
    pub(super) parameters: Vec<DesignParameter>,
}

impl Sketches {
    pub(super) fn append(&mut self, mut scope: Self) {
        self.records.append(&mut scope.records);
        self.entities.append(&mut scope.entities);
        self.constraints.append(&mut scope.constraints);
        self.spatial.append(&mut scope.spatial);
        self.spatial_entities.append(&mut scope.spatial_entities);
        self.spatial_constraints
            .append(&mut scope.spatial_constraints);
        self.parameters.append(&mut scope.parameters);
    }
}

pub(super) fn outside(
    sketches: &sketches::Sketches,
    stored: &[Stored<'_>],
    features: &BTreeSet<FeatureId>,
    listing: &BTreeSet<String>,
) -> BTreeMap<String, Vec<Feature>> {
    let mut planar = HashMap::new();
    let mut spatial = HashMap::new();
    for feature in stored {
        if let Some((plane, space)) = &feature.sketch {
            planar.entry(plane).or_insert(feature);
            spatial.entry(space).or_insert(feature);
        }
    }
    let planar = sketches.planar.iter().map(|record| {
        (
            planar.get(&record.id).copied(),
            record.id.as_str(),
            (record.name.as_ref(), record.native_ref.as_deref()),
            FeatureOperation::Sketch(record.id.clone()),
        )
    });
    let spatial = sketches.spatial.iter().map(|record| {
        (
            spatial.get(&record.id).copied(),
            record.id.as_str(),
            (record.name.as_ref(), record.native_ref.as_deref()),
            FeatureOperation::SpatialSketch(record.id.clone()),
        )
    });
    let mut out = BTreeMap::<String, Vec<Feature>>::new();
    for (stored, id, (name, native), operation) in planar.chain(spatial) {
        if stored.is_some_and(|stored| features.contains(&stored.id)) {
            continue;
        }
        let member = match stored {
            Some(stored) => timeline::stated_item(stored, operation),
            None => Feature {
                unstated: None,
                id: minted(id, &operation),
                name: name.cloned(),
                suppressed: None,
                definition: timeline::definition(operation),
                placement: None,
                component: None,
                driven_by: None,
                native_ref: native.and_then(|id| native_record_id(id.to_owned())),
            },
        };
        let native = member
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .or(native);
        out.entry(prefix(native)).or_default().push(member);
    }
    for stored in stored.iter().filter(|stored| {
        !features.contains(&stored.id)
            && construction(stored)
            && !listing.contains(&prefix(Some(&stored.scope.id)))
    }) {
        out.entry(prefix(Some(&stored.scope.id)))
            .or_default()
            .push(timeline::stated_item(
                stored,
                FeatureOperation::unresolved(OperationFamily::Datum),
            ));
    }
    out
}

fn prefix(native: Option<&str>) -> String {
    native
        .and_then(cadmpeg_f3d_native::ids::native_stream)
        .map_or("", cadmpeg_f3d_native::ids::document_prefix)
        .to_owned()
}

pub(super) fn construction(stored: &Stored<'_>) -> bool {
    super::operation::family(&stored.scope.kind())
        == super::operation::Family::Typed(OperationFamily::Datum)
}

pub(super) type Listed<'a> = HashMap<String, (&'a str, u64)>;

pub(super) fn listed<'a>(
    scopes: &'a [DesignParameterScope],
    placements: &[DesignSketchPlacement],
) -> Listed<'a> {
    let containers = scopes
        .iter()
        .filter_map(|scope| Some((cadmpeg_f3d_native::ids::native_stream(&scope.id)?, scope)))
        .flat_map(|(stream, scope)| {
            let item = (stream, u64::from(scope.record_index));
            scope
                .result_sketches
                .iter()
                .map(move |sketch| ((stream, u64::from(*sketch)), item))
        })
        .collect::<HashMap<_, _>>();
    let mut out = Listed::new();
    if containers.is_empty() {
        return out;
    }
    for placement in placements {
        let item = cadmpeg_f3d_native::ids::native_stream(&placement.id)
            .and_then(|stream| containers.get(&(stream, placement.entity_id.suffix())));
        if let Some(item) = item {
            out.insert(
                crate::record_ids::neutral_sketch_id(placement).to_string(),
                *item,
            );
            out.insert(
                crate::record_ids::neutral_spatial_sketch_id(placement).to_string(),
                *item,
            );
        }
    }
    out
}

pub(super) fn owners<'a>(
    placements: &'a [DesignSketchPlacement],
    stored: &'a [Stored<'_>],
    features: impl Iterator<Item = &'a Feature>,
) -> HashMap<(&'a str, u64), &'a FeatureId> {
    let placed = stored
        .iter()
        .filter_map(|feature| Some((&feature.id, feature.sketch.as_ref()?)))
        .collect::<HashMap<_, _>>();
    let mut holders = HashMap::new();
    for feature in features {
        match &feature.definition.operation {
            FeatureOperation::Sketch(sketch) => {
                holders.insert(sketch.as_str(), &feature.id);
            }
            FeatureOperation::SpatialSketch(sketch) => {
                holders.insert(sketch.as_str(), &feature.id);
            }
            _ => {
                if let Some((planar, spatial)) = placed.get(&feature.id) {
                    holders.insert(planar.as_str(), &feature.id);
                    holders.insert(spatial.as_str(), &feature.id);
                }
            }
        }
    }
    placements
        .iter()
        .filter_map(|placement| {
            let holder = holders
                .get(crate::record_ids::neutral_sketch_id(placement).as_str())
                .or_else(|| {
                    holders.get(crate::record_ids::neutral_spatial_sketch_id(placement).as_str())
                })?;
            let stream = cadmpeg_f3d_native::ids::native_stream(&placement.id)?;
            Some(((stream, placement.entity_id.suffix()), *holder))
        })
        .collect()
}

/// Place unlisted owners in the history order of the ordered container that
/// holds their place, or in a root group where the document has no timeline
/// (§5.2).
///
/// An owner whose scope tail stores a state in the history of a listed item
/// takes the place before the first such item whose state follows it, or after
/// the last such item where none follows. Another owner takes the place before
/// the item whose result owner lists its sketch: the sketch is a result that
/// the item stores. An owner with neither takes the first place of the first
/// timeline, and a loss names it.
pub(super) fn hold(
    ctx: &DecodeContext<'_>,
    prefix: &str,
    owners: Vec<Feature>,
    stored: &[Stored<'_>],
    (tails, listed): (&super::states::Tails<'_>, &Listed<'_>),
    into: &mut timeline::Projected,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let items = &into.items;
    let mut timelines = into
        .containers
        .iter_mut()
        .filter_map(|container| match container {
            Container::Ordered {
                members, folders, ..
            } => Some((members, folders)),
            _ => None,
        })
        .collect::<Vec<_>>();
    if !timelines.is_empty() {
        let mut before = vec![BTreeMap::<usize, Vec<Member>>::new(); timelines.len()];
        for owner in &owners {
            let found = |index_in: &dyn Fn(&[Member]) -> Option<usize>| {
                timelines
                    .iter()
                    .enumerate()
                    .find_map(|(at, (members, _))| Some((at, index_in(members)?)))
            };
            let (at, index) = found(&|members| place(owner, stored, tails, members, items))
                .or_else(|| found(&|members| before_item(owner, listed, members, items)))
                .unwrap_or_else(|| {
                    losses.push(F3dLossCode::HistorySketchOwnerAssumed.note(format!(
                        "the scope tail of sketch owner {} stores no state of a timeline item, no result owner of one timeline item lists its sketch, and the owner takes the first place of the history order",
                        owner.id.as_str()
                    )));
                    (0, 0)
                });
            before[at]
                .entry(index)
                .or_default()
                .push(Member::Feature(owner.id.clone()));
        }
        for ((members, folders), mut before) in timelines.iter_mut().zip(before) {
            for (index, inserted) in before.iter().rev() {
                for folder in folders.iter_mut() {
                    for _ in inserted {
                        folder.insert_member(*index);
                    }
                }
            }
            let capacity = members.len().checked_add(owners.len()).ok_or_else(|| {
                CodecError::malformed("F3D v11 sketch owner timeline length overflows usize")
            })?;
            let mut ordered = Vec::with_capacity(capacity);
            for (index, member) in std::mem::take(*members).into_iter().enumerate() {
                ordered.extend(before.remove(&index).unwrap_or_default());
                ordered.push(member);
            }
            ordered.extend(before.into_values().flatten());
            **members = ordered;
        }
        into.features.extend(owners);
        return Ok(());
    }
    let group = group_id(prefix);
    ctx.charge_entities(1, "project F3D v11 sketch group")?;
    into.containers.push(Container::Unordered {
        name: None,
        id: group,
        kind: UnorderedKind::Group,
        members: owners
            .iter()
            .map(|owner| Member::Feature(owner.id.clone()))
            .collect(),
    });
    into.features.extend(owners);
    Ok(())
}

fn place(
    owner: &Feature,
    stored: &[Stored<'_>],
    tails: &super::states::Tails<'_>,
    members: &[Member],
    items: &BTreeMap<FeatureId, (String, u64)>,
) -> Option<usize> {
    let scope = stored.iter().find(|stored| stored.id == owner.id)?.scope;
    let key = (
        cadmpeg_f3d_native::ids::native_stream(&scope.id)?,
        u64::from(scope.record_index),
    );
    let own = tails.get(&key)?;
    let (history, state) = (own.history?, own.state.or(own.previous)?);
    let mut after = None;
    for (index, member) in members.iter().enumerate() {
        let Member::Feature(id) = member else {
            continue;
        };
        let Some((stream, record)) = items.get(id) else {
            continue;
        };
        let Some(tail) = tails.get(&(stream.as_str(), *record)) else {
            continue;
        };
        let Some(listed) = tail.state.filter(|_| tail.history == Some(history)) else {
            continue;
        };
        if listed > state {
            return Some(index);
        }
        after = Some(index.checked_add(1)?);
    }
    after
}

fn before_item(
    owner: &Feature,
    listed: &Listed<'_>,
    members: &[Member],
    items: &BTreeMap<FeatureId, (String, u64)>,
) -> Option<usize> {
    let sketch = match &owner.definition.operation {
        FeatureOperation::Sketch(sketch) => sketch.as_str(),
        FeatureOperation::SpatialSketch(sketch) => sketch.as_str(),
        _ => return None,
    };
    let (stream, record) = listed.get(sketch)?;
    members.iter().position(|member| match member {
        Member::Feature(id) => items
            .get(id)
            .is_some_and(|(found, item)| found == stream && item == record),
        Member::Container(_) => false,
    })
}

fn group_id(prefix: &str) -> ContainerId {
    let (namespace, _) = cadmpeg_f3d_native::ids::derived(
        &format!("f3d:{prefix}"),
        cadmpeg_ir::identity_namespace!("f3d", "design", "container"),
    );
    ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &namespace,
        cadmpeg_ir::identity_key!("sketches"),
    ))
}

fn minted(sketch: &str, operation: &FeatureOperation) -> FeatureId {
    let namespace = match operation {
        FeatureOperation::SpatialSketch(_) => {
            cadmpeg_ir::identity_namespace!("f3d", "design", "spatial-sketch-owner")
        }
        _ => cadmpeg_ir::identity_namespace!("f3d", "design", "sketch-owner"),
    };
    let (namespace, alone) = cadmpeg_f3d_native::ids::derived(sketch, namespace);
    let tail = IdentityKeyTail::percent_encode(&alone);
    // Not `length_prefixed`: the written id states the length before encoding.
    let key = cadmpeg_ir::ids::IdentityKey::from(alone.len())
        .then(cadmpeg_ir::identity_key!(":"))
        .with_tail(&tail);
    FeatureId::compose(&namespace, key)
}

pub(super) type Placed<'a> = HashMap<&'a FeatureId, &'a (SketchId, SpatialSketchId)>;

pub(super) struct Held<'a, S, E, C> {
    sketch: &'a S,
    entities: Vec<&'a E>,
    constraints: Vec<&'a C>,
}

type PlanarRecords<'a> =
    Held<'a, sketches::Sketch, sketches::SketchEntity, sketches::SketchConstraint>;

type SpatialRecords<'a> = Held<
    'a,
    sketches::SpatialSketch,
    sketches::SpatialSketchEntity,
    sketches::SpatialSketchConstraint,
>;

impl<'a, S, E, C> Held<'a, S, E, C> {
    fn new(sketch: &'a S) -> Self {
        Self {
            sketch,
            entities: Vec::new(),
            constraints: Vec::new(),
        }
    }
}

pub(super) struct Records<'a> {
    planar: HashMap<&'a SketchId, PlanarRecords<'a>>,
    spatial: HashMap<&'a SpatialSketchId, SpatialRecords<'a>>,
    parameters: HashMap<&'a ParameterId, &'a Parameter>,
    owned: HashMap<(&'a str, u32), Option<&'a ParameterId>>,
}

impl<'a> Records<'a> {
    pub(super) fn new(
        sketches: &'a sketches::Sketches,
        parameters: &'a [Parameter],
        places: &'a HashMap<String, OwnerPlace>,
        losses: &mut Vec<LossNote>,
    ) -> Self {
        let mut stray = Vec::new();
        let mut planar = sketches
            .planar
            .iter()
            .map(|sketch| (&sketch.id, Held::new(sketch)))
            .collect::<HashMap<_, PlanarRecords<'_>>>();
        for entity in &sketches.entities {
            match planar.get_mut(&entity.sketch) {
                Some(held) => held.entities.push(entity),
                None => stray.push((entity.id().to_string(), entity.sketch.to_string())),
            }
        }
        for constraint in &sketches.constraints {
            match planar.get_mut(&constraint.sketch) {
                Some(held) => held.constraints.push(constraint),
                None => stray.push((constraint.id.to_string(), constraint.sketch.to_string())),
            }
        }
        let mut spatial = sketches
            .spatial
            .iter()
            .map(|sketch| (&sketch.id, Held::new(sketch)))
            .collect::<HashMap<_, SpatialRecords<'_>>>();
        for entity in &sketches.spatial_entities {
            match spatial.get_mut(&entity.sketch) {
                Some(held) => held.entities.push(entity),
                None => stray.push((entity.id().to_string(), entity.sketch.to_string())),
            }
        }
        for constraint in &sketches.spatial_constraints {
            match spatial.get_mut(&constraint.sketch) {
                Some(held) => held.constraints.push(constraint),
                None => stray.push((constraint.id.to_string(), constraint.sketch.to_string())),
            }
        }
        if let Some((record, sketch)) = stray.first() {
            losses.push(F3dLossCode::SketchPlacementUnprojected.note(format!(
                "{} sketch entities and relations, first {record}, name a sketch that the model does not state, first {sketch}; the model omits them.",
                stray.len()
            )));
        }
        Self {
            planar,
            spatial,
            parameters: parameters
                .iter()
                .map(|parameter| (&parameter.id, parameter))
                .collect(),
            owned: unique_index(parameters.iter().filter_map(|parameter| {
                let place = places.get(&parameter.record)?;
                Some(((place.list.0.as_str(), place.owner_index), &parameter.id))
            })),
        }
    }

    /// The one parameter whose owner is the record `owner` of `stream`.
    fn owned_by(&self, stream: &str, owner: u32) -> Option<&'a ParameterId> {
        *self.owned.get(&(stream, owner))?
    }

    fn stored_quantity(&self, parameter: &ParameterId) -> Option<Quantity> {
        Some(self.parameters.get(parameter)?.quantity()?.0)
    }

    fn stored_text(&self, parameter: &ParameterId) -> Option<&'a str> {
        match &self.parameters.get(parameter)?.value {
            StoredValue::Text(text) => Some(text),
            StoredValue::Number { .. } => None,
        }
    }

    fn stored_value(&self, parameter: &ParameterId, quantity: Quantity) -> Option<FiniteReal> {
        let (of, value) = self.parameters.get(parameter)?.quantity()?;
        (of == quantity).then_some(value)
    }
}

pub(super) struct Scope<'a> {
    pub(super) placed: &'a Placed<'a>,
    pub(super) ctx: &'a DecodeContext<'a>,
    pub(super) records: &'a Records<'a>,
    pub(super) incidence: &'a Incidence,
    pub(super) linear: f64,
    pub(super) definition: &'a ProductDefinitionId,
    pub(super) unordered: &'a BTreeSet<FeatureId>,
    pub(super) parameters: &'a [&'a DesignParameter],
}

impl Scope<'_> {
    fn native_quantity(&self, parameter: &ParameterId) -> Option<Quantity> {
        self.parameters
            .iter()
            .find(|candidate| &candidate.id == parameter)
            .and_then(|candidate| match candidate.kind {
                Some(ValueKind::Quantity(quantity)) => Some(quantity),
                _ => None,
            })
            .or_else(|| self.records.stored_quantity(parameter))
    }
}

#[derive(Default)]
pub(super) struct Incidence {
    curves: HashMap<String, Vec<String>>,
    origins: HashSet<String>,
    flags: HashMap<String, NonBlankString>,
    construction: HashMap<String, bool>,
    derived: HashMap<String, Derived>,
}

/// The derivation record that made a point or curve record (§6.1).
#[derive(PartialEq)]
struct Derived {
    mode: DerivationMode,
    source: u32,
    piece: Option<u32>,
}

/// The mode of `derivation`: a flag-0 record copies its source, and the kind
/// word of a flag-1 record names its operation (§6.1).
fn derivation_mode(derivation: &SketchDerivation) -> DerivationMode {
    if derivation.projects_onto_sketch_plane() {
        return DerivationMode::Project;
    }
    match (derivation.projected, derivation.kind) {
        (false, _) => DerivationMode::Include,
        (true, 2) => DerivationMode::Intersect,
        (true, 4) => DerivationMode::Native(cadmpeg_core::nonblank_literal!("f3d:project_body")),
        (true, kind) => DerivationMode::Native(
            NonBlankString::new(format!("f3d:derivation_kind_{kind}"))
                .unwrap_or_else(|| cadmpeg_core::nonblank_literal!("f3d:derivation_kind")),
        ),
    }
}

impl Incidence {
    pub(super) fn derive<'r>(
        &mut self,
        derivations: &[SketchDerivation],
        records: impl IntoIterator<Item = (&'r str, u32)>,
        losses: &mut Vec<LossNote>,
    ) {
        let records = records
            .into_iter()
            .filter_map(|(id, index)| {
                Some(((cadmpeg_f3d_native::ids::native_stream(id)?, index), id))
            })
            .collect::<HashMap<_, _>>();
        let mut unnamed = Vec::new();
        let mut conflicts = Vec::new();
        for derivation in derivations {
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&derivation.id) else {
                continue;
            };
            let mode = derivation_mode(derivation);
            let source = derivation
                .resolved_source
                .as_ref()
                .map(|resolved| resolved.member_record_index)
                .or_else(|| {
                    derivation
                        .sibling_candidates
                        .first()
                        .map(|candidate| candidate.member_record_index)
                })
                .or_else(|| {
                    derivation
                        .resolved_sketch_source
                        .as_ref()
                        .map(|resolved| resolved.member_record_index)
                })
                .or_else(|| {
                    derivation
                        .datum_source
                        .map(|named| named.member_record_index)
                })
                .unwrap_or(derivation.source_reference);
            let results = derivation.results.iter().flatten().copied();
            let count = results.clone().count();
            for (piece, result) in results.enumerate() {
                let Some(id) = records.get(&(stream, result)) else {
                    unnamed.push((derivation.record_index, result));
                    continue;
                };
                let derived = Derived {
                    mode: mode.clone(),
                    source,
                    piece: Derivation::piece_of(piece, count),
                };
                match self.derived.entry((*id).to_owned()) {
                    Entry::Vacant(entry) => {
                        entry.insert(derived);
                    }
                    Entry::Occupied(first) => {
                        if *first.get() != derived {
                            conflicts.push((derivation.record_index, *id));
                        }
                    }
                }
            }
        }
        if let Some((record, id)) = conflicts.first() {
            losses.push(F3dLossCode::SketchDerivationConflict.note(format!(
                "{} result(s) of sketch derivation records, first record {record} result {id}, have an earlier derivation with other content; the earlier one states them.",
                conflicts.len()
            )));
        }
        if let Some((record, result)) = unnamed.first() {
            losses.push(F3dLossCode::SketchDerivationUndecoded.note(format!(
                "{} result(s) of sketch derivation records, first record {record} result {result}, name no decoded sketch point or curve record; those results stay free entities.",
                unnamed.len()
            )));
        }
    }

    fn derivation(&self, native_ref: Option<&str>, at: &Anchor) -> Option<Derivation> {
        let derived = self.derived.get(native_ref?)?;
        let mut source = super::read::record(derived.source);
        source.at = at.clone();
        Some(Derivation {
            piece: derived.piece,
            ..Derivation::new(derived.mode.clone(), source)
        })
    }

    fn construction(&self, native_ref: Option<&str>) -> Option<bool> {
        self.construction.get(native_ref?).copied()
    }

    pub(super) fn new<'r>(
        curves: impl IntoIterator<Item = (&'r str, u32)>,
        points: impl IntoIterator<Item = (&'r str, &'r [u32], bool)>,
    ) -> Self {
        let curve_ids = curves
            .into_iter()
            .filter_map(|(id, index)| {
                Some(((cadmpeg_f3d_native::ids::native_stream(id)?, index), id))
            })
            .collect::<HashMap<_, _>>();
        let mut out = Self::default();
        for (point, incident, origin) in points {
            if origin {
                out.origins.insert(point.to_owned());
            }
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(point) else {
                continue;
            };
            let named = incident
                .iter()
                .filter_map(|record| curve_ids.get(&(stream, *record)))
                .map(|curve| (*curve).to_owned())
                .collect::<Vec<_>>();
            if !named.is_empty() {
                out.curves.insert(point.to_owned(), named);
            }
        }
        out
    }

    pub(super) fn from_records(
        curves: &[cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity],
        points: &[cadmpeg_f3d_native::records::sketch_geometry::SketchPoint],
    ) -> Self {
        let mut incidence = Self::new(
            curves
                .iter()
                .map(|curve| (curve.id.as_str(), curve.record_index)),
            points.iter().map(|point| {
                (
                    point.id.as_str(),
                    point.companion().incident_curves,
                    point.flags()[5] != 0,
                )
            }),
        );
        incidence.construction = curves
            .iter()
            .filter_map(|curve| Some((curve.id.clone(), curve.construction?)))
            .collect();
        incidence.flags = points
            .iter()
            .filter_map(|point| {
                let flags = point.flags();
                let stored = &flags[..point.stored_flags().len()];
                if stored == [0; 8]
                    && incidence.curves.contains_key(&point.id)
                    && point.closure() == Some(SketchPointClosure::Selector0State1)
                {
                    return None;
                }
                let flags = cadmpeg_ir::native::bytes::NativeBytes::from(stored).to_string();
                Some((point.id.clone(), NonBlankString::new(flags)?))
            })
            .collect();
        incidence
    }

    fn point_options(&self, native_ref: Option<&str>) -> NativeOptions {
        let mut options = NativeOptions::new();
        if let Some(flags) = native_ref.and_then(|id| self.flags.get(id)) {
            options.insert(
                cadmpeg_ir::codec_name!("f3d:point_flags"),
                NativeOption::Text(Dimension::Literal(flags.clone())),
            );
        }
        options
    }

    fn standing(
        &self,
        curve: &sketches::SketchEntity,
        point: &sketches::SketchEntity,
    ) -> Option<u8> {
        match point
            .native_ref
            .as_deref()
            .and_then(|point| self.curves.get(point))
        {
            None => Some(1),
            Some(curves) => curve
                .native_ref
                .as_ref()
                .is_some_and(|curve| curves.contains(curve))
                .then_some(0),
        }
    }

    /// Whether `point` is the stored sketch origin point (§6.1).
    fn origin(&self, point: &sketches::SketchEntity) -> bool {
        matches!(point.geometry.curve(), Some(PlanarCurve::Point(_)))
            && point
                .native_ref
                .as_ref()
                .is_some_and(|point| self.origins.contains(point))
    }
}

pub(super) fn project(
    scope: &Scope<'_>,
    features: &mut [Feature],
    out: &mut Sketches,
    losses: &mut Vec<LossNote>,
) -> Result<(), ResourceLimit> {
    let mut restated = BTreeSet::new();
    let mut spatial = BTreeSet::new();
    for feature in features {
        let (planar, space) = match &feature.definition.operation {
            FeatureOperation::Sketch(id) => (Some(id), None),
            FeatureOperation::SpatialSketch(id) => (None, Some(id)),
            FeatureOperation::Unresolved {
                family: OperationFamily::Sketch,
                ..
            } => scope
                .placed
                .get(&feature.id)
                .map_or((None, None), |(planar, spatial)| {
                    (Some(planar), Some(spatial))
                }),
            _ => (None, None),
        };
        let anchor = if scope.unordered.contains(&feature.id) {
            Anchor::Current
        } else {
            Anchor::Input
        };
        if let Some(held) = space
            .filter(|id| !spatial.contains(*id))
            .and_then(|id| scope.records.spatial.get(id))
        {
            let id = &held.sketch.id;
            spatial.insert(id.clone());
            spatial::restate(&feature.id, held, scope, &anchor, out, losses);
            feature.definition.operation = FeatureOperation::SpatialSketch(id.clone());
            continue;
        }
        let Some(held) = planar
            .filter(|id| !restated.contains(*id))
            .and_then(|id| scope.records.planar.get(id))
        else {
            continue;
        };
        let id = &held.sketch.id;
        restated.insert(id.clone());
        restate(&feature.id, held, scope, anchor, out, losses)?;
        feature.definition.operation = FeatureOperation::Sketch(id.clone());
    }
    Ok(())
}

fn restate(
    owner: &FeatureId,
    held: &PlanarRecords<'_>,
    scope: &Scope<'_>,
    anchor: Anchor,
    out: &mut Sketches,
    losses: &mut Vec<LossNote>,
) -> Result<(), ResourceLimit> {
    let record = held.sketch;
    let mut derived = DerivedEntities::default();
    let before = out.entities.len();
    let mut layouts = text::Layouts::new(held);
    let mut points = Points::new(
        scope.ctx,
        &held.entities,
        scope.incidence,
        scope.linear,
        losses,
    )?;
    let poles = Poles::new(&held.constraints, &points);
    for entity in &held.entities {
        if points.is_origin(entity.id()) {
            continue;
        }
        let (definition, native_options) = match &entity.geometry {
            sketches::SketchGeometry::Curve(curve) => {
                let curve = sketches::neutral_curve(curve).into_owned();
                let definition = match scope
                    .incidence
                    .derivation(entity.native_ref.as_deref(), &anchor)
                {
                    Some(derivation) => {
                        derived.note(entity.id().to_string(), &derivation);
                        EntityDefinition::Defined {
                            form: Box::new(EntityForm::Derived(Box::new(derivation))),
                            solved: Some(curve),
                        }
                    }
                    None => EntityDefinition::Free(curve),
                };
                (
                    definition,
                    scope.incidence.point_options(entity.native_ref.as_deref()),
                )
            }
            sketches::SketchGeometry::Text(stored) => {
                let (form, options) = layouts.project(entity, stored, scope, &points, out, losses);
                (
                    EntityDefinition::Defined {
                        form: Box::new(form),
                        solved: None,
                    },
                    options,
                )
            }
        };
        out.entities.push(SketchEntity {
            roles: points
                .roles(entity.id())
                .into_iter()
                .chain(poles.roles(entity.id()))
                .collect(),
            construction: if entity.construction {
                Some(true)
            } else {
                scope.incidence.construction(entity.native_ref.as_deref())
            },
            native_options,
            native_ref: entity.native_ref.clone().and_then(native_record_id),
            ..SketchEntity::new(entity.id().clone(), record.id.clone(), definition)
        });
    }
    derived.charge(&record.id.to_string(), losses);
    let stated = held
        .constraints
        .iter()
        .map(|constraint| relations::stated(&constraint.definition))
        .collect::<Vec<_>>();
    for (_, stated) in &stated {
        points.locate(scope.ctx, &stated.places())?;
    }
    out.entities.extend(points.minted(&record.id));
    points.hold_origin(out.entities.get(before..).unwrap_or_default(), &stated);
    for (constraint, (name, stated)) in held.constraints.iter().zip(&stated) {
        if layouts.consumed(&constraint.id) || poles.consumed(&constraint.id) {
            continue;
        }
        let (mut statement, unbound) = relation(
            constraint,
            (name, stated),
            owner,
            scope,
            &mut points,
            &anchor,
            out,
        );
        relations::state_sector(&mut statement, &constraint.definition);
        let Statement::Relations(relation, _) = &statement else {
            losses.push(F3dLossCode::DesignSketchRelationSinglePoint.note(format!(
                "sketch relation {} names one point for all operands; the point states the coincidence, and the design holds no relation record for it",
                constraint.id
            )));
            continue;
        };
        if matches!(relation, SketchRelation::Native { .. }) {
            losses.push(F3dLossCode::DesignSketchRelationNative.note(format!(
                "sketch relation {} has no typed relation of its operands and value; it states its native kind",
                constraint.id
            )));
        }
        if unbound {
            losses.push(F3dLossCode::DesignSketchDimensionUnbound.note(format!(
                "sketch dimension {} binds no design parameter of its scope; it states the value its parameter record stores, or no value",
                constraint.id
            )));
        }
        if points.unplaced(&stated.places()) {
            losses.push(F3dLossCode::DesignSketchLocusUnplaced.note(format!(
                "sketch relation {} names an end of a closed or unbounded curve, the center of a curve that has none, or a point whose minted id another entity holds; it states the curve",
                constraint.id
            )));
        }
        out.constraints.extend(
            statement.constraints(
                constraint.id.clone(),
                &record.id,
                relations::native_options(&constraint.definition),
                constraint
                    .native_ref
                    .clone()
                    .and_then(native_record_id)
                    .as_ref(),
            ),
        );
    }
    out.records.push(Sketch {
        name: record.name.clone(),
        origin: record.origin,
        native_ref: record.native_ref.clone().and_then(native_record_id),
        ..Sketch::new(
            record.id.clone(),
            owner.clone(),
            SketchPlane::Placed(Box::new(Construction {
                inputs: vec![ConstructionInput {
                    reference: Some(InputReference::Picks(Selection::new(anchor, Picks::Unread))),
                    ..ConstructionInput::new()
                }],
                resolved: FrameValue::from_normal_and_u_axis(
                    record.frame.origin,
                    record.frame.normal,
                    record.frame.u_axis,
                ),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved_in: BTreeMap::new(),
            })),
            SketchSolve::new(EvaluationStatus::Current),
        )
    });
    Ok(())
}

#[derive(Default)]
struct DerivedEntities {
    entities: Vec<String>,
    native: Vec<String>,
}

impl DerivedEntities {
    fn note(&mut self, entity: String, derivation: &Derivation) {
        if matches!(derivation.mode, DerivationMode::Native(_)) {
            self.native.push(entity.clone());
        }
        self.entities.push(entity);
    }

    fn charge(self, sketch: &str, losses: &mut Vec<LossNote>) {
        if let Some(first) = self.entities.first() {
            losses.push(derivation_source_native_note(
                sketch,
                self.entities.len(),
                first,
            ));
        }
        if let Some(first) = self.native.first() {
            losses.push(F3dLossCode::DesignSketchDerivationModeNative.note(format!(
                "{} derived entities of sketch {sketch}, first {first}, have a derivation kind with no typed mode; they state the native kind",
                self.native.len()
            )));
        }
    }
}

fn derivation_source_native_note(sketch: &str, count: usize, first: &str) -> LossNote {
    F3dLossCode::DesignSketchDerivationSourceNative.note(format!(
        "{count} derived entities of sketch {sketch}, first {first}, state the selection record of their derivation as a native source; the picked model entities are not resolved"
    ))
}

fn record_unresolved_derivation<'d, S: cadmpeg_ir::design::ops::sketch::SketchSpace>(
    sketch: &'d str,
    entity_id: &str,
    definition: &EntityDefinition<S>,
    is_unresolved: &impl Fn(&Derivation) -> bool,
    unresolved_by_sketch: &mut BTreeMap<&'d str, (Option<usize>, String)>,
) {
    if let EntityDefinition::Defined { form, .. } = definition {
        if let EntityForm::Derived(derivation) = form.as_ref() {
            if is_unresolved(derivation) {
                let entry = unresolved_by_sketch
                    .entry(sketch)
                    .or_insert_with(|| (Some(0_usize), entity_id.to_owned()));
                entry.0 = entry.0.and_then(|count| count.checked_add(1));
            }
        }
    }
}

pub(super) fn restate_derivation_sources(
    design: &cadmpeg_ir::document::Design,
    losses: &mut Vec<LossNote>,
) {
    let code = F3dLossCode::DesignSketchDerivationSourceNative.kind();
    if !losses.iter().any(|loss| loss.code == code) {
        return;
    }
    let unresolved_pick = |pick: &cadmpeg_ir::design::selection::Picked| {
        pick.resolved.is_none()
            && matches!(
                pick.target,
                cadmpeg_ir::design::selection::PickTarget::Native { .. }
            )
    };
    let is_unresolved = |derivation: &Derivation| match &derivation.source.picks {
        Picks::Unread => true,
        Picks::Named(members) => members.as_slice().iter().any(unresolved_pick),
        Picks::Rule {
            resolved: Some(members),
            ..
        } => members.as_slice().iter().any(unresolved_pick),
        Picks::Rule { resolved: None, .. } => true,
    };
    let mut unresolved_by_sketch: BTreeMap<&str, (Option<usize>, String)> = BTreeMap::new();
    for entity in &design.sketch_entities {
        record_unresolved_derivation(
            entity.sketch.as_str(),
            entity.id.as_str(),
            &entity.definition,
            &is_unresolved,
            &mut unresolved_by_sketch,
        );
    }
    for entity in &design.spatial_sketch_entities {
        record_unresolved_derivation(
            entity.sketch.as_str(),
            entity.id.as_str(),
            &entity.definition,
            &is_unresolved,
            &mut unresolved_by_sketch,
        );
    }
    losses.retain(|loss| loss.code != code);
    for (sketch, (count, first)) in unresolved_by_sketch {
        let note = match count {
            Some(count) => derivation_source_native_note(sketch, count, &first),
            None => F3dLossCode::DesignSketchDerivationSourceNative.note(format!(
                "more than {} derived entities of sketch {sketch}, first {first}, state the selection record of their derivation as a native source; the picked model entities are not resolved",
                usize::MAX
            )),
        };
        losses.push(note);
    }
}

fn relation(
    constraint: &sketches::SketchConstraint,
    (name, stated): (&str, &StatedRelation<'_, Planar>),
    owner: &FeatureId,
    scope: &Scope<'_>,
    points: &mut Points<'_>,
    at: &Anchor,
    out: &mut Sketches,
) -> (Statement<Planar>, bool) {
    let kind = &constraint.definition;
    let bind = |parameter: &ParameterId, of: ValueKind, value: f64| {
        let ValueKind::Quantity(quantity) = of else {
            return Some(false);
        };
        scope
            .parameters
            .iter()
            .any(|candidate| {
                &candidate.id == parameter
                    && cadmpeg_ir::design::parameter::dimension_binding(
                        candidate.kind.as_ref(),
                        quantity,
                        false,
                    ) == cadmpeg_ir::design::parameter::DimensionBinding::Parameter
            })
            .then_some(())?;
        let stored = scope.records.stored_value(parameter, quantity)?.get();
        if scalar_close(stored, value) {
            Some(false)
        } else {
            scalar_close(stored, -value).then_some(true)
        }
    };
    if let Some((pattern, unbound)) = relations::pattern(kind, points, &bind) {
        return (Statement::Relations(pattern, Vec::new()), unbound);
    }
    let parameter = relations::parameter(kind);
    let quantity = parameter.and_then(|parameter| match kind {
        sketches::SketchConstraintDefinition::Native { .. } => scope.native_quantity(parameter),
        _ => Some(stated.quantity().unwrap_or(Quantity::LENGTH)),
    });
    let reference = constraint.driving == Some(false);
    let (bound, value) = match (parameter, quantity) {
        (Some(parameter), Some(quantity)) => {
            dimension(parameter, quantity, reference, owner, scope, out)
        }
        _ => (parameter.is_none(), None),
    };
    let statement = stated
        .typed(points, value.as_ref(), reference)
        .or_else(|| relations::compound(kind, value.as_ref(), points))
        .or_else(|| points.origin_midpoint(stated, &constraint.sketch, &mut out.entities))
        .unwrap_or_else(|| {
            let stored = relations::stored(kind, points, at);
            let values = value.into_iter().collect();
            let kind = relations::qualified(name);
            Statement::Relations(stated.native(kind, stored, points, values), Vec::new())
        });
    (statement, !bound)
}

fn dimension(
    parameter: &ParameterId,
    quantity: Quantity,
    reference: bool,
    owner: &FeatureId,
    scope: &Scope<'_>,
    out: &mut Sketches,
) -> (bool, Option<ScalarDimension>) {
    let held = scope
        .parameters
        .iter()
        .find(|candidate| &candidate.id == parameter)
        .map(|candidate| candidate.kind.as_ref())
        .or_else(|| {
            out.parameters
                .iter()
                .find(|minted| &minted.id == parameter)
                .map(|minted| minted.kind.as_ref())
        })
        .flatten();
    let bound = match cadmpeg_ir::design::parameter::dimension_binding(held, quantity, reference) {
        cadmpeg_ir::design::parameter::DimensionBinding::Parameter => true,
        cadmpeg_ir::design::parameter::DimensionBinding::Mint => {
            mint(parameter, quantity, owner, scope, out)
        }
        cadmpeg_ir::design::parameter::DimensionBinding::Unbound => false,
    };
    let value = if bound {
        ScalarDimension::bound(parameter.clone(), quantity)
    } else if reference {
        None
    } else {
        let stored = scope.records.stored_value(parameter, quantity);
        stored.and_then(|stored| ScalarDimension::literal(stored, quantity))
    };
    let valueless = reference
        && out
            .parameters
            .iter()
            .any(|minted| &minted.id == parameter && minted.value.is_none());
    (bound && !valueless, value)
}

fn mint(
    parameter: &ParameterId,
    quantity: Quantity,
    owner: &FeatureId,
    scope: &Scope<'_>,
    out: &mut Sketches,
) -> bool {
    if scope
        .parameters
        .iter()
        .any(|candidate| &candidate.id == parameter)
    {
        return false;
    }
    let stored = scope.records.parameters.get(parameter);
    let name = stored
        .and_then(|stored| NonBlankString::new(stored.name.clone()))
        .filter(|name| {
            scope
                .parameters
                .iter()
                .copied()
                .chain(&out.parameters)
                .all(|known| known.name.as_ref() != Some(name))
        });
    let value = scope.records.stored_value(parameter, quantity);
    out.parameters.push(DesignParameter {
        name,
        native_ref: stored
            .map(|stored| stored.record.clone())
            .and_then(native_record_id),
        ..DesignParameter::driven(
            parameter.clone(),
            scope.definition.clone(),
            owner.clone(),
            quantity,
            value,
        )
    });
    true
}

#[cfg(test)]
mod tests;
