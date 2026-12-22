// SPDX-License-Identifier: Apache-2.0
//! The kinds of the bodies that features result in, read at the history
//! states of those features.

use std::collections::{HashMap, HashSet, VecDeque};

use cadmpeg_core::decode::{work_units, DecodeContext, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::BodyKind;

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

    /// The scopes whose bodies one history holds.
    struct Reads<'a> {
        history: &'a AsmHistory,
        entry: &'a str,
        /// The position of each scope with its feature, state and body slot.
        scopes: Vec<(usize, FeatureId, i64, i64)>,
    }

    if !scopes
        .iter()
        .any(|scope| scope.derived_base_source.is_some())
    {
        return Ok(());
    }
    let mut by_suffix = std::collections::HashMap::new();
    for binding in bindings {
        if let Some(stream) = crate::ids::native_stream(binding.id()) {
            by_suffix
                .entry((stream, binding.entity_suffix))
                .and_modify(|entry| *entry = None)
                .or_insert(Some(binding));
        }
    }
    let mut by_blob = std::collections::HashMap::new();
    for history in histories {
        if let Some(blob) = super::face_resolution::historical_brep_source(&history.id) {
            by_blob
                .entry(blob)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(history));
        }
    }
    let mut reads = Vec::<Reads<'_>>::new();
    let mut reads_of_blob = HashMap::new();
    for (position, scope) in scopes.iter().enumerate() {
        let Some(source) = scope.derived_base_source.as_ref() else {
            continue;
        };
        let Some(stream) = crate::ids::native_stream(&scope.id) else {
            continue;
        };
        let unique_binding = |suffix| by_suffix.get(&(stream, suffix)).copied().flatten();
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
        let Some(&Some(history)) = by_blob.get(blob) else {
            continue;
        };
        let (Some(current), Some(previous)) =
            (scope.history_state_id(), scope.previous_history_state_id())
        else {
            continue;
        };
        let Some((_, state, _)) = crate::history_records::states::unique_history_state_pair(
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
        let read = *reads_of_blob.entry(blob).or_insert_with(|| {
            let facts = container::history_breps(scan).find(|facts| {
                history.id.starts_with(&crate::ids::native_scoped_id(
                    &facts.name,
                    "asm-history",
                    "",
                ))
            })?;
            reads.push(Reads {
                history,
                entry: &facts.name,
                scopes: Vec::new(),
            });
            Some(reads.len() - 1)
        });
        if let Some(read) = read {
            reads[read].scopes.push((
                position,
                crate::record_ids::neutral_feature_id(scope),
                current,
                *slot,
            ));
        }
    }
    let work = WorkBudget::new(MAX_HISTORY_BODY_WORK);
    let mut kinds = Vec::new();
    for read in &reads {
        let wants = read
            .scopes
            .iter()
            .map(|(_, feature, state, slot)| Want {
                feature,
                state: *state,
                slot: *slot,
            })
            .collect::<Vec<_>>();
        let decoded = scan.with_entry_bytes(read.entry, |bytes| {
            read_kinds(ctx, bytes, read.history, &wants, &mut kinds, &work, losses)
        })?;
        for want in decoded {
            let (position, _, _, body_slot) = read.scopes[want];
            if let Some(source) = &mut scopes[position].derived_base_source {
                source.snapshot = Some(DesignDerivedBaseSnapshot { body_slot });
            }
        }
    }
    Ok(())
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
/// at its state of `history`. Returns the positions of those wants.
fn read_kinds(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    history: &AsmHistory,
    wants: &[Want<'_>],
    kinds: &mut Vec<(FeatureId, BodyKind)>,
    work: &WorkBudget,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<usize>, CodecError> {
    let mut decoded = Vec::new();
    let Some(header) = cadmpeg_asm::asm_header::parse(bytes) else {
        return Ok(decoded);
    };
    let states = history.states();
    let Some(cached) = history.cached_record_archive() else {
        return Ok(decoded);
    };
    let archive = &cached.archive;
    let mut wants_of_state = HashMap::<_, Vec<_>>::new();
    for (position, want) in wants.iter().enumerate() {
        wants_of_state
            .entry(want.state)
            .or_default()
            .push((position, want));
    }
    let mut subtypes_charged = false;
    let mut failure = None;
    cadmpeg_asm::history::walk_entity_versions_hashed::<
        crate::history_records::fast_map::FastBuildHasher,
    >(
        &history.changes,
        cached.active_count,
        &cached.archived_ids,
        |state_index, versions| {
            if failure.is_some() {
                return;
            }
            let state_id = states[state_index].state_id;
            for &(position, want) in wants_of_state.get(&state_id).into_iter().flatten() {
                if kinds.len() >= MAX_HISTORY_BODIES
                    || !work.charge_by(work_units(versions.len()))
                    || (!subtypes_charged && !work.charge_by(work_units(archive.0.len())))
                {
                    losses.push(F3dLossCode::FeatureHistoryBodyBounded.note(format!(
                        "{} body slot {} state {state_id} exceeds the history body cap",
                        want.feature, want.slot
                    )));
                    continue;
                }
                subtypes_charged = true;
                match read_kind(
                    ctx,
                    (archive, versions),
                    (&header.metadata, &cached.subtypes, bytes.len()),
                    want.slot,
                ) {
                    Ok(Ok(kind)) => {
                        kinds.push((want.feature.clone(), kind));
                        decoded.push(position);
                    }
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
    failure.map_or(Ok(decoded), Err)
}

#[cfg(test)]
pub(super) fn archive_subtypes(
    archive: &crate::history_records::archive::HistoricalRecordArchive,
    version: Option<u32>,
) -> cadmpeg_asm::nurbs::toks::SubtypeTable {
    let mut records = archive.values().collect::<Vec<_>>();
    records.sort_by_key(|record| record.offset);
    cadmpeg_asm::nurbs::toks::SubtypeTable::from_record_refs(&records)
        .with_save_format_version(version)
}

/// Materialize the sorted full record table from a hashed slot-to-revision map.
pub(super) fn materialize_hashed_table<'a>(
    versions: &crate::history_records::fast_map::FastMap<i64, i64>,
    archive: &'a crate::history_records::archive::HistoricalRecordArchive,
) -> Option<Vec<&'a cadmpeg_asm::sab::Record>> {
    if versions.is_empty() {
        return None;
    }
    let mut pairs: Vec<(i64, i64)> = versions.iter().map(|(&slot, &rev)| (slot, rev)).collect();
    pairs.sort_unstable_by_key(|&(slot, _)| slot);
    let mut records = Vec::with_capacity(pairs.len());
    for (slot, rev) in pairs {
        let record = archive.get(rev)?;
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
        records.push(record);
    }
    Some(records)
}

/// Extract the closed subset of live records reachable from `body_slot`
/// (plus `asmheader` at slot 0 when present) so decoding one history body
/// avoids decoding every other body in the state.
fn body_record_closure<'a>(
    versions: &crate::history_records::fast_map::FastMap<i64, i64>,
    archive: &'a crate::history_records::archive::HistoricalRecordArchive,
    body_slot: i64,
) -> Option<Vec<&'a cadmpeg_asm::sab::Record>> {
    use cadmpeg_asm::brep::attributes::attribute_owner;
    use cadmpeg_asm::sab::Token;

    if versions.is_empty() {
        return None;
    }
    let body_rev = versions.get(&body_slot)?;
    let body_rec = archive.get(*body_rev)?;
    if body_rec.head() != "body" {
        return None;
    }

    let mut incoming_containers: crate::history_records::fast_map::FastMap<i64, Vec<i64>> =
        crate::history_records::fast_map::FastMap::default();
    let mut incoming_attribs: crate::history_records::fast_map::FastMap<i64, Vec<i64>> =
        crate::history_records::fast_map::FastMap::default();
    for (&slot, rev) in versions {
        let record = archive.get(*rev)?;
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

    let mut visited: crate::history_records::fast_map::FastSet<i64> =
        crate::history_records::fast_map::FastSet::default();
    let mut queue: Vec<i64> = vec![body_slot];
    if let Some(rev0) = versions.get(&0) {
        if archive
            .get(*rev0)
            .is_some_and(|rec| rec.head() == "asmheader")
        {
            visited.insert(0);
        }
    }
    while let Some(slot) = queue.pop() {
        if !visited.insert(slot) {
            continue;
        }
        let Some(record) = versions.get(&slot).and_then(|rev| archive.get(*rev)) else {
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
        let record = archive.get(*rev)?;
        if i64::try_from(record.index).ok() != Some(slot) {
            return None;
        }
        records.push(record);
    }
    Some(records)
}

/// The kind of the body at `slot`, when its records are closed and their
/// topology is valid.
fn read_kind(
    ctx: &DecodeContext<'_>,
    (archive, versions): (
        &crate::history_records::archive::HistoricalRecordArchive,
        &crate::history_records::fast_map::FastMap<i64, i64>,
    ),
    tables: (
        &cadmpeg_asm::kernel_header::KernelHeader,
        &cadmpeg_asm::nurbs::toks::SubtypeTable,
        usize,
    ),
    slot: i64,
) -> Result<Result<BodyKind, Unbuilt>, CodecError> {
    let decode_table = |table: &[&cadmpeg_asm::sab::Record]| {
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
