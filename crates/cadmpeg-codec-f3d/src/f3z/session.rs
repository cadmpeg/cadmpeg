// SPDX-License-Identifier: Apache-2.0
//! Independent member decoding and deterministic archive composition.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

use cadmpeg_core::decode::{
    DecodeArena, DecodeCheckpoint, DecodeContext, DecodeDepth, DecodeTrace, View,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeFailure, DecodeResult, Decoded};

use super::archive::{self, ClassifiedMember};
use crate::container::{ContainerScan, F3dContainerKind};
use crate::records::feature::scope_joint::ScopeJoint;

/// The role of one archive entry in a multi-document session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum F3zMemberKind {
    /// A logical model document.
    Design,
    /// A document that places external model documents.
    PlacementOnly,
    /// A drawing entry.
    Drawing,
    /// An entry excluded from model decoding, with its reason.
    Skipped(String),
}

/// Stable member identity and outgoing archive references.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct F3zMember {
    id: String,
    kind: F3zMemberKind,
    bytes: u64,
    references: Vec<String>,
    reference_error: Option<String>,
}

impl F3zMember {
    /// The exact archive path, stable across opens and decode schedules.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// The member's role or exclusion reason.
    pub fn kind(&self) -> &F3zMemberKind {
        &self.kind
    }
    /// The uncompressed member length from the archive directory.
    pub fn byte_size(&self) -> u64 {
        self.bytes
    }
    /// Outgoing member paths in reference order. Missing targets keep their path.
    pub fn references(&self) -> &[String] {
        &self.references
    }
    /// A reference-metadata error; member decoding supplies its final loss or refusal.
    pub fn reference_error(&self) -> Option<&str> {
        self.reference_error.as_deref()
    }
}

/// Most members [`F3zSession::decode_reachable_members`] decodes at once. Each
/// decode holds its member's expanded entries until it ends, and every result
/// stays until composition takes it.
const MEMBER_WORKERS: usize = 4;

/// Most uncompressed member working bytes allowed in flight at once during
/// parallel member pre-decode so several large members do not collide.
const MEMBER_INFLIGHT_WEIGHT_BUDGET: u64 = 128 << 20;
const MEMBER_INFLIGHT_WEIGHT_WINDOW: usize = 128 << 20;

/// Source of pre-decoded or concurrently streamed member results consumed in
/// archive DFS order during composition.
pub(super) enum MemberSource<'a> {
    Predecoded(&'a mut BTreeMap<String, F3zDecodedMember>),
    Streaming(&'a StreamingMemberPool<'a>),
}

impl MemberSource<'_> {
    fn take(&mut self, id: &str) -> Option<F3zDecodedMember> {
        match self {
            Self::Predecoded(map) => map.remove(id),
            Self::Streaming(pool) => pool.take(id),
        }
    }

    pub(super) fn clear(&mut self) {
        match self {
            Self::Predecoded(map) => map.clear(),
            Self::Streaming(pool) => pool.cancel(),
        }
    }
}

struct PoolState {
    next_idx: usize,
    inflight: HashSet<usize>,
    inflight_bytes: u64,
    ready: BTreeMap<usize, (F3zDecodedMember, u64)>,
    ready_bytes: u64,
    failed: HashSet<usize>,
    priority: VecDeque<usize>,
    cancelled: bool,
}

/// Bounded streaming member-decode pool that prefetches reachable members in
/// DFS reference order and evicts skipped entries so completed members are
/// merged and dropped without accumulating the whole archive in memory.
pub(super) struct StreamingMemberPool<'a> {
    state: Mutex<PoolState>,
    cvar: Condvar,
    order: &'a [String],
    root_dfs_len: usize,
    pos_by_path: HashMap<&'a str, usize>,
    weights: &'a [u64],
}

impl<'a> StreamingMemberPool<'a> {
    pub(super) fn new(order: &'a [String], root_dfs_len: usize, weights: &'a [u64]) -> Self {
        let pos_by_path = order
            .iter()
            .enumerate()
            .map(|(idx, path)| (path.as_str(), idx))
            .collect();
        Self {
            state: Mutex::new(PoolState {
                next_idx: 0,
                inflight: HashSet::new(),
                inflight_bytes: 0,
                ready: BTreeMap::new(),
                ready_bytes: 0,
                failed: HashSet::new(),
                priority: VecDeque::new(),
                cancelled: false,
            }),
            cvar: Condvar::new(),
            order,
            root_dfs_len,
            pos_by_path,
            weights,
        }
    }

    pub(super) fn worker_loop(&self, session: &F3zSession<'_>, ready_cap: usize) {
        let lock = || {
            self.state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        loop {
            let idx = {
                let mut state = lock();
                loop {
                    if state.cancelled {
                        return;
                    }
                    let mut chosen = None;
                    while let Some(prio) = state.priority.pop_front() {
                        if !state.inflight.contains(&prio)
                            && !state.ready.contains_key(&prio)
                            && !state.failed.contains(&prio)
                        {
                            chosen = Some(prio);
                            break;
                        }
                    }
                    if let Some(prio) = chosen {
                        let weight = self.weights[prio];
                        state.inflight.insert(prio);
                        if let Some(next_bytes) = state.inflight_bytes.checked_add(weight) {
                            state.inflight_bytes = next_bytes;
                        }
                        break prio;
                    }
                    while state.next_idx < self.order.len()
                        && (state.inflight.contains(&state.next_idx)
                            || state.ready.contains_key(&state.next_idx)
                            || state.failed.contains(&state.next_idx))
                    {
                        state.next_idx += 1;
                    }
                    if state.next_idx >= self.order.len() {
                        return;
                    }
                    let next = state.next_idx;
                    let weight = self.weights[next];
                    let active = state.inflight_bytes.checked_add(state.ready_bytes);
                    let fits_budget = active == Some(0)
                        || active
                            .and_then(|cur| cur.checked_add(weight))
                            .is_some_and(|sum| sum <= MEMBER_INFLIGHT_WEIGHT_BUDGET);
                    if state.ready.len() < ready_cap && fits_budget {
                        state.next_idx += 1;
                        state.inflight.insert(next);
                        if let Some(next_bytes) = state.inflight_bytes.checked_add(weight) {
                            state.inflight_bytes = next_bytes;
                        }
                        break next;
                    }
                    state = self
                        .cvar
                        .wait(state)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                }
            };
            let decoded = session.decode_member(&self.order[idx]);
            let weight = self.weights[idx];
            {
                let mut state = lock();
                state.inflight.remove(&idx);
                if let Some(next_bytes) = state.inflight_bytes.checked_sub(weight) {
                    state.inflight_bytes = next_bytes;
                }
                if !state.cancelled {
                    match decoded {
                        Ok(member) => {
                            state.ready.insert(idx, (member, weight));
                            if let Some(next_bytes) = state.ready_bytes.checked_add(weight) {
                                state.ready_bytes = next_bytes;
                            }
                        }
                        Err(_) => {
                            state.failed.insert(idx);
                        }
                    }
                }
                self.cvar.notify_all();
            }
        }
    }

    fn take(&self, path: &str) -> Option<F3zDecodedMember> {
        let &req_pos = self.pos_by_path.get(path)?;
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if req_pos < self.root_dfs_len {
            let mut evicted = false;
            while let Some((&first_pos, _)) = state.ready.first_key_value() {
                if first_pos < req_pos && first_pos < self.root_dfs_len {
                    if let Some((_, (_, weight))) = state.ready.pop_first() {
                        if let Some(next_bytes) = state.ready_bytes.checked_sub(weight) {
                            state.ready_bytes = next_bytes;
                        }
                        evicted = true;
                    }
                } else {
                    break;
                }
            }
            if evicted {
                self.cvar.notify_all();
            }
        }
        loop {
            if let Some((member, weight)) = state.ready.remove(&req_pos) {
                if let Some(next_bytes) = state.ready_bytes.checked_sub(weight) {
                    state.ready_bytes = next_bytes;
                }
                self.cvar.notify_all();
                return Some(member);
            }
            if state.cancelled || state.failed.contains(&req_pos) {
                return None;
            }
            if !state.inflight.contains(&req_pos) {
                if req_pos >= state.next_idx {
                    if !state.priority.contains(&req_pos) {
                        state.priority.push_back(req_pos);
                        self.cvar.notify_all();
                    }
                } else {
                    return None;
                }
            }
            state = self
                .cvar
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub(super) fn cancel(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.cancelled = true;
        state.ready.clear();
        state.ready_bytes = 0;
        self.cvar.notify_all();
    }
}

impl Drop for StreamingMemberPool<'_> {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// An independent member result, including its report body and resource trace.
///
/// A skipped entry has no decoded document. A failed document retains its
/// error so composition can apply the root or external-member error rule.
#[derive(Debug)]
pub struct F3zDecodedMember {
    id: String,
    origin: Arc<()>,
    pub(super) decoded: Option<Result<Decoded, CodecError>>,
    operation_poses: OperationPoses,
    scene_sources: crate::scene::Sources,
    joints: Vec<ScopeJoint>,
    walk: RootWalk,
    trace: DecodeTrace,
}

/// What the decode of a member keeps for the stored states of its scopes.
#[derive(Debug, Default)]
pub(super) struct RootWalk {
    pub(super) skipped_history: bool,
    /// The native ids of the ASM history states that hold a body.
    pub(super) body_states: std::collections::BTreeSet<String>,
    /// The ASM history of each parameter scope that binds one, by scope id.
    pub(super) scope_histories: std::collections::HashMap<String, String>,
    /// The owner that the component-ownership rule gives each history-only
    /// body-map pair, by pair id.
    pub(super) history_owners:
        std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    /// Compact body-slot index built before the member's full ASM histories
    /// were dropped.
    pub(super) body_slots: crate::design_v11::records::BodySlotIndex,
    /// Whole-body reference tails decoded from the member document.
    pub(super) body_tails: Vec<crate::design::decode::body_reference_tails::TailBodyNodes>,
}

/// Definition-local operation poses collected from one member document.
pub(super) type OperationPoses = BTreeMap<String, crate::xref::operation_pose::OperationPose>;

type MemberDecoded = (
    Decoded,
    OperationPoses,
    crate::scene::Sources,
    Vec<ScopeJoint>,
    RootWalk,
);

impl F3zDecodedMember {
    /// The stable archive member path.
    pub fn id(&self) -> &str {
        &self.id
    }
    /// Deterministic payload estimate, in bytes, excluding allocator overhead.
    ///
    /// This is the compact JSON length of `(ir, (transfer, coverage, losses,
    /// notes, transfer_ledger), source_fidelity)`, plus the UTF-8 member ID
    /// length, carrier-path lookup keys and 16 bytes per pair, and compact trace storage on this target. A failed
    /// result uses its error text length; a skipped result has no payload.
    /// It is an estimate of retained storage, not an RSS limit.
    pub fn retained_bytes_estimate(&self) -> Result<u64, CodecError> {
        let mut bytes = memory::ByteCounter::default();
        if let Some(decoded) = &self.decoded {
            match decoded {
                Ok(decoded) => memory::count_decoded(&mut bytes, decoded)?,
                Err(error) => bytes.add(error.to_string().len())?,
            }
        }
        for key in self.scene_sources.keys() {
            bytes.add(key.len())?;
            bytes.add(16)?;
        }
        for state in &self.walk.body_states {
            bytes.add(state.len())?;
        }
        for (scope, history) in &self.walk.scope_histories {
            bytes.add(scope.len())?;
            bytes.add(history.len())?;
        }
        for (pair, owner) in &self.walk.history_owners {
            bytes.add(pair.len())?;
            for peer in &owner.peers {
                bytes.add(peer.as_str().len())?;
            }
            if let Some(definition) = &owner.definition {
                bytes.add(definition.as_str().len())?;
            }
        }
        bytes.add(self.id.len())?;
        bytes.add_u64(self.trace.retained_bytes_estimate())?;
        Ok(bytes.total())
    }

    /// The member document and report, its decode error, or no result for a skipped entry.
    pub fn decoded(&self) -> Option<Result<&Decoded, &CodecError>> {
        self.decoded.as_ref().map(Result::as_ref)
    }
}

/// A scanned F3Z archive with independent member decodes.
///
/// Open and classification charge the caller's context once. Each member
/// starts with a private copy of the post-open resource counters and a private
/// scan cache. Composition charges reachable member decodes at their original
/// traversal positions. Each member path decodes at most once: later
/// references reuse its definition, charged per reference, or report its
/// failure again. Arrival order does not affect
/// composition.
///
/// Member traces are accepted when their charges fit the cumulative counters
/// and each observed optional-enrichment threshold has the same result.
/// Composition rebinds member-local derived spaces to fresh IDs in traversal
/// order. A member with a formatted address-space diagnostic is executed again
/// when its spaces move. A refused trace or changed decision also executes the
/// member decoder at its traversal position. This preserves the cumulative
/// budget and exact refusal site.
/// Unreachable and skipped entries add no member-decode charges.
///
/// The input and expansion arena must outlive this session. The session is
/// `Send + Sync`; each decode uses a new local arena and shares no mutable cache.
pub struct F3zSession<'a> {
    pub(super) scan: ContainerScan<'a>,
    pub(super) archive: archive::ArchiveSession,
    pub(super) model_root: String,
    pub(super) omitted_drawing_root: Option<String>,
    identities: BTreeMap<String, cadmpeg_ir::products::ExternalDocument>,
    checkpoint: DecodeCheckpoint,
    members: Vec<F3zMember>,
    origin: Arc<()>,
    pub(super) full_native: bool,
    #[cfg(test)]
    reexecutions: std::sync::atomic::AtomicUsize,
    #[cfg(test)]
    require_original_spaces: std::sync::atomic::AtomicBool,
}

impl crate::F3dCodec {
    /// Opens an F3Z directory and classifies its members without decoding models.
    /// The context limits the open; model expansions use temporary arenas.
    pub fn open_archive<'a>(
        &self,
        ctx: &DecodeContext<'a>,
        root: View<'a>,
    ) -> Result<F3zSession<'a>, CodecError> {
        F3zSession::open_scanned(ctx, crate::f3z_observer::scan(ctx, root)?)
    }
}

impl<'a> F3zSession<'a> {
    pub(super) fn open_scanned(
        ctx: &DecodeContext<'a>,
        scan: ContainerScan<'a>,
    ) -> Result<Self, CodecError> {
        if !matches!(scan.kind, F3dContainerKind::MultiDocument { .. }) {
            return Err(CodecError::WrongFormat(
                "archive session requires F3Z".into(),
            ));
        }
        let mut identity_losses = Vec::new();
        let (model_root, omitted_drawing_root, identities, mut archive) =
            crate::f3z_observer::phase(crate::f3z_observer::F3zPhase::Classify, || {
                let (model_root, omitted_drawing_root) = archive::model_root(ctx, &scan)?;
                let identities = archive::document_identities(ctx, &scan, &mut identity_losses)?;
                let archive = archive::classify_members(ctx, &scan, &identities, true)?;
                Ok((model_root, omitted_drawing_root, identities, archive))
            })?;
        archive.losses.append(&mut identity_losses);
        let (checkpoint, mut members) =
            crate::f3z_observer::phase(crate::f3z_observer::F3zPhase::SessionOpen, || {
                archive.member_checkpoint(&model_root)?;
                let checkpoint = ctx.checkpoint();
                let mut members = Vec::new();
                for (entry, &bytes) in scan.entries.iter().zip(&scan.archive_member_sizes) {
                    let mut references = Vec::new();
                    let mut reference_error = None;
                    let kind = match archive.members.get(&entry.name) {
                        Some(ClassifiedMember::Scanned { metadata, .. }) => {
                            let mut kind = F3zMemberKind::Design;
                            if let Some(metadata) = metadata {
                                references.extend(metadata.references.iter().cloned());
                                reference_error.clone_from(&metadata.error);
                                if metadata.placement_only && metadata.error.is_none() {
                                    kind = F3zMemberKind::PlacementOnly;
                                }
                            }
                            kind
                        }
                        Some(ClassifiedMember::Unreadable(reason)) => {
                            F3zMemberKind::Skipped(reason.clone())
                        }
                        None if entry.name.to_ascii_lowercase().ends_with(".f2d") => {
                            F3zMemberKind::Drawing
                        }
                        None => F3zMemberKind::Skipped("not an F3D model document".into()),
                    };
                    members.push(F3zMember {
                        id: entry.name.clone(),
                        kind,
                        bytes,
                        references,
                        reference_error,
                    });
                }
                Ok((checkpoint, members))
            })?;
        members.sort_by(|a, b| (a.id != model_root, &a.id).cmp(&(b.id != model_root, &b.id)));
        Ok(Self {
            scan,
            archive,
            model_root,
            omitted_drawing_root,
            identities,
            checkpoint,
            members,
            origin: Arc::new(()),
            full_native: false,
            #[cfg(test)]
            reexecutions: std::sync::atomic::AtomicUsize::new(0),
            #[cfg(test)]
            require_original_spaces: std::sync::atomic::AtomicBool::new(false),
        })
    }

    /// The identity the archive's design description states for the member `path`.
    pub(super) fn document_identity(
        &self,
        path: &str,
    ) -> Option<&cadmpeg_ir::products::ExternalDocument> {
        self.identities.get(path)
    }

    /// Members in deterministic list order, with the model root first.
    pub fn members(&self) -> &[F3zMember] {
        &self.members
    }

    /// Largest declared single-member byte working estimate available after open.
    ///
    /// Each estimate adds the model archive's uncompressed member length to
    /// the sum of its inner ZIP entries' declared uncompressed lengths. Parsed
    /// records, output, allocator overhead and unlisted expansion are excluded.
    /// Returns `None` if a readable member's sum exceeds `u64`.
    /// Callers can gate later parallel decode by this estimate plus retained results.
    pub fn largest_member_working_bytes_estimate(&self) -> Option<u64> {
        let mut largest = 0;
        for member in self.archive.members.values() {
            if let ClassifiedMember::Scanned { working_bytes, .. } = member {
                largest = largest.max((*working_bytes)?);
            }
        }
        Some(largest)
    }

    /// Decodes one listed member with private counters and a private scan cache.
    /// Errors from model decoding are held in the returned member result.
    pub fn decode_member(&self, id: &str) -> Result<F3zDecodedMember, CodecError> {
        if !self.members.iter().any(|member| member.id == id) {
            return Err(CodecError::malformed(format_args!(
                "unknown F3Z member {id}"
            )));
        }
        let arena = DecodeArena::new();
        let ctx = self.checkpoint.resume(&arena);
        let mut operation_poses = OperationPoses::new();
        let mut scene_sources = crate::scene::Sources::new();
        let mut joints = Vec::new();
        let mut walk = RootWalk::default();
        let decoded = match self.archive.members.get(id) {
            Some(ClassifiedMember::Scanned { .. }) => {
                Some(self.decode_in_context(&ctx, id, false).map(
                    |(decoded, poses, sources, scope_joints, root_walk)| {
                        joints = scope_joints;
                        walk = root_walk;
                        scene_sources = sources;
                        operation_poses = poses;
                        decoded
                    },
                ))
            }
            _ => None,
        };
        Ok(F3zDecodedMember {
            id: id.to_owned(),
            origin: Arc::clone(&self.origin),
            decoded,
            operation_poses,
            scene_sources,
            joints,
            walk,
            trace: ctx.take_trace(),
        })
    }

    /// Decodes on worker threads each member that the model root reaches
    /// through member references, for composition to take at its traversal
    /// position. Returns no result where an observer times member decodes on
    /// this thread.
    pub(super) fn decode_reachable_members(&self) -> BTreeMap<String, F3zDecodedMember> {
        if crate::f3z_observer::installed() {
            return BTreeMap::new();
        }
        self.decode_reachable_members_on(cadmpeg_core::parallelism().min(MEMBER_WORKERS))
    }

    /// [`Self::decode_reachable_members`] on up to `workers` threads. Returns
    /// no result where one thread would decode every member.
    fn decode_reachable_members_on(&self, workers: usize) -> BTreeMap<String, F3zDecodedMember> {
        struct InflightGuard<'a> {
            lock: &'a std::sync::Mutex<(u64, usize)>,
            cvar: &'a std::sync::Condvar,
            weight: u64,
        }
        impl Drop for InflightGuard<'_> {
            fn drop(&mut self) {
                let mut guard = self
                    .lock
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(next_bytes) = guard.0.checked_sub(self.weight) {
                    guard.0 = next_bytes;
                }
                if let Some(next_count) = guard.1.checked_sub(1) {
                    guard.1 = next_count;
                }
                self.cvar.notify_all();
            }
        }
        let mut decoded = BTreeMap::new();
        let reachable = self.reachable_members();
        if workers < 2 || reachable.len() < 2 {
            return decoded;
        }
        let weights: Vec<u64> = reachable
            .iter()
            .map(|&id| self.member_working_bytes(id))
            .collect();
        let inflight = std::sync::Mutex::new((0_u64, 0_usize));
        let slot_free = std::sync::Condvar::new();
        let lock = || {
            inflight
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        cadmpeg_core::parallelism::stream(
            reachable.len(),
            workers,
            cadmpeg_core::parallelism::Window {
                items: workers.checked_mul(2).unwrap_or(reachable.len()),
                weight: MEMBER_INFLIGHT_WEIGHT_WINDOW,
            },
            |at| {
                let weight = weights[at];
                let _guard = {
                    let mut guard = lock();
                    while guard.1 > 0
                        && guard
                            .0
                            .checked_add(weight)
                            .is_none_or(|sum| sum > MEMBER_INFLIGHT_WEIGHT_BUDGET)
                    {
                        guard = slot_free
                            .wait(guard)
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                    }
                    if let (Some(bytes), Some(count)) =
                        (guard.0.checked_add(weight), guard.1.checked_add(1))
                    {
                        guard.0 = bytes;
                        guard.1 = count;
                    }
                    InflightGuard {
                        lock: &inflight,
                        cvar: &slot_free,
                        weight,
                    }
                };
                self.decode_member(reachable[at])
            },
            |member| {
                member.as_ref().map_or(0, |m| {
                    let raw = self.member_working_bytes(&m.id);
                    usize::try_from(raw).unwrap_or(MEMBER_INFLIGHT_WEIGHT_WINDOW)
                })
            },
            |_, member| {
                if let Ok(member) = member {
                    decoded.insert(member.id.clone(), member);
                }
                true
            },
        );
        decoded
    }

    pub(super) fn member_working_bytes(&self, id: &str) -> u64 {
        if let Some(ClassifiedMember::Scanned {
            working_bytes: Some(bytes),
            ..
        }) = self.archive.members.get(id)
        {
            return *bytes;
        }
        self.members
            .iter()
            .find(|m| m.id == id)
            .and_then(|m| m.bytes.checked_mul(8))
            .unwrap_or(MEMBER_INFLIGHT_WEIGHT_BUDGET)
    }

    /// The decodable members that the model root reaches through member
    /// references, each once, the largest first. Composition takes each
    /// result by its member path, so this order changes only when a decode
    /// starts.
    fn reachable_members(&self) -> Vec<&str> {
        let listed = self
            .members
            .iter()
            .map(|member| (member.id.as_str(), member))
            .collect::<BTreeMap<_, _>>();
        let mut seen = std::collections::BTreeSet::new();
        let mut reachable = Vec::new();
        let mut stack = vec![self.model_root.as_str()];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(member) = listed.get(id) else {
                continue;
            };
            if !matches!(
                self.archive.members.get(id),
                Some(ClassifiedMember::Scanned { .. })
            ) {
                continue;
            }
            reachable.push((id, member.bytes));
            stack.extend(member.references.iter().rev().map(String::as_str));
        }
        reachable.sort_by_key(|&(_, bytes)| std::cmp::Reverse(bytes));
        reachable.into_iter().map(|(id, _)| id).collect()
    }

    /// Reachable members in exact DFS `MemberMetadata::references` order
    /// (deduplicated by first visit), followed by any extra derive-source paths.
    /// Returns `(order, root_dfs_len)`.
    pub(super) fn prefetch_order(&self, extra_paths: &[String]) -> (Vec<String>, usize) {
        let listed = self
            .members
            .iter()
            .map(|member| (member.id.as_str(), member))
            .collect::<BTreeMap<_, _>>();
        let mut seen = BTreeSet::new();
        let mut order = Vec::new();
        let mut stack = vec![self.model_root.as_str()];
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(member) = listed.get(id) else {
                continue;
            };
            if !matches!(
                self.archive.members.get(id),
                Some(ClassifiedMember::Scanned { .. })
            ) {
                continue;
            }
            order.push(id.to_owned());
            stack.extend(member.references.iter().rev().map(String::as_str));
        }
        let root_dfs_len = order.len();
        for path in extra_paths {
            if !seen.insert(path.as_str()) {
                continue;
            }
            if matches!(
                self.archive.members.get(path.as_str()),
                Some(ClassifiedMember::Scanned { .. })
            ) {
                order.push(path.clone());
            }
        }
        (order, root_dfs_len)
    }

    /// Composes one result for every listed entry, in any arrival order,
    /// and applies `strictness` to the completed report as
    /// [`cadmpeg_ir::codec::Codec::decode`] does.
    /// Missing, duplicate, and foreign-session results are refused.
    pub fn compose(
        &self,
        members: impl IntoIterator<Item = F3zDecodedMember>,
        strictness: &cadmpeg_ir::report::strictness::Strictness,
    ) -> Result<DecodeResult, DecodeFailure> {
        let arena = DecodeArena::new();
        let ctx = self.checkpoint.resume(&arena);
        ctx.take_trace();
        let result = self
            .compose_into(&ctx, members)
            .map_err(DecodeFailure::from)
            .and_then(|decoded| {
                DecodeResult::from_decoded(&ctx, decoded, cadmpeg_ir::format_id!("f3d"), strictness)
            });
        ctx.finish_session()?;
        result
    }

    pub(super) fn compose_into(
        &self,
        ctx: &DecodeContext<'_>,
        members: impl IntoIterator<Item = F3zDecodedMember>,
    ) -> Result<Decoded, CodecError> {
        let mut results = BTreeMap::new();
        for member in members {
            if !Arc::ptr_eq(&member.origin, &self.origin) || results.contains_key(&member.id) {
                return Err(CodecError::malformed(
                    "duplicate or foreign F3Z member result",
                ));
            }
            results.insert(member.id.clone(), member);
        }
        if results.len() != self.members.len()
            || self
                .members
                .iter()
                .any(|member| !results.contains_key(&member.id))
        {
            return Err(CodecError::malformed(
                "F3Z composition requires every listed member",
            ));
        }
        super::compose(ctx, self, &mut MemberSource::Predecoded(&mut results))
    }

    /// The decode of member `id` at its traversal position: its result from
    /// `results` where `ctx` accepts that result's trace, else a new decode on
    /// `ctx`. With `design`, a result that cut the member's design intent is
    /// decoded again with it.
    pub(super) fn take_member(
        &self,
        ctx: &DecodeContext<'_>,
        id: &str,
        results: &mut MemberSource<'_>,
        design: bool,
    ) -> Result<MemberDecoded, CodecError> {
        if let Some(result) = results.take(id) {
            let cut = |decoded: &Result<Decoded, CodecError>| {
                decoded
                    .as_ref()
                    .is_ok_and(|decoded| decoded.body.transfer.depth() < DecodeDepth::Design)
            };
            if let Some(mut decoded) = result.decoded.filter(|decoded| !(design && cut(decoded))) {
                if ctx.accept_trace_rebinding(&result.trace, |spaces| {
                    #[cfg(test)]
                    if self
                        .require_original_spaces
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        return spaces.is_identity();
                    }
                    rebinding::rebind_member(&mut decoded, spaces)
                }) {
                    return decoded.map(|decoded| {
                        (
                            decoded,
                            result.operation_poses,
                            result.scene_sources,
                            result.joints,
                            result.walk,
                        )
                    });
                }
            }
        }
        #[cfg(test)]
        self.reexecutions
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.decode_in_context(ctx, id, design)
    }

    pub(super) fn member_worker_limit() -> usize {
        cadmpeg_core::parallelism().min(MEMBER_WORKERS)
    }

    fn decode_in_context(
        &self,
        ctx: &DecodeContext<'_>,
        id: &str,
        design: bool,
    ) -> Result<MemberDecoded, CodecError> {
        crate::f3z_observer::observed(id, || self.decode_member_scan(ctx, id, design))
    }

    fn decode_member_scan(
        &self,
        ctx: &DecodeContext<'_>,
        id: &str,
        design: bool,
    ) -> Result<MemberDecoded, CodecError> {
        self.archive.with_member_scan(&self.scan, id, |scan| {
            let arena = DecodeArena::new();
            ctx.with_arena(&arena, |local| {
                let native_compact = if self.full_native || id == self.model_root {
                    crate::decode::NativeCompact::Off
                } else {
                    crate::decode::NativeCompact::ArchiveMember
                };
                let mut decoded = crate::decode::decode_archive_member(
                    local,
                    scan,
                    &self.archive.layers,
                    design,
                    native_compact,
                )?;
                crate::cam::project::scope(local, &mut decoded.ir, id, &mut decoded.body.losses)?;
                let mut identity_changed = false;
                for definition in &mut decoded.ir.model.product_definitions {
                    use cadmpeg_ir::products::Storage;
                    let (document, identity) = match &mut definition.storage {
                        Storage::File {
                            document,
                            source: None,
                        } => (document, self.identities.get(id)),
                        Storage::External(document) => {
                            let identity = document
                                .path
                                .as_ref()
                                .and_then(|path| self.identities.get(path.as_str()));
                            (document, identity)
                        }
                        Storage::File { .. } | Storage::Embedded => continue,
                    };
                    if let Some(identity) = identity {
                        identity_changed |= (document.document_id.is_none()
                            && identity.document_id.is_some())
                            || (document.version.is_none() && identity.version.is_some());
                        document.document_id = document
                            .document_id
                            .take()
                            .or_else(|| identity.document_id.clone());
                        document.version =
                            document.version.take().or_else(|| identity.version.clone());
                    }
                }
                if id == self.model_root {
                    crate::scene::collect(local, scan, &mut decoded.ir, &mut decoded.body.losses)?;
                }
                if identity_changed || id == self.model_root {
                    decoded.ir.finalize();
                }
                let poses = std::mem::take(&mut decoded.operation_poses);
                let sources = std::mem::take(&mut decoded.scene_sources);
                let joints = std::mem::take(&mut decoded.joints);
                let walk = RootWalk {
                    skipped_history: local.depth() == DecodeDepth::Design
                        && !local.wants(cadmpeg_core::decode::Product::StoredStates)
                        && crate::decode::source_has_history_records(scan),
                    body_states: std::mem::take(&mut decoded.records.body_states),
                    scope_histories: std::mem::take(&mut decoded.scope_histories),
                    history_owners: std::mem::take(&mut decoded.history_owners),
                    body_slots: std::mem::take(&mut decoded.records.body_slots),
                    body_tails: decoded.tail_nodes.take().unwrap_or_default(),
                };
                Ok((decoded.into_decoded(), poses, sources, joints, walk))
            })
        })
    }
}

#[cfg(test)]
impl F3zSession<'_> {
    pub(crate) fn require_original_spaces_for_test(&self, required: bool) {
        self.require_original_spaces
            .store(required, std::sync::atomic::Ordering::Relaxed);
    }

    /// Total member decodes executed by composition calls on this archive.
    pub(crate) fn composition_reexecutions(&self) -> usize {
        self.reexecutions.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn compose_in_traversal_for_test(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Decoded, CodecError> {
        super::compose(
            ctx,
            self,
            &mut MemberSource::Predecoded(&mut BTreeMap::new()),
        )
    }
}

#[cfg(test)]
mod tests;

mod memory;

mod rebinding;
