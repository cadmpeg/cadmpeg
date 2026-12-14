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
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use crate::nurbs::proc_curve::{CachelessCurveSupports, DecodedProceduralCurve, HelixDefinition};
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::nurbs::toks::{ReferenceReach, SubtypeTable};
use crate::sab::Token;

/// The subtype table of one stream and the carriers decoded from the
/// records of its record tables.
pub struct StreamCarriers<'t> {
    table: &'t SubtypeTable,
    /// The reaches of the definitions of `table` that the decoded tables
    /// reference.
    reach: RefCell<ReferenceReach>,
    tables: Cell<u64>,
    procedural_surfaces: Decoded<DecodedProceduralSurface>,
    surface_caches: Decoded<NurbsSurface>,
    untyped_surface_caches: Decoded<NurbsSurface>,
    procedural_curves: Decoded<DecodedProceduralCurve>,
    cacheless_curves: Decoded<HelixDefinition>,
    isolines: Decoded<NurbsCurve>,
    pcurves: Decoded<(PcurveNurbs, bool)>,
}

impl<'t> StreamCarriers<'t> {
    /// No decoded carriers of the stream whose subtype table is `table`.
    #[must_use]
    pub fn new(table: &'t SubtypeTable) -> Self {
        Self {
            table,
            reach: RefCell::new(ReferenceReach::new(table)),
            tables: Cell::new(0),
            procedural_surfaces: Decoded::default(),
            surface_caches: Decoded::default(),
            untyped_surface_caches: Decoded::default(),
            procedural_curves: Decoded::default(),
            cacheless_curves: Decoded::default(),
            isolines: Decoded::default(),
            pcurves: Decoded::default(),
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
        tokens: &Arc<[Token]>,
    ) -> Option<Result<DecodedProceduralSurface, CodecError>> {
        decode(
            self.shared
                .map(|shared| (&shared.procedural_surfaces, shared.tables.get())),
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
        tokens: &Arc<[Token]>,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        decode(
            self.shared
                .map(|shared| (&shared.surface_caches, shared.tables.get())),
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
        tokens: &Arc<[Token]>,
    ) -> Option<Result<NurbsSurface, CodecError>> {
        decode(
            self.shared
                .map(|shared| (&shared.untyped_surface_caches, shared.tables.get())),
            ctx,
            (tokens, 0),
            || crate::nurbs::core::untyped_surface_cache_resolving_refs(ctx, tokens, self.table),
        )
    }

    pub(super) fn procedural_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &Arc<[Token]>,
    ) -> Option<Result<DecodedProceduralCurve, CodecError>> {
        decode(
            self.shared
                .map(|shared| (&shared.procedural_curves, shared.tables.get())),
            ctx,
            (tokens, 0),
            || crate::nurbs::proc_curve::procedural_curve_resolving_refs(ctx, tokens, self.table),
        )
    }

    pub(super) fn cacheless_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &Arc<[Token]>,
    ) -> Option<Result<HelixDefinition, CodecError>> {
        decode(
            self.shared
                .map(|shared| (&shared.cacheless_curves, shared.tables.get())),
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
        tokens: &Arc<[Token]>,
    ) -> Option<Result<NurbsCurve, CodecError>> {
        decode(
            self.shared
                .map(|shared| (&shared.isolines, shared.tables.get())),
            ctx,
            (tokens, 0),
            || crate::nurbs::proc_curve::par_int_cur_isoline(ctx, tokens, Some(self.table)),
        )
    }

    pub(super) fn cacheless_curve_supports(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &Arc<[Token]>,
    ) -> Option<Result<CachelessCurveSupports, CodecError>> {
        crate::nurbs::proc_curve::cacheless_curve_supports_resolving_refs(ctx, tokens, self.table)
    }

    /// The pcurve that `selector` names in the intcurve whose tokens are
    /// `tokens`, and whether it is on the native chart.
    pub(super) fn pcurve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &Arc<[Token]>,
        selector: i64,
    ) -> Option<Result<(PcurveNurbs, bool), CodecError>> {
        decode(
            self.shared
                .map(|shared| (&shared.pcurves, shared.tables.get())),
            ctx,
            (tokens, selector),
            || {
                crate::nurbs::proc_curve::pcurve_for_selector_with_chart(
                    ctx, tokens, selector, self.table,
                )
            },
        )
    }
}

/// One record and selector, with the record compared by the buffer that
/// holds its tokens. An entry holds the buffer, so no other record takes its
/// address while the entry lives.
struct Record {
    tokens: Arc<[Token]>,
    selector: i64,
}

impl PartialEq for Record {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.tokens, &other.tokens) && self.selector == other.selector
    }
}

impl Eq for Record {}

impl Hash for Record {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.tokens).cast::<Token>().addr().hash(state);
        self.selector.hash(state);
    }
}

/// What one decode gave, the resource operations it made, and the last
/// record table that decoded or took it.
struct Kept<T> {
    value: Option<T>,
    trace: DecodeTrace,
    table: u64,
}

/// The decodes of one kind of carrier, by record and selector.
struct Decoded<T>(RefCell<HashMap<Record, Kept<T>>>);

impl<T> Default for Decoded<T> {
    fn default() -> Self {
        Self(RefCell::new(HashMap::new()))
    }
}

impl<T> Decoded<T> {
    fn keep(&self, table: u64) {
        self.0.borrow_mut().retain(|_, kept| kept.table == table);
    }
}

/// What `run` gives for the record `tokens` and `selector`. With `shared`,
/// the stream's carriers `decoded` of this kind and the record table `table`
/// that decodes, the value is taken from `decoded` where `ctx` accepts the
/// resource operations of the decode that gave it. An error, and a decode
/// that a limit refuses, are not kept.
fn decode<T: Clone>(
    shared: Option<(&Decoded<T>, u64)>,
    ctx: &DecodeContext<'_>,
    (tokens, selector): (&Arc<[Token]>, i64),
    run: impl FnOnce() -> Option<Result<T, CodecError>>,
) -> Option<Result<T, CodecError>> {
    let Some((decoded, table)) = shared else {
        return run();
    };
    let key = Record {
        tokens: Arc::clone(tokens),
        selector,
    };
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
                value: value.clone(),
                trace,
                table,
            },
        );
    }
    value.map(Ok)
}
