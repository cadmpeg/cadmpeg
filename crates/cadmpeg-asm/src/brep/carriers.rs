// SPDX-License-Identifier: Apache-2.0
//! Carrier geometry decoded once for the record tables of one stream.
//!
//! The states of a history are record tables of one stream that share most
//! of their records. A carrier decode reads the tokens of its record and the
//! stream's subtype table, so a record that several tables hold decodes to
//! the same carrier in each. [`StreamCarriers`] keeps each carrier that the
//! last table decodes or takes, with the resource operations its decode
//! made, and the next table takes it where its context accepts those
//! operations. A table decodes again each record whose carrier is not kept
//! or whose operations its context does not accept, so every table decodes
//! with the outputs and the charges of its own decode.

use crate::nurbs::core::SurfaceCacheFit;
use std::cell::{Cell, RefCell};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use crate::history::{ArchiveRecordId, ArchivedRecord};
use crate::nurbs::proc_curve::{CachelessCurveSupports, DecodedProceduralCurve, HelixDefinition};
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::nurbs::toks::{ReferenceReach, SubtypeTable};
use crate::sab::{Token, TokenSlice};

/// The subtype table of one stream and the carriers decoded from the
/// records of its record tables.
pub struct StreamCarriers<'t> {
    table: &'t SubtypeTable,
    reach: RefCell<ReferenceReach>,
    tables: Cell<u64>,
    reach_only: bool,
    frozen: Option<Arc<FrozenCarriers>>,
    procedural_surfaces: Decoded<DecodedProceduralSurface>,
    surface_caches: Decoded<NurbsSurface>,
    untyped_surface_caches: Decoded<NurbsSurface>,
    procedural_curves: Decoded<DecodedProceduralCurve>,
    cacheless_curves: Decoded<HelixDefinition>,
    isolines: Decoded<NurbsCurve>,
    pcurves: Decoded<(PcurveNurbs, bool)>,
}

/// Immutable carriers extracted from a decoded head state and shared across
/// parallel segment workers with zero locks or duplication.
pub struct FrozenCarriers {
    procedural_surfaces: FrozenMap<DecodedProceduralSurface>,
    surface_caches: FrozenMap<NurbsSurface>,
    untyped_surface_caches: FrozenMap<NurbsSurface>,
    procedural_curves: FrozenMap<DecodedProceduralCurve>,
    cacheless_curves: FrozenMap<HelixDefinition>,
    isolines: FrozenMap<NurbsCurve>,
    pcurves: FrozenMap<(PcurveNurbs, bool)>,
}

/// Key identifying a cached carrier decode: either an opaque archive-scoped
/// record identity (which pins zero [`TokenSlice`] slabs) or a legacy
/// token-slice pointer address pinned by an owned [`TokenSlice`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CarrierKey {
    /// Archive-scoped identity minted by `ArchiveLease` / `BoundRevisions`.
    Archive {
        /// Opaque archive-scoped record identity.
        id: ArchiveRecordId,
        /// Carrier selector (`0` for non-pcurve carriers; pcurve selector otherwise).
        selector: i64,
    },
    /// Legacy pointer-address key pinned by an owned `TokenSlice`.
    Tokens {
        /// Start pointer address of the pinned `TokenSlice`.
        addr: usize,
        /// Carrier selector.
        selector: i64,
    },
}

type FrozenMap<T> = crate::fast_hash::FastMap<CarrierKey, FrozenKept<T>>;

struct FrozenKept<T> {
    keep_alive: Option<TokenSlice>,
    value: Option<T>,
    trace: DecodeTrace,
}

impl FrozenCarriers {
    /// Number of carrier entries stored in the frozen snapshot.
    #[must_use]
    pub fn cached_count(&self) -> usize {
        self.procedural_surfaces.len()
            + self.surface_caches.len()
            + self.untyped_surface_caches.len()
            + self.procedural_curves.len()
            + self.cacheless_curves.len()
            + self.isolines.len()
            + self.pcurves.len()
    }

    /// Number of frozen entries that pin a legacy [`TokenSlice`] slab.
    /// Entries keyed by [`CarrierKey::Archive`] pin zero slabs.
    #[must_use]
    pub fn pinned_token_slice_count(&self) -> usize {
        fn count_pins<T>(map: &FrozenMap<T>) -> usize {
            map.values()
                .filter(|entry| entry.keep_alive.is_some())
                .count()
        }
        count_pins(&self.procedural_surfaces)
            + count_pins(&self.surface_caches)
            + count_pins(&self.untyped_surface_caches)
            + count_pins(&self.procedural_curves)
            + count_pins(&self.cacheless_curves)
            + count_pins(&self.isolines)
            + count_pins(&self.pcurves)
    }
}

fn freeze_map<T>(decoded: Decoded<T>) -> FrozenMap<T> {
    decoded
        .0
        .into_inner()
        .into_iter()
        .map(|(key, kept)| {
            let Kept {
                keep_alive,
                value,
                trace,
                ..
            } = kept;
            (
                key,
                FrozenKept {
                    keep_alive,
                    value,
                    trace,
                },
            )
        })
        .collect()
}

impl<'t> StreamCarriers<'t> {
    /// No decoded carriers of the stream whose subtype table is `table`.
    #[must_use]
    pub fn new(table: &'t SubtypeTable) -> Self {
        Self {
            table,
            reach: RefCell::new(ReferenceReach::new(table)),
            tables: Cell::new(0),
            reach_only: false,
            frozen: None,
            procedural_surfaces: Decoded::default(),
            surface_caches: Decoded::default(),
            untyped_surface_caches: Decoded::default(),
            procedural_curves: Decoded::default(),
            cacheless_curves: Decoded::default(),
            isolines: Decoded::default(),
            pcurves: Decoded::default(),
        }
    }

    /// Subtype-reach tracker that records references without caching decoded
    /// carrier payloads.
    #[must_use]
    pub fn reach_only(table: &'t SubtypeTable) -> Self {
        Self {
            reach_only: true,
            ..Self::new(table)
        }
    }

    #[inline]
    fn cache(&self) -> Option<&Self> {
        (!self.reach_only).then_some(self)
    }

    /// Empty thread-local carrier delta backed by shared immutable head carriers.
    #[must_use]
    pub fn with_frozen(table: &'t SubtypeTable, frozen: Arc<FrozenCarriers>) -> Self {
        Self {
            frozen: Some(frozen),
            ..Self::new(table)
        }
    }

    /// Consume this cache into an immutable snapshot sharable across threads.
    #[must_use]
    pub fn into_frozen(self) -> FrozenCarriers {
        FrozenCarriers {
            procedural_surfaces: freeze_map(self.procedural_surfaces),
            surface_caches: freeze_map(self.surface_caches),
            untyped_surface_caches: freeze_map(self.untyped_surface_caches),
            procedural_curves: freeze_map(self.procedural_curves),
            cacheless_curves: freeze_map(self.cacheless_curves),
            isolines: freeze_map(self.isolines),
            pcurves: freeze_map(self.pcurves),
        }
    }

    /// The subtype table of the stream.
    #[must_use]
    pub fn table(&self) -> &'t SubtypeTable {
        self.table
    }

    pub(super) fn reach(&self) -> std::cell::RefMut<'_, ReferenceReach> {
        self.reach.borrow_mut()
    }

    /// Drop the carriers that the last decoded record table did not decode
    /// or take, and start the next table.
    pub fn end_table(&self) {
        let table = self.tables.get();
        self.procedural_surfaces.keep(table);
        self.surface_caches.keep(table);
        self.untyped_surface_caches.keep(table);
        self.procedural_curves.keep(table);
        self.cacheless_curves.keep(table);
        self.isolines.keep(table);
        self.pcurves.keep(table);
        self.tables.set(table + 1);
    }

    /// Drops all cached carriers so cold decodes do not retain a full second
    /// copy of decoded NURBS payloads across subsequent steps.
    pub fn clear(&self) {
        self.procedural_surfaces.clear();
        self.surface_caches.clear();
        self.untyped_surface_caches.clear();
        self.procedural_curves.clear();
        self.cacheless_curves.clear();
        self.isolines.clear();
        self.pcurves.clear();
    }

    /// Number of carrier entries currently cached.
    #[must_use]
    pub fn cached_count(&self) -> usize {
        self.procedural_surfaces.len()
            + self.surface_caches.len()
            + self.untyped_surface_caches.len()
            + self.procedural_curves.len()
            + self.cacheless_curves.len()
            + self.isolines.len()
            + self.pcurves.len()
    }

    /// Number of live entries that pin a legacy [`TokenSlice`] slab.
    /// Entries keyed by [`CarrierKey::Archive`] pin zero slabs.
    #[must_use]
    pub fn pinned_token_slice_count(&self) -> usize {
        self.procedural_surfaces.pinned_count()
            + self.surface_caches.pinned_count()
            + self.untyped_surface_caches.pinned_count()
            + self.procedural_curves.pinned_count()
            + self.cacheless_curves.pinned_count()
            + self.isolines.pinned_count()
            + self.pcurves.pinned_count()
    }

    fn decode_archived<T: Clone>(
        &self,
        ctx: &DecodeContext<'_>,
        (live, frozen): CarrierMaps<'t, T>,
        id: ArchiveRecordId,
        selector: i64,
        run: impl FnOnce() -> Option<Result<T, CodecError>>,
    ) -> Option<Result<T, CodecError>> {
        let shared = self.cache().map(|shared| {
            (
                live(shared),
                shared.frozen.as_deref().map(frozen),
                shared.tables.get(),
            )
        });
        decode_keyed(shared, ctx, CarrierKey::Archive { id, selector }, None, run)
    }

    /// Decode and cache a procedural surface from an [`ArchivedRecord`] under
    /// [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_procedural_surface(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<DecodedProceduralSurface, CodecError>> {
        let tokens = &record.as_record().tokens;
        self.decode_archived(
            ctx,
            (
                |live| &live.procedural_surfaces,
                |frozen| &frozen.procedural_surfaces,
            ),
            record.id(),
            0,
            || {
                crate::nurbs::proc_surface::procedural_surface_resolving_refs(
                    ctx, tokens, self.table,
                )
            },
        )
    }

    /// Decode and cache a typed surface B-spline cache from an
    /// [`ArchivedRecord`] under [`CarrierKey::Archive`], pinning zero
    /// [`TokenSlice`] slabs.
    pub fn decode_archived_surface_cache(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        let tokens = &record.as_record().tokens;
        self.decode_archived(
            ctx,
            (|live| &live.surface_caches, |frozen| &frozen.surface_caches),
            record.id(),
            0,
            || {
                crate::nurbs::core::surface_cache_resolving_refs(
                    ctx,
                    tokens,
                    self.table,
                    SurfaceCacheFit::OnConstruction,
                )
            },
        )
    }

    /// Decode and cache an untyped surface B-spline cache from an
    /// [`ArchivedRecord`] under [`CarrierKey::Archive`], pinning zero
    /// [`TokenSlice`] slabs.
    pub fn decode_archived_untyped_surface_cache(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        let tokens = &record.as_record().tokens;
        self.decode_archived(
            ctx,
            (
                |live| &live.untyped_surface_caches,
                |frozen| &frozen.untyped_surface_caches,
            ),
            record.id(),
            0,
            || {
                crate::nurbs::core::surface_cache_resolving_refs(
                    ctx,
                    tokens,
                    self.table,
                    SurfaceCacheFit::OnCache,
                )
            },
        )
    }

    /// Decode and cache a procedural curve from an [`ArchivedRecord`] under
    /// [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_procedural_curve(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<DecodedProceduralCurve, CodecError>> {
        let tokens = &record.as_record().tokens;
        self.decode_archived(
            ctx,
            (
                |live| &live.procedural_curves,
                |frozen| &frozen.procedural_curves,
            ),
            record.id(),
            0,
            || crate::nurbs::proc_curve::procedural_curve_resolving_refs(ctx, tokens, self.table),
        )
    }

    /// Decode and cache a cacheless helix curve from an [`ArchivedRecord`]
    /// under [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_cacheless_curve(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<HelixDefinition, CodecError>> {
        let tokens = &record.as_record().tokens;
        self.decode_archived(
            ctx,
            (
                |live| &live.cacheless_curves,
                |frozen| &frozen.cacheless_curves,
            ),
            record.id(),
            0,
            || {
                crate::nurbs::proc_curve::cacheless_procedural_curve_resolving_refs(
                    ctx, tokens, self.table,
                )
            },
        )
    }

    /// Decode and cache a `par_int_cur` isoline from an [`ArchivedRecord`]
    /// under [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_isoline(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<NurbsCurve, CodecError>> {
        let tokens = &record.as_record().tokens;
        self.decode_archived(
            ctx,
            (|live| &live.isolines, |frozen| &frozen.isolines),
            record.id(),
            0,
            || crate::nurbs::proc_curve::par_int_cur_isoline(ctx, tokens, Some(self.table)),
        )
    }

    /// Decode and cache a parameter-space curve from an [`ArchivedRecord`]
    /// under [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_pcurve(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
        selector: i64,
    ) -> Option<Result<(PcurveNurbs, bool), CodecError>> {
        let tokens = &record.as_record().tokens;
        self.decode_archived(
            ctx,
            (|live| &live.pcurves, |frozen| &frozen.pcurves),
            record.id(),
            selector,
            || {
                crate::nurbs::proc_curve::pcurve_for_selector_with_construction(
                    ctx,
                    tokens,
                    selector,
                    self.table,
                    &|| self.decode_archived_procedural_curve(ctx, record),
                )
            },
        )
    }
}

#[derive(Clone, Copy)]
pub(super) struct CarrierDecodes<'a> {
    pub(super) table: &'a SubtypeTable,
    pub(super) shared: Option<&'a StreamCarriers<'a>>,
}

type CarrierMaps<'a, T> = (
    for<'s> fn(&'s StreamCarriers<'a>) -> &'s Decoded<T>,
    fn(&FrozenCarriers) -> &FrozenMap<T>,
);

impl<'a> CarrierDecodes<'a> {
    fn cached<T: Clone>(
        self,
        ctx: &DecodeContext<'_>,
        (live, frozen): CarrierMaps<'a, T>,
        key: (&TokenSlice, i64),
        run: impl FnOnce() -> Option<Result<T, CodecError>>,
    ) -> Option<Result<T, CodecError>> {
        let shared = self.shared.and_then(StreamCarriers::cache).map(|shared| {
            (
                live(shared),
                shared.frozen.as_deref().map(frozen),
                shared.tables.get(),
            )
        });
        decode(shared, ctx, key, run)
    }

    pub(super) fn procedural_surface(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<DecodedProceduralSurface, CodecError>> {
        self.cached(
            ctx,
            (
                |live| &live.procedural_surfaces,
                |frozen| &frozen.procedural_surfaces,
            ),
            (tokens, 0),
            || {
                crate::nurbs::proc_surface::procedural_surface_resolving_refs(
                    ctx, tokens, self.table,
                )
            },
        )
    }

    pub(super) fn surface_cache(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        self.cached(
            ctx,
            (|live| &live.surface_caches, |frozen| &frozen.surface_caches),
            (tokens, 0),
            || {
                crate::nurbs::core::surface_cache_resolving_refs(
                    ctx,
                    tokens,
                    self.table,
                    SurfaceCacheFit::OnConstruction,
                )
            },
        )
    }

    pub(super) fn untyped_surface_cache(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        self.cached(
            ctx,
            (
                |live| &live.untyped_surface_caches,
                |frozen| &frozen.untyped_surface_caches,
            ),
            (tokens, 0),
            || {
                crate::nurbs::core::surface_cache_resolving_refs(
                    ctx,
                    tokens,
                    self.table,
                    SurfaceCacheFit::OnCache,
                )
            },
        )
    }

    pub(super) fn procedural_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<DecodedProceduralCurve, CodecError>> {
        self.cached(
            ctx,
            (
                |live| &live.procedural_curves,
                |frozen| &frozen.procedural_curves,
            ),
            (tokens, 0),
            || crate::nurbs::proc_curve::procedural_curve_resolving_refs(ctx, tokens, self.table),
        )
    }

    pub(super) fn cacheless_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<HelixDefinition, CodecError>> {
        self.cached(
            ctx,
            (
                |live| &live.cacheless_curves,
                |frozen| &frozen.cacheless_curves,
            ),
            (tokens, 0),
            || {
                crate::nurbs::proc_curve::cacheless_procedural_curve_resolving_refs(
                    ctx, tokens, self.table,
                )
            },
        )
    }

    pub(super) fn isoline(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<NurbsCurve, CodecError>> {
        self.cached(
            ctx,
            (|live| &live.isolines, |frozen| &frozen.isolines),
            (tokens, 0),
            || crate::nurbs::proc_curve::par_int_cur_isoline(ctx, tokens, Some(self.table)),
        )
    }

    pub(super) fn cacheless_curve_supports(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<CachelessCurveSupports, CodecError>> {
        crate::nurbs::proc_curve::cacheless_curve_supports_resolving_refs(ctx, tokens, self.table)
    }

    pub(super) fn pcurve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
        selector: i64,
    ) -> Option<Result<(PcurveNurbs, bool), CodecError>> {
        self.cached(
            ctx,
            (|live| &live.pcurves, |frozen| &frozen.pcurves),
            (tokens, selector),
            || {
                crate::nurbs::proc_curve::pcurve_for_selector_with_construction(
                    ctx,
                    tokens,
                    selector,
                    self.table,
                    &|| self.procedural_curve(ctx, tokens),
                )
            },
        )
    }
}

struct Kept<T> {
    keep_alive: Option<TokenSlice>,
    value: Option<T>,
    trace: DecodeTrace,
    table: u64,
}

struct Decoded<T>(RefCell<crate::fast_hash::FastMap<CarrierKey, Kept<T>>>);

impl<T> Default for Decoded<T> {
    fn default() -> Self {
        Self(RefCell::new(crate::fast_hash::FastMap::default()))
    }
}

impl<T> Decoded<T> {
    fn keep(&self, table: u64) {
        self.0.borrow_mut().retain(|_, kept| kept.table == table);
    }

    fn clear(&self) {
        *self.0.borrow_mut() = crate::fast_hash::FastMap::default();
    }

    fn len(&self) -> usize {
        self.0.borrow().len()
    }

    fn pinned_count(&self) -> usize {
        self.0
            .borrow()
            .values()
            .filter(|kept| kept.keep_alive.is_some())
            .count()
    }
}

type SharedCache<'a, T> = (&'a Decoded<T>, Option<&'a FrozenMap<T>>, u64);

fn decode<T: Clone>(
    shared: Option<SharedCache<'_, T>>,
    ctx: &DecodeContext<'_>,
    (tokens, selector): (&TokenSlice, i64),
    run: impl FnOnce() -> Option<Result<T, CodecError>>,
) -> Option<Result<T, CodecError>> {
    let key = CarrierKey::Tokens {
        addr: tokens.as_slice().as_ptr().cast::<Token>().addr(),
        selector,
    };
    decode_keyed(shared, ctx, key, Some(tokens), run)
}

fn decode_keyed<T: Clone>(
    shared: Option<SharedCache<'_, T>>,
    ctx: &DecodeContext<'_>,
    key: CarrierKey,
    pin_tokens: Option<&TokenSlice>,
    run: impl FnOnce() -> Option<Result<T, CodecError>>,
) -> Option<Result<T, CodecError>> {
    let Some((decoded, frozen, table)) = shared else {
        return run();
    };
    if let Some(kept) = frozen.and_then(|map| map.get(&key)) {
        if matches!(key, CarrierKey::Tokens { .. })
            && kept
                .keep_alive
                .as_ref()
                .is_none_or(|slice| slice.as_slice().is_empty())
        {
            return run();
        }
        if ctx.accept_trace(&kept.trace) {
            return kept.value.clone().map(Ok);
        }
        return run();
    }
    let reused = decoded.0.borrow_mut().get_mut(&key).map(|kept| {
        kept.table = table;
        ctx.accept_trace(&kept.trace).then(|| kept.value.clone())
    });
    match reused {
        Some(Some(value)) => return value.map(Ok),
        Some(None) => return run(),
        None => {}
    }
    let (value, trace) = ctx.record_trace(run);
    let value = match value {
        Some(Err(error)) => return Some(Err(error)),
        Some(Ok(value)) => Some(value),
        None => None,
    };
    if ctx.resource_refusal().is_none() {
        decoded.0.borrow_mut().insert(
            key,
            Kept {
                keep_alive: pin_tokens.cloned(),
                value: value.clone(),
                trace,
                table,
            },
        );
    }
    value.map(Ok)
}
