// SPDX-License-Identifier: Apache-2.0
//! Decode bounded Parasolid surface-intersection constructions.
//!
//! A type-38 construction names two support surfaces, an optional solving chart,
//! and two endpoint witnesses. The chart supplies ordered sampled points with
//! their native parameters; the endpoint witnesses bound the construction in
//! model space. The scanner joins each construction to the records its
//! references name and classifies every parsed construction by the witness it
//! failed to resolve.
//!
//! The source records live in [`chart_samples`], [`limit_state`],
//! [`support_uv_values`], and [`blend_bound_state`]. The scanners take the host
//! fixed-record [`FixedLayout`], the host's missing-value tolerance, the stream
//! [`XtKind`], and the host's chart point layout as data. The chart preamble
//! length comes from [`FixedLayout::chart`].

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::bytes::find_iter;
use cadmpeg_core::decode::{unique_entries, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::scalar::PositiveReal;
use serde::{Deserialize, Serialize};

pub mod blend_bound_state;
use blend_bound_state::BlendBoundState;
pub mod chart_samples;
pub mod limit_state;
pub(crate) mod native_parameters;
pub(crate) mod seam;
pub mod support_uv_values;
use support_uv_values::{SupportUvPacking, SupportUvValues};

use crate::records::fields::{is_null_real, NULL_REAL};
use chart_samples::{ChartPreamble, ChartSamples, SourceChartData};
use native_parameters::PointChart;

use crate::xmt::{NonNullXmt, XmtTarget};
use crate::xt::framing::read_xmt_width as read_xmt;
use crate::xt::node_kind::NodeKind;
use crate::xt::record::{limit_term_use, FixedLayout, RecordStarts};
use crate::xt::topology::{self, CompositeCurve};
use crate::xt::XtKind;

const EPS_INTERSECTION_CHART_POINTS_E9: f64 = 1.0e-9;

const INLINE_TERM_TAIL: &[u8] = b"\x00\x00\x00\x01\x01\x63\x43\x5a";
const INLINE_UV_TAIL: &[u8] = b"\x00\x00\x00\x02\x01\x66\x01";
pub(crate) type SupportUv = [Option<SupportUvLane>; 2];

/// Support parameters checked against their chart sample count.
#[derive(Debug, Clone, PartialEq)]
pub struct SupportUvLane(Vec<FiniteVector<2>>);

impl SupportUvLane {
    pub(super) fn from_present_values(values: Vec<[f64; 2]>) -> Option<Self> {
        let mut checked = Vec::new();
        for pair in values {
            if pair.iter().copied().any(is_null_real) {
                return None;
            }
            checked.push(FiniteVector::new(pair)?);
        }
        Some(Self(checked))
    }

    /// Construct one parameter pair per chart sample.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new(values: Vec<[f64; 2]>, sample_count: usize) -> Option<Self> {
        (values.len() == sample_count).then_some(())?;
        Some(Self(
            values
                .into_iter()
                .map(FiniteVector::new)
                .collect::<Option<Vec<_>>>()?,
        ))
    }

    pub(crate) fn from_checked(values: Vec<FiniteVector<2>>, sample_count: usize) -> Option<Self> {
        (values.len() == sample_count).then_some(Self(values))
    }

    /// Ordered support parameter pairs.
    pub fn as_slice(&self) -> &[FiniteVector<2>] {
        &self.0
    }
}

impl std::ops::Deref for SupportUvLane {
    type Target = [FiniteVector<2>];

    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

/// Serialized framing of one `CHART_s` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartFraming {
    /// Direct `0x0028` tag.
    Direct,
    /// `0x0028ff` escaped tag.
    Escaped,
}

/// Serialized Hvec layout of one `CHART_s` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartPointLayout {
    /// Three model-space coordinates per point.
    Xyz3,
    /// Eleven scalars containing point, two UV lanes, tangent, and parameter.
    Ext11,
}

impl ChartPointLayout {
    pub(super) const fn row_width(self) -> usize {
        match self {
            Self::Xyz3 => 24,
            Self::Ext11 => 88,
        }
    }
}

/// Serialized framing of one type-59 blend-bound record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendBoundFraming {
    /// Partition-style fields following a direct `0x003b` tag.
    PartitionDirect,
    /// Partition-style fields following an escaped `0x003bff` tag.
    PartitionEscaped,
    /// Status-framed deltas fields following a direct `0x003b` tag.
    DeltasDirect,
    /// Status-framed deltas fields following an escaped `0x003bff` tag.
    DeltasEscaped,
}

/// One complete physical `CHART_s` source record.
#[derive(Debug, Clone, PartialEq)]
pub struct ChartSourceRecord {
    /// Cross-reference index of the chart.
    pub xmt: NonNullXmt,
    /// Checked chart preamble.
    pub preamble: ChartPreamble,
    /// Points with exactly the fields admitted by their Hvec layout.
    pub data: SourceChartData,
    /// Serialized record framing.
    pub framing: ChartFraming,
    /// Type-tag offset in the inflated stream.
    pub pos: usize,
    pub(crate) rows_after_chart: usize,
}

/// A complete type-59 second-support bridge record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlendBound {
    /// The checked bridge payload.
    pub state: BlendBoundState,
    /// Serialized partition/deltas and direct/escaped framing.
    pub framing: BlendBoundFraming,
    /// Type-tag offset in the inflated stream.
    pub pos: usize,
}

/// Serialized framing of one `term_use` endpoint record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TermUseFraming {
    /// Direct `0x0029` tag.
    Direct,
    /// `0x0029ff` escaped tag.
    Escaped,
    /// Payload following the inline `term_use` descriptor.
    DescriptorInline,
}

/// Admitted endpoint-form encodings and their required leading counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TermUseForm {
    /// A limit type `L` with the inserted `L?` term-use field.
    #[serde(rename = "L?")]
    LQuestion,
    /// A limit type `L` with no inserted `term_use` field.
    #[serde(rename = "L")]
    L,
    /// A help point `H` with the inserted `H?` term-use field.
    #[serde(rename = "H?")]
    HQuestion,
    /// A help point `H` with no inserted `term_use` field.
    #[serde(rename = "H")]
    H,
    /// A boundary limit `B` with the inserted `B?` term-use field.
    #[serde(rename = "B?")]
    BQuestion,
    /// A boundary limit `B` with no inserted `term_use` field.
    #[serde(rename = "B")]
    B,
    /// `TF`-framed two-point endpoint storage.
    #[serde(rename = "TF")]
    Tf,
    /// `TS`-framed two-point endpoint storage.
    #[serde(rename = "TS")]
    Ts,
    /// A terminator `T` with no inserted `term_use` field.
    #[serde(rename = "T")]
    T,
}

impl TermUseForm {
    /// Required leading endpoint count of this form.
    pub fn count(self) -> u32 {
        match self {
            Self::LQuestion | Self::L | Self::HQuestion | Self::H | Self::BQuestion | Self::B => 1,
            Self::Tf | Self::Ts | Self::T => 2,
        }
    }

    fn from_discriminator(count: u32, bytes: &[u8], term_use: bool) -> Option<(Self, usize)> {
        let len = if term_use { 2 } else { 1 };
        let form = match bytes.get(..len)? {
            b"L?" => Self::LQuestion,
            b"H?" => Self::HQuestion,
            b"B?" => Self::BQuestion,
            b"TF" => Self::Tf,
            b"TS" => Self::Ts,
            b"L" => Self::L,
            b"H" => Self::H,
            b"B" => Self::B,
            b"T" => Self::T,
            _ => return None,
        };
        (form.count() == count).then_some((form, len))
    }
}

/// A complete `term_use` endpoint record.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TermUse {
    /// Cross-reference index of the endpoint record.
    pub xmt: NonNullXmt,
    /// Endpoint form, including its required leading count.
    pub form: TermUseForm,
    /// Complete count-selected point or extended hvec storage.
    pub data: limit_state::LimitState,
    /// Serialized record framing.
    pub framing: TermUseFraming,
    /// Tag or inline-payload offset in the inflated stream.
    pub pos: usize,
}

/// Serialized framing of one support-UV values array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportUvFraming {
    /// Direct `0x00cc` tag.
    Direct,
    /// `0x00ccff` escaped tag.
    Escaped,
    /// Payload following the inline `values` descriptor.
    DescriptorInline,
}

/// A complete support-UV values-array record.
#[derive(Debug, Clone, PartialEq)]
pub struct SupportUvRecord {
    /// Cross-reference index of the values array.
    pub xmt: NonNullXmt,
    /// Exact finite packed support tuples.
    pub values: SupportUvValues,
    /// Serialized record framing.
    pub framing: SupportUvFraming,
    /// Tag or inline-payload offset in the inflated stream.
    pub pos: usize,
}

/// The reading of an open chart end whose LIMIT reference names no LIMIT
/// record and that no unique EDGE endpoint pair witnesses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AbsentLimit {
    /// The construction stores no curve.
    Refused,
    /// The chart endpoint, which lies on both supports, stands for the exact
    /// end within `chordal_error`.
    ChartEnd,
}

/// A decoded surface-intersection construction and its solved chart cache.
#[derive(Debug, Clone)]
pub struct IntersectionCurve {
    /// Six ordered construction references.
    pub references: [Option<XmtTarget>; 6],
    pub(crate) xmt: u32,
    pub(crate) primary_support: NonNullXmt,
    pub(crate) secondary_support: Option<NonNullXmt>,
    /// Type-tag offset of the construction record.
    pub pos: usize,
    pub(crate) samples: ChartSamples,
    /// The stored points of a chart that states no parameters.
    pub(crate) point_chart: Option<PointChart>,
    /// Chart chordal error in millimetres; `None` when the chart states a
    /// null chordal error.
    pub(crate) fit_tolerance: Option<FitTolerance>,
    pub(crate) support_uv: SupportUv,
    pub(crate) ext_support_uv: SupportUv,
    pub(crate) terminator_extended: [bool; 2],
    pub(crate) limit_absent: bool,
    pub(crate) rows_after_chart: bool,
    pub(crate) base_scale_assumed: bool,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DistinctSupports([NonNullXmt; 2]);

impl DistinctSupports {
    fn new(first: NonNullXmt, second: NonNullXmt) -> Option<Self> {
        (first != second).then_some(Self([first, second]))
    }

    pub(crate) fn references(self) -> [NonNullXmt; 2] {
        self.0
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct UnchartedIntersection {
    pub(crate) xmt: u32,
    pub(crate) supports: DistinctSupports,
    pub(crate) endpoints: [FinitePoint3; 2],
    pub(crate) tolerance: PositiveReal,
}

/// Rejection census for structurally decoded intersection constructions whose
/// solved chart carrier is incomplete or inconsistent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RejectionCounts {
    /// The construction did not resolve a valid primary support relation.
    pub missing_support: usize,
    /// The construction's `CHART_s` reference did not resolve to a valid chart.
    pub missing_chart: usize,
    /// The start term-use reference did not resolve.
    pub missing_start_term: usize,
    /// The end term-use reference did not resolve.
    pub missing_end_term: usize,
    /// A term-use endpoint lies outside the chart's chordal-error contract.
    pub endpoint_mismatch: usize,
}

impl RejectionCounts {
    /// Total rejected construction count.
    pub fn total(self) -> usize {
        self.missing_support
            + self.missing_chart
            + self.missing_start_term
            + self.missing_end_term
            + self.endpoint_mismatch
    }

    fn add(&mut self, rejection: Rejection) {
        match rejection {
            Rejection::MissingSupport => self.missing_support += 1,
            Rejection::MissingChart => self.missing_chart += 1,
            Rejection::MissingStartTerm => self.missing_start_term += 1,
            Rejection::MissingEndTerm => self.missing_end_term += 1,
            Rejection::EndpointMismatch => self.endpoint_mismatch += 1,
        }
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.missing_support += other.missing_support;
        self.missing_chart += other.missing_chart;
        self.missing_start_term += other.missing_start_term;
        self.missing_end_term += other.missing_end_term;
        self.endpoint_mismatch += other.endpoint_mismatch;
    }
}

/// Complete chart-carrier scan result.
#[derive(Debug, Clone, Default)]
pub struct CurveScan {
    /// Structurally valid constructions remaining after duplicate-identity
    /// removal.
    pub source_constructions: Vec<CompositeCurve>,
    pub(crate) constructions: Vec<CompositeCurve>,
    pub(crate) curves: Vec<IntersectionCurve>,
    pub(crate) uncharted: Vec<UnchartedIntersection>,
    pub(crate) rejected: RejectionCounts,
    pub(crate) duplicates: Vec<CompositeCurve>,
    pub(crate) unread: Vec<(u32, std::ops::Range<usize>)>,
}

#[derive(Debug, Clone, Copy)]
enum Rejection {
    MissingSupport,
    MissingChart,
    MissingStartTerm,
    MissingEndTerm,
    EndpointMismatch,
}

enum EnrichError {
    Rejected(Rejection),
    Resource(CodecError),
}

impl From<Rejection> for EnrichError {
    fn from(value: Rejection) -> Self {
        Self::Rejected(value)
    }
}

impl From<CodecError> for EnrichError {
    fn from(value: CodecError) -> Self {
        Self::Resource(value)
    }
}

#[derive(Debug, Clone)]
struct Chart {
    samples: ChartSamples,
    /// The chart's chordal error in millimetres; `None` for a null value.
    fit_tolerance: Option<FitTolerance>,
    ext_support_uv: SupportUv,
    chord_scale: Option<f64>,
    rows_after_count: bool,
    base_scale_assumed: bool,
}

#[derive(Debug, Clone, Copy)]
struct TermWitness {
    point: Point3,
    branch: Option<Point3>,
}

/// Decode type-38 constructions whose referenced chart and endpoint witnesses
/// form a complete solved cache.
///
/// `layout` supplies the fixed-record lengths, payload shifts, and chart
/// preamble; `kind` selects the stream grammar; `point_layout` selects the chart point
/// storage.
///
/// # Errors
///
/// Returns the host resource refusal when a bounded read or allocation fails.
pub fn curves(
    layout: &dyn FixedLayout,
    stream: &[u8],
    kind: XtKind,
    point_layout: ChartPointLayout,
) -> Result<Vec<IntersectionCurve>, CodecError> {
    Ok(scan(layout, stream, kind, point_layout)?.curves)
}

fn scan(
    layout: &dyn FixedLayout,
    stream: &[u8],
    kind: XtKind,
    point_layout: ChartPointLayout,
) -> Result<CurveScan, CodecError> {
    let graph = topology::Graph::parse(stream, layout);
    scan_with_graph(
        layout,
        stream,
        &graph,
        kind,
        point_layout,
        AbsentLimit::Refused,
    )
}

pub(crate) fn scan_with_graph(
    layout: &dyn FixedLayout,
    stream: &[u8],
    graph: &topology::Graph,
    kind: XtKind,
    point_layout: ChartPointLayout,
    absent_limit: AbsentLimit,
) -> Result<CurveScan, CodecError> {
    let starts = graph.record_starts();
    let uv = uv_records(stream, starts);
    let mut constructions = graph.composite_curves();
    append_declared_composite_curves(stream, layout, kind, &mut constructions);
    let read = constructions
        .iter()
        .map(|construction| construction.pos)
        .collect::<BTreeSet<_>>();
    let unread = graph
        .of_kind(NodeKind::Intersection)
        .filter(|node| !read.contains(&node.pos()))
        .map(|node| (node.xmt(), node.pos()..node.end()))
        .collect();
    let mut scan = scan_with_auxiliaries(
        AuxiliaryMaps {
            charts: &chart_records(layout, stream, point_layout, starts),
            terms: &term_records(stream, point_layout, starts),
            uv: &uv,
            bridges: &blend_bound_records(stream, starts),
        },
        graph,
        constructions,
        absent_limit,
    )?;
    scan.unread = unread;
    Ok(scan)
}

fn append_declared_composite_curves(
    stream: &[u8],
    layout: &dyn FixedLayout,
    kind: XtKind,
    constructions: &mut Vec<CompositeCurve>,
) {
    let framed = constructions.len();
    for declared in topology::declared_composite_curves(stream, layout, kind) {
        let same_record = constructions[..framed]
            .iter()
            .any(|framed| framed.pos == declared.pos && same_record_fields(framed, &declared));
        if !same_record {
            constructions.push(declared);
        }
    }
}

fn same_record_fields(a: &CompositeCurve, b: &CompositeCurve) -> bool {
    a.xmt == b.xmt
        && a.header_references == b.header_references
        && a.sense == b.sense
        && a.references == b.references
}

#[derive(Clone, Copy)]
struct AuxiliaryMaps<'a> {
    charts: &'a BTreeMap<u32, Chart>,
    terms: &'a BTreeMap<u32, TermWitness>,
    uv: &'a BTreeMap<u32, SupportUvValues>,
    bridges: &'a BTreeMap<u32, u32>,
}

fn same_construction(left: CompositeCurve, right: CompositeCurve) -> bool {
    left.pos == right.pos
}

fn scan_with_auxiliaries(
    maps: AuxiliaryMaps<'_>,
    graph: &topology::Graph,
    constructions: Vec<CompositeCurve>,
    absent_limit: AbsentLimit,
) -> Result<CurveScan, CodecError> {
    let AuxiliaryMaps {
        terms, uv, bridges, ..
    } = maps;
    let referenced_curves = graph.referenced_curve_xmts();
    let mut result = CurveScan::default();
    let mut records = BTreeMap::<u32, Vec<CompositeCurve>>::new();
    let mut order = Vec::new();
    for construction in constructions {
        let framings = records.entry(construction.xmt).or_default();
        if framings.is_empty() {
            order.push(construction.xmt);
        }
        if !framings
            .iter()
            .any(|kept| same_construction(*kept, construction))
        {
            framings.push(construction);
        }
    }
    let mut constructions = Vec::new();
    for xmt in order {
        match records.get(&xmt).map(Vec::as_slice) {
            Some([construction]) => constructions.push(*construction),
            Some(distinct) => result.duplicates.extend_from_slice(distinct),
            None => {}
        }
    }
    for construction in constructions.iter().copied() {
        let witness =
            std::cell::LazyCell::new(|| graph.unique_curve_edge_witness(construction.xmt));
        let supports =
            std::cell::LazyCell::new(|| construction_supports(construction, uv, bridges, graph));
        match enrich(construction, maps, graph, absent_limit) {
            Ok(curve) => {
                result.constructions.push(construction);
                result.curves.push(curve);
            }
            Err(EnrichError::Rejected(rejection))
                if referenced_curves.contains(&construction.xmt)
                    && supports.is_some()
                    && (construction_has_endpoint_terms(construction, terms)
                        || witness.is_some()) =>
            {
                result.constructions.push(construction);
                if matches!(rejection, Rejection::MissingChart) {
                    if let (Some(supports), Some((endpoints, tolerance))) = (
                        supports.and_then(|(primary, secondary)| {
                            DistinctSupports::new(primary, secondary?)
                        }),
                        witness.as_ref().and_then(|witness| {
                            let tolerance = if is_null_real(witness.tolerance()) {
                                crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM
                            } else {
                                witness.tolerance() * 1000.0
                            };
                            Some((witness.endpoints, PositiveReal::new(tolerance)?))
                        }),
                    ) {
                        result.uncharted.push(UnchartedIntersection {
                            xmt: construction.xmt,
                            supports,
                            endpoints,
                            tolerance,
                        });
                    }
                }
                result.rejected.add(rejection);
            }
            Err(EnrichError::Rejected(Rejection::MissingSupport))
                if referenced_curves.contains(&construction.xmt) =>
            {
                result.rejected.add(Rejection::MissingSupport);
            }
            Err(EnrichError::Rejected(_)) => {}
            Err(EnrichError::Resource(error)) => return Err(error),
        }
    }
    result.source_constructions = constructions;
    Ok(result)
}

fn enrich(
    construction: CompositeCurve,
    maps: AuxiliaryMaps<'_>,
    graph: &topology::Graph,
    absent_limit: AbsentLimit,
) -> Result<IntersectionCurve, EnrichError> {
    let AuxiliaryMaps {
        charts,
        terms,
        uv,
        bridges,
    } = maps;
    let chart = construction.references[2]
        .and_then(|target| charts.get(&u32::from(target)))
        .ok_or(Rejection::MissingChart)?;
    let witnesses = [
        construction.references[3]
            .and_then(|target| terms.get(&u32::from(target)))
            .copied(),
        construction.references[4]
            .and_then(|target| terms.get(&u32::from(target)))
            .copied(),
    ];
    let support_uv_rows = construction.references[5]
        .and_then(|target| uv.get(&u32::from(target)))
        .map(SupportUvValues::row_count);
    let (samples, point_chart, terminator_extended) =
        terminated_samples(chart, witnesses, support_uv_rows)?;
    let chart_endpoints = samples.endpoints();
    let serialized_terms = witnesses.map(|witness| witness.map(|witness| witness.point));
    let closed_chart = serialized_terms.iter().all(Option::is_none)
        && Point3::distance(chart_endpoints[0], chart_endpoints[1])
            <= chart_allowance(chart.fit_tolerance);
    let mut limit_absent = false;
    if !closed_chart && serialized_terms.iter().any(Option::is_none) {
        let witnessed = graph
            .unique_curve_edge_witness(construction.xmt)
            .is_some_and(|witness| {
                [[0usize, 1usize], [1usize, 0usize]]
                    .into_iter()
                    .filter(|permutation| {
                        permutation.iter().enumerate().all(|(ordinal, topology)| {
                            Point3::distance(
                                chart_endpoints[ordinal],
                                witness.endpoints[*topology].get(),
                            ) <= chart_allowance(chart.fit_tolerance)
                        })
                    })
                    .count()
                    == 1
            });
        match (witnessed, absent_limit) {
            (true, _) => {}
            (false, AbsentLimit::ChartEnd) => limit_absent = true,
            (false, AbsentLimit::Refused) => {
                return Err((if serialized_terms[0].is_none() {
                    Rejection::MissingStartTerm
                } else {
                    Rejection::MissingEndTerm
                })
                .into());
            }
        }
    }
    let (primary_support, secondary_support) =
        construction_supports(construction, uv, bridges, graph).ok_or(Rejection::MissingSupport)?;
    let support_uv = match construction.references[5].and_then(|target| uv.get(&u32::from(target)))
    {
        Some(values) => values.support_uv(samples.len()),
        None => [None, None],
    };
    let ext_support_uv = [
        chart.ext_support_uv[0]
            .as_ref()
            .map(|lane| {
                SupportUvLane::from_checked(lane.as_slice().to_vec(), lane.as_slice().len())
                    .ok_or_else(|| CodecError::malformed("copied support-UV lane count"))
            })
            .transpose()?,
        chart.ext_support_uv[1]
            .as_ref()
            .map(|lane| {
                SupportUvLane::from_checked(lane.as_slice().to_vec(), lane.as_slice().len())
                    .ok_or_else(|| CodecError::malformed("copied support-UV lane count"))
            })
            .transpose()?,
    ];
    Ok(IntersectionCurve {
        references: construction.references,
        xmt: construction.xmt,
        primary_support,
        secondary_support,
        pos: construction.pos,
        samples,
        point_chart,
        fit_tolerance: chart.fit_tolerance,
        support_uv,
        ext_support_uv,
        terminator_extended,
        limit_absent,
        rows_after_chart: chart.rows_after_count,
        base_scale_assumed: chart.base_scale_assumed,
    })
}

/// A terminator past the chart endpoint that it replaces has the endpoint's
/// parameter plus its distance at the scale of the chart there: the parameter
/// that a trimmed curve stores for it.
fn terminated_samples(
    chart: &Chart,
    witnesses: [Option<TermWitness>; 2],
    support_uv_rows: Option<usize>,
) -> Result<(ChartSamples, Option<PointChart>, [bool; 2]), Rejection> {
    let tolerance = chart_allowance(chart.fit_tolerance);
    let endpoints = chart.samples.endpoints();
    let extendable = [0usize, 1].map(|end| {
        chart.chord_scale.is_some()
            && witnesses[end].is_some_and(|witness| {
                witness.point != endpoints[end]
                    && witness.branch.is_some_and(|branch| {
                        branch != witness.point
                            && Point3::distance(branch, endpoints[end]) <= tolerance
                    })
            })
    });
    let extend_for_uv = support_uv_rows.is_some_and(|rows| {
        rows == chart.samples.len() + usize::from(extendable[0]) + usize::from(extendable[1])
    });
    let mut samples = chart.samples.clone();
    let mut point_chart = chart.chord_scale.map(|scale| {
        PointChart::new(
            chart.samples.iter_finite_points().collect(),
            chart.samples.parameter_range()[0],
            scale,
        )
    });
    let mut extended = [false, false];
    for (end, witness) in witnesses.into_iter().enumerate() {
        let Some(TermWitness { point, branch }) = witness else {
            continue;
        };
        (samples, extended[end]) = if extend_for_uv && extendable[end] {
            let scale = chart.chord_scale.ok_or(Rejection::EndpointMismatch)?;
            (
                samples
                    .extended_to(end, point, scale)
                    .ok_or(Rejection::EndpointMismatch)?,
                true,
            )
        } else {
            samples
                .terminated(end, (point, branch), tolerance, chart.chord_scale)
                .ok_or(Rejection::EndpointMismatch)?
        };
        point_chart = if extended[end] {
            point_chart.and_then(|chart| chart.extended_to(end, point))
        } else {
            point_chart.map(|chart| chart.ended_at(end, point))
        };
    }
    Ok((samples, point_chart, extended))
}

fn construction_supports(
    construction: CompositeCurve,
    uv: &BTreeMap<u32, SupportUvValues>,
    bridges: &BTreeMap<u32, u32>,
    graph: &topology::Graph,
) -> Option<(NonNullXmt, Option<NonNullXmt>)> {
    // Both construction forms preserve the same serialized support slots.
    // A single marker-3 lane selects original slot 1 as primary; marker 4
    // and an absent unique values array preserve the serialized order.
    let (primary, bridge) = match construction.references[5]
        .and_then(|target| uv.get(&u32::from(target)))
        .map(SupportUvValues::packing)
    {
        Some(SupportUvPacking::Form3) => (construction.references[1], construction.references[0]),
        Some(SupportUvPacking::Form2 | SupportUvPacking::Form4) | None => {
            (construction.references[0], construction.references[1])
        }
    };
    let support = |reference: Option<XmtTarget>| {
        let reference = u32::from(reference?);
        if is_surface(graph, reference) {
            Some(reference)
        } else {
            bridges.get(&reference).copied()
        }
    };
    let primary = support(primary)?;
    let secondary = support(bridge)
        .filter(|secondary| *secondary != primary)
        .and_then(|secondary| NonNullXmt::try_from(secondary).ok());
    Some((NonNullXmt::try_from(primary).ok()?, secondary))
}

fn construction_has_endpoint_terms(
    construction: CompositeCurve,
    terms: &BTreeMap<u32, TermWitness>,
) -> bool {
    construction.references[2..=4].iter().all(Option::is_none)
        || construction.references[3..=4]
            .iter()
            .all(|reference| reference.is_some_and(|target| terms.contains_key(&u32::from(target))))
}

fn sole_records<T>(records: impl IntoIterator<Item = (u32, T)>) -> BTreeMap<u32, T> {
    let sole: HashMap<_, _> = unique_entries(records);
    sole.into_iter().collect()
}

fn blend_bound_records(stream: &[u8], starts: RecordStarts<'_>) -> BTreeMap<u32, u32> {
    let mut records = BTreeMap::new();
    for bound in blend_bounds_from(stream, starts) {
        records.insert(bound.state.xmt(), bound.state.blend_surface());
    }
    records
}

/// Decode complete type-59 second-support bridge records.
pub fn blend_bounds(stream: &[u8]) -> Vec<BlendBound> {
    blend_bounds_from(stream, RecordStarts::Scan)
}

fn blend_bounds_from(stream: &[u8], starts: RecordStarts<'_>) -> Vec<BlendBound> {
    sole_records(
        starts
            .tags(stream, 59)
            .into_iter()
            .filter_map(|(tag, node_end)| {
                let (bound, end) = blend_bound_at(stream, tag)?;
                node_end
                    .is_none_or(|node| node == end)
                    .then(|| (bound.state.xmt(), bound))
            }),
    )
    .into_values()
    .collect()
}

/// Decode the complete type-59 bridge record at `tag`, with its end offset.
pub(crate) fn blend_bound_at(stream: &[u8], tag: usize) -> Option<(BlendBound, usize)> {
    (stream.get(tag..tag + 2) == Some(&[0, 59])).then_some(())?;
    let mut candidate = None;
    for framing in [
        BlendBoundFraming::PartitionDirect,
        BlendBoundFraming::PartitionEscaped,
        BlendBoundFraming::DeltasDirect,
        BlendBoundFraming::DeltasEscaped,
    ] {
        if matches!(
            framing,
            BlendBoundFraming::PartitionEscaped | BlendBoundFraming::DeltasEscaped
        ) && stream.get(tag + 2) != Some(&0xff)
        {
            continue;
        }
        let Some((bound, end)) = blend_bound_layout(stream, tag, framing) else {
            continue;
        };
        if candidate.is_some() {
            return None;
        }
        candidate = Some((bound, end));
    }
    candidate
}

fn blend_bound_layout(
    stream: &[u8],
    tag: usize,
    framing: BlendBoundFraming,
) -> Option<(BlendBound, usize)> {
    let escaped = matches!(
        framing,
        BlendBoundFraming::PartitionEscaped | BlendBoundFraming::DeltasEscaped
    );
    let status_framed = matches!(
        framing,
        BlendBoundFraming::DeltasDirect | BlendBoundFraming::DeltasEscaped
    );
    let mut at = tag.checked_add(2 + usize::from(escaped))?;
    let (xmt, consumed) = read_xmt(stream, at)?;
    at = at.checked_add(consumed + 4)?;
    let mut header = [0u32; 5];
    for reference in &mut header {
        let (value, consumed) = read_xmt(stream, at)?;
        *reference = value;
        at += consumed;
        if status_framed {
            (*stream.get(at)? <= 1).then_some(())?;
            at += 1;
        }
    }
    let sense = match stream.get(at) {
        Some(b'+') => true,
        Some(b'-') => false,
        _ => return None,
    };
    at += 1;
    let (boundary, consumed) = read_xmt(stream, at)?;
    at += consumed;
    let (surface, consumed) = read_xmt(stream, at)?;
    at += consumed;
    if status_framed {
        (stream.get(at) == Some(&1)).then_some(())?;
        at += 1;
    }
    Some((
        BlendBound {
            state: BlendBoundState::new(xmt, header, sense, boundary, surface).ok()?,
            framing,
            pos: tag,
        },
        at,
    ))
}

fn is_surface(graph: &topology::Graph, xmt: u32) -> bool {
    [
        NodeKind::Plane,
        NodeKind::Cylinder,
        NodeKind::Cone,
        NodeKind::Sphere,
        NodeKind::Torus,
        NodeKind::SweptSurface,
        NodeKind::SpunSurface,
        NodeKind::BlendSurface,
        NodeKind::OffsetSurface,
        NodeKind::BSurface,
        NodeKind::SweptSurface,
        NodeKind::SpunSurface,
    ]
    .into_iter()
    .any(|kind| graph.get(kind, xmt).is_some())
}

/// The distance in millimetres within which a chart point matches a witness: the chart's
/// chordal error, or the linear resolution for a null chordal error.
#[must_use]
pub fn chart_allowance(fit_tolerance: Option<FitTolerance>) -> f64 {
    fit_tolerance.map_or(
        crate::xt::emitted::carrier::LINEAR_RESOLUTION_MM,
        FitTolerance::get,
    )
}

fn chart_records(
    layout: &dyn FixedLayout,
    stream: &[u8],
    point_layout: ChartPointLayout,
    starts: RecordStarts<'_>,
) -> BTreeMap<u32, Chart> {
    let mut out = BTreeMap::new();
    let mut complemented = BTreeSet::new();
    let mut duplicates = BTreeSet::new();
    for source in chart_source_records_from(
        layout,
        stream,
        point_layout,
        starts,
        point_layout == ChartPointLayout::Xyz3,
    ) {
        if duplicates.contains(&u32::from(source.xmt)) {
            continue;
        }
        let Ok(fit_tolerance) = source.preamble.fit_tolerance() else {
            continue;
        };
        let has_native_parameters = source.data.point_layout() == ChartPointLayout::Ext11;
        let Some((samples, ext_support_uv)) = source.data.into_samples(source.preamble) else {
            continue;
        };
        let candidate = Chart {
            samples,
            fit_tolerance,
            ext_support_uv,
            chord_scale: (!has_native_parameters).then(|| source.preamble.base_scale()),
            rows_after_count: source.rows_after_chart > 0,
            base_scale_assumed: source.preamble.base_scale_assumed(),
        };

        match out.entry(u32::from(source.xmt)) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(candidate);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let complements = !complemented.contains(&u32::from(source.xmt))
                    && has_native_parameters
                    && entry
                        .get()
                        .samples
                        .iter_points()
                        .zip(candidate.samples.iter_points())
                        .all(|(first, second)| {
                            Point3::distance(first, second)
                                <= chart_allowance(entry.get().fit_tolerance)
                                    .max(chart_allowance(candidate.fit_tolerance))
                        })
                    && entry
                        .get_mut()
                        .samples
                        .replace_parameters_from(&candidate.samples);
                if complements {
                    entry.get_mut().ext_support_uv = candidate.ext_support_uv;
                    entry.get_mut().chord_scale = None;
                    complemented.insert(u32::from(source.xmt));
                } else {
                    entry.remove();
                    duplicates.insert(u32::from(source.xmt));
                }
            }
        }
    }
    out
}

/// Decode every complete physical direct or escaped `CHART_s` source record.
///
/// `layout` supplies the chart preamble length; `point_layout` selects the
/// chart point storage.
pub fn chart_source_records(
    layout: &dyn FixedLayout,
    stream: &[u8],
    point_layout: ChartPointLayout,
) -> Vec<ChartSourceRecord> {
    chart_source_records_from(layout, stream, point_layout, RecordStarts::Scan, false)
}

fn chart_source_records_from(
    layout: &dyn FixedLayout,
    stream: &[u8],
    point_layout: ChartPointLayout,
    starts: RecordStarts<'_>,
    allow_null_base_scale: bool,
) -> Vec<ChartSourceRecord> {
    let mut out = Vec::new();
    if let RecordStarts::Nodes { .. } = starts {
        for (tag, node_end) in starts.tags(stream, 40) {
            if let Some((record, _)) = chart_source_record_at_inner(
                layout,
                stream,
                tag,
                point_layout,
                allow_null_base_scale,
            )
            .filter(|(_, end)| node_end == Some(*end))
            {
                out.push(record);
            }
        }
        return out;
    }

    let mut tag = 0usize;
    while tag.checked_add(2).is_some_and(|end| end <= stream.len()) {
        if stream.get(tag..tag + 2) == Some(&[0, 40]) {
            if let Some((record, end)) = chart_source_record_at_inner(
                layout,
                stream,
                tag,
                point_layout,
                allow_null_base_scale,
            ) {
                out.push(record);
                tag = end;
                continue;
            }
        }
        tag += 1;
    }
    out
}

fn probe_escape<T>(
    stream: &[u8],
    tag: usize,
    expected_tag: [u8; 2],
    mut decode: impl FnMut(usize, bool) -> Option<T>,
) -> Option<T> {
    (stream.get(tag..tag + 2) == Some(&expected_tag)).then_some(())?;
    for escaped in [false, true] {
        if escaped && stream.get(tag + 2) != Some(&0xff) {
            continue;
        }
        if let Some(value) = decode(tag + 2 + usize::from(escaped), escaped) {
            return Some(value);
        }
    }
    None
}

/// Decode the complete `CHART_s` source record at `tag`, with its end offset.
///
/// `layout` supplies the chart preamble length; `point_layout` selects the
/// chart point storage.
pub fn chart_source_record_at(
    layout: &dyn FixedLayout,
    stream: &[u8],
    tag: usize,
    point_layout: ChartPointLayout,
) -> Option<(ChartSourceRecord, usize)> {
    chart_source_record_at_inner(layout, stream, tag, point_layout, false)
}

fn chart_source_record_at_inner(
    layout: &dyn FixedLayout,
    stream: &[u8],
    tag: usize,
    point_layout: ChartPointLayout,
    allow_null_base_scale: bool,
) -> Option<(ChartSourceRecord, usize)> {
    probe_escape(stream, tag, [0, 40], |base, escaped| {
        let count = View::over_retained(stream)
            .child(base, stream.len())
            .and_then(|mut view| view.u32_be())
            .and_then(|value| usize::try_from(value).ok())?;
        let (xmt, xmt_len) = read_xmt(stream, base + 4)?;
        let xmt = NonNullXmt::try_from(xmt).ok()?;
        let preamble = base + 4 + xmt_len;
        let mut head = View::over_retained(stream).child(preamble, stream.len())?;
        #[rustfmt::skip]
        let (
            Some(base_parameter), Some(base_scale), Some(chart_count), Some(chordal_error),
            Some(angular_error), Some(e0), Some(e1),
        ) = (
            head.f64_be(), head.f64_be(), head.u32_be(), head.f64_be(), head.f64_be(),
            head.f64_be(), head.f64_be(),
        ) else { return None; };
        let chart_rows = cadmpeg_core::decode::index_from_u32(chart_count);
        let rows_after_chart = count.checked_sub(chart_rows)?;
        if [e0, e1] != [NULL_REAL, NULL_REAL] {
            return None;
        }
        let preamble_values = if allow_null_base_scale && point_layout == ChartPointLayout::Xyz3 {
            ChartPreamble::new_allowing_null_base_scale(
                base_parameter,
                base_scale,
                chordal_error,
                angular_error,
            )
        } else {
            ChartPreamble::new(base_parameter, base_scale, chordal_error, angular_error)
        }
        .ok()?;
        let block = preamble + layout.chart().preamble_len;
        let (data, chart_end) = chart_points(stream, block, chart_rows, point_layout)?;
        let end = rows_after_chart
            .checked_mul(point_layout.row_width())
            .and_then(|bytes| chart_end.checked_add(bytes))
            .filter(|end| *end <= stream.len())?;
        Some((
            ChartSourceRecord {
                xmt,
                preamble: preamble_values,
                data,
                framing: if escaped {
                    ChartFraming::Escaped
                } else {
                    ChartFraming::Direct
                },
                pos: tag,
                rows_after_chart,
            },
            end,
        ))
    })
}

fn chart_points(
    stream: &[u8],
    block: usize,
    count: usize,
    point_layout: ChartPointLayout,
) -> Option<(SourceChartData, usize)> {
    let point_width = point_layout.row_width();
    let end = count
        .checked_mul(point_width)
        .and_then(|bytes| block.checked_add(bytes))?;
    stream.get(block..end)?;
    if point_layout == ChartPointLayout::Xyz3 {
        let mut points = Vec::new();
        for index in 0..count {
            let point = point_m(stream, block + index * 24)?;
            points.push(Point3::from(point.get()));
        }
        return SourceChartData::xyz3(points).ok().map(|data| (data, end));
    }

    let mut points = Vec::new();
    let mut native_parameters = Vec::new();
    let mut ext_support_uv = [Some(Vec::new()), Some(Vec::new())];
    for index in 0..count {
        let (point, parameter, lanes) =
            chart_ext_point_at(stream, block + index * ChartPointLayout::Ext11.row_width())?;
        points.push(point);
        native_parameters.push(parameter);
        for lane in 0..2 {
            if lanes[lane]
                .iter()
                .all(|value| value.is_finite() && !is_null_real(*value))
            {
                if let Some(values) = &mut ext_support_uv[lane] {
                    values.push(lanes[lane]);
                }
            } else {
                ext_support_uv[lane] = None;
            }
        }
    }
    SourceChartData::ext11(points, native_parameters, ext_support_uv)
        .ok()
        .map(|data| (data, end))
}

pub(super) fn is_unit_tangent(tangent: [f64; 3]) -> bool {
    let [x, y, z] = tangent;
    (x.hypot(y).hypot(z) - 1.0).abs() < EPS_INTERSECTION_CHART_POINTS_E9
}

pub(super) fn read_ext11_row(
    stream: &[u8],
    at: usize,
) -> Option<(FiniteVector<3>, [f64; 4], [f64; 3], f64)> {
    let xyz_width = ChartPointLayout::Xyz3.row_width();
    let ext_width = ChartPointLayout::Ext11.row_width();
    let point = point_m(stream, at)?;
    let mut mid = View::over_retained(stream)
        .child(at.checked_add(xyz_width)?, at.checked_add(ext_width)?)?;
    let uv = [mid.f64_be()?, mid.f64_be()?, mid.f64_be()?, mid.f64_be()?];
    let tangent = [mid.f64_be()?, mid.f64_be()?, mid.f64_be()?];
    let parameter = mid.f64_be()?;
    is_unit_tangent(tangent).then_some((point, uv, tangent, parameter))
}

fn chart_ext_point_at(stream: &[u8], at: usize) -> Option<(Point3, f64, [[f64; 2]; 2])> {
    let (point, [u0, u1, v0, v1], _, parameter) = read_ext11_row(stream, at)?;
    Some((Point3::from(point.get()), parameter, [[u0, v0], [u1, v1]]))
}

fn term_records(
    stream: &[u8],
    layout: ChartPointLayout,
    starts: RecordStarts<'_>,
) -> BTreeMap<u32, TermWitness> {
    sole_records(
        term_use_records_from(stream, layout, starts)
            .into_iter()
            .map(|term| {
                let witness = TermWitness {
                    point: Point3::from(term.data.point().get()),
                    branch: term
                        .data
                        .branch_point()
                        .map(|branch| Point3::from(branch.get())),
                };
                (u32::from(term.xmt), witness)
            }),
    )
}

/// Retain complete physical LIMIT frames, including duplicate XMT identities.
pub fn term_use_records(stream: &[u8], layout: ChartPointLayout) -> Vec<TermUse> {
    term_use_records_from(stream, layout, RecordStarts::Scan)
}

fn term_use_records_from(
    stream: &[u8],
    layout: ChartPointLayout,
    starts: RecordStarts<'_>,
) -> Vec<TermUse> {
    let mut out = Vec::new();
    let (term_use, exact) = match starts {
        RecordStarts::Scan => (true, false),
        RecordStarts::Nodes { limit_term_use, .. } => (limit_term_use, true),
    };
    for (tag, node_end) in starts.tags(stream, 41) {
        if let Some((term, _)) = term_use_at(stream, tag, layout, term_use)
            .filter(|(_, end)| !exact || node_end == Some(*end))
        {
            out.push(term);
        }
    }
    for label in find_iter(stream, b"term_use") {
        let tail = label + b"term_use".len();
        if stream.get(tail..tail + INLINE_TERM_TAIL.len()) == Some(INLINE_TERM_TAIL) {
            let pos = tail + INLINE_TERM_TAIL.len();
            if let Some((term, _)) = term_at(
                stream,
                pos,
                TermUseFraming::DescriptorInline,
                pos,
                layout,
                true,
            ) {
                out.push(term);
            }
        }
    }
    out.sort_by_key(|a| a.pos);
    out
}

/// The LIMIT record at `tag`; `term_use` states whether the stream's LIMIT
/// schema carries the inserted `term_use` field.
pub fn term_use_at(
    stream: &[u8],
    tag: usize,
    layout: ChartPointLayout,
    term_use: bool,
) -> Option<(TermUse, usize)> {
    probe_escape(stream, tag, [0, 41], |base, escaped| {
        let framing = if escaped {
            TermUseFraming::Escaped
        } else {
            TermUseFraming::Direct
        };
        term_at(stream, base, framing, tag, layout, term_use)
    })
}

fn term_at(
    stream: &[u8],
    base: usize,
    framing: TermUseFraming,
    pos: usize,
    layout: ChartPointLayout,
    term_use: bool,
) -> Option<(TermUse, usize)> {
    let count = View::over_retained(stream)
        .child(base, stream.len())?
        .u32_be()?;
    let (xmt, xmt_len) = read_xmt(stream, base + 4)?;
    let xmt = NonNullXmt::try_from(xmt).ok()?;
    let payload = base + 4 + xmt_len;
    let (form, len) = TermUseForm::from_discriminator(count, stream.get(payload..)?, term_use)?;
    let (data, end) =
        limit_state::LimitState::read(stream, payload.checked_add(len)?, form, layout)?;
    Some((
        TermUse {
            xmt,
            form,
            data,
            framing,
            pos,
        },
        end,
    ))
}

fn uv_records(stream: &[u8], starts: RecordStarts<'_>) -> BTreeMap<u32, SupportUvValues> {
    let mut records = BTreeMap::new();
    for record in support_uv_records_from(stream, starts) {
        records.insert(u32::from(record.xmt), record.values);
    }
    records
}

/// Decode complete direct, escaped, and descriptor-inline support-UV arrays.
pub fn support_uv_records(stream: &[u8]) -> Vec<SupportUvRecord> {
    support_uv_records_from(stream, RecordStarts::Scan)
}

fn support_uv_records_from(stream: &[u8], starts: RecordStarts<'_>) -> Vec<SupportUvRecord> {
    let mut found = Vec::new();
    if let RecordStarts::Nodes { .. } = starts {
        for (tag, node_end) in starts.tags(stream, 204) {
            if let Some((record, _)) =
                support_uv_record_at(stream, tag).filter(|(_, end)| node_end == Some(*end))
            {
                found.push(record);
            }
        }
    } else {
        scan_support_uv_tags(stream, &mut found);
    }
    append_inline_support_uv(stream, &mut found);
    sole_records(
        found
            .into_iter()
            .map(|record| (u32::from(record.xmt), record)),
    )
    .into_values()
    .collect()
}

fn scan_support_uv_tags(stream: &[u8], found: &mut Vec<SupportUvRecord>) {
    let mut tag = 0usize;
    while tag.checked_add(2).is_some_and(|end| end <= stream.len()) {
        if stream.get(tag..tag + 2) == Some(&[0, 204]) {
            if let Some((record, end)) = support_uv_record_at(stream, tag) {
                found.push(record);
                tag = end;
                continue;
            }
        }
        tag += 1;
    }
}

fn append_inline_support_uv(stream: &[u8], found: &mut Vec<SupportUvRecord>) {
    let mut label_start = 0;
    while label_start < stream.len() {
        let Some(relative) = find_iter(&stream[label_start..], b"values").next() else {
            break;
        };
        let label = label_start + relative;
        let tail = label + b"values".len();
        if stream.get(tail..tail + INLINE_UV_TAIL.len()) == Some(INLINE_UV_TAIL) {
            let pos = tail + INLINE_UV_TAIL.len();
            if let Some((record, end)) = uv_at(stream, pos, SupportUvFraming::DescriptorInline, pos)
            {
                found.push(record);
                label_start = end;
                continue;
            }
        }
        label_start = label + 1;
    }
}

/// Decode the complete support-UV array at `tag`, with its end offset.
pub fn support_uv_record_at(stream: &[u8], tag: usize) -> Option<(SupportUvRecord, usize)> {
    probe_escape(stream, tag, [0, 204], |base, escaped| {
        let framing = if escaped {
            SupportUvFraming::Escaped
        } else {
            SupportUvFraming::Direct
        };
        uv_at(stream, base, framing, tag)
    })
}

fn uv_at(
    stream: &[u8],
    base: usize,
    framing: SupportUvFraming,
    pos: usize,
) -> Option<(SupportUvRecord, usize)> {
    let count = View::over_retained(stream)
        .child(base, stream.len())
        .and_then(|mut view| view.u32_be())?;
    let Ok(count_usize) = usize::try_from(count) else {
        return None;
    };
    let (xmt, xmt_len) = read_xmt(stream, base + 4)?;
    let Ok(xmt) = NonNullXmt::try_from(xmt) else {
        return None;
    };
    let payload = base.checked_add(4).and_then(|at| at.checked_add(xmt_len))?;
    let packing = stream
        .get(payload)
        .and_then(|marker| SupportUvPacking::try_from(*marker).ok())?;
    let value_start = payload.checked_add(1)?;
    let value_end = count_usize
        .checked_mul(8)
        .and_then(|bytes| value_start.checked_add(bytes))?;
    let mut view = View::over_retained(stream).child(value_start, value_end)?;

    let mut scalars = Vec::new();
    for _ in 0..count_usize {
        let value = view.f64_be()?;
        scalars.push(value);
    }
    let Ok(values) = SupportUvValues::new(packing, scalars) else {
        return None;
    };
    Some((
        SupportUvRecord {
            xmt,
            values,
            framing,
            pos,
        },
        value_end,
    ))
}

#[must_use]
pub(crate) fn scanned_record_extents(
    stream: &[u8],
    layout: Option<ChartPointLayout>,
) -> Vec<std::ops::Range<usize>> {
    let mut extents = blend_bounds(stream)
        .iter()
        .filter_map(|bound| blend_bound_at(stream, bound.pos).map(|(_, end)| bound.pos..end))
        .collect::<Vec<_>>();
    extents.extend(support_uv_records(stream).iter().filter_map(|record| {
        Some(match record.framing {
            SupportUvFraming::DescriptorInline => {
                let (_, end) = uv_at(stream, record.pos, record.framing, record.pos)?;
                record
                    .pos
                    .checked_sub(b"values".len() + INLINE_UV_TAIL.len())?..end
            }
            SupportUvFraming::Direct | SupportUvFraming::Escaped => {
                record.pos..support_uv_record_at(stream, record.pos)?.1
            }
        })
    }));
    let Some(layout) = layout else {
        return extents;
    };
    extents.extend(term_use_records(stream, layout).iter().filter_map(|term| {
        Some(match term.framing {
            TermUseFraming::DescriptorInline => {
                let (_, end) = term_at(stream, term.pos, term.framing, term.pos, layout, true)?;
                term.pos
                    .checked_sub(b"term_use".len() + INLINE_TERM_TAIL.len())?..end
            }
            TermUseFraming::Direct | TermUseFraming::Escaped => {
                term.pos..term_use_at(stream, term.pos, layout, true)?.1
            }
        })
    }));
    extents
}

/// `stream_term_use_records` over the stream's already framed node
/// sequence.
#[must_use]
pub fn stream_term_use_records_in(
    stream: &[u8],
    layout: ChartPointLayout,
    primary: Option<&crate::records::PrimaryRecords<'_>>,
) -> Vec<TermUse> {
    let Some(primary) = primary.filter(|primary| primary.stop_offset().is_none()) else {
        return term_use_records(stream, layout);
    };
    let records: Vec<_> = primary
        .records()
        .iter()
        .map(crate::records::primary::PrimaryRecord::range)
        .collect();
    let starts = RecordStarts::Nodes {
        records: &records,
        limit_term_use: limit_term_use(primary),
    };
    term_use_records_from(stream, layout, starts)
}

fn point_m(stream: &[u8], at: usize) -> Option<FiniteVector<3>> {
    let mut view = View::over_retained(stream).child(at, stream.len())?;
    let mm = [
        view.f64_be()? * 1000.0,
        view.f64_be()? * 1000.0,
        view.f64_be()? * 1000.0,
    ];
    FiniteVector::new(mm)
}

#[cfg(test)]
mod tests;
