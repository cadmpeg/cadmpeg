// SPDX-License-Identifier: Apache-2.0
//! Decode state, decompression limits, and session lifecycle.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::Cell;
use std::io::SeekFrom;
use std::sync::Arc;

use crate::{CodecError, ReadSeek};

use super::arena::DecodeArena;
use super::budget::{Charge, DecodeBudget, DepthGuard};
use super::demand::{DecodeDemand, Product};
use super::depth::DecodeDepth;
use super::policy::DecodePolicy;
use super::view::{u64_from_index, BoundedCount, View};
use crate::error::resource::{LimitScope, ResourceDimension, ResourceFailure, ResourceLimit};
use crate::space::{ByteRange, SpaceId};

#[derive(Clone, Copy)]
enum ExpansionAllowance {
    Total,
    PerExpand,
}

const RESERVE_CLAMP: usize = 8 * 1024 * 1024;

/// Shared bytes of the root input, summarized by length in `Debug` output.
#[derive(Clone)]
pub(super) struct SourceImage(Arc<[u8]>);

impl std::fmt::Debug for SourceImage {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SourceImage")
            .field("len", &self.0.len())
            .finish()
    }
}

/// Shared monotonic decode state.
#[derive(Debug)]
pub struct DecodeContext<'a> {
    pub(super) arena: &'a DecodeArena,
    demand: DecodeDemand,
    pub(super) budget: DecodeBudget,
    pub(super) derived_spaces: Cell<usize>,
    pub(super) replaced_text: Cell<bool>,
    pub(super) companions: Option<&'a dyn super::companion::Companions>,
    pub(super) spool: Option<&'a dyn super::spool::Spool>,
    pub(super) source_image: Option<SourceImage>,
}

impl<'a> DecodeContext<'a> {
    /// Creates one session before input acquisition and detection.
    pub fn new(
        arena: &'a DecodeArena,
        policy: &DecodePolicy,
        demand: impl Into<DecodeDemand>,
    ) -> Self {
        Self {
            arena,
            demand: demand.into(),
            budget: DecodeBudget::new(*policy, 0),
            derived_spaces: Cell::new(0),
            replaced_text: Cell::new(false),
            companions: None,
            spool: None,
            source_image: None,
        }
    }

    /// Starts post-decode processing with the measured byte length of an already
    /// loaded input. This admits the input-proportional allowances without
    /// keeping another copy of the source bytes. Format-declared counts must
    /// not be used as the input length.
    pub fn for_loaded_input(
        arena: &'a DecodeArena,
        policy: &DecodePolicy,
        input_bytes: u64,
    ) -> Result<Self, CodecError> {
        Self::for_loaded_input_with_demand(arena, policy, input_bytes, DecodeDemand::everything())
    }

    /// Admit a loaded input for validation with the consumer's decode demand.
    pub fn for_loaded_input_with_demand(
        arena: &'a DecodeArena,
        policy: &DecodePolicy,
        input_bytes: u64,
        demand: impl Into<DecodeDemand>,
    ) -> Result<Self, CodecError> {
        let ctx = Self::new(arena, policy, demand);
        ctx.budget
            .charge_for(Charge::Input, input_bytes, "admit loaded input length")?;
        Ok(ctx)
    }

    /// Reads the root input under `max_input_bytes`, copies it into the arena,
    /// registers the root space, establishes input-proportional allowances,
    /// and returns the context and root view.
    pub fn read_root(
        reader: &mut dyn ReadSeek,
        arena: &'a DecodeArena,
        policy: &DecodePolicy,
        demand: impl Into<DecodeDemand>,
    ) -> Result<(Self, View<'a>), CodecError> {
        if reader.seek(SeekFrom::End(0)).is_ok() {
            reader.rewind().map_err(CodecError::Io)?;
        }
        let ctx = Self::new(arena, policy, demand);
        let mut buffer = Vec::new();
        ctx.complete_input(reader, &mut buffer)?;
        let bytes = arena.alloc(buffer.into_boxed_slice());
        Ok((ctx, View::over_space(bytes, SpaceId::ROOT)))
    }

    /// Builds a full-depth context over caller-owned root bytes. The arena still backs any expansions produced during
    /// decode.
    pub fn from_root_bytes(
        bytes: &'a [u8],
        arena: &'a DecodeArena,
        policy: &DecodePolicy,
    ) -> Result<(Self, View<'a>), CodecError> {
        Self::from_root_bytes_at(bytes, arena, policy, DecodeDepth::Design)
    }

    /// Builds a context over caller-owned root bytes that requests `demand`.
    pub fn from_root_bytes_at(
        bytes: &'a [u8],
        arena: &'a DecodeArena,
        policy: &DecodePolicy,
        demand: impl Into<DecodeDemand>,
    ) -> Result<(Self, View<'a>), CodecError> {
        let length = u64_from_index(bytes.len());
        if length > policy.limits.max_input_bytes {
            return Err(ResourceLimit {
                scope: LimitScope::Session,
                dimension: ResourceDimension::InputBytes,
                reason: ResourceFailure::BudgetExceeded,
                limit: policy.limits.max_input_bytes,
                used: length,
                additional: length.abs_diff(policy.limits.max_input_bytes),
                operation: "read_root",
            }
            .into());
        }
        let ctx = DecodeContext {
            arena,
            demand: demand.into(),
            budget: DecodeBudget::new(*policy, length),
            derived_spaces: Cell::new(0),
            replaced_text: Cell::new(false),
            companions: None,
            spool: None,
            source_image: None,
        };
        Ok((ctx, View::over_space(bytes, SpaceId::ROOT)))
    }

    /// Attaches the shared bytes of the root input this session reads.
    ///
    /// Attaching the image charges nothing: the caller has already admitted
    /// the bytes as input. Work lent this session's resources through
    /// [`Self::with_arena`] sees the same image; an independent task resumed
    /// from a [`super::DecodeCheckpoint`] does not.
    #[must_use]
    pub fn with_source_image(mut self, image: Arc<[u8]>) -> Self {
        self.source_image = Some(SourceImage(image));
        self
    }

    /// The shared bytes of the root input, where the session holds them.
    #[must_use]
    pub fn source_image(&self) -> Option<&Arc<[u8]>> {
        self.source_image.as_ref().map(|image| &image.0)
    }

    /// Returns the decode policy in force.
    pub fn policy(&self) -> &DecodePolicy {
        self.budget.policy()
    }

    /// Returns what the caller reads.
    pub fn demand(&self) -> DecodeDemand {
        self.demand
    }

    /// Returns the depth the caller requested.
    pub fn depth(&self) -> DecodeDepth {
        self.demand.depth()
    }

    /// Returns whether the caller reads `product`.
    pub fn wants(&self, product: Product) -> bool {
        self.demand.wants(product)
    }

    /// Whether the caller reads the native namespace of `codec`.
    pub fn wants_native(&self, codec: &str) -> bool {
        self.demand.wants_native(codec)
    }

    /// Returns whether the caller requested only the container layer.
    pub fn container_only(&self) -> bool {
        self.depth() == DecodeDepth::Container
    }

    fn decompression_allowance(&self) -> u64 {
        self.budget.decompression_allowance()
    }

    /// The largest size one expansion may declare: the smaller of
    /// `max_decompressed_bytes_per_expand` and its input-proportional
    /// allowance.
    ///
    /// A codec compares a declared expansion size against it before
    /// [`DecodeContext::begin_expand`], so a declared size above it is a
    /// per-input bound that skips one member instead of fusing the session.
    #[must_use]
    pub fn per_expand_allowance(&self) -> u64 {
        self.policy()
            .per_expand_allowance(self.budget.input_bytes())
    }

    /// Charges `bytes` that the session reads from memory as input, as a
    /// writer reads its retained source: under `max_input_bytes`, and
    /// raising the input-proportional allowances as a read root does.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::ResourceLimit`] where the input ceiling refuses
    /// the charge or a refusal already fused the session.
    pub fn charge_input(&self, bytes: u64, operation: &'static str) -> Result<(), CodecError> {
        self.budget.charge_for(Charge::Input, bytes, operation)
    }

    /// Opens `bytes`, held in memory, as input of this session: charges them
    /// as [`Self::charge_input`] does and returns a view over them in an
    /// address space of their own. A writer reads a buffer it holds through
    /// this, so the reading counts against the caller's ceilings.
    ///
    /// # Errors
    ///
    /// Returns [`CodecError::ResourceLimit`] where the input ceiling refuses
    /// the bytes or a refusal already fused the session.
    pub fn open_input<'v>(
        &self,
        bytes: &'v [u8],
        operation: &'static str,
    ) -> Result<View<'v>, CodecError> {
        self.charge_input(u64_from_index(bytes.len()), operation)?;
        let space = self.allocate_space()?;
        Ok(View::over_space(bytes, space))
    }

    /// Charges bytes that decoded output keeps for the rest of the session.
    ///
    /// This is the one retained-bytes chokepoint: native record text, arena
    /// buffers, and retained copies of source bytes call it. Temporary and
    /// derived storage is not charged.
    pub fn retain_bytes(&self, bytes: u64, operation: &'static str) -> Result<(), CodecError> {
        self.budget
            .retain_bytes(bytes, operation)
            .map_err(Into::into)
    }

    /// Charges a text that decoded output keeps, and copies it.
    pub fn retain_text(&self, text: &str, operation: &'static str) -> Result<String, CodecError> {
        self.retain_bytes(u64_from_index(text.len()), operation)?;
        Ok(text.to_owned())
    }

    /// Retained bytes the session can still afford: the retained-byte
    /// allowance (the smaller of `max_retained_bytes` and the
    /// input-proportional allowance) minus the bytes already retained, or zero
    /// after a refusal fused the session.
    ///
    /// A codec uses this only to decide whether to skip optional enrichment
    /// before it builds the enrichment, and reports the skip as a loss. It
    /// does not reserve anything: the bytes the codec keeps are still charged
    /// through [`DecodeContext::retain_bytes`], which can still refuse.
    #[must_use]
    pub fn retained_bytes_available(&self) -> u64 {
        self.budget.retained_bytes_available()
    }

    pub(super) fn allocate_space(&self) -> Result<SpaceId, CodecError> {
        let used = self.derived_spaces.get();
        self.budget.record(super::transaction::Event::Space(used));
        let index = used.checked_add(1).ok_or_else(|| {
            CodecError::NotImplemented("decode address spaces are exhausted".into())
        })?;
        self.derived_spaces.set(index);
        Ok(SpaceId::from_index(index))
    }

    fn fuse(
        &self,
        reason: ResourceFailure,
        allowance: ExpansionAllowance,
        amount: u64,
        operation: &'static str,
    ) -> CodecError {
        let (scope, limit) = match allowance {
            ExpansionAllowance::Total => (LimitScope::Session, self.decompression_allowance()),
            ExpansionAllowance::PerExpand => (LimitScope::Part, self.per_expand_allowance()),
        };
        self.budget
            .refuse_resource(ResourceLimit {
                scope,
                dimension: ResourceDimension::DecompressedBytes,
                reason,
                limit,
                used: self.budget.decompressed_used(),
                additional: amount,
                operation,
            })
            .into()
    }

    /// Allocates `count` copies of `value` with fallible allocation.
    ///
    /// Use this instead of `vec![value; parsed_count]` for a count read from
    /// the input; validate the count against the bytes it describes first
    /// (`View::counted`, `bounded_len`). A count still held as a
    /// [`BoundedCount`] goes through [`DecodeContext::alloc_filled_bounded`].
    pub fn alloc_filled<T: Clone>(
        &self,
        count: usize,
        value: T,
        operation: &'static str,
    ) -> Result<Vec<T>, CodecError> {
        let mut values = Vec::new();
        values.try_reserve_exact(count).map_err(|_| {
            self.budget
                .retained_allocation_failed(u64_from_index(count), operation)
        })?;
        if let Some(rest) = count.checked_sub(1) {
            for _ in 0..rest {
                values.push(value.clone());
            }
            values.push(value);
        }
        Ok(values)
    }

    /// Allocates one copy of `value` per element of a count proven against the
    /// input, with the fallible allocation of [`DecodeContext::alloc_filled`].
    ///
    /// The count bounds the elements the input can hold, not the bytes the
    /// elements occupy in memory.
    pub fn alloc_filled_bounded<T: Clone>(
        &self,
        count: BoundedCount,
        value: T,
        operation: &'static str,
    ) -> Result<Vec<T>, CodecError> {
        self.alloc_filled(count.get(), value, operation)
    }

    /// Charges admitted entities.
    pub fn charge_entities(&self, count: u64, operation: &'static str) -> Result<(), CodecError> {
        self.budget.charge_for(Charge::Entities, count, operation)
    }

    /// Admits the bytes and records of one optional output together.
    ///
    /// If either limit refuses, neither counter advances and the session
    /// remains usable. A refusal already in force is returned unchanged.
    pub fn admit_optional(
        &self,
        bytes: u64,
        entities: u64,
        operation: &'static str,
    ) -> Result<(), ResourceLimit> {
        self.budget.admit_optional(bytes, entities, operation)
    }

    /// Charges entities newly present since `admitted`, then advances `admitted`.
    ///
    /// Codecs call this at admission boundaries so `max_entities` refuses further
    /// work instead of only reporting after a finished IR is built.
    pub fn admit_entities(
        &self,
        current: u64,
        admitted: &mut u64,
        operation: &'static str,
    ) -> Result<(), CodecError> {
        if current < *admitted {
            *admitted = current;
            return Ok(());
        }
        let additional = current.abs_diff(*admitted);
        self.charge_entities(additional, operation)?;
        *admitted = current;
        Ok(())
    }

    /// Enters one recursive nesting level until the returned guard is dropped.
    pub fn enter_nested(&self, operation: &'static str) -> Result<DepthGuard<'_>, CodecError> {
        self.enter_nested_limit(operation).map_err(Into::into)
    }

    /// The nesting levels [`Self::enter_nested`] admits below the current
    /// depth before it refuses. Reading it charges nothing.
    pub fn nesting_headroom(&self) -> u64 {
        self.budget.nesting_headroom()
    }

    /// Enters one nesting level with a resource-only refusal.
    pub fn enter_nested_limit(
        &self,
        operation: &'static str,
    ) -> Result<DepthGuard<'_>, ResourceLimit> {
        self.budget.enter_nested(operation)
    }

    /// Returns the resource refusal that has fused this decode session.
    pub fn resource_refusal(&self) -> Option<ResourceLimit> {
        self.budget.fused()
    }

    /// Begins an expansion whose output is charged incrementally and becomes
    /// available only after successful finalization.
    pub fn begin_expand(&self, spec: ExpandSpec) -> Result<ExpandWriter<'_, 'a>, CodecError> {
        self.budget.record(super::transaction::Event::Expand(spec));
        self.admit_expand(spec)?;
        let mut buffer: Vec<u8> = Vec::new();
        let reserve = match spec {
            ExpandSpec::Exact(size) => match usize::try_from(size) {
                Ok(size) => size.min(RESERVE_CLAMP),
                Err(_) => RESERVE_CLAMP,
            },
            ExpandSpec::Unknown => 0,
        };
        if reserve > 0 {
            buffer.try_reserve(reserve).map_err(|_| {
                self.fuse(
                    ResourceFailure::AllocationFailed,
                    ExpansionAllowance::PerExpand,
                    u64_from_index(reserve),
                    "begin_expand",
                )
            })?;
        }
        Ok(ExpandWriter {
            ctx: self,
            spec,
            buffer,
        })
    }

    /// When the session ceiling still has room, a single oversized request
    /// above `per_expand_allowance` remains `LimitScope::Part` so `run_part`
    /// can isolate a corrupt entry declaration. Once the session ceiling is
    /// exhausted (or starved to zero), any non-zero expansion must surface as
    /// `LimitScope::Session` even when `per_expand_allowance` is also zero.
    fn admit_session_remaining(
        &self,
        amount: u64,
        operation: &'static str,
    ) -> Result<(), CodecError> {
        if amount > 0
            && self
                .decompression_allowance()
                .checked_sub(self.budget.decompressed_used())
                .is_none_or(|remaining| remaining == 0)
        {
            return Err(self.fuse(
                ResourceFailure::BudgetExceeded,
                ExpansionAllowance::Total,
                amount,
                operation,
            ));
        }
        Ok(())
    }

    pub(super) fn admit_expand(&self, spec: ExpandSpec) -> Result<(), CodecError> {
        if let Some(limit) = self.budget.fused() {
            return Err(CodecError::ResourceLimit(limit));
        }
        if let ExpandSpec::Exact(size) = spec {
            self.admit_session_remaining(size, "begin_expand")?;
            let per_expand = self.per_expand_allowance();
            if size > per_expand {
                return Err(self.fuse(
                    ResourceFailure::BudgetExceeded,
                    ExpansionAllowance::PerExpand,
                    size,
                    "begin_expand",
                ));
            }
            if self
                .decompression_allowance()
                .checked_sub(self.budget.decompressed_used())
                .is_none_or(|remaining| size > remaining)
            {
                return Err(self.fuse(
                    ResourceFailure::BudgetExceeded,
                    ExpansionAllowance::Total,
                    size,
                    "begin_expand",
                ));
            }
        }
        Ok(())
    }

    fn concat_slices<'b>(
        &self,
        inputs: impl Iterator<Item = &'b [u8]> + Clone,
        empty_message: &'static str,
        operation: &'static str,
    ) -> Result<Vec<u8>, CodecError> {
        if let Some(limit) = self.budget.fused() {
            return Err(CodecError::ResourceLimit(limit));
        }
        if inputs.clone().next().is_none() {
            return Err(CodecError::Malformed(empty_message.into()));
        }
        let total = inputs.clone().try_fold(0_usize, |total, slice| {
            total.checked_add(slice.len()).ok_or_else(|| {
                self.budget.refuse(
                    ResourceDimension::RetainedBytes,
                    ResourceFailure::BudgetExceeded,
                    self.budget.policy().limits.max_retained_bytes,
                    u64_from_index(total),
                    u64_from_index(slice.len()),
                    operation,
                )
            })
        })?;
        let total_bytes = u64_from_index(total);
        self.retain_bytes(total_bytes, operation)?;
        let mut buffer = Vec::new();
        buffer.try_reserve_exact(total).map_err(|_| {
            self.budget
                .retained_allocation_failed(total_bytes, operation)
        })?;
        for slice in inputs {
            buffer.extend_from_slice(slice);
        }
        Ok(buffer)
    }

    /// Copies several input extents into one derived view.
    pub fn concat_views(&self, inputs: &[View<'_>]) -> Result<View<'a>, CodecError> {
        let buffer = self.concat_slices(
            inputs.iter().map(|view| view.window()),
            "cannot concatenate an empty view list",
            "concat_views",
        )?;
        let bytes = self.arena.alloc(buffer.into_boxed_slice());
        let space = self.allocate_space()?;
        Ok(View::over_space(bytes, space))
    }

    /// An owned copy of `bytes`, charged as retained.
    ///
    /// # Errors
    ///
    /// Returns the retained-byte refusal.
    pub fn retained_copy(
        &self,
        bytes: &[u8],
        operation: &'static str,
    ) -> Result<Vec<u8>, CodecError> {
        self.retain_bytes(u64_from_index(bytes.len()), operation)?;
        Ok(bytes.to_vec())
    }

    /// Concatenates chunks into one retained buffer without an arena copy.
    pub fn concat_retained(
        &self,
        inputs: &[impl AsRef<[u8]>],
        operation: &'static str,
    ) -> Result<Vec<u8>, CodecError> {
        self.concat_slices(
            inputs.iter().map(AsRef::as_ref),
            "cannot concatenate an empty buffer list",
            operation,
        )
    }

    /// Registers a stored (uncompressed) child range as a space that borrows
    /// the parent bytes without copying.
    ///
    /// `range` is expressed in the parent view's own space coordinates and must
    /// lie within the parent window; a range that escapes the parent is refused
    /// here, at the request site, exactly as [`View::child`] refuses. No bytes
    /// are copied. It is the archive-entry counterpart of [`DecodeContext::begin_expand`] —
    /// stored ZIP entries take this path, compressed ones take the expander.
    /// Registration still refuses on a fused context so a stored entry cannot be
    /// admitted after a refusal.
    pub fn register_slice<'v>(
        &self,
        parent: View<'v>,
        range: ByteRange,
    ) -> Result<View<'v>, CodecError> {
        if let Some(limit) = self.budget.fused() {
            return Err(CodecError::ResourceLimit(limit));
        }
        let start = usize::try_from(range.start).ok();
        let end = usize::try_from(range.end).ok();
        let child = start
            .zip(end)
            .and_then(|(start, end)| parent.child(start, end))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "stored slice [{}, {}) escapes parent space {}",
                    range.start,
                    range.end,
                    parent.space().index()
                ))
            })?;

        let space = self.allocate_space()?;
        Ok(View::over_space(child.window(), space))
    }

    /// Closes a decode or inspection session, returning a fused resource error
    /// even when codec code swallowed the charge that caused it.
    pub fn finish_session(self) -> Result<(), CodecError> {
        if let Some(limit) = self.budget.fused() {
            return Err(CodecError::ResourceLimit(limit));
        }
        Ok(())
    }
}

/// How much output an expansion is expected to produce.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpandSpec {
    /// A declared exact size, enforced per-write and at finalize.
    Exact(u64),
    /// No trustworthy declared size: the decompression limits apply.
    Unknown,
}

/// Writes decompressed output under incremental charging.
#[derive(Debug)]
pub struct ExpandWriter<'ctx, 'a> {
    ctx: &'ctx DecodeContext<'a>,
    spec: ExpandSpec,
    buffer: Vec<u8>,
}

impl<'a> ExpandWriter<'_, 'a> {
    /// Appends decompressed output, charging before it is retained.
    pub fn write(&mut self, data: &[u8]) -> Result<(), CodecError> {
        let len = u64_from_index(data.len());
        let new_written = self.written().checked_add(len).ok_or_else(|| {
            self.ctx.fuse(
                ResourceFailure::BudgetExceeded,
                ExpansionAllowance::PerExpand,
                len,
                "expand_write",
            )
        })?;
        match self.spec {
            ExpandSpec::Exact(size) if new_written > size => {
                return Err(CodecError::malformed(format_args!(
                    "expansion exceeded declared exact size {size}"
                )))
            }
            _ => {}
        }
        self.ctx.admit_session_remaining(len, "expand_write")?;
        let per_expand = self.ctx.per_expand_allowance();
        if new_written > per_expand {
            return Err(self.ctx.fuse(
                ResourceFailure::BudgetExceeded,
                ExpansionAllowance::PerExpand,
                len,
                "expand_write",
            ));
        }
        self.ctx
            .budget
            .charge_for(Charge::Decompressed, len, "expand_write")?;
        self.buffer.try_reserve(data.len()).map_err(|_| {
            self.ctx.fuse(
                ResourceFailure::AllocationFailed,
                ExpansionAllowance::PerExpand,
                len,
                "expand_write",
            )
        })?;
        self.buffer.extend_from_slice(data);
        Ok(())
    }

    /// Finalizes the expansion, stores it in the arena, and registers its space.
    pub fn finalize(self) -> Result<View<'a>, CodecError> {
        self.check_exact()?;
        let bytes = self.ctx.arena.alloc(self.buffer.into_boxed_slice());
        let space = self.ctx.allocate_space()?;
        Ok(View::over_space(bytes, space))
    }

    /// Finalizes an expansion directly into a caller-owned buffer.
    /// The expansion budget already admits its bytes, so no retained copy occurs.
    pub fn finalize_owned(self) -> Result<Vec<u8>, CodecError> {
        self.check_exact()?;
        Ok(self.buffer)
    }

    fn check_exact(&self) -> Result<(), CodecError> {
        if let ExpandSpec::Exact(size) = self.spec {
            if self.written() != size {
                return Err(CodecError::malformed(format_args!(
                    "expansion produced {} of declared exact {size} bytes",
                    self.written()
                )));
            }
        }
        Ok(())
    }

    /// Returns how many bytes have been written so far.
    pub fn written(&self) -> u64 {
        u64_from_index(self.buffer.len())
    }
}

#[cfg(test)]
mod tests {
    use super::super::view::bounded_count;
    use super::{
        ByteRange, DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, ResourceDimension,
        ResourceFailure,
    };

    use std::io::{self, Cursor, Read, Seek, SeekFrom};

    struct RewindFails(Cursor<Vec<u8>>);

    impl Read for RewindFails {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.0.read(buffer)
        }
    }

    impl Seek for RewindFails {
        fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
            if position == SeekFrom::Start(0) {
                Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "rewind denied",
                ))
            } else {
                self.0.seek(position)
            }
        }
    }

    #[test]
    fn root_reader_preserves_bytes_across_fixed_chunk_boundaries() {
        let mut bytes = vec![0x5a_u8; 8193];
        bytes[8192] = 0x7f;
        let mut reader = Cursor::new(bytes.clone());
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::read_root(
            &mut reader,
            &arena,
            &DecodePolicy::default(),
            DecodeDepth::Design,
        )
        .expect("root is admitted");
        assert_eq!(root.window(), bytes.as_slice());
    }

    #[test]
    fn root_reader_propagates_failed_rewind_after_a_successful_size_probe() {
        let arena = DecodeArena::new();
        let mut reader = RewindFails(Cursor::new(b"not empty".to_vec()));
        assert!(matches!(
            DecodeContext::read_root(
                &mut reader,
                &arena,
                &DecodePolicy::default(),
                DecodeDepth::Design
            ),
            Err(crate::CodecError::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied
        ));
    }

    #[test]
    fn a_bounded_allocation_holds_exactly_the_proven_count() {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&[0; 12], &arena, &DecodePolicy::default())
                .expect("test input fits the policy");
        for (declared, expected) in [(0, vec![]), (3, vec![7_u32, 7, 7])] {
            let count = root.counted(declared, 4).expect("the count fits the input");
            let values = ctx
                .alloc_filled_bounded(count, 7_u32, "bounded test values")
                .expect("a small allocation succeeds");
            assert_eq!(values, expected);
            assert_eq!(values.capacity(), expected.len());
        }
        ctx.finish_session().expect("no allocation was refused");
    }

    #[test]
    fn a_refused_bounded_allocation_fuses_the_session() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(b"x", &arena, &DecodePolicy::default())
            .expect("test input fits the policy");
        let count = bounded_count(u64::MAX, 1, usize::MAX).expect("the count fits the extent");
        let error = ctx
            .alloc_filled_bounded(count, 0_u8, "bounded test values")
            .expect_err("the allocation exceeds the address space");
        let crate::CodecError::ResourceLimit(limit) = error else {
            panic!("expected a resource refusal, got {error:?}");
        };
        assert_eq!(limit.dimension, ResourceDimension::RetainedBytes);
        assert_eq!(limit.reason, ResourceFailure::AllocationFailed);
        assert_eq!(limit.additional, u64::MAX);
        assert_eq!(limit.operation, "bounded test values");
        assert!(ctx.charge_entities(1, "later work").is_err());
        assert!(ctx.finish_session().is_err());
    }

    #[test]
    fn exhausted_space_ids_refuse_registration_without_reusing_an_id() {
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(b"x", &arena, &DecodePolicy::default())
            .expect("test input fits the policy");
        ctx.derived_spaces.set(usize::MAX - 1);
        let range = ByteRange { start: 0, end: 1 };
        let view = ctx
            .register_slice(root, range)
            .expect("maximum space id is allocatable");
        assert_eq!(view.space().index(), usize::MAX);
        let error = ctx
            .register_slice(root, range)
            .expect_err("space IDs are exhausted");
        assert!(matches!(error, crate::CodecError::NotImplemented(_)));
        assert!(ctx.register_slice(root, range).is_err());
    }

    #[test]
    fn lent_work_shares_the_source_image_and_a_resumed_task_holds_none() {
        let image: std::sync::Arc<[u8]> = std::sync::Arc::from(&b"root image"[..]);
        let arena = DecodeArena::new();
        let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
        assert!(ctx.source_image().is_none());
        let ctx = ctx.with_source_image(std::sync::Arc::clone(&image));
        let shared = |ctx: &DecodeContext<'_>| {
            ctx.source_image()
                .is_some_and(|held| std::sync::Arc::ptr_eq(held, &image))
        };
        assert!(shared(&ctx));
        assert!(format!("{ctx:?}").contains("SourceImage { len: 10 }"));

        let lent_arena = DecodeArena::new();
        assert!(ctx.with_arena(&lent_arena, shared));
        assert!(ctx.with_arena_nesting(&lent_arena, 4, shared));
        assert!(ctx.with_arena(&lent_arena, |lent| {
            let nested = DecodeArena::new();
            lent.with_arena(&nested, shared)
        }));
        assert!(shared(&ctx));

        let resumed_arena = DecodeArena::new();
        let resumed = ctx.checkpoint().resume(&resumed_arena);
        assert!(resumed.source_image().is_none());
        assert_eq!(std::sync::Arc::strong_count(&image), 2);
    }
}
