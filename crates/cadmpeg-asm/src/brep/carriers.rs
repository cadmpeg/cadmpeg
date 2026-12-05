// SPDX-License-Identifier: Apache-2.0
//! Carrier geometry decoded once for the record tables of one stream.
//!
//! The states of a history are record tables of one stream that share most
//! of their records. A carrier decode reads the tokens of its record and the
//! stream's subtype table, so a record that several tables hold decodes to
//! the same carrier in each. [`StreamCarriers`] keeps each carrier that a
//! table decodes, with the resource operations its decode made, and a later
//! table takes it where its context accepts those operations. A context that
//! does not accept them decodes the record again, so every table decodes
//! with the outputs and the charges of its own decode.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use cadmpeg_core::decode::{DecodeContext, DecodeTrace};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;

use crate::nurbs::proc_curve::{DecodedProceduralCurve, HelixDefinition};
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::nurbs::toks::SubtypeTable;
use crate::sab::Token;

/// The subtype table of one stream and the carriers decoded from the
/// records of its record tables.
pub struct StreamCarriers<'t> {
    table: &'t SubtypeTable,
    procedural_surfaces: Decoded<DecodedProceduralSurface>,
    surface_caches: Decoded<NurbsSurface>,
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
            procedural_surfaces: Decoded::default(),
            surface_caches: Decoded::default(),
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
            self.shared.map(|shared| &shared.procedural_surfaces),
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
            self.shared.map(|shared| &shared.surface_caches),
            ctx,
            (tokens, 0),
            || crate::nurbs::core::surface_cache_resolving_refs(ctx, tokens, self.table),
        )
    }

    pub(super) fn procedural_curve(
        self,
        ctx: &DecodeContext<'_>,
        tokens: &Arc<[Token]>,
    ) -> Option<Result<DecodedProceduralCurve, CodecError>> {
        decode(
            self.shared.map(|shared| &shared.procedural_curves),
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
            self.shared.map(|shared| &shared.cacheless_curves),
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
            self.shared.map(|shared| &shared.isolines),
            ctx,
            (tokens, 0),
            || crate::nurbs::proc_curve::par_int_cur_isoline(ctx, tokens, Some(self.table)),
        )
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
            self.shared.map(|shared| &shared.pcurves),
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

/// What one decode gave and the resource operations it made.
struct Kept<T> {
    value: Option<T>,
    trace: DecodeTrace,
}

/// The decodes of one kind of carrier, by record and selector.
struct Decoded<T>(RefCell<HashMap<Record, Kept<T>>>);

impl<T> Default for Decoded<T> {
    fn default() -> Self {
        Self(RefCell::new(HashMap::new()))
    }
}

/// What `run` gives for the record `tokens` and selector of `key`, taken
/// from `decoded` where `ctx` accepts the resource operations of the decode
/// that gave it. An error, and a decode that a limit refuses, are not kept.
fn decode<T: Clone>(
    decoded: Option<&Decoded<T>>,
    ctx: &DecodeContext<'_>,
    (tokens, selector): (&Arc<[Token]>, i64),
    run: impl FnOnce() -> Option<Result<T, CodecError>>,
) -> Option<Result<T, CodecError>> {
    let Some(decoded) = decoded else {
        return run();
    };
    let key = Record {
        tokens: Arc::clone(tokens),
        selector,
    };
    let reused = decoded
        .0
        .borrow()
        .get(&key)
        .map(|kept| ctx.accept_trace(&kept.trace).then(|| kept.value.clone()));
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
            },
        );
    }
    value.map(Ok)
}
