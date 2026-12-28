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

trait BucketStats {
    fn len(&self) -> usize;
    fn pinned_count(&self) -> usize;
}

impl<T> BucketStats for Decoded<T> {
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

impl<T> BucketStats for FrozenMap<T> {
    fn len(&self) -> usize {
        self.len()
    }

    fn pinned_count(&self) -> usize {
        self.values()
            .filter(|entry| entry.keep_alive.is_some())
            .count()
    }
}

trait CarrierMapFamily {
    type Map<T>;
}

struct LiveFamily;
impl CarrierMapFamily for LiveFamily {
    type Map<T> = Decoded<T>;
}

struct FrozenFamily;
impl CarrierMapFamily for FrozenFamily {
    type Map<T> = FrozenMap<T>;
}

struct CarrierBuckets<F: CarrierMapFamily> {
    procedural_surfaces: F::Map<DecodedProceduralSurface>,
    surface_caches: F::Map<NurbsSurface>,
    untyped_surface_caches: F::Map<NurbsSurface>,
    procedural_curves: F::Map<DecodedProceduralCurve>,
    cacheless_curves: F::Map<HelixDefinition>,
    isolines: F::Map<NurbsCurve>,
    pcurves: F::Map<(PcurveNurbs, bool)>,
}

impl<F: CarrierMapFamily> CarrierBuckets<F>
where
    F::Map<DecodedProceduralSurface>: BucketStats,
    F::Map<NurbsSurface>: BucketStats,
    F::Map<DecodedProceduralCurve>: BucketStats,
    F::Map<HelixDefinition>: BucketStats,
    F::Map<NurbsCurve>: BucketStats,
    F::Map<(PcurveNurbs, bool)>: BucketStats,
{
    fn stats(&self) -> [&dyn BucketStats; 7] {
        [
            &self.procedural_surfaces,
            &self.surface_caches,
            &self.untyped_surface_caches,
            &self.procedural_curves,
            &self.cacheless_curves,
            &self.isolines,
            &self.pcurves,
        ]
    }

    fn cached_count(&self) -> usize {
        self.stats().into_iter().map(BucketStats::len).sum()
    }

    fn pinned_token_slice_count(&self) -> usize {
        self.stats()
            .into_iter()
            .map(BucketStats::pinned_count)
            .sum()
    }
}

impl Default for CarrierBuckets<LiveFamily> {
    fn default() -> Self {
        Self {
            procedural_surfaces: Decoded::default(),
            surface_caches: Decoded::default(),
            untyped_surface_caches: Decoded::default(),
            procedural_curves: Decoded::default(),
            cacheless_curves: Decoded::default(),
            isolines: Decoded::default(),
            pcurves: Decoded::default(),
        }
    }
}

/// The subtype table of one stream and the carriers decoded from the
/// records of its record tables.
pub struct StreamCarriers<'t> {
    table: &'t SubtypeTable,
    reach: RefCell<ReferenceReach>,
    tables: Cell<u64>,
    reach_only: bool,
    frozen: Option<Arc<FrozenCarriers>>,
    buckets: CarrierBuckets<LiveFamily>,
}

/// Immutable carriers extracted from a decoded head state and shared across
/// parallel segment workers with zero locks or duplication.
pub struct FrozenCarriers {
    buckets: CarrierBuckets<FrozenFamily>,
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
        self.buckets.cached_count()
    }

    /// Number of frozen entries that pin a legacy [`TokenSlice`] slab.
    /// Entries keyed by [`CarrierKey::Archive`] pin zero slabs.
    #[must_use]
    pub fn pinned_token_slice_count(&self) -> usize {
        self.buckets.pinned_token_slice_count()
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

#[derive(Clone, Copy)]
enum CarrierSource<'a> {
    Archived(&'a ArchivedRecord),
    Tokens(&'a TokenSlice),
}

impl<'a> CarrierSource<'a> {
    fn tokens(self) -> &'a TokenSlice {
        match self {
            Self::Archived(record) => &record.as_record().tokens,
            Self::Tokens(tokens) => tokens,
        }
    }

    fn key(self, selector: i64) -> CarrierKey {
        match self {
            Self::Archived(record) => CarrierKey::Archive {
                id: record.id(),
                selector,
            },
            Self::Tokens(tokens) => CarrierKey::Tokens {
                addr: tokens.as_slice().as_ptr().cast::<Token>().addr(),
                selector,
            },
        }
    }

    fn pin(self) -> Option<&'a TokenSlice> {
        match self {
            Self::Archived(_) => None,
            Self::Tokens(tokens) => Some(tokens),
        }
    }
}

trait CarrierSpec {
    type Output: Clone;
    fn live(buckets: &CarrierBuckets<LiveFamily>) -> &Decoded<Self::Output>;
    fn frozen(buckets: &CarrierBuckets<FrozenFamily>) -> &FrozenMap<Self::Output>;
    fn decode_uncached(
        decodes: CarrierDecodes<'_>,
        ctx: &DecodeContext<'_>,
        source: CarrierSource<'_>,
        selector: i64,
    ) -> Option<Result<Self::Output, CodecError>>;
}

macro_rules! carrier_spec {
    ($spec:ident, $field:ident, $out:ty, |$d:ident, $ctx:ident, $src:ident, $sel:ident| $body:expr) => {
        struct $spec;
        impl CarrierSpec for $spec {
            type Output = $out;
            fn live(b: &CarrierBuckets<LiveFamily>) -> &Decoded<Self::Output> {
                &b.$field
            }
            fn frozen(b: &CarrierBuckets<FrozenFamily>) -> &FrozenMap<Self::Output> {
                &b.$field
            }
            fn decode_uncached(
                $d: CarrierDecodes<'_>,
                $ctx: &DecodeContext<'_>,
                $src: CarrierSource<'_>,
                $sel: i64,
            ) -> Option<Result<Self::Output, CodecError>> {
                $body
            }
        }
    };
}

carrier_spec!(
    ProceduralSurfaceSpec,
    procedural_surfaces,
    DecodedProceduralSurface,
    |d, ctx, src, _sel| {
        crate::nurbs::proc_surface::procedural_surface_resolving_refs(ctx, src.tokens(), d.table)
    }
);
carrier_spec!(
    SurfaceCacheSpec,
    surface_caches,
    NurbsSurface,
    |d, ctx, src, _sel| {
        crate::nurbs::core::surface_cache_resolving_refs(
            ctx,
            src.tokens(),
            d.table,
            SurfaceCacheFit::OnConstruction,
        )
    }
);
carrier_spec!(
    UntypedSurfaceCacheSpec,
    untyped_surface_caches,
    NurbsSurface,
    |d, ctx, src, _sel| {
        crate::nurbs::core::surface_cache_resolving_refs(
            ctx,
            src.tokens(),
            d.table,
            SurfaceCacheFit::OnCache,
        )
    }
);
carrier_spec!(
    ProceduralCurveSpec,
    procedural_curves,
    DecodedProceduralCurve,
    |d, ctx, src, _sel| {
        crate::nurbs::proc_curve::procedural_curve_resolving_refs(ctx, src.tokens(), d.table)
    }
);
carrier_spec!(
    CachelessCurveSpec,
    cacheless_curves,
    HelixDefinition,
    |d, ctx, src, _sel| {
        crate::nurbs::proc_curve::cacheless_procedural_curve_resolving_refs(
            ctx,
            src.tokens(),
            d.table,
        )
    }
);
carrier_spec!(IsolineSpec, isolines, NurbsCurve, |d, ctx, src, _sel| {
    crate::nurbs::proc_curve::par_int_cur_isoline(ctx, src.tokens(), Some(d.table))
});
carrier_spec!(
    PcurveSpec,
    pcurves,
    (PcurveNurbs, bool),
    |d, ctx, src, sel| {
        crate::nurbs::proc_curve::pcurve_for_selector_with_construction(
            ctx,
            src.tokens(),
            sel,
            d.table,
            &|| d.decode_spec::<ProceduralCurveSpec>(ctx, src, 0),
        )
    }
);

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
            buckets: CarrierBuckets::default(),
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

    #[inline]
    fn decodes(&self) -> CarrierDecodes<'_> {
        CarrierDecodes {
            table: self.table,
            shared: Some(self),
        }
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
        let b = self.buckets;
        FrozenCarriers {
            buckets: CarrierBuckets {
                procedural_surfaces: freeze_map(b.procedural_surfaces),
                surface_caches: freeze_map(b.surface_caches),
                untyped_surface_caches: freeze_map(b.untyped_surface_caches),
                procedural_curves: freeze_map(b.procedural_curves),
                cacheless_curves: freeze_map(b.cacheless_curves),
                isolines: freeze_map(b.isolines),
                pcurves: freeze_map(b.pcurves),
            },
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
        let b = &self.buckets;
        b.procedural_surfaces.keep(table);
        b.surface_caches.keep(table);
        b.untyped_surface_caches.keep(table);
        b.procedural_curves.keep(table);
        b.cacheless_curves.keep(table);
        b.isolines.keep(table);
        b.pcurves.keep(table);
        self.tables.set(table + 1);
    }

    /// Drops all cached carriers so cold decodes do not retain a full second
    /// copy of decoded NURBS payloads across subsequent steps.
    pub fn clear(&self) {
        let b = &self.buckets;
        b.procedural_surfaces.clear();
        b.surface_caches.clear();
        b.untyped_surface_caches.clear();
        b.procedural_curves.clear();
        b.cacheless_curves.clear();
        b.isolines.clear();
        b.pcurves.clear();
    }

    /// Number of carrier entries currently cached.
    #[must_use]
    pub fn cached_count(&self) -> usize {
        self.buckets.cached_count()
    }

    /// Number of live entries that pin a legacy [`TokenSlice`] slab.
    /// Entries keyed by [`CarrierKey::Archive`] pin zero slabs.
    #[must_use]
    pub fn pinned_token_slice_count(&self) -> usize {
        self.buckets.pinned_token_slice_count()
    }

    /// Decode and cache a procedural surface from an [`ArchivedRecord`] under
    /// [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_procedural_surface(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<DecodedProceduralSurface, CodecError>> {
        self.decodes()
            .decode_spec::<ProceduralSurfaceSpec>(ctx, CarrierSource::Archived(record), 0)
    }

    /// Decode and cache a typed surface B-spline cache from an
    /// [`ArchivedRecord`] under [`CarrierKey::Archive`], pinning zero
    /// [`TokenSlice`] slabs.
    pub fn decode_archived_surface_cache(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        self.decodes()
            .decode_spec::<SurfaceCacheSpec>(ctx, CarrierSource::Archived(record), 0)
    }

    /// Decode and cache an untyped surface B-spline cache from an
    /// [`ArchivedRecord`] under [`CarrierKey::Archive`], pinning zero
    /// [`TokenSlice`] slabs.
    pub fn decode_archived_untyped_surface_cache(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        self.decodes().decode_spec::<UntypedSurfaceCacheSpec>(
            ctx,
            CarrierSource::Archived(record),
            0,
        )
    }

    /// Decode and cache a procedural curve from an [`ArchivedRecord`] under
    /// [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_procedural_curve(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<DecodedProceduralCurve, CodecError>> {
        self.decodes()
            .decode_spec::<ProceduralCurveSpec>(ctx, CarrierSource::Archived(record), 0)
    }

    /// Decode and cache a cacheless helix curve from an [`ArchivedRecord`]
    /// under [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_cacheless_curve(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<HelixDefinition, CodecError>> {
        self.decodes()
            .decode_spec::<CachelessCurveSpec>(ctx, CarrierSource::Archived(record), 0)
    }

    /// Decode and cache a `par_int_cur` isoline from an [`ArchivedRecord`]
    /// under [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_isoline(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
    ) -> Option<Result<NurbsCurve, CodecError>> {
        self.decodes()
            .decode_spec::<IsolineSpec>(ctx, CarrierSource::Archived(record), 0)
    }

    /// Decode and cache a parameter-space curve from an [`ArchivedRecord`]
    /// under [`CarrierKey::Archive`], pinning zero [`TokenSlice`] slabs.
    pub fn decode_archived_pcurve(
        &self,
        ctx: &DecodeContext<'_>,
        record: &ArchivedRecord,
        selector: i64,
    ) -> Option<Result<(PcurveNurbs, bool), CodecError>> {
        self.decodes()
            .decode_spec::<PcurveSpec>(ctx, CarrierSource::Archived(record), selector)
    }
}

#[derive(Clone, Copy)]
pub(super) struct CarrierDecodes<'a> {
    pub(super) table: &'a SubtypeTable,
    pub(super) shared: Option<&'a StreamCarriers<'a>>,
}

impl CarrierDecodes<'_> {
    fn decode_spec<S: CarrierSpec>(
        self,
        ctx: &DecodeContext<'_>,
        source: CarrierSource<'_>,
        selector: i64,
    ) -> Option<Result<S::Output, CodecError>> {
        let shared = self.shared.and_then(StreamCarriers::cache).map(|shared| {
            (
                S::live(&shared.buckets),
                shared.frozen.as_deref().map(|f| S::frozen(&f.buckets)),
                shared.tables.get(),
            )
        });
        decode_keyed(shared, ctx, source.key(selector), source.pin(), || {
            S::decode_uncached(self, ctx, source, selector)
        })
    }

    pub(super) fn procedural_surface(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<DecodedProceduralSurface, CodecError>> {
        self.decode_spec::<ProceduralSurfaceSpec>(ctx, CarrierSource::Tokens(tokens), 0)
    }

    pub(super) fn surface_cache(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
        fit: SurfaceCacheFit,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        match fit {
            SurfaceCacheFit::OnConstruction => {
                self.decode_spec::<SurfaceCacheSpec>(ctx, CarrierSource::Tokens(tokens), 0)
            }
            SurfaceCacheFit::OnCache => {
                self.decode_spec::<UntypedSurfaceCacheSpec>(ctx, CarrierSource::Tokens(tokens), 0)
            }
        }
    }

    pub(super) fn procedural_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<DecodedProceduralCurve, CodecError>> {
        self.decode_spec::<ProceduralCurveSpec>(ctx, CarrierSource::Tokens(tokens), 0)
    }

    pub(super) fn cacheless_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<HelixDefinition, CodecError>> {
        self.decode_spec::<CachelessCurveSpec>(ctx, CarrierSource::Tokens(tokens), 0)
    }

    pub(super) fn isoline(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<NurbsCurve, CodecError>> {
        self.decode_spec::<IsolineSpec>(ctx, CarrierSource::Tokens(tokens), 0)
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
        self.decode_spec::<PcurveSpec>(ctx, CarrierSource::Tokens(tokens), selector)
    }

    pub(super) fn pcurve_with_construction(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
        selector: i64,
        construction: &dyn Fn() -> Option<Result<DecodedProceduralCurve, CodecError>>,
    ) -> Option<Result<(PcurveNurbs, bool), CodecError>> {
        crate::nurbs::proc_curve::pcurve_for_selector_with_construction(
            ctx,
            tokens,
            selector,
            self.table,
            construction,
        )
    }
}

/// A carrier decode outcome paired with the [`DecodeTrace`] needed to replay
/// it against another [`DecodeContext`].
pub(super) struct Traced<T> {
    pub(super) value: Option<T>,
    trace: DecodeTrace,
}

impl<T: Clone> Traced<T> {
    /// Run `decode` and keep its [`DecodeTrace`]. When a resource refusal
    /// occurs, the trace is dropped and the value is returned separately so
    /// the caller does not cache a refused outcome.
    pub(super) fn record(
        ctx: &DecodeContext<'_>,
        decode: impl FnOnce() -> Option<Result<T, CodecError>>,
    ) -> Result<(Option<Self>, Option<T>), CodecError> {
        let (value, trace) = ctx.record_trace(decode);
        let value = value.transpose()?;
        if ctx.resource_refusal().is_some() {
            return Ok((None, value));
        }
        Ok((Some(Self { value, trace }), None))
    }

    pub(super) fn replay(&self, ctx: &DecodeContext<'_>) -> Option<Option<T>> {
        ctx.accept_trace(&self.trace).then(|| self.value.clone())
    }

    pub(super) fn or_decode(
        recorded: Option<&Self>,
        ctx: &DecodeContext<'_>,
        decode: impl FnOnce() -> Option<Result<T, CodecError>>,
    ) -> Option<Result<T, CodecError>> {
        match recorded.and_then(|entry| entry.replay(ctx)) {
            Some(value) => value.map(Ok),
            None => decode(),
        }
    }
}

struct Kept<T> {
    keep_alive: Option<TokenSlice>,
    traced: Traced<T>,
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
}

type SharedCache<'a, T> = (&'a Decoded<T>, Option<&'a FrozenMap<T>>, u64);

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
        if let Some(value) = kept.traced.replay(ctx) {
            return value.map(Ok);
        }
        return run();
    }
    let reused = decoded.0.borrow_mut().get_mut(&key).map(|kept| {
        kept.table = table;
        kept.traced.replay(ctx)
    });
    match reused {
        Some(Some(value)) => return value.map(Ok),
        Some(None) => return run(),
        None => {}
    }
    let (kept, value) = match Traced::record(ctx, run) {
        Ok(recorded) => recorded,
        Err(error) => return Some(Err(error)),
    };
    match kept {
        Some(traced) => {
            let value = traced.value.clone();
            decoded.0.borrow_mut().insert(
                key,
                Kept {
                    keep_alive: pin_tokens.cloned(),
                    traced,
                    table,
                },
            );
            value.map(Ok)
        }
        None => value.map(Ok),
    }
}
