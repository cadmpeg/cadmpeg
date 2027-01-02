// SPDX-License-Identifier: Apache-2.0
//! The order in which a surface, curve or pcurve record gives its shape. The
//! decode of a whole record table, the decode of one history step and the
//! parallel predecode all follow it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::hash_map::Entry;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::pcurve::{PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{ProceduralCurveId, ProceduralSurfaceId};
use cadmpeg_ir::topology::Sense;

use super::attributes::unknown_record_id;
use super::carriers::CarrierDecodes;
use super::dense::{RecordKind, FLAG_HAS_BSPLINE_MARKER, FLAG_HAS_SUBTYPE_OPEN};
use super::entity::RecordGraph;
use super::geometry::{
    analytic_procedural_surface, coedge_pcurve_interval_with_period, inline_pcurve_scope,
    intcurve_side, pcurve_uv_offset, procedural_surface_definition_is_exact_carrier,
    record_reversed, reverse_procedural_curve_definition, wrapper_reversed,
};
use super::predecode::{PreDecoded, PreDecodedCurve, PreDecodedSurface};
use super::topology::intcurve_recovery::{recover_cacheless_intcurve_with_blends, EdgeUseContext};
use super::{count_kind, stats, Carriers, ProceduralCurveSource, Stats};
use crate::fast_hash::FastMap;
use crate::ids::{brep_id, IdFormat};
use crate::nurbs;
use crate::nurbs::core::SurfaceCacheFit;
use crate::nurbs::proc_surface::DecodedProceduralSurface;
use crate::nurbs::support_chart::SupportChart;
use crate::sab::{Record, Token};

/// The form in which a curve record stores its shape.
pub(super) enum StoredCurve<S, H, I> {
    /// A construction with its solved curve.
    Solved(S),
    /// A helix construction without a solved curve.
    Helix(H),
    /// A line of constant parameter on a surface.
    Isoline(I),
}

/// The first form that a curve record has. Each argument reads one form.
pub(super) fn stored_curve<S, H, I, E>(
    solved: impl FnOnce() -> Option<Result<S, E>>,
    helix: impl FnOnce() -> Option<Result<H, E>>,
    isoline: impl FnOnce() -> Option<Result<I, E>>,
) -> Result<Option<StoredCurve<S, H, I>>, E> {
    if let Some(curve) = solved().transpose()? {
        return Ok(Some(StoredCurve::Solved(curve)));
    }
    if let Some(definition) = helix().transpose()? {
        return Ok(Some(StoredCurve::Helix(definition)));
    }
    Ok(isoline().transpose()?.map(StoredCurve::Isoline))
}

/// The solved surface that a surface record needs beside its construction.
/// `None` where the record is `known` without one, or where the construction
/// is the exact carrier.
pub(super) fn needed_surface_cache(
    kind: RecordKind,
    known: bool,
    construction: Option<&DecodedProceduralSurface>,
) -> Option<SurfaceCacheFit> {
    let exact = construction.is_some_and(|construction| {
        construction.cache_fit_tolerance().is_none()
            && procedural_surface_definition_is_exact_carrier(construction.definition())
    });
    if known || exact {
        None
    } else if kind == RecordKind::Spline && construction.is_none() {
        Some(SurfaceCacheFit::OnCache)
    } else {
        Some(SurfaceCacheFit::OnConstruction)
    }
}

/// Why a face has no surface.
#[derive(Clone, Debug)]
pub(crate) enum UnknownSurfaceFaceStat {
    MeshSentinel,
    Kind(String),
}

impl UnknownSurfaceFaceStat {
    pub(super) fn of(kind: RecordKind, surface: &Record) -> Self {
        if kind == RecordKind::MeshSurface && surface.chunks().next().is_none() {
            return Self::MeshSentinel;
        }
        let construction = (kind == RecordKind::Spline)
            .then(|| nurbs::toks::owned_construction_subtype(&surface.tokens))
            .flatten();
        Self::Kind(construction.unwrap_or_else(|| surface.head().to_owned()))
    }
}

/// The chart that a surface record stores its parameters in. A use without a
/// surface record is canonical.
pub(super) fn surface_chart(surface: Option<&Record>) -> Option<SupportChart> {
    match surface {
        Some(surface) => SupportChart::of_surface_record(surface.head(), &surface.tokens),
        None => Some(SupportChart::Canonical),
    }
}

/// One carrier record.
#[derive(Clone, Copy)]
pub(super) struct CarrierRecord<'a> {
    pub(super) record: &'a Record,
    pub(super) index: i64,
    pub(super) kind: RecordKind,
    pub(super) flags: u8,
}

/// What the supports of a curve without a stored shape gave.
pub(super) enum Recovery {
    Exact,
    /// A curve with this maximum residual.
    Approximated(f64),
    Unread,
}

/// The reader of the carrier records of one stream.
#[derive(Clone, Copy)]
pub(super) struct CarrierReader<'a, 'ctx> {
    pub(super) ctx: &'a DecodeContext<'ctx>,
    pub(super) decodes: CarrierDecodes<'a>,
    pub(super) format: IdFormat,
}

impl CarrierReader<'_, '_> {
    /// Keep the shape of a surface record that has no analytic form of its
    /// own. Whether the record states a construction that gives no shape.
    pub(super) fn keep_surface(
        &self,
        surface: CarrierRecord<'_>,
        pre: Option<&PreDecodedSurface>,
        carriers: &mut Carriers,
        untyped: &mut FastMap<i64, Option<f64>>,
        stats: &mut Stats,
    ) -> Result<bool, CodecError> {
        let Self {
            ctx,
            decodes,
            format,
        } = *self;
        let CarrierRecord {
            record,
            index,
            kind,
            flags,
        } = surface;
        let tokens = &record.tokens;
        let construction = if (flags & FLAG_HAS_SUBTYPE_OPEN) == 0 {
            let _depth = ctx.enter_nested("resolve ASM procedural surface reference")?;
            None
        } else {
            PreDecoded::or_decode(pre.and_then(|pre| pre.procedural.as_ref()), ctx, || {
                decodes.procedural_surface(ctx, tokens)
            })
            .transpose()?
        };
        if let Some(construction) = &construction {
            stats.count_dropped_fields(construction);
            if let Some(geometry) = analytic_procedural_surface(construction.definition()) {
                carriers.surface_geo.insert(index, geometry);
                carriers.computed_shapes.insert(index);
            }
        }
        let known = carriers.surface_geo.contains_key(&index);
        let cache = needed_surface_cache(kind, known, construction.as_ref())
            .filter(|_| (flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) != 0);
        if let Some(fit) = cache {
            let pre = pre
                .filter(|pre| pre.fit == fit)
                .and_then(|pre| pre.cache.as_ref());
            let solved =
                PreDecoded::or_decode(pre, ctx, || decodes.surface_cache(ctx, tokens, fit))
                    .transpose()?;
            if let Some(solved) = solved {
                if fit == SurfaceCacheFit::OnCache {
                    let tolerance = solved.cache_fit_tolerance().map(FitTolerance::get);
                    untyped.insert(index, tolerance);
                    stats::count_cached_surface(stats, record, decodes.table);
                }
                carriers.surface_geo.insert(
                    index,
                    SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(solved)),
                );
                stats.nurbs_surfaces = stats
                    .nurbs_surfaces
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("ASM NURBS surface count overflow"))?;
            }
        }
        let Some(construction) = construction else {
            return Ok(false);
        };
        let mut unsolved = false;
        if let Entry::Vacant(shape) = carriers.surface_geo.entry(index) {
            unsolved = !procedural_surface_definition_is_exact_carrier(construction.definition());
            let geometry = if unsolved {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown {
                    record: Some(unknown_record_id(record, format)?),
                })
            } else {
                SurfaceGeometry::Procedural {
                    construction: brep_id!(
                        format,
                        ProceduralSurfaceId,
                        "procedural_surface",
                        index
                    ),
                    cache: None,
                }
            };
            shape.insert(geometry);
        }
        carriers.procedural_surface_defs.insert(index, construction);
        Ok(unsolved)
    }

    /// Keep the shape that a curve record stores. Whether it stores one.
    pub(super) fn keep_curve(
        &self,
        curve: CarrierRecord<'_>,
        pre: Option<&PreDecodedCurve>,
        carriers: &mut Carriers,
        stats: &mut Stats,
    ) -> Result<bool, CodecError> {
        let Self {
            ctx,
            decodes,
            format,
        } = *self;
        let index = curve.index;
        let tokens = &curve.record.tokens;
        if (curve.flags & (FLAG_HAS_SUBTYPE_OPEN | FLAG_HAS_BSPLINE_MARKER)) == 0 {
            let _procedural = ctx.enter_nested("resolve ASM procedural curve reference")?;
            let _cacheless = ctx.enter_nested("resolve ASM cacheless curve reference")?;
            return Ok(false);
        }
        let reversed = record_reversed(curve.record);
        let stored = stored_curve(
            || {
                PreDecoded::or_decode(pre.and_then(|pre| pre.procedural.as_ref()), ctx, || {
                    decodes.procedural_curve(ctx, tokens)
                })
            },
            || {
                let helix =
                    PreDecoded::or_decode(pre.and_then(|pre| pre.cacheless.as_ref()), ctx, || {
                        decodes.cacheless_curve(ctx, tokens)
                    })?;
                let helix = match helix {
                    Ok(helix) => helix,
                    Err(error) => return Some(Err(error)),
                };
                let axis_assumed = helix.stores_zero_axis();
                let mut definition = helix.into_definition().ok()?;
                if reversed {
                    reverse_procedural_curve_definition(&mut definition).ok()?;
                }
                Some(Ok((definition, axis_assumed)))
            },
            || {
                PreDecoded::or_decode(pre.and_then(|pre| pre.isoline.as_ref()), ctx, || {
                    decodes.isoline(ctx, tokens)
                })
            },
        )?;
        let (mut solved, source) = match stored {
            None => return Ok(false),
            Some(StoredCurve::Helix((definition, axis_assumed))) => {
                stats.helix_axes_assumed = stats
                    .helix_axes_assumed
                    .checked_add(usize::from(axis_assumed))
                    .ok_or_else(|| CodecError::malformed("ASM helix count overflow"))?;
                carriers.procedural_curve_defs.insert(
                    index,
                    ProceduralCurveSource::Cacheless(Box::new(definition)),
                );
                let construction = brep_id!(format, ProceduralCurveId, "procedural_curve", index);
                carriers.curve_geo.insert(
                    index,
                    CurveGeometry::Procedural {
                        construction,
                        cache: None,
                    },
                );
                return Ok(true);
            }
            Some(StoredCurve::Solved(decoded)) => {
                let source = ProceduralCurveSource::Cached {
                    construction: Box::new(decoded.construction),
                    cache_fit_tolerance: decoded.cache_fit_tolerance,
                    parsed_domain: nurbs::proc_curve::nurbs_curve_parameter_domain(&decoded.curve),
                    reversed,
                };
                (decoded.curve, Some(source))
            }
            Some(StoredCurve::Isoline(curve)) => {
                carriers.computed_shapes.insert(index);
                (curve, None)
            }
        };
        if reversed {
            solved.reverse_parameterization();
        }
        if let Some(source) = source {
            carriers.procedural_curve_defs.insert(index, source);
        }
        stats.nurbs_curves = stats
            .nurbs_curves
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("ASM NURBS curve count overflow"))?;
        carriers.curve_geo.insert(
            index,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(solved)),
        );
        Ok(true)
    }

    /// Keep the curve that the supports of a record without a stored shape
    /// give for the first edge of `uses`.
    pub(super) fn keep_recovered_curve<'s>(
        &self,
        (index, record): (i64, &Record),
        surface: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
        uses: &[EdgeUseContext],
        curve_geo: &mut FastMap<i64, CurveGeometry>,
        stats: &mut Stats,
    ) -> Result<Recovery, CodecError> {
        self.keep_recovered_curve_with_blends(
            (index, record),
            surface,
            |_| None,
            uses,
            curve_geo,
            stats,
        )
    }

    pub(super) fn recover_curve_with_blends<'s, 'b>(
        &self,
        record: &Record,
        surface: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
        blend: impl Fn(i64) -> Option<&'b crate::nurbs::proc_surface::DecodedProceduralSurface>,
        uses: &[EdgeUseContext],
    ) -> Result<Option<super::topology::intcurve_recovery::RecoveredCurve>, CodecError> {
        let embedded = self
            .decodes
            .cacheless_curve_supports(self.ctx, &record.tokens)
            .transpose()?;
        recover_cacheless_intcurve_with_blends(
            self.ctx,
            record_reversed(record),
            embedded.as_ref(),
            surface,
            blend,
            uses,
        )
    }

    pub(super) fn keep_recovered_curve_with_blends<'s, 'b>(
        &self,
        (index, record): (i64, &Record),
        surface: impl Fn(i64) -> Option<&'s SurfaceGeometry>,
        blend: impl Fn(i64) -> Option<&'b crate::nurbs::proc_surface::DecodedProceduralSurface>,
        uses: &[EdgeUseContext],
        curve_geo: &mut FastMap<i64, CurveGeometry>,
        stats: &mut Stats,
    ) -> Result<Recovery, CodecError> {
        let recovered = self.recover_curve_with_blends(record, surface, blend, uses)?;
        let Some(recovered) = recovered else {
            count_kind(&mut stats.procedural_curve_kinds, record.head());
            return Ok(Recovery::Unread);
        };
        recovered.count_in(stats);
        curve_geo.insert(
            index,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(recovered.curve)),
        );
        Ok(recovered
            .max_residual
            .map_or(Recovery::Exact, Recovery::Approximated))
    }

    /// The parameter curve of one use in the chart of its surface, and the
    /// interval of the use on it. `chart` gives the chart that the surface
    /// record stores its parameters in, and `pre` a predecoded side of an
    /// intcurve.
    pub(super) fn pcurve_use<'p>(
        &self,
        graph: &impl RecordGraph,
        pcurve: &Record,
        (edge, sense): (Option<&Record>, Sense),
        chart: impl FnOnce() -> Option<SupportChart>,
        pre: impl FnOnce(i64, i64) -> Option<&'p PreDecoded<(PcurveNurbs, bool)>>,
    ) -> Result<Option<(PcurveNurbs, [f64; 2], bool)>, CodecError> {
        let Some((mut curve, native_chart)) = self.stored_pcurve(graph, pcurve, pre)? else {
            return Ok(None);
        };
        let Some(chart) = chart() else {
            return Ok(None);
        };
        let offset = pcurve_uv_offset(pcurve).unwrap_or([0.0, 0.0]);
        if !offset.iter().all(|component| component.is_finite()) {
            return Err(CodecError::malformed(PcurveMetadata::NON_FINITE_UV_OFFSET));
        }
        if chart
            .normalize_with_offset(&mut curve, offset, native_chart)
            .is_none()
        {
            return Ok(None);
        }
        let edge_period = edge
            .and_then(|edge| edge.ref_at(8))
            .filter(|&curve| graph.kind(curve) == Some(RecordKind::Ellipse))
            .map(|_| std::f64::consts::TAU);
        let (interval, fallback) = coedge_pcurve_interval_with_period(
            &curve,
            edge,
            sense,
            wrapper_reversed(pcurve) == Some(true),
            edge_period,
        );
        Ok(interval.map(|interval| (curve, interval, fallback)))
    }

    fn stored_pcurve<'p>(
        &self,
        graph: &impl RecordGraph,
        pcurve: &Record,
        pre: impl FnOnce(i64, i64) -> Option<&'p PreDecoded<(PcurveNurbs, bool)>>,
    ) -> Result<Option<(PcurveNurbs, bool)>, CodecError> {
        if wrapper_reversed(pcurve).is_some() {
            if let Some(scope) = inline_pcurve_scope(pcurve) {
                return Ok(nurbs::pcurve::explicit_pcurve_cache(scope).map(|curve| (curve, true)));
            }
            let named = nurbs::toks::payload_subtype_toks(pcurve, 5, "ref").and_then(|scope| {
                match scope.interior() {
                    [_, Token::Long(index), ..] | [Token::Long(index)] => {
                        nurbs::pcurve::explicit_pcurve_cache_from_subtype_ref(
                            *index,
                            self.decodes.table,
                        )
                    }
                    _ => None,
                }
            });
            return Ok(named.map(|curve| (curve, true)));
        }
        let Some((reference, selector)) = intcurve_side(pcurve) else {
            return Ok(None);
        };
        if graph.kind(reference) != Some(RecordKind::Intcurve) {
            return Ok(None);
        }
        let Some(intcurve) = graph.record(reference) else {
            return Ok(None);
        };
        let side = PreDecoded::or_decode(pre(reference, selector), self.ctx, || {
            self.decodes.pcurve(self.ctx, &intcurve.tokens, selector)
        })
        .transpose()?;
        Ok(side.map(|(mut curve, native_chart)| {
            if (selector < 0) ^ record_reversed(intcurve) {
                curve.reverse_parameterization();
            }
            (curve, native_chart)
        }))
    }
}
