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
use super::timeline;
use crate::design::constraints::scalar_close;
use crate::design::features::Feature as Stored;
use crate::design::parameters::Parameter;
use crate::design::sketches;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchDerivation, SketchPointClosure};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;

mod points;
mod relations;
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
    if let Some(Container::Ordered {
        members, folders, ..
    }) = into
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
        for (index, inserted) in before.iter().rev() {
            for folder in folders.iter_mut() {
                for _ in inserted {
                    folder.insert_member(*index);
                }
            }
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
        after = Some(index + 1);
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
    FeatureId::compose(
        &namespace,
        cadmpeg_ir::ids::IdentityKey::from(alone.len())
            .then(cadmpeg_ir::identity_key!(":"))
            .with_tail(&IdentityKeyTail::percent_encode(&alone)),
    )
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

    fn stored_quantity(&self, parameter: &ParameterId) -> Option<Quantity> {
        Some(self.parameters.get(parameter)?.quantity()?.0)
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
        for derivation in derivations {
            let Some(stream) = cadmpeg_f3d_native::ids::native_stream(&derivation.id) else {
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

enum SketchTask<'a> {
    Spatial {
        feature_idx: usize,
        owner: FeatureId,
        id: SpatialSketchId,
        held: &'a SpatialRecords<'a>,
        anchor: Anchor,
    },
    Planar {
        feature_idx: usize,
        owner: FeatureId,
        id: SketchId,
        held: &'a PlanarRecords<'a>,
        anchor: Anchor,
    },
}

fn run_sketch_task(
    task: &SketchTask<'_>,
    scope: &Scope<'_>,
) -> Result<(Sketches, Vec<LossNote>), ResourceLimit> {
    let mut local_out = Sketches::default();
    let mut local_losses = Vec::new();
    match task {
        SketchTask::Spatial {
            owner,
            held,
            anchor,
            ..
        } => {
            spatial::restate(
                owner,
                held,
                scope,
                anchor,
                &mut local_out,
                &mut local_losses,
            );
        }
        SketchTask::Planar {
            owner,
            held,
            anchor,
            ..
        } => {
            restate(
                owner,
                held,
                scope,
                anchor.clone(),
                &mut local_out,
                &mut local_losses,
            )?;
        }
    }
    Ok((local_out, local_losses))
}

fn apply_sketch_task(
    features: &mut [Feature],
    task: &SketchTask<'_>,
    local_out: Sketches,
    local_losses: Vec<LossNote>,
    out: &mut Sketches,
    losses: &mut Vec<LossNote>,
) {
    out.append(local_out);
    losses.extend(local_losses);
    match task {
        SketchTask::Spatial {
            feature_idx, id, ..
        } => {
            features[*feature_idx].definition.operation =
                FeatureOperation::SpatialSketch(id.clone());
        }
        SketchTask::Planar {
            feature_idx, id, ..
        } => {
            features[*feature_idx].definition.operation = FeatureOperation::Sketch(id.clone());
        }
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
    let mut tasks = Vec::new();
    for (feature_idx, feature) in features.iter().enumerate() {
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
            let id = held.sketch.id.clone();
            spatial.insert(id.clone());
            tasks.push(SketchTask::Spatial {
                feature_idx,
                owner: feature.id.clone(),
                id,
                held,
                anchor,
            });
            continue;
        }
        let Some(held) = planar
            .filter(|id| !restated.contains(*id))
            .and_then(|id| scope.records.planar.get(id))
        else {
            continue;
        };
        let id = held.sketch.id.clone();
        restated.insert(id.clone());
        tasks.push(SketchTask::Planar {
            feature_idx,
            owner: feature.id.clone(),
            id,
            held,
            anchor,
        });
    }
    let workers = cadmpeg_core::parallelism();
    if workers > 1 && tasks.len() >= 64 {
        let chunk_size = tasks.len().div_ceil(workers).max(16);
        let chunks: Vec<&[SketchTask<'_>]> = tasks.chunks(chunk_size).collect();
        let Scope {
            placed,
            ctx,
            records,
            incidence,
            linear,
            definition,
            unordered,
            parameters,
        } = *scope;
        let forks = ctx.fork_each(workers, &chunks, |local, chunk| {
            let local_scope = Scope {
                placed,
                ctx: local,
                records,
                incidence,
                linear,
                definition,
                unordered,
                parameters,
            };
            let mut batch = Vec::with_capacity(chunk.len());
            for (offset, task) in chunk.iter().enumerate() {
                let (local_out, local_losses) = run_sketch_task(task, &local_scope).ok()?;
                batch.push((offset, local_out, local_losses));
            }
            Some(batch)
        });
        let mut committed_chunks = 0;
        for (chunk, fork) in chunks.iter().zip(forks) {
            if !scope.ctx.commit_fork(&fork) {
                break;
            }
            for (offset, local_out, local_losses) in fork.value {
                apply_sketch_task(
                    features,
                    &chunk[offset],
                    local_out,
                    local_losses,
                    out,
                    losses,
                );
            }
            committed_chunks += 1;
        }
        for chunk in &chunks[committed_chunks..] {
            for task in *chunk {
                let (local_out, local_losses) = run_sketch_task(task, scope)?;
                apply_sketch_task(features, task, local_out, local_losses, out, losses);
            }
        }
        return Ok(());
    }
    for task in &tasks {
        let (local_out, local_losses) = run_sketch_task(task, scope)?;
        apply_sketch_task(features, task, local_out, local_losses, out, losses);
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
    let stated = held
        .constraints
        .iter()
        .map(|constraint| relations::stated(&constraint.definition))
        .collect::<Vec<_>>();
    for (_, stated) in &stated {
        points.locate(scope.ctx, &stated.places())?;
    }
    out.entities.extend(points.minted(&record.id));
    for (constraint, (name, stated)) in held.constraints.iter().zip(&stated) {
        if layouts.consumed(&constraint.id) {
            continue;
        }
        let (statement, unbound) = relation(
            constraint,
            (name, stated),
            owner,
            scope,
            &mut points,
            &anchor,
            out,
        );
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
    if let Some((pattern, unbound)) = relations::pattern(kind, points, &bind) {
        return (Statement::Relations(pattern, Vec::new()), unbound);
    }
    let parameter = relations::parameter(kind);
    let quantity = parameter.and_then(|parameter| match kind {
        sketches::SketchConstraintDefinition::Native { .. } => scope
            .parameters
            .iter()
            .find(|candidate| &candidate.id == parameter)
            .and_then(|candidate| match candidate.kind {
                Some(ValueKind::Quantity(quantity)) => Some(quantity),
                _ => None,
            })
            .or_else(|| scope.records.stored_quantity(parameter)),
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
    let bound = scope.parameters.iter().any(|candidate| {
        &candidate.id == parameter && candidate.kind == Some(ValueKind::Quantity(quantity))
    }) || out.parameters.iter().any(|minted| &minted.id == parameter)
        || (reference && mint(parameter, quantity, owner, scope, out));
    let value = if bound {
        ScalarDimension::bound(parameter.clone(), quantity)
    } else if reference {
        None
    } else {
        let stored = scope.records.stored_value(parameter, quantity);
        stored.and_then(|stored| ScalarDimension::literal(stored, quantity))
    };
    (bound, value)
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

#[cfg(test)]
mod parallel_project_tests {
    use super::*;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
    use cadmpeg_ir::design::feature::FeatureDefinition;

    #[test]
    fn parallel_project_matches_serial_and_deduplicates_sketches() {
        let count = 64_usize;
        let planar_records: Vec<sketches::Sketch> = (0..count)
            .map(|idx| sketches::Sketch {
                id: SketchId::mint(format!("f3d:model:sketch#{idx}")).unwrap(),
                name: Some(format!("Sketch{idx}")),
                visible: None,
                frame: crate::design::test_support::sketch_frame(),
                origin: None,
                profiles: Vec::new(),
                native_ref: None,
            })
            .collect();
        let stored_sketches = sketches::Sketches {
            planar: planar_records,
            ..Default::default()
        };
        let records = Records::new(&stored_sketches, &[]);
        let placed = Placed::new();
        let incidence = Incidence::default();
        let def_id = ProductDefinitionId::mint("f3d:model:component#root").unwrap();
        let unordered = BTreeSet::new();
        let make_features = || -> Vec<Feature> {
            let feature = |id: String, sketch: String| Feature {
                id: FeatureId::mint(id).unwrap(),
                name: None,
                suppressed: None,
                definition: FeatureDefinition {
                    operation: FeatureOperation::Sketch(SketchId::mint(sketch).unwrap()),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            };
            let mut features: Vec<Feature> = (0..count)
                .map(|idx| {
                    feature(
                        format!("f3d:model:feature#sketch:{idx}"),
                        format!("f3d:model:sketch#{idx}"),
                    )
                })
                .collect();
            features.push(feature(
                "f3d:model:feature#sketch:dup".to_owned(),
                "f3d:model:sketch#0".to_owned(),
            ));
            features
        };

        let arena_p = DecodeArena::new();
        let (ctx_p, _) =
            DecodeContext::from_root_bytes(b"p", &arena_p, &DecodePolicy::desktop()).unwrap();
        let scope_p = Scope {
            placed: &placed,
            ctx: &ctx_p,
            records: &records,
            incidence: &incidence,
            linear: 1e-6,
            definition: &def_id,
            unordered: &unordered,
            parameters: &[],
        };
        let mut features_p = make_features();
        let mut out_p = Sketches::default();
        let mut losses_p = Vec::new();
        project(&scope_p, &mut features_p, &mut out_p, &mut losses_p).unwrap();

        let arena_s = DecodeArena::new();
        let (ctx_s, _) =
            DecodeContext::from_root_bytes(b"s", &arena_s, &DecodePolicy::desktop()).unwrap();
        let scope_s = Scope {
            placed: &placed,
            ctx: &ctx_s,
            records: &records,
            incidence: &incidence,
            linear: 1e-6,
            definition: &def_id,
            unordered: &unordered,
            parameters: &[],
        };
        let features_s = make_features();
        let mut out_s = Sketches::default();
        let mut losses_s = Vec::new();
        let mut seen = BTreeSet::new();
        for (idx, feature) in features_s.iter().enumerate() {
            let FeatureOperation::Sketch(id) = &feature.definition.operation else {
                continue;
            };
            if !seen.insert(id.clone()) {
                continue;
            }
            let held = scope_s.records.planar.get(id).unwrap();
            let task = SketchTask::Planar {
                feature_idx: idx,
                owner: feature.id.clone(),
                id: id.clone(),
                held,
                anchor: Anchor::Input,
            };
            let (local_out, local_losses) = run_sketch_task(&task, &scope_s).unwrap();
            out_s.append(local_out);
            losses_s.extend(local_losses);
        }

        assert_eq!(out_p.records.len(), count);
        assert_eq!(out_p.records, out_s.records);
        assert_eq!(out_p.entities, out_s.entities);
        assert_eq!(out_p.constraints, out_s.constraints);
        assert_eq!(losses_p, losses_s);
    }
}
