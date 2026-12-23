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

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use crate::nurbs::proc_curve::{CachelessCurveSupports, DecodedProceduralCurve, HelixDefinition};
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::nurbs::toks::{ReferenceReach, SubtypeTable};
use crate::sab::{Token, TokenSlice};

/// The subtype table of one stream and the carriers decoded from the
/// records of its record tables.
pub struct StreamCarriers<'t> {
    table: &'t SubtypeTable,
    /// The reaches of the definitions of `table` that the decoded tables
    /// reference.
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

type FrozenMap<T> = super::FastMap<CarrierKey, FrozenKept<T>>;

struct FrozenKept<T> {
    keep_alive: TokenSlice,
    value: Option<T>,
    trace: DecodeTrace,
}

fn freeze_map<T>(decoded: Decoded<T>) -> FrozenMap<T> {
    decoded
        .0
        .into_inner()
        .into_iter()
        .map(|(key, kept)| {
            let Kept {
                _keep_alive: keep_alive,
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

    /// The reaches of the definitions of the subtype table that the decoded
    /// tables reference.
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
}

/// The carrier decodes of one decode of a record table, under the subtype
/// table of its stream, and the decoded carriers of the stream that it
/// shares.
#[derive(Clone, Copy)]
pub(super) struct CarrierDecodes<'a> {
    pub(super) table: &'a SubtypeTable,
    pub(super) shared: Option<&'a StreamCarriers<'a>>,
}

impl CarrierDecodes<'_> {
    pub(super) fn procedural_surface(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<DecodedProceduralSurface, CodecError>> {
        decode(
            self.shared.and_then(StreamCarriers::cache).map(|shared| {
                (
                    &shared.procedural_surfaces,
                    shared.frozen.as_deref().map(|f| &f.procedural_surfaces),
                    shared.tables.get(),
                )
            }),
            ctx,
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
        decode(
            self.shared.and_then(StreamCarriers::cache).map(|shared| {
                (
                    &shared.surface_caches,
                    shared.frozen.as_deref().map(|f| &f.surface_caches),
                    shared.tables.get(),
                )
            }),
            ctx,
            (tokens, 0),
            || crate::nurbs::core::surface_cache_resolving_refs(ctx, tokens, self.table),
        )
    }

    /// The face-surface cache of a `spline` record whose construction is
    /// not decoded, with the fit tolerance stored after it.
    pub(super) fn untyped_surface_cache(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        decode(
            self.shared.and_then(StreamCarriers::cache).map(|shared| {
                (
                    &shared.untyped_surface_caches,
                    shared.frozen.as_deref().map(|f| &f.untyped_surface_caches),
                    shared.tables.get(),
                )
            }),
            ctx,
            (tokens, 0),
            || crate::nurbs::core::untyped_surface_cache_resolving_refs(ctx, tokens, self.table),
        )
    }

    pub(super) fn procedural_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<DecodedProceduralCurve, CodecError>> {
        decode(
            self.shared.and_then(StreamCarriers::cache).map(|shared| {
                (
                    &shared.procedural_curves,
                    shared.frozen.as_deref().map(|f| &f.procedural_curves),
                    shared.tables.get(),
                )
            }),
            ctx,
            (tokens, 0),
            || crate::nurbs::proc_curve::procedural_curve_resolving_refs(ctx, tokens, self.table),
        )
    }

    pub(super) fn cacheless_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
    ) -> Option<Result<HelixDefinition, CodecError>> {
        decode(
            self.shared.and_then(StreamCarriers::cache).map(|shared| {
                (
                    &shared.cacheless_curves,
                    shared.frozen.as_deref().map(|f| &f.cacheless_curves),
                    shared.tables.get(),
                )
            }),
            ctx,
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
        decode(
            self.shared.and_then(StreamCarriers::cache).map(|shared| {
                (
                    &shared.isolines,
                    shared.frozen.as_deref().map(|f| &f.isolines),
                    shared.tables.get(),
                )
            }),
            ctx,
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

    /// The pcurve that `selector` names in the intcurve whose tokens are
    /// `tokens`, and whether it is on the native chart.
    pub(super) fn pcurve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &TokenSlice,
        selector: i64,
    ) -> Option<Result<(PcurveNurbs, bool), CodecError>> {
        decode(
            self.shared.and_then(StreamCarriers::cache).map(|shared| {
                (
                    &shared.pcurves,
                    shared.frozen.as_deref().map(|f| &f.pcurves),
                    shared.tables.get(),
                )
            }),
            ctx,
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

/// Keyed by `(tokens.as_slice().as_ptr().cast::<Token>().addr(), selector)`.
/// Kept entries hold `_keep_alive: TokenSlice` so the backing slab cannot be
/// reused while cached, avoiding slab detach/drop on cache hits.
type CarrierKey = (usize, i64);

/// What one decode gave, the resource operations it made, and the last
/// record table that decoded or took it.
struct Kept<T> {
    _keep_alive: TokenSlice,
    value: Option<T>,
    trace: DecodeTrace,
    table: u64,
}

/// The decodes of one kind of carrier, by record and selector.
struct Decoded<T>(RefCell<super::FastMap<CarrierKey, Kept<T>>>);

impl<T> Default for Decoded<T> {
    fn default() -> Self {
        Self(RefCell::new(super::FastMap::default()))
    }
}

impl<T> Decoded<T> {
    fn keep(&self, table: u64) {
        self.0.borrow_mut().retain(|_, kept| kept.table == table);
    }

    fn clear(&self) {
        *self.0.borrow_mut() = super::FastMap::default();
    }

    fn len(&self) -> usize {
        self.0.borrow().len()
    }
}

/// What `run` gives for the record `tokens` and `selector`. With `shared`,
/// the stream's carriers `decoded` of this kind and the record table `table`
/// that decodes, the value is taken from `decoded` where `ctx` accepts the
/// resource operations of the decode that gave it. An error, and a decode
/// that a limit refuses, are not kept.
type SharedCache<'a, T> = (&'a Decoded<T>, Option<&'a FrozenMap<T>>, u64);

fn decode<T: Clone>(
    shared: Option<SharedCache<'_, T>>,
    ctx: &DecodeContext<'_>,
    (tokens, selector): (&TokenSlice, i64),
    run: impl FnOnce() -> Option<Result<T, CodecError>>,
) -> Option<Result<T, CodecError>> {
    let Some((decoded, frozen, table)) = shared else {
        return run();
    };
    let key = (tokens.as_slice().as_ptr().cast::<Token>().addr(), selector);
    if let Some(kept) = frozen.and_then(|map| map.get(&key)) {
        if kept.keep_alive.as_slice().is_empty() {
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
                _keep_alive: tokens.clone(),
                value: value.clone(),
                trace,
                table,
            },
        );
    }
    value.map(Ok)
}
