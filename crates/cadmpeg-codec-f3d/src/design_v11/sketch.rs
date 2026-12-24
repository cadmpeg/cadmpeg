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
//! `Frame(Origin)` and no entity (§6.1). A native relation states each
//! operand its record holds. A dimension that binds no parameter of its scope states the value
//! that its parameter record stores, and a reference dimension binds a
//! `Driven` parameter minted for it. Text states its frame, path, or anchor.
//! An unrepresentable entity states its native kind; a loss names each.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, FrameValue, InputReference,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::{
    Derivation, DerivationMode, EntityDefinition, EntityForm, Operand, Planar, PlanarCurve, Sketch,
    SketchConstraint, SketchEntity, SketchPlane, SketchRelation, SketchSolve, Spatial,
    SpatialSketch,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{
    DesignParameter, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::ids::{Identity, IdentityKeyTail, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use self::points::Points;
use self::relations::{Measure, Value};
use super::timeline;
use crate::design::constraints::scalar_close;
use crate::design::features::Feature as Stored;
use crate::design::parameters::Parameter;
use crate::design::sketches;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;
use crate::records::sketch_geometry::{SketchDerivation, SketchPointClosure};
use crate::records::sketch_placement::DesignSketchPlacement;

mod points;
mod relations;
mod spatial;
mod text;

/// The restated sketches of a design.
#[derive(Default)]
pub(super) struct Sketches {
    pub(super) records: Vec<Sketch>,
    pub(super) entities: Vec<SketchEntity<Planar>>,
    pub(super) constraints: Vec<SketchConstraint<Planar>>,
    pub(super) spatial: Vec<SpatialSketch>,
    pub(super) spatial_entities: Vec<SketchEntity<Spatial>>,
    pub(super) spatial_constraints: Vec<SketchConstraint<Spatial>>,
    /// The `Driven` parameters minted for reference dimensions.
    pub(super) parameters: Vec<DesignParameter>,
}

impl Sketches {
    /// Take the sketches of another design scope.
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

/// The members of a document that no item of a listing timeline lists, keyed
/// by the document prefix of each: the owners of the planar and spatial
/// sketches that no feature of `features` owns, and, in a document that is
/// not `listing`, one of the prefixes of the documents whose streams list an
/// item, its construction planes, axes, and points. A sketch's owner is the
/// feature of `stored` that places the sketch, else a feature minted for it,
/// and holds the sketch as its operation.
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

/// The document prefix of the member that the record `native` was read from.
fn prefix(native: Option<&str>) -> String {
    native
        .and_then(crate::ids::native_stream)
        .map_or("", crate::ids::document_prefix)
        .to_owned()
}

/// Whether `stored` is a construction plane, axis, point, or joint origin.
pub(super) fn construction(stored: &Stored<'_>) -> bool {
    super::operation::family(&stored.scope.kind())
        == super::operation::Family::Typed(OperationFamily::Datum)
}

/// The timeline item whose result owner lists each sketch, by planar and
/// spatial sketch id.
pub(super) type Listed<'a> = HashMap<String, (&'a str, u64)>;

/// The item of `scopes` whose result owner lists the sketch of each of
/// `placements`.
pub(super) fn listed<'a>(
    scopes: &'a [DesignParameterScope],
    placements: &[DesignSketchPlacement],
) -> Listed<'a> {
    let containers = scopes
        .iter()
        .filter_map(|scope| Some((crate::ids::native_stream(&scope.id)?, scope)))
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
        let item = crate::ids::native_stream(&placement.id)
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

/// The feature of `features` that holds the sketch of each of `placements`, by
/// the stream and the entity suffix of the sketch: the feature of `stored` that
/// places the sketch, or the owner of an unlisted sketch.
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
            let stream = crate::ids::native_stream(&placement.id)?;
            Some(((stream, placement.entity_id.suffix()), *holder))
        })
        .collect()
}

/// Place unlisted owners in the history order of the first ordered container,
/// or in a root group where the document has no timeline (§5.2).
///
/// An owner whose scope tail stores a state in the history of a listed item
/// takes the place before the first such item whose state follows it, or after
/// the last such item where none follows. Another owner takes the place before
/// the item whose result owner lists its sketch: the sketch is a result that
/// the item stores. An owner with neither takes the first place, and a loss
/// names it.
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
    if let Some(Container::Ordered { members, .. }) = into
        .containers
        .iter_mut()
        .find(|container| matches!(container, Container::Ordered { .. }))
    {
        let mut before = BTreeMap::<usize, Vec<Member>>::new();
        for owner in &owners {
            let index = place(owner, stored, tails, members, items)
                .or_else(|| before_item(owner, listed, members, items))
                .unwrap_or_else(|| {
                    losses.push(F3dLossCode::HistorySketchOwnerAssumed.note(format!(
                        "the scope tail of sketch owner {} stores no state of a timeline item, no result owner of one timeline item lists its sketch, and the owner takes the first place of the history order",
                        owner.id.as_str()
                    )));
                    0
                });
            before
                .entry(index)
                .or_default()
                .push(Member::Feature(owner.id.clone()));
        }
        let mut ordered = Vec::with_capacity(members.len() + owners.len());
        for (index, member) in std::mem::take(members).into_iter().enumerate() {
            ordered.extend(before.remove(&index).unwrap_or_default());
            ordered.push(member);
        }
        ordered.extend(before.into_values().flatten());
        *members = ordered;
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

/// The index of `members` that `owner` precedes, from the state that its
/// scope tail stores in the history of a listed item: `None` where the tail
/// names no state of a listed item.
fn place(
    owner: &Feature,
    stored: &[Stored<'_>],
    tails: &super::states::Tails<'_>,
    members: &[Member],
    items: &BTreeMap<FeatureId, (String, u64)>,
) -> Option<usize> {
    let scope = stored.iter().find(|stored| stored.id == owner.id)?.scope;
    let key = (
        crate::ids::native_stream(&scope.id)?,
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
        after = Some(index + 1);
    }
    after
}

/// The index of the item of `members` whose result owner lists the sketch of
/// `owner`.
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

/// The container of the sketches outside the timelines of the document at
/// `prefix`.
fn group_id(prefix: &str) -> ContainerId {
    let (namespace, _) = crate::ids::derived(
        &format!("f3d:{prefix}"),
        cadmpeg_ir::identity_namespace!("f3d", "design", "container"),
    );
    ContainerId::from(cadmpeg_ir::ids::Identity::compose(
        &namespace,
        cadmpeg_ir::identity_key!("sketches"),
    ))
}

/// The id of the feature minted to own the sketch `sketch`, its operation, in
/// the scope of the archive member that the sketch was read from.
fn minted(sketch: &str, operation: &FeatureOperation) -> FeatureId {
    let namespace = match operation {
        FeatureOperation::SpatialSketch(_) => {
            cadmpeg_ir::identity_namespace!("f3d", "design", "spatial-sketch-owner")
        }
        _ => cadmpeg_ir::identity_namespace!("f3d", "design", "sketch-owner"),
    };
    let (namespace, alone) = crate::ids::derived(sketch, namespace);
    FeatureId::compose(
        &namespace,
        cadmpeg_ir::ids::IdentityKey::from(alone.len())
            .then(cadmpeg_ir::identity_key!(":"))
            .with_tail(&IdentityKeyTail::percent_encode(&alone)),
    )
}

/// The planar and the spatial sketch that each Sketch feature places, one of
/// which the design states.
pub(super) type Placed<'a> = HashMap<&'a FeatureId, &'a (SketchId, SpatialSketchId)>;

/// A sketch and its records, in the order of their ids.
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

/// The sketches of a document and the parameters that its records state.
pub(super) struct Records<'a> {
    planar: HashMap<&'a SketchId, PlanarRecords<'a>>,
    spatial: HashMap<&'a SpatialSketchId, SpatialRecords<'a>>,
    parameters: HashMap<&'a ParameterId, &'a Parameter>,
}

impl<'a> Records<'a> {
    pub(super) fn new(sketches: &'a sketches::Sketches, parameters: &'a [Parameter]) -> Self {
        let mut planar = sketches
            .planar
            .iter()
            .map(|sketch| (&sketch.id, Held::new(sketch)))
            .collect::<HashMap<_, PlanarRecords<'_>>>();
        for entity in &sketches.entities {
            if let Some(held) = planar.get_mut(&entity.sketch) {
                held.entities.push(entity);
            }
        }
        for constraint in &sketches.constraints {
            if let Some(held) = planar.get_mut(&constraint.sketch) {
                held.constraints.push(constraint);
            }
        }
        let mut spatial = sketches
            .spatial
            .iter()
            .map(|sketch| (&sketch.id, Held::new(sketch)))
            .collect::<HashMap<_, SpatialRecords<'_>>>();
        for entity in &sketches.spatial_entities {
            if let Some(held) = spatial.get_mut(&entity.sketch) {
                held.entities.push(entity);
            }
        }
        for constraint in &sketches.spatial_constraints {
            if let Some(held) = spatial.get_mut(&constraint.sketch) {
                held.constraints.push(constraint);
            }
        }
        Self {
            planar,
            spatial,
            parameters: parameters
                .iter()
                .map(|parameter| (&parameter.id, parameter))
                .collect(),
        }
    }

    /// The quantity of the value that the record of `parameter` stores.
    fn stored_quantity(&self, parameter: &ParameterId) -> Option<Quantity> {
        Some(self.parameters.get(parameter)?.quantity()?.0)
    }

    /// The value that the record of `parameter` stores, where it is one of
    /// `quantity`.
    fn stored_value(&self, parameter: &ParameterId, quantity: Quantity) -> Option<FiniteReal> {
        let (of, value) = self.parameters.get(parameter)?.quantity()?;
        (of == quantity).then_some(value)
    }
}

/// What a sketch's relations read of its scope.
pub(super) struct Scope<'a> {
    pub(super) placed: &'a Placed<'a>,
    pub(super) ctx: &'a DecodeContext<'a>,
    pub(super) records: &'a Records<'a>,
    /// The point records each curve record names.
    pub(super) incidence: &'a Incidence,
    /// The document's linear tolerance, in millimetres.
    pub(super) linear: f64,
    /// The definition whose design holds the scope.
    pub(super) definition: &'a ProductDefinitionId,
    /// The features that are members of an unordered container.
    pub(super) unordered: &'a BTreeSet<FeatureId>,
    /// The design parameters of the scope.
    pub(super) parameters: &'a [&'a DesignParameter],
}

/// The curve records that each point record names as curves it stands on,
/// read from the reverse incidence each point record stores, and the point
/// records that store a sketch origin.
#[derive(Default)]
pub(super) struct Incidence {
    curves: HashMap<String, Vec<String>>,
    origins: HashSet<String>,
    flags: HashMap<String, NonBlankString>,
    construction: HashMap<String, bool>,
    derived: HashMap<String, Derived>,
}

/// The derivation record that made a point or curve record (§6.1).
struct Derived {
    mode: DerivationMode,
    /// The selection record of the picked model entities, or its resolved member record.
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
    /// Record the derivation that made each result of `derivations`, among
    /// the point and curve records `records` (identity and record index).
    pub(super) fn derive<'r>(
        &mut self,
        derivations: &[SketchDerivation],
        records: impl IntoIterator<Item = (&'r str, u32)>,
        losses: &mut Vec<LossNote>,
    ) {
        let records = records
            .into_iter()
            .filter_map(|(id, index)| Some(((crate::ids::native_stream(id)?, index), id)))
            .collect::<HashMap<_, _>>();
        let mut unnamed = Vec::new();
        for derivation in derivations {
            let Some(stream) = crate::ids::native_stream(&derivation.id) else {
                continue;
            };
            let mode = derivation_mode(derivation);
            let results = derivation.results.iter().flatten().copied();
            let shared = results.clone().count() > 1;
            for (piece, result) in results.enumerate() {
                let Some(id) = records.get(&(stream, result)) else {
                    unnamed.push((derivation.record_index, result));
                    continue;
                };
                self.derived
                    .entry((*id).to_owned())
                    .or_insert_with(|| Derived {
                        mode: mode.clone(),
                        source: derivation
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
                            .unwrap_or(derivation.source_reference),
                        piece: shared.then(|| u32::try_from(piece).ok()).flatten(),
                    });
            }
        }
        if let Some((record, result)) = unnamed.first() {
            losses.push(F3dLossCode::SketchDerivationUndecoded.note(format!(
                "{} result(s) of sketch derivation records, first record {record} result {result}, name no decoded sketch point or curve record; those results stay free entities.",
                unnamed.len()
            )));
        }
    }

    /// The derivation of the entity whose record is `native_ref`, with its
    /// source selected at `at`.
    fn derivation(&self, native_ref: Option<&str>, at: &Anchor) -> Option<Derivation> {
        let derived = self.derived.get(native_ref?)?;
        let mut source = super::read::record(derived.source);
        source.at = at.clone();
        Some(Derivation {
            mode: derived.mode.clone(),
            source,
            piece: derived.piece,
            link: None,
        })
    }

    fn construction(&self, native_ref: Option<&str>) -> Option<bool> {
        self.construction.get(native_ref?).copied()
    }

    /// The incidence of the point records `points` (identity, the record
    /// indexes of its incident curves, and whether it stores the sketch
    /// origin) over the curve records `curves` (identity and record index).
    pub(super) fn new<'r>(
        curves: impl IntoIterator<Item = (&'r str, u32)>,
        points: impl IntoIterator<Item = (&'r str, &'r [u32], bool)>,
    ) -> Self {
        let curve_ids = curves
            .into_iter()
            .filter_map(|(id, index)| Some(((crate::ids::native_stream(id)?, index), id)))
            .collect::<HashMap<_, _>>();
        let mut out = Self::default();
        for (point, incident, origin) in points {
            if origin {
                out.origins.insert(point.to_owned());
            }
            let Some(stream) = crate::ids::native_stream(point) else {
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
        curves: &[crate::records::sketch_geometry::SketchCurveIdentity],
        points: &[crate::records::sketch_geometry::SketchPoint],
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
                // The version-11 curve point carries no override in the default free state.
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

    /// The standing of `point` as a point of `curve`: first where the
    /// point's record names the curve's record, second where it names no
    /// curve record, and none where it names other curve records only.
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

/// Restate the sketch of each feature of `features` that owns one: a feature
/// whose operation is a sketch, or an unresolved Sketch feature that places a
/// planar or a spatial sketch.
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

/// State `held` as the sketch of the feature `owner`, its plane an unread
/// input and a selection of its records anchored at `anchor`.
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
    let mut layouts = text::Layouts::new(held);
    let mut points = Points::new(
        scope.ctx,
        &held.entities,
        scope.incidence,
        scope.linear,
        losses,
    )?;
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
            id: entity.id().clone(),
            sketch: record.id.clone(),
            definition,
            roles: points.roles(entity.id()),
            construction: if entity.construction {
                Some(true)
            } else {
                scope.incidence.construction(entity.native_ref.as_deref())
            },
            centerline: None,
            native: None,
            native_options,
            source_settings: NativeOptions::new(),
            native_ref: entity.native_ref.clone().and_then(native_record_id),
        });
    }
    derived.charge(&record.id.to_string(), losses);
    for constraint in &held.constraints {
        points.locate(scope.ctx, &relations::operands(&constraint.definition).1)?;
    }
    out.entities.extend(points.minted(&record.id));
    let reserved: HashSet<_> = held.constraints.iter().map(|c| &c.id).collect();
    for constraint in &held.constraints {
        if layouts.consumed(&constraint.id) {
            continue;
        }
        if let Some(pairs) = relations::coincidences(&constraint.definition, &points) {
            if pairs.is_empty() {
                losses.push(F3dLossCode::DesignSketchRelationSinglePoint.note(format!(
                    "sketch relation {} names one point for all operands; the point states the coincidence",
                    constraint.id
                )));
                continue;
            }
            let ids = (1..pairs.len())
                .map(|index| {
                    SketchConstraintId::from(Identity::from(constraint.id.clone()).with_key_tail(
                        &IdentityKeyTail::percent_encode(&format!("/coincident/{index}")),
                    ))
                })
                .collect::<Vec<_>>();
            if !ids.iter().any(|id| reserved.contains(id)) {
                let ids = std::iter::once(constraint.id.clone()).chain(ids);
                out.constraints
                    .extend(ids.zip(pairs).map(|(id, relation)| SketchConstraint {
                        id,
                        sketch: record.id.clone(),
                        relation,
                        name: None,
                        active: None,
                        native_options: NativeOptions::new(),
                        source_settings: NativeOptions::new(),
                        native_ref: constraint.native_ref.clone().and_then(native_record_id),
                    }));
                continue;
            }
        }
        let (relation, unbound) = relation(constraint, owner, scope, &points, &anchor, out);
        if let SketchRelation::Coincident {
            a: Operand::Entity(a),
            b: Operand::Entity(b),
        } = &relation
        {
            if a == b {
                losses.push(F3dLossCode::DesignSketchRelationSinglePoint.note(format!(
                    "sketch relation {} names the point entity {a} for both operands; the point states the coincidence, and the design holds no relation record for it",
                    constraint.id
                )));
                continue;
            }
        }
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
        if points.unplaced(&relations::operands(&constraint.definition).1) {
            losses.push(F3dLossCode::DesignSketchLocusUnplaced.note(format!(
                "sketch relation {} names an end of a closed or unbounded curve, the center of a curve that has none, or a point whose minted id another entity holds; it states the curve",
                constraint.id
            )));
        }
        let companion = relations::offset_companion(&constraint.definition, &relation)
            .map(|relation| ("/opposite-offset", relation))
            .or_else(|| {
                matches!(relation, SketchRelation::Radial { .. })
                    .then(|| relations::companion(&constraint.definition, &points))
                    .flatten()
                    .map(|relation| ("/equal", relation))
            });
        out.constraints.push(SketchConstraint {
            id: constraint.id.clone(),
            sketch: record.id.clone(),
            relation,
            name: None,
            active: None,
            native_options: relations::native_options(&constraint.definition),
            source_settings: NativeOptions::new(),
            native_ref: constraint.native_ref.clone().and_then(native_record_id),
        });
        if let Some((tail, relation)) = companion {
            out.constraints.push(SketchConstraint {
                id: SketchConstraintId::from(
                    Identity::from(constraint.id.clone())
                        .with_key_tail(&IdentityKeyTail::percent_encode(tail)),
                ),
                sketch: record.id.clone(),
                relation,
                name: None,
                active: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: None,
            });
        }
    }
    out.records.push(Sketch {
        loops: Vec::new(),
        id: record.id.clone(),
        owner: owner.clone(),
        name: record.name.clone(),
        plane: SketchPlane::Placed(Box::new(Construction {
            inputs: vec![ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(Selection {
                    at: anchor,
                    picks: Picks::Unread,
                    native: None,
                })),
                value: None,
                reversed: None,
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
        origin: record.origin,
        solve: SketchSolve {
            state: None,
            status: EvaluationStatus::Current,
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: record.native_ref.clone().and_then(native_record_id),
    });
    Ok(())
}

/// The derived entities of one sketch, for its losses.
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
            losses.push(F3dLossCode::DesignSketchDerivationSourceNative.note(format!(
                "{} derived entities of sketch {sketch}, first {first}, state the selection record of their derivation as a native source; the picked model entities are not resolved",
                self.entities.len()
            )));
        }
        if let Some(first) = self.native.first() {
            losses.push(F3dLossCode::DesignSketchDerivationModeNative.note(format!(
                "{} derived entities of sketch {sketch}, first {first}, have a derivation kind with no typed mode; they state the native kind",
                self.native.len()
            )));
        }
    }
}

/// Update or withdraw `design.sketch-derivation-source-native` notes after
/// `state_picks::resolve` binds derivation sources to stored entering states.
pub(crate) fn restate_derivation_sources(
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
    let mut unresolved_by_sketch: HashMap<&str, (usize, String)> = HashMap::new();
    for entity in &design.sketch_entities {
        if let EntityDefinition::Defined { form, .. } = &entity.definition {
            if let EntityForm::Derived(derivation) = form.as_ref() {
                if is_unresolved(derivation) {
                    unresolved_by_sketch
                        .entry(entity.sketch.as_str())
                        .and_modify(|(count, _)| *count += 1)
                        .or_insert_with(|| (1, entity.id.to_string()));
                }
            }
        }
    }
    for entity in &design.spatial_sketch_entities {
        if let EntityDefinition::Defined { form, .. } = &entity.definition {
            if let EntityForm::Derived(derivation) = form.as_ref() {
                if is_unresolved(derivation) {
                    unresolved_by_sketch
                        .entry(entity.sketch.as_str())
                        .and_modify(|(count, _)| *count += 1)
                        .or_insert_with(|| (1, entity.id.to_string()));
                }
            }
        }
    }
    let mut updated = Vec::with_capacity(losses.len());
    for loss in std::mem::take(losses) {
        if loss.code != code {
            updated.push(loss);
            continue;
        }
        let sketch = loss
            .message
            .split_once("derived entities of sketch ")
            .and_then(|(_, rest)| rest.split_once(", first "))
            .map(|(sketch, _)| sketch);
        let Some(sketch) = sketch else {
            updated.push(loss);
            continue;
        };
        if let Some((count, first)) = unresolved_by_sketch.get(sketch) {
            updated.push(F3dLossCode::DesignSketchDerivationSourceNative.note(format!(
                "{count} derived entities of sketch {sketch}, first {first}, state the selection record of their derivation as a native source; the picked model entities are not resolved"
            )));
        }
    }
    *losses = updated;
}

/// The relation that states `constraint` of the sketch of `owner`, and
/// whether it is a dimension that binds no design parameter of the scope.
/// A native relation that names a parameter measures the quantity of that
/// design parameter, else of the value its parameter record stores. A
/// reference dimension whose parameter is no design parameter of the scope
/// binds a `Driven` parameter minted for it, with the value its parameter
/// record stores; one that cannot states no value. A native relation states
/// an operand that names no entity in a selection anchored at `at`.
fn relation(
    constraint: &sketches::SketchConstraint,
    owner: &FeatureId,
    scope: &Scope<'_>,
    points: &Points<'_>,
    at: &Anchor,
    out: &mut Sketches,
) -> (SketchRelation<Planar>, bool) {
    let kind = &constraint.definition;
    if let Some(relation) = relations::geometric(kind, points) {
        return (relation, false);
    }
    let bind = |parameter: &ParameterId, of: ValueKind, value: f64| {
        scope
            .parameters
            .iter()
            .any(|candidate| &candidate.id == parameter && candidate.kind == Some(of.clone()))
            .then_some(())?;
        let ValueKind::Quantity(quantity) = of else {
            return Some(false);
        };
        let stored = scope.records.stored_value(parameter, quantity)?.get();
        if scalar_close(stored, value) {
            Some(false)
        } else {
            scalar_close(stored, -value).then_some(true)
        }
    };
    if let Some(pattern) = relations::pattern(kind, points, &bind) {
        return pattern;
    }
    let measure = relations::measure(kind, |parameter| {
        scope
            .parameters
            .iter()
            .find(|candidate| &candidate.id == parameter)
            .and_then(|candidate| match candidate.kind {
                Some(ValueKind::Quantity(quantity)) => Some(quantity),
                _ => None,
            })
            .or_else(|| scope.records.stored_quantity(parameter))
    });
    let (parameter, quantity) = match measure {
        Measure::Nothing => return (relations::native(kind, Vec::new(), points, at), false),
        Measure::Unread => return (relations::native(kind, Vec::new(), points, at), true),
        Measure::Parameter(parameter, quantity) => (parameter, quantity),
    };
    let reference = constraint.driving == Some(false);
    let bound = scope.parameters.iter().any(|candidate| {
        &candidate.id == parameter && candidate.kind == Some(ValueKind::Quantity(quantity))
    }) || out.parameters.iter().any(|minted| &minted.id == parameter)
        || (reference && mint(parameter, quantity, owner, scope, out));
    let value = if bound {
        Some(Value::Parameter(parameter.clone()))
    } else if reference {
        None
    } else {
        scope
            .records
            .stored_value(parameter, quantity)
            .map(Value::Stored)
    };
    let relation = value
        .as_ref()
        .and_then(|value| relations::dimension(kind, value, points))
        .unwrap_or_else(|| {
            let value = value.and_then(|value| value.scalar(quantity));
            relations::native(kind, value.into_iter().collect(), points, at)
        });
    (relation, !bound)
}

/// Mint the `Driven` parameter `parameter` of `quantity` for a reference
/// dimension of the sketch of `owner`, where no design parameter of the
/// scope has its id. It has the name of its parameter record where no
/// parameter of the scope has that name, and the value the record stores
/// where it is one of `quantity`.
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
    out.parameters.push(DesignParameter {
        id: parameter.clone(),
        scope: scope.definition.clone(),
        owner: Some(ParameterOwner::Feature(owner.clone())),
        position: None,
        name,
        kind: Some(ValueKind::Quantity(quantity)),
        unit: None,
        definition: ParameterDefinition::Driven,
        value: scope
            .records
            .stored_value(parameter, quantity)
            .map(ParameterValue::Number),
        display: None,
        tolerance: None,
        decimals: None,
        comment: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
        native_ref: stored
            .map(|stored| stored.record.clone())
            .and_then(native_record_id),
    });
    true
}

#[cfg(test)]
mod tests;
