// SPDX-License-Identifier: Apache-2.0
//! The rules that turn one topology record into its neutral entity. The decode
//! of a whole record table and the decode of one history step both apply them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::decode::nurbs_curve_point_at;
use cadmpeg_ir::eval::edge_range::{canonical_conic_range, seam_allowance, snap_to_domain};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::analytic::DegenerateCurve;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, PcurveId, VertexId};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::scalar::{IncreasingParameterInterval, ParameterInterval};
use cadmpeg_ir::topology::{CoedgeUseCurve, Edge, EdgeCarrier, PcurveUse, Point, Sense};

use super::dense::{ReachableBits, RecordKind, RecordTableView};
use super::emit::{clamp_to_knot_domain, CoedgeDecodeInputs};
use super::geometry::{
    collect_carrier, double_at, record_reversed, sense_at, straight_parameter_scale,
    tolerant_coedge_extension, tolerant_coedge_parameter_start, ExtensionTail,
};
use super::records::TolerantCoedgeExtension;
use super::{count_kind, stats, Stats};
use crate::nurbs::{self, toks::SubtypeTable};
use crate::sab::{self, Record, Token};
use crate::units::{millimetres, tolerance_length, LEN_TO_MM};

/// The records of one decode and what the topology walk found out about them.
pub(super) trait RecordGraph {
    fn record(&self, index: i64) -> Option<&Record>;
    fn kind(&self, index: i64) -> Option<RecordKind>;
    /// Whether the walk set `flag`, one of the `R_*` flags, on the record.
    fn has_reach(&self, index: i64, flag: u32) -> bool;
}

/// The [`RecordGraph`] of a whole record table.
pub(super) struct TableGraph<'a, R> {
    pub(super) records: &'a [R],
    pub(super) view: &'a RecordTableView,
    pub(super) reach: &'a ReachableBits,
}

impl<R: AsRef<Record>> RecordGraph for TableGraph<'_, R> {
    fn record(&self, index: i64) -> Option<&Record> {
        self.view
            .pos_of(index)
            .map(|pos| self.records[pos].as_ref())
    }

    fn kind(&self, index: i64) -> Option<RecordKind> {
        self.view.pos_of(index).map(|pos| self.view.kinds[pos])
    }

    fn has_reach(&self, index: i64, flag: u32) -> bool {
        self.reach.has_index(self.view, index, flag)
    }
}

/// The index of a record as the native records keep it.
pub(super) fn native_index(record: &Record) -> Result<u32, CodecError> {
    u32::try_from(record.index)
        .map_err(|_| CodecError::malformed("ASM native record index exceeds the u32 range"))
}

/// The position of a `point` record, where it states one.
pub(super) fn point_position(record: &Record) -> Result<Option<FinitePoint3>, CodecError> {
    let Some(stored) = collect_carrier(record).first_position() else {
        return Ok(None);
    };
    FinitePoint3::new(millimetres(stored))
        .ok_or(Point::NON_FINITE_POSITION)
        .map(Some)
        .map_err(CodecError::malformed)
}

/// The evaluated tolerance that a `tvertex` record stores, in stored units.
pub(super) fn evaluated_vertex_tolerance(record: &Record) -> Option<f64> {
    if record.head() != "tvertex" {
        return None;
    }
    let long_fifth = matches!(record.chunk(4), Some(Token::Long(_)));
    sab::vertex_tolerance(long_fifth, |chunk| double_at(record, chunk))
}

/// The tolerance that a `tedge` record stores, in stored units.
pub(super) fn edge_tolerance(record: &Record) -> Option<f64> {
    if record.head() != "tedge" {
        return None;
    }
    sab::edge_tolerance(|chunk| double_at(record, chunk))
}

/// Whether a vertex record stores a tolerance that is neither a length nor
/// unset.
pub(super) fn invalid_vertex_tolerance(record: &Record) -> bool {
    evaluated_vertex_tolerance(record).is_some_and(sab::is_invalid_vertex_tolerance)
}

/// Whether an edge record stores a tolerance that is no length.
pub(super) fn invalid_edge_tolerance(record: &Record) -> bool {
    edge_tolerance(record).is_some_and(|value| tolerance_length(value).is_none())
}

/// The two leading tolerances of a `tvertex` record whose evaluated tolerance
/// is valid.
pub(super) fn vertex_leading_tolerances(
    kind: RecordKind,
    record: &Record,
) -> Result<Option<[FiniteReal; 2]>, CodecError> {
    if kind != RecordKind::TVertex || invalid_vertex_tolerance(record) {
        return Ok(None);
    }
    let (Some(first), Some(second)) = (double_at(record, 6), double_at(record, 7)) else {
        return Ok(None);
    };
    match [first, second].map(FiniteReal::new) {
        [Some(first), Some(second)] => Ok(Some([first, second])),
        _ => Err(CodecError::malformed(
            "vertex leading tolerance must be finite",
        )),
    }
}

/// The parameter range of an edge in the neutral chart of its curve.
#[derive(Clone, Copy)]
pub(super) struct EdgeChartRange {
    pub(super) ends: [f64; 2],
    /// Whether the ends are other than the stored parameters and more than
    /// whole turns from them.
    pub(super) computed: bool,
}

/// The stored parameter range of an edge in the neutral chart of its curve: an
/// ellipse range moves to the canonical turn, and a straight range is scaled
/// to millimetres along the unit direction.
pub(super) fn edge_chart_range(
    edge: &Record,
    curve: Option<(RecordKind, &Record)>,
) -> Option<EdgeChartRange> {
    let range = [double_at(edge, 4)?, double_at(edge, 6)?];
    let (ends, computed) = match curve {
        Some((RecordKind::Ellipse, curve)) => {
            let carrier = super::geometry::collect_carrier(curve);
            let shift = super::geometry::ellipse_carrier(&carrier).map_or(0.0, |(_, shift)| shift);
            // A reversed edge states the negated parameters of its record.
            let shift = match sense_at(edge, 9) {
                Sense::Forward => shift,
                Sense::Reversed => -shift,
            };
            let range = range.map(|parameter| parameter + shift);
            let seam = seam_allowance(IncreasingParameterInterval::TURN);
            (
                canonical_conic_range(range, seam).unwrap_or(range),
                shift != 0.0,
            )
        }
        Some((RecordKind::Straight, curve)) => {
            let scale = straight_parameter_scale(curve) * LEN_TO_MM;
            (range.map(|parameter| parameter * scale), true)
        }
        _ => (range, false),
    };
    Some(EdgeChartRange { ends, computed })
}

/// How far an edge range can pass the knot domain of its curve by rounding, as
/// a fraction of the domain width.
const EDGE_DOMAIN_ROUNDING: f64 = 1.0e-9;

pub(super) fn nurbs_domain(curve: &Curve) -> Option<IncreasingParameterInterval> {
    match &curve.geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) if !nurbs.periodic() => {
            cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(nurbs)
        }
        _ => None,
    }
}

/// The carrier of an edge whose range passes the knot domain of its curve by
/// rounding only, with the range moved onto the domain. `None` keeps the edge.
pub(super) fn clamped_edge_carrier(
    edge: &Edge,
    domain: IncreasingParameterInterval,
) -> Result<Option<EdgeCarrier>, CodecError> {
    let Some(stored) = edge.param_range().map(FiniteVector::get) else {
        return Ok(None);
    };
    let [first, last] = domain.endpoints();
    let rounding = (last * 0.5 - first * 0.5) * (2.0 * EDGE_DOMAIN_ROUNDING);
    let clamped = [
        snap_to_domain(stored[0], domain, [rounding, 0.0]),
        snap_to_domain(stored[1], domain, [0.0, rounding]),
    ];
    if clamped == stored {
        return Ok(None);
    }
    EdgeCarrier::new(edge.curve().cloned(), Some(clamped))
        .map(Some)
        .map_err(CodecError::malformed)
}

/// Whether an edge record starts and ends at one vertex on no curve or on a
/// `degenerate_curve` record. `kind_of` gives the kind of a record.
pub(super) fn is_collapsed(edge: &Record, kind_of: impl FnOnce(i64) -> Option<RecordKind>) -> bool {
    let (Some(start), Some(end)) = (edge.ref_at(3), edge.ref_at(5)) else {
        return false;
    };
    start == end
        && match edge.chunk(8) {
            Some(Token::Ref(curve)) => {
                *curve < 0 || kind_of(*curve) == Some(RecordKind::DegenerateCurve)
            }
            _ => false,
        }
}

/// Whether a record is an `edge` or `tedge` without a curve that starts and
/// ends at one vertex ([spec §6.3](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md#63-analytic-curve-byte-layouts)).
pub(super) fn is_point_edge(kind: RecordKind, record: &Record) -> bool {
    kind.is_edge()
        && matches!(record.chunk(8), Some(Token::Ref(curve)) if *curve < 0)
        && record.ref_at(3).is_some()
        && record.ref_at(3) == record.ref_at(5)
}

/// The degenerate carrier of a point edge at its vertex.
pub(super) fn point_edge_curve(
    edge: &Edge,
    id: impl FnOnce() -> CurveId,
    position_of: impl FnOnce(&VertexId) -> Option<FinitePoint3>,
) -> Option<Curve> {
    let ends = edge.ends.as_ref().filter(|ends| ends.start == ends.end)?;
    if edge.curve().is_some() {
        return None;
    }
    let position = position_of(&ends.start)?;
    Some(Curve::new(
        id(),
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(DegenerateCurve::new(
            position,
        ))),
    ))
}

/// Whether an edge takes the reversed copy of its curve: the edge runs against
/// the curve, and `both_uses` states that other edges run along it.
pub(super) fn takes_reversed_copy(edge: &Record, both_uses: impl FnOnce() -> bool) -> bool {
    sense_at(edge, 9) == Sense::Reversed && both_uses()
}

/// The sense of a face record.
pub(super) struct FaceSense {
    /// The stored sense bit.
    pub(super) native: Sense,
    /// Whether the neutral carrier has the opposite normal of the stored one.
    pub(super) carrier_flipped: bool,
}

impl FaceSense {
    pub(super) fn read(
        face: &Record,
        surface: Option<(RecordKind, &Record)>,
        inward_normal: bool,
    ) -> Self {
        let reversed = surface
            .is_some_and(|(kind, record)| kind == RecordKind::Spline && record_reversed(record));
        Self {
            native: sense_at(face, 8),
            carrier_flipped: reversed ^ inward_normal,
        }
    }

    /// The sense of the face on its neutral carrier.
    pub(super) fn on_carrier(&self) -> Sense {
        if self.carrier_flipped {
            self.native.reversed()
        } else {
            self.native
        }
    }
}

/// The solved curve that a record stores, in the direction of its use.
fn oriented_cache(record: &Record, table: &SubtypeTable, reversed: bool) -> Option<NurbsCurve> {
    let mut curve = nurbs::core::curve_cache_resolving_refs(&record.tokens, table)?;
    if reversed {
        curve.reverse_parameterization();
    }
    Some(curve)
}

/// The interval and the extension of a `tcoedge` record.
pub(super) struct TolerantUse {
    pub(super) parameter_range: FiniteVector<2>,
    pub(super) extension: TolerantCoedgeExtension,
}

impl TolerantUse {
    pub(super) fn read(
        inputs: CoedgeDecodeInputs<'_>,
        graph: &impl RecordGraph,
        kind: RecordKind,
        record: &Record,
        stats: &mut Stats,
    ) -> Result<Option<Self>, CodecError> {
        if kind != RecordKind::TCoedge {
            return Ok(None);
        }
        let start = tolerant_coedge_parameter_start(record);
        let second = start
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("tolerant coedge slot overflow"))?;
        let ext_slot = start
            .checked_add(2)
            .ok_or_else(|| CodecError::malformed("tolerant coedge slot overflow"))?;
        let (Some(first), Some(last)) = (double_at(record, start), double_at(record, second))
        else {
            return Ok(None);
        };
        let parameter_range = FiniteVector::new([first, last]).ok_or_else(|| {
            CodecError::malformed("tolerant coedge parameter interval must be finite")
        })?;
        let none = Some(TolerantCoedgeExtension::None {});
        let extension = match inputs.save_format_major {
            Some(218..=224) => {
                tolerant_coedge_extension(record, ext_slot, ExtensionTail::RecordEnd)
            }
            Some(225..) => tolerant_coedge_extension(record, ext_slot, ExtensionTail::LongField),
            Some(214 | 216..=217) => match record.chunk(ext_slot) {
                Some(Token::Ref(target)) => Some(TolerantCoedgeExtension::Reference {
                    target: (*target >= 0).then_some(*target),
                }),
                None => none,
                Some(_) => None,
            },
            Some(213 | 215) => {
                count_kind(
                    &mut stats.other_record_kinds,
                    stats::TCOEDGE_EXTENSION_UNSETTLED,
                );
                none
            }
            Some(_) => none,
            None => None,
        };
        let mut read = Self {
            parameter_range,
            extension: TolerantCoedgeExtension::None {},
        };
        if let Some(extension) = extension {
            read.extension = extension;
            if !read.has_unproven_curve() || read.follows_edge(inputs, graph, record)? {
                return Ok(Some(read));
            }
            read.extension = TolerantCoedgeExtension::None {};
        }
        count_kind(
            &mut stats.other_record_kinds,
            stats::TCOEDGE_EXTENSION_TAIL_UNREAD,
        );
        Ok(Some(read))
    }

    /// Whether the read of a `tcoedge` record depends on the curve of its edge.
    pub(super) fn reads_edge_curve(record: &Record) -> bool {
        let Some(selector) = tolerant_coedge_parameter_start(record).checked_add(3) else {
            return false;
        };
        matches!(record.chunk(selector), Some(Token::Long(1)))
            && matches!(record.chunks().next_back(), Some(Token::Long(value)) if *value > 0)
    }

    /// Whether the extension embeds a curve before a nonzero final LONG.
    fn has_unproven_curve(&self) -> bool {
        matches!(
            self.extension,
            TolerantCoedgeExtension::EmbeddedCurve {
                trailing_field: Some(_),
                ..
            }
        )
    }

    /// Whether the embedded curve agrees with the curve of the owning edge at
    /// both ends and the middle, within the tolerance of the edge.
    fn follows_edge(
        &self,
        inputs: CoedgeDecodeInputs<'_>,
        graph: &impl RecordGraph,
        record: &Record,
    ) -> Result<bool, CodecError> {
        let sampled = || {
            let edge = graph.record(record.ref_at(6)?)?;
            let carrier = graph.record(edge.ref_at(8)?)?;
            if carrier.head() != "intcurve" {
                return None;
            }
            let tolerance = edge_tolerance(edge)
                .filter(|value| *value >= 0.0)
                .map(|value| value * LEN_TO_MM)
                .filter(|value| value.is_finite())?;
            let (reversed, range) = self.curve_use()?;
            let curve = oriented_cache(record, inputs.token_table, reversed)?;
            let ends = clamp_to_knot_domain(range.ok()?, &curve).endpoints();
            let edge_curve = oriented_cache(carrier, inputs.token_table, record_reversed(carrier))?;
            let edge_range = ParameterInterval::new(edge_chart_range(edge, None)?.ends).ok()?;
            let mut edge_ends = clamp_to_knot_domain(edge_range, &edge_curve).endpoints();
            if sense_at(record, 7) == Sense::Reversed {
                edge_ends.reverse();
            }
            Some((tolerance, (curve, ends), (edge_curve, edge_ends)))
        };
        let Some((tolerance, used, on_edge)) = sampled() else {
            return Ok(false);
        };
        for fraction in [0.0, 0.5, 1.0] {
            let point = |(curve, [start, end]): &(NurbsCurve, [f64; 2])| {
                let parameter = (1.0 - fraction) * start + fraction * end;
                finite_or_refusal(nurbs_curve_point_at(inputs.ctx, curve, parameter))
                    .map(|point| point.map(FinitePoint3::get))
            };
            let (Some(point), Some(edge_point)) = (point(&used)?, point(&on_edge)?) else {
                return Ok(false);
            };
            if point.distance(edge_point) > tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The sense of the curve that the extension embeds, and the interval of
    /// its use. The interval is an error where its ends run backwards.
    fn curve_use(&self) -> Option<(bool, Result<ParameterInterval, &'static str>)> {
        let TolerantCoedgeExtension::EmbeddedCurve {
            curve_reversed,
            parameter_range,
            ..
        } = &self.extension
        else {
            return None;
        };
        let range = parameter_range.unwrap_or(self.parameter_range);
        Some((
            *curve_reversed,
            ParameterInterval::from_finite_endpoints(range),
        ))
    }

    /// The curve that the extension embeds in `record`, and the use of it.
    pub(super) fn embedded_curve(
        &self,
        record: &Record,
        table: &SubtypeTable,
        stats: &mut Stats,
        id: impl FnOnce() -> CurveId,
    ) -> Option<(Curve, CoedgeUseCurve)> {
        let (reversed, range) = self.curve_use()?;
        let Ok(range) = range else {
            count_kind(
                &mut stats.other_record_kinds,
                stats::INVALID_USE_CURVE_INTERVAL,
            );
            return None;
        };
        let curve = oriented_cache(record, table, reversed)?;
        let used = CoedgeUseCurve {
            parameter_range: clamp_to_knot_domain(range, &curve),
            curve: id(),
        };
        let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve));
        Some((Curve::new(used.curve.clone(), geometry), used))
    }
}

/// The use of a parameter curve over the interval of its coedge.
pub(super) fn pcurve_use(id: PcurveId, range: Option<[f64; 2]>) -> Result<PcurveUse, CodecError> {
    Ok(PcurveUse {
        parameter_range: range
            .map(DirectedParameterRange::new)
            .transpose()
            .map_err(CodecError::malformed)?,
        ..PcurveUse::new(id)
    })
}

#[cfg(test)]
mod tests;
