// SPDX-License-Identifier: Apache-2.0
//! History bodies of Base and Split features
//! ([spec §13.10](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md#1310-feature-history-states)).
//!
//! The body that a Base feature produces and the body that a Split feature
//! consumes exist only in an earlier history state of the active carrier. The
//! reader materializes that state, decodes it, and keeps the state together
//! with the id that the one body with the checked key has in it.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use cadmpeg_asm::brep::annotations::AnnotationRecord;
use cadmpeg_asm::brep::carriers::StreamCarriers;
use cadmpeg_asm::brep::inspect_with_source_carriers;
use cadmpeg_asm::brep::transfer::{transfer_inspection, InspectionGeometry};
use cadmpeg_asm::history::walk_entity_versions;
use cadmpeg_core::decode::{work_units, DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{BodyId, Identity};
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier};
use cadmpeg_ir::UnknownRecord;

use super::history_states::{
    creates_body, Binding, Closed, FeatureHistoryState, BASE_TAG, NATIVE_BASE_KIND, SPLIT_TAG,
};
use super::history_views::{stream_subtype_table, with_state_table, Decoded};
use crate::kernel::ActiveCarrier;

/// Cap of history bodies of one part. The states of one carrier stream share
/// the carriers they decode. The cap bounds how many bodies the part keeps.
// resource-cap: MAX_HISTORY_BODIES = 4
pub(crate) const MAX_HISTORY_BODIES: usize = 256;
/// Requests before this index charge [`MAX_HISTORY_BODY_WORK`]. A later
/// request charges [`MAX_HISTORY_BODY_EXTRA`], so it cannot take the records
/// of an earlier request.
const HISTORY_BODY_PRIORITY: usize = 64;
/// Cap of records materialized for the history bodies of one part that are
/// within [`HISTORY_BODY_PRIORITY`].
// resource-cap: MAX_HISTORY_BODY_WORK = 4
pub(crate) const MAX_HISTORY_BODY_WORK: usize = 1 << 21;
/// Cap of records materialized for history bodies past [`HISTORY_BODY_PRIORITY`].
// resource-cap: MAX_HISTORY_BODY_EXTRA = 4
const MAX_HISTORY_BODY_EXTRA: usize = 1 << 18;
/// One body that a history state holds for a feature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeldBody {
    pub(crate) id: Identity,
    pub(crate) feature: FeatureId,
    pub(crate) role: Role,
    /// The stored result key is absent from the selected state.
    pub(crate) result_key_absent: bool,
    /// The body's id in its state.
    pub(crate) slot: BodyId,
    /// Oldest-first ordinal of the state.
    pub(crate) ordinal: u32,
    /// Identifier that the source assigns to the state.
    pub(crate) identifier: i64,
    /// The feature's own record names the body as its result.
    pub(crate) stated: bool,
}

/// Which side of a feature holds the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// The body is the result of a Base feature, in the state after it.
    Base,
    /// The body is consumed by a Split feature, in the state before it.
    Split,
    /// The sole body of a naming-bound feature state.
    Result,
    /// The stored result wrapper selects the body key.
    LinkedResult,
}

/// One body to extract.
#[derive(Debug, Clone, Copy)]
struct Want {
    /// Ordinal of the request among all requests of the part.
    index: usize,
    /// Index of the feature record.
    record: usize,
    /// Oldest-first ordinal of the state that holds the body.
    ordinal: u32,
    /// State identifier of the `delta_state` header.
    state_id: i64,
    /// Body key.
    key: i64,
    role: Role,
    result_key_absent: bool,
    /// The feature's own record names the body as its result.
    stated: bool,
}

/// Counts of the bodies that were asked for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Outcome {
    /// Bound Base and Split features.
    pub(crate) requested: usize,
    /// Bodies held.
    pub(crate) built: usize,
    /// States that did not materialize or decode, or bodies absent from them.
    pub(crate) undecoded: usize,
    /// Bodies that are not closed manifold solids, by [`Open::slot`].
    pub(crate) open: [usize; 3],
    /// Bodies skipped under the body or work cap.
    pub(crate) bounded: usize,
    /// Decoded bodies whose Base or Split feature is not a projected feature.
    pub(crate) unlinked: usize,
}

/// The decoded geometry of a state, the source records it references, and
/// the helix records whose axis its decode states because they store the
/// zero vector.
#[derive(Debug, Default)]
pub(crate) struct StateRecords {
    pub(crate) geometry: Topology,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) provenance: Vec<AnnotationRecord>,
    pub(crate) helix_axes_assumed: usize,
}

/// The history bodies of a part.
#[derive(Debug, Default)]
pub(crate) struct Built {
    /// The admitted bodies, sorted by identity.
    pub(crate) held: Vec<HeldBody>,
    /// The states of the admitted bodies, by oldest-first ordinal.
    pub(crate) states: BTreeMap<u32, StateRecords>,
    /// The identity that each given-up body would have, and why the body was
    /// given up.
    pub(crate) unbuilt: Vec<(Identity, Unbuilt, String)>,
    /// Counts.
    pub(crate) outcome: Outcome,
}

/// Why a request gives no history body for a body that its state holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unbuilt {
    /// The carrier or the state did not materialize or decode.
    Undecoded,
    /// A carrier of the body has no solved form.
    Unsolved,
    /// The state has more than one body with the key.
    Ambiguous,
    /// The body is not a closed manifold solid.
    NotClosed(Open),
    /// The feature of the body is not a projected feature.
    Unlinked,
    /// The request reached the body cap, a work cap, or a decode resource limit.
    Bounded,
    /// A decode or admission limit refused this body.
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

/// What the retention of a body costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Extent {
    /// Records that the body reaches, the body included.
    records: usize,
    /// Bytes of the names of the body and its faces.
    name_bytes: usize,
}

/// Why a body is not a closed manifold solid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Open {
    /// A reference names no record of the state, or leads to another body.
    Reference,
    /// The body is not a solid body with faces.
    Kind,
    /// An edge with a carrier joins other than two coedges or one
    /// self-partnered coedge on an edge collapsed to a point. An edge
    /// collapses to a point when its vertices are the same and its curve is
    /// null or degenerate.
    Edge,
}

impl Open {
    const fn slot(self) -> usize {
        match self {
            Self::Reference => 0,
            Self::Kind => 1,
            Self::Edge => 2,
        }
    }
}

impl Outcome {
    /// Bodies that are not closed manifold solids.
    pub(crate) fn not_closed(&self) -> usize {
        self.open.iter().sum()
    }
}

fn wants(records: &[FeatureHistoryState], outcome: &mut Outcome) -> Vec<Want> {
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
        outcome.requested += 1;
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
    wants
}

fn result_requests(
    records: &[FeatureHistoryState],
    index: &super::history_states::StateIndex,
    requested: &mut Vec<Want>,
    outcome: &mut Outcome,
) {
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
        requested.push(Want {
            index: requested.len(),
            record,
            ordinal: after.ordinal,
            state_id: after.state_id,
            key,
            role,
            result_key_absent: role == Role::Result && row.body_key.is_some(),
            stated: role == Role::LinkedResult || row.result_key.is_some(),
        });
        outcome.requested += 1;
    }
}

/// Gives up the requests of `wants` past the body cap.
fn bound(
    mut wants: Vec<Want>,
    built: &mut Built,
    records: &[FeatureHistoryState],
) -> Result<Vec<Want>, CodecError> {
    for want in wants.split_off(wants.len().min(MAX_HISTORY_BODIES)) {
        built.outcome.bounded += 1;
        built.give_up(&want, Unbuilt::Bounded, records)?;
    }
    Ok(wants)
}

/// Materialize the states of the bound Base and Split features of `records`
/// and keep the bodies they name.
pub(crate) fn build(
    ctx: &DecodeContext<'_>,
    carrier: &ActiveCarrier<'_>,
    closed: &Closed<'_>,
    records: &[FeatureHistoryState],
    nodes: &[super::node::Node],
) -> Result<Built, CodecError> {
    let mut built = Built::default();
    let mut requested = wants(records, &mut built.outcome);
    result_requests(records, &closed.index, &mut requested, &mut built.outcome);
    let mut wants = bound(requested, &mut built, records)?;
    let Ok(header) = carrier.header.as_ref() else {
        built.outcome.undecoded += wants.len();
        for want in &wants {
            built.give_up(want, Unbuilt::Undecoded, records)?;
        }
        return Ok(built);
    };
    if wants.is_empty() {
        return Ok(built);
    }
    let Closed {
        views,
        archived_ids,
        active_count,
        ..
    } = closed;
    let state_count = views.len();
    let Some(archive) = closed.archive() else {
        built.outcome.undecoded += wants.len();
        for want in &wants {
            built.give_up(want, Unbuilt::Undecoded, records)?;
        }
        return Ok(built);
    };
    let head_work = WorkBudget::new(MAX_HISTORY_BODY_WORK);
    let extra_work = WorkBudget::new(MAX_HISTORY_BODY_EXTRA);
    let subtypes = stream_subtype_table(archive, header.metadata.save_format_version);
    let carriers = StreamCarriers::new(&subtypes);
    let mut by_ordinal = BTreeMap::<u32, Vec<usize>>::new();
    for (index, want) in wants.iter().enumerate() {
        by_ordinal.entry(want.ordinal).or_default().push(index);
    }
    let features = nodes
        .iter()
        .map(|node| (node.record.as_str(), &node.id))
        .collect::<HashMap<_, _>>();
    let mut visited = 0_usize;
    let mut failure = None;
    let mut handled = [false; MAX_HISTORY_BODIES];
    let bytes = carrier.bytes.window();
    let stream = carrier.record_stream();
    walk_entity_versions(views, *active_count, archived_ids, |slot, versions| {
        let visit = visited;
        visited += 1;
        let Some(ordinal) = state_count
            .checked_sub(visit + 1)
            .and_then(|ordinal| u32::try_from(ordinal).ok())
        else {
            return;
        };
        let Some(indices) = by_ordinal.get(&ordinal) else {
            return;
        };
        if failure.is_some() {
            return;
        }
        let mut visit = || -> Result<(), CodecError> {
            for &index in indices {
                wants[index].state_id = views[slot].state_id;
            }
            let refused = |why| indices.iter().map(|_| Err(why)).collect::<Vec<_>>();
            let priority = indices
                .iter()
                .any(|&index| wants[index].index < HISTORY_BODY_PRIORITY);
            let budget = if priority { &head_work } else { &extra_work };
            let (state, candidates) = if budget.charge_by(work_units(versions.len())) {
                match with_state_table(ctx, archive, versions, |state_ctx, table| {
                    let decoded = inspect_with_source_carriers(
                        state_ctx,
                        table,
                        bytes,
                        Some(&header.metadata),
                        &carriers,
                        &stream,
                        cadmpeg_asm::asm_format!("inventor"),
                    );
                    carriers.end_table();
                    let mut brep = decoded?;
                    let unknowns = std::mem::take(&mut brep.unknowns);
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
                            built.outcome.built += 1;
                            continue;
                        }
                    }
                    Ok(None) => {
                        built.outcome.undecoded += 1;
                        continue;
                    }
                    Err(why) => why,
                };
                match why {
                    Unbuilt::Bounded | Unbuilt::ResourceBounded(_) => built.outcome.bounded += 1,
                    Unbuilt::Undecoded | Unbuilt::Unsolved | Unbuilt::Ambiguous => {
                        built.outcome.undecoded += 1;
                    }
                    Unbuilt::NotClosed(open) => built.outcome.open[open.slot()] += 1,
                    Unbuilt::Unlinked => built.outcome.unlinked += 1,
                }
                built.give_up(want, why, records)?;
            }
            if let Some(state) = state.filter(|_| keep) {
                built.states.insert(ordinal, state);
            }
            Ok(())
        };
        failure = visit().err();
    });
    if let Some(error) = failure {
        return Err(error);
    }
    for (index, want) in wants.iter().enumerate() {
        if !handled[index] {
            built.outcome.undecoded += 1;
            built.give_up(want, Unbuilt::Undecoded, records)?;
        }
    }
    built.unbuilt.sort_by(|left, right| left.0.cmp(&right.0));
    built.held.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(built)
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

/// The identity of the history body of request `ordinal`.
fn history_body_id(ordinal: usize) -> Result<Identity, CodecError> {
    Identity::new(format!("inventor:history-body:nest#h{ordinal:04}"))
        .map_err(|error| CodecError::malformed(format_args!("{error}")))
}

/// One record of a decoded state, by identity.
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
    /// A carrier, which refers to no record of the state.
    Surface,
    /// A carrier, which refers to no record of the state.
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
            // most; the body needs its solved geometry only.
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

/// One index of a decoded state, shared by every body measured in that state.
struct BodyIndex<'a> {
    table: HashMap<&'a str, Record<'a>>,
    children: HashMap<&'a str, Vec<&'a str>>,
}

impl<'a> BodyIndex<'a> {
    fn new(geometry: &'a Topology) -> Self {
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
        Self { table, children }
    }
}

/// The records reachable from `body`, with the count of references that name
/// no record of the model.
fn reach<'a>(
    ctx: &DecodeContext<'_>,
    index: &BodyIndex<'a>,
    body: &str,
) -> Result<(HashSet<&'a str>, usize), CodecError> {
    let Some((&start, _)) = index.table.get_key_value(body) else {
        return Ok((HashSet::new(), 0));
    };
    let mut seen = HashSet::from([start]);
    let mut queue = VecDeque::from([start]);
    let mut missing = 0;
    while let Some(id) = queue.pop_front() {
        for &child in index.children.get(id).into_iter().flatten() {
            if seen.insert(child) {
                queue.push_back(child);
            }
        }
        let Some(record) = index.table.get(id).copied() else {
            continue;
        };
        let mut targets = Vec::new();
        record.references(ctx, &mut |target| {
            targets.push(target.to_owned());
            Ok(())
        })?;
        for target in targets {
            match index.table.get_key_value(target.as_str()) {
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

/// Whether the body is a solid body with faces whose every carried edge joins
/// exactly two coedges, or one coedge that is its own radial partner on an
/// edge collapsed to a point, apart from edges that have no carrier.
///
/// An edge collapses to a point when its start and end vertices are the same
/// and its curve is null or degenerate. A full-circle edge has a circle or
/// ellipse carrier, so one self-linked coedge on it does not close the body.
fn closed(
    body: &cadmpeg_ir::topology::Body,
    geometry: &Topology,
    reached: &HashSet<&str>,
) -> Result<(), Open> {
    let faces = || in_body(&geometry.faces, reached);
    if body.kind != BodyKind::Solid || faces().next().is_none() {
        return Err(Open::Kind);
    }
    let degenerate = degenerate_curves(geometry);
    let mut uses = HashMap::<&str, usize>::new();
    let mut self_partnered = HashSet::<&str>::new();
    for coedge in in_body(&geometry.coedges, reached) {
        *uses.entry(coedge.edge.as_str()).or_default() += 1;
        if coedge.radial_next == coedge.id {
            self_partnered.insert(coedge.edge.as_str());
        }
    }
    let sound = in_body(&geometry.edges, reached).all(|edge| {
        let count = uses.get(edge.id.as_str()).copied().unwrap_or(0);
        count == 2
            || (count < 2 && matches!(edge.carrier, EdgeCarrier::Free))
            || (count == 1
                && self_partnered.contains(edge.id.as_str())
                && collapsed_to_a_point(edge, &degenerate))
    });
    if sound {
        Ok(())
    } else {
        Err(Open::Edge)
    }
}

/// Curve identities whose solved geometry is a single point.
fn degenerate_curves(geometry: &Topology) -> HashSet<&str> {
    geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry.solved(),
                Some(SolvedCurveGeometry::Degenerate(_))
            )
        })
        .map(|curve| curve.id.as_str())
        .collect()
}

/// A same-vertex edge whose carrier is absent or degenerate.
fn collapsed_to_a_point(edge: &cadmpeg_ir::topology::Edge, degenerate: &HashSet<&str>) -> bool {
    let Some(ends) = edge.ends.as_ref() else {
        return false;
    };
    if ends.start != ends.end {
        return false;
    }
    match edge.carrier.curve() {
        None => true,
        Some(curve) => degenerate.contains(curve.as_str()),
    }
}

/// The records of `records` that the body reaches.
fn in_body<'a, T: EntitySchema>(
    records: &'a [T],
    reached: &'a HashSet<&str>,
) -> impl Iterator<Item = &'a T> {
    records
        .iter()
        .filter(move |record| reached.contains(record.identity()))
}

/// Whether each carrier that the body reaches has solved geometry of a known
/// shape, of its own or as the cache of the construction that produces it.
fn solved(geometry: &Topology, reached: &HashSet<&str>) -> bool {
    in_body(&geometry.surfaces, reached).all(|surface| {
        surface
            .geometry
            .solved()
            .is_some_and(|solved| !matches!(solved, SolvedSurfaceGeometry::Unknown { .. }))
    }) && in_body(&geometry.curves, reached).all(|curve| {
        curve
            .geometry
            .solved()
            .is_some_and(|solved| !matches!(solved, SolvedCurveGeometry::Unknown { .. }))
    })
}

/// The extent of one body of a decoded state. `Ok(None)` where the state
/// holds no such body.
#[cfg(test)]
fn measure(
    ctx: &DecodeContext<'_>,
    geometry: &Topology,
    body: &str,
) -> Result<Result<Option<Extent>, Unbuilt>, CodecError> {
    let index = BodyIndex::new(geometry);
    measure_indexed(ctx, geometry, &index, body)
}

fn measure_indexed(
    ctx: &DecodeContext<'_>,
    geometry: &Topology,
    index: &BodyIndex<'_>,
    body: &str,
) -> Result<Result<Option<Extent>, Unbuilt>, CodecError> {
    let (reached, missing) = reach(ctx, index, body)?;
    let Some(root) = geometry
        .bodies
        .iter()
        .find(|candidate| candidate.id.as_str() == body)
    else {
        return Ok(Ok(None));
    };
    if !solved(geometry, &reached) {
        return Ok(Err(Unbuilt::Unsolved));
    }
    if missing != 0 || in_body(&geometry.bodies, &reached).count() != 1 {
        return Ok(Err(Unbuilt::NotClosed(Open::Reference)));
    }
    if let Err(open) = closed(root, geometry, &reached) {
        return Ok(Err(Unbuilt::NotClosed(open)));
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

#[cfg(test)]
mod tests;
