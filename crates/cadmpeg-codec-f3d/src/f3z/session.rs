// SPDX-License-Identifier: Apache-2.0
//! Independent member decoding and deterministic archive composition.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::scope_histories::ScopeHistories;
use std::collections::BTreeMap;
use std::sync::Arc;

use cadmpeg_core::decode::{
    DecodeArena, DecodeCheckpoint, DecodeContext, DecodeDepth, DecodeTrace, View,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeFailure, DecodeResult, Decoded};
use cadmpeg_ir::native::NativeToken;

use super::archive::{self, ClassifiedMember};
use crate::container::{ContainerScan, F3dContainerKind};
use cadmpeg_f3d_native::records::feature::scope_joint::ScopeJoint;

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

const MEMBER_WORKERS: usize = 8;

const MEMBER_INFLIGHT_WEIGHT_BUDGET: u64 = 128 << 20;
const MEMBER_INFLIGHT_WEIGHT_WINDOW: usize = 128 << 20;

/// An independent member result, including its report body and resource trace.
///
/// A skipped entry has no decoded document. A failed document retains its
/// error so composition can apply the root or external-member error rule.
#[derive(Debug)]
pub struct F3zDecodedMember {
    id: String,
    origin: Arc<()>,
    pub(super) decoded: Option<Result<Decoded, CodecError>>,
    poses: MemberPoses,
    scene_sources: crate::scene::Sources,
    joints: Vec<ScopeJoint>,
    pub(super) walk: RootWalk,
    trace: DecodeTrace,
}

#[derive(Debug, Default)]
pub(super) struct RootWalk {
    pub(super) skipped_history: bool,
    pub(super) facts: crate::design_v11::records::HistoryFacts,
    pub(super) scope_histories: ScopeHistories,
    pub(super) history_owners:
        std::collections::HashMap<String, crate::design::components::HistoryPairOwner>,
    pub(super) removed_occurrences: crate::design::decode::removed_occurrences::RemovalTargets,
    pub(super) body_tails: Vec<crate::design::decode::body_reference_tails::TailBodyNodes>,
}

#[derive(Debug, Default)]
pub(super) struct MemberPoses {
    pub(super) operations: BTreeMap<String, crate::xref::operation_pose::OperationPose>,
    pub(super) superseded: std::collections::BTreeSet<String>,
    pub(super) insertion_frames: crate::xref_compose::insertion_frame::InsertionFrames,
}

impl MemberPoses {
    pub(super) fn merge(
        &mut self,
        member: Self,
        label: &str,
        occurrence: &str,
    ) -> Result<(), CodecError> {
        let rescope = |key: &str| {
            super::merge::rescope(key, occurrence)
                .ok_or_else(|| CodecError::malformed("invalid F3Z operation-pose identity"))
        };
        for (key, pose) in member.operations {
            self.operations.insert(rescope(&key)?, pose);
        }
        for key in member.superseded {
            self.superseded.insert(rescope(&key)?);
        }
        self.insertion_frames.append(
            member
                .insertion_frames
                .in_member(label, |id| super::merge::rescope(id, occurrence))?,
        );
        Ok(())
    }
}

pub(super) type MemberDecoded = (
    Decoded,
    MemberPoses,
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
        let facts = &self.walk.facts;
        for text in facts.body_states.iter().chain(facts.items.texts()) {
            bytes.add(text.len())?;
        }
        for text in self.walk.scope_histories.texts() {
            bytes.add(text.len())?;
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
    pub(super) token: NativeToken,
    pub(super) archive: archive::ArchiveSession,
    pub(super) model_root: String,
    pub(super) omitted_drawing_root: Option<String>,
    identities: BTreeMap<String, cadmpeg_ir::ExternalDocument>,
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
        F3zSession::open_scanned(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(self),
            crate::f3z_observer::scan(ctx, root)?,
        )
    }
}

impl<'a> F3zSession<'a> {
    pub(super) fn open_scanned(
        ctx: &DecodeContext<'a>,
        token: NativeToken,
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
            token,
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

    pub(super) fn document_identity(&self, path: &str) -> Option<&cadmpeg_ir::ExternalDocument> {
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
        let mut poses = MemberPoses::default();
        let mut scene_sources = crate::scene::Sources::new();
        let mut joints = Vec::new();
        let mut walk = RootWalk::default();
        let decoded = match self.archive.members.get(id) {
            Some(ClassifiedMember::Scanned { .. }) => {
                Some(self.decode_in_context(&ctx, id, false).map(
                    |(decoded, member_poses, sources, scope_joints, root_walk)| {
                        joints = scope_joints;
                        walk = root_walk;
                        scene_sources = sources;
                        poses = member_poses;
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
            poses,
            scene_sources,
            joints,
            walk,
            trace: ctx.take_trace(),
        })
    }

    pub(super) fn decode_reachable_members(&self) -> BTreeMap<String, F3zDecodedMember> {
        if crate::f3z_observer::installed() {
            return BTreeMap::new();
        }
        self.decode_reachable_members_on(cadmpeg_core::parallelism().min(MEMBER_WORKERS))
    }

    fn decode_reachable_members_on(&self, workers: usize) -> BTreeMap<String, F3zDecodedMember> {
        let mut decoded = BTreeMap::new();
        let reachable = self.reachable_members();
        if workers < 2 || reachable.len() < 2 {
            return decoded;
        }
        let weights: Vec<u64> = reachable
            .iter()
            .map(|&(id, bytes)| {
                self.member_working_bytes(id, Some(bytes), MEMBER_INFLIGHT_WEIGHT_BUDGET)
            })
            .collect();
        let weight_by_id: std::collections::HashMap<&str, u64> = reachable
            .iter()
            .zip(&weights)
            .map(|(&(id, _), &weight)| (id, weight))
            .collect();
        let inflight = cadmpeg_core::parallelism::Inflight::new(MEMBER_INFLIGHT_WEIGHT_BUDGET);
        cadmpeg_core::parallelism::stream(
            reachable.len(),
            workers,
            cadmpeg_core::parallelism::Window {
                items: match workers.checked_mul(2) {
                    Some(double) => double.min(reachable.len()),
                    None => reachable.len(),
                },
                weight: MEMBER_INFLIGHT_WEIGHT_WINDOW,
            },
            |at| {
                let _guard = inflight.admit(weights[at], || false);
                self.decode_member(reachable[at].0)
            },
            |member| {
                member.as_ref().map_or(0, |m| {
                    let raw = weight_by_id
                        .get(m.id.as_str())
                        .copied()
                        .unwrap_or(MEMBER_INFLIGHT_WEIGHT_BUDGET);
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

    pub(super) fn member_working_bytes(
        &self,
        id: &str,
        size_bytes: Option<u64>,
        fallback: u64,
    ) -> u64 {
        if let Some(ClassifiedMember::Scanned {
            working_bytes: Some(bytes),
            ..
        }) = self.archive.members.get(id)
        {
            return *bytes;
        }
        archive::estimate_working_bytes(size_bytes, fallback)
    }

    fn reachable_members(&self) -> Vec<(&str, u64)> {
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
        reachable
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
                DecodeResult::from_decoded(
                    &ctx,
                    decoded,
                    cadmpeg_ir::format_id!("f3d"),
                    strictness,
                    cadmpeg_ir::codec::ContentDigest::Record,
                )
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
        super::compose(ctx, self, &mut results)
    }

    pub(super) fn take_member(
        &self,
        ctx: &DecodeContext<'_>,
        id: &str,
        results: &mut BTreeMap<String, F3zDecodedMember>,
        design: bool,
    ) -> Result<MemberDecoded, CodecError> {
        if let Some(result) = results.remove(id) {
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
                            result.poses,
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
            crate::archive_pool::with_active_pool(&self.archive.history_pool, id, || {
                let arena = DecodeArena::new();
                ctx.with_arena(&arena, |local| {
                    let native_compact = if self.full_native || id == self.model_root {
                        crate::decode::NativeCompact::Off
                    } else {
                        crate::decode::NativeCompact::ArchiveMember
                    };
                    let mut decoded = crate::decode::decode_archive_member(
                        local,
                        self.token,
                        scan,
                        &self.archive.layers,
                        id,
                        design,
                        native_compact,
                    )?;
                    let mut identity_changed = false;
                    for definition in &mut decoded.ir.model.product_definitions {
                        use cadmpeg_ir::products::Storage;
                        let (document, identity, is_external) = match &mut definition.storage {
                            Storage::File {
                                document,
                                source: None,
                            } => (document, self.identities.get(id), false),
                            Storage::External(document) => {
                                let identity = document
                                    .path
                                    .as_ref()
                                    .and_then(|path| self.identities.get(path.as_str()));
                                (document, identity, true)
                            }
                            Storage::File { .. } | Storage::Embedded => continue,
                        };
                        if let Some(identity) = identity {
                            let had = (document.document_id.is_some(), document.version.is_some());
                            let mut conflicts = Vec::new();
                            for (field, stored, incoming) in [
                                (
                                    "document_id",
                                    &mut document.document_id,
                                    identity.document_id.clone(),
                                ),
                                ("version", &mut document.version, identity.version.clone()),
                            ] {
                                if let Err((kept, other)) =
                                    crate::xref::merge_identity_value(stored, incoming)
                                {
                                    conflicts.push((field, kept, other));
                                }
                            }
                            if !conflicts.is_empty() {
                                let label = if is_external {
                                    document.path.as_ref().map_or(id, |path| path.as_str())
                                } else {
                                    id
                                };
                                let name = crate::xref::message_name(
                                    label,
                                    self.archive.members.keys().map(String::as_str),
                                );
                                for (field, kept, other) in conflicts {
                                    decoded.body.losses.push(
                                        crate::loss::F3dLossCode::XrefArchiveIdentityDisagrees
                                            .note(format!(
                                                "{name}: conflicting {field} identities {kept:?} and {other:?}; the member supplies its own {field}"
                                            )),
                                    );
                                }
                            }
                            identity_changed |= (!had.0 && document.document_id.is_some())
                                || (!had.1 && document.version.is_some());
                        }
                    }
                    if id == self.model_root {
                        if let Err(error) = local.run_part(|| {
                            crate::scene::collect(
                                local,
                                self.token,
                                scan,
                                &mut decoded.ir,
                                &mut decoded.body.losses,
                            )
                        })? {
                            decoded.body.losses.push(
                                cadmpeg_ir::unknown::part::Cause::Unreadable
                                    .of(&error)
                                    .note(format!(
                                        "f3z root scene metadata could not be collected: {error}"
                                    )),
                            );
                        }
                    }
                    if identity_changed || id == self.model_root {
                        decoded.ir.finalize();
                    }
                    let poses = MemberPoses {
                        operations: std::mem::take(&mut decoded.operation_poses),
                        superseded: std::mem::take(&mut decoded.superseded_poses),
                        insertion_frames: std::mem::take(&mut decoded.insertion_frames),
                    };
                    let sources = std::mem::take(&mut decoded.scene_sources);
                    let joints = std::mem::take(&mut decoded.joints);
                    let walk = RootWalk {
                        skipped_history: local.depth() == DecodeDepth::Design
                            && !local.wants(cadmpeg_core::decode::Product::StoredStates)
                            && crate::decode::source_has_history_records(scan),
                        facts: decoded.records.take_history_facts(),
                        scope_histories: std::mem::take(&mut decoded.scope_histories),
                        history_owners: std::mem::take(&mut decoded.history_owners),
                        removed_occurrences: std::mem::take(
                            &mut decoded.records.removed_occurrences,
                        ),
                        body_tails: decoded.tail_nodes.take().unwrap_or_default(),
                    };
                    Ok((decoded.into_decoded(), poses, sources, joints, walk))
                })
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

    pub(crate) fn composition_reexecutions(&self) -> usize {
        self.reexecutions.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub(crate) fn compose_in_traversal_for_test(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Decoded, CodecError> {
        super::compose(ctx, self, &mut BTreeMap::new())
    }
}

#[cfg(test)]
mod tests;

mod memory;

mod rebinding;
