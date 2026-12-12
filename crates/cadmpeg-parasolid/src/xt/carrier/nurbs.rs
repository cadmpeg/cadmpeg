// SPDX-License-Identifier: Apache-2.0
//! Decode NURBS curves and surfaces from Parasolid neutral-binary records.
//!
//! The shared carrier layer decodes descriptor, payload, knot, and
//! multiplicity records joined by their stream-scoped references. Control
//! points convert from metres to millimetres. Invalid references, dimensions,
//! knots, control points, and weights omit the affected carrier.
//!
//! Descriptor offsets and payload tags come from the host
//! `NurbsLayout`. The surface and curve
//! descriptor type tags and the inline control-value lane stay in this module.

#![deny(clippy::disallowed_methods)]

pub(crate) mod curve_references;
mod nodes;

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::{
    pcurve::PcurveGeometry, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::unknown::part::Cause;

use crate::records::PrimaryRecords;
use crate::xmt::NonNullXmt;
use crate::xt::framing::read_xmt_width as read_xmt;
use crate::xt::lane::{
    array_record_at, curve_payload_at, inline_vertex_payload_at, surface_payload_at, ArrayValues,
    Payload,
};
use crate::xt::layout::NurbsLayout;
use crate::xt::node_kind::NodeKind;
use crate::xt::record::FixedLayout;
use crate::xt::topology::Graph;
use curve_references::CurveDescriptorReferences;

/// A decoded NURBS surface and its source descriptor offset.
#[derive(Debug, Clone)]
pub struct Surface {
    /// Byte offset of the tag-126 descriptor record within the input stream.
    pub pos: usize,
    /// Reconstructed surface geometry.
    pub(crate) geometry: SurfaceGeometry,
}

/// A decoded NURBS curve and its source descriptor offset.
#[derive(Debug, Clone)]
pub struct Curve {
    /// Byte offset of the tag-136 descriptor record within the input stream.
    pub pos: usize,
    /// Reconstructed curve geometry.
    pub geometry: CurveGeometry,
}

/// A decoded parameter-space NURBS curve and its source wrapper offset.
#[derive(Debug, Clone)]
pub struct Pcurve {
    /// Byte offset of the tag-134 wrapper record within the input stream.
    pub pos: usize,
    /// Reconstructed parameter-space geometry.
    pub(crate) geometry: PcurveGeometry,
}

fn decode_surfaces(
    graph: &Graph,
    arrays: &Arrays<'_>,
    payloads: &BTreeMap<u32, Option<Payload<'_>>>,
    descriptors: &BTreeMap<u32, Option<SurfaceDescriptor>>,
    refusals: &mut Vec<CarrierRefusal>,
) -> Vec<Surface> {
    use crate::geometry::nurbs::{b_surface, Knots, SurfaceFields};
    let mut records = Vec::new();
    for node in graph.of_kind(NodeKind::BSurface) {
        let candidate = (|| {
            let refs = node.compact_tail_references::<2>()?;
            let descriptor = descriptors.get(&refs[0])?.as_ref()?;
            descriptor
                .payload
                .is_none_or(|payload| payload == refs[1])
                .then_some(())?;
            let payload_ref = if refs[1] > 1 {
                refs[1]
            } else {
                descriptor.vertices?
            };
            let payload = payloads.get(&payload_ref)?.as_ref()?;
            let poles = descriptor.u_count.checked_mul(descriptor.v_count)?;
            let (vertex_dim, rational) = match descriptor.vertex_layout {
                Some((dimension, rational)) => (usize::from(dimension), rational),
                None => stride_layout(payload.value_count(), poles, 3)?,
            };
            let u_mult = arrays
                .u16s
                .get(&descriptor.u_mult)?
                .as_ref()?
                .u16_values()?;
            let v_mult = arrays
                .u16s
                .get(&descriptor.v_mult)?
                .as_ref()?
                .u16_values()?;
            let u_knots = arrays
                .f64s
                .get(&descriptor.u_knots)?
                .as_ref()?
                .f64_values()?;
            let v_knots = arrays
                .f64s
                .get(&descriptor.v_knots)?
                .as_ref()?
                .f64_values()?;
            let vertices = payload.values()?;
            let fields = SurfaceFields {
                degrees: [
                    u32::from(descriptor.u_degree),
                    u32::from(descriptor.v_degree),
                ],
                vertex_counts: [descriptor.u_count, descriptor.v_count],
                vertex_dim,
                rational,
                periodic: [descriptor.u_periodic, descriptor.v_periodic],
                vertices: &vertices,
                knots: [
                    Knots {
                        count: descriptor.u_distinct,
                        multiplicities: &u_mult,
                        values: &u_knots,
                    },
                    Knots {
                        count: descriptor.v_distinct,
                        multiplicities: &v_mult,
                        values: &v_knots,
                    },
                ],
            };
            let normal_reversed = node.common_header()?.0 == cadmpeg_ir::topology::Sense::Reversed;
            let surface = match b_surface(&fields, normal_reversed) {
                Ok(surface) => surface,
                Err(refusal) => {
                    refusals.push(CarrierRefusal {
                        pos: node.pos(),
                        family: "B_SURFACE",
                        source: LaneSource::Records,
                        degree_reaches_poles: usize::from(descriptor.u_degree)
                            >= descriptor.u_count
                            || usize::from(descriptor.v_degree) >= descriptor.v_count,
                        refusal,
                    });
                    return None;
                }
            };
            Some(Surface {
                pos: node.pos(),
                geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
            })
        })();
        if let Some(record) = candidate {
            records.push(record);
        }
    }
    records
}

/// The vertex dimension and rational flag of control values with `poles`
/// control points when the descriptor states neither: `base` values per
/// point are polynomial, `base + 1` are homogeneous.
fn stride_layout(value_count: usize, poles: usize, base: usize) -> Option<(usize, bool)> {
    let stride = value_count.checked_div(poles)?;
    (stride.checked_mul(poles)? == value_count).then_some(())?;
    if stride == base {
        Some((base, false))
    } else if stride == base + 1 {
        Some((base + 1, true))
    } else {
        None
    }
}

/// The shared B-curve geometry of `descriptor` over the lanes it names. A
/// compact descriptor states the space dimension without a rational flag;
/// the control values then add one weight per point when rational.
fn b_curve_geometry(
    arrays: &Arrays<'_>,
    controls: &BTreeMap<u32, Option<Payload<'_>>>,
    descriptor: &CurveDescriptor,
    control_ref: u32,
    planar: bool,
) -> Option<Result<crate::geometry::nurbs::BCurve, crate::geometry::nurbs::Refusal>> {
    use crate::geometry::nurbs::{b_curve, CurveFields, Knots};
    let control = controls.get(&control_ref)?.as_ref()?;
    let (vertex_dim, rational) = match descriptor.basis.rational {
        Some(rational) => (usize::from(descriptor.basis.dimension), rational),
        None => {
            let space = if planar { 2 } else { 3 };
            let layout = stride_layout(control.value_count(), descriptor.basis.poles, space)?;
            (usize::from(descriptor.basis.dimension) == space || layout.0 == 4).then_some(layout)?
        }
    };
    let multiplicities = arrays
        .u16s
        .get(&descriptor.references.multiplicities())?
        .as_ref()?
        .u16_values()?;
    let values = arrays
        .f64s
        .get(&descriptor.references.knots())?
        .as_ref()?
        .f64_values()?;
    let vertices = control.values()?;
    Some(b_curve(&CurveFields {
        degree: u32::from(descriptor.basis.degree),
        vertex_count: descriptor.basis.poles,
        vertex_dim,
        rational,
        periodic: descriptor.basis.periodic,
        vertices: &vertices,
        knots: Knots {
            count: descriptor.basis.distinct,
            multiplicities: &multiplicities,
            values: &values,
        },
    }))
}

fn decode_pcurves(
    graph: &Graph,
    arrays: &Arrays<'_>,
    controls: &BTreeMap<u32, Option<Payload<'_>>>,
    descriptors: &BTreeMap<u32, Option<CurveDescriptor>>,
    refusals: &mut Vec<CarrierRefusal>,
) -> Vec<Pcurve> {
    use crate::geometry::nurbs::BCurve;
    let mut records = Vec::new();
    for node in graph.of_kind(NodeKind::BCurve) {
        let candidate = (|| {
            let refs = node.compact_tail_references::<2>()?;
            let descriptor = descriptors.get(&refs[0])?.as_ref()?;
            matches!(
                (descriptor.basis.dimension, descriptor.basis.rational),
                (2, _) | (3, Some(true))
            )
            .then_some(())?;
            let control_ref = if refs[1] > 1 {
                refs[1]
            } else {
                descriptor.vertices?
            };
            match b_curve_geometry(arrays, controls, descriptor, control_ref, true)? {
                Ok(BCurve::Planar(nurbs)) => Some(Pcurve {
                    pos: node.pos(),
                    geometry: PcurveGeometry::Nurbs { nurbs },
                }),
                Ok(BCurve::Spatial(_)) => None,
                Err(refusal) => {
                    refusals.push(CarrierRefusal {
                        pos: node.pos(),
                        family: "B_CURVE pcurve",
                        source: LaneSource::Records,
                        degree_reaches_poles: usize::from(descriptor.basis.degree)
                            >= descriptor.basis.poles,
                        refusal,
                    });
                    None
                }
            }
        })();
        if let Some(record) = candidate {
            records.push(record);
        }
    }
    records
}

fn decode_curves(
    graph: &Graph,
    arrays: &Arrays<'_>,
    controls: &BTreeMap<u32, Option<Payload<'_>>>,
    descriptors: &BTreeMap<u32, Option<CurveDescriptor>>,
    refusals: &mut Vec<CarrierRefusal>,
) -> Vec<Curve> {
    use crate::geometry::nurbs::BCurve;
    let mut records = Vec::new();
    for node in graph.of_kind(NodeKind::BCurve) {
        let candidate = (|| {
            let refs = node.compact_tail_references::<2>()?;
            let descriptor = descriptors.get(&refs[0])?.as_ref()?;
            matches!(
                (descriptor.basis.dimension, descriptor.basis.rational),
                (3, None | Some(false)) | (4, _)
            )
            .then_some(())?;
            let control_ref = if refs[1] > 1 {
                refs[1]
            } else {
                descriptor.vertices?
            };
            match b_curve_geometry(arrays, controls, descriptor, control_ref, false)? {
                Ok(BCurve::Spatial(curve)) => Some(Curve {
                    pos: node.pos(),
                    geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
                }),
                Ok(BCurve::Planar(_)) => None,
                Err(refusal) => {
                    refusals.push(CarrierRefusal {
                        pos: node.pos(),
                        family: "B_CURVE",
                        source: LaneSource::Records,
                        degree_reaches_poles: usize::from(descriptor.basis.degree)
                            >= descriptor.basis.poles,
                        refusal,
                    });
                    None
                }
            }
        })();
        if let Some(record) = candidate {
            records.push(record);
        }
    }
    records
}

/// All NURBS geometry families decoded from one graph and one byte view.
///
/// The descriptor, payload, and array lanes are shared across the three
/// family decoders. Callers that already own the parsed topology graph use
/// this entry point to avoid rescanning the same byte view for each family.
#[derive(Debug, Default)]
pub struct Parsed {
    /// Decoded model-space NURBS surfaces, in source order.
    pub surfaces: Vec<Surface>,
    /// Decoded model-space NURBS curves, in source order.
    pub curves: Vec<Curve>,
    /// Decoded parameter-space NURBS curves, in source order.
    pub pcurves: Vec<Pcurve>,
    /// Records of the right family that state no carrier.
    pub refusals: Vec<CarrierRefusal>,
    /// Carriers whose control values do not resolve by reference.
    pub(crate) unresolved_controls: Vec<UnresolvedControls>,
}

/// A `B_SURFACE` or `B_CURVE` whose control values do not resolve by reference.
#[derive(Debug, Clone)]
pub(crate) struct UnresolvedControls {
    /// Byte offset of the carrier record within the stream.
    pub(crate) pos: usize,
    /// Carrier family the record states.
    pub(crate) family: &'static str,
}

/// A carrier record of the right family that states no carrier.
#[derive(Debug, Clone)]
pub struct CarrierRefusal {
    /// Byte offset of the descriptor record within the stream.
    pub(crate) pos: usize,
    /// Carrier family the record states.
    pub(crate) family: &'static str,
    /// Where the decoder read the carrier's lanes.
    pub(crate) source: LaneSource,
    /// Whether a degree of the descriptor is not less than its pole count.
    pub(crate) degree_reaches_poles: bool,
    /// The carrier's refusal.
    pub(crate) refusal: crate::geometry::nurbs::Refusal,
}

impl UnresolvedControls {
    /// Why the decoder gives up this record of the stream at `ordinal`.
    #[must_use]
    pub(crate) fn give_up(&self, ordinal: usize) -> (Cause, String) {
        (
            Cause::Undecoded,
            format!(
                "parasolid#{ordinal} {} at byte {} names no control values that resolve to it",
                self.family, self.pos
            ),
        )
    }
}

/// Where a decoder read the lanes of a NURBS carrier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaneSource {
    /// The records of a terminated node sequence.
    Records,
    /// A scan for lane records in the stream bytes.
    Scan,
}

impl CarrierRefusal {
    /// Why the decoder gives up this record of the stream at `ordinal`.
    /// Lanes of the terminated node sequence that break a stated rule are
    /// unreadable. Lanes that a scan finds, and lanes the IR carrier refuses
    /// for a reason that no stated rule gives, are undecoded.
    #[must_use]
    pub fn give_up(&self, ordinal: usize) -> (Cause, String) {
        use crate::geometry::nurbs::Refusal;
        let record = format!("parasolid#{ordinal} {} at byte {}", self.family, self.pos);
        let why = match &self.refusal {
            Refusal::NonpositiveWeight => "stores a control-point weight that is zero or negative",
            Refusal::Fields => {
                "stores a dimension, count, or multiplicity that contradicts its fields or arrays"
            }
            Refusal::Lanes(_) if self.degree_reaches_poles => {
                "states a degree that is not less than its pole count"
            }
            Refusal::Lanes(error) => {
                return (
                    Cause::Undecoded,
                    format!("{record} states no carrier: {error}"),
                )
            }
        };
        match self.source {
            LaneSource::Records => (
                Cause::Unreadable,
                format!("{record} {why}; the carrier is not emitted."),
            ),
            LaneSource::Scan => (
                Cause::Undecoded,
                format!("{record} read by the lane scan {why}; the carrier is not emitted."),
            ),
        }
    }
}

/// Decode every NURBS surface, curve, and parameter-space curve in one stream.
///
/// `layout` states the host descriptor offsets and payload tags. `graph` states
/// the carrier nodes that name the descriptor and control-value records.
/// Returned geometry uses millimetre control points. Malformed references,
/// knots, dimensions, control points, and weights are skipped and returned as
/// [`Parsed::refusals`] or `Parsed::unresolved_controls`.
pub fn parse_with_graph(layout: &dyn FixedLayout, stream: &[u8], graph: &Graph) -> Parsed {
    let primary = PrimaryRecords::read(stream).ok().flatten();
    parse_records(layout, stream, graph, primary.as_ref())
}

/// Prefer the stream's framed lanes when they carry the descriptor fields.
pub(crate) fn parse_records(
    layout: &dyn FixedLayout,
    stream: &[u8],
    graph: &Graph,
    primary: Option<&PrimaryRecords<'_>>,
) -> Parsed {
    let nurbs = layout.nurbs();
    let primary =
        primary.filter(|primary| primary.is_terminated() && nodes::has_lane_fields(primary));
    let source = if primary.is_some() {
        LaneSource::Records
    } else {
        LaneSource::Scan
    };
    let lanes = primary.map_or_else(
        || scanned_lanes(&nurbs, stream, graph),
        |primary| nodes::lanes(stream, primary),
    );
    let mut refusals = Vec::new();
    let mut parsed = Parsed {
        surfaces: decode_surfaces(
            graph,
            &lanes.arrays,
            &lanes.surface_payloads,
            &lanes.surface_descriptors,
            &mut refusals,
        ),
        curves: decode_curves(
            graph,
            &lanes.arrays,
            &lanes.curve_payloads,
            &lanes.curve_descriptors,
            &mut refusals,
        ),
        pcurves: decode_pcurves(
            graph,
            &lanes.arrays,
            &lanes.curve_payloads,
            &lanes.curve_descriptors,
            &mut refusals,
        ),
        refusals,
        unresolved_controls: unresolved_controls(graph, &lanes),
    };
    for refusal in &mut parsed.refusals {
        refusal.source = source;
    }
    parsed
}

fn unresolved_controls(graph: &Graph, lanes: &Lanes<'_>) -> Vec<UnresolvedControls> {
    let surfaces = graph.of_kind(NodeKind::BSurface).filter_map(|node| {
        let [nurbs, data] = node.compact_tail_references::<2>()?;
        let vertices = lanes.surface_descriptors.get(&nurbs)?.as_ref()?.vertices;
        let key = if data > 1 {
            data
        } else {
            vertices.unwrap_or(data)
        };
        matches!(lanes.surface_payloads.get(&key), Some(None)).then(|| UnresolvedControls {
            pos: node.pos(),
            family: "B_SURFACE",
        })
    });
    let curves = graph.of_kind(NodeKind::BCurve).filter_map(|node| {
        let [nurbs, data] = node.compact_tail_references::<2>()?;
        let vertices = lanes.curve_descriptors.get(&nurbs)?.as_ref()?.vertices;
        let key = if data > 1 {
            data
        } else {
            vertices.unwrap_or(data)
        };
        matches!(lanes.curve_payloads.get(&key), Some(None)).then(|| UnresolvedControls {
            pos: node.pos(),
            family: "B_CURVE",
        })
    });
    surfaces.chain(curves).collect()
}

/// The record lanes the NURBS decoders join.
struct Lanes<'a> {
    arrays: Arrays<'a>,
    surface_payloads: RecordIndex<Payload<'a>>,
    curve_payloads: RecordIndex<Payload<'a>>,
    surface_descriptors: RecordIndex<SurfaceDescriptor>,
    curve_descriptors: RecordIndex<CurveDescriptor>,
}

fn scanned_lanes<'a>(nurbs: &NurbsLayout, bytes: &'a [u8], graph: &Graph) -> Lanes<'a> {
    let (surface_descriptors, inline_surface_payloads) = surface_descriptors(nurbs, bytes);
    let curve_descriptors = curve_descriptors(nurbs, bytes);
    let mut surface_payloads = surface_payloads(bytes);
    merge_payloads(&mut surface_payloads, inline_surface_payloads);
    Lanes {
        arrays: arrays(bytes),
        surface_payloads: referenced_payloads(
            graph,
            NodeKind::BSurface,
            &surface_payloads,
            |nurbs| surface_descriptors.get(&nurbs)?.as_ref()?.vertices,
        ),
        curve_payloads: referenced_payloads(
            graph,
            NodeKind::BCurve,
            &curve_payloads(bytes),
            |nurbs| curve_descriptors.get(&nurbs)?.as_ref()?.vertices,
        ),
        surface_descriptors,
        curve_descriptors,
    }
}

/// Add inline control-value nodes to a scanned payload index. A key that
/// names differing control values is ambiguous.
fn merge_payloads<'a>(base: &mut RecordIndex<Payload<'a>>, extra: RecordIndex<Payload<'a>>) {
    for (key, payload) in extra {
        match base.entry(key) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(payload);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                let same = match (entry.get(), &payload) {
                    (Some(current), Some(incoming)) => current.raw == incoming.raw,
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    entry.insert(None);
                }
            }
        }
    }
}

/// Keep a scanned payload for each carrier whose descriptor names the
/// payload's control-value node.
fn referenced_payloads<'a>(
    graph: &Graph,
    kind: NodeKind,
    scanned: &RecordIndex<Payload<'a>>,
    vertices: impl Fn(u32) -> Option<u32>,
) -> RecordIndex<Payload<'a>> {
    carrier_payloads(graph.of_kind(kind).filter_map(|node| {
        let [nurbs, data] = node.compact_tail_references::<2>()?;
        let Some(vertices) = vertices(nurbs) else {
            return Some((data, None));
        };
        NonNullXmt::try_from(vertices).ok()?;
        let key = if data > 1 { data } else { vertices };
        let named = |payload: &Payload<'a>| payload.vertices == vertices;
        let payload = scanned
            .get(&data)
            .and_then(|payload| payload.as_ref().filter(|payload| named(payload)))
            .or_else(|| {
                scanned
                    .get(&vertices)
                    .and_then(|payload| payload.as_ref().filter(|payload| named(payload)))
            })
            .copied();
        Some((key, payload))
    }))
}

/// Index control values by carrier `data` identity. An identity is ambiguous
/// when one of its carriers resolves no payload or a different payload.
fn carrier_payloads<'a>(
    carriers: impl IntoIterator<Item = (u32, Option<Payload<'a>>)>,
) -> RecordIndex<Payload<'a>> {
    let mut index = RecordIndex::new();
    for (data, payload) in carriers {
        index
            .entry(data)
            .and_modify(|entry: &mut Option<Payload<'a>>| {
                if entry
                    .zip(payload)
                    .is_none_or(|(current, payload)| current.raw != payload.raw)
                {
                    *entry = None;
                }
            })
            .or_insert(payload);
    }
    index
}

type RecordIndex<T> = BTreeMap<u32, Option<T>>;

/// Insert a record when its reference is new; report whether it was inserted.
fn insert_if_vacant<T>(records: &mut RecordIndex<T>, reference: u32, value: Option<T>) -> bool {
    match records.entry(reference) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(value);
            true
        }
        std::collections::btree_map::Entry::Occupied(_) => false,
    }
}

struct Arrays<'bytes> {
    u16s: RecordIndex<ArrayValues<'bytes>>,
    f64s: RecordIndex<ArrayValues<'bytes>>,
}

fn arrays(bytes: &[u8]) -> Arrays<'_> {
    let mut u16s = RecordIndex::new();
    let mut f64s = RecordIndex::new();
    for pos in bytes
        .len()
        .checked_sub(7)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        if let Some(record) = array_record_at(bytes, pos) {
            let index = match record.values {
                ArrayValues::U16(_) => &mut u16s,
                ArrayValues::F64(_) => &mut f64s,
            };
            if !insert_if_vacant(index, record.reference, Some(record.values)) {
                if let Some(value) = index.get_mut(&record.reference) {
                    *value = None;
                }
            }
        }
    }
    Arrays { u16s, f64s }
}

/// The extent of each NURBS array, control-value payload, and descriptor
/// record that starts at or after `from` in `bytes`. `layout` states the host
/// descriptor offsets.
#[must_use]
pub(crate) fn record_extents(
    layout: &dyn FixedLayout,
    bytes: &[u8],
    from: usize,
) -> Vec<std::ops::Range<usize>> {
    let nurbs = &layout.nurbs();
    (from..bytes.len())
        .filter_map(|pos| {
            array_record_at(bytes, pos)
                .map(|record| record.extent)
                .or_else(|| surface_payload_at(bytes, pos).map(|(_, _, lanes)| pos..lanes.end))
                .or_else(|| curve_payload_at(bytes, pos).map(|(_, _, lanes)| pos..lanes.end))
                .or_else(|| surface_descriptor_at(nurbs, bytes, pos).map(|(_, _, _, end)| pos..end))
                .or_else(|| {
                    curve_descriptor_at(nurbs, bytes, pos, true).map(|(_, _, end)| pos..end)
                })
        })
        .collect()
}

fn surface_payloads(bytes: &[u8]) -> RecordIndex<Payload<'_>> {
    let records = bytes
        .len()
        .checked_sub(96)
        .into_iter()
        .flat_map(|last| 0..last)
        .map(|pos| surface_payload_at(bytes, pos).map(|(xmt, payload, _)| (xmt, payload)));
    unique_records(records)
}

fn curve_payloads(bytes: &[u8]) -> RecordIndex<Payload<'_>> {
    let records = bytes
        .len()
        .checked_sub(14)
        .into_iter()
        .flat_map(|last| 0..last)
        .map(|pos| curve_payload_at(bytes, pos).map(|(xmt, payload, _)| (xmt, payload)));
    unique_records(records)
}

#[derive(Clone, PartialEq, Eq)]
struct SurfaceDescriptor {
    u_degree: u16,
    v_degree: u16,
    u_count: usize,
    v_count: usize,
    u_periodic: bool,
    v_periodic: bool,
    u_knot_type: u8,
    v_knot_type: u8,
    u_distinct: usize,
    v_distinct: usize,
    u_mult: u32,
    v_mult: u32,
    u_knots: u32,
    v_knots: u32,
    /// The identity of the type-45 control-value node; absent in the short
    /// layout, whose `bspline_vertices` encoding is unestablished.
    vertices: Option<u32>,
    payload: Option<u32>,
    vertex_layout: Option<(u16, bool)>,
}

fn surface_descriptors<'a>(
    nurbs: &NurbsLayout,
    bytes: &'a [u8],
) -> (RecordIndex<SurfaceDescriptor>, RecordIndex<Payload<'a>>) {
    let mut index: RecordIndex<SurfaceDescriptor> = RecordIndex::new();
    let mut inline_payloads: RecordIndex<Payload<'_>> = RecordIndex::new();
    for pos in bytes
        .len()
        .checked_sub(47)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        let Some((xmt, descriptor, inline, _)) = surface_descriptor_at(nurbs, bytes, pos) else {
            continue;
        };
        if let Some(payload) = inline {
            match inline_payloads.entry(payload.vertices) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(Some(payload));
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    if entry
                        .get()
                        .as_ref()
                        .is_none_or(|current| current.raw != payload.raw)
                    {
                        entry.insert(None);
                    }
                }
            }
        }

        if let Some(state) = index.get_mut(&xmt) {
            let Some(current) = state.take() else {
                continue;
            };

            *state = if current == descriptor {
                None
            } else {
                let mut left = current.clone();
                let mut right = descriptor.clone();
                left.payload = None;
                right.payload = None;
                if left == right {
                    match (current.payload, descriptor.payload) {
                        (Some(left), Some(right)) if left != right => None,
                        (Some(payload), _) | (_, Some(payload)) => Some(SurfaceDescriptor {
                            payload: Some(payload),
                            ..current
                        }),
                        (None, None) => Some(current),
                    }
                } else {
                    None
                }
            };
        } else {
            insert_if_vacant(&mut index, xmt, Some(descriptor));
        }
    }
    (index, inline_payloads)
}

fn surface_descriptor_at<'a>(
    nurbs: &NurbsLayout,
    bytes: &'a [u8],
    pos: usize,
) -> Option<(u32, SurfaceDescriptor, Option<Payload<'a>>, usize)> {
    (bytes.get(pos..pos + 2) == Some(&[0, 126])).then_some(())?;
    let escape = usize::from(bytes.get(pos + 2) == Some(&0xff));
    let (xmt, xmt_len) = read_xmt(bytes, pos + 2 + escape)?;
    NonNullXmt::try_from(xmt).ok()?;
    let shift = escape + xmt_len - 2;
    let u_periodic = logical_at(bytes, pos + nurbs.surface_u_periodic + shift)?;
    let v_periodic = logical_at(bytes, pos + nurbs.surface_v_periodic + shift)?;
    let u_degree = View::u16_be_at(bytes, pos + nurbs.surface_u_degree + shift)?;
    let v_degree = View::u16_be_at(bytes, pos + nurbs.surface_v_degree + shift)?;
    let u_count = usize::try_from(View::u32_be_at(
        bytes,
        pos + nurbs.surface_u_pole_count + shift,
    )?)
    .ok()?;
    let v_count = usize::try_from(View::u32_be_at(
        bytes,
        pos + nurbs.surface_v_pole_count + shift,
    )?)
    .ok()?;
    let u_knot_type = *bytes.get(pos + nurbs.surface_u_knot_type + shift)?;
    let v_knot_type = *bytes.get(pos + nurbs.surface_v_knot_type + shift)?;
    let u_distinct = usize::try_from(View::u32_be_at(
        bytes,
        pos + nurbs.surface_u_distinct_knot_count + shift,
    )?)
    .ok()?;
    let v_distinct = usize::try_from(View::u32_be_at(
        bytes,
        pos + nurbs.surface_v_distinct_knot_count + shift,
    )?)
    .ok()?;
    ((u_count > 0)
        && (v_count > 0)
        && valid_knot_type(u_knot_type)
        && valid_knot_type(v_knot_type)
        && (u_distinct > 0)
        && (v_distinct > 0))
        .then_some(())?;
    let mut vertex_layout = None;
    let mut inline_payload = None;
    let short = View::u16_be_at(bytes, pos + nurbs.surface_short_probe + shift)
        == Some(nurbs.surface_payload_tag);
    let (vertices, u_mult, v_mult, u_knots, v_knots, payload, end) = if short {
        let payload_at = pos + nurbs.surface_short_payload + shift;
        let (payload, payload_len) = read_enveloped_xmt(bytes, payload_at)?;
        (payload > 1).then_some(())?;
        (
            None,
            u32::from(View::u16_be_at(
                bytes,
                pos + nurbs.surface_u_multiplicity + shift,
            )?),
            u32::from(View::u16_be_at(
                bytes,
                pos + nurbs.surface_v_multiplicity + shift,
            )?),
            u32::from(View::u16_be_at(bytes, pos + nurbs.surface_u_knots + shift)?),
            u32::from(View::u16_be_at(bytes, pos + nurbs.surface_v_knots + shift)?),
            Some(payload),
            payload_at + payload_len,
        )
    } else {
        let mut at = pos + nurbs.surface_references + shift;
        let mut refs = [0u32; 5];
        for reference in &mut refs {
            let (value, len) = read_xmt(bytes, at)?;
            *reference = value;
            at += len;
        }
        if at == pos + nurbs.surface_reference_end + shift
            && View::u16_be_at(bytes, at) == Some(nurbs.surface_payload_tag)
        {
            let payload_at = at + 2;
            let (payload, payload_len) = read_enveloped_xmt(bytes, payload_at)?;
            (payload > 1).then_some(())?;
            (
                Some(refs[0]),
                refs[1],
                refs[2],
                refs[3],
                refs[4],
                Some(payload),
                payload_at + payload_len,
            )
        } else if bytes.get(at..at + 2) == Some(&[0, 45]) {
            let (vertices, payload, lane) = inline_vertex_payload_at(bytes, at)?;
            (vertices == refs[0]).then_some(())?;
            let dimension = View::u16_be_at(bytes, pos + nurbs.surface_dimension + shift)?;
            let rational = logical_at(bytes, pos + nurbs.surface_rational + shift)?;
            let stride = usize::from(dimension) + usize::from(rational);
            let expected = u_count.checked_mul(v_count)?.checked_mul(stride)?;
            (payload.value_count() == expected).then_some(())?;
            vertex_layout = Some((dimension, rational));
            inline_payload = Some(payload);
            (
                Some(refs[0]),
                refs[1],
                refs[2],
                refs[3],
                refs[4],
                None,
                lane.end,
            )
        } else {
            at = pos + nurbs.surface_references + shift;
            for reference in &mut refs {
                let (value, len) = read_xmt(bytes, at)?;
                (value > 1).then_some(())?;
                *reference = value;
                at += len;
                (bytes.get(at) == Some(&0)).then_some(())?;
                at += 1;
            }
            vertex_layout = Some((
                View::u16_be_at(bytes, pos + nurbs.surface_dimension + shift)?,
                logical_at(bytes, pos + nurbs.surface_rational + shift)?,
            ));
            (Some(refs[0]), refs[1], refs[2], refs[3], refs[4], None, at)
        }
    };
    Some((
        xmt,
        SurfaceDescriptor {
            u_degree,
            v_degree,
            u_count,
            v_count,
            u_periodic,
            v_periodic,
            u_knot_type,
            v_knot_type,
            u_distinct,
            v_distinct,
            u_mult,
            v_mult,
            u_knots,
            v_knots,
            vertices,
            payload,
            vertex_layout,
        },
        inline_payload,
        end,
    ))
}

#[derive(Clone, PartialEq, Eq)]
struct CurveDescriptor {
    basis: CurveBasis,
    /// The identity of the type-45 control-value node; absent in the compact
    /// layout, whose `bspline_vertices` encoding is unestablished.
    vertices: Option<u32>,
    references: CurveDescriptorReferences,
}

#[derive(Clone, PartialEq, Eq)]
struct CurveBasis {
    degree: u16,
    poles: usize,
    dimension: u16,
    rational: Option<bool>,
    distinct: usize,
    knot_type: u8,
    periodic: bool,
}

fn curve_descriptors(nurbs: &NurbsLayout, bytes: &[u8]) -> RecordIndex<CurveDescriptor> {
    let mut index: RecordIndex<CurveDescriptor> = RecordIndex::new();
    for pos in bytes
        .len()
        .checked_sub(26)
        .into_iter()
        .flat_map(|last| 0..last)
    {
        let Some((xmt, descriptor, _)) = curve_descriptor_at(nurbs, bytes, pos, true) else {
            continue;
        };

        if let Some(state) = index.get_mut(&xmt) {
            let Some(current) = state.take() else {
                continue;
            };

            *state = if current == descriptor {
                None
            } else if current.basis == descriptor.basis
                && current.vertices == descriptor.vertices
                && current.references.multiplicities() == descriptor.references.multiplicities()
                && current.references.knots() == descriptor.references.knots()
            {
                Some(current)
            } else {
                None
            };
        } else {
            insert_if_vacant(&mut index, xmt, Some(descriptor));
        }
    }
    index
}

fn curve_descriptor_at(
    nurbs: &NurbsLayout,
    bytes: &[u8],
    pos: usize,
    allow_compact_fallback: bool,
) -> Option<(u32, CurveDescriptor, usize)> {
    (bytes.get(pos..pos + 2) == Some(&[0, 136])).then_some(())?;
    let escape = usize::from(bytes.get(pos + 2) == Some(&0xff));
    let (xmt, xmt_len) = read_xmt(bytes, pos + 2 + escape)?;
    NonNullXmt::try_from(xmt).ok()?;
    let shift = escape + xmt_len - 2;
    let degree = View::u16_be_at(bytes, pos + nurbs.curve_degree + shift)?;
    let poles = usize::try_from(View::u32_be_at(
        bytes,
        pos + nurbs.curve_pole_count + shift,
    )?)
    .ok()?;
    let dimension = View::u16_be_at(bytes, pos + nurbs.curve_dimension + shift)?;
    let distinct = usize::try_from(View::u32_be_at(
        bytes,
        pos + nurbs.curve_distinct_knot_count + shift,
    )?)
    .ok()?;
    let knot_type = *bytes.get(pos + nurbs.curve_knot_type + shift)?;
    let periodic = logical_at(bytes, pos + nurbs.curve_periodic + shift)?;
    ((poles > 0) && matches!(dimension, 2..=4) && (distinct > 0) && valid_knot_type(knot_type))
        .then_some(())?;
    let flags = bytes.get(pos + nurbs.curve_periodic + shift..pos + nurbs.curve_len + shift)?;
    // The primary array declares three logical flags and one byte. The form
    // byte does not restrict the following complete status-reference array.
    if matches!(flags, [0 | 1, 0 | 1, 0 | 1, _]) {
        let status_references = (|| {
            let mut at = pos + nurbs.curve_len + shift;
            let mut read_reference = || {
                let (value, consumed) = read_xmt(bytes, at)?;
                let reference = NonNullXmt::try_from(value).ok()?;
                at = at.checked_add(consumed)?;
                (bytes.get(at) == Some(&0)).then_some(())?;
                at = at.checked_add(1)?;
                Some(reference)
            };
            let references = [read_reference()?, read_reference()?, read_reference()?];
            Some((references, at))
        })();
        if let Some((references, at)) = status_references {
            return Some((
                xmt,
                CurveDescriptor {
                    basis: CurveBasis {
                        degree,
                        poles,
                        dimension,
                        rational: Some(flags[2] != 0),
                        distinct,
                        knot_type,
                        periodic,
                    },
                    vertices: Some(references[0].into()),
                    references: CurveDescriptorReferences::Status(references),
                },
                at,
            ));
        }
        if matches!(flags, [0, 0, 0, 1] | [0, 0, 1, 4]) {
            allow_compact_fallback.then_some(())?;
        }
    }
    let (mult, mult_len) = read_xmt(bytes, pos + nurbs.curve_compact_lane + shift)?;
    let (knots, knots_len) = read_xmt(bytes, pos + nurbs.curve_compact_lane + shift + mult_len)?;
    Some((
        xmt,
        CurveDescriptor {
            basis: CurveBasis {
                degree,
                poles,
                dimension,
                rational: Some(flags[2] != 0),
                distinct,
                knot_type,
                periodic,
            },
            vertices: None,
            references: CurveDescriptorReferences::Compact([mult, knots]),
        },
        pos + nurbs.curve_compact_lane + shift + mult_len + knots_len,
    ))
}

fn unique_records<T>(records: impl IntoIterator<Item = Option<(u32, T)>>) -> RecordIndex<T> {
    let mut index = RecordIndex::new();
    for (xmt, record) in records.into_iter().flatten() {
        if !insert_if_vacant(&mut index, xmt, Some(record)) {
            if let Some(value) = index.get_mut(&xmt) {
                *value = None;
            }
        }
    }
    index
}

fn read_enveloped_xmt(bytes: &[u8], at: usize) -> Option<(u32, usize)> {
    let escape = usize::from(bytes.get(at) == Some(&0xff));
    let (value, len) = read_xmt(bytes, at + escape)?;
    Some((value, escape + len))
}

fn logical_at(bytes: &[u8], at: usize) -> Option<bool> {
    match bytes.get(at)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

fn valid_knot_type(value: u8) -> bool {
    (1..=6).contains(&value)
}

#[cfg(test)]
mod tests;
