// SPDX-License-Identifier: Apache-2.0

use super::knot_lane::A8KnotLane;
use crate::math::distance;
use crate::wire::bytes::{compact_int, f64_le, f64_point, read_f64_array, u32_le_24};
#[cfg(test)]
use crate::wire::records::{consolidated_records, ConsolidatedPcurve};
use crate::wire::records::{
    ConsolidatedFamily, ConsolidatedFrame, ConsolidatedRecord, SourceExtent,
};
use cadmpeg_core::decode::{index_from_u32, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::blends::{RollingBallJetDerivative, RollingBallJetSite};
use cadmpeg_ir::geometry::nurbs::NurbsError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector, FiniteVector3, UnitVector3};

const EPS_GUIDE_DIRECTION_UNIT: f64 = 1.0e-9;
const EPS_ROLLING_BALL_RADIUS: f64 = 1.0e-9;
const EPS_ROLLING_BALL_ANGLE: f64 = 1.0e-9;
pub(in crate::families) const EPS_OWNED_ROLLING_BALL_RADIUS: f64 = 1.0e-5;
const EPS_OWNED_ROLLING_BALL_ANGLE: f64 = 1.0e-5;
const COLLAPSED_RAIL_TOLERANCE_MM: f64 = 0.00005;
const CONSTRUCTION_RAIL_PROJECTION_MM: f64 = 0.000_002;
/// Largest chord between the rails of a common-form station that states angle zero.
const COLLAPSED_STATION_CHORD_MM: f64 = 0.01;

/// The parts a refused carrier record is given up as (`catia.md`, Partial
/// decode).
const A5_NURBS_CURVE_PART: &str = "a5-nurbs-curve";
const A5_NURBS_SURFACE_PART: &str = "a5-nurbs-surface";
const A8_NURBS_SURFACE_PART: &str = "a8-nurbs-surface";

/// A decoded common-form or consolidated freeform NURBS surface.
#[derive(Debug, Clone)]
pub(crate) struct FreeformSurface {
    /// Source offset of the framed record.
    pub(in crate::families) pos: usize,
    /// Inline persistent object id for an A8 carrier. `None` for an A5
    /// carrier identified only by [`Self::pos`].
    pub(in crate::families) identity: Option<u32>,
    /// The decoded NURBS carrier.
    pub(in crate::families) geometry: NurbsSurface,
}

impl FreeformSurface {
    /// Return the inline persistent object id when this is an A8 carrier.
    #[must_use]
    pub(in crate::families) fn object_id(&self) -> Option<u32> {
        self.identity
    }
}

#[derive(Clone, Copy)]
struct A8Frame {
    pos: usize,
    payload: usize,
    end: usize,
    object_id: u32,
}

#[derive(Clone, Copy)]
struct ObjectStreamFrame {
    payload: usize,
    end: usize,
    family: u8,
    class: u8,
    object_id: u32,
}

fn a8_frames(data: &[u8], class: u8) -> impl Iterator<Item = A8Frame> + '_ {
    let mut pos = 0usize;
    std::iter::from_fn(move || loop {
        pos += memchr::memchr(0xa8, data.get(pos..)?)?;
        if pos.checked_add(11).is_none_or(|end| end > data.len()) {
            return None;
        }
        if !object_frame_flag(data[pos + 1]) {
            pos += 1;
            continue;
        }
        let Some(length) =
            View::u32_le_at(data, pos + 3).and_then(|value| usize::try_from(value).ok())
        else {
            pos += 1;
            continue;
        };
        let Some(end) = pos
            .checked_add(11)
            .and_then(|payload| payload.checked_add(length))
            .filter(|end| *end <= data.len())
        else {
            pos += 1;
            continue;
        };
        let Some(object_id) = View::u32_le_at(data, pos + 7) else {
            pos += 1;
            continue;
        };
        let frame = A8Frame {
            pos,
            payload: pos + 11,
            end,
            object_id,
        };
        pos = end;
        if data[frame.pos + 2] == class {
            return Some(frame);
        }
    })
}

fn object_frame_flag(flag: u8) -> bool {
    matches!(flag, 0x03 | 0x13 | 0x83 | 0x93)
}

/// Next object-frame start at or after `pos` whose second byte is a frame
/// flag and whose eight-byte header fits before `limit`.
pub(in crate::families) fn next_flagged_object_start(
    data: &[u8],
    pos: usize,
    limit: usize,
) -> Option<usize> {
    let flag_at = pos.checked_add(1)?;
    let end = limit.min(data.len());
    if flag_at >= end {
        return None;
    }
    let relative = memchr::memchr3(0x03, 0x13, 0x83, &data[flag_at..end])?;
    let start = flag_at.checked_add(relative)?.checked_sub(1)?;
    start
        .checked_add(8)
        .is_some_and(|header_end| header_end <= limit)
        .then_some(start)
}

fn object_stream_frame(data: &[u8], pos: usize) -> Option<ObjectStreamFrame> {
    let (end, family, class, object_id) = crate::families::b5::graph::object_frame(data, pos)?;
    let payload = match *data.get(pos)? {
        0xa8 => pos.checked_add(11)?,
        crate::families::b5::graph::WORD_LEAD => pos.checked_add(10)?,
        _ => pos.checked_add(8)?,
    };
    Some(ObjectStreamFrame {
        payload,
        end,
        family,
        class,
        object_id,
    })
}

fn closed_a8_child_run(data: &[u8], start: usize, end: usize) -> bool {
    let mut at = start;
    while at < end {
        let Some(frame) = object_stream_frame(data, at) else {
            return false;
        };
        if frame.family != 0xb5 || frame.end > end {
            return false;
        }
        at = frame.end;
    }
    at == end
}

/// Return the start of a length-closed B5 child run owned by an A8 frame.
///
/// Common-form surface frames may place their child run after the complete
/// inline pole representation and its optional surface tail. A marker
/// shaped byte sequence elsewhere in a surface payload is payload data and is
/// not a child run.
pub(in crate::families) fn a8_nested_b5_run_start(
    data: &[u8],
    frame_start: usize,
    frame_end: usize,
) -> Option<usize> {
    let payload_start = frame_start.checked_add(11)?;
    if frame_end > data.len() || payload_start > frame_end {
        return None;
    }
    if payload_start < frame_end && closed_a8_child_run(data, payload_start, frame_end) {
        return Some(payload_start);
    }
    let frame = object_stream_frame(data, frame_start)?;
    if frame.family != 0xa8 || frame.class != 0x34 || frame.end != frame_end {
        return None;
    }
    let layout = scan_a8_surface_layout(
        data,
        A8Frame {
            pos: frame_start,
            payload: payload_start,
            end: frame_end,
            object_id: frame.object_id,
        },
    )?;
    let poles = crate::nurbs_surface_control_count(
        usize::try_from(layout.u.poles).ok()?,
        usize::try_from(layout.v.poles).ok()?,
    )?;
    let pole_bytes = poles.checked_mul(24)?;
    let weight_bytes = if layout.rational {
        poles.checked_mul(8)?
    } else {
        0
    };
    let suffix_start = layout
        .pole_start
        .checked_add(pole_bytes)?
        .checked_add(weight_bytes)?;
    let child_start = a8_surface_suffix_start(data, suffix_start, frame_end)?;
    (child_start < frame_end).then_some(child_start)
}

/// The rules that the owner of a surface tail adds to the common tail grammar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TailOwner {
    Consolidated,
    Sheet,
    Object,
}

/// The first count and the optional second count of one axis.
type ExtrapolationDescriptor = (u32, Option<u32>);

struct SurfaceTail {
    parameters: [f64; 8],
    /// Whether the local limits start in the first patch of each axis and
    /// increase.
    from_first_patch: bool,
    descriptors: Option<[ExtrapolationDescriptor; 2]>,
    continuation: Vec<f64>,
    flags: [u8; 3],
    alternate_terminal: bool,
}

fn surface_tail(data: &[u8], at: usize, end: usize, owner: TailOwner) -> Option<SurfaceTail> {
    use crate::layout::surface_terminal_span_tail as layout;

    let owned = owner == TailOwner::Sheet;
    let tail = data.get(at..end)?;
    let mut cursor = layout::CONTROLS;
    let controls = [
        compact_int(tail, &mut cursor)?,
        compact_int(tail, &mut cursor)?,
        compact_int(tail, &mut cursor)?,
        compact_int(tail, &mut cursor)?,
    ];
    let extra = cursor.checked_sub(layout::PARAMETERS)?;
    let tail_len = tail.len().checked_sub(extra)?;
    let continuation_bytes = match tail_len {
        133 => 56,
        layout::LEN | 142 => layout::SUFFIX - layout::CONTINUATION,
        _ if tail_len >= layout::LEN => layout::SUFFIX - layout::CONTINUATION,
        _ => return None,
    };
    let flags: [u8; 3] = tail
        .get(layout::FLAGS + extra..layout::CONTINUATION + extra)?
        .try_into()
        .ok()?;
    if !matches!(flags, [0x01, 0x01, 0x01] | [0x05, 0x05, 0x01]) {
        return None;
    }
    let parameters = read_f64_array::<8>(tail, cursor)?.map(FiniteReal::get);
    let from_first_patch = controls[0] == 1
        && controls[2] == 1
        && parameters[0] < parameters[1]
        && parameters[2] < parameters[3];
    if owner == TailOwner::Object {
        // A local limit counts from the start of its patch.
        let ordered = |patches: &[u32], limits: &[f64]| {
            patches[0] >= 1
                && (patches[0] < patches[1] || patches[0] == patches[1] && limits[0] < limits[1])
        };
        if !ordered(&controls[..2], &parameters[..2]) || !ordered(&controls[2..], &parameters[2..4])
        {
            return None;
        }
    } else if controls[0] != 1
        || !(controls[2] == 1 || owned && tail_len == 142 && controls[2] == 0)
    {
        return None;
    }
    let ordered_u =
        parameters[0] < parameters[1] || (owned && tail_len == 142 && controls[0] < controls[1]);
    if owner != TailOwner::Object
        && (!ordered_u
            || if owned && tail_len == 142 {
                parameters[2] == parameters[3]
            } else {
                parameters[2] >= parameters[3]
            })
        || parameters[4] == 0.0
        || parameters[6] == 0.0
    {
        return None;
    }
    let continuation_start = layout::CONTINUATION + extra;
    let continuation_end = continuation_start + continuation_bytes;
    let bytes = tail.get(continuation_start..continuation_end)?;
    let mut continuation = Vec::new();
    for index in 0..continuation_bytes / 8 {
        let value = f64_le(bytes, index * 8)?.get();
        if tail_len == 133 && value != 0.0 {
            return None;
        }
        continuation.push(value);
    }
    let suffix = &tail[continuation_end..];
    let alternate_terminal = suffix == [0x01, 0x00, 0x01, 0x00, 0x07, 0x01];
    let fixed_suffix = fixed_surface_suffix(tail_len, flags, suffix, owned);
    let descriptors = if owned {
        Some(owned_surface_suffix(suffix)?)
    } else if !fixed_suffix && tail_len >= layout::LEN {
        owned_surface_suffix(suffix)
    } else {
        None
    };
    (fixed_suffix || tail_len >= layout::LEN && descriptors.is_some()).then_some(SurfaceTail {
        parameters,
        from_first_patch,
        descriptors,
        continuation,
        flags,
        alternate_terminal,
    })
}

fn fixed_surface_suffix(length: usize, flags: [u8; 3], suffix: &[u8], owned: bool) -> bool {
    match (length, flags) {
        (133, [0x01, 0x01, 0x01]) => suffix == [0x01, 0x00, 0x01, 0x00, 0x07, 0x07],
        (141, [0x01, 0x01, 0x01] | [0x05, 0x05, 0x01]) => {
            matches!(
                suffix,
                [0x01, 0x00, 0x01 | 0x09, 0x00, 0x07, 0x07]
                    | [0x09, 0x00, 0x09, 0x00, 0x07, 0x07]
                    | [0x01, 0x00, 0x01, 0x00, 0x07, 0x01]
            ) || owned
                && matches!(
                    suffix,
                    [0x05, 0x00, 0x05 | 0x09, 0x00, 0x07, 0x07]
                        | [0x09, 0x00, 0x01, 0x00, 0x07, 0x07]
                )
        }
        (142, [0x01, 0x01, 0x01] | [0x05, 0x05, 0x01]) => {
            suffix.len() == 7
                && suffix[0] % 4 == 1
                && matches!(
                    suffix[1..4],
                    [0x00, 0x01 | 0x05 | 0x09 | 0x0d | 0x11 | 0x15 | 0x19, 0x01]
                )
                && suffix[4] % 4 == 1
                && suffix[5..] == [0x07, 0x07]
        }
        _ => false,
    }
}

/// The descriptors of a surface suffix and its length.
fn surface_suffix(bytes: &[u8]) -> Option<([ExtrapolationDescriptor; 2], usize)> {
    let mut at = 0;
    let mut descriptors = [(0, None); 2];
    for descriptor in &mut descriptors {
        let control = compact_int(bytes, &mut at)?;
        let present = View::over_retained(bytes.get(at..)?).u8()?;
        at += 1;
        let extra = match present {
            0x00 => None,
            0x01 => Some(compact_int(bytes, &mut at)?),
            _ => return None,
        };
        *descriptor = (control, extra);
    }
    let end = at.checked_add(2)?;
    (bytes.get(at..end)? == [0x07, 0x07]).then_some((descriptors, end))
}

fn owned_surface_suffix(bytes: &[u8]) -> Option<[ExtrapolationDescriptor; 2]> {
    let (descriptors, length) = surface_suffix(bytes)?;
    (length == bytes.len()).then_some(descriptors)
}

/// The length of a surface tail with eight continuation values, from the widths
/// of its patch identifiers and descriptors.
fn described_tail_length(tail: &[u8]) -> Option<usize> {
    use crate::layout::surface_terminal_span_tail as layout;

    let mut at = layout::CONTROLS;
    for _ in 0..4 {
        compact_int(tail, &mut at)?;
    }
    let suffix = at.checked_add(layout::SUFFIX - layout::PARAMETERS)?;
    let (_, length) = surface_suffix(tail.get(suffix..)?)?;
    suffix.checked_add(length)
}

fn a8_inline_surface_tail(data: &[u8], at: usize, end: usize) -> Option<usize> {
    let described = described_tail_length(data.get(at..end)?);
    for tail_len in [133, 141].into_iter().chain(described) {
        let Some(tail_end) = at.checked_add(tail_len).filter(|tail_end| *tail_end <= end) else {
            continue;
        };
        if surface_tail(data, at, tail_end, TailOwner::Object).is_some()
            && closed_a8_child_run(data, tail_end, end)
        {
            return Some(tail_end);
        }
    }
    None
}

fn a8_surface_suffix_start(data: &[u8], at: usize, end: usize) -> Option<usize> {
    if closed_a8_child_run(data, at, end) {
        return Some(at);
    }
    a8_inline_surface_tail(data, at, end)
}

fn object_stream_frames(data: &[u8]) -> impl Iterator<Item = ObjectStreamFrame> + '_ {
    let mut pos = 0usize;
    let mut joined = false;
    let mut child_end = None::<usize>;
    let mut resume = 0usize;
    std::iter::from_fn(move || loop {
        let limit = child_end.unwrap_or(data.len());
        let direct = joined
            .then_some(pos)
            .filter(|&at| object_stream_frame(data, at).is_some_and(|frame| frame.end <= limit));
        let next = if let Some(at) = direct {
            at
        } else if let Some(flagged) = next_flagged_object_start(data, pos, limit) {
            flagged
        } else {
            if child_end.take().is_some() {
                pos = resume;
                joined = true;
                continue;
            }
            return None;
        };
        pos = next;
        let Some(frame) = object_stream_frame(data, pos).filter(|frame| frame.end <= limit) else {
            joined = false;
            pos += 1;
            continue;
        };
        match frame.family {
            0xa8 if child_end.is_none() => {
                child_end = Some(frame.end);
                resume = frame.end;
                pos = frame.payload;
                joined = true;
                return Some(frame);
            }
            0xb5 => {
                pos = frame.end;
                joined = true;
                return Some(frame);
            }
            _ => {
                joined = false;
                pos += 1;
            }
        }
    })
}

/// Parameter lattice decoded from an `a8 <flag> 34` surface record independently
/// of its pole representation.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A8SurfaceHeader {
    /// Source offset of the framed record.
    pos: usize,
    /// Inline persistent object id.
    pub(in crate::families) object_id: u32,
    /// U degree.
    pub(super) u_degree: u32,
    /// V degree.
    pub(super) v_degree: u32,
    /// U knots and multiplicities.
    pub(super) u_knots: A8KnotLane,
    /// V knots and multiplicities.
    pub(super) v_knots: A8KnotLane,
    /// Whether the record selects rational weights.
    rational: bool,
}

impl A8SurfaceHeader {
    /// U pole count derived from degree and knot multiplicities.
    fn u_count(&self) -> Option<u32> {
        self.u_knots.pole_count(self.u_degree)
    }

    /// V pole count derived from degree and knot multiplicities.
    fn v_count(&self) -> Option<u32> {
        self.v_knots.pole_count(self.v_degree)
    }

    /// Expanded U and V knot vectors, or the carrier refusal for an axis whose
    /// pole count does not exceed its degree.
    fn expanded_knots(&self) -> Result<(Vec<f64>, Vec<f64>), NurbsError> {
        let axis = |name: &str, degree: u32, lane: &A8KnotLane| {
            lane.expanded(degree).ok_or_else(|| {
                NurbsError::Structure(format!(
                    "{name}_count must exceed {name}_degree {degree}, found {}",
                    lane.pole_count(degree).unwrap_or(0)
                ))
            })
        };
        Ok((
            axis("u", self.u_degree, &self.u_knots)?,
            axis("v", self.v_degree, &self.v_knots)?,
        ))
    }
}

#[derive(Debug, Clone)]
/// Degree-5 UV jet stored in an `a8 <flag> 20` object record.
pub(in crate::families) struct A8Pcurve {
    /// Inline object identifier.
    pub(in crate::families) object_id: u32,
    /// Referenced support-surface object identifier.
    pub(in crate::families) support_id: u32,
    /// Stored UV-jet channel-mode byte.
    #[cfg(test)]
    pub(super) mode: u8,
    /// Knot-aligned UV jet sites.
    pub(in crate::families) sites: Vec<A8PcurveSite>,
    /// Native parameter range.
    pub(in crate::families) range: [FiniteReal; 2],
    /// Index of the knot that starts arc 1.
    pub(in crate::families) origin: usize,
}

/// One knot and its complete UV jet.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A8PcurveSite {
    knot: FiniteReal,
    point: FiniteVector<2>,
    first_derivative: FiniteVector<2>,
    second_derivative: FiniteVector<2>,
}

impl A8Pcurve {
    pub(in crate::families) const DEGREE: u32 = 5;

    pub(in crate::families) fn knots(&self) -> Vec<FiniteReal> {
        self.sites.iter().map(|site| site.knot).collect()
    }

    #[cfg(test)]
    fn points(&self) -> Vec<[f64; 2]> {
        self.sites.iter().map(|site| site.point.get()).collect()
    }

    pub(in crate::families) fn bspline(&self) -> Option<(Vec<f64>, Vec<FiniteVector<2>>)> {
        let mut knots = Vec::new();
        let mut points = Vec::new();
        let mut first = Vec::new();
        let mut second = Vec::new();

        for site in &self.sites {
            knots.push(site.knot.get());
            points.push(site.point.get());
            first.push(site.first_derivative.get());
            second.push(site.second_derivative.get());
        }
        crate::nurbs::quintic_jet_bspline(Self::DEGREE, &knots, &points, &first, &second)
    }
}

/// Decode framed `a5 03 20` consolidated UV jets.
#[must_use]
#[cfg(test)]
fn a5_pcurves(data: &[u8]) -> Vec<ConsolidatedPcurve> {
    let records = consolidated_records(data);
    crate::wire::records::family_pcurves_from_records(data, &records, ConsolidatedFamily::A)
}

/// One knot-site value in an `a5 03 32` rolling-ball program.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct RollingBallSite {
    /// First limiting curve point.
    pub(in crate::families) limit1: FinitePoint3,
    /// Second limiting curve point.
    pub(in crate::families) limit2: FinitePoint3,
    /// Rolling-ball centre.
    pub(in crate::families) center: FinitePoint3,
    /// Stored opening angle.
    pub(in crate::families) theta: FiniteReal,
}

#[cfg(test)]
impl RollingBallSite {
    /// Radius from the centre to the first limit.
    fn radius(&self) -> f64 {
        distance(self.center.get(), self.limit1.get())
    }
}

/// One knot of a degree-5 rolling-ball jet.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A5FreeformJet {
    /// Distinct knot.
    pub(in crate::families) knot: FiniteReal,
    /// Position channels at this knot.
    pub(in crate::families) site: RollingBallSite,
    /// Ten first-derivative channels.
    pub(in crate::families) first_derivatives: [FiniteReal; 10],
    /// Ten second-derivative channels.
    pub(in crate::families) second_derivatives: [FiniteReal; 10],
}

/// Consolidated degree-5 rolling-ball jet.
#[derive(Debug, Clone)]
pub(in crate::families) struct A5FreeformCurve {
    /// Record byte offset.
    pub(in crate::families) pos: usize,
    /// Schema token immediately before the payload.
    pub(in crate::families) header_token: u32,
    /// Knot-aligned jet samples.
    pub(in crate::families) sites: Vec<A5FreeformJet>,
    pub(in crate::families) chart_v_end: f64,
    pub(in crate::families) extended_v_end: Option<f64>,
    construction_rail_shift_mm: f64,
    pub(in crate::families) tail_flag_inferred: bool,
}

impl A5FreeformCurve {
    pub(in crate::families) const DEGREE: u32 = 5;

    fn knots(&self) -> Vec<f64> {
        self.sites.iter().map(|site| site.knot.get()).collect()
    }

    pub(in crate::families) fn definition(&self) -> Option<ProceduralSurfaceDefinition> {
        rolling_jet(&self.sites)
    }

    pub(in crate::families) fn definition_at_radius(
        self,
        radius: f64,
    ) -> Option<(ProceduralSurfaceDefinition, f64)> {
        let (definition, shift_mm) = rolling_jet_at_radius(self.sites, radius)?;
        Some((definition, shift_mm.max(self.construction_rail_shift_mm)))
    }
}

/// Build a quintic rolling-ball jet from its sites.
pub(in crate::families) fn rolling_jet(
    sites: &[A5FreeformJet],
) -> Option<ProceduralSurfaceDefinition> {
    let stations = sites
        .iter()
        .map(
            |sample| cadmpeg_ir::geometry::blends::RollingBallJetStation {
                knot: sample.knot,
                multiplicity: A5FreeformCurve::DEGREE + 1,
                site: rolling_ball_jet_site(
                    &sample.site,
                    sample.first_derivatives,
                    sample.second_derivatives,
                ),
            },
        )
        .collect();
    cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(
        A5FreeformCurve::DEGREE,
        stations,
    )
    .ok()
    .map(ProceduralSurfaceDefinition::RollingBallJet)
}

/// Build a rolling-ball jet of one radius, and return the largest distance that
/// a rail moved onto that radius.
pub(in crate::families) fn rolling_jet_at_radius(
    mut sites: Vec<A5FreeformJet>,
    radius: f64,
) -> Option<(ProceduralSurfaceDefinition, f64)> {
    let mut max_shift_mm = 0.0_f64;
    for sample in &mut sites {
        let site = &mut sample.site;
        let center = site.center.get();
        let tolerance = if site.theta.get() == 0.0 {
            COLLAPSED_RAIL_TOLERANCE_MM
        } else {
            radius * EPS_OWNED_ROLLING_BALL_RADIUS
        };
        for rail in [&mut site.limit1, &mut site.limit2] {
            let observed = rail.distance(center);
            if observed <= 0.0 || (observed - radius).abs() > tolerance {
                return None;
            }
            if (observed - radius).abs() > EPS_ROLLING_BALL_RADIUS {
                let adjusted = FinitePoint3::new(
                    center.translated(rail.get().vector_from(center), radius / observed),
                )?;
                max_shift_mm = max_shift_mm.max(rail.distance(adjusted.get()));
                *rail = adjusted;
            }
        }
    }
    Some((rolling_jet(&sites)?, max_shift_mm))
}

/// Lower either limiting locus of a complete rolling-ball jet to its exact
/// degree-5 NURBS representation.
pub(in crate::families) fn rolling_ball_limit_curve(
    jet: &A5FreeformCurve,
    second_limit: bool,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    let offset = usize::from(second_limit) * 3;
    let mut positions = Vec::new();
    let mut first = Vec::new();
    let mut second = Vec::new();

    for sample in &jet.sites {
        let limit = if second_limit {
            sample.site.limit2
        } else {
            sample.site.limit1
        };
        positions.push(limit.get().into());
        let values = FiniteReal::raw_array(sample.first_derivatives);
        first.push([values[offset], values[offset + 1], values[offset + 2]]);
        let values = FiniteReal::raw_array(sample.second_derivatives);
        second.push([values[offset], values[offset + 1], values[offset + 2]]);
    }
    let knots = jet.knots();
    let Some((knots, control_points)) = crate::nurbs::quintic_jet_bspline(
        A5FreeformCurve::DEGREE,
        &knots,
        &positions,
        &first,
        &second,
    ) else {
        refusal.push_solver(
            format_args!(
                "consolidated_a5_03_32 rolling-ball limit curve at byte {}",
                jet.pos
            ),
            "states knot-aligned jet samples the degree-5 B-spline lowering does not close",
        );
        return None;
    };
    let mut poles = Vec::new();

    poles.extend(
        control_points
            .into_iter()
            .map(|point| Point3::new(point[0], point[1], point[2])),
    );
    crate::nurbs::note_refusal(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            A5FreeformCurve::DEGREE,
            knots,
            poles,
            None,
            false,
        ),
        refusal,
        format_args!(
            "consolidated_a5_03_32 rolling-ball limit curve at byte {}",
            jet.pos
        ),
    )
}

/// One position in an `a5/a6/a7 03 39` jet.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct GuideCurveSite {
    /// Parameter knot.
    knot: FiniteReal,
    /// Six first-derivative channels.
    pub(in crate::families) first_derivative: FiniteVector<6>,
    /// Six second-derivative channels.
    pub(in crate::families) second_derivative: FiniteVector<6>,
    /// Guide-curve point.
    pub(in crate::families) point: FiniteVector<3>,
    pub(in crate::families) reference_point: FiniteVector<3>,
}

/// Width-coded guide-curve and reference-direction jet.
#[derive(Debug, Clone)]
pub(in crate::families) struct A5GuideCurve {
    /// Record byte offset.
    pub(in crate::families) pos: usize,
    /// Width-coded header token.
    pub(in crate::families) header_token: u32,
    /// Parametric degree.
    pub(in crate::families) degree: u32,
    /// Positions whose source triples pass the unit-direction gate.
    pub(in crate::families) sites: Vec<GuideCurveSite>,
}

impl A5GuideCurve {
    const DEGREE: u32 = 5;

    pub(in crate::families) fn knots(&self) -> Vec<f64> {
        self.sites.iter().map(|site| site.knot.get()).collect()
    }

    /// The knots and the poles of both guide curves. A pole holds the point of
    /// the first guide and then the point of the second guide.
    pub(in crate::families) fn bspline(&self) -> Option<(Vec<f64>, Vec<FiniteVector<6>>)> {
        let lane = |values: fn(&GuideCurveSite) -> [f64; 6]| {
            self.sites.iter().map(values).collect::<Vec<_>>()
        };
        let points = lane(|site| {
            let [x, y, z] = site.point.get();
            let [ref_x, ref_y, ref_z] = site.reference_point.get();
            [x, y, z, ref_x, ref_y, ref_z]
        });
        let first = lane(|site| site.first_derivative.get());
        let second = lane(|site| site.second_derivative.get());
        crate::nurbs::quintic_jet_bspline(self.degree, &self.knots(), &points, &first, &second)
    }
}

/// The V lanes in the 48-byte tail of a class-`39` guide jet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct GuideLimits {
    /// The V limits of the ruled surface.
    pub(in crate::families) v: [f64; 2],
    /// The V values of the first and of the second guide curve.
    pub(in crate::families) guides: [f64; 2],
}

impl GuideLimits {
    fn from_tail(view: &mut View<'_>) -> Option<Self> {
        if view.remaining() != 48 {
            return None;
        }
        let mut pair = || {
            let pair = [view.f64_le()?, view.f64_le()?];
            pair.iter().all(|value| value.is_finite()).then_some(pair)
        };
        let [_u, v, guides] = [pair()?, pair()?, pair()?];
        (v[0] < v[1] && guides[0] < guides[1]).then_some(Self { v, guides })
    }
}

/// One non-rational degree-5 NURBS curve stored in an `a5 13 16` frame.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A5NurbsCurve {
    /// Record byte offset.
    pub(in crate::families) pos: usize,
    /// Width-coded record token.
    pub(in crate::families) header_token: u32,
    /// Exact neutral curve.
    pub(in crate::families) geometry: NurbsCurve,
}

/// Decode length-closed `a5/a6/a7 13 16` non-rational NURBS curves.
#[cfg(test)]
fn a5_nurbs_curves(data: &[u8]) -> Vec<A5NurbsCurve> {
    let records = consolidated_records(data);
    a5_nurbs_curves_from_records(data, &records, &mut crate::nurbs::LaneRefusals::new())
}

pub(in crate::families) fn a5_nurbs_curves_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Vec<A5NurbsCurve> {
    let mut curves = Vec::new();

    for record in records
        .iter()
        .filter(|record| record.family() == ConsolidatedFamily::A && record.class() == 0x16)
    {
        let (Some(payload), Some(end)) = (record.payload(), record.range()) else {
            continue;
        };
        let frame = ConsolidatedFrame {
            pos: record.byte_offset(),
            payload: payload.start,
            end: end.end,
            header_token: record.header_token(),
        };
        if let Some(curve) = parse_a5_nurbs_curve(data, frame, refusal) {
            curves.push(curve);
        }
    }
    curves
}

fn parse_a5_nurbs_curve(
    data: &[u8],
    frame: ConsolidatedFrame,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<A5NurbsCurve> {
    data.get(frame.payload..frame.end)?;

    let (degree, knot_count, control_count, knot_start, control_start) = (|| {
        let mut at = frame.payload;
        let degree = compact_int(data, &mut at)?;
        let knot_count = usize::try_from(compact_int(data, &mut at)?).ok()?;
        if degree != 5 || knot_count < 2 || data.get(at) != Some(&0x0c) {
            return None;
        }
        at += 1;
        let control_count = 6usize.checked_add(knot_count.checked_sub(2)?.checked_mul(3)?)?;
        let known_bytes = knot_count
            .checked_mul(8)?
            .checked_add(control_count.checked_mul(24)?)?
            .checked_add(36)?;
        if at.checked_add(known_bytes)? > frame.end {
            return None;
        }
        let knot_start = at;
        let mut previous_knot = None;
        for _ in 0..knot_count {
            let knot = f64_le(data, at)?.get();
            if previous_knot.is_some_and(|previous| knot <= previous) {
                return None;
            }
            previous_knot = Some(knot);
            at += 8;
        }
        if data.get(at) != Some(&0x01) {
            return None;
        }
        at += 1;
        let control_start = at;
        for _ in 0..control_count {
            f64_point(data, at)?;
            at += 24;
        }
        if compact_int(data, &mut at)? != 1 || compact_int(data, &mut at)? != 2 {
            return None;
        }
        let range_origin = f64_le(data, at)?.get();
        let repeated_end = f64_le(data, at + 8)?.get();
        let scale = f64_le(data, at + 16)?.get();
        let offset = f64_le(data, at + 24)?.get();
        at += 32;
        if range_origin.to_bits() != 0.0f64.to_bits()
            || repeated_end.to_bits() != previous_knot?.to_bits()
            || scale.to_bits() != 1.0f64.to_bits()
            || offset.to_bits() != 0.0f64.to_bits()
            || data.get(at..frame.end) != Some(&[0x00, 0x07])
        {
            return None;
        }
        Some((degree, knot_count, control_count, knot_start, control_start))
    })()?;
    let mut distinct_knots = Vec::new();

    for index in 0..knot_count {
        let at = knot_start.checked_add(index * 8)?;
        let knot = f64_le(data, at)?;
        distinct_knots.push(knot.get());
    }
    let mut control_points = Vec::new();

    for index in 0..control_count {
        let at = control_start.checked_add(index * 24)?;
        let point = f64_point(data, at)?;
        control_points.push(point);
    }
    let mut knots = Vec::new();

    for (index, knot) in distinct_knots.into_iter().enumerate() {
        let multiplicity = if index == 0 || index + 1 == knot_count {
            6
        } else {
            3
        };
        knots.extend(std::iter::repeat_with(|| knot).take(multiplicity));
    }
    crate::nurbs::give_up_refused(
        cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
            degree,
            knots,
            control_points,
            None,
            false,
        ),
        refusal,
        format_args!("a5 NURBS curve record at byte {}", frame.pos),
        crate::nurbs::SourceFrame {
            kind: A5_NURBS_CURVE_PART,
            offset: frame.pos,
            bytes: data.get(frame.pos..frame.end)?,
        },
    )
    .map(|geometry| A5NurbsCurve {
        pos: frame.pos,
        header_token: frame.header_token,
        geometry,
    })
}

/// Decode `a5/a6/a7 03 39` guide-curve and unit-direction jets.
#[cfg(test)]
fn a5_guide_curves(data: &[u8]) -> Vec<A5GuideCurve> {
    let records = consolidated_records(data);
    a5_guide_curves_from_records(data, &[], &records)
}

pub(in crate::families) fn a5_guide_curves_from_records(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    records: &[ConsolidatedRecord],
) -> Vec<A5GuideCurve> {
    let mut curves = Vec::new();

    for record in records
        .iter()
        .filter(|record| record.family() == ConsolidatedFamily::A && record.class() == 0x39)
    {
        let Some(payload) = record.payload_bytes(data, sources) else {
            continue;
        };
        let frame = ConsolidatedFrame {
            pos: record.byte_offset(),
            payload: 0,
            end: payload.len(),
            header_token: record.header_token(),
        };
        if let Some(curve) = parse_a5_guide_curve(&payload, frame, true) {
            curves.push(curve);
        } else if let Some((curve, _)) =
            parse_u32_guide_curve(&payload, frame.pos, frame.header_token, true)
        {
            curves.push(curve);
        }
    }
    curves
}

/// Parse a `u32le`-headed `a5 03 39` guide jet and its 48-byte tail.
pub(in crate::families) fn parse_u32_guide_curve(
    payload: &[u8],
    pos: usize,
    header_token: u32,
    unit: bool,
) -> Option<(A5GuideCurve, GuideLimits)> {
    let mut view = View::over_retained(payload);
    let count = usize::try_from(view.u32_le()?).ok()?;
    let degree = view.u32_le()?;
    let count_repeat = usize::try_from(view.u32_le()?).ok()?;
    if count < 2 || count != count_repeat || degree != A5GuideCurve::DEGREE {
        return None;
    }
    match view.u8()? {
        0x04 => {}
        0x00 => {
            view.u32_le()?;
        }
        _ => return None,
    }
    let body = count.checked_mul(152)?.checked_add(49)?;
    if view.remaining() != body {
        return None;
    }
    let mut knots = Vec::with_capacity(count);
    let mut previous = None;
    for _ in 0..count {
        let knot = FiniteReal::new(view.f64_le()?)?;
        if previous.is_some_and(|value| knot.get() <= value) {
            return None;
        }
        previous = Some(knot.get());
        knots.push(knot);
    }
    if view.u8()? != 0x01 {
        return None;
    }
    guide_from_blocks(&mut view, pos, header_token, &knots, unit)
}

/// Parse the payload of an `a8 <flag> 39` guide jet and its limits.
///
/// The header and the multiplicities are those of the `a8 <flag> 32` jet.
pub(in crate::families) fn a8_guide_and_limits(
    payload: &[u8],
    pos: usize,
    object_id: u32,
) -> Option<(A5GuideCurve, GuideLimits)> {
    if payload.first() != Some(&0x80) {
        return None;
    }
    let mut at = 1;
    let count = compact_int(payload, &mut at)?;
    let degree = compact_int(payload, &mut at)?;
    at += 2;
    if compact_int(payload, &mut at)? != count
        || !(2..=4096).contains(&count)
        || degree != A5GuideCurve::DEGREE
    {
        return None;
    }
    compact_int(payload, &mut at)?;
    let mut knots = Vec::new();
    for _ in 0..count {
        let knot = f64_le(payload, at)?;
        if knots
            .last()
            .is_some_and(|last: &FiniteReal| knot.get() <= last.get())
        {
            return None;
        }
        knots.push(knot);
        at += 8;
    }
    for index in 0..count {
        let multiplicity = compact_int(payload, &mut at)?;
        let end = index == 0 || index + 1 == count;
        if !(end && multiplicity == 6 || !end && matches!(multiplicity, 1 | 3)) {
            return None;
        }
    }
    let mut view = View::over_retained(payload.get(at..)?);
    guide_from_blocks(&mut view, pos, object_id, &knots, false)
}

/// Read the three site blocks of a guide jet and the 48-byte tail that ends
/// the payload.
fn guide_from_blocks(
    view: &mut View<'_>,
    pos: usize,
    header_token: u32,
    knots: &[FiniteReal],
    unit: bool,
) -> Option<(A5GuideCurve, GuideLimits)> {
    let count = knots.len();
    let mut sites = Vec::with_capacity(count);
    let read_block = |view: &mut View<'_>| -> Option<Vec<[FiniteReal; 6]>> {
        let mut rows = Vec::with_capacity(count);
        for _ in 0..count {
            let mut row = [FiniteReal::ZERO; 6];
            for slot in &mut row {
                *slot = FiniteReal::new(view.f64_le()?)?;
            }
            rows.push(row);
        }
        Some(rows)
    };
    let positions = read_block(view)?;
    let first = read_block(view)?;
    let second = read_block(view)?;
    let limits = GuideLimits::from_tail(view)?;
    for index in 0..count {
        let value = positions[index];
        let direction = [
            value[3].get() - value[0].get(),
            value[4].get() - value[1].get(),
            value[5].get() - value[2].get(),
        ];
        let length = (direction[0].powi(2) + direction[1].powi(2) + direction[2].powi(2)).sqrt();
        if !length.is_finite()
            || length == 0.0
            || (unit && (length - 1.0).abs() >= EPS_GUIDE_DIRECTION_UNIT)
        {
            return None;
        }
        sites.push(GuideCurveSite {
            knot: knots[index],
            first_derivative: first[index].into(),
            second_derivative: second[index].into(),
            point: [value[0], value[1], value[2]].into(),
            reference_point: [value[3], value[4], value[5]].into(),
        });
    }
    Some((
        A5GuideCurve {
            pos,
            header_token,
            degree: A5GuideCurve::DEGREE,
            sites,
        },
        limits,
    ))
}

/// Parse a class-`39` guide and its 48-byte tail.
pub(in crate::families) fn a39_guide_and_limits(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
) -> Option<(A5GuideCurve, GuideLimits)> {
    if record.family() != ConsolidatedFamily::A || record.class() != 0x39 {
        return None;
    }
    let payload = record.payload_bytes(data, sources)?;
    let frame = ConsolidatedFrame {
        pos: record.byte_offset(),
        payload: 0,
        end: payload.len(),
        header_token: record.header_token(),
    };
    if let Some(curve) = parse_a5_guide_curve(&payload, frame, false) {
        let tail = payload.get(payload.len().checked_sub(48)?..)?;
        return Some((
            curve,
            GuideLimits::from_tail(&mut View::over_retained(tail))?,
        ));
    }
    parse_u32_guide_curve(&payload, record.byte_offset(), record.header_token(), false)
}

fn parse_a5_guide_curve(data: &[u8], frame: ConsolidatedFrame, unit: bool) -> Option<A5GuideCurve> {
    let mut at = frame.payload;
    let count = compact_int(data, &mut at).and_then(|value| usize::try_from(value).ok())?;
    let degree = compact_int(data, &mut at)?;
    if compact_int(data, &mut at).and_then(|value| usize::try_from(value).ok()) != Some(count)
        || count < 2
        || !(1..=9).contains(&degree)
    {
        return None;
    }
    let next = consume_array_marker(data, at)?;
    at = next;
    let block_bytes = count.checked_mul(48)?;
    let known_bytes = count
        .checked_mul(8)
        .and_then(|bytes| {
            block_bytes
                .checked_mul(3)
                .and_then(|blocks| bytes.checked_add(blocks))
        })
        .and_then(|bytes| bytes.checked_add(48))?;
    if at
        .checked_add(known_bytes)
        .is_none_or(|last| last > frame.end)
    {
        return None;
    }
    let knot_start = at;
    let first_block = at.checked_add(count * 8)?;
    let second_block = first_block.checked_add(block_bytes)?;
    let third_block = second_block.checked_add(block_bytes)?;
    if third_block
        .checked_add(block_bytes)
        .and_then(|last| last.checked_add(48))
        != Some(frame.end)
    {
        return None;
    }

    let mut previous = None;
    for index in 0..count {
        let knot = f64_le(data, knot_start + index * 8)?;
        if previous.is_some_and(|value| value >= knot.get()) {
            return None;
        }
        previous = Some(knot.get());
    }
    let mut sites = Vec::new();

    for index in 0..count {
        let offset = index * 48;
        let (Some(value), Some(first_derivative), Some(second_derivative), Some(knot)) = (
            read_f64_array::<6>(data, first_block + offset),
            read_f64_array::<6>(data, second_block + offset),
            read_f64_array::<6>(data, third_block + offset),
            f64_le(data, knot_start + index * 8),
        ) else {
            return None;
        };
        let direction = [
            value[3].get() - value[0].get(),
            value[4].get() - value[1].get(),
            value[5].get() - value[2].get(),
        ];
        let length = (direction[0].powi(2) + direction[1].powi(2) + direction[2].powi(2)).sqrt();
        if !length.is_finite()
            || length == 0.0
            || (unit && (length - 1.0).abs() >= EPS_GUIDE_DIRECTION_UNIT)
        {
            return None;
        }
        sites.push(GuideCurveSite {
            knot,
            first_derivative: first_derivative.into(),
            second_derivative: second_derivative.into(),
            point: [value[0], value[1], value[2]].into(),
            reference_point: [value[3], value[4], value[5]].into(),
        });
    }
    Some(A5GuideCurve {
        pos: frame.pos,
        header_token: frame.header_token,
        degree,
        sites,
    })
}

/// One knot of a common-form degree-5 rolling-ball jet.
#[derive(Debug, Clone, PartialEq)]
struct A8FreeformJet {
    /// Distinct knot.
    knot: FiniteReal,
    /// Multiplicity of this distinct knot.
    multiplicity: u32,
    /// Position channels at this knot.
    pub(super) site: RollingBallSite,
    /// Ten first-derivative channels.
    first_derivatives: [FiniteReal; 10],
    /// Ten second-derivative channels.
    second_derivatives: [FiniteReal; 10],
}

/// Common-form degree-5 rolling-ball jet stored in an `a8 <flag> 32` object record.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A8FreeformCurve {
    /// Record byte offset.
    pub(in crate::families) pos: usize,
    /// Inline persistent object identifier.
    pub(in crate::families) object_id: u32,
    /// Knot-aligned jet samples.
    sites: Vec<A8FreeformJet>,
    /// Stations whose angle comes from their chord.
    chord_angles: usize,
    /// Whether the record states its integers as `u32le`.
    wide: bool,
}

impl A8FreeformCurve {
    const DEGREE: u32 = 5;

    pub(in crate::families) fn multiplicities(&self) -> Vec<u32> {
        let mut multiplicities = Vec::new();

        multiplicities.extend(self.sites.iter().map(|site| site.multiplicity));
        multiplicities
    }

    /// Charge the assumed readings of a jet that states a surface.
    pub(in crate::families) fn charge_assumptions(&self, refusal: &mut crate::nurbs::LaneRefusals) {
        if self.chord_angles > 0 {
            refusal.push_rolling_ball_chord_angles(self.object_id, self.chord_angles);
        }
        if self.wide {
            refusal.push_rolling_ball_wide_form(self.object_id);
        }
    }
}

/// Convert a complete common-form rolling-ball jet to its exact neutral
/// procedural carrier.
pub(in crate::families) fn rolling_ball_jet_definition(
    jet: &A8FreeformCurve,
) -> Option<ProceduralSurfaceDefinition> {
    if jet.sites.is_empty() {
        return None;
    }
    let mut stations = Vec::new();

    stations.extend(jet.sites.iter().map(|sample| {
        cadmpeg_ir::geometry::blends::RollingBallJetStation {
            knot: sample.knot,
            multiplicity: sample.multiplicity,
            site: rolling_ball_jet_site(
                &sample.site,
                sample.first_derivatives,
                sample.second_derivatives,
            ),
        }
    }));
    cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(
        A8FreeformCurve::DEGREE,
        stations,
    )
    .ok()
    .map(ProceduralSurfaceDefinition::RollingBallJet)
}

/// The admitted neutral jet site of one decoded rolling-ball site and its two
/// ten-channel derivative rows.
pub(in crate::families) fn rolling_ball_jet_site(
    site: &RollingBallSite,
    first_derivatives: [FiniteReal; 10],
    second_derivatives: [FiniteReal; 10],
) -> RollingBallJetSite<FiniteReal, FiniteVector3, FinitePoint3> {
    RollingBallJetSite {
        first_limit: site.limit1,
        second_limit: site.limit2,
        center: site.center,
        angle: site.theta,
        first_derivative: rolling_ball_jet_derivative(first_derivatives),
        second_derivative: rolling_ball_jet_derivative(second_derivatives),
    }
}

pub(in crate::families) fn rolling_ball_jet_derivative(
    values: [FiniteReal; 10],
) -> RollingBallJetDerivative<FiniteReal, FiniteVector3> {
    RollingBallJetDerivative {
        first_limit: FiniteVector3::from_components(values[0], values[1], values[2]),
        second_limit: FiniteVector3::from_components(values[3], values[4], values[5]),
        center: FiniteVector3::from_components(values[6], values[7], values[8]),
        angle: values[9],
    }
}

/// Decode framed `a8 <flag> 32` common-form rolling-ball jet records.
pub(in crate::families) fn a8_freeform_curves(data: &[u8]) -> Vec<A8FreeformCurve> {
    let mut curves = Vec::new();
    for frame in a8_frames(data, 0x32) {
        if let Some(curve) = parse_a8_curve(data, frame) {
            curves.push(curve);
        }
    }
    curves
}

fn parse_a8_curve(data: &[u8], frame: A8Frame) -> Option<A8FreeformCurve> {
    data.get(frame.payload..frame.end)?;
    let compact = A8JetLanes::read(data, &frame, false);
    let wide = compact.is_none();
    let lanes = compact.or_else(|| A8JetLanes::read(data, &frame, true))?;
    let count = lanes.knots.len();
    let block_bytes = count * 80;
    let mut sites = Vec::new();
    let mut chord_angles = 0;
    for (index, (knot, multiplicity)) in lanes.knots.into_iter().enumerate() {
        let at = lanes.blocks + index * 80;
        let positions = read_f64_array::<10>(data, at)?;
        let site = if let Some(site) = rolling_ball_site(positions, false) {
            site
        } else {
            chord_angles += 1;
            collapsed_station(positions)?
        };
        sites.push(A8FreeformJet {
            knot,
            multiplicity,
            site,
            first_derivatives: read_f64_array::<10>(data, at + block_bytes)?,
            second_derivatives: read_f64_array::<10>(data, at + 2 * block_bytes)?,
        });
    }
    Some(A8FreeformCurve {
        pos: frame.pos,
        object_id: frame.object_id,
        sites,
        chord_angles,
        wide,
    })
}

/// The knots, the multiplicities, and the start of the three jet blocks of an
/// `a8 <flag> 32` record.
struct A8JetLanes {
    knots: Vec<(FiniteReal, u32)>,
    blocks: usize,
}

impl A8JetLanes {
    /// Read the lanes of a record whose integers are compact, or `u32le` when
    /// `wide`.
    fn read(data: &[u8], frame: &A8Frame, wide: bool) -> Option<Self> {
        let integer = |at: &mut usize| {
            if !wide {
                return compact_int(data, at);
            }
            let value = View::u32_le_at(data, *at)?;
            *at = at.checked_add(4)?;
            Some(value)
        };
        let mut at = frame.payload.checked_add(1)?;
        let count = usize::try_from(integer(&mut at)?).ok()?;
        let degree = integer(&mut at)?;
        if wide {
            (integer(&mut at)? == 0 && integer(&mut at)? == 0).then_some(())?;
        } else {
            at = at.checked_add(2)?;
        }
        if usize::try_from(integer(&mut at)?).ok()? != count
            || count < 2
            || degree != A8FreeformCurve::DEGREE
        {
            return None;
        }
        at = at.checked_add(match (wide, data.get(at)) {
            (true, _) => 4,
            (false, Some(0x08)) => 2,
            (false, _) => 1,
        })?;
        let (multiplicity_bytes, tail_bytes) = if wide { (4, 63) } else { (1, 59) };
        let block_bytes = count.checked_mul(80)?.checked_mul(3)?;
        let known_bytes = count
            .checked_mul(8 + multiplicity_bytes)?
            .checked_add(block_bytes)?
            .checked_add(tail_bytes)?;
        if at.checked_add(known_bytes)? > frame.end {
            return None;
        }
        let mut distinct = Vec::new();
        for _ in 0..count {
            let knot = f64_le(data, at)?;
            if distinct.last().is_some_and(|previous| knot <= *previous) {
                return None;
            }
            distinct.push(knot);
            at += 8;
        }
        let mut knots = Vec::new();
        for (index, knot) in distinct.into_iter().enumerate() {
            let multiplicity = integer(&mut at)?;
            let admitted = if index == 0 || index + 1 == count {
                multiplicity == A8FreeformCurve::DEGREE + 1
            } else {
                matches!(multiplicity, 1 | 3)
            };
            admitted.then_some(())?;
            knots.push((knot, multiplicity));
        }
        (at.checked_add(block_bytes)?.checked_add(tail_bytes)? == frame.end)
            .then_some(Self { knots, blocks: at })
    }
}

/// Read a station that states angle zero while a short chord separates its
/// rails. The chord gives the angle.
fn collapsed_station(mut values: [FiniteReal; 10]) -> Option<RollingBallSite> {
    let point =
        |at: usize| FinitePoint3::from_coordinates(values[at], values[at + 1], values[at + 2]);
    let [first, second, center] = [0, 3, 6].map(point);
    let chord = distance(first.get(), second.get());
    (values[9].get() == 0.0 && chord <= COLLAPSED_STATION_CHORD_MM).then_some(())?;
    let radius = distance(center.get(), first.get());
    values[9] = FiniteReal::new(2.0 * (chord / radius * 0.5).clamp(-1.0, 1.0).asin())?;
    rolling_ball_site(values, false)
}

/// Decode framed `a5 03 32` rolling-ball jet records.
#[cfg(test)]
fn a5_freeform_curves(data: &[u8]) -> Vec<A5FreeformCurve> {
    let records = consolidated_records(data);
    a5_freeform_curves_from_records(data, &records)
}

pub(in crate::families) fn a5_freeform_curves_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<A5FreeformCurve> {
    a5_rolling_curves(data, records, false, None).collect()
}

/// Whether a frame of a freeform curve can close at a position of `stream`. A
/// stream without one has no curve for [`a5_freeform_curves_from_records`].
pub(in crate::families) fn can_hold_freeform_curves(stream: &[u8]) -> bool {
    crate::wire::records::closed_frames(stream, ConsolidatedFamily::A, 0x32)
        .next()
        .is_some()
}

pub(in crate::families) fn a5_owned_rolling_curves<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
) -> impl Iterator<Item = A5FreeformCurve> + 'a {
    a5_rolling_curves(data, records, true, None).filter(|jet| jet.extended_v_end.is_none())
}

pub(in crate::families) fn a5_extended_rolling_curve(
    data: &[u8],
    record: &ConsolidatedRecord,
) -> Option<A5FreeformCurve> {
    a5_rolling_curves(data, std::slice::from_ref(record), true, None)
        .find(|jet| jet.extended_v_end.is_some())
}

pub(in crate::families) fn a5_rolling_curve_on_construction_radius(
    data: &[u8],
    record: &ConsolidatedRecord,
    radius: f64,
) -> Option<A5FreeformCurve> {
    a5_rolling_curves(data, std::slice::from_ref(record), true, Some(radius))
        .find(|jet| jet.extended_v_end.is_none())
}

fn a5_rolling_curves<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
    owned: bool,
    construction_radius: Option<f64>,
) -> impl Iterator<Item = A5FreeformCurve> + 'a {
    records
        .iter()
        .filter(|record| record.family() == ConsolidatedFamily::A && record.class() == 0x32)
        .filter_map(move |record| {
            let frame = ConsolidatedFrame {
                pos: record.byte_offset(),
                payload: record.payload()?.start,
                end: record.range()?.end,
                header_token: record.header_token(),
            };
            parse_a5_curve(data, frame, owned, construction_radius)
        })
}

fn parse_a5_curve(
    data: &[u8],
    frame: ConsolidatedFrame,
    owned: bool,
    construction_radius: Option<f64>,
) -> Option<A5FreeformCurve> {
    let ConsolidatedFrame {
        pos,
        payload,
        end,
        header_token,
    } = frame;
    data.get(frame.payload..frame.end)?;

    let A5CurveLayout {
        count,
        knot_start,
        block_start,
        block_bytes,
        chart_v_end: (chart_v_end, extended_v_end),
        tail_flag_inferred,
    } = (|| {
        if data.get(pos) == Some(&0xa5) {
            let header_byte = u8::try_from(header_token).ok()?;
            a5_int(header_byte)?;
        }
        let mut at = payload;
        let count = usize::try_from(compact_int(data, &mut at)?).ok()?;
        let degree = compact_int(data, &mut at)?;
        if usize::try_from(compact_int(data, &mut at)?).ok()? != count || count < 2 || degree != 5 {
            return None;
        }
        match data.get(at..at + 2) {
            Some([0x0c, _]) => at += 1,
            Some([0x08, marker])
                if a5_int(*marker).is_some() || *marker == 0x0f || owned && *marker % 4 == 3 =>
            {
                at += 2;
            }
            _ => return None,
        }
        let knot_bytes = count.checked_mul(8)?;
        let block_bytes = count.checked_mul(80)?;
        let known_bytes = knot_bytes.checked_add(block_bytes.checked_mul(3)?)?;
        if at.checked_add(known_bytes)? > end {
            return None;
        }
        let knot_start = at;
        let mut previous_knot = None;
        for _ in 0..count {
            let knot = f64_le(data, at)?.get();
            if previous_knot.is_some_and(|previous| knot <= previous) {
                return None;
            }
            previous_knot = Some(knot);
            at += 8;
        }
        let tail_start = at.checked_add(block_bytes.checked_mul(3)?)?;
        let (chart_v_end, tail_flag_inferred) = a5_rolling_ball_tail(
            data.get(tail_start..end)?,
            count,
            [f64_le(data, knot_start)?.get(), previous_knot?],
            owned,
        )?;
        Some(A5CurveLayout {
            count,
            knot_start,
            block_start: at,
            block_bytes,
            chart_v_end,
            tail_flag_inferred,
        })
    })()
    .or_else(|| owned.then(|| uncompressed_a5_curve_layout(data, payload, end))?)?;
    let mut sites = Vec::new();
    let mut construction_rail_shift_mm = 0.0_f64;

    for index in 0..count {
        let offset = index * 80;
        let (Some(knot), Some(positions), Some(first_derivatives), Some(second_derivatives)) = (
            f64_le(data, knot_start + index * 8),
            read_f64_array::<10>(data, block_start + offset),
            read_f64_array::<10>(data, block_start + block_bytes + offset),
            read_f64_array::<10>(data, block_start + 2 * block_bytes + offset),
        ) else {
            return None;
        };
        let site = if let Some(radius) = construction_radius {
            let (site, shift) = project_rolling_ball_rails(positions, radius)?;
            construction_rail_shift_mm = construction_rail_shift_mm.max(shift);
            site
        } else {
            rolling_ball_site(positions, owned)?
        };
        sites.push(A5FreeformJet {
            knot,
            site,
            first_derivatives,
            second_derivatives,
        });
    }
    Some(A5FreeformCurve {
        pos,
        header_token,
        sites,
        chart_v_end,
        extended_v_end,
        construction_rail_shift_mm,
        tail_flag_inferred,
    })
}

/// Parse an uncompressed degree-5 rolling-ball jet payload (`u32le` header,
/// explicit or implicit knot multiplicities, three `count * 80` derivative
/// blocks, and a 63-byte radius tail).
struct A5CurveLayout {
    count: usize,
    knot_start: usize,
    block_start: usize,
    block_bytes: usize,
    chart_v_end: (f64, Option<f64>),
    tail_flag_inferred: bool,
}

fn uncompressed_a5_curve_layout(data: &[u8], payload: usize, end: usize) -> Option<A5CurveLayout> {
    const UNCOMPRESSED_A32_RANGE_REL_TOL: f64 = 1.0e-6;
    // resource-cap: MAX_ROLLING_BALL_SITES = 2
    const MAX_ROLLING_BALL_SITES: usize = 4096;
    let mut at = payload;
    let count = usize::try_from(View::u32_le_at(data, at)?).ok()?;
    let degree = View::u32_le_at(data, at.checked_add(4)?)?;
    let count2 = usize::try_from(View::u32_le_at(data, at.checked_add(8)?)?).ok()?;
    at = at.checked_add(12)?;
    if !(2..=MAX_ROLLING_BALL_SITES).contains(&count) || degree != 5 || count2 != count {
        return None;
    }
    match *data.get(at)? {
        0x04 => at = at.checked_add(1)?,
        0x00 => {
            let _extrap = View::u32_le_at(data, at.checked_add(1)?)?;
            at = at.checked_add(5)?;
        }
        _ => return None,
    }
    let knot_bytes = count.checked_mul(8)?;
    let knot_start = at;
    at = at.checked_add(knot_bytes)?;
    if at >= end {
        return None;
    }
    let mut previous_knot = None;
    let mut first_knot = 0.0;
    for index in 0..count {
        let knot = f64_le(data, knot_start + index * 8)?.get();
        if index == 0 {
            first_knot = knot;
        }
        if previous_knot.is_some_and(|previous| knot <= previous) {
            return None;
        }
        previous_knot = Some(knot);
    }
    let last_knot = previous_knot?;
    match *data.get(at)? {
        0x01 => at = at.checked_add(1)?,
        0x00 => {
            at = at.checked_add(1)?;
            let mult_bytes = count.checked_mul(4)?;
            let mult_end = at.checked_add(mult_bytes)?;
            if mult_end > end {
                return None;
            }
            for index in 0..count {
                let mult = View::u32_le_at(data, at + index * 4)?;
                let valid = if index == 0 || index + 1 == count {
                    mult == 6
                } else {
                    (1..=3).contains(&mult)
                };
                if !valid {
                    return None;
                }
            }
            at = mult_end;
        }
        _ => return None,
    }
    let block_bytes = count.checked_mul(80)?;
    let block_start = at;
    let tail_start = block_start.checked_add(block_bytes.checked_mul(3)?)?;
    let tail = data.get(tail_start..end)?;
    if tail.len() != 63 {
        return None;
    }
    let mut view = View::over_retained(tail);
    let t0 = view.f64_le()?;
    let t1 = view.f64_le()?;
    let zero = view.f64_le()?;
    let r1 = view.f64_le()?;
    let r2 = view.f64_le()?;
    let sign = view.i32_le()?;
    let delta_r = view.f64_le()?;
    let r3 = view.f64_le()?;
    let one = view.u16_le()?;
    let trailing = view.u8()?;
    let scale = 1.0_f64.max(first_knot.abs()).max(last_knot.abs());
    let tol = UNCOMPRESSED_A32_RANGE_REL_TOL * scale;
    if !view.is_empty()
        || !t0.is_finite()
        || !t1.is_finite()
        || t0 >= t1
        || t0 < first_knot - tol
        || t1 > last_knot + tol
        || zero != 0.0
        || !r1.is_finite()
        || r1 <= 0.0
        || r1 != r2
        || !matches!(sign, -1 | 1)
        || !delta_r.is_finite()
        || !r3.is_finite()
        || r3 <= 0.0
        || one != 1
        || trailing != 0
    {
        return None;
    }
    Some(A5CurveLayout {
        count,
        knot_start,
        block_start,
        block_bytes,
        chart_v_end: (r1, None),
        tail_flag_inferred: false,
    })
}

/// Scalar-jet branch parsed from a consolidated rolling-ball tail.
pub(crate) enum RollingBallTailScalar {
    Absent,
    Explicit { offset: usize, terminal: u32 },
}

/// Validated fields of a consolidated rolling-ball tail.
pub(crate) struct RollingBallTail {
    pub(crate) current: [u64; 5],
    pub(crate) maximal_v: [u64; 2],
    pub(crate) control: u8,
    pub(crate) maximal_u: [u64; 2],
    pub(crate) repeat: Option<u64>,
    pub(crate) scalar: RollingBallTailScalar,
    pub(crate) v_end: f64,
    pub(crate) extended_v_end: Option<f64>,
    pub(crate) flag_inferred: bool,
}

/// Validate the unmapped six-byte branch (`05 00 a b 00 00` or sheet-owned
/// `01 00 a b 00 00`) of a 79-, 87-, or 89-byte rolling-ball tail.
///
/// Returns `(doubled_span, [lower_inside, upper_inside])`.
fn validate_unmapped_rolling_ball_branch(
    branch: &[u8],
    current: [f64; 5],
    sheet_limits: bool,
) -> Option<(bool, [bool; 2])> {
    let &[form, 0x00, lower_inside @ (0 | 1), upper_inside @ (0 | 1), 0x00, 0x00] = branch else {
        return None;
    };
    let doubled_span = sheet_limits && form == 0x01;
    if form != 0x05 && !doubled_span {
        return None;
    }
    if doubled_span && (current[2] != 0.0 || current[3] != 2.0 * current[4]) {
        return None;
    }
    Some((doubled_span, [lower_inside == 1, upper_inside == 1]))
}

/// Validate `maximal_u` against `knot_range`, `current`, and the `a`/`b` flags
/// of an unmapped rolling-ball branch (or `None` when mapped).
///
/// Returns `(valid, flag_inferred)`: a disagreeing `a`/`b` flag keeps the
/// tail when the numeric limits themselves are consistent.
fn validate_rolling_ball_maximal_u(
    maximal_u: [f64; 2],
    current: [f64; 5],
    knot_range: [f64; 2],
    unmapped_flags: Option<[bool; 2]>,
    allow_trimmed_current: bool,
) -> (bool, bool) {
    let (flag_inferred, trimmed_u) = if let Some([lower_inside, upper_inside]) = unmapped_flags {
        let actual = [maximal_u[0] > knot_range[0], maximal_u[1] < knot_range[1]];
        (
            actual != [lower_inside, upper_inside],
            if allow_trimmed_current {
                actual
            } else {
                [false, false]
            },
        )
    } else {
        (false, [false, false])
    };
    let valid = maximal_u[0] >= knot_range[0]
        && (trimmed_u[0] || maximal_u[0] <= current[0])
        && maximal_u[0] < maximal_u[1]
        && (trimmed_u[1] || maximal_u[1] >= current[1])
        && maximal_u[1] <= knot_range[1];
    (valid, flag_inferred)
}

/// Validate a complete consolidated rolling-ball tail across both curve
/// decoding and native continuation retention.
pub(crate) fn parse_rolling_ball_tail(
    data: &[u8],
    count: usize,
    knot_range: [f64; 2],
    allow_sheet: bool,
) -> Option<RollingBallTail> {
    use crate::layout::{
        rolling_ball_tail_prefix as prefix, rolling_ball_tail_scalar_branch as scalar_branch,
        rolling_ball_tail_unmapped_suffix as suffix,
    };

    const SCALAR_LANES: usize = 3;
    const WORD_BYTES: usize = std::mem::size_of::<u64>();

    let no_map_length = prefix::LEN.checked_add(suffix::LEN)?;
    let repeated_length = no_map_length.checked_add(WORD_BYTES)?;
    let extended_length = repeated_length.checked_add(2)?;
    let lane_words = count.checked_mul(SCALAR_LANES)?;
    let mapped_length = repeated_length.checked_add(lane_words.checked_mul(WORD_BYTES)?)?;
    let mapped_sheet = allow_sheet && data.len() == mapped_length.checked_add(2)?;
    let sheet_limits = allow_sheet && data.len() == extended_length;
    let current_reals = read_f64_array::<5>(data, prefix::PARAMETERS)?;
    let maximal_v_reals = read_f64_array::<2>(data, prefix::MAXIMAL_V)?;
    let current = current_reals.map(FiniteReal::get);
    let current_bits = current.map(f64::to_bits);
    let maximal_v = maximal_v_reals.map(FiniteReal::get);
    let maximal_v_bits = maximal_v.map(f64::to_bits);
    let control = *data.get(prefix::CONTROL)?;
    if !matches!(control, 0x03 | 0x05)
        || current[0] >= current[1]
        || current[2] >= current[3]
        || current[4] <= 0.0
        || (!sheet_limits && !mapped_sheet && current_bits[3] != current_bits[4])
        || maximal_v[0] > current[2]
        || maximal_v[1] < current[3]
    {
        return None;
    }
    let mut unmapped_flags = None;
    let mut doubled_span = false;
    let mut extended_v_end = None;
    let (scalar, mut at) = match data.len() {
        length
            if length == no_map_length
                || length == repeated_length
                || length == extended_length =>
        {
            let branch = data.get(prefix::LEN + suffix::BRANCH..prefix::LEN + suffix::MAXIMAL_U)?;
            let (doubled, flags) =
                validate_unmapped_rolling_ball_branch(branch, current, sheet_limits)?;
            doubled_span = doubled;
            if length == extended_length {
                if data.get(repeated_length..extended_length) != Some(&[0, 0][..]) {
                    return None;
                }
                if doubled_span {
                    extended_v_end = Some(current[3]);
                }
            }
            unmapped_flags = Some(flags);
            (
                RollingBallTailScalar::Absent,
                prefix::LEN + suffix::MAXIMAL_U,
            )
        }
        length if length == mapped_length || mapped_sheet => {
            if data.get(prefix::LEN..prefix::LEN + scalar_branch::BRANCH_VALUE.len())
                != Some(&scalar_branch::BRANCH_VALUE[..])
            {
                return None;
            }
            let offset = prefix::LEN + scalar_branch::BRANCH_VALUE.len();
            let mut at = offset;
            for _ in 0..lane_words {
                f64_le(data, at)?;
                at += WORD_BYTES;
            }
            let terminal = View::u32_le_at(data, at)?;
            if terminal > 1 {
                return None;
            }
            (RollingBallTailScalar::Explicit { offset, terminal }, at + 4)
        }
        _ => return None,
    };
    let maximal_u = read_f64_array::<2>(data, at)?.map(FiniteReal::get);
    let maximal_u_bits = maximal_u.map(f64::to_bits);
    at += 16;
    let (valid_u, flag_inferred) = validate_rolling_ball_maximal_u(
        maximal_u,
        current,
        knot_range,
        unmapped_flags,
        data.len() == extended_length,
    );
    if !valid_u {
        return None;
    }
    let mut v_end = current[4];
    let repeat = if data.len() == no_map_length {
        None
    } else {
        let terminal_v = f64_le(data, at)?.get();
        let terminal_bits = terminal_v.to_bits();
        if mapped_sheet {
            if current[2] != 0.0 || terminal_bits != current_bits[3] {
                return None;
            }
            v_end = terminal_v;
            extended_v_end = Some(current[3]);
        } else if sheet_limits {
            v_end = terminal_v;
            if terminal_v <= 0.0 || (doubled_span && terminal_bits != current_bits[4]) {
                return None;
            }
        } else if terminal_bits != current_bits[4] {
            return None;
        }
        at += WORD_BYTES;
        Some(terminal_bits)
    };
    if (sheet_limits || mapped_sheet) && data.get(at..at.checked_add(2)?) != Some(&[0, 0][..]) {
        return None;
    }
    if sheet_limits || mapped_sheet || data.len() == extended_length {
        at += 2;
    }
    (at == data.len()).then_some(RollingBallTail {
        current: current_bits,
        maximal_v: maximal_v_bits,
        control,
        maximal_u: maximal_u_bits,
        repeat,
        scalar,
        v_end,
        extended_v_end,
        flag_inferred,
    })
}

/// Validate the complete consolidated rolling-ball tail before retaining sites.
/// Scalar jets and the raw control remain in the source record; neither supplies
/// a source-curve identity or a neutral orientation.
fn a5_rolling_ball_tail(
    data: &[u8],
    count: usize,
    knot_range: [f64; 2],
    owned: bool,
) -> Option<((f64, Option<f64>), bool)> {
    let tail = parse_rolling_ball_tail(data, count, knot_range, owned)?;
    Some(((tail.v_end, tail.extended_v_end), tail.flag_inferred))
}

fn project_rolling_ball_rails(
    values: [FiniteReal; 10],
    radius: f64,
) -> Option<(RollingBallSite, f64)> {
    let first = FinitePoint3::from_coordinates(values[0], values[1], values[2]);
    let second = FinitePoint3::from_coordinates(values[3], values[4], values[5]);
    let center = FinitePoint3::from_coordinates(values[6], values[7], values[8]);
    let theta = values[9];
    if !radius.is_finite() || radius <= 0.0 || !(0.0..=std::f64::consts::PI).contains(&theta.get())
    {
        return None;
    }
    let first_direction =
        UnitVector3::normalized_by_largest_component(first.get().vector_from(center.get()))?;
    let axis = *first_direction.as_raw();
    let limit1 = FinitePoint3::new(center.get().translated(axis, radius))?;
    let limit2 = if theta.get() == 0.0 {
        limit1
    } else {
        let radial = second.get().vector_from(center.get());
        let transverse =
            UnitVector3::normalized_by_largest_component(radial - axis.scale(radial.dot(axis)))?;
        let (sin, cos) = theta.get().sin_cos();
        let direction = axis.scale(cos) + transverse.as_raw().scale(sin);
        FinitePoint3::new(center.get().translated(direction, radius))?
    };
    let shift = first
        .distance(limit1.get())
        .max(second.distance(limit2.get()));
    (shift <= CONSTRUCTION_RAIL_PROJECTION_MM).then_some((
        RollingBallSite {
            limit1,
            limit2,
            center,
            theta,
        },
        shift,
    ))
}

pub(in crate::families) fn rolling_ball_site(
    values: [FiniteReal; 10],
    owned: bool,
) -> Option<RollingBallSite> {
    let limit1 = FinitePoint3::from_coordinates(values[0], values[1], values[2]);
    let limit2 = FinitePoint3::from_coordinates(values[3], values[4], values[5]);
    let center = FinitePoint3::from_coordinates(values[6], values[7], values[8]);
    let theta = values[9];
    let radius = distance(center.get(), limit1.get());
    let other = distance(center.get(), limit2.get());
    let chord = distance(limit1.get(), limit2.get());
    let radius_scale = radius.max(other);
    let relative_radius_difference = ((radius / radius_scale) - (other / radius_scale)).abs();
    let tolerance = if owned {
        EPS_OWNED_ROLLING_BALL_RADIUS
    } else {
        EPS_ROLLING_BALL_RADIUS
    };
    let angle_tolerance = if owned {
        EPS_OWNED_ROLLING_BALL_ANGLE
    } else {
        EPS_ROLLING_BALL_ANGLE
    };
    if !radius.is_finite()
        || radius <= 0.0
        || !other.is_finite()
        || relative_radius_difference > tolerance
        || (theta.get() - 2.0 * ((chord / radius) * 0.5).clamp(-1.0, 1.0).asin()).abs()
            > angle_tolerance
    {
        return None;
    }
    Some(RollingBallSite {
        limit1,
        limit2,
        center,
        theta,
    })
}

/// Decode framed `a8 <flag> 20` UV jet records.
#[cfg(test)]
fn a8_pcurves(data: &[u8]) -> Vec<A8Pcurve> {
    let mut pcurves = Vec::new();
    for frame in
        object_stream_frames(data).filter(|frame| frame.class == 0x20 && frame.family == 0xa8)
    {
        if let Some(pcurve) =
            parse_object_stream_pcurve(data, frame.payload, frame.end, frame.object_id)
        {
            pcurves.push(pcurve);
        }
    }
    pcurves
}

/// Decode framed `a8 <flag> 20` and `b5 <flag> 20` object-stream UV jet records.
pub(in crate::families) fn object_stream_pcurves(data: &[u8]) -> Vec<A8Pcurve> {
    let mut pcurves = Vec::new();
    for frame in object_stream_frames(data).filter(|frame| frame.class == 0x20) {
        if let Some(pcurve) =
            parse_object_stream_pcurve(data, frame.payload, frame.end, frame.object_id)
        {
            pcurves.push(pcurve);
        }
    }
    pcurves
}

fn parse_object_stream_pcurve(
    data: &[u8],
    payload: usize,
    end: usize,
    object_id: u32,
) -> Option<A8Pcurve> {
    data.get(payload..end)?;

    let parsed = (|| {
        let mut at = payload + 1;
        let support_id = object_stream_reference(data, &mut at)?;
        let degree = compact_int(data, &mut at)?;
        at += 2;
        data.get(..at)?;
        let count = usize::try_from(compact_int(data, &mut at)?).ok()?;
        let origin = if data.get(at) == Some(&0x08) {
            let origin = u32::from(*data.get(at + 1)?);
            at += 2;
            origin
        } else {
            compact_int(data, &mut at)?
        };
        if count < 2 || degree != A8Pcurve::DEGREE {
            return None;
        }
        let knot_bytes = count.checked_mul(8)?;
        let array_bytes = count.checked_mul(8)?.checked_mul(6)?;
        let known_bytes = knot_bytes
            .checked_add(count)?
            .checked_add(array_bytes)?
            .checked_add(20)?;
        if at.checked_add(known_bytes)? > end {
            return None;
        }
        let scan_finite = |at: &mut usize| -> Option<usize> {
            let start = *at;
            for _ in 0..count {
                f64_le(data, *at)?;
                *at += 8;
            }
            Some(start)
        };
        let knot_start = at;
        let mut previous_knot = None;
        for _ in 0..count {
            let knot = f64_le(data, at)?;
            if previous_knot.is_some_and(|previous| knot <= previous) {
                return None;
            }
            previous_knot = Some(knot);
            at += 8;
        }
        for index in 0..count {
            let multiplicity = compact_int(data, &mut at)?;
            if (index == 0 || index + 1 == count) && multiplicity != 6 {
                return None;
            }
            if index != 0 && index + 1 != count && multiplicity != 3 {
                return None;
            }
        }
        if usize::try_from(compact_int(data, &mut at)?).ok()? != count {
            return None;
        }
        let mode = *data.get(at)?;
        at += 1;
        if at.checked_add(array_bytes.checked_add(18)?)? > end {
            return None;
        }
        let u = scan_finite(&mut at)?;
        let v = scan_finite(&mut at)?;
        let du = scan_finite(&mut at)?;
        let dv = scan_finite(&mut at)?;
        if data.get(at) != Some(&0x05) {
            return None;
        }
        at += 1;
        let ddu = scan_finite(&mut at)?;
        let ddv = scan_finite(&mut at)?;
        let range = [f64_le(data, at)?, f64_le(data, at + 8)?];
        at += 16;
        if data.get(at) != Some(&0x07) || mode % 4 != 1 || range[0] >= range[1] || end != at + 1 {
            return None;
        }
        Some((
            support_id,
            mode,
            count,
            knot_start,
            [u, v, du, dv, ddu, ddv],
            range,
            origin,
        ))
    })()?;
    #[cfg(test)]
    let mode = parsed.1;
    let (support_id, _, count, knot_start, array_starts, range, origin) = parsed;
    let mut sites = Vec::new();

    for index in 0..count {
        let offset = index * 8;
        let knot = f64_le(data, knot_start + offset)?;
        let mut values = [knot; 6];
        for (slot, start) in values.iter_mut().zip(array_starts) {
            let value = f64_le(data, start + offset)?;
            *slot = value;
        }
        sites.push(A8PcurveSite {
            knot,
            point: [values[0], values[1]].into(),
            first_derivative: [values[2], values[3]].into(),
            second_derivative: [values[4], values[5]].into(),
        });
    }
    Some(A8Pcurve {
        object_id,
        support_id,
        #[cfg(test)]
        mode,
        sites,
        range,
        origin: usize::try_from(origin).ok()?,
    })
}

/// Decode common-form object-stream NURBS surfaces.  Every variable-length
/// field is bounded by the record's `payload_len`, so signature collisions do
/// not become carriers.
pub(crate) fn a8_surfaces(
    data: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    a8_surfaces_located(data, &|offset| offset, refusal)
}

/// [`a8_surfaces`] over bytes whose offset `offset` is offset
/// `physical(offset)` of the `CATPart` image.
fn a8_surfaces_located(
    data: &[u8],
    physical: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let mut surfaces = Vec::new();
    for frame in a8_frames(data, 0x34) {
        let Some(parsed) = parse_a8_surface_header(data, frame) else {
            continue;
        };
        if let Some(surface) =
            a8_surface_from_parsed(data, parsed, refusal, A8Refusal::GiveUp(physical))?
        {
            surfaces.push(surface);
        }
    }
    Ok(surfaces)
}

/// Decode A8 carriers within each logical source and retain physical frame offsets.
pub(in crate::families) fn a8_surfaces_in_sources(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let mut surfaces = Vec::new();
    for source in sources {
        let mut length = 0usize;
        let mut contiguous = true;
        let mut physical_end = None;
        for extent in source {
            let range = extent.range();
            if data.get(range.clone()).is_none() {
                return Err(CodecError::malformed(
                    "A8 source extent is outside the image",
                ));
            }
            contiguous &= physical_end.is_none_or(|end| end == range.start);
            physical_end = Some(range.end);
            length = length
                .checked_add(range.len())
                .ok_or_else(|| CodecError::malformed("A8 logical source length overflow"))?;
        }
        let Some(first) = source.first() else {
            continue;
        };
        let physical = |offset: usize| physical_offset(source, offset).unwrap_or(offset);
        let decoded = if contiguous {
            a8_surfaces_located(
                &data[first.range().start..physical_end.unwrap_or(first.range().start)],
                &physical,
                refusal,
            )?
        } else {
            let mut bytes = Vec::new();
            for extent in source {
                bytes.extend_from_slice(&data[extent.range()]);
            }
            a8_surfaces_located(&bytes, &physical, refusal)?
        };
        for mut surface in decoded {
            surface.pos = physical(surface.pos);
            surfaces.push(surface);
        }
    }
    Ok(surfaces)
}

/// The offset in the `CATPart` image of offset `offset` of the bytes of
/// `source`'s extents in order.
fn physical_offset(source: &[SourceExtent], mut offset: usize) -> Option<usize> {
    for extent in source {
        let range = extent.range();
        if offset < range.len() {
            return Some(range.start + offset);
        }
        offset -= range.len();
    }
    None
}

/// Decode every structurally complete `a8 <flag> 34` parameter lattice, including
/// records whose pole representation is not inline.
#[cfg(test)]
fn a8_surface_headers(data: &[u8]) -> impl Iterator<Item = A8SurfaceHeader> + '_ {
    a8_frames(data, 0x34).filter_map(move |frame| {
        a8_surface_header_from_object_frame(data, frame.pos, frame.end, frame.object_id)
    })
}

/// Decode one selected `a8 <flag> 34` frame's parameter lattice.
pub(in crate::families) fn a8_surface_header_from_object_frame(
    data: &[u8],
    start: usize,
    end: usize,
    object_id: u32,
) -> Option<A8SurfaceHeader> {
    parse_selected_a8_surface_header(data, start, end, object_id).map(|parsed| parsed.header)
}

/// Decode one selected `a8 <flag> 34` frame and its complete pole grid.
///
/// A frame whose lanes the IR refuses gives no surface. The face that refers
/// to the frame takes an unknown surface, so the refusal is a note.
pub(in crate::families) fn a8_surface_from_object_frame(
    data: &[u8],
    start: usize,
    end: usize,
    object_id: u32,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FreeformSurface>, CodecError> {
    let Some(parsed) = parse_selected_a8_surface_header(data, start, end, object_id) else {
        return Ok(None);
    };
    a8_surface_from_parsed(data, parsed, refusal, A8Refusal::Note)
}

fn grid_rows<T>(values: Vec<T>, row_len: usize) -> Result<Vec<Vec<T>>, CodecError> {
    if row_len == 0 {
        return Err(CodecError::malformed("zero NURBS grid row width"));
    }
    let rows = values.len() / row_len;

    let mut result = Vec::new();

    let mut values = values.into_iter();
    for _ in 0..rows {
        let mut row = Vec::new();

        row.extend(values.by_ref().take(row_len));
        result.push(row);
    }
    Ok(result)
}

/// Decode consolidated `a5 03 34` NURBS surface carriers.  This family uses
/// implicit clamped multiplicities instead of the explicit `a8` vectors.
pub(crate) fn a5_surfaces(
    data: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let records = crate::wire::records::consolidated_records_in_sources(
        data,
        std::iter::once(std::iter::once(crate::wire::records::SourceExtent::whole(
            data,
        ))),
    )?;
    a5_surfaces_from_records(data, &records, refusal)
}

pub(in crate::families) fn a5_surfaces_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    a5_surfaces_in_scope(data, records, refusal, false)
}

pub(in crate::families) fn a5_owned_surfaces_from_records(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    a5_surfaces_in_scope(data, records, refusal, true)
}

const TERMINAL_SPAN_DOMAIN_TOLERANCE: f64 = 1.0e-6;
const IDENTITY_AFFINE_SCALE_TOLERANCE: f64 = 1.0e-12;

/// Decode one `A_34` NURBS surface record (preferring standard framing and
/// falling back to owned framing), including records whose payload spans
/// multiple physical extents in `sources`.
pub(in crate::families) fn a5_surface_from_record_in_sources(
    data: &[u8],
    sources: &[Vec<crate::wire::records::SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FreeformSurface>, CodecError> {
    if record.family() != ConsolidatedFamily::A || record.class() != 0x34 {
        return Ok(None);
    }
    let Some(payload) = record.payload_bytes(data, sources) else {
        return Ok(None);
    };
    let source_pos = record.byte_offset();
    let frame = ConsolidatedFrame {
        pos: 0,
        payload: 0,
        end: payload.len(),
        header_token: record.header_token(),
    };
    if let Some(surface) = a5_surface_with_offset(&payload, frame, source_pos, refusal, false)? {
        return Ok(Some(surface));
    }
    a5_surface_with_offset(&payload, frame, source_pos, refusal, true)
}

fn a5_surfaces_in_scope(
    data: &[u8],
    records: &[ConsolidatedRecord],
    refusal: &mut crate::nurbs::LaneRefusals,
    owned: bool,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let mut surfaces = Vec::new();

    for record in records
        .iter()
        .filter(|record| record.family() == ConsolidatedFamily::A && record.class() == 0x34)
    {
        let (Some(payload), Some(end)) = (record.payload(), record.range()) else {
            continue;
        };
        let frame = ConsolidatedFrame {
            pos: record.byte_offset(),
            payload: payload.start,
            end: end.end,
            header_token: record.header_token(),
        };
        if let Some(surface) = a5_surface_with_offset(data, frame, frame.pos, refusal, owned)? {
            surfaces.push(surface);
        }
    }
    Ok(surfaces)
}

#[cfg(test)]
fn a5_surface(
    data: &[u8],
    frame: ConsolidatedFrame,
    refusal: &mut crate::nurbs::LaneRefusals,
    owned: bool,
) -> Result<Option<FreeformSurface>, CodecError> {
    a5_surface_with_offset(data, frame, frame.pos, refusal, owned)
}

fn a5_surface_with_offset(
    data: &[u8],
    frame: ConsolidatedFrame,
    source_offset: usize,
    refusal: &mut crate::nurbs::LaneRefusals,
    owned: bool,
) -> Result<Option<FreeformSurface>, CodecError> {
    let ConsolidatedFrame {
        pos, payload, end, ..
    } = frame;
    let owner = if owned {
        TailOwner::Sheet
    } else {
        TailOwner::Consolidated
    };
    let mut at = payload;
    let Some(u_degree) = data.get(at).and_then(|&byte| a5_int(byte)) else {
        return Ok(None);
    };
    at += 1;
    let Some(u_distinct_count) = a5_distinct_count(data, &mut at, owned) else {
        return Ok(None);
    };
    let Some(next) = a5_array_marker(data, at, owned, u_degree, u_distinct_count) else {
        return Ok(None);
    };
    at = next;
    let Some(u_distinct) = a5_distinct_values(data, &mut at, u_distinct_count, end) else {
        return Ok(None);
    };
    let Some(v_degree) = data.get(at).and_then(|&byte| a5_int(byte)) else {
        return Ok(None);
    };
    at += 1;
    let Some(v_distinct_count) = a5_distinct_count(data, &mut at, owned) else {
        return Ok(None);
    };
    let Some(next) = a5_array_marker(data, at, owned, v_degree, v_distinct_count) else {
        return Ok(None);
    };
    at = next;
    let Some(v_distinct) = a5_distinct_values(data, &mut at, v_distinct_count, end) else {
        return Ok(None);
    };
    let Some(&mode) = data.get(at) else {
        return Ok(None);
    };
    at += 1;
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&u_distinct)
        || !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&v_distinct)
    {
        return Ok(None);
    }
    let Some((u_knots, u_count)) = a5_knots(&u_distinct, u_degree) else {
        return Ok(None);
    };
    let Some((v_knots, v_count)) = a5_knots(&v_distinct, v_degree) else {
        return Ok(None);
    };
    let (Some(u_count), Some(v_count)) =
        (usize::try_from(u_count).ok(), usize::try_from(v_count).ok())
    else {
        return Ok(None);
    };
    let Some(poles) = crate::nurbs_surface_control_count(u_count, v_count) else {
        return Ok(None);
    };
    if poles
        .checked_mul(24)
        .and_then(|bytes| at.checked_add(bytes))
        .is_none_or(|end_poles| end_poles > end)
    {
        return Ok(None);
    }
    let mut control_points = Vec::new();

    for _ in 0..poles {
        let Some(point) = f64_point(data, at) else {
            return Ok(None);
        };
        control_points.push(point);
        at += 24;
    }
    let (weights, inferred_weights, unmarked_weights, tail) = match mode {
        0x01 => {
            let Some(tail) = surface_tail(data, at, end, owner) else {
                return Ok(None);
            };
            (None, false, false, tail)
        }
        0x05 => {
            let start = at;
            let decoded = a5_weights_rows(data, &mut at, u_count, v_count, end)
                .and_then(|weights| Some((weights, surface_tail(data, at, end, owner)?, false)))
                .or_else(|| {
                    let mut flat_at = start;
                    let weights = a5_weights_flat(data, &mut flat_at, u_count, v_count, end)?;
                    let tail = surface_tail(data, flat_at, end, owner)?;
                    at = flat_at;
                    Some((weights, tail, false))
                })
                .or_else(|| {
                    let mut direct_at = start;
                    let weights = a5_weights_direct(data, &mut direct_at, u_count, v_count, end)?;
                    let tail = surface_tail(data, direct_at, end, owner)?;
                    at = direct_at;
                    Some((weights, tail, true))
                });
            let Some((weights, tail, unmarked)) = decoded else {
                return Ok(None);
            };
            (Some(weights.values), weights.inferred, unmarked, tail)
        }
        _ => return Ok(None),
    };
    let parameters = tail.parameters;
    let full_limits = [
        u_distinct[0],
        u_distinct[u_distinct.len() - 1],
        v_distinct[0],
        v_distinct[v_distinct.len() - 1],
    ];
    let u_last_span = u_distinct[u_distinct.len() - 1] - u_distinct[u_distinct.len() - 2];
    let v_last_span = v_distinct[v_distinct.len() - 1] - v_distinct[v_distinct.len() - 2];
    let u_scale = 1.0_f64
        .max(u_distinct[u_distinct.len() - 1].abs())
        .max(u_distinct[u_distinct.len() - 2].abs());
    let v_scale = 1.0_f64
        .max(v_distinct[v_distinct.len() - 1].abs())
        .max(v_distinct[v_distinct.len() - 2].abs());
    let matches_terminal_span = parameters[0] == 0.0
        && (parameters[1] - u_last_span).abs() <= TERMINAL_SPAN_DOMAIN_TOLERANCE * u_scale
        && parameters[2] == 0.0
        && (parameters[3] - v_last_span).abs() <= TERMINAL_SPAN_DOMAIN_TOLERANCE * v_scale;
    let identity_affine = (parameters[4] - 1.0).abs() <= IDENTITY_AFFINE_SCALE_TOLERANCE
        && parameters[5] == 0.0
        && (parameters[6] - 1.0).abs() <= IDENTITY_AFFINE_SCALE_TOLERANCE
        && parameters[7] == 0.0;
    let identity_chart =
        (parameters[..4] == full_limits || matches_terminal_span) && identity_affine;
    let control_points = grid_rows(control_points, v_count)?;
    let weights = weights
        .map(|values| grid_rows(values, v_count))
        .transpose()?;
    let Some(frame_bytes) = data.get(pos..end) else {
        return Ok(None);
    };
    let geometry = crate::nurbs::give_up_refused(
        NurbsSurface::from_checked_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(u_degree, u_knots, false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(v_degree, v_knots, false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(control_points, weights),
            false,
        ),
        refusal,
        format_args!("a5 NURBS surface record at byte {source_offset}"),
        crate::nurbs::SourceFrame {
            kind: A5_NURBS_SURFACE_PART,
            offset: source_offset,
            bytes: frame_bytes,
        },
    );
    if geometry.is_some() && !identity_chart {
        refusal.push_surface_parameters_not_transferred(source_offset, parameters);
    }
    let extrapolation = tail.descriptors.filter(|descriptors| {
        *descriptors != [(0, None); 2]
            || tail.flags != [1, 1, 1]
            || tail.continuation.iter().any(|value| *value != 0.0)
    });
    if let (true, Some(descriptors)) = (geometry.is_some(), extrapolation) {
        refusal.push_surface_extrapolation_not_transferred(
            source_offset,
            descriptors,
            tail.flags,
            &tail.continuation,
        );
    }
    if geometry.is_some() && inferred_weights {
        refusal.push_surface_weights_inferred(source_offset);
    }
    if geometry.is_some() && (unmarked_weights || tail.alternate_terminal) {
        refusal.push_surface_weight_grid_inferred(source_offset);
    }
    Ok(geometry.map(|geometry| FreeformSurface {
        pos: source_offset,
        identity: None,
        geometry,
    }))
}

struct ParsedA8SurfaceHeader {
    header: A8SurfaceHeader,
    pole_start: usize,
    end: usize,
}

fn parse_selected_a8_surface_header(
    data: &[u8],
    start: usize,
    end: usize,
    object_id: u32,
) -> Option<ParsedA8SurfaceHeader> {
    let frame = object_stream_frame(data, start)?;
    if !(frame.family == 0xa8
        && frame.class == 0x34
        && frame.end == end
        && frame.object_id == object_id)
    {
        return None;
    }
    parse_a8_surface_header(
        data,
        A8Frame {
            pos: start,
            payload: frame.payload,
            end,
            object_id,
        },
    )
}

#[derive(Clone, Copy)]
struct A8LaneLayout {
    distinct_start: usize,
    multiplicity_start: usize,
    count: usize,
    poles: u32,
}

struct A8SurfaceLayout {
    u_degree: u32,
    v_degree: u32,
    u: A8LaneLayout,
    v: A8LaneLayout,
    pole_start: usize,
    rational: bool,
}

fn scan_a8_lane(
    data: &[u8],
    at: &mut usize,
    count: usize,
    degree: u32,
    end: usize,
) -> Option<A8LaneLayout> {
    let distinct_start = *at;
    if at.checked_add(count.checked_mul(8)?)? > end {
        return None;
    }
    let mut last = None;
    for _ in 0..count {
        let value = f64_le(data, *at)?.get();
        if last.is_some_and(|previous| previous >= value) {
            return None;
        }
        last = Some(value);
        *at += 8;
    }
    let multiplicity_start = *at;
    let mut total = 0u32;
    for _ in 0..count {
        let multiplicity = compact_int(data, at)?;
        if multiplicity == 0 {
            return None;
        }
        total = total.checked_add(multiplicity)?;
    }
    let poles = total.checked_sub(degree.checked_add(1)?)?;
    Some(A8LaneLayout {
        distinct_start,
        multiplicity_start,
        count,
        poles,
    })
}

fn scan_a8_surface_layout(data: &[u8], frame: A8Frame) -> Option<A8SurfaceLayout> {
    let A8Frame { payload, end, .. } = frame;
    if end.checked_sub(payload)? < 20 {
        return None;
    }
    let data = data.get(..end)?;
    let mut at = payload.checked_add(1)?;
    let u_degree = compact_int(data, &mut at)?;
    at = at.checked_add(2)?;
    let u_count = usize::try_from(compact_int(data, &mut at)?).ok()?;
    at = consume_array_marker(data, at)?;
    let u = scan_a8_lane(data, &mut at, u_count, u_degree, end)?;
    let v_degree = compact_int(data, &mut at)?;
    at = at.checked_add(2)?;
    let v_count = usize::try_from(compact_int(data, &mut at)?).ok()?;
    at = consume_array_marker(data, at)?;
    let v = scan_a8_lane(data, &mut at, v_count, v_degree, end)?;
    let mode = *data.get(at)?;
    at += 1;
    if !(1..=9).contains(&u_degree)
        || !(1..=9).contains(&v_degree)
        || u_count < 2
        || v_count < 2
        || !matches!(mode, 0x01 | 0x05)
        || u.poles == 0
        || v.poles == 0
    {
        return None;
    }
    Some(A8SurfaceLayout {
        u_degree,
        v_degree,
        u,
        v,
        pole_start: at,
        rational: mode == 0x05,
    })
}

fn materialize_a8_lane(data: &[u8], layout: A8LaneLayout) -> Option<A8KnotLane> {
    let mut distinct = Vec::new();

    let mut at = layout.distinct_start;
    for _ in 0..layout.count {
        let value = f64_le(data, at)?;
        distinct.push(value);
        at += 8;
    }
    let mut multiplicities = Vec::new();

    at = layout.multiplicity_start;
    for _ in 0..layout.count {
        let value = compact_int(data, &mut at)?;
        multiplicities.push(value);
    }
    A8KnotLane::try_new(distinct, multiplicities)
}

fn parse_a8_surface_header(data: &[u8], frame: A8Frame) -> Option<ParsedA8SurfaceHeader> {
    data.get(frame.payload..frame.end)?;

    let layout = scan_a8_surface_layout(data, frame)?;
    let u_knots = materialize_a8_lane(data, layout.u)?;
    let v_knots = materialize_a8_lane(data, layout.v)?;
    Some(ParsedA8SurfaceHeader {
        header: A8SurfaceHeader {
            pos: frame.pos,
            object_id: frame.object_id,
            u_degree: layout.u_degree,
            v_degree: layout.v_degree,
            u_knots,
            v_knots,
            rational: layout.rational,
        },
        pole_start: layout.pole_start,
        end: frame.end,
    })
}

/// What the refusal of an `a8` surface frame costs the document.
#[derive(Clone, Copy)]
enum A8Refusal<'a> {
    /// The frame leaves the document. The function maps an offset in the
    /// bytes the reader reads to the offset in the `CATPart` image.
    GiveUp(&'a dyn Fn(usize) -> usize),
    /// The caller keeps the object in another form.
    Note,
}

fn a8_surface_from_parsed(
    data: &[u8],
    parsed: ParsedA8SurfaceHeader,
    refusal: &mut crate::nurbs::LaneRefusals,
    on_refusal: A8Refusal<'_>,
) -> Result<Option<FreeformSurface>, CodecError> {
    let ParsedA8SurfaceHeader {
        header,
        mut pole_start,
        end,
    } = parsed;
    let Some(u_count) = header
        .u_count()
        .and_then(|count| usize::try_from(count).ok())
    else {
        return Ok(None);
    };
    let Some(v_count) = header
        .v_count()
        .and_then(|count| usize::try_from(count).ok())
    else {
        return Ok(None);
    };
    let A8SurfaceHeader {
        pos,
        object_id,
        u_degree,
        v_degree,
        rational,
        ..
    } = header;
    let Some(poles) = crate::nurbs_surface_control_count(u_count, v_count) else {
        return Ok(None);
    };
    let Some(pole_bytes) = poles.checked_mul(24) else {
        return Ok(None);
    };
    if pole_start
        .checked_add(pole_bytes)
        .is_none_or(|end_poles| end_poles > end)
    {
        return Ok(None);
    }
    let mut control_points = Vec::new();

    for _ in 0..poles {
        let Some(point) = (|| {
            Some(Point3::new(
                View::f64_le_at(data, pole_start)?,
                View::f64_le_at(data, pole_start.checked_add(8)?)?,
                View::f64_le_at(data, pole_start.checked_add(16)?)?,
            ))
        })() else {
            return Ok(None);
        };
        control_points.push(point);
        pole_start += 24;
    }
    let weights = if rational {
        if poles
            .checked_mul(8)
            .and_then(|bytes| pole_start.checked_add(bytes))
            .is_none_or(|end_weights| end_weights > end)
        {
            return Ok(None);
        }
        let mut weights = Vec::new();

        for _ in 0..poles {
            let Some(weight) = View::f64_le_at(data, pole_start) else {
                return Ok(None);
            };
            weights.push(weight);
            pole_start += 8;
        }
        weights
    } else {
        Vec::new()
    };
    if data.get(pole_start..end).is_none() {
        return Ok(None);
    }

    let Some(tail_end) = a8_surface_suffix_start(data, pole_start, end) else {
        return Ok(None);
    };
    let tail = surface_tail(data, pole_start, tail_end, TailOwner::Object);
    if let Some(tail) = tail.as_ref().filter(|tail| !tail.from_first_patch) {
        refusal.push_surface_parameters_not_transferred(pos, tail.parameters);
    }
    let alternate_terminal = tail.is_some_and(|tail| tail.alternate_terminal);
    let Some(frame_bytes) = data.get(pos..end) else {
        return Ok(None);
    };
    // The pole count is bounded by the record bytes only after the pole and
    // weight lanes are read, so the knot vectors are expanded here.
    let lanes = header.expanded_knots().and_then(|knots| {
        let poles = crate::nurbs::finite_poles("a8 surface poles", control_points)?;
        let weights = if rational {
            Some(crate::nurbs::usable_weights("a8 surface weights", weights)?)
        } else {
            None
        };
        Ok((knots, poles, weights))
    });
    let geometry = match lanes {
        Ok(((u_knots, v_knots), control_points, weights)) => {
            let control_points = grid_rows(control_points, v_count)?;
            let weights = weights
                .map(|weights| grid_rows(weights, v_count))
                .transpose()?;
            NurbsSurface::from_checked_lanes(
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(u_degree, u_knots, false),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(v_degree, v_knots, false),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(control_points, weights),
                false,
            )
        }
        Err(error) => Err(error),
    };
    let geometry = match on_refusal {
        A8Refusal::GiveUp(physical) => crate::nurbs::give_up_refused(
            geometry,
            refusal,
            format_args!("a8 NURBS surface record #{object_id} at byte {pos}"),
            crate::nurbs::SourceFrame {
                kind: A8_NURBS_SURFACE_PART,
                offset: physical(pos),
                bytes: frame_bytes,
            },
        ),
        A8Refusal::Note => crate::nurbs::note_refusal(
            geometry,
            refusal,
            format_args!("a8 NURBS surface record #{object_id} at byte {pos}"),
        ),
    };
    let note_at = match on_refusal {
        A8Refusal::GiveUp(physical) => physical(pos),
        A8Refusal::Note => pos,
    };
    if geometry.is_some() && alternate_terminal {
        refusal.push_surface_weight_grid_inferred(note_at);
    }
    Ok(geometry.map(|geometry| FreeformSurface {
        pos,
        identity: Some(object_id),
        geometry,
    }))
}

fn object_stream_reference(bytes: &[u8], at: &mut usize) -> Option<u32> {
    let lead = *bytes.get(*at)?;
    let (value, width) = match lead {
        0x38 => (u32_le_24(bytes, *at + 1)?, 4),
        0x30 => (u32::from(View::u16_le_at(bytes, *at + 1)?) << 8, 3),
        0x28 => (
            u32::from(*bytes.get(*at + 1)?) | (u32::from(*bytes.get(*at + 2)?) << 16),
            3,
        ),
        0x20 => (u32::from(*bytes.get(*at + 1)?) << 16, 2),
        0x18 => (u32::from(View::u16_le_at(bytes, *at + 1)?), 3),
        0x10 => (u32::from(*bytes.get(*at + 1)?) << 8, 2),
        0x08 => (u32::from(*bytes.get(*at + 1)?), 2),
        0x80..=0xff => (u32::from(lead - 0x80), 1),
        _ => return None,
    };
    *at += width;
    Some(value)
}

fn consume_array_marker(bytes: &[u8], at: usize) -> Option<usize> {
    if *bytes.get(at)? == 0x08 {
        bytes.get(at + 1).map(|_| at + 2)
    } else {
        Some(at + 1)
    }
}

fn a5_int(byte: u8) -> Option<u32> {
    (byte % 4 == 1).then(|| u32::from((byte - 1) / 4))
}

fn a5_distinct_count(bytes: &[u8], at: &mut usize, _owned: bool) -> Option<usize> {
    usize::try_from(compact_int(bytes, at)?).ok()
}

fn a5_array_marker(
    bytes: &[u8],
    at: usize,
    owned: bool,
    degree: u32,
    distinct_count: usize,
) -> Option<usize> {
    match bytes.get(at..at + 2) {
        Some([0x0c, ..]) => Some(at + 1),
        Some([0x0e, ..]) if owned && degree == 1 && distinct_count == 2 => Some(at + 1),
        Some([0x08, 0x05 | 0x09 | 0x0d | 0x11 | 0x15]) => Some(at + 2),
        Some([0x08, code]) if owned && code % 4 == 1 => Some(at + 2),
        _ => None,
    }
}

fn a5_distinct_values(bytes: &[u8], at: &mut usize, count: usize, end: usize) -> Option<Vec<f64>> {
    if count
        .checked_mul(8)
        .and_then(|width| at.checked_add(width))
        .is_none_or(|last| last > end)
    {
        return None;
    }
    let mut values = Vec::new();

    for _ in 0..count {
        let value = f64_le(bytes, *at)?;
        values.push(value.get());
        *at += 8;
    }
    Some(values)
}

fn a5_knots(distinct: &[f64], degree: u32) -> Option<(Vec<f64>, u32)> {
    let (endpoint, interior) = match degree {
        degree if degree > 0 && distinct.len() == 2 => (degree.checked_add(1)?, 1u32),
        1 | 3 if distinct.len() >= 2 => (degree + 1, 1u32),
        5 if distinct.len() >= 2 => (6u32, 3u32),
        _ => return None,
    };
    let mut multiplicities = Vec::new();
    multiplicities.push(endpoint);
    multiplicities.extend(std::iter::repeat_with(|| interior).take(distinct.len() - 2));
    multiplicities.push(endpoint);
    let expanded_count = multiplicities
        .iter()
        .map(|&value| index_from_u32(value))
        .sum::<usize>();
    let count = u32::try_from(expanded_count.checked_sub(index_from_u32(degree) + 1)?).ok()?;
    let mut knots = Vec::new();
    for (&knot, &multiplicity) in distinct.iter().zip(&multiplicities) {
        knots.extend(std::iter::repeat_with(|| knot).take(index_from_u32(multiplicity)));
    }
    Some((knots, count))
}

struct WeightProgram {
    values: Vec<NonZeroReal>,
    inferred: bool,
}

#[cfg(test)]
fn a5_weights(
    bytes: &[u8],
    at: &mut usize,
    rows: usize,
    cols: usize,
    end: usize,
) -> Option<WeightProgram> {
    let start = *at;
    if let Some(program) = a5_weights_rows(bytes, at, rows, cols, end) {
        return Some(program);
    }
    *at = start;
    a5_weights_flat(bytes, at, rows, cols, end)
}

fn a5_weights_direct(
    bytes: &[u8],
    at: &mut usize,
    rows: usize,
    cols: usize,
    end: usize,
) -> Option<WeightProgram> {
    let count = rows.checked_mul(cols)?;
    let mut view = View::over_retained(bytes.get(*at..end)?);
    if count.checked_mul(8)? > view.remaining() {
        return None;
    }
    let mut weights = Vec::new();
    for _ in 0..count {
        let weight = view.f64_le()?;
        if weight <= 0.0 {
            return None;
        }
        weights.push(NonZeroReal::new(weight)?);
    }
    *at = end.checked_sub(view.remaining())?;
    Some(WeightProgram {
        values: weights,
        inferred: false,
    })
}

fn a5_weights_flat(
    bytes: &[u8],
    at: &mut usize,
    rows: usize,
    cols: usize,
    end: usize,
) -> Option<WeightProgram> {
    let count = rows.checked_mul(cols)?;
    let mut view = View::over_retained(bytes.get(*at..end)?);
    if view.u8()? != 0x00 {
        return None;
    }
    if count.checked_mul(8)? > view.remaining() {
        return None;
    }
    let mut weights = Vec::new();
    for _ in 0..count {
        weights.push(NonZeroReal::new(view.f64_le()?)?);
    }
    *at = end.checked_sub(view.remaining())?;
    Some(WeightProgram {
        values: weights,
        inferred: false,
    })
}

fn a5_weights_rows(
    bytes: &[u8],
    at: &mut usize,
    rows: usize,
    cols: usize,
    end: usize,
) -> Option<WeightProgram> {
    use crate::layout::{
        surface_weight_repeat_row_prefix as repeat_row, surface_weight_row_prefix as row_prefix,
        surface_weight_symmetric_03_prefix as symmetric_03,
        surface_weight_symmetric_07_prefix as symmetric_07,
    };

    let _count = rows.checked_mul(cols)?;
    let mut view = View::over_retained(bytes.get(*at..end)?);
    let mut weights = Vec::new();
    let mut row_buf = Vec::new();
    for _ in 0..rows {
        let mut prefix = View::over_retained(view.unread());
        prefix.seek(row_prefix::COMMAND)?;
        let command = prefix.u8()?;
        let row_start = weights.len();
        if command == 0x00 {
            view.u8()?;
            if cols.checked_mul(8)? > view.remaining() {
                return None;
            }
            for _ in 0..cols {
                weights.push(NonZeroReal::new(view.f64_le()?)?);
            }
            continue;
        }
        if command == 0x02 {
            view.u8()?;
            let previous_start = row_start.checked_sub(cols)?;
            for column in 0..cols {
                weights.push(weights[previous_start + column]);
            }
            continue;
        }
        if !matches!(
            command,
            symmetric_03::COMMAND_VALUE | repeat_row::COMMAND_VALUE
        ) {
            return None;
        }
        prefix.seek(row_prefix::MIRROR)?;
        let mirror = prefix.u16_le()?;
        let repeat = if command == repeat_row::COMMAND_VALUE {
            prefix.seek(repeat_row::LEADING_REPEATS)?;
            let repeat = usize::from(prefix.u16_le()?);
            view.take(repeat_row::LEN)?;
            repeat
        } else {
            view.take(row_prefix::LEN)?;
            0
        };
        if repeat >= cols {
            return None;
        }
        let symmetric = command == symmetric_03::COMMAND_VALUE
            && matches!(
                mirror,
                symmetric_03::CONTROL_VALUE | symmetric_07::CONTROL_VALUE
            );
        let half = cols / 2;
        row_buf.clear();
        for _ in 0..cols {
            row_buf.push(NonZeroReal::ONE);
        }
        for k in 0..half {
            let left = if k > 0 && k <= repeat {
                row_buf[0]
            } else {
                NonZeroReal::new(view.f64_le()?)?
            };
            row_buf[k] = left;
            let mirrored = symmetric
                || u32::try_from(k)
                    .ok()
                    .and_then(|shift| mirror.checked_shr(shift))
                    .is_some_and(|bits| bits & 1 != 0);
            let right_col = cols - 1 - k;
            let right = if mirrored {
                left
            } else if right_col <= repeat {
                row_buf[0]
            } else {
                NonZeroReal::new(view.f64_le()?)?
            };
            row_buf[right_col] = right;
        }
        if cols % 2 == 1 {
            row_buf[half] = if half > 0 && half <= repeat {
                row_buf[0]
            } else {
                NonZeroReal::new(view.f64_le()?)?
            };
        }
        weights.extend_from_slice(&row_buf);
    }
    *at = end.checked_sub(view.remaining())?;
    Some(WeightProgram {
        values: weights,
        inferred: false,
    })
}

#[cfg(test)]
mod tests;
