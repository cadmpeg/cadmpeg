// SPDX-License-Identifier: Apache-2.0
//! The kinds of the bodies that features result in, read at the history
//! states of those features.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::{work_units, DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::{
    design::ids::FeatureId,
    features::{Feature, FeatureDefinition, FeatureOperation},
};

use crate::container::{self, ContainerScan};
use crate::history_records::AsmHistory;
use crate::loss::F3dLossCode;
use crate::records::feature::scope::DesignParameterScope;

// resource-cap: MAX_HISTORY_BODIES = 4
const MAX_HISTORY_BODIES: usize = 64;
// resource-cap: MAX_HISTORY_BODY_WORK = 4
const MAX_HISTORY_BODY_WORK: usize = 1 << 21;

/// A body slot of the history state that a feature results in.
struct Want<'a> {
    feature: &'a FeatureId,
    state: i64,
    slot: i64,
}

#[derive(Clone, Copy)]
pub(crate) struct Inputs<'a> {
    pub(crate) features: &'a [Feature],
    pub(crate) scopes: &'a [DesignParameterScope],
    pub(crate) histories: &'a [AsmHistory],
    pub(crate) bindings: &'a HashMap<String, String>,
    pub(crate) primary_brep: Option<&'a str>,
}

/// Captures the result body of each Derived Base scope whose body decodes at
/// the scope's own history state.
pub(crate) fn derived_base_snapshots(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    scopes: &mut [DesignParameterScope],
    histories: &[AsmHistory],
    bindings: &[crate::records::bodies::DesignBodyBinding],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    use crate::records::feature::derived_base::DesignDerivedBaseSnapshot;

    let work = WorkBudget::new(MAX_HISTORY_BODY_WORK);
    let mut kinds = Vec::new();
    for scope in scopes {
        let Some(source) = scope.derived_base_source.as_ref() else {
            continue;
        };
        let Some(stream) = crate::ids::native_stream(&scope.id) else {
            continue;
        };
        let unique_binding = |suffix| {
            let mut matches = bindings.iter().filter(|binding| {
                crate::ids::native_stream(binding.id()) == Some(stream)
                    && binding.entity_suffix == suffix
            });
            let first = matches.next()?;
            matches.next().is_none().then_some(first)
        };
        let (Some(_), Some(result)) = (
            unique_binding(source.source_body.value),
            unique_binding(source.result_body.value),
        ) else {
            continue;
        };
        if !result.history_only || result.pair_count() != 1 {
            continue;
        }
        let Some(blob) = result.blob_name().strip_prefix("BREP.") else {
            continue;
        };
        let mut matching = histories.iter().filter(|history| {
            super::face_resolution::historical_brep_source(&history.id) == Some(blob)
        });
        let Some(history) = matching.next() else {
            continue;
        };
        if matching.next().is_some() {
            continue;
        }
        let (Some(current), Some(previous)) =
            (scope.history_state_id(), scope.previous_history_state_id())
        else {
            continue;
        };
        let Some((_, state, _)) = super::history_states::unique_history_state_pair(
            std::slice::from_ref(history),
            current,
            previous,
        ) else {
            continue;
        };
        let Some(topology) = history.topology(state) else {
            continue;
        };
        let [slot] = topology.bodies.as_slice() else {
            continue;
        };
        let slot = *slot;
        let Some(facts) = container::history_breps(scan).find(|facts| {
            history.id.starts_with(&crate::ids::native_scoped_id(
                &facts.name,
                "asm-history",
                "",
            ))
        }) else {
            continue;
        };
        let bytes = scan.entry_bytes(&facts.name)?;
        let feature = crate::ids::neutral_feature_id(scope);
        let read = kinds.len();
        read_kinds(
            ctx,
            bytes,
            history,
            &[Want {
                feature: &feature,
                state: current,
                slot,
            }],
            &mut kinds,
            &work,
            losses,
        )?;
        if kinds.len() > read {
            if let Some(source) = &mut scope.derived_base_source {
                source.snapshot = Some(DesignDerivedBaseSnapshot { body_slot: slot });
            }
        }
    }
    Ok(())
}

/// Wants for the output bodies of `feature` at its own result state.
fn result_state_wants<'a>(
    feature: &'a Feature,
    bodies: impl Iterator<Item = &'a cadmpeg_ir::ids::BodyId> + Clone,
    inputs: Inputs<'a>,
) -> Option<(usize, Vec<Want<'a>>)> {
    let Inputs {
        scopes,
        histories,
        bindings,
        primary_brep,
        ..
    } = inputs;
    let current = feature
        .native_ref
        .as_deref()
        .and_then(|id| scopes.iter().find(|scope| scope.id == id))
        .and_then(DesignParameterScope::history_state_id)?;
    let bound = feature
        .native_ref
        .as_deref()
        .and_then(|id| bindings.get(id))
        .map(String::as_str);
    let output_bound = output_history(
        bodies.clone().map(cadmpeg_ir::ids::BodyId::as_str),
        histories,
        primary_brep,
    );
    let bound = bound.or(output_bound)?;
    let mut matches = histories
        .iter()
        .enumerate()
        .filter(|(_, history)| history.id == bound);
    let (history_index, history) = matches.next()?;
    if matches.next().is_some()
        || history
            .states()
            .iter()
            .filter(|state| state.state_id == current)
            .count()
            != 1
    {
        return None;
    }
    let wants = bodies
        .filter_map(|body| {
            Some(Want {
                feature: &feature.id,
                state: current,
                slot: super::body_closures::stable_ref(body.as_str())?,
            })
        })
        .collect();
    Some((history_index, wants))
}

/// Kinds of the output bodies of each projected Loft, decoded at the Loft's own
/// history state. A Loft is absent when any of its output bodies does not
/// decode at that state.
pub(crate) fn loft_result_kinds(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    inputs: Inputs<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> HashMap<cadmpeg_ir::design::ids::FeatureId, Vec<cadmpeg_ir::topology::BodyKind>> {
    let mut wants = BTreeMap::<usize, Vec<Want<'_>>>::new();
    let mut expected = HashMap::new();
    for feature in inputs.features {
        if !matches!(
            feature.evaluation.definition(),
            FeatureDefinition::Operation(FeatureOperation::Loft { .. })
        ) {
            continue;
        }
        let outputs = feature.evaluation.outputs();
        if outputs.is_empty() {
            continue;
        }
        let Some((history_index, feature_wants)) =
            result_state_wants(feature, outputs.iter(), inputs)
        else {
            continue;
        };
        if feature_wants.len() != outputs.len() {
            continue;
        }
        expected.insert(&feature.id, outputs.len());
        wants
            .entry(history_index)
            .or_default()
            .extend(feature_wants);
    }
    if wants.is_empty() {
        return HashMap::new();
    }
    let work = WorkBudget::new(MAX_HISTORY_BODY_WORK);
    let mut discarded = Vec::new();
    let result = ctx.scratch(scan.source_image.len(), |scratch| {
        let mut read = Vec::new();
        #[cfg(test)]
        if INJECTED_LOFT_PASS_REFUSAL.with(std::cell::Cell::take) {
            let limit = scratch.policy().limits.max_entities;
            scratch.charge_entities(limit.saturating_add(1), "injected Loft pass charge")?;
        }
        for (&index, wants) in &wants {
            let history = &inputs.histories[index];
            let Some(facts) = container::history_breps(scan).find(|facts| {
                history.id.starts_with(&crate::ids::native_scoped_id(
                    &facts.name,
                    "asm-history",
                    "",
                ))
            }) else {
                continue;
            };
            let bytes = scan.entry_bytes(&facts.name)?;
            read_kinds(
                scratch,
                bytes,
                history,
                wants,
                &mut read,
                &work,
                &mut discarded,
            )?;
        }
        let mut kinds = HashMap::<_, Vec<_>>::new();
        for (feature, kind) in read {
            kinds.entry(feature).or_default().push(kind);
        }
        kinds.retain(|feature, kinds| expected.get(feature) == Some(&kinds.len()));
        Ok(kinds)
    });
    let bounded = F3dLossCode::FeatureHistoryBodyBounded.kind();
    losses.extend(discarded.into_iter().filter(|loss| loss.code == bounded));
    let limit = match result {
        Ok(Ok(kinds)) => return kinds,
        Ok(Err(limit)) | Err(CodecError::ResourceLimit(limit)) => limit,
        Err(_) => return HashMap::new(),
    };
    let mut refused = expected.keys().collect::<Vec<_>>();
    refused.sort();
    losses.extend(refused.into_iter().map(|feature| {
        F3dLossCode::FeatureHistoryBodyBounded.note(format!(
            "{feature} output bodies at its own history state exceed the Loft pass budget: {}",
            CodecError::ResourceLimit(limit)
        ))
    }));
    HashMap::new()
}

#[cfg(test)]
thread_local! {
    static INJECTED_LOFT_PASS_REFUSAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn inject_loft_pass_refusal() {
    INJECTED_LOFT_PASS_REFUSAL.with(|slot| slot.set(true));
}

pub(super) fn output_history<'a>(
    bodies: impl Iterator<Item = &'a str>,
    histories: &'a [AsmHistory],
    primary_brep: Option<&str>,
) -> Option<&'a str> {
    let mut source = None;
    for body in bodies {
        let candidate = if body.starts_with("f3d:brep:entity#") {
            primary_brep?.rsplit('/').next()?.strip_prefix("BREP.")?
        } else {
            body.strip_prefix("f3d:brep/")?.split_once('/')?.0
        };
        if source.is_some_and(|source| source != candidate) {
            return None;
        }
        source = Some(candidate);
    }
    let source = source?;
    let mut matches = histories.iter().filter(|history| {
        super::face_resolution::historical_brep_source(&history.id) == Some(source)
    });
    let history = matches.next()?;
    matches.next().is_none().then_some(history.id.as_str())
}

/// Adds to `kinds` the feature and kind of each body of `wants` that decodes
/// at its state of `history`.
fn read_kinds(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    history: &AsmHistory,
    wants: &[Want<'_>],
    kinds: &mut Vec<(FeatureId, BodyKind)>,
    work: &WorkBudget,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let Some(header) = cadmpeg_asm::asm_header::parse(bytes) else {
        return Ok(());
    };
    let states = history.states();
    let mut archive = None;
    let mut archive_attempted = false;
    let mut archive_refusal = None;
    let Some(active_count) = super::archived_active_record_count(states)?
        .or_else(|| super::insert_only_active_record_count(states))
        .and_then(|count| i64::try_from(count).ok())
    else {
        return Ok(());
    };
    let archived_ids = states
        .iter()
        .flat_map(|state| &state.records)
        .filter_map(|record| record.revision_id)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let cached = history.cached_record_archive();
    let mut subtypes_charged = false;
    let mut subtypes = None;
    let mut failure = None;
    super::walk_entity_versions_hashed(
        states,
        active_count,
        &archived_ids,
        |state_index, versions| {
            if failure.is_some() {
                return;
            }
            let state_id = states[state_index].state_id;
            for want in wants.iter().filter(|want| want.state == state_id) {
                if cached.is_none() && !archive_attempted {
                    archive_attempted = true;
                    match ctx.scratch(bytes.len(), |scratch| {
                        super::decode_record_archive(scratch, states, bytes, header.width)
                    }) {
                        Ok(Ok(records)) => archive = records,
                        Ok(Err(limit)) => archive_refusal = Some(limit),
                        Err(error) => {
                            failure = Some(error);
                            break;
                        }
                    }
                }
                if let Some(limit) = archive_refusal {
                    losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                        "{} state {state_id} record archive: {}",
                        want.feature,
                        CodecError::ResourceLimit(limit)
                    )));
                    continue;
                }
                let archive_ref = cached.map(|c| &c.archive).or(archive.as_ref());
                let Some(archive) = archive_ref else {
                    continue;
                };
                if kinds.len() >= MAX_HISTORY_BODIES
                    || !work.charge_by(work_units(versions.len()))
                    || (!subtypes_charged && !work.charge_by(work_units(archive.len())))
                {
                    losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                        "{} body slot {} state {state_id} exceeds the history body cap",
                        want.feature, want.slot
                    )));
                    continue;
                }
                subtypes_charged = true;
                let subtypes = match cached {
                    Some(cached) => &cached.subtypes,
                    None => subtypes.get_or_insert_with(|| {
                        archive_subtypes(archive, header.metadata.save_format_version)
                    }),
                };
                match read_kind(
                    ctx,
                    (archive, versions),
                    (&header.metadata, subtypes, bytes.len()),
                    want.slot,
                ) {
                    Ok(Ok(kind)) => kinds.push((want.feature.clone(), kind)),
                    Ok(Err(Unbuilt::Undecoded)) => {
                        losses.push(F3dLossCode::FeatureHistoryBodyUndecoded.note(format!(
                            "{} body slot {} state {state_id} has an incomplete or invalid geometry closure",
                            want.feature, want.slot
                        )));
                    }
                    Ok(Err(Unbuilt::Bounded(limit))) => {
                        losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                            "{} body slot {} state {state_id}: {}",
                            want.feature,
                            want.slot,
                            CodecError::ResourceLimit(limit)
                        )));
                    }
                    Err(error) => failure = Some(error),
                }
            }
        },
    );
    if let Some(error) = failure {
        return Err(error);
    }
    Ok(())
}

pub(super) fn archive_subtypes(
    archive: &super::HistoricalRecordArchive,
    version: Option<u32>,
) -> cadmpeg_asm::nurbs::toks::SubtypeTable {
    let mut records = archive.values().collect::<Vec<_>>();
    records.sort_by_key(|record| record.offset);
    cadmpeg_asm::nurbs::toks::SubtypeTable::from_record_refs(&records)
        .with_save_format_version(version)
}

/// Materialize the sorted full record table from a hashed slot-to-revision map.
pub(super) fn materialize_hashed_table(
    versions: &super::binding::FastMap<i64, i64>,
    archive: &super::HistoricalRecordArchive,
) -> Option<Vec<cadmpeg_asm::sab::Record>> {
    if versions.is_empty() {
        return None;
    }
    let mut pairs: Vec<(i64, i64)> = versions.iter().map(|(&slot, &rev)| (slot, rev)).collect();
    pairs.sort_unstable_by_key(|&(slot, _)| slot);
    let mut records = Vec::with_capacity(pairs.len());
    for (slot, rev) in pairs {
        let record = archive.get(&rev)?;
        if i64::try_from(record.index).ok() != Some(slot) {
            return None;
        }
        for token in record.tokens.iter() {
            let cadmpeg_asm::sab::Token::Ref(reference) = token else {
                continue;
            };
            if *reference >= 0 && !versions.contains_key(reference) {
                return None;
            }
        }
        records.push(record.clone());
    }
    Some(records)
}

/// Extract the closed subset of live records reachable from `body_slot`
/// (plus `asmheader` at slot 0 when present) so decoding one history body
/// avoids decoding every other body in the state.
fn body_record_closure(
    versions: &super::binding::FastMap<i64, i64>,
    archive: &super::HistoricalRecordArchive,
    body_slot: i64,
) -> Option<Vec<cadmpeg_asm::sab::Record>> {
    use cadmpeg_asm::brep::attributes::attribute_owner;
    use cadmpeg_asm::sab::Token;

    if versions.is_empty() {
        return None;
    }
    let body_rev = versions.get(&body_slot)?;
    let body_rec = archive.get(body_rev)?;
    if body_rec.head() != "body" {
        return None;
    }

    let mut incoming_containers: super::binding::FastMap<i64, Vec<i64>> =
        super::binding::FastMap::default();
    let mut incoming_attribs: super::binding::FastMap<i64, Vec<i64>> =
        super::binding::FastMap::default();
    for (&slot, rev) in versions {
        let record = archive.get(rev)?;
        if i64::try_from(record.index).ok() != Some(slot) {
            return None;
        }
        for token in record.tokens.iter() {
            let Token::Ref(reference) = token else {
                continue;
            };
            if *reference >= 0 && !versions.contains_key(reference) {
                return None;
            }
        }
        match record.head() {
            "lump" | "region" => {
                if let Some(owner) = record.ref_at(5) {
                    incoming_containers.entry(owner).or_default().push(slot);
                }
            }
            "shell" => {
                if let Some(owner) = record.ref_at(7) {
                    incoming_containers.entry(owner).or_default().push(slot);
                }
            }
            "subshell" => {
                if let Some(owner) = record.ref_at(3) {
                    incoming_containers.entry(owner).or_default().push(slot);
                }
            }
            _ => {}
        }
        if record.name.ends_with("-attrib") {
            if let Some(owner) = attribute_owner(record) {
                incoming_attribs.entry(owner).or_default().push(slot);
            }
        }
    }

    let mut visited: super::binding::FastSet<i64> = super::binding::FastSet::default();
    let mut queue: Vec<i64> = vec![body_slot];
    if let Some(rev0) = versions.get(&0) {
        if archive
            .get(rev0)
            .is_some_and(|rec| rec.head() == "asmheader")
        {
            visited.insert(0);
        }
    }
    while let Some(slot) = queue.pop() {
        if !visited.insert(slot) {
            continue;
        }
        let Some(record) = versions.get(&slot).and_then(|rev| archive.get(rev)) else {
            continue;
        };
        if slot != body_slot && record.head() == "body" {
            visited.remove(&slot);
            continue;
        }
        for token in record.tokens.iter() {
            if let Token::Ref(target) = *token {
                if target >= 0 && !visited.contains(&target) {
                    queue.push(target);
                }
            }
        }
        if let Some(children) = incoming_containers.get(&slot) {
            for &child in children {
                if !visited.contains(&child) {
                    queue.push(child);
                }
            }
        }
        if let Some(attribs) = incoming_attribs.get(&slot) {
            for &attrib in attribs {
                if !visited.contains(&attrib) {
                    queue.push(attrib);
                }
            }
        }
    }

    let mut slots: Vec<i64> = visited.into_iter().collect();
    slots.sort_unstable();
    let mut records = Vec::with_capacity(slots.len());
    for slot in slots {
        let rev = versions.get(&slot)?;
        let record = archive.get(rev)?;
        if i64::try_from(record.index).ok() != Some(slot) {
            return None;
        }
        records.push(record.clone());
    }
    Some(records)
}

/// The kind of the body at `slot`, when its records are closed and their
/// topology is valid.
fn read_kind(
    ctx: &DecodeContext<'_>,
    (archive, versions): (
        &super::HistoricalRecordArchive,
        &super::binding::FastMap<i64, i64>,
    ),
    tables: (
        &cadmpeg_asm::kernel_header::KernelHeader,
        &cadmpeg_asm::nurbs::toks::SubtypeTable,
        usize,
    ),
    slot: i64,
) -> Result<Result<BodyKind, Unbuilt>, CodecError> {
    let decode_table = |table: &[cadmpeg_asm::sab::Record]| {
        ctx.scratch(tables.2, |scratch| {
            let brep = match cadmpeg_asm::brep::inspect_with_table(
                scratch,
                table,
                (Some(tables.0), tables.1),
                "f3d:history",
                crate::ids::ID_FORMAT,
            ) {
                Ok(brep) => brep,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => return Ok(None),
            };
            let Some(body) = brep
                .bodies
                .iter()
                .find(|body| super::body_closures::stable_ref(body.id.as_str()) == Some(slot))
                .map(|body| body.id.clone())
            else {
                return Ok(None);
            };
            let graph = cadmpeg_asm::brep::transfer::transfer_inspection(scratch, brep)?;
            match extract(scratch, &graph.geometry, body.as_str())? {
                Extract::Nest(topology) => Ok(Some(topology)),
                Extract::Absent | Extract::NotClosed => Ok(None),
            }
        })
        .map(|decoded| decoded.map_err(Unbuilt::Bounded))
    };
    let decoded = match body_record_closure(versions, archive, slot) {
        Some(subset) => decode_table(&subset)?,
        None => Ok(None),
    };
    let decoded = match decoded {
        Ok(None) => match materialize_hashed_table(versions, archive) {
            Some(table) => decode_table(&table)?,
            None => Ok(None),
        },
        decoded => decoded,
    };
    let topology = match decoded {
        Ok(Some(topology)) => topology,
        Ok(None) => return Ok(Err(Unbuilt::Undecoded)),
        Err(unbuilt) => return Ok(Err(unbuilt)),
    };
    Ok(ctx
        .scratch(tables.2, |scratch| {
            let kind = topology.bodies.first().map(|body| body.kind);
            let valid = cadmpeg_ir::admit_closed_topology(scratch, *topology)?;
            Ok(kind.filter(|_| valid).ok_or(Unbuilt::Undecoded))
        })?
        .unwrap_or_else(|limit| Err(Unbuilt::Bounded(limit))))
}

/// Why a requested body was not read.
enum Unbuilt {
    /// The state does not decode, or its body is not closed.
    Undecoded,
    /// The decode of the state reached a resource limit.
    Bounded(ResourceLimit),
}

enum Extract {
    Nest(Box<Topology>),
    Absent,
    NotClosed,
}

#[derive(Clone, Copy)]
enum Record<'a> {
    Body(&'a cadmpeg_ir::topology::Body),
    Region(&'a cadmpeg_ir::topology::Region),
    Shell(&'a cadmpeg_ir::topology::Shell),
    Face(&'a cadmpeg_ir::topology::Face),
    Loop(&'a cadmpeg_ir::topology::Loop),
    Coedge(&'a cadmpeg_ir::topology::Coedge),
    Edge(&'a cadmpeg_ir::topology::Edge),
    Vertex(&'a cadmpeg_ir::topology::Vertex),
    Surface,
    Curve,
    Pcurve(&'a cadmpeg_ir::geometry::pcurve::Pcurve),
    Point(&'a cadmpeg_ir::topology::Point),
}
impl Record<'_> {
    fn references(
        self,
        ctx: &DecodeContext<'_>,
        visitor: &mut dyn FnMut(&str) -> Result<(), CodecError>,
    ) -> Result<(), CodecError> {
        match self {
            // A carrier names a procedural construction or a source object at
            // most; the nest keeps its solved geometry only.
            Self::Surface | Self::Curve => Ok(()),
            Self::Body(record) => record.visit_references(ctx, visitor),
            Self::Region(record) => record.visit_references(ctx, visitor),
            Self::Shell(record) => record.visit_references(ctx, visitor),
            Self::Face(record) => record.visit_references(ctx, visitor),
            Self::Loop(record) => record.visit_references(ctx, visitor),
            Self::Coedge(record) => record.visit_references(ctx, visitor),
            Self::Edge(record) => record.visit_references(ctx, visitor),
            Self::Vertex(record) => record.visit_references(ctx, visitor),
            Self::Pcurve(record) => record.visit_references(ctx, visitor),
            Self::Point(record) => record.visit_references(ctx, visitor),
        }
    }
}

fn reach<'a>(
    ctx: &DecodeContext<'_>,
    geometry: &'a Topology,
    body: &str,
) -> Result<(HashSet<&'a str>, usize), CodecError> {
    let mut table = HashMap::<&str, Record<'_>>::new();
    macro_rules! index {
        ($arena:ident, $variant:ident) => {
            for record in &geometry.$arena {
                table.insert(record.identity(), Record::$variant(record));
            }
        };
    }
    index!(bodies, Body);
    index!(regions, Region);
    index!(shells, Shell);
    index!(faces, Face);
    index!(loops, Loop);
    index!(coedges, Coedge);
    index!(edges, Edge);
    index!(vertices, Vertex);
    for record in &geometry.surfaces {
        table.insert(record.identity(), Record::Surface);
    }
    for record in &geometry.curves {
        table.insert(record.identity(), Record::Curve);
    }
    index!(pcurves, Pcurve);
    index!(points, Point);
    let Some((&start, _)) = table.get_key_value(body) else {
        return Ok((HashSet::new(), 0));
    };
    let mut children = HashMap::<&str, Vec<&str>>::new();
    for region in &geometry.regions {
        children
            .entry(region.body.as_str())
            .or_default()
            .push(region.id.as_str());
    }
    for shell in &geometry.shells {
        children
            .entry(shell.region.as_str())
            .or_default()
            .push(shell.id.as_str());
    }
    for face in &geometry.faces {
        children
            .entry(face.shell.as_str())
            .or_default()
            .push(face.id.as_str());
    }
    let mut seen = HashSet::from([start]);
    let mut queue = VecDeque::from([start]);
    let mut missing = 0;
    while let Some(id) = queue.pop_front() {
        for &child in children.get(id).into_iter().flatten() {
            if seen.insert(child) {
                queue.push_back(child);
            }
        }
        let Some(record) = table.get(id).copied() else {
            continue;
        };
        let mut targets = Vec::new();
        record.references(ctx, &mut |target| {
            targets.push(target.to_owned());
            Ok(())
        })?;
        for target in targets {
            match table.get_key_value(target.as_str()) {
                Some((&key, _)) => {
                    if seen.insert(key) {
                        queue.push_back(key);
                    }
                }
                None => missing += 1,
            }
        }
    }
    Ok((seen, missing))
}

fn retain<T: EntitySchema + Clone>(records: &[T], reached: &HashSet<&str>) -> Vec<T> {
    records
        .iter()
        .filter(|record| reached.contains(record.identity()))
        .cloned()
        .collect()
}

fn solve(topology: &mut Topology) -> bool {
    for surface in &mut topology.surfaces {
        surface.source_object = None;
        if let SurfaceGeometry::Procedural { cache, .. } = &mut surface.geometry {
            let Some(cache) = cache.take() else {
                return false;
            };
            surface.geometry = SurfaceGeometry::Solved(cache);
        }
        if matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
        ) {
            return false;
        }
    }
    for curve in &mut topology.curves {
        curve.source_object = None;
        if let CurveGeometry::Procedural { cache, .. } = &mut curve.geometry {
            let Some(cache) = cache.take() else {
                return false;
            };
            curve.geometry = CurveGeometry::Solved(cache);
        }
        if matches!(
            curve.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. })
        ) {
            return false;
        }
    }
    true
}

fn escapes(ctx: &DecodeContext<'_>, topology: &Topology) -> Result<bool, CodecError> {
    let mut inside = HashSet::<&str>::new();
    macro_rules! collect {
        ($($arena:ident),*) => {$(
            for record in &topology.$arena {
                inside.insert(record.identity());
            }
        )*};
    }
    collect!(
        bodies, regions, shells, faces, loops, coedges, edges, vertices, surfaces, curves, pcurves,
        points
    );
    let mut escaped = false;
    macro_rules! visit {
        ($($arena:ident),*) => {$(
            for record in &topology.$arena {
                record.visit_references(ctx, &mut |target| {
                    escaped |= !inside.contains(target);
                    Ok(())
                })?;
            }
        )*};
    }
    visit!(
        bodies, regions, shells, faces, loops, coedges, edges, vertices, surfaces, curves, pcurves,
        points
    );
    Ok(escaped)
}

fn extract(
    ctx: &DecodeContext<'_>,
    geometry: &Topology,
    body: &str,
) -> Result<Extract, CodecError> {
    let (reached, missing) = reach(ctx, geometry, body)?;
    let Some(root) = geometry
        .bodies
        .iter()
        .find(|candidate| candidate.id.as_str() == body)
    else {
        return Ok(Extract::Absent);
    };
    let mut topology = Topology {
        bodies: vec![root.clone()],
        ..Topology::default()
    };
    topology.regions = retain(&geometry.regions, &reached);
    topology.shells = retain(&geometry.shells, &reached);
    topology.faces = retain(&geometry.faces, &reached);
    topology.loops = retain(&geometry.loops, &reached);
    topology.coedges = retain(&geometry.coedges, &reached);
    topology.edges = retain(&geometry.edges, &reached);
    topology.vertices = retain(&geometry.vertices, &reached);
    topology.surfaces = retain(&geometry.surfaces, &reached);
    topology.curves = retain(&geometry.curves, &reached);
    topology.pcurves = retain(&geometry.pcurves, &reached);
    topology.points = retain(&geometry.points, &reached);
    if !solve(&mut topology) {
        return Ok(Extract::Absent);
    }
    if missing != 0 || escapes(ctx, &topology)? {
        return Ok(Extract::NotClosed);
    }
    Ok(Extract::Nest(Box::new(topology)))
}

#[cfg(test)]
mod tests;
