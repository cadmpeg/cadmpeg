// SPDX-License-Identifier: Apache-2.0
//! History bodies of Base and Split features
//! ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).
//!
//! The body that a Base feature produces and the body that a Split feature
//! consumes exist only in an earlier history state of the active carrier. The
//! reader materializes that state, decodes it, and keeps the state together
//! with the id that the one body with the checked key has in it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::queries::body_reach::{
    has_solved_geometry, is_self_contained, BodyIndex, ReachedIds, UsedRecord,
};
use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_asm::brep::annotations::AnnotationRecord;
use cadmpeg_asm::brep::carriers::StreamCarriers;
use cadmpeg_asm::brep::transfer::{transfer_inspection, InspectionGeometry};
use cadmpeg_asm::brep::{inspect, DecodeOptions, SubtypeSource};
use cadmpeg_asm::history::content::{payload, same_content};
use cadmpeg_asm::sab::{Record, Token};
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::ids::{BodyId, Identity};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier, Sense};
use cadmpeg_ir::UnknownRecord;

use super::history_states::{
    creates_body, Binding, Closed, FeatureHistoryState, VisitedState, BASE_TAG, NATIVE_BASE_KIND,
    SPLIT_TAG,
};
use super::history_views::{with_state_table, Decoded};
use super::step_effects::StepEffect;
use crate::kernel::ActiveCarrier;

// resource-cap: MAX_HISTORY_BODIES = 4
pub(crate) const MAX_HISTORY_BODIES: usize = 256;
const HISTORY_BODY_PRIORITY: usize = 64;
// resource-cap: MAX_HISTORY_BODY_WORK = 4
pub(crate) const MAX_HISTORY_BODY_WORK: usize = 1 << 21;
// resource-cap: MAX_HISTORY_BODY_EXTRA = 4
const MAX_HISTORY_BODY_EXTRA: usize = 1 << 21;
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldBody {
    pub(crate) id: Identity,
    pub(crate) feature: FeatureId,
    pub(crate) role: Role,
    pub(crate) result_key_absent: bool,
    pub(crate) slot: BodyId,
    pub(crate) ordinal: u32,
    pub(crate) identifier: i64,
    pub(crate) stated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Base,
    Split,
    Result,
    LinkedResult,
}

#[derive(Debug, Clone, Copy)]
struct Want {
    index: usize,
    record: usize,
    ordinal: u32,
    state_id: i64,
    key: i64,
    role: Role,
    result_key_absent: bool,
    stated: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) requested: usize,
    pub(crate) built: usize,
    pub(crate) undecoded: usize,
    pub(crate) open: [usize; 4],
    pub(crate) bounded: usize,
    pub(crate) unlinked: usize,
}

#[derive(Debug, Default)]
pub(crate) struct StateRecords {
    pub(crate) geometry: Topology,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) retained_kinds:
        BTreeMap<cadmpeg_ir::ids::UnknownId, cadmpeg_asm::brep::loss::RetainedKind>,
    pub(crate) provenance: Vec<AnnotationRecord>,
    pub(crate) helix_axes_assumed: usize,
}

#[derive(Debug, Default)]
pub(crate) struct Built {
    pub(crate) held: Vec<HeldBody>,
    pub(crate) states: BTreeMap<u32, StateRecords>,
    pub(crate) unbuilt: Vec<(Identity, Unbuilt, String)>,
    pub(crate) outcome: Outcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unbuilt {
    Undecoded,
    Unsolved,
    Ambiguous,
    NotClosed(Open),
    Unlinked,
    Bounded,
    ResourceBounded(cadmpeg_core::decode::ResourceLimit),
}

impl Built {
    fn give_up(
        &mut self,
        want: &Want,
        why: Unbuilt,
        records: &[FeatureHistoryState],
    ) -> Result<(), CodecError> {
        self.unbuilt.push((
            history_body_id(want.index)?,
            why,
            records[want.record].feature.clone(),
        ));
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Extent {
    records: usize,
    name_bytes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, cadmpeg_derive::WireCode)]
#[wire(repr = usize, start = 0, method = slot)]
pub(crate) enum Open {
    Reference,
    Kind,
    Edge,
    Rule,
}

#[cfg(test)]
fn wants(records: &[FeatureHistoryState], outcome: &mut Outcome) -> Vec<Want> {
    wants_checked(records, outcome).expect("history body wants fit usize")
}

fn wants_checked(
    records: &[FeatureHistoryState],
    outcome: &mut Outcome,
) -> Result<Vec<Want>, CodecError> {
    let mut wants = Vec::new();
    for (record, state) in records.iter().enumerate() {
        let role = match state.kind.as_str() {
            SPLIT_TAG => Role::Split,
            BASE_TAG | NATIVE_BASE_KIND => Role::Base,
            _ => continue,
        };
        let (Binding::Bound, Some(key), Some(after)) =
            (state.binding, state.body_key, state.state_after)
        else {
            continue;
        };
        let ordinal = match role {
            Role::Split => state.state_before,
            Role::Base | Role::Result | Role::LinkedResult => Some(after.ordinal),
        };
        let Some(ordinal) = ordinal else {
            continue;
        };
        outcome.requested = outcome.requested.checked_add(1).ok_or_else(|| {
            CodecError::malformed("Inventor requested history body count overflows")
        })?;
        wants.push(Want {
            index: wants.len(),
            record,
            ordinal,
            state_id: 0,
            key,
            role,
            result_key_absent: false,
            stated: false,
        });
    }
    Ok(wants)
}

#[cfg(test)]
fn result_requests(
    records: &[FeatureHistoryState],
    index: &super::history_states::StateIndex,
    step_effects: &BTreeMap<String, StepEffect>,
    requested: &mut Vec<Want>,
    outcome: &mut Outcome,
) {
    result_requests_checked(records, index, step_effects, requested, outcome)
        .expect("history body requests fit usize");
}

fn result_requests_checked(
    records: &[FeatureHistoryState],
    index: &super::history_states::StateIndex,
    step_effects: &BTreeMap<String, StepEffect>,
    requested: &mut Vec<Want>,
    outcome: &mut Outcome,
) -> Result<(), CodecError> {
    for (record, row) in records.iter().enumerate() {
        if row.binding != Binding::Bound || creates_body(&row.kind) || row.kind == SPLIT_TAG {
            continue;
        }
        let Some(after) = row.state_after else {
            continue;
        };
        let Some(state) = usize::try_from(after.ordinal)
            .ok()
            .and_then(|ordinal| index.states.get(ordinal))
        else {
            continue;
        };
        let (key, role) = match row.body_key {
            Some(key) if state.body_keys.binary_search(&key).is_ok() => (key, Role::LinkedResult),
            Some(_) | None => match state.body_keys.as_slice() {
                [key] => (*key, Role::Result),
                _ => continue,
            },
        };
        let made = row
            .state_before
            .and_then(|ordinal| index.states.get(usize::try_from(ordinal).ok()?))
            .is_some_and(|before| before.body_keys.binary_search(&key).is_err());
        let changed = step_effects.get(&row.feature) == Some(&StepEffect::ChangesSolid);
        requested.push(Want {
            index: requested.len(),
            record,
            ordinal: after.ordinal,
            state_id: after.state_id,
            key,
            role,
            result_key_absent: role == Role::Result && row.body_key.is_some(),
            stated: role == Role::LinkedResult
                || row.result_key.is_some()
                || (row.body_key.is_none() && (made || changed)),
        });
        outcome.requested = outcome.requested.checked_add(1).ok_or_else(|| {
            CodecError::malformed("Inventor requested history body count overflows")
        })?;
    }
    Ok(())
}

fn bound(
    mut wants: Vec<Want>,
    built: &mut Built,
    records: &[FeatureHistoryState],
) -> Result<Vec<Want>, CodecError> {
    for want in wants.split_off(wants.len().min(MAX_HISTORY_BODIES)) {
        built.outcome.bounded = built.outcome.bounded.checked_add(1).ok_or_else(|| {
            CodecError::malformed("Inventor bounded history body count overflows")
        })?;
        built.give_up(&want, Unbuilt::Bounded, records)?;
    }
    Ok(wants)
}

pub(crate) fn build(
    ctx: &DecodeContext<'_>,
    carrier: &ActiveCarrier<'_>,
    closed: &Closed<'_>,
    records: &[FeatureHistoryState],
    step_effects: &BTreeMap<String, StepEffect>,
    nodes: &[super::node::Node],
) -> Result<Built, CodecError> {
    let mut built = Built::default();
    let mut requested = wants_checked(records, &mut built.outcome)?;
    result_requests_checked(
        records,
        &closed.index,
        step_effects,
        &mut requested,
        &mut built.outcome,
    )?;
    let bases = requested
        .iter()
        .filter(|want| want.role == Role::Base)
        .copied()
        .collect::<Vec<_>>();
    let mut wants = bound(requested, &mut built, records)?;
    let Ok(header) = carrier.header.as_ref() else {
        built.outcome.undecoded = built
            .outcome
            .undecoded
            .checked_add(wants.len())
            .ok_or_else(|| {
                CodecError::malformed("Inventor undecoded history body count overflows")
            })?;
        for want in &wants {
            built.give_up(want, Unbuilt::Undecoded, records)?;
        }
        return Ok(built);
    };
    if wants.is_empty() {
        return Ok(built);
    }
    let Some(source) = closed.stream() else {
        built.outcome.undecoded = built
            .outcome
            .undecoded
            .checked_add(wants.len())
            .ok_or_else(|| {
                CodecError::malformed("Inventor undecoded history body count overflows")
            })?;
        for want in &wants {
            built.give_up(want, Unbuilt::Undecoded, records)?;
        }
        return Ok(built);
    };
    let head_work = WorkBudget::new(MAX_HISTORY_BODY_WORK);
    let extra_work = WorkBudget::new(MAX_HISTORY_BODY_EXTRA);
    let carriers = StreamCarriers::new(source.subtypes);
    let mut by_ordinal = BTreeMap::<u32, Vec<usize>>::new();
    for (index, want) in wants.iter().enumerate() {
        by_ordinal.entry(want.ordinal).or_default().push(index);
    }
    let features = nodes
        .iter()
        .map(|node| (node.record.as_str(), &node.id))
        .collect::<HashMap<_, _>>();
    let mut handled = [false; MAX_HISTORY_BODIES];
    let bytes = carrier.bytes.window();
    let stream = carrier.record_stream();
    if let Some((&oldest, _)) = by_ordinal.first_key_value() {
        closed.walk_back_to(oldest, |state| {
            let VisitedState {
                ordinal,
                view,
                versions,
            } = state;
            let Some(indices) = by_ordinal.get(&ordinal) else {
                return Ok(());
            };
            for &index in indices {
                wants[index].state_id = view.state_id;
            }
            let refused = |why| indices.iter().map(|_| Err(why)).collect::<Vec<_>>();
            let priority = indices
                .iter()
                .any(|&index| wants[index].index < HISTORY_BODY_PRIORITY);
            let budget = if priority { &head_work } else { &extra_work };
            let (state, candidates) = if budget.charge_by(work_units(versions.len())) {
                match with_state_table(ctx, source.archive, versions, |state_ctx, table| {
                    let decoded = inspect(
                        state_ctx,
                        table,
                        DecodeOptions {
                            header: Some(&header.metadata),
                            source_bytes: Some(bytes),
                            subtypes: SubtypeSource::Carriers(&carriers),
                            stream: &stream,
                            format: cadmpeg_asm::asm_format!("inventor"),
                        },
                    );
                    carriers.end_table();
                    let mut brep = decoded?;
                    let unknowns = std::mem::take(&mut brep.unknowns);
                    let retained_kinds = std::mem::take(&mut brep.retained_kinds);
                    let provenance = std::mem::take(&mut brep.annotation_records);
                    let helix_axes_assumed = brep.stats.helix_axes_assumed;
                    let state = transfer_inspection(state_ctx, brep)?;
                    let candidates = {
                        let bodies = BodyIndex::new(&state.geometry);
                        indices
                            .iter()
                            .map(|&index| {
                                let want = &wants[index];
                                let feature = features.get(records[want.record].feature.as_str());
                                match state_ctx.scratch(bytes.len(), |scratch| {
                                    candidate(scratch, &state, &bodies, want, feature.copied())
                                }) {
                                    Ok(Ok(result)) => Ok(result),
                                    Ok(Err(limit)) => Ok(Err(Unbuilt::ResourceBounded(limit))),
                                    Err(error @ CodecError::ResourceLimit(_)) => Err(error),
                                    Err(_) => Ok(Err(Unbuilt::Undecoded)),
                                }
                            })
                            .collect::<Result<Vec<_>, CodecError>>()?
                    };
                    let state = StateRecords {
                        geometry: state.geometry,
                        unknowns,
                        retained_kinds,
                        provenance,
                        helix_axes_assumed,
                    };
                    Ok((state, candidates))
                })? {
                    Decoded::Scratch((state, candidates)) => (Some(state), candidates),
                    Decoded::Failed => (None, refused(Unbuilt::Undecoded)),
                    Decoded::Bounded(limit) => (None, refused(Unbuilt::ResourceBounded(limit))),
                }
            } else {
                (None, refused(Unbuilt::Bounded))
            };
            let mut keep = false;
            for (&index, candidate) in indices.iter().zip(candidates) {
                let want = &wants[index];
                handled[index] = true;
                let why = match candidate {
                    Ok(Some((body, extent))) => {
                        if let Err(limit) = admit(ctx, extent) {
                            Unbuilt::ResourceBounded(limit)
                        } else {
                            keep = true;
                            built.held.push(body);
                            built.outcome.built =
                                built.outcome.built.checked_add(1).ok_or_else(|| {
                                    CodecError::malformed(
                                        "Inventor built history body count overflows",
                                    )
                                })?;
                            continue;
                        }
                    }
                    Ok(None) => Unbuilt::Undecoded,
                    Err(why) => why,
                };
                match why {
                    Unbuilt::Bounded | Unbuilt::ResourceBounded(_) => {
                        built.outcome.bounded =
                            built.outcome.bounded.checked_add(1).ok_or_else(|| {
                                CodecError::malformed(
                                    "Inventor bounded history body count overflows",
                                )
                            })?;
                    }
                    Unbuilt::Undecoded | Unbuilt::Unsolved | Unbuilt::Ambiguous => {
                        built.outcome.undecoded =
                            built.outcome.undecoded.checked_add(1).ok_or_else(|| {
                                CodecError::malformed(
                                    "Inventor undecoded history body count overflows",
                                )
                            })?;
                    }
                    Unbuilt::NotClosed(open) => {
                        let slot = open.slot();
                        built.outcome.open[slot] =
                            built.outcome.open[slot].checked_add(1).ok_or_else(|| {
                                CodecError::malformed("Inventor open history body count overflows")
                            })?;
                    }
                    Unbuilt::Unlinked => {
                        built.outcome.unlinked =
                            built.outcome.unlinked.checked_add(1).ok_or_else(|| {
                                CodecError::malformed(
                                    "Inventor unlinked history body count overflows",
                                )
                            })?;
                    }
                }
                built.give_up(want, why, records)?;
            }
            if let Some(state) = state.filter(|_| keep) {
                built.states.insert(ordinal, state);
            }
            Ok(())
        })?;
    }
    for (index, want) in wants.iter().enumerate() {
        if !handled[index] {
            built.outcome.undecoded = built.outcome.undecoded.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor undecoded history body count overflows")
            })?;
            built.give_up(want, Unbuilt::Undecoded, records)?;
        }
    }
    release_current(closed, source.archive, &bases, &mut built)?;
    built.unbuilt.sort_by(|left, right| left.0.cmp(&right.0));
    built.held.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(built)
}

/// Releases the resource-bounded Base bodies that the current geometry holds.
/// The feature names that current body, so no history body is missing.
fn release_current(
    closed: &Closed<'_>,
    archive: &HashMap<i64, Record>,
    bases: &[Want],
    built: &mut Built,
) -> Result<(), CodecError> {
    let bounded = built
        .unbuilt
        .iter()
        .filter(|(_, why, _)| matches!(why, Unbuilt::Bounded | Unbuilt::ResourceBounded(_)))
        .map(|(id, _, _)| id)
        .collect::<HashSet<_>>();
    let mut by_ordinal = BTreeMap::<u32, Vec<(Identity, i64)>>::new();
    for want in bases {
        let id = history_body_id(want.index)?;
        if bounded.contains(&id) {
            by_ordinal
                .entry(want.ordinal)
                .or_default()
                .push((id, want.key));
        }
    }
    let Some((&oldest, _)) = by_ordinal.first_key_value() else {
        return Ok(());
    };
    let current = cadmpeg_core::decode::unique_index((0..closed.active_count).filter_map(|slot| {
        let record = archive.get(&slot)?;
        match (
            super::naming_attribute::record_head(record),
            record.chunk(1),
        ) {
            ("body", Some(Token::Long(key))) => Some((*key, slot)),
            _ => None,
        }
    }));
    let work = WorkBudget::new(MAX_HISTORY_BODY_WORK);
    let mut released = HashSet::new();
    closed.walk_back_to(oldest, |state| {
        for (id, key) in by_ordinal.remove(&state.ordinal).into_iter().flatten() {
            let body = current.get(&key).copied().flatten();
            if body.is_some_and(|body| is_current(archive, state.versions, body, &work)) {
                released.insert(id);
            }
        }
        Ok(())
    })?;
    built.unbuilt.retain(|(id, _, _)| !released.contains(id));
    built.outcome.bounded = built
        .outcome
        .bounded
        .checked_sub(released.len())
        .ok_or_else(|| {
            CodecError::malformed("Inventor released history body count exceeds bounded count")
        })?;
    built.outcome.requested = built
        .outcome
        .requested
        .checked_sub(released.len())
        .ok_or_else(|| {
            CodecError::malformed("Inventor released history body count exceeds requested count")
        })?;
    Ok(())
}

/// Whether the state with `versions` holds each record that the current body
/// at `body` leads to with its current content. Attribute data is not content.
fn is_current(
    archive: &HashMap<i64, Record>,
    versions: &cadmpeg_asm::history::SlotVersions,
    body: i64,
    work: &WorkBudget,
) -> bool {
    let mut seen = HashSet::from([body]);
    let mut queue = vec![body];
    while let Some(slot) = queue.pop() {
        if !work.charge_by(1) {
            return false;
        }
        let (Some(revision), Some(current)) = (versions.get(slot), archive.get(&slot)) else {
            return false;
        };
        let same = revision == slot
            || archive
                .get(&revision)
                .is_some_and(|stored| same_content(stored, current));
        if !same {
            return false;
        }
        for token in payload(current).iter().skip(1) {
            if let Token::Ref(reference) = token {
                if *reference >= 0 && seen.insert(*reference) {
                    queue.push(*reference);
                }
            }
        }
    }
    true
}

type Candidate = Result<Option<(HeldBody, Extent)>, Unbuilt>;

fn candidate<'a>(
    ctx: &DecodeContext<'_>,
    state: &'a InspectionGeometry,
    index: &BodyIndex<'a>,
    want: &Want,
    feature: Option<&FeatureId>,
) -> Result<Candidate, CodecError> {
    let Ok(key) = u64::try_from(want.key) else {
        return Ok(Ok(None));
    };
    let mut slots = state
        .body_keys
        .iter()
        .filter(|body| body.asm_body_key == Some(key));
    let Some(body) = slots.next() else {
        return Ok(Ok(None));
    };
    if slots.next().is_some() {
        return Ok(Err(Unbuilt::Ambiguous));
    }
    Ok(
        match measure_indexed(ctx, &state.geometry, index, body.body.as_str())? {
            Ok(Some(extent)) => match feature {
                Some(feature) => {
                    let held = HeldBody {
                        id: history_body_id(want.index)?,
                        feature: feature.clone(),
                        role: want.role,
                        result_key_absent: want.result_key_absent,
                        slot: body.body.clone(),
                        ordinal: want.ordinal,
                        identifier: want.state_id,
                        stated: want.stated,
                    };
                    Ok(Some((held, extent)))
                }
                None => Err(Unbuilt::Unlinked),
            },
            Ok(None) => Ok(None),
            Err(why) => Err(why),
        },
    )
}

fn admit(
    ctx: &DecodeContext<'_>,
    extent: Extent,
) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
    ctx.admit_optional(
        cadmpeg_core::decode::u64_from_index(extent.name_bytes),
        cadmpeg_core::decode::u64_from_index(extent.records),
        "keep Inventor history body records and names",
    )
}

fn history_body_id(ordinal: usize) -> Result<Identity, CodecError> {
    Identity::new(format!("inventor:history-body:nest#h{ordinal:04}"))
        .map_err(|error| CodecError::malformed(format_args!("{error}")))
}

fn closed(
    body: &cadmpeg_ir::topology::Body,
    geometry: &Topology,
    reached: &ReachedIds<'_>,
) -> Result<(), Open> {
    if in_body(&geometry.faces, reached).next().is_none() {
        return Err(Open::Kind);
    }
    let sheet = match body.kind {
        BodyKind::Solid => false,
        BodyKind::Sheet => true,
        _ => return Err(Open::Kind),
    };
    let records = TopologyRecords::new(geometry);
    let mut uses = HashMap::<&str, [usize; 2]>::new();
    let mut self_partnered = HashSet::<&str>::new();
    for coedge in in_body(&geometry.coedges, reached) {
        let [forward, reversed] = uses.entry(coedge.edge.as_str()).or_default();
        let slot = match coedge.sense {
            Sense::Forward => forward,
            Sense::Reversed => reversed,
        };
        *slot = slot.checked_add(1).ok_or(Open::Edge)?;
        if coedge.radial_next == coedge.id {
            self_partnered.insert(coedge.edge.as_str());
        }
    }
    let sound = in_body(&geometry.edges, reached).all(|edge| {
        let [forward, reversed] = uses.get(edge.id.as_str()).copied().unwrap_or_default();
        let Some(count) = forward.checked_add(reversed) else {
            return false;
        };
        count == 2
            || (sheet && count == 1)
            || (!sheet && count > 2 && forward == reversed)
            || (count < 2 && matches!(edge.carrier, EdgeCarrier::Free))
            || (count == 1
                && self_partnered.contains(edge.id.as_str())
                && edge.is_point(|curve| records.curves(curve.as_str())))
    });
    if sound {
        Ok(())
    } else {
        Err(Open::Edge)
    }
}

fn in_body<'a, T: EntitySchema>(
    records: &'a [T],
    reached: &'a ReachedIds<'_>,
) -> impl Iterator<Item = &'a T> {
    records
        .iter()
        .filter(move |record| reached.contains(record.identity()))
}

#[cfg(test)]
fn measure(
    ctx: &DecodeContext<'_>,
    geometry: &Topology,
    body: &str,
) -> Result<Result<Option<Extent>, Unbuilt>, CodecError> {
    let index = BodyIndex::new(geometry);
    measure_indexed(ctx, geometry, &index, body)
}

fn measure_indexed<'a>(
    ctx: &DecodeContext<'_>,
    geometry: &'a Topology,
    index: &BodyIndex<'a>,
    body: &str,
) -> Result<Result<Option<Extent>, Unbuilt>, CodecError> {
    let Some(root) = geometry
        .bodies
        .iter()
        .find(|candidate| candidate.id.as_str() == body)
    else {
        return Ok(Ok(None));
    };
    let reached = index.reach(UsedRecord::Body(&root.id));
    if !has_solved_geometry(geometry, &reached) {
        return Ok(Err(Unbuilt::Unsolved));
    }
    if !is_self_contained(ctx, geometry, &reached)? {
        return Ok(Err(Unbuilt::NotClosed(Open::Reference)));
    }
    if let Err(open) = closed(root, geometry, &reached) {
        return Ok(Err(Unbuilt::NotClosed(open)));
    }
    let own = geometry.solved_subset(|id| reached.contains(id));
    if !admits_closed_topology(ctx, own)? {
        return Ok(Err(Unbuilt::NotClosed(Open::Rule)));
    }
    Ok(Ok(Some(Extent {
        records: reached.len(),
        name_bytes: in_body(&geometry.faces, &reached)
            .filter_map(|face| face.name.as_deref())
            .chain(root.name.as_deref())
            .map(str::len)
            .sum(),
    })))
}

fn admits_closed_topology(ctx: &DecodeContext<'_>, own: Topology) -> Result<bool, CodecError> {
    if cadmpeg_check::validate::admit::admit_closed_topology(ctx, own.clone())? {
        return Ok(true);
    }
    let mut candidate = cadmpeg_ir::CadIr::empty();
    candidate.geometry = own;
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    drop(cadmpeg_ir::codec::vertex_tolerance::widen(
        &mut candidate,
        &mut annotations,
        ctx.policy(),
    ));
    cadmpeg_check::validate::admit::admit_closed_topology(ctx, candidate.geometry)
}

#[cfg(test)]
mod tests;
