// SPDX-License-Identifier: Apache-2.0
//! The model cache: the evaluated bodies a design container keeps.
//!
//! `cache/model.json` is the manifest. It keys the cache to the document it
//! was computed for (`document`, the SHA-256 of `document.json`) and to its
//! payload (`payload`, the SHA-256 of `cache/bodies.bin`), and it lists the
//! payload's `slices` as contiguous `[offset, length]` pairs. Its `bodies`
//! table gives each model body's slice. Its `model` records hold the
//! evaluation: each feature's `state`, each state's model bodies as runs of
//! `[first, count]`, and each model body's table entry, key, and name.
//!
//! The final state is the state of the last feature that was not skipped.
//! Its bodies decode into neutral topology; the other states stay in the
//! retained cache. A slice that starts with `SCBREP05` is a native B-rep
//! body; one that starts with `SCMESH01` is a mesh body, written as a body
//! with its triangles as a tessellation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

mod brep;
mod carrier;
mod emit;
mod mesh;
mod repeats;
mod value;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{ArenaClass, DecodeContext, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::{AnnotationBuilder, Annotations};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{
    BaseChain, Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
};
use cadmpeg_ir::design::ids::EvaluationId;
use cadmpeg_ir::design::names::{NameEntry, NameTable, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, Evaluated, Member, Position, RecordRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, FaceId, IdentityKey, ProductDefinitionId, TessellationId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::topology::{Body, BodyKind, Color};
use serde_json::{Map, Value};

use crate::loss::SolidcraftLossCode;
use crate::package::Package;

pub(crate) const MANIFEST_MEMBER: &str = "cache/model.json";
pub(crate) const PAYLOAD_MEMBER: &str = "cache/bodies.bin";
const CACHE_FORMAT: &str = "solidcraft-model-cache/10";
/// The formats whose payload is as the slices state it.
const PLAIN_FORMATS: [&str; 2] = [CACHE_FORMAT, "solidcraft-model-cache/11"];
/// The formats whose payload is packed.
const PACKED_FORMATS: [&str; 2] = ["solidcraft-model-cache/12", "solidcraft-model-cache/13"];
/// The names that a format can have after it. Each one names records of the
/// evaluation that do not change the bodies.
const FORMAT_SUFFIXES: [&str; 4] = ["rib-draft", "rib-draft-2", "rib-new-body", "own-distances"];

/// Whether the payload of a cache of `format` is packed, for a format that
/// this reader knows.
fn packs_payload(format: &str) -> Option<bool> {
    let mut parts = format.split('+');
    let base = parts.next()?;
    let packed = if PACKED_FORMATS.contains(&base) {
        true
    } else if PLAIN_FORMATS.contains(&base) {
        false
    } else {
        return None;
    };
    parts
        .all(|suffix| FORMAT_SUFFIXES.contains(&suffix))
        .then_some(packed)
}

#[derive(Default)]
pub(crate) struct Outcome<'a> {
    pub(crate) bodies: usize,
    pub(crate) losses: Vec<LossNote>,
    /// The losses of the `appearances` section, where the bodies were read.
    pub(crate) looks: Option<Vec<LossNote>>,
    /// The classes of the cache content that no neutral record states.
    pub(crate) unread: BTreeSet<ArenaClass>,
    pub(crate) outputs: BTreeMap<u64, Vec<BodyId>>,
    pub(crate) components: BTreeMap<u64, Vec<BodyId>>,
    /// Per-body `(face_id, raw_name)` pairs for final-state bodies whose
    /// `face_names` length matched their decoded face count.
    pub(crate) final_face_names: BTreeMap<BodyId, Vec<(FaceId, String)>>,
    pub(crate) history: Option<CachedHistory<'a>>,
}

struct EmittedBody {
    table_index: usize,
    refs: Vec<RecordRef>,
}

struct CachedStep<'a> {
    feature_id: u64,
    skipped: bool,
    bodies: Vec<ModelBody<'a>>,
}

pub(crate) struct CachedHistory<'a> {
    total_states: usize,
    final_bodies: BTreeMap<BodyId, EmittedBody>,
    steps: Vec<CachedStep<'a>>,
    tally: emit::Tally,
}

impl CachedHistory<'_> {
    pub(crate) fn flush_without_design(
        self,
        losses: &mut Vec<LossNote>,
        unread: &mut BTreeSet<ArenaClass>,
    ) {
        losses.extend(self.tally.notes());
        unread.insert(ArenaClass::Design);
        let earlier = if self.total_states >= 1 {
            self.total_states.abs_diff(1)
        } else {
            0
        };
        losses.push(SolidcraftLossCode::ModelCacheUndecoded.note(format!(
            "{earlier} of the {} cached model states, those before the final state, are retained \
             without decoding",
            self.total_states
        )));
    }
}

struct ModelBody<'a> {
    table_index: usize,
    key: IdentityKey,
    name: Option<String>,
    slice: View<'a>,
    feature: Option<u64>,
    component: u64,
    face_names: Vec<String>,
}

fn body_id(key: &IdentityKey) -> BodyId {
    BodyId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "cache", "body"),
        key.clone(),
    )
}

fn topology_refs(geometry: &Topology) -> Vec<RecordRef> {
    let mut refs = Vec::new();
    refs.extend(
        geometry
            .bodies
            .iter()
            .map(|r| RecordRef::Body(r.id.clone())),
    );
    refs.extend(
        geometry
            .regions
            .iter()
            .map(|r| RecordRef::Region(r.id.clone())),
    );
    refs.extend(
        geometry
            .shells
            .iter()
            .map(|r| RecordRef::Shell(r.id.clone())),
    );
    refs.extend(geometry.faces.iter().map(|r| RecordRef::Face(r.id.clone())));
    refs.extend(geometry.loops.iter().map(|r| RecordRef::Loop(r.id.clone())));
    refs.extend(
        geometry
            .coedges
            .iter()
            .map(|r| RecordRef::Coedge(r.id.clone())),
    );
    refs.extend(geometry.edges.iter().map(|r| RecordRef::Edge(r.id.clone())));
    refs.extend(
        geometry
            .vertices
            .iter()
            .map(|r| RecordRef::Vertex(r.id.clone())),
    );
    refs.extend(
        geometry
            .points
            .iter()
            .map(|r| RecordRef::Point(r.id.clone())),
    );
    refs.extend(
        geometry
            .surfaces
            .iter()
            .map(|r| RecordRef::Surface(r.id.clone())),
    );
    refs.extend(
        geometry
            .curves
            .iter()
            .map(|r| RecordRef::Curve(r.id.clone())),
    );
    refs.extend(geometry.subds.iter().map(|r| RecordRef::Subd(r.id.clone())));
    refs.extend(
        geometry
            .pcurves
            .iter()
            .map(|r| RecordRef::Pcurve(r.id.clone())),
    );
    refs.extend(
        geometry
            .procedural_surfaces
            .iter()
            .map(|r| RecordRef::ProceduralSurface(r.id.clone())),
    );
    refs.extend(
        geometry
            .procedural_curves
            .iter()
            .map(|r| RecordRef::ProceduralCurve(r.id.clone())),
    );
    refs
}

fn malformed(what: &str) -> CodecError {
    CodecError::malformed(format_args!("model cache: {what}"))
}

pub(super) fn count_in(
    value: Option<&Value>,
    domain: &str,
    what: &str,
) -> Result<usize, CodecError> {
    value
        .and_then(Value::as_u64)
        .and_then(|number| usize::try_from(number).ok())
        .ok_or_else(|| CodecError::malformed(format_args!("{domain}: {what}")))
}

fn count(value: Option<&Value>, what: &str) -> Result<usize, CodecError> {
    count_in(value, "model cache", what)
}

fn list<'v>(value: &'v Value, key: &str) -> Result<&'v Vec<Value>, CodecError> {
    value
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| malformed(key))
}

pub(crate) fn decode<'a>(
    ctx: &DecodeContext<'a>,
    package: &Package<'a>,
    document: View<'_>,
    object: Option<&Map<String, Value>>,
    migrated_looks: &BTreeSet<String>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
) -> Result<Outcome<'a>, CodecError> {
    let mut looks = crate::look::Looks::new(object).with_migrated_looks(migrated_looks);
    let mut outcome = Outcome::default();
    let (selected, total_states, steps) = match ctx.run_part(|| select(ctx, package, document))? {
        Ok(Selection::Bodies {
            bodies,
            states,
            steps,
        }) => {
            if states > 1 && ctx.depth() < DecodeDepth::Design {
                if let Some(earlier) = states.checked_sub(1) {
                    outcome.unread.insert(ArenaClass::Design);
                    outcome
                        .losses
                        .push(SolidcraftLossCode::ModelCacheUndecoded.note(format!(
                            "{earlier} of the {states} cached model states, those before the final \
                             state, are retained without decoding"
                        )));
                }
            }
            (bodies, states, steps)
        }
        Ok(Selection::Stale) => {
            outcome.unread = [ArenaClass::Model, ArenaClass::Design].into();
            outcome
                .losses
                .push(SolidcraftLossCode::ModelCacheStale.note(
                    "the model cache was computed for another document.json; its bodies are \
                 retained without decoding",
                ));
            return Ok(outcome);
        }
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            outcome.unread = [ArenaClass::Model, ArenaClass::Design].into();
            outcome
                .losses
                .push(SolidcraftLossCode::ModelCacheMalformed.note(format!(
                    "the model cache is not one that this reader knows ({error}); it is retained \
                 without decoding"
                )));
            return Ok(outcome);
        }
    };
    let mut tally = emit::Tally::default();
    let mut undecoded = Vec::new();
    let mut mismatched_names = Vec::new();
    let mut final_bodies = BTreeMap::new();
    for body in selected {
        let mut geometry = Topology::default();
        let mut body_builder = AnnotationBuilder::new();
        let mut body_tally = emit::Tally::default();
        if body.slice.window().starts_with(mesh::SIGNATURE) {
            match ctx.run_part(|| mesh_body(ctx, &body, &mut ir.model.tessellations))? {
                Ok(record) => {
                    if let Some(feature) = body.feature {
                        outcome
                            .outputs
                            .entry(feature)
                            .or_default()
                            .push(record.id.clone());
                    }
                    outcome
                        .components
                        .entry(body.component)
                        .or_default()
                        .push(record.id.clone());
                    let mut record = record;
                    looks.body(&mut record, &[], &body.face_names);
                    final_bodies.insert(
                        record.id.clone(),
                        EmittedBody {
                            table_index: body.table_index,
                            refs: vec![RecordRef::Body(record.id.clone())],
                        },
                    );
                    ir.geometry.bodies.push(record);
                    outcome.bodies = outcome
                        .bodies
                        .checked_add(1)
                        .ok_or_else(|| malformed("body count overflow"))?;
                }
                Err(error) => undecoded.push(format!(
                    "{} ({error})",
                    body.name.as_deref().unwrap_or("unnamed")
                )),
            }
            continue;
        }
        let emitted = ctx.run_part(|| {
            body_record(body.slice).and_then(|saved| {
                emit::emit(
                    ctx,
                    &saved.solid,
                    &body.key,
                    body.name.clone(),
                    &mut emit::Sink {
                        geometry: &mut geometry,
                        annotations: &mut body_builder,
                        tally: &mut body_tally,
                    },
                )
            })
        })?;
        match emitted {
            Ok(Some(id)) => {
                if let Some(feature) = body.feature {
                    outcome.outputs.entry(feature).or_default().push(id.clone());
                }
                outcome
                    .components
                    .entry(body.component)
                    .or_default()
                    .push(id.clone());
                let mismatch = name_faces(&mut geometry, &body);
                if mismatch.is_none() && ctx.depth() >= DecodeDepth::Design {
                    let named: Vec<(FaceId, String)> = geometry
                        .faces
                        .iter()
                        .zip(&body.face_names)
                        .filter(|(_, name)| !name.is_empty())
                        .map(|(face, name)| (face.id.clone(), name.clone()))
                        .collect();
                    if !named.is_empty() {
                        outcome.final_face_names.insert(id.clone(), named);
                    }
                }
                if let Some(mismatch) = mismatch {
                    mismatched_names.push(mismatch);
                }
                let faces: Vec<String> = geometry
                    .faces
                    .iter()
                    .map(|face| face.id.to_string())
                    .collect();
                if let Some(record) = geometry.bodies.first_mut() {
                    looks.body(record, &faces, &body.face_names);
                }
                if total_states > 1 && ctx.depth() >= DecodeDepth::Design {
                    final_bodies.insert(
                        id,
                        EmittedBody {
                            table_index: body.table_index,
                            refs: topology_refs(&geometry),
                        },
                    );
                }
                // The identities are scoped by the key of the model body.
                ir.geometry.append(geometry);
                annotations.append(body_builder.build())?;
                tally.merge(body_tally);
                outcome.bodies = outcome
                    .bodies
                    .checked_add(1)
                    .ok_or_else(|| malformed("body count overflow"))?;
            }
            Ok(None) => undecoded.push(format!(
                "{} (no shells)",
                body.name.as_deref().unwrap_or("unnamed")
            )),
            Err(error) => undecoded.push(format!(
                "{} ({error})",
                body.name.as_deref().unwrap_or("unnamed")
            )),
        }
    }
    let mut look_annotations = AnnotationBuilder::new();
    match ctx.run_part(|| looks.finish(ctx, ir, &mut look_annotations))? {
        Ok(look_losses) => {
            outcome.looks = Some(look_losses);
            annotations.append(look_annotations.build())?;
        }
        Err(error) => {
            outcome.unread.insert(ArenaClass::Model);
            outcome.looks = Some(vec![SolidcraftLossCode::DocumentSectionUndecoded.note(
                format!("appearances section did not decode ({error}); it stays retained"),
            )]);
        }
    }
    if !mismatched_names.is_empty() {
        outcome.unread.insert(ArenaClass::Model);
        outcome
            .losses
            .push(SolidcraftLossCode::ModelCacheMalformed.note(format!(
                "{} cached bodies have face-name lists whose length disagrees with their face \
                 count: {}",
                mismatched_names.len(),
                mismatched_names.join(", ")
            )));
    }
    if !undecoded.is_empty() {
        outcome.unread.insert(ArenaClass::Model);
        outcome
            .losses
            .push(SolidcraftLossCode::BodyUndecoded.note(format!(
                "{} cached bodies of the final state did not decode into neutral topology and are \
             retained: {}",
                undecoded.len(),
                undecoded.join(", ")
            )));
    }
    if total_states > 1 && ctx.depth() >= DecodeDepth::Design {
        outcome.history = Some(CachedHistory {
            total_states,
            final_bodies,
            steps,
            tally,
        });
    } else {
        outcome.losses.extend(tally.notes());
    }
    Ok(outcome)
}

/// Inserts parsed `EntityRef::Face` entries for final-state cached bodies
/// into `ir.design.names`, skipping any body not owned by a product definition
/// or any name mentioning a feature absent from `ir.design.features`.
pub(crate) fn name_final_faces(
    ir: &mut CadIr,
    final_face_names: &BTreeMap<BodyId, Vec<(FaceId, String)>>,
    catalog: &crate::history::names::FaceNameCatalog,
) {
    if final_face_names.is_empty() {
        return;
    }
    let owned: BTreeSet<&BodyId> = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| definition.bodies.iter())
        .collect();
    let known_features: BTreeSet<&str> = ir
        .design
        .features
        .iter()
        .map(|feature| feature.id.as_str())
        .collect();
    let mut entries = ir.design.names.entries().clone();
    for (body_id, faces) in final_face_names {
        if !owned.contains(body_id) {
            continue;
        }
        for (face_id, raw_name) in faces {
            let Some(topo) = catalog.parse_face(raw_name) else {
                continue;
            };
            if !topo
                .features()
                .all(|feature| known_features.contains(feature.as_str()))
            {
                continue;
            }
            entries.insert(
                EntityRef::Face(face_id.clone()),
                NameEntry {
                    name: Some(topo),
                    ..NameEntry::new()
                },
            );
        }
    }
    ir.design.names = NameTable::from(entries);
}

pub(crate) fn decode_evaluations(
    ctx: &DecodeContext<'_>,
    history: CachedHistory<'_>,
    face_catalog: &crate::history::names::FaceNameCatalog,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    losses: &mut Vec<LossNote>,
    unread: &mut BTreeSet<ArenaClass>,
) -> Result<(), CodecError> {
    let root = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "design", "product"),
        IdentityKey::encode_segment("0"),
    );
    let current_info = ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == root)
        .and_then(|scope| {
            let at = scope.current.first()?.at.clone();
            let positions: BTreeSet<Position> =
                scope.current.iter().map(|state| state.at.clone()).collect();
            Some((at, positions))
        });
    let Some((at, mut seen_positions)) = current_info else {
        history.flush_without_design(losses, unread);
        return Ok(());
    };
    let known_defs: BTreeSet<ProductDefinitionId> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| definition.id.clone())
        .collect();
    let listed: std::collections::HashMap<_, _> =
        cadmpeg_ir::products::first_listing(&ir.model.product_definitions, |definition| {
            &definition.bodies
        });
    let mut prev_owners: BTreeMap<BodyId, ProductDefinitionId> = listed
        .into_iter()
        .map(|(body, definition)| (body.clone(), definition.id.clone()))
        .collect();
    let mut prev_names: BTreeMap<EntityRef, NameEntry> = ir.design.names.entries().clone();
    let mut prev_bodies: BTreeMap<BodyId, EmittedBody> = history.final_bodies;

    let feature_index: BTreeMap<String, (cadmpeg_ir::design::ids::FeatureId, bool, usize)> = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(ordinal, feature)| {
            (
                feature.id.as_str().to_owned(),
                (feature.id.clone(), feature.is_stateless(), ordinal),
            )
        })
        .collect();
    let feature_lookup = |id: u64| {
        let fid = cadmpeg_ir::design::ids::FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("solidcraft", "design", "feature"),
            IdentityKey::encode_segment(&id.to_string()),
        );
        feature_index.get(fid.as_str()).cloned()
    };

    let mut bases = BaseChain::new(StateBase::Current(at), 0, &ctx.policy().limits);
    let mut evaluations = Vec::new();
    let mut tally = history.tally;
    let mut undecoded_states = 0_usize;
    let mut undecoded_bodies = Vec::new();
    let mut mismatched_names = Vec::new();

    for step in history.steps.iter().rev() {
        let Some((feature_id, stateless, step_ordinal)) = feature_lookup(step.feature_id) else {
            continue;
        };
        if step.skipped || stateless {
            continue;
        }
        let position = Position::After(Member::Feature(feature_id));
        if !seen_positions.insert(position.clone()) {
            continue;
        }
        if bases.room() == 0 {
            undecoded_states = undecoded_states
                .checked_add(1)
                .ok_or_else(|| malformed("undecoded state count overflow"))?;
            continue;
        }
        let mut target_keys = BTreeSet::new();
        let mut duplicate_key = false;
        let mut has_new_mesh = false;
        for body in &step.bodies {
            let id = body_id(&body.key);
            if !target_keys.insert(id.clone()) {
                duplicate_key = true;
                break;
            }
            let unchanged = prev_bodies
                .get(&id)
                .is_some_and(|existing| existing.table_index == body.table_index);
            if !unchanged && body.slice.window().starts_with(mesh::SIGNATURE) {
                has_new_mesh = true;
                break;
            }
        }
        if duplicate_key || has_new_mesh {
            undecoded_states = undecoded_states
                .checked_add(1)
                .ok_or_else(|| malformed("undecoded state count overflow"))?;
            continue;
        }

        let mut delta_records = Topology::default();
        let mut step_annotations = Annotations::default();
        let mut step_tally = emit::Tally::default();
        let mut next_bodies: BTreeMap<BodyId, EmittedBody> = BTreeMap::new();
        let mut replaced_refs: Vec<RecordRef> = Vec::new();
        let mut step_failed = false;

        for body in &step.bodies {
            let id = body_id(&body.key);
            if let Some(existing) = prev_bodies.get(&id) {
                if existing.table_index == body.table_index {
                    next_bodies.insert(
                        id,
                        EmittedBody {
                            table_index: existing.table_index,
                            refs: existing.refs.clone(),
                        },
                    );
                    continue;
                }
            }
            let mut geometry = Topology::default();
            let mut body_builder = AnnotationBuilder::new();
            let mut body_tally = emit::Tally::default();
            let emitted = ctx.run_part(|| {
                body_record(body.slice).and_then(|saved| {
                    emit::emit(
                        ctx,
                        &saved.solid,
                        &body.key,
                        body.name.clone(),
                        &mut emit::Sink {
                            geometry: &mut geometry,
                            annotations: &mut body_builder,
                            tally: &mut body_tally,
                        },
                    )
                })
            })?;
            match emitted {
                Ok(Some(emitted_id)) => {
                    if let Some(mismatch) = name_faces(&mut geometry, body) {
                        mismatched_names.push(mismatch);
                    }
                    let refs = topology_refs(&geometry);
                    if prev_bodies.contains_key(&emitted_id) {
                        replaced_refs.extend(refs.iter().cloned());
                    }
                    next_bodies.insert(
                        emitted_id,
                        EmittedBody {
                            table_index: body.table_index,
                            refs,
                        },
                    );
                    delta_records.append(geometry);
                    step_annotations.append(body_builder.build())?;
                    step_tally.merge(body_tally);
                }
                Ok(None) => {
                    undecoded_bodies.push(format!(
                        "{} (no shells)",
                        body.name.as_deref().unwrap_or("unnamed")
                    ));
                    step_failed = true;
                    break;
                }
                Err(error) => {
                    undecoded_bodies.push(format!(
                        "{} ({error})",
                        body.name.as_deref().unwrap_or("unnamed")
                    ));
                    step_failed = true;
                    break;
                }
            }
        }
        if step_failed {
            undecoded_states = undecoded_states
                .checked_add(1)
                .ok_or_else(|| malformed("undecoded state count overflow"))?;
            continue;
        }

        let mut removed = Vec::new();
        for (old_id, old_body) in &prev_bodies {
            match next_bodies.get(old_id) {
                None => removed.extend(old_body.refs.iter().cloned()),
                Some(new_body) if new_body.table_index != old_body.table_index => {
                    removed.extend(
                        old_body
                            .refs
                            .iter()
                            .filter(|record_ref| !replaced_refs.contains(record_ref))
                            .cloned(),
                    );
                }
                Some(_) => {}
            }
        }

        let mut next_owners: BTreeMap<BodyId, ProductDefinitionId> = BTreeMap::new();
        let mut next_names: BTreeMap<EntityRef, NameEntry> = BTreeMap::new();
        let mut per_feature: BTreeMap<u64, u32> = BTreeMap::new();
        for body in &step.bodies {
            let id = body_id(&body.key);
            if !next_bodies.contains_key(&id) {
                continue;
            }
            let def = ProductDefinitionId::compose(
                &cadmpeg_ir::identity_namespace!("solidcraft", "design", "product"),
                IdentityKey::encode_segment(&body.component.to_string()),
            );
            if known_defs.contains(&def) {
                next_owners.insert(id.clone(), def);
                if let Some(emitted_body) = next_bodies.get(&id) {
                    let face_ids: Vec<&FaceId> = emitted_body
                        .refs
                        .iter()
                        .filter_map(|record_ref| match record_ref {
                            RecordRef::Face(face_id) => Some(face_id),
                            _ => None,
                        })
                        .collect();
                    if body.face_names.len() == face_ids.len() {
                        for (face_id, raw_name) in face_ids.into_iter().zip(&body.face_names) {
                            if raw_name.is_empty() {
                                continue;
                            }
                            let Some(topo) = face_catalog.parse_face(raw_name) else {
                                continue;
                            };
                            if !topo.features().all(|feature| {
                                feature_index
                                    .get(feature.as_str())
                                    .is_some_and(|(_, _, ordinal)| *ordinal <= step_ordinal)
                            }) {
                                continue;
                            }
                            next_names.insert(
                                EntityRef::Face(face_id.clone()),
                                NameEntry {
                                    name: Some(topo),
                                    ..NameEntry::new()
                                },
                            );
                        }
                    }
                }
                if let Some(maker) = body.feature {
                    if let Some((maker_id, maker_stateless, maker_ordinal)) = feature_lookup(maker)
                    {
                        if !maker_stateless && maker_ordinal <= step_ordinal {
                            let index = per_feature.entry(maker).or_insert(0);
                            next_names.insert(
                                EntityRef::Body(id),
                                NameEntry {
                                    name: Some(TopoName::made_body(maker_id, Some(*index))),
                                    ..NameEntry::new()
                                },
                            );
                            *index = index
                                .checked_add(1)
                                .ok_or_else(|| malformed("body index overflow"))?;
                        }
                    }
                }
            }
        }

        ctx.charge_entities(1, "solidcraft cached evaluation")?;
        let eval_id =
            EvaluationId::mint(format!("solidcraft:cache:evaluation#{}", step.feature_id))
                .map_err(|_| malformed("evaluation id"))?;
        let base = bases.link(eval_id.clone())?;
        let delta = StateDelta {
            records: delta_records,
            removed,
            names: StateDelta::entries_between(&next_names, &prev_names),
            owners: StateDelta::entries_between(&next_owners, &prev_owners),
            ..StateDelta::default()
        };
        let built = step_annotations.in_delta(&eval_id, |_| true);
        annotations.append(built)?;
        tally.merge(step_tally);
        evaluations.push(Evaluation {
            content: Some(StateContent { base, delta }),
            ..Evaluation::new(
                eval_id,
                root.clone(),
                Evaluated::State(position),
                EvaluationStatus::Current,
            )
        });
        prev_bodies = next_bodies;
        prev_owners = next_owners;
        prev_names = next_names;
    }

    ir.design.evaluations.extend(evaluations);
    losses.extend(tally.notes());
    if undecoded_states > 0 {
        unread.insert(ArenaClass::Design);
        losses.push(SolidcraftLossCode::ModelCacheUndecoded.note(format!(
            "{undecoded_states} of the {} cached model states, those before the final state, are \
             retained without decoding",
            history.total_states
        )));
    }
    if !mismatched_names.is_empty() {
        unread.insert(ArenaClass::Model);
        losses.push(SolidcraftLossCode::ModelCacheMalformed.note(format!(
            "{} cached bodies of earlier states have face-name lists whose length disagrees with \
             their face count: {}",
            mismatched_names.len(),
            mismatched_names.join(", ")
        )));
    }
    if !undecoded_bodies.is_empty() {
        losses.push(SolidcraftLossCode::BodyUndecoded.note(format!(
            "{} cached bodies of earlier states did not decode into neutral topology and are \
             retained: {}",
            undecoded_bodies.len(),
            undecoded_bodies.join(", ")
        )));
    }
    Ok(())
}

pub(crate) fn probe_body(ctx: &DecodeContext<'_>, slice: View<'_>) -> Result<(), CodecError> {
    if slice.window().starts_with(mesh::SIGNATURE) {
        return mesh::read(ctx, slice).map(|_| ());
    }
    let saved = body_record(slice)?;
    let mut geometry = Topology::default();
    let mut builder = AnnotationBuilder::new();
    let mut tally = emit::Tally::default();
    emit::emit(
        ctx,
        &saved.solid,
        &IdentityKey::from(0_usize),
        None,
        &mut emit::Sink {
            geometry: &mut geometry,
            annotations: &mut builder,
            tally: &mut tally,
        },
    )
    .map(|_| ())
}

fn name_faces(geometry: &mut Topology, body: &ModelBody<'_>) -> Option<String> {
    for (face, name) in geometry.faces.iter_mut().zip(&body.face_names) {
        if !name.is_empty() {
            face.name = Some(name.clone());
        }
    }
    (!body.face_names.is_empty() && body.face_names.len() != geometry.faces.len()).then(|| {
        format!(
            "{} ({} names for {} faces)",
            body.name.as_deref().unwrap_or("unnamed"),
            body.face_names.len(),
            geometry.faces.len()
        )
    })
}

fn mesh_body(
    ctx: &DecodeContext<'_>,
    body: &ModelBody<'_>,
    tessellations: &mut Vec<Tessellation>,
) -> Result<Body, CodecError> {
    let read = mesh::read(ctx, body.slice)?;
    let id = BodyId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "cache", "body"),
        body.key.clone(),
    );
    let tessellation = Tessellation::from_parts(
        TessellationId::compose(
            &cadmpeg_ir::identity_namespace!("solidcraft", "cache", "tessellation"),
            body.key.clone(),
        ),
        read.mesh,
        Vec::new(),
    )
    .map_err(|error| CodecError::malformed(format_args!("mesh body: {error}")))?
    .with_of(Meshed::Body {
        body: id.clone(),
        faces: Vec::new(),
    });
    tessellations.push(tessellation);
    Ok(Body {
        name: body.name.clone(),
        color: read.color.and_then(|[r, g, b]| Color::new(r, g, b, 1.0)),
        ..Body::new(id, BodyKind::General)
    })
}

fn body_record(slice: View<'_>) -> Result<brep::Saved, CodecError> {
    if !slice.window().starts_with(value::SIGNATURE) {
        let signature = slice.window().get(..8).unwrap_or_default();
        return Err(CodecError::malformed(format_args!(
            "the slice is a {} body, not a native B-rep",
            String::from_utf8_lossy(signature)
        )));
    }
    let saved: brep::Saved = cadmpeg_core::serde_erase::json::from_value(value::read(slice)?)
        .map_err(|error| CodecError::malformed(format_args!("body slice record: {error}")))?;
    if !brep::SCHEMAS.contains(&saved.solid.version) {
        return Err(CodecError::malformed(format_args!(
            "unsupported B-rep schema {}",
            saved.solid.version
        )));
    }
    Ok(saved)
}

enum Selection<'a> {
    Bodies {
        bodies: Vec<ModelBody<'a>>,
        states: usize,
        steps: Vec<CachedStep<'a>>,
    },
    Stale,
}

fn resolve_table_slice<'a>(
    table: &[Value],
    slices: &[View<'a>],
    shares: &[usize],
    resolved: &mut [Option<View<'a>>],
    table_index: usize,
) -> Result<View<'a>, CodecError> {
    if let Some(slice) = resolved.get(table_index).copied().flatten() {
        return Ok(slice);
    }
    let entry = table
        .get(table_index)
        .ok_or_else(|| malformed("model body index"))?;
    let entry_items = entry.as_array().ok_or_else(|| malformed("body entry"))?;
    if entry_items.len() != 1 && entry_items.len() != 3 {
        return Err(malformed("body entry length"));
    }
    let slice = slices
        .get(count(entry_items.first(), "body slice")?)
        .copied()
        .ok_or_else(|| malformed("body slice index"))?;
    // A three-element entry `[slice, share, matrix]` carries a
    // display-mesh sharing hint (`shares[share]` placed by `matrix`);
    // `slice` already holds the body's own geometry at its placed
    // coordinates, so `Body::transform` stays `None`.
    if entry_items.len() == 3 {
        let share = count(entry_items.get(1), "body share")?;
        if share >= shares.len() {
            return Err(malformed("body share index"));
        }
        let matrix = entry_items
            .get(2)
            .and_then(Value::as_array)
            .ok_or_else(|| malformed("body share matrix"))?;
        if matrix.len() != 16
            || matrix
                .iter()
                .any(|number| !number.as_f64().is_some_and(f64::is_finite))
        {
            return Err(malformed("body share matrix"));
        }
    }
    if let Some(slot) = resolved.get_mut(table_index) {
        *slot = Some(slice);
    }
    Ok(slice)
}

fn state_bodies<'a>(
    state: &Value,
    table: &[Value],
    slices: &[View<'a>],
    shares: &[usize],
    resolved: &mut [Option<View<'a>>],
    model_bodies: &[Value],
    names: &[Value],
) -> Result<Vec<ModelBody<'a>>, CodecError> {
    let mut bodies = Vec::new();
    for run in list(state, "bodies")? {
        let first = count(run.get(0), "state body run")?;
        let length = count(run.get(1), "state body run")?;
        let last = first
            .checked_add(length)
            .filter(|last| *last <= model_bodies.len());
        let Some(last) = last else {
            return Err(malformed("a state body run ends past the model bodies"));
        };
        let Some(slice_models) = model_bodies.get(first..last) else {
            return Err(malformed("a state body run ends past the model bodies"));
        };
        for model_body in slice_models {
            let table_index = count(model_body.get("body"), "model body")?;
            let slice = resolve_table_slice(table, slices, shares, resolved, table_index)?;
            let key = model_body.get("key").and_then(Value::as_str).map_or_else(
                || IdentityKey::from(bodies.len()),
                IdentityKey::encode_segment,
            );
            bodies.push(ModelBody {
                table_index,
                key,
                name: model_body
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                slice,
                feature: model_body.get("feature").and_then(Value::as_u64),
                component: model_body
                    .get("component")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                face_names: match model_body.get("names").filter(|value| !value.is_null()) {
                    None => Vec::new(),
                    Some(value) => {
                        let index = count(Some(value), "model body names")?;
                        names
                            .get(index)
                            .and_then(|names| names.get("faces"))
                            .and_then(Value::as_array)
                            .map(|faces| {
                                faces
                                    .iter()
                                    .map(|face| face.as_str().unwrap_or_default().to_owned())
                                    .collect()
                            })
                            .unwrap_or_default()
                    }
                },
            });
        }
    }
    Ok(bodies)
}

fn select<'a>(
    ctx: &DecodeContext<'a>,
    package: &Package<'a>,
    document: View<'_>,
) -> Result<Selection<'a>, CodecError> {
    let manifest = package.member(ctx, MANIFEST_MEMBER)?;
    let text = std::str::from_utf8(manifest.window())
        .map_err(|_| malformed("the manifest is not UTF-8"))?;
    let manifest = ctx.parse_json_value(text, "SolidCraft model cache")?;
    let packed = manifest
        .get("format")
        .and_then(Value::as_str)
        .and_then(packs_payload)
        .ok_or_else(|| malformed("the manifest format"))?;
    let unpacked = manifest.get("unpacked").filter(|length| !length.is_null());
    if packed != unpacked.is_some() {
        return Err(malformed("the unpacked length"));
    }
    if manifest.get("document").and_then(Value::as_str)
        != Some(cadmpeg_ir::hash::sha256_hex(document.window()).as_str())
    {
        return Ok(Selection::Stale);
    }
    let payload = package.member(ctx, PAYLOAD_MEMBER)?;
    if manifest.get("payload").and_then(Value::as_str)
        != Some(cadmpeg_ir::hash::sha256_hex(payload.window()).as_str())
    {
        return Err(malformed("the payload digest"));
    }
    let payload = match unpacked {
        Some(length) => repeats::unpack(ctx, payload, count(Some(length), "the unpacked length")?)?,
        None => payload,
    };

    let mut slices = Vec::new();
    let mut end = 0_usize;
    for slice in list(&manifest, "slices")? {
        let offset = count(slice.get(0), "slice offset")?;
        let length = count(slice.get(1), "slice length")?;
        if offset != end {
            return Err(malformed("the slices are not contiguous"));
        }
        end = offset
            .checked_add(length)
            .ok_or_else(|| malformed("slice length"))?;
        slices.push(
            payload
                .child(offset, end)
                .ok_or_else(|| malformed("a slice ends past the payload"))?,
        );
    }
    if end != payload.window().len() {
        return Err(malformed("the payload has bytes after its slices"));
    }
    let shares = match manifest.get("shares") {
        Some(value) => {
            let entries = value.as_array().ok_or_else(|| malformed("shares"))?;
            let mut resolved = Vec::new();
            for entry in entries {
                let slice_index = count(Some(entry), "share slice")?;
                if slice_index >= slices.len() {
                    return Err(malformed("share slice index"));
                }
                resolved.push(slice_index);
            }
            resolved
        }
        None => Vec::new(),
    };
    let table = list(&manifest, "bodies")?;
    let records = manifest.get("model").ok_or_else(|| malformed("model"))?;
    let features = list(records, "features")?;
    let states = list(records, "states")?;
    let model_bodies = list(records, "model_bodies")?;
    let names = match records.get("names").and_then(Value::as_array) {
        Some(items) => items.as_slice(),
        None => &[],
    };
    let Some(last) = features
        .iter()
        .rev()
        .find(|feature| feature.get("skipped").and_then(Value::as_bool) == Some(false))
    else {
        return Ok(Selection::Bodies {
            bodies: Vec::new(),
            states: states.len(),
            steps: Vec::new(),
        });
    };
    let mut resolved = ctx.alloc_filled(table.len(), None, "solidcraft cache body resolution")?;
    let state = states
        .get(count(last.get("state"), "feature state")?)
        .ok_or_else(|| malformed("feature state index"))?;
    let bodies = state_bodies(
        state,
        table,
        &slices,
        &shares,
        &mut resolved,
        model_bodies,
        names,
    )?;
    let mut steps = Vec::new();
    if states.len() > 1 && ctx.depth() >= DecodeDepth::Design {
        for feature in features {
            let feature_id = feature
                .get("id")
                .and_then(Value::as_u64)
                .ok_or_else(|| malformed("feature id"))?;
            let skipped = feature
                .get("skipped")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let step_state = states
                .get(count(feature.get("state"), "feature state")?)
                .ok_or_else(|| malformed("feature state index"))?;
            let step_bodies = state_bodies(
                step_state,
                table,
                &slices,
                &shares,
                &mut resolved,
                model_bodies,
                names,
            )?;
            steps.push(CachedStep {
                feature_id,
                skipped,
                bodies: step_bodies,
            });
        }
    }
    Ok(Selection::Bodies {
        bodies,
        states: states.len(),
        steps,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_core::dialect::{DialectLayers, DialectMatch};
    use cadmpeg_core::json;
    use cadmpeg_ir::annotations::Annotations;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::hash::sha256_hex;
    use cadmpeg_ir::SourceMeta;

    use super::*;
    use crate::package::DOCUMENT_MEMBER;
    use crate::test_support::{box_document, container};

    #[test]
    fn saved_bodies_use_schema_four_and_five() {
        for (bytes, version) in [
            (crate::test_support::CACHED_DESIGN, 4),
            (
                include_bytes!("../tests/fixtures/cli-saved.sc").as_slice(),
                5,
            ),
        ] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
            let package = Package::open(&ctx, root).unwrap();
            let manifest = package.member(&ctx, MANIFEST_MEMBER).unwrap();
            let manifest: Value =
                cadmpeg_core::serde_erase::json::from_slice(manifest.window()).unwrap();
            let length = usize::try_from(manifest["slices"][0][1].as_u64().unwrap()).unwrap();
            let payload = package.member(&ctx, PAYLOAD_MEMBER).unwrap();
            let saved = body_record(payload.child(0, length).unwrap()).unwrap();
            assert_eq!(saved.solid.version, version);
            ctx.finish_session().unwrap();
        }
    }

    fn mesh_slice() -> Vec<u8> {
        let header = serde_json::to_vec(&json!({
            "positions": 3,
            "triangles": 1,
            "corner_normals": 0,
            "color": null,
            "paint": []
        }))
        .unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(mesh::SIGNATURE);
        bytes.extend_from_slice(&u32::try_from(header.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(&header);
        for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for index in [0_u32, 1, 2] {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        bytes
    }

    fn decode_cache(bodies: &Value, shares: &Value) -> (usize, Vec<LossNote>, CadIr) {
        let slice = mesh_slice();
        decode_payload(CACHE_FORMAT, &Value::Null, &slice, &slice, bodies, shares)
    }

    /// Decodes a cache of one mesh body, `slice`, whose payload member is
    /// `payload`.
    fn decode_payload(
        format: &str,
        unpacked: &Value,
        payload: &[u8],
        slice: &[u8],
        bodies: &Value,
        shares: &Value,
    ) -> (usize, Vec<LossNote>, CadIr) {
        let document = box_document("solidcraft/57");
        let document_bytes = serde_json::to_vec(&document).unwrap();
        let mut manifest = json!({
            "format": format,
            "document": sha256_hex(&document_bytes),
            "payload": sha256_hex(payload),
            "slices": [[0, slice.len()]],
            "shares": shares,
            "bodies": bodies,
            "model": {
                "features": [{"id": 1, "skipped": false, "state": 0}],
                "states": [{"bodies": [[0, 1]]}],
                "model_bodies": [{"body": 0, "key": "b0", "name": "Copy", "component": 0}]
            }
        });
        if !unpacked.is_null() {
            manifest["unpacked"] = unpacked.clone();
        }
        let manifest = serde_json::to_vec(&manifest).unwrap();
        let zip = container(
            &document,
            &[(MANIFEST_MEMBER, &manifest), (PAYLOAD_MEMBER, payload)],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        let doc_view = package.member(&ctx, DOCUMENT_MEMBER).unwrap();
        let mut ir = CadIr::decoded(SourceMeta::classified(
            DialectLayers::of(DialectMatch::admitted(
                crate::dialect::SOLIDCRAFT_CONTAINER_1_V57,
            )),
            BTreeMap::new(),
        ));
        let mut annotations = Annotations::default();
        let outcome = decode(
            &ctx,
            &package,
            doc_view,
            None,
            &BTreeSet::new(),
            &mut ir,
            &mut annotations,
        )
        .unwrap();
        let bodies_count = outcome.bodies;
        let losses = outcome.losses;
        ctx.finish_session().unwrap();
        (bodies_count, losses, ir)
    }

    /// The mesh body with the bytes after its first 32 as one copy of each
    /// run of bytes that the 16 bytes before it repeat.
    fn packed_mesh_slice() -> (Vec<u8>, Vec<u8>) {
        let slice = mesh_slice();
        // The three positions are 72 bytes, and the second one repeats no
        // earlier bytes: the payload is plain bytes with one copy, the eight
        // zero bytes of a coordinate from the eight before them.
        let zeros = slice
            .windows(16)
            .position(|window| window.iter().all(|byte| *byte == 0))
            .unwrap();
        let (before, after) = slice.split_at(zeros + 8);
        let mut packed = 3_u64.to_le_bytes().to_vec();
        packed.extend_from_slice(&[u8::try_from(before.len()).unwrap(), 8, 8]);
        packed.extend_from_slice(before);
        packed.extend_from_slice(&after[8..]);
        (slice, packed)
    }

    #[test]
    fn a_packed_payload_gives_the_bodies_of_its_slices() {
        let (slice, packed) = packed_mesh_slice();
        assert_ne!(slice, packed);
        for format in [
            "solidcraft-model-cache/12",
            "solidcraft-model-cache/13",
            "solidcraft-model-cache/12+rib-draft",
            "solidcraft-model-cache/13+rib-draft-2+rib-new-body+own-distances",
        ] {
            let (bodies, losses, ir) = decode_payload(
                format,
                &json!(slice.len()),
                &packed,
                &slice,
                &json!([[0]]),
                &json!([]),
            );
            assert_eq!(bodies, 1, "{format}");
            assert_eq!(losses.len(), 0, "{format}: {losses:?}");
            assert_eq!(ir.model.tessellations.len(), 1, "{format}");
        }
        // A cache of the format before the packed ones, with the same body.
        let (bodies, losses, _) = decode_payload(
            "solidcraft-model-cache/11",
            &Value::Null,
            &slice,
            &slice,
            &json!([[0]]),
            &json!([]),
        );
        assert_eq!((bodies, losses.len()), (1, 0));
    }

    #[test]
    fn a_payload_that_does_not_agree_with_its_format_charges_model_malformed() {
        let (slice, packed) = packed_mesh_slice();
        let length = json!(slice.len());
        let cases: [(&str, &Value, &[u8]); 6] = [
            // A packed format without a length, and a plain one with it.
            ("solidcraft-model-cache/12", &Value::Null, &packed),
            ("solidcraft-model-cache/10", &length, &slice),
            // A length that the packed bytes do not give.
            (
                "solidcraft-model-cache/12",
                &json!(slice.len() + 1),
                &packed,
            ),
            ("solidcraft-model-cache/12", &json!("long"), &packed),
            // A format and a suffix that this reader does not know.
            ("solidcraft-model-cache/14", &length, &packed),
            ("solidcraft-model-cache/12+other", &length, &packed),
        ];
        for (format, unpacked, payload) in cases {
            let (bodies, losses, _) =
                decode_payload(format, unpacked, payload, &slice, &json!([[0]]), &json!([]));
            assert_eq!(bodies, 0, "{format} {unpacked}");
            assert_eq!(losses.len(), 1, "{format} {unpacked}");
            assert_eq!(
                losses[0].code.to_string(),
                "solidcraft/cache.model-malformed",
                "{format} {unpacked}"
            );
        }
    }

    #[test]
    fn malformed_share_index_or_matrix_charges_model_malformed() {
        let matrix = json!([
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 10.0, 0.0, 0.0, 1.0
        ]);
        let (bad_share_bodies, bad_share_losses, _) =
            decode_cache(&json!([[0, 1, matrix]]), &json!([0]));
        assert_eq!(bad_share_bodies, 0);
        assert_eq!(
            bad_share_losses[0].code.to_string(),
            "solidcraft/cache.model-malformed"
        );
        let (bad_matrix_bodies, bad_matrix_losses, _) =
            decode_cache(&json!([[0, 0, [1.0, 2.0]]]), &json!([0]));
        assert_eq!(bad_matrix_bodies, 0);
        assert_eq!(
            bad_matrix_losses[0].code.to_string(),
            "solidcraft/cache.model-malformed"
        );
    }

    fn encode_tagged(value: &Value, out: &mut Vec<u8>) {
        match value {
            Value::Null => out.push(0),
            Value::Bool(false) => out.push(1),
            Value::Bool(true) => out.push(2),
            Value::Number(number) => {
                if let Some(unsigned) = number.as_u64() {
                    out.push(4);
                    out.extend_from_slice(&unsigned.to_le_bytes());
                } else if let Some(signed) = number.as_i64() {
                    out.push(3);
                    out.extend_from_slice(&signed.to_le_bytes());
                } else {
                    out.push(5);
                    out.extend_from_slice(&number.as_f64().unwrap().to_le_bytes());
                }
            }
            Value::String(text) => {
                out.push(6);
                out.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
                out.extend_from_slice(text.as_bytes());
            }
            Value::Array(items) => {
                out.push(7);
                out.extend_from_slice(&u32::try_from(items.len()).unwrap().to_le_bytes());
                for item in items {
                    encode_tagged(item, out);
                }
            }
            Value::Object(map) => {
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by_key(|(key, _)| key.as_bytes());
                out.push(8);
                out.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
                for (key, item) in entries {
                    out.extend_from_slice(&u32::try_from(key.len()).unwrap().to_le_bytes());
                    out.extend_from_slice(key.as_bytes());
                    encode_tagged(item, out);
                }
            }
        }
    }

    #[test]
    fn empty_shell_body_charges_body_undecoded() {
        let document = box_document("solidcraft/57");
        let document_bytes = serde_json::to_vec(&document).unwrap();
        let saved = json!({
            "metadata": {},
            "runtime": {},
            "solid": {
                "version": 5,
                "tolerance": 1.0e-6,
                "regions": [{"shells": [], "void": false}],
                "shells": [],
                "faces": [],
                "edges": [],
                "vertices": []
            }
        });
        let mut slice = value::SIGNATURE.to_vec();
        encode_tagged(&saved, &mut slice);
        let manifest = serde_json::to_vec(&json!({
            "format": CACHE_FORMAT,
            "document": sha256_hex(&document_bytes),
            "payload": sha256_hex(&slice),
            "slices": [[0, slice.len()]],
            "bodies": [[0]],
            "model": {
                "features": [{"id": 1, "skipped": false, "state": 0}],
                "states": [{"bodies": [[0, 1]]}],
                "model_bodies": [{"body": 0, "key": "b0", "name": "Empty", "component": 0}]
            }
        }))
        .unwrap();
        let zip = container(
            &document,
            &[(MANIFEST_MEMBER, &manifest), (PAYLOAD_MEMBER, &slice)],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        let doc_view = package.member(&ctx, DOCUMENT_MEMBER).unwrap();
        let mut ir = CadIr::decoded(SourceMeta::classified(
            DialectLayers::of(DialectMatch::admitted(
                crate::dialect::SOLIDCRAFT_CONTAINER_1_V57,
            )),
            BTreeMap::new(),
        ));
        let mut annotations = Annotations::default();
        let outcome = decode(
            &ctx,
            &package,
            doc_view,
            None,
            &BTreeSet::new(),
            &mut ir,
            &mut annotations,
        )
        .unwrap();
        ctx.finish_session().unwrap();
        assert_eq!(outcome.bodies, 0);
        assert!(
            outcome
                .losses
                .iter()
                .any(|loss| loss.code == SolidcraftLossCode::BodyUndecoded.kind()),
            "{:?}",
            outcome.losses
        );
    }

    #[test]
    fn mismatched_face_name_count_charges_a_loss() {
        let fixture = include_bytes!("../tests/fixtures/cli-saved.sc");
        let members = crate::test_support::members(fixture);
        let doc_bytes = &members
            .iter()
            .find(|(name, _)| name == DOCUMENT_MEMBER)
            .unwrap()
            .1;
        let payload = &members
            .iter()
            .find(|(name, _)| name == PAYLOAD_MEMBER)
            .unwrap()
            .1;
        let mut manifest: Value = cadmpeg_core::serde_erase::json::from_slice(
            &members
                .iter()
                .find(|(name, _)| name == MANIFEST_MEMBER)
                .unwrap()
                .1,
        )
        .unwrap();
        manifest["model"]["names"] = json!([{"faces": ["only_one"]}]);
        manifest["model"]["model_bodies"][0]["names"] = json!(0);
        let manifest_bytes = serde_json::to_vec(&manifest).unwrap();
        let doc: Value = cadmpeg_core::serde_erase::json::from_slice(doc_bytes).unwrap();
        let zip = container(
            &doc,
            &[
                (MANIFEST_MEMBER, &manifest_bytes),
                (PAYLOAD_MEMBER, payload),
            ],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        let doc_view = package.member(&ctx, DOCUMENT_MEMBER).unwrap();
        let mut ir = CadIr::decoded(SourceMeta::classified(
            DialectLayers::of(DialectMatch::admitted(
                crate::dialect::SOLIDCRAFT_CONTAINER_1_V57,
            )),
            BTreeMap::new(),
        ));
        let mut annotations = Annotations::default();
        let outcome = decode(
            &ctx,
            &package,
            doc_view,
            None,
            &BTreeSet::new(),
            &mut ir,
            &mut annotations,
        )
        .unwrap();
        ctx.finish_session().unwrap();
        assert_eq!(outcome.bodies, 1);
        assert!(
            outcome
                .losses
                .iter()
                .any(|loss| loss.code == SolidcraftLossCode::ModelCacheMalformed.kind()),
            "{:?}",
            outcome.losses
        );
    }

    #[test]
    fn malformed_names_index_charges_model_malformed() {
        let document = box_document("solidcraft/57");
        let document_bytes = serde_json::to_vec(&document).unwrap();
        let slice = mesh_slice();
        let manifest = serde_json::to_vec(&json!({
            "format": CACHE_FORMAT,
            "document": sha256_hex(&document_bytes),
            "payload": sha256_hex(&slice),
            "slices": [[0, slice.len()]],
            "bodies": [[0]],
            "model": {
                "features": [{"id": 1, "skipped": false, "state": 0}],
                "states": [{"bodies": [[0, 1]]}],
                "names": [],
                "model_bodies": [{"body": 0, "key": "b0", "name": "Bad", "component": 0, "names": "bad"}]
            }
        }))
        .unwrap();
        let zip = container(
            &document,
            &[(MANIFEST_MEMBER, &manifest), (PAYLOAD_MEMBER, &slice)],
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).unwrap();
        let package = Package::open(&ctx, root).unwrap();
        let doc_view = package.member(&ctx, DOCUMENT_MEMBER).unwrap();
        let mut ir = CadIr::decoded(SourceMeta::classified(
            DialectLayers::of(DialectMatch::admitted(
                crate::dialect::SOLIDCRAFT_CONTAINER_1_V57,
            )),
            BTreeMap::new(),
        ));
        let mut annotations = Annotations::default();
        let outcome = decode(
            &ctx,
            &package,
            doc_view,
            None,
            &BTreeSet::new(),
            &mut ir,
            &mut annotations,
        )
        .unwrap();
        ctx.finish_session().unwrap();
        assert_eq!(outcome.bodies, 0);
        assert!(
            outcome
                .losses
                .iter()
                .any(|loss| loss.code == SolidcraftLossCode::ModelCacheMalformed.kind()),
            "{:?}",
            outcome.losses
        );
    }
}
