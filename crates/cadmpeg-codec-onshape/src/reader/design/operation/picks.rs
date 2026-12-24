// SPDX-License-Identifier: Apache-2.0
//! The selections of a design operation (§5.8).
//!
//! A face or edge an Onshape feature selects is a deterministic id that the
//! reader found in the feature's stored input state. It is a `Native` pick
//! named by that id, with the edge's stored sample as its witness. A body a
//! derived Boolean selects is a `Native` pick within the feature that made
//! it, named by its local id.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, Construction, ConstructionInput, InputReference};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, Continuity, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked,
    Picks, PrincipalEntity, Propagation, RuleTerm, Selection, SelectionRule, Witness,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::Context;
use crate::reader::derived::BooleanBody;
use crate::reader::design::Source;
use crate::reader::refusal::{Cause, Reading, Refusal};
use crate::reader::selection::{Entities, Profile};
use crate::reader::sketch::ModelVertex;
use crate::reader::topology::{EdgeSample, FaceSample, InputState};
use crate::reader::{features, query, rows};

pub(in crate::reader::design) type Mapping<T> = Result<T, &'static str>;

pub(super) fn pick(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

pub(super) fn selection<O: MemberOrder>(picks: Vec<Picked>) -> Mapping<Selection<O>> {
    Selection::named(Anchor::Input, picks).map_err(|_| "the selection is empty or repeats a pick")
}

pub(in crate::reader::design) fn support(
    source: &Source<'_>,
    key: &str,
) -> Mapping<Vec<ConstructionInput>> {
    let Some(owners) = source.dependencies.get(key) else {
        return Ok(Vec::new());
    };
    let mut feature_only = std::collections::BTreeSet::new();
    let mut inputs = Vec::new();
    for (selected, producer) in owners {
        let feature =
            cadmpeg_ir::design::ids::FeatureId::mint(crate::reader::id("feature", producer))
                .map_err(|_| "invalid support feature")?;
        if selected == producer {
            if feature_only.insert(feature.clone()) {
                inputs.push(ConstructionInput {
                    role: None,
                    reference: Some(InputReference::Picks(selection(vec![pick(
                        PickTarget::Feature(feature),
                    )])?)),
                    value: None,
                    reversed: None,
                });
            }
        } else {
            inputs.push(ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(selection(vec![native(
                    selected,
                    Some(NativeOwner::Feature(feature)),
                )?])?)),
                value: None,
                reversed: None,
            });
        }
    }
    Ok(inputs)
}

/// A `Native` pick named by the Onshape id `id`.
pub(super) fn native(id: &str, within: Option<NativeOwner>) -> Mapping<Picked> {
    let mut picked = pick(PickTarget::Native { within });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
        value: NativeNameValue::Text(NonBlankString::new(id).ok_or("a selected id is blank")?),
    });
    Ok(picked)
}

/// The remark of a query list whose ids are not all read.
pub(super) const UNREADABLE: &str = "contains a query with no readable deterministic ids";

/// The explicit ids in the query list, in source order.
pub(super) fn ids<'a>(source: &Source<'a>, key: &'static str) -> Reading<Vec<&'a str>> {
    let mut ids = Vec::new();
    let mut partial = false;
    let refuse = |reason: String| Refusal::new(Cause::Parameter(key.to_owned()), reason);
    for query in rows(features::parameter(source.record, key)?, "queries").map_err(refuse)? {
        if query::needs_deterministic_ids(query) {
            partial = true;
            continue;
        }
        for value in rows(query, "deterministicIds").map_err(refuse)? {
            ids.push(
                value
                    .as_str()
                    .ok_or_else(|| refuse("a selected id is not a string".into()))?,
            );
        }
    }
    if partial {
        source.usage.partial(key, UNREADABLE);
    } else {
        source.usage.account(&[key]);
    }
    Ok(ids)
}

/// The native references the query list states: its explicit ids, and for a
/// suppressed feature also the text of each query that stores no id.
pub(super) fn references<'a>(source: &Source<'a>, key: &'static str) -> Reading<Vec<&'a str>> {
    let mut references = ids(source, key)?;
    if source.suppressed == Some(true) {
        for query in rows(features::parameter(source.record, key)?, "queries").unwrap_or_default() {
            let text = query
                .get("queryString")
                .and_then(serde_json::Value::as_str)
                .filter(|text| query::needs_deterministic_ids(query) && !references.contains(text));
            references.extend(text);
        }
    }
    Ok(references)
}

pub(super) fn edge_picks(
    source: &Source<'_>,
    key: &str,
    ids: &[&str],
    state: Option<&InputState>,
) -> Mapping<Vec<Picked>> {
    witnessed_picks(source, key, ids, |id| {
        state
            .and_then(|state| state.samples.iter().find(|sample| sample.edge == id))
            .map(witness)
    })
}

/// A native pick of `id` under the feature that produces it, if one is known.
fn produced(source: &Source<'_>, key: &str, id: &str) -> Mapping<Picked> {
    native(id, source.producer(key, id).map(NativeOwner::Feature))
}

fn witnessed_picks(
    source: &Source<'_>,
    key: &str,
    ids: &[&str],
    witness_of: impl Fn(&str) -> Option<Witness>,
) -> Mapping<Vec<Picked>> {
    ids.iter()
        .map(|id| {
            let mut picked = produced(source, key, id)?;
            picked.witness = witness_of(id);
            Ok(picked)
        })
        .collect()
}

/// The construction-plane feature that the one query under `key` names.
fn datum(source: &Source<'_>, key: &str) -> Reading<Option<cadmpeg_ir::design::ids::FeatureId>> {
    let Some(native) = features::datum_plane(source.record, key)? else {
        return Ok(None);
    };
    if source
        .dependencies
        .get(key)
        .and_then(|producers| producers.get(&native))
        != Some(&native)
    {
        return Ok(None);
    }
    Ok(Some(
        cadmpeg_ir::design::ids::FeatureId::mint(crate::reader::id("feature", &native))
            .map_err(|_| "invalid datum plane feature")?,
    ))
}

/// The default plane, or the construction-plane feature, that the one query under `key` names.
fn plane_target(source: &Source<'_>, key: &str) -> Reading<Option<PickTarget>> {
    let entity = match features::datum_plane(source.record, key)?.as_deref() {
        Some("Top") => PrincipalEntity::XyPlane,
        Some("Front") => PrincipalEntity::XzPlane,
        Some("Right") => PrincipalEntity::YzPlane,
        _ => {
            return Ok(datum(source, key)?.map(|feature| PickTarget::Datum {
                feature,
                part: None,
            }))
        }
    };
    Ok(Some(PickTarget::Principal {
        entity,
        container: None,
    }))
}

/// The plane coincident with `target`.
fn coincident_plane(target: PickTarget) -> Reading<Construction<kinds::Plane>> {
    let input = ConstructionInput::coincident(selection(vec![pick(target)])?);
    Ok(Construction::new(vec![input], None))
}

/// The plane of the construction-plane feature that the one query under `key` names.
pub(super) fn datum_construction(
    source: &Source<'_>,
    key: &'static str,
) -> Reading<Option<Construction<kinds::Plane>>> {
    let Some(feature) = datum(source, key)? else {
        return Ok(None);
    };
    source.usage.account(&[key]);
    coincident_plane(PickTarget::Datum {
        feature,
        part: None,
    })
    .map(Some)
}

/// The default or construction plane that the one query under `key` names.
pub(super) fn plane_construction(
    source: &Source<'_>,
    key: &'static str,
) -> Reading<Option<Construction<kinds::Plane>>> {
    let Some(target) = plane_target(source, key)? else {
        return Ok(None);
    };
    source.usage.account(&[key]);
    coincident_plane(target).map(Some)
}

/// The construction plane that the one query under `key` names, as a native reference.
pub(super) fn datum_native<O: MemberOrder>(
    source: &Source<'_>,
    key: &'static str,
) -> Reading<Option<Selection<O>>> {
    let Some(feature) = datum(source, key)? else {
        return Ok(None);
    };
    let id = features::datum_plane(source.record, key)?.ok_or("the datum bound has no plane")?;
    source.usage.account(&[key]);
    Ok(Some(selection(vec![native(
        &id,
        Some(NativeOwner::Feature(feature)),
    )?])?))
}

/// A selection of the ids under `key`; each id that names a face of `state`
/// with a plane or cylinder surface carries that surface's origin and
/// direction as its witness.
pub(super) fn selected_in<O: MemberOrder>(
    source: &Source<'_>,
    key: &'static str,
    state: Option<&InputState>,
) -> Reading<Selection<O>> {
    if let Some(target) = plane_target(source, key)? {
        source.usage.account(&[key]);
        return Ok(selection(vec![pick(target)])?);
    }
    let ids = references(source, key)?;
    if ids.is_empty() {
        return Err(Refusal::new(
            Cause::Parameter(key.to_owned()),
            format!("{key} has no selected ids"),
        ));
    }
    Ok(selection(face_picks(source, key, &ids, state)?)?)
}

pub(super) fn face_picks(
    source: &Source<'_>,
    key: &str,
    ids: &[&str],
    state: Option<&InputState>,
) -> Mapping<Vec<Picked>> {
    witnessed_picks(source, key, ids, |id| {
        state
            .and_then(|state| state.faces.iter().find(|sample| sample.face == id))
            .and_then(face_witness)
    })
}

fn face_witness(sample: &FaceSample) -> Option<Witness> {
    Some(Witness {
        point: Some(FinitePoint3::new(sample.origin.into())?),
        direction: Some(UnitVector3::new(sample.direction.into())?),
        ..Witness::default()
    })
}

/// The straight edge `sample` as a sketch relation's operand, within the feature that made its body.
pub(in crate::reader::design) fn model_edge(
    sample: &EdgeSample,
    maker: Option<&FeatureId>,
) -> Mapping<OrderedSelection> {
    let mut picked = native(&sample.edge, maker.cloned().map(NativeOwner::Feature))?;
    picked.witness = Some(witness(sample));
    selection(vec![picked])
}

/// The model vertex `vertex` as a sketch relation's operand, within the feature that made its body.
pub(in crate::reader::design) fn model_vertex(
    vertex: &ModelVertex,
    maker: Option<&FeatureId>,
) -> Mapping<OrderedSelection> {
    let mut picked = native(&vertex.id, maker.cloned().map(NativeOwner::Feature))?;
    picked.witness = Some(Witness {
        point: FinitePoint3::new(vertex.at.into()),
        ..Witness::default()
    });
    selection(vec![picked])
}

fn witness(sample: &EdgeSample) -> Witness {
    let point = |at: [f64; 3]| FinitePoint3::new(at.into());
    Witness {
        point: point(sample.interior),
        direction: UnitVector3::new(sample.tangent.into()),
        endpoints: point(sample.start)
            .zip(point(sample.end))
            .map(|(start, end)| [start, end]),
        ..Witness::default()
    }
}

pub(super) fn blend<O: MemberOrder>(
    seeds: Vec<Picked>,
    tangent: bool,
    excluded: Vec<Picked>,
) -> Mapping<Selection<O>> {
    Ok(Selection {
        at: Anchor::Input,
        picks: Picks::Rule {
            terms: vec![RuleTerm {
                rule: SelectionRule::Explicit,
                seeds: Members::new(seeds)?,
                propagation: Some(if tangent {
                    Propagation::Connected {
                        continuity: Some(Continuity::G1),
                        angle: None,
                        gap: None,
                    }
                } else {
                    Propagation::Off
                }),
            }],
            excluded: if excluded.is_empty() {
                Vec::new()
            } else {
                vec![RuleTerm {
                    rule: SelectionRule::Explicit,
                    seeds: Members::new(excluded)?,
                    propagation: Some(Propagation::Off),
                }]
            },
            resolved: None,
        },
        native: None,
    })
}

pub(super) fn face_profile(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<OrderedSelection> {
    let state = features::load(context.topology, source.ordinal, source.record)?;
    let mut picks = Vec::new();
    for id in ids(source, "entities")? {
        let frame = state.profile_face_frame(id)?;
        let origin = crate::reader::topology::vector(&frame["origin"], 1.0)?;
        let normal = crate::reader::topology::vector(&frame["normal"], 1.0)?;
        let mut picked = native(
            id,
            source.producer("entities", id).map(NativeOwner::Feature),
        )?;
        picked.witness = Some(Witness {
            point: FinitePoint3::new(origin.into()),
            direction: UnitVector3::new(normal.into()),
            ..Witness::default()
        });
        picks.push(picked);
    }
    Ok(selection(picks)?)
}

pub(super) fn selected<O: MemberOrder>(
    source: &Source<'_>,
    key: &'static str,
) -> Reading<Selection<O>> {
    let ids = references(source, key)?;
    if ids.is_empty() {
        return Err(Refusal::new(
            Cause::Parameter(key.to_owned()),
            format!("{key} has no selected ids"),
        ));
    }
    Ok(owned_ids(source, key, ids)?)
}

pub(super) fn owned_ids<O: MemberOrder>(
    source: &Source<'_>,
    key: &str,
    ids: Vec<&str>,
) -> Mapping<Selection<O>> {
    selection(
        ids.into_iter()
            .map(|id| produced(source, key, id))
            .collect::<Mapping<_>>()?,
    )
}

pub(in crate::reader::design) fn named_ids<O: MemberOrder>(
    ids: Vec<&str>,
) -> Mapping<Selection<O>> {
    selection(
        ids.into_iter()
            .map(|id| native(id, None))
            .collect::<Mapping<_>>()?,
    )
}

/// The bodies in source order, each within the feature that made it.
pub(super) fn bodies<O: MemberOrder>(values: &[BooleanBody<'_>]) -> Mapping<Selection<O>> {
    selection(
        values
            .iter()
            .map(|body| {
                let feature = cadmpeg_ir::design::ids::FeatureId::mint(&body.producer)
                    .map_err(|_| "a selected body has an invalid producer identity")?;
                native(body.native, Some(NativeOwner::Feature(feature)))
            })
            .collect::<Mapping<_>>()?,
    )
}

/// The profile `profile`: a whole sketch, regions of a sketch, or sketch
/// entities, of a sketch the design states earlier in the timeline.
pub(super) fn profile(profile: &Profile, context: &Context<'_, '_>) -> Mapping<OrderedSelection> {
    let (sketch, picks) = match profile {
        Profile::Sketch(sketch) => (sketch, vec![pick(PickTarget::Sketch(sketch.clone()))]),
        Profile::Entities(Entities { sketch, entities }) => (
            sketch,
            entities
                .iter()
                .map(|entity| {
                    context
                        .entities
                        .contains_key(entity.as_str())
                        .then(|| pick(PickTarget::SketchEntity(entity.clone())))
                        .ok_or("a profile entity is not stated in the design")
                })
                .collect::<Mapping<_>>()?,
        ),
        Profile::Regions { sketch, regions } => {
            let arrangement = context.arrangements.get(context.curves, sketch)?;
            let picks = regions
                .iter()
                .map(|region| {
                    let region = arrangement.region(&region.outer, &region.holes)?;
                    if region
                        .outer
                        .iter()
                        .chain(region.holes.iter().flatten())
                        .any(|usage| !context.entities.contains_key(usage.entity.as_str()))
                    {
                        return Err("a region boundary entity is not stated in the design");
                    }
                    Ok(pick(PickTarget::SketchRegion {
                        sketch: sketch.clone(),
                        region,
                    }))
                })
                .collect::<Mapping<_>>()?;
            (sketch, picks)
        }
    };
    stated_before(sketch.as_str(), context)?;
    selection(picks)
}

/// The sketch curves of the path `path`, in path order.
pub(super) fn path(path: &Entities, context: &Context<'_, '_>) -> Mapping<OrderedSelection> {
    stated_before(path.sketch.as_str(), context)?;
    selection(
        path.entities
            .iter()
            .map(|curve| {
                let owner = context
                    .entities
                    .get(curve.as_str())
                    .ok_or("a path curve is not stated in the design")?;
                stated_before(owner, context)?;
                Ok(pick(PickTarget::SketchEntity(curve.clone())))
            })
            .collect::<Mapping<_>>()?,
    )
}

/// Whether the design states the sketch `sketch` earlier in the timeline.
fn stated_before(sketch: &str, context: &Context<'_, '_>) -> Mapping<()> {
    if !context.sketches.contains(sketch) {
        return Err("the profile sketch is not stated in the design");
    }
    if !context.preceding.contains(sketch) {
        return Err("the profile sketch does not precede the feature in the timeline");
    }
    Ok(())
}
