// SPDX-License-Identifier: Apache-2.0

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use super::knot_lane::A8KnotLane;
use crate::families::knot_lane::{surface_limits_resolve, KnotLane, SplineAxis};
use crate::families::object_frames::{is_child_run, object_stream_frames, ObjectFrame};
use crate::math::distance;
use crate::wire::bytes::{compact_int, f64_le, read_f64_array};
#[cfg(test)]
use crate::wire::records::consolidated_records;
use crate::wire::records::{
    family_frames_from_records, ConsolidatedFamily, ConsolidatedFrame, ConsolidatedRecord,
    LogicalExtents, SourceExtent,
};
use crate::wire::tokens::object_ref;
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::blends::{RollingBallJetDerivative, RollingBallJetSite};
use cadmpeg_ir::geometry::nurbs::NurbsError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector, FiniteVector3, UnitVector3};
use cadmpeg_ir::scalar::{FiniteReal, NonZeroReal};

const EPS_GUIDE_DIRECTION_UNIT: f64 = 1.0e-9;
const EPS_ROLLING_BALL: f64 = 1.0e-9;
pub(in crate::families) const EPS_OWNED_ROLLING_BALL: f64 = 1.0e-5;
const COLLAPSED_RAIL_TOLERANCE_MM: f64 = 0.00005;
const CONSTRUCTION_RAIL_PROJECTION_MM: f64 = 0.000_002;
const COLLAPSED_STATION_CHORD_MM: f64 = 0.01;

/// The parts a refused carrier record is given up as (`catia.md`, Partial
/// decode).
const A5_NURBS_SURFACE_PART: &str = "a5-nurbs-surface";
const A8_NURBS_SURFACE_PART: &str = "a8-nurbs-surface";

#[derive(Debug, Clone)]
pub(crate) struct FreeformSurface {
    pub(in crate::families) pos: usize,
    pub(in crate::families) identity: Option<u32>,
    pub(in crate::families) geometry: NurbsSurface,
}

impl FreeformSurface {
    #[must_use]
    pub(in crate::families) fn object_id(&self) -> Option<u32> {
        self.identity
    }
}

pub(in crate::families) fn a8_child_run_start(data: &[u8], frame: &ObjectFrame) -> Option<usize> {
    let payload_start = frame.payload_start();
    if payload_start < frame.end && is_child_run(data, payload_start, frame.end) {
        return Some(payload_start);
    }
    let layout = (frame.class == 0x34)
        .then(|| scan_a8_surface_layout(data, frame))
        .flatten()?;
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
    let child_start = a8_surface_suffix_start(data, suffix_start, frame.end)?;
    (child_start < frame.end).then_some(child_start)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TailOwner {
    Consolidated,
    Sheet,
    Object,
}

type ExtrapolationDescriptor = (u32, Option<u32>);

struct SurfaceTail {
    parameters: [f64; 8],
    from_first_patch: bool,
    patches: [u32; 4],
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
        .get(layout::FLAGS.checked_add(extra)?..layout::CONTINUATION.checked_add(extra)?)?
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
    let continuation_start = layout::CONTINUATION.checked_add(extra)?;
    let continuation_end = continuation_start.checked_add(continuation_bytes)?;
    let bytes = tail.get(continuation_start..continuation_end)?;
    let mut continuation = Vec::new();
    for index in 0..continuation_bytes / 8 {
        let value = f64_le(bytes, index.checked_mul(8_usize)?)?.get();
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
        patches: controls,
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

fn surface_suffix(bytes: &[u8]) -> Option<([ExtrapolationDescriptor; 2], usize)> {
    let mut at = 0_usize;
    let mut descriptors = [(0, None); 2];
    for descriptor in &mut descriptors {
        let control = compact_int(bytes, &mut at)?;
        let present = View::over_retained(bytes.get(at..)?).u8()?;
        at = at.checked_add(1_usize)?;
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
            && is_child_run(data, tail_end, end)
        {
            return Some(tail_end);
        }
    }
    None
}

fn a8_surface_suffix_start(data: &[u8], at: usize, end: usize) -> Option<usize> {
    if is_child_run(data, at, end) {
        return Some(at);
    }
    a8_inline_surface_tail(data, at, end)
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A8SurfaceHeader {
    pos: usize,
    pub(in crate::families) object_id: u32,
    pub(super) u_degree: u32,
    pub(super) v_degree: u32,
    pub(super) u_knots: A8KnotLane,
    pub(super) v_knots: A8KnotLane,
    rational: bool,
}

impl A8SurfaceHeader {
    fn u_count(&self) -> Option<u32> {
        self.u_knots.pole_count(self.u_degree)
    }

    fn v_count(&self) -> Option<u32> {
        self.v_knots.pole_count(self.v_degree)
    }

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
pub(in crate::families) struct A8Pcurve {
    pub(in crate::families) object_id: u32,
    pub(in crate::families) support_id: u32,
    pub(in crate::families) sites: Vec<A8PcurveSite>,
    pub(in crate::families) range: [FiniteReal; 2],
    pub(in crate::families) origin: usize,
}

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

/// One knot-site value in an `a5 03 32` rolling-ball program.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct RollingBallSite {
    pub(in crate::families) limit1: FinitePoint3,
    pub(in crate::families) limit2: FinitePoint3,
    pub(in crate::families) center: FinitePoint3,
    pub(in crate::families) theta: FiniteReal,
}

impl RollingBallSite {
    pub(in crate::families) fn move_rails(&mut self, radius: f64, tolerance: f64) -> Option<f64> {
        let center = self.center.get();
        let mut largest = 0.0_f64;
        for rail in [&mut self.limit1, &mut self.limit2] {
            let observed = rail.distance(center);
            if observed <= 0.0 || (observed - radius).abs() > tolerance {
                return None;
            }
            if (observed - radius).abs() > 0.5 * EPS_ROLLING_BALL {
                let adjusted = FinitePoint3::new(
                    center.translated(rail.get().vector_from(center), radius / observed),
                )?;
                largest = largest.max(rail.distance(adjusted.get()));
                *rail = adjusted;
            }
        }
        Some(largest)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A5FreeformJet {
    pub(in crate::families) knot: FiniteReal,
    pub(in crate::families) site: RollingBallSite,
    pub(in crate::families) first_derivatives: [FiniteReal; 10],
    pub(in crate::families) second_derivatives: [FiniteReal; 10],
}

#[derive(Debug, Clone)]
pub(in crate::families) struct A5FreeformCurve {
    pub(in crate::families) pos: usize,
    pub(in crate::families) header_token: u32,
    pub(in crate::families) sites: Vec<A5FreeformJet>,
    pub(in crate::families) chart_v_end: f64,
    pub(in crate::families) extended_v_end: Option<f64>,
    pub(in crate::families) has_scalar_map: bool,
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

pub(in crate::families) fn rolling_jet(
    sites: &[A5FreeformJet],
) -> Option<ProceduralSurfaceDefinition> {
    build_rolling_ball_jet(sites.iter().map(|sample| {
        (
            sample.knot,
            A5FreeformCurve::DEGREE + 1,
            &sample.site,
            sample.first_derivatives,
            sample.second_derivatives,
        )
    }))
}

fn build_rolling_ball_jet<'a>(
    sites: impl Iterator<
        Item = (
            FiniteReal,
            u32,
            &'a RollingBallSite,
            [FiniteReal; 10],
            [FiniteReal; 10],
        ),
    >,
) -> Option<ProceduralSurfaceDefinition> {
    let stations: Vec<_> = sites
        .map(|(knot, multiplicity, site, first, second)| {
            cadmpeg_ir::geometry::blends::RollingBallJetStation {
                knot,
                multiplicity,
                site: rolling_ball_jet_site(site, first, second),
            }
        })
        .collect();
    if stations.is_empty() {
        return None;
    }
    cadmpeg_ir::geometry::blends::RollingBallJetStations::from_parts(
        A5FreeformCurve::DEGREE,
        stations,
    )
    .ok()
    .map(ProceduralSurfaceDefinition::RollingBallJet)
}

pub(in crate::families) fn rolling_jet_at_radius(
    mut sites: Vec<A5FreeformJet>,
    radius: f64,
) -> Option<(ProceduralSurfaceDefinition, f64)> {
    let mut max_shift_mm = 0.0_f64;
    for sample in &mut sites {
        let site = &mut sample.site;
        let tolerance = if site.theta.get() == 0.0 {
            COLLAPSED_RAIL_TOLERANCE_MM
        } else {
            radius * EPS_OWNED_ROLLING_BALL
        };
        max_shift_mm = max_shift_mm.max(site.move_rails(radius, tolerance)?);
    }
    Some((rolling_jet(&sites)?, max_shift_mm))
}

pub(in crate::families) fn rolling_ball_limit_curve(
    jet: &A5FreeformCurve,
    second_limit: bool,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Option<NurbsCurve> {
    let offset = usize::from(second_limit).checked_mul(3_usize)?;
    let offset_1 = offset.checked_add(1_usize)?;
    let offset_2 = offset.checked_add(2_usize)?;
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
        first.push([values[offset], values[offset_1], values[offset_2]]);
        let values = FiniteReal::raw_array(sample.second_derivatives);
        second.push([values[offset], values[offset_1], values[offset_2]]);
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

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct GuideCurveSite {
    knot: FiniteReal,
    pub(in crate::families) first_derivative: FiniteVector<6>,
    pub(in crate::families) second_derivative: FiniteVector<6>,
    pub(in crate::families) point: FiniteVector<3>,
    pub(in crate::families) reference_point: FiniteVector<3>,
}

#[derive(Debug, Clone)]
pub(in crate::families) struct A5GuideCurve {
    pub(in crate::families) pos: usize,
    pub(in crate::families) header_token: u32,
    pub(in crate::families) degree: u32,
    pub(in crate::families) sites: Vec<GuideCurveSite>,
}

impl A5GuideCurve {
    const DEGREE: u32 = 5;

    pub(in crate::families) fn knots(&self) -> Vec<f64> {
        self.sites.iter().map(|site| site.knot.get()).collect()
    }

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
    pub(in crate::families) v: [f64; 2],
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
    let mut knots = Vec::new();
    knots.try_reserve_exact(count).ok()?;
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

pub(in crate::families) fn a8_guide_and_limits(
    payload: &[u8],
    pos: usize,
    object_id: u32,
) -> Option<(A5GuideCurve, GuideLimits)> {
    if payload.first() != Some(&0x80) {
        return None;
    }
    let mut at = 1_usize;
    let count = compact_int(payload, &mut at)?;
    let degree = compact_int(payload, &mut at)?;
    at = at.checked_add(2_usize)?;
    if compact_int(payload, &mut at)? != count
        || !(2..=4096).contains(&count)
        || degree != A5GuideCurve::DEGREE
    {
        return None;
    }
    compact_int(payload, &mut at)?;
    let mut knots = Vec::new();
    for _ in 0..count {
        knots.push(f64_le(payload, at)?);
        at = at.checked_add(8_usize)?;
    }
    let mut multiplicities = Vec::new();
    for _ in 0..count {
        multiplicities.push(compact_int(payload, &mut at)?);
    }
    if !crate::nurbs::is_quintic_jet(
        knots.iter().map(|knot| knot.get()),
        &multiplicities,
        false,
        &[1, 3],
    ) {
        return None;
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
    let mut sites = Vec::new();
    sites.try_reserve_exact(count).ok()?;
    let read_block = |view: &mut View<'_>| -> Option<Vec<[FiniteReal; 6]>> {
        let mut rows = Vec::new();
        rows.try_reserve_exact(count).ok()?;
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
        sites.push(guide_curve_site(
            knots[index],
            positions[index],
            first[index],
            second[index],
            unit,
        )?);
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

fn guide_curve_site(
    knot: FiniteReal,
    value: [FiniteReal; 6],
    first_derivative: [FiniteReal; 6],
    second_derivative: [FiniteReal; 6],
    unit: bool,
) -> Option<GuideCurveSite> {
    let direction = [
        value[3].get() - value[0].get(),
        value[4].get() - value[1].get(),
        value[5].get() - value[2].get(),
    ];
    let length = (direction[0].powi(2) + direction[1].powi(2) + direction[2].powi(2)).sqrt();
    if !length.is_finite()
        || length == 0.0
        || (unit && !Vector3::from(direction).is_unit_within(EPS_GUIDE_DIRECTION_UNIT))
    {
        return None;
    }
    Some(GuideCurveSite {
        knot,
        first_derivative: first_derivative.into(),
        second_derivative: second_derivative.into(),
        point: [value[0], value[1], value[2]].into(),
        reference_point: [value[3], value[4], value[5]].into(),
    })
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
    let first_block = at.checked_add(count.checked_mul(8_usize)?)?;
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
        let knot = f64_le(data, knot_start.checked_add(index.checked_mul(8_usize)?)?)?;
        if previous.is_some_and(|value| value >= knot.get()) {
            return None;
        }
        previous = Some(knot.get());
    }
    let mut sites = Vec::new();

    for index in 0..count {
        let offset = index.checked_mul(48_usize)?;
        let (Some(value), Some(first_derivative), Some(second_derivative), Some(knot)) = (
            read_f64_array::<6>(data, first_block.checked_add(offset)?),
            read_f64_array::<6>(data, second_block.checked_add(offset)?),
            read_f64_array::<6>(data, third_block.checked_add(offset)?),
            f64_le(data, knot_start.checked_add(index.checked_mul(8_usize)?)?),
        ) else {
            return None;
        };
        sites.push(guide_curve_site(
            knot,
            value,
            first_derivative,
            second_derivative,
            unit,
        )?);
    }
    Some(A5GuideCurve {
        pos: frame.pos,
        header_token: frame.header_token,
        degree,
        sites,
    })
}

#[derive(Debug, Clone, PartialEq)]
struct A8FreeformJet {
    knot: FiniteReal,
    multiplicity: u32,
    pub(super) site: RollingBallSite,
    first_derivatives: [FiniteReal; 10],
    second_derivatives: [FiniteReal; 10],
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct A8FreeformCurve {
    pub(in crate::families) pos: usize,
    pub(in crate::families) object_id: u32,
    sites: Vec<A8FreeformJet>,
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

    pub(in crate::families) fn charge_assumptions(&self, refusal: &mut crate::nurbs::LaneRefusals) {
        if self.chord_angles > 0 {
            refusal.push_rolling_ball_chord_angles(self.object_id, self.chord_angles);
        }
        if self.wide {
            refusal.push_rolling_ball_wide_form(self.object_id);
        }
    }
}

pub(in crate::families) fn rolling_ball_jet_definition(
    jet: &A8FreeformCurve,
) -> Option<ProceduralSurfaceDefinition> {
    build_rolling_ball_jet(jet.sites.iter().map(|sample| {
        (
            sample.knot,
            sample.multiplicity,
            &sample.site,
            sample.first_derivatives,
            sample.second_derivatives,
        )
    }))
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

pub(in crate::families) fn a8_freeform_curves(
    data: &[u8],
    frames: impl IntoIterator<Item = ObjectFrame>,
) -> Vec<A8FreeformCurve> {
    frames
        .into_iter()
        .filter(|frame| frame.family == 0xa8 && frame.class == 0x32)
        .filter_map(|frame| parse_a8_curve(data, &frame))
        .collect()
}

fn parse_a8_curve(data: &[u8], frame: &ObjectFrame) -> Option<A8FreeformCurve> {
    let compact = A8JetLanes::read(data, frame, false);
    let wide = compact.is_none();
    let lanes = compact.or_else(|| A8JetLanes::read(data, frame, true))?;
    let count = lanes.knots.len();
    let block_bytes = count.checked_mul(80_usize)?;
    let mut sites = Vec::new();
    let mut chord_angles = 0_usize;
    for (index, (knot, multiplicity)) in lanes.knots.into_iter().enumerate() {
        let at = lanes.blocks.checked_add(index.checked_mul(80_usize)?)?;
        let positions = read_f64_array::<10>(data, at)?;
        let site = if let Some(site) = rolling_ball_site(positions, [EPS_ROLLING_BALL; 2]) {
            site
        } else {
            chord_angles = chord_angles.checked_add(1_usize)?;
            collapsed_station(positions, [EPS_ROLLING_BALL; 2])?
        };
        sites.push(A8FreeformJet {
            knot,
            multiplicity,
            site,
            first_derivatives: read_f64_array::<10>(data, at.checked_add(block_bytes)?)?,
            second_derivatives: read_f64_array::<10>(
                data,
                at.checked_add(block_bytes.checked_mul(2_usize)?)?,
            )?,
        });
    }
    Some(A8FreeformCurve {
        pos: frame.start,
        object_id: frame.object_id,
        sites,
        chord_angles,
        wide,
    })
}

struct A8JetLanes {
    knots: Vec<(FiniteReal, u32)>,
    blocks: usize,
}

impl A8JetLanes {
    /// Read the lanes of a record whose integers are compact, or `u32le` when
    /// `wide`.
    fn read(data: &[u8], frame: &ObjectFrame, wide: bool) -> Option<Self> {
        let integer = |at: &mut usize| {
            if !wide {
                return compact_int(data, at);
            }
            let value = View::u32_le_at(data, *at)?;
            *at = at.checked_add(4)?;
            Some(value)
        };
        let mut at = frame.payload_start().checked_add(1)?;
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
            .checked_mul(8_usize.checked_add(multiplicity_bytes)?)?
            .checked_add(block_bytes)?
            .checked_add(tail_bytes)?;
        if at.checked_add(known_bytes)? > frame.end {
            return None;
        }
        let mut distinct = Vec::new();
        for _ in 0..count {
            distinct.push(f64_le(data, at)?);
            at = at.checked_add(8_usize)?;
        }
        let mut multiplicities = Vec::new();
        for _ in 0..count {
            multiplicities.push(integer(&mut at)?);
        }
        crate::nurbs::is_quintic_jet(
            distinct.iter().map(|knot| knot.get()),
            &multiplicities,
            false,
            &[1, 3],
        )
        .then_some(())?;
        let knots = distinct.into_iter().zip(multiplicities).collect();
        (at.checked_add(block_bytes)?.checked_add(tail_bytes)? == frame.end)
            .then_some(Self { knots, blocks: at })
    }
}

pub(in crate::families) fn collapsed_station(
    mut values: [FiniteReal; 10],
    tolerances: [f64; 2],
) -> Option<RollingBallSite> {
    let point = |at: usize| -> Option<FinitePoint3> {
        Some(FinitePoint3::from_coordinates(
            values[at],
            values[at.checked_add(1_usize)?],
            values[at.checked_add(2_usize)?],
        ))
    };
    let [first, second, center] = [point(0)?, point(3)?, point(6)?];
    let chord = distance(first.get(), second.get());
    (values[9].get() == 0.0 && chord <= COLLAPSED_STATION_CHORD_MM).then_some(())?;
    values[9] = FiniteReal::new(opening_angle(center, [first, second])?)?;
    rolling_ball_site(values, tolerances)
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

#[derive(Clone, Copy)]
pub(in crate::families) enum A5RollingCurveMode {
    Extended,
    ConstructionRadius(f64),
}

pub(in crate::families) fn a5_owned_rolling_curve(
    data: &[u8],
    record: &ConsolidatedRecord,
    mode: A5RollingCurveMode,
) -> Option<A5FreeformCurve> {
    let (radius, want_extended) = match mode {
        A5RollingCurveMode::Extended => (None, true),
        A5RollingCurveMode::ConstructionRadius(radius) => (Some(radius), false),
    };
    a5_rolling_curves(data, std::slice::from_ref(record), true, radius)
        .find(|jet| jet.extended_v_end.is_some() == want_extended)
}

pub(in crate::families) fn a5_rolling_curve_from_record_in_sources(
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    record: &ConsolidatedRecord,
    owned: bool,
    construction_radius: Option<f64>,
) -> Option<A5FreeformCurve> {
    if record.family() != ConsolidatedFamily::A || record.class() != 0x32 {
        return None;
    }
    let payload = record.payload_bytes(data, sources)?;
    let check_header = data.get(record.byte_offset()) == Some(&0xa5);
    parse_a5_curve_payload(
        &payload,
        record.byte_offset(),
        record.header_token(),
        check_header,
        owned,
        construction_radius,
    )
}

fn a5_rolling_curves<'a>(
    data: &'a [u8],
    records: &'a [ConsolidatedRecord],
    owned: bool,
    construction_radius: Option<f64>,
) -> impl Iterator<Item = A5FreeformCurve> + 'a {
    family_frames_from_records(records, ConsolidatedFamily::A, 0x32)
        .filter_map(move |frame| parse_a5_curve(data, frame, owned, construction_radius))
}

fn parse_a5_curve(
    data: &[u8],
    frame: ConsolidatedFrame,
    owned: bool,
    construction_radius: Option<f64>,
) -> Option<A5FreeformCurve> {
    let check_header = data.get(frame.pos) == Some(&0xa5);
    parse_a5_curve_payload(
        data.get(frame.payload..frame.end)?,
        frame.pos,
        frame.header_token,
        check_header,
        owned,
        construction_radius,
    )
}

fn parse_a5_curve_payload(
    data: &[u8],
    source_pos: usize,
    header_token: u32,
    check_header: bool,
    owned: bool,
    construction_radius: Option<f64>,
) -> Option<A5FreeformCurve> {
    let pos = source_pos;
    let payload = 0;
    let end = data.len();

    let A5CurveLayout {
        count,
        knot_start,
        block_start,
        block_bytes,
        chart_v_end: (chart_v_end, extended_v_end),
        has_scalar_map,
        tail_flag_inferred,
    } = (|| {
        if check_header {
            let header_byte = u8::try_from(header_token).ok()?;
            a5_int(header_byte)?;
        }
        let mut at = payload;
        let count = usize::try_from(compact_int(data, &mut at)?).ok()?;
        let degree = compact_int(data, &mut at)?;
        if usize::try_from(compact_int(data, &mut at)?).ok()? != count || count < 2 || degree != 5 {
            return None;
        }
        match data.get(at..at.checked_add(2_usize)?) {
            Some([0x0c, _]) => at = at.checked_add(1_usize)?,
            Some([0x08, marker])
                if a5_int(*marker).is_some() || *marker == 0x0f || owned && *marker % 4 == 3 =>
            {
                at = at.checked_add(2_usize)?;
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
            at = at.checked_add(8_usize)?;
        }
        let tail_start = at.checked_add(block_bytes.checked_mul(3)?)?;
        let (chart_v_end, has_scalar_map, tail_flag_inferred) = a5_rolling_ball_tail(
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
            has_scalar_map,
            tail_flag_inferred,
        })
    })()
    .or_else(|| owned.then(|| uncompressed_a5_curve_layout(data, payload, end))?)?;
    let mut sites = Vec::new();
    let mut construction_rail_shift_mm = 0.0_f64;
    let slack = if owned {
        EPS_OWNED_ROLLING_BALL
    } else {
        EPS_ROLLING_BALL
    };

    for index in 0..count {
        let offset = index.checked_mul(80_usize)?;
        let (Some(knot), Some(positions), Some(first_derivatives), Some(second_derivatives)) = (
            f64_le(data, knot_start.checked_add(index.checked_mul(8_usize)?)?),
            read_f64_array::<10>(data, block_start.checked_add(offset)?),
            read_f64_array::<10>(
                data,
                block_start.checked_add(block_bytes)?.checked_add(offset)?,
            ),
            read_f64_array::<10>(
                data,
                block_start
                    .checked_add(block_bytes.checked_mul(2_usize)?)?
                    .checked_add(offset)?,
            ),
        ) else {
            return None;
        };
        let site = if let Some(radius) = construction_radius {
            let (site, shift) = project_rolling_ball_rails(positions, radius)?;
            construction_rail_shift_mm = construction_rail_shift_mm.max(shift);
            site
        } else {
            rolling_ball_site(positions, [slack; 2])?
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
        has_scalar_map,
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
    has_scalar_map: bool,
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
    let mut knots = Vec::new();
    knots.try_reserve_exact(count).ok()?;
    for index in 0..count {
        knots.push(f64_le(data, knot_start.checked_add(index.checked_mul(8_usize)?)?)?.get());
    }
    let first_knot = *knots.first()?;
    let last_knot = *knots.last()?;
    match *data.get(at)? {
        0x01 => {
            if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&knots) {
                return None;
            }
            at = at.checked_add(1)?;
        }
        0x00 => {
            at = at.checked_add(1)?;
            let mult_bytes = count.checked_mul(4)?;
            let mult_end = at.checked_add(mult_bytes)?;
            if mult_end > end {
                return None;
            }
            let mut multiplicities = Vec::new();
            multiplicities.try_reserve_exact(count).ok()?;
            for index in 0..count {
                multiplicities.push(View::u32_le_at(
                    data,
                    at.checked_add(index.checked_mul(4_usize)?)?,
                )?);
            }
            if !crate::nurbs::is_quintic_jet(knots, &multiplicities, false, &[1, 3]) {
                return None;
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
        has_scalar_map: false,
        tail_flag_inferred: false,
    })
}

pub(crate) enum RollingBallTailScalar {
    Absent,
    Explicit { offset: usize, terminal: u32 },
}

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
            let branch_end = prefix::LEN.checked_add(scalar_branch::BRANCH_VALUE.len())?;
            if data.get(prefix::LEN..branch_end) != Some(&scalar_branch::BRANCH_VALUE[..]) {
                return None;
            }
            let offset = branch_end;
            let mut at = offset;
            for _ in 0..lane_words {
                f64_le(data, at)?;
                at = at.checked_add(WORD_BYTES)?;
            }
            let terminal = View::u32_le_at(data, at)?;
            if terminal > 1 {
                return None;
            }
            (
                RollingBallTailScalar::Explicit { offset, terminal },
                at.checked_add(4_usize)?,
            )
        }
        _ => return None,
    };
    let maximal_u = read_f64_array::<2>(data, at)?.map(FiniteReal::get);
    let maximal_u_bits = maximal_u.map(f64::to_bits);
    at = at.checked_add(16_usize)?;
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
        at = at.checked_add(WORD_BYTES)?;
        Some(terminal_bits)
    };
    if (sheet_limits || mapped_sheet) && data.get(at..at.checked_add(2)?) != Some(&[0, 0][..]) {
        return None;
    }
    if sheet_limits || mapped_sheet || data.len() == extended_length {
        at = at.checked_add(2_usize)?;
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

fn a5_rolling_ball_tail(
    data: &[u8],
    count: usize,
    knot_range: [f64; 2],
    owned: bool,
) -> Option<((f64, Option<f64>), bool, bool)> {
    let tail = parse_rolling_ball_tail(data, count, knot_range, owned)?;
    let has_scalar_map = matches!(tail.scalar, RollingBallTailScalar::Explicit { .. });
    Some((
        (tail.v_end, tail.extended_v_end),
        has_scalar_map,
        tail.flag_inferred,
    ))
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
        let proj = axis.scale(radial.dot(axis));
        let transverse = UnitVector3::normalized_by_largest_component(
            cadmpeg_ir::math::Vector3::new(radial.x - proj.x, radial.y - proj.y, radial.z - proj.z),
        )?;
        let (sin, cos) = theta.get().sin_cos();
        let along = axis.scale(cos);
        let across = transverse.as_raw().scale(sin);
        let direction = cadmpeg_ir::math::Vector3::new(
            along.x + across.x,
            along.y + across.y,
            along.z + across.z,
        );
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

fn opening_angle(center: FinitePoint3, rails: [FinitePoint3; 2]) -> Option<f64> {
    let radial = |rail: FinitePoint3| {
        let (direction, _) =
            UnitVector3::normalized_with_length(rail.get().vector_from(center.get()))?;
        Some(*direction.as_raw())
    };
    let [first, second] = rails.map(radial);
    let (first, second) = (first?, second?);
    Some(first.cross(second).norm().atan2(first.dot(second)))
}

pub(in crate::families) fn rolling_ball_site(
    values: [FiniteReal; 10],
    [radius_slack, angle_slack]: [f64; 2],
) -> Option<RollingBallSite> {
    let point = |at: usize| -> Option<FinitePoint3> {
        Some(FinitePoint3::from_coordinates(
            values[at],
            values[at.checked_add(1_usize)?],
            values[at.checked_add(2_usize)?],
        ))
    };
    let [limit1, limit2, center] = [point(0)?, point(3)?, point(6)?];
    let theta = values[9];
    let [radius, other] = [limit1, limit2].map(|rail| distance(center.get(), rail.get()));
    let angle = opening_angle(center, [limit1, limit2])?;
    (radius.is_finite()
        && radius > 0.0
        && other.is_finite()
        && other > 0.0
        && (radius - other).abs() <= radius_slack * radius.max(other)
        && (theta.get() - angle).abs() <= angle_slack)
        .then_some(RollingBallSite {
            limit1,
            limit2,
            center,
            theta,
        })
}

pub(in crate::families) fn object_stream_pcurves(
    data: &[u8],
    frames: impl IntoIterator<Item = ObjectFrame>,
) -> Vec<A8Pcurve> {
    frames
        .into_iter()
        .filter(|frame| frame.class == 0x20)
        .filter_map(|frame| parse_object_stream_pcurve(data, &frame))
        .collect()
}

fn parse_object_stream_pcurve(data: &[u8], frame: &ObjectFrame) -> Option<A8Pcurve> {
    let end = frame.end;
    let parsed = (|| {
        let mut at = frame.payload_start().checked_add(1_usize)?;
        let support_id = object_ref(data, &mut at)?;
        let degree = compact_int(data, &mut at)?;
        at = at.checked_add(2_usize)?;
        data.get(..at)?;
        let count = usize::try_from(compact_int(data, &mut at)?).ok()?;
        let origin = if data.get(at) == Some(&0x08) {
            let origin = u32::from(*data.get(at.checked_add(1_usize)?)?);
            at = at.checked_add(2_usize)?;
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
                *at = at.checked_add(8_usize)?;
            }
            Some(start)
        };
        let knot_start = at;
        let mut knot_values = Vec::new();
        knot_values.try_reserve_exact(count).ok()?;
        for _ in 0..count {
            knot_values.push(f64_le(data, at)?.get());
            at = at.checked_add(8_usize)?;
        }
        let mut multiplicities = Vec::new();
        multiplicities.try_reserve_exact(count).ok()?;
        for _ in 0..count {
            multiplicities.push(compact_int(data, &mut at)?);
        }
        let last_knot = *knot_values.last()?;
        if !crate::nurbs::is_quintic_jet(knot_values, &multiplicities, false, &[3]) {
            return None;
        }
        if usize::try_from(compact_int(data, &mut at)?).ok()? != count {
            return None;
        }
        let mode = *data.get(at)?;
        at = at.checked_add(1_usize)?;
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
        at = at.checked_add(1_usize)?;
        let ddu = scan_finite(&mut at)?;
        let ddv = scan_finite(&mut at)?;
        let range = [f64_le(data, at)?, f64_le(data, at.checked_add(8_usize)?)?];
        let knots = [f64_le(data, knot_start)?.get(), last_knot];
        at = at.checked_add(16_usize)?;
        if data.get(at) != Some(&0x07)
            || mode % 4 != 1
            || !crate::math::range_in_knots(range.map(FiniteReal::get), knots)
            || end != at.checked_add(1_usize)?
        {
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
    let (support_id, _, count, knot_start, array_starts, range, origin) = parsed;
    let mut sites = Vec::new();

    for index in 0..count {
        let offset = index.checked_mul(8_usize)?;
        let knot = f64_le(data, knot_start.checked_add(offset)?)?;
        let mut values = [knot; 6];
        for (slot, start) in values.iter_mut().zip(array_starts) {
            let value = f64_le(data, start.checked_add(offset)?)?;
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
        object_id: frame.object_id,
        support_id,
        sites,
        range,
        origin: usize::try_from(origin).ok()?,
    })
}

pub(crate) fn a8_surfaces(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    a8_surfaces_located(ctx, data, &|offset| offset, refusal)
}

fn a8_surfaces_located(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    physical: &dyn Fn(usize) -> usize,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let mut surfaces = Vec::new();
    for frame in object_stream_frames(data) {
        let Some(parsed) = parse_a8_surface_header(data, &frame) else {
            continue;
        };
        if let Some(surface) =
            a8_surface_from_parsed(ctx, data, parsed, refusal, A8Refusal::GiveUp(physical))?
        {
            surfaces.push(surface);
        }
    }
    Ok(surfaces)
}

pub(in crate::families) fn a8_surfaces_in_sources(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    sources: &[Vec<SourceExtent>],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let mut surfaces = Vec::new();
    for source in sources {
        let extents = LogicalExtents::of_source(source)?;
        let bytes = extents
            .read_all(data)
            .ok_or_else(|| CodecError::malformed("A8 source extent is outside the image"))?;
        let physical = |offset: usize| extents.physical(offset).unwrap_or(offset);
        let decoded = a8_surfaces_located(ctx, &bytes, &physical, refusal)?;
        for mut surface in decoded {
            surface.pos = physical(surface.pos);
            surfaces.push(surface);
        }
    }
    Ok(surfaces)
}

#[cfg(test)]
fn a8_surface_headers(data: &[u8]) -> impl Iterator<Item = A8SurfaceHeader> + '_ {
    object_stream_frames(data).filter_map(move |frame| a8_surface_header(data, &frame))
}

pub(in crate::families) fn a8_surface_header(
    data: &[u8],
    frame: &ObjectFrame,
) -> Option<A8SurfaceHeader> {
    parse_a8_surface_header(data, frame).map(|parsed| parsed.header)
}

pub(in crate::families) fn a8_surface(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    frame: &ObjectFrame,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FreeformSurface>, CodecError> {
    let Some(parsed) = parse_a8_surface_header(data, frame) else {
        return Ok(None);
    };
    a8_surface_from_parsed(ctx, data, parsed, refusal, A8Refusal::Note)
}

#[derive(Clone, Copy)]
pub(in crate::families) enum A5SurfaceScope {
    Standard,
    Owned,
}

/// Decode consolidated `a5 03 34` NURBS surface carriers.  This family uses
/// implicit clamped multiplicities instead of the explicit `a8` vectors.
pub(crate) fn a5_surfaces(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let records = crate::wire::records::consolidated_records_in_image(data)?;
    a5_surfaces_from_records(ctx, data, &records, A5SurfaceScope::Standard, refusal)
}

pub(in crate::families) fn a5_surfaces_from_records(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    records: &[ConsolidatedRecord],
    scope: A5SurfaceScope,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Vec<FreeformSurface>, CodecError> {
    let owned = matches!(scope, A5SurfaceScope::Owned);
    let mut surfaces = Vec::new();
    for frame in family_frames_from_records(records, ConsolidatedFamily::A, 0x34) {
        if let Some(surface) =
            a5_surface_with_offset(ctx, data, frame, frame.pos, refusal, owned, false)?
        {
            surfaces.push(surface);
        }
    }
    Ok(surfaces)
}

pub(in crate::families) fn a5_surface_from_record_in_sources(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    sources: &[Vec<crate::wire::records::SourceExtent>],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FreeformSurface>, CodecError> {
    let packed_only = match (record.family(), record.class()) {
        (ConsolidatedFamily::A, 0x34) => false,
        (ConsolidatedFamily::B, 0x34) => true,
        _ => return Ok(None),
    };
    let Some(payload) =
        record.payload_bytes_charged(ctx, data, sources, "catia_a5_surface_payload")?
    else {
        return Ok(None);
    };
    let source_pos = record.byte_offset();
    let frame = ConsolidatedFrame {
        pos: 0,
        payload: 0,
        end: payload.len(),
        header_token: record.header_token(),
    };
    if !packed_only {
        if let Some(surface) =
            a5_surface_with_offset(ctx, &payload, frame, source_pos, refusal, false, false)?
        {
            return Ok(Some(surface));
        }
    }
    a5_surface_with_offset(ctx, &payload, frame, source_pos, refusal, true, packed_only)
}

pub(in crate::families) fn b2_packed_surface_from_record(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    record: &ConsolidatedRecord,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FreeformSurface>, CodecError> {
    let Some(frame) =
        family_frames_from_records(std::slice::from_ref(record), ConsolidatedFamily::B, 0x34)
            .next()
    else {
        return Ok(None);
    };
    a5_surface_with_offset(ctx, data, frame, frame.pos, refusal, true, true)
}

#[cfg(test)]
fn a5_surface(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    frame: ConsolidatedFrame,
    refusal: &mut crate::nurbs::LaneRefusals,
    owned: bool,
) -> Result<Option<FreeformSurface>, CodecError> {
    a5_surface_with_offset(ctx, data, frame, frame.pos, refusal, owned, false)
}

fn a5_surface_with_offset(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    frame: ConsolidatedFrame,
    source_offset: usize,
    refusal: &mut crate::nurbs::LaneRefusals,
    owned: bool,
    packed_only: bool,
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
    let Some(next) = at.checked_add(1_usize) else {
        return Ok(None);
    };
    at = next;
    let Some(u_distinct_count) = a5_distinct_count(data, &mut at) else {
        return Ok(None);
    };
    let Some(u_leading) = a5_array_marker(data, &mut at, owned, u_degree, u_distinct_count) else {
        return Ok(None);
    };
    let Some(u_distinct) = a5_distinct_values(data, &mut at, u_distinct_count, end) else {
        return Ok(None);
    };
    let Some(v_degree) = data.get(at).and_then(|&byte| a5_int(byte)) else {
        return Ok(None);
    };
    let Some(next) = at.checked_add(1_usize) else {
        return Ok(None);
    };
    at = next;
    let Some(v_distinct_count) = a5_distinct_count(data, &mut at) else {
        return Ok(None);
    };
    let Some(v_leading) = a5_array_marker(data, &mut at, owned, v_degree, v_distinct_count) else {
        return Ok(None);
    };
    let Some(v_distinct) = a5_distinct_values(data, &mut at, v_distinct_count, end) else {
        return Ok(None);
    };
    let Some(&mode) = data.get(at) else {
        return Ok(None);
    };
    if !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&u_distinct)
        || !cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&v_distinct)
    {
        return Ok(None);
    }
    let axis = |degree, knots, first_active| {
        SplineAxis::with_implied_multiplicities(
            degree,
            KnotLane {
                knots,
                first_active,
            },
        )
    };
    let (Some(u_axis), Some(v_axis)) = (
        axis(u_degree, u_distinct, u_leading),
        axis(v_degree, v_distinct, v_leading),
    ) else {
        return Ok(None);
    };
    let (u_count, v_count) = (u_axis.pole_count, v_axis.pole_count);
    if packed_only && matches!(mode, 0x01 | 0x05) {
        return Ok(None);
    }
    if !matches!(mode, 0x01 | 0x05) {
        return a5_packed_surface(
            ctx,
            data,
            PackedA5Header {
                pos,
                at,
                end,
                source_offset,
                u_degree,
                v_degree,
                u_axis,
                v_axis,
            },
            refusal,
        );
    }
    let Some(next) = at.checked_add(1_usize) else {
        return Ok(None);
    };
    at = next;
    let Some(poles) = crate::nurbs_surface_control_count(u_count, v_count) else {
        return Ok(None);
    };
    let Some(end_poles) = poles
        .checked_mul(24)
        .and_then(|bytes| at.checked_add(bytes))
    else {
        return Ok(None);
    };
    if end_poles > end {
        return Ok(None);
    }
    let Some(mut pole_view) = View::over_retained(data).child(at, end_poles) else {
        return Ok(None);
    };
    let Some(control_points) =
        crate::nurbs::read_surface_poles(ctx, &mut pole_view, poles, "catia_a5_nurbs_poles")?
    else {
        return Ok(None);
    };
    at = end_poles;
    let (weights, inferred_weights, unmarked_weights, tail) = match mode {
        0x01 => {
            let Some(tail) = surface_tail(data, at, end, owner) else {
                return Ok(None);
            };
            (None, false, false, tail)
        }
        0x05 => {
            let start = at;
            let mut decoded = None;
            for (flat_mode, unmarked) in [
                (None, false),
                (Some(FlatWeights::Marked), false),
                (Some(FlatWeights::UnmarkedPositive), true),
            ] {
                let mut try_at = start;
                let weights = match flat_mode {
                    None => a5_weights_rows(ctx, data, &mut try_at, u_count, v_count, end)?,
                    Some(flat) => {
                        a5_weights_flat(ctx, data, &mut try_at, u_count, v_count, end, flat)?
                    }
                };
                if let Some((weights, tail)) =
                    weights.and_then(|w| Some((w, surface_tail(data, try_at, end, owner)?)))
                {
                    decoded = Some((weights, tail, unmarked));
                    break;
                }
            }
            let Some((weights, tail, unmarked)) = decoded else {
                if let Some(frame_bytes) = data.get(source_offset..end) {
                    refusal.give_up(
                        crate::nurbs::SourceFrame {
                            kind: A5_NURBS_SURFACE_PART,
                            offset: source_offset,
                            bytes: frame_bytes,
                        },
                        cadmpeg_ir::unknown::part::Cause::Unreadable,
                        crate::loss::CatiaLossCode::GeometryAnalyticPayloadInvalid.note(format!(
                            "A CATIA carrier record states lanes the reader cannot lower: a5 NURBS surface record at byte {source_offset} states a weight program that fails row, flat, and direct decoding (including non-positive weights)"
                        )),
                    );
                }
                return Ok(None);
            };
            let inferred = weights.inferred;
            (Some(weights.values), inferred, unmarked, tail)
        }
        _ => return Ok(None),
    };
    let parameters = tail.parameters;
    let limits_resolve =
        surface_limits_resolve([&u_axis.lane, &v_axis.lane], tail.patches, &parameters);
    let Some(frame_bytes) = data.get(pos..end) else {
        return Ok(None);
    };
    let geometry = crate::nurbs::assemble_nurbs_surface(
        [
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(u_degree, u_axis.knots, false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(v_degree, v_axis.knots, false),
        ],
        v_count,
        (
            control_points,
            weights.map(crate::nurbs::SurfaceWeights::Checked),
        ),
        "a5 surface",
        refusal,
        &format_args!("a5 NURBS surface record at byte {source_offset}"),
        Some(crate::nurbs::SourceFrame {
            kind: A5_NURBS_SURFACE_PART,
            offset: source_offset,
            bytes: frame_bytes,
        }),
    )?;
    if geometry.is_some() {
        refusal.push_nurbs_interiors_inferred(
            source_offset,
            [u_axis.inferred_degree, v_axis.inferred_degree],
        );
    }
    if geometry.is_some() && !limits_resolve {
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

struct PackedA5Header {
    pos: usize,
    at: usize,
    end: usize,
    source_offset: usize,
    u_degree: u32,
    v_degree: u32,
    u_axis: SplineAxis,
    v_axis: SplineAxis,
}

struct MsbWordBitReader<'a> {
    view: View<'a>,
    word: u64,
    bits_left: u8,
}

impl<'a> MsbWordBitReader<'a> {
    fn new(view: View<'a>) -> Self {
        Self {
            view,
            word: 0,
            bits_left: 0,
        }
    }

    fn read_bits(&mut self, count: u8) -> Option<u64> {
        if count == 0 || count > 64 {
            return None;
        }
        let mut remaining = count;
        let mut out = 0_u64;
        while remaining > 0 {
            if self.bits_left == 0 {
                self.word = self.view.u64_le()?;
                self.bits_left = 64;
            }
            let take = remaining.min(self.bits_left);
            let shift = self.bits_left.checked_sub(take)?;
            let mask = if take == 64 {
                u64::MAX
            } else {
                1_u64.checked_shl(u32::from(take))?.checked_sub(1)?
            };
            let chunk = (self.word >> shift) & mask;
            out = if take == 64 {
                chunk
            } else {
                out.checked_shl(u32::from(take))? | chunk
            };
            let rem_mask = if shift == 0 {
                0
            } else {
                1_u64.checked_shl(u32::from(shift))?.checked_sub(1)?
            };
            self.word &= rem_mask;
            self.bits_left = shift;
            remaining = remaining.checked_sub(take)?;
        }
        Some(out)
    }

    fn finish(self) -> bool {
        self.view.remaining() == 0 && self.word == 0
    }
}

fn parse_packed_a5_tail(
    tail: &[u8],
    u_distinct_len: usize,
    v_distinct_len: usize,
    poles: usize,
) -> Option<(bool, usize)> {
    if tail.first() != Some(&0x36) {
        return None;
    }
    let flags = *tail.get(1)?;
    if (flags & !0x63) != 0 || (flags & 0x02) == 0 {
        return None;
    }
    let non_rational = (flags & 0x01) != 0;
    let has_u = (flags & 0x20) != 0;
    let has_v = (flags & 0x40) != 0;
    if has_u != (u_distinct_len > 2) || has_v != (v_distinct_len > 2) {
        return None;
    }
    let mut at = 2_usize;
    if has_u {
        let count = usize::try_from(compact_int(tail, &mut at)?).ok()?;
        if count != u_distinct_len.checked_sub(1)? {
            return None;
        }
    }
    if has_v {
        let count = usize::try_from(compact_int(tail, &mut at)?).ok()?;
        if count != v_distinct_len.checked_sub(1)? {
            return None;
        }
    }
    let _t1 = f64_le(tail, at)?;
    at = at.checked_add(8)?;
    let _t2 = f64_le(tail, at)?;
    at = at.checked_add(8)?;
    let remaining = tail.len().checked_sub(at)?;
    if non_rational {
        if remaining != 0 {
            return None;
        }
        Some((false, at))
    } else {
        if remaining != poles.checked_mul(8)? {
            return None;
        }
        Some((true, at))
    }
}

fn a5_packed_surface(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    header: PackedA5Header,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FreeformSurface>, CodecError> {
    let PackedA5Header {
        pos,
        at,
        end,
        source_offset,
        u_degree,
        v_degree,
        u_axis,
        v_axis,
    } = header;
    let (u_count, v_count) = (u_axis.pole_count, v_axis.pole_count);
    let Some(poles) = crate::nurbs_surface_control_count(u_count, v_count) else {
        return Ok(None);
    };
    let (Some(len_end), Some(u_minus_1), Some(v_minus_1)) = (
        at.checked_add(4),
        u_count.checked_sub(1),
        v_count.checked_sub(1),
    ) else {
        return Ok(None);
    };
    let Some(block_len_u32) = View::u32_le_at(data, at) else {
        return Ok(None);
    };
    let Ok(block_len) = usize::try_from(block_len_u32) else {
        return Ok(None);
    };
    let Some(block_end) = len_end.checked_add(block_len) else {
        return Ok(None);
    };
    if block_end > end {
        return Ok(None);
    }
    let Some(init_count) = u_count.checked_add(v_count).and_then(|n| n.checked_sub(1)) else {
        return Ok(None);
    };
    let Some(init_bytes) = init_count.checked_mul(24) else {
        return Ok(None);
    };
    let Some(rest_bytes) = block_len.checked_sub(init_bytes) else {
        return Ok(None);
    };
    if !rest_bytes.is_multiple_of(8) {
        return Ok(None);
    }
    let Some(min_bits) = u_minus_1
        .checked_mul(v_minus_1)
        .and_then(|n| n.checked_mul(3))
        .and_then(|n| n.checked_mul(6))
    else {
        return Ok(None);
    };
    let Some(rest_bits) = rest_bytes.checked_mul(8) else {
        return Ok(None);
    };
    if min_bits > rest_bits {
        return Ok(None);
    }
    let Some(tail) = data.get(block_end..end) else {
        return Ok(None);
    };
    let Some((rational, weights_offset)) = parse_packed_a5_tail(
        tail,
        u_axis.lane.knots.len(),
        v_axis.lane.knots.len(),
        poles,
    ) else {
        return Ok(None);
    };
    let Some(init_end) = len_end.checked_add(init_bytes) else {
        return Ok(None);
    };
    let retained = View::over_retained(data);
    let (Some(mut init_view), Some(rest_view)) = (
        retained.child(len_end, init_end),
        retained.child(init_end, block_end),
    ) else {
        return Ok(None);
    };
    let mut grid = ctx.alloc_filled(
        poles,
        Point3::new(0.0, 0.0, 0.0),
        "catia_a5_packed_nurbs_poles",
    )?;
    let read_pt = |view: &mut View<'_>| -> Option<Point3> {
        let (x, y, z) = (view.f64_le()?, view.f64_le()?, view.f64_le()?);
        (x.is_finite() && y.is_finite() && z.is_finite()).then(|| Point3::new(x, y, z))
    };
    let Some(corner) = read_pt(&mut init_view) else {
        return Ok(None);
    };
    let Some(slot0) = grid.get_mut(0) else {
        return Ok(None);
    };
    *slot0 = corner;
    for v in 1..v_count {
        let Some(pt) = read_pt(&mut init_view) else {
            return Ok(None);
        };
        let Some(slot) = grid.get_mut(v) else {
            return Ok(None);
        };
        *slot = pt;
    }
    for u in 1..u_count {
        let Some(pt) = read_pt(&mut init_view) else {
            return Ok(None);
        };
        let Some(idx) = u.checked_mul(v_count) else {
            return Ok(None);
        };
        let Some(slot) = grid.get_mut(idx) else {
            return Ok(None);
        };
        *slot = pt;
    }
    let mut reader = MsbWordBitReader::new(rest_view);
    for u in 1..u_count {
        let (Some(row), Some(prev_row)) = (
            u.checked_mul(v_count),
            u.checked_sub(1).and_then(|pu| pu.checked_mul(v_count)),
        ) else {
            return Ok(None);
        };
        for v in 1..v_count {
            let Some(pv) = v.checked_sub(1) else {
                return Ok(None);
            };
            let (Some(idx_a), Some(idx_b), Some(idx_c), Some(idx_dst)) = (
                prev_row.checked_add(v),
                row.checked_add(pv),
                prev_row.checked_add(pv),
                row.checked_add(v),
            ) else {
                return Ok(None);
            };
            let (Some(pt_a), Some(pt_b), Some(pt_c)) =
                (grid.get(idx_a), grid.get(idx_b), grid.get(idx_c))
            else {
                return Ok(None);
            };
            let a_vals = [pt_a.x, pt_a.y, pt_a.z];
            let b_vals = [pt_b.x, pt_b.y, pt_b.z];
            let c_vals = [pt_c.x, pt_c.y, pt_c.z];
            let mut out = [0.0_f64; 3];
            for ((slot, &av), (&bv, &cv)) in
                out.iter_mut().zip(&a_vals).zip(b_vals.iter().zip(&c_vals))
            {
                let pred = bv + (av - cv);
                if !pred.is_finite() {
                    return Ok(None);
                }
                let val = if pred.abs() < 1.0 {
                    let Some(raw) = reader.read_bits(64) else {
                        return Ok(None);
                    };
                    f64::from_bits(raw)
                } else {
                    let Some(k_bits) = reader.read_bits(6) else {
                        return Ok(None);
                    };
                    let Ok(k) = u8::try_from(k_bits) else {
                        return Ok(None);
                    };
                    if k == 0 {
                        pred
                    } else {
                        let Some(field) = reader.read_bits(k) else {
                            return Ok(None);
                        };
                        let Some(km1) = k.checked_sub(1) else {
                            return Ok(None);
                        };
                        let Some(sign_mask) = 1_u64.checked_shl(u32::from(km1)) else {
                            return Ok(None);
                        };
                        let Some(low_mask) = sign_mask.checked_sub(1) else {
                            return Ok(None);
                        };
                        let mag = sign_mask | (field & low_mask);
                        let pb = pred.to_bits();
                        let vb = if (field & sign_mask) != 0 {
                            pb.checked_sub(mag)
                        } else {
                            pb.checked_add(mag)
                        };
                        let Some(vb) = vb else {
                            return Ok(None);
                        };
                        f64::from_bits(vb)
                    }
                };
                if !val.is_finite() {
                    return Ok(None);
                }
                *slot = val;
            }
            let Some(dst) = grid.get_mut(idx_dst) else {
                return Ok(None);
            };
            *dst = Point3::new(out[0], out[1], out[2]);
        }
    }
    if !reader.finish() {
        return Ok(None);
    }
    let weights = if rational {
        let Some(one) = NonZeroReal::new(1.0) else {
            return Ok(None);
        };
        let mut values = ctx.alloc_filled(poles, one, "catia_a5_packed_nurbs_weights")?;
        let Some(w_start) = block_end.checked_add(weights_offset) else {
            return Ok(None);
        };
        let Some(mut w_view) = retained.child(w_start, end) else {
            return Ok(None);
        };
        for slot in &mut values {
            let Some(weight) = w_view.f64_le() else {
                return Ok(None);
            };
            if !weight.is_finite() || weight <= 0.0 {
                return Ok(None);
            }
            let Some(checked) = NonZeroReal::new(weight) else {
                return Ok(None);
            };
            *slot = checked;
        }
        Some(values)
    } else {
        None
    };
    let Some(frame_bytes) = data.get(pos..end) else {
        return Ok(None);
    };
    let geometry = crate::nurbs::assemble_nurbs_surface(
        [
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(u_degree, u_axis.knots, false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(v_degree, v_axis.knots, false),
        ],
        v_count,
        (grid, weights.map(crate::nurbs::SurfaceWeights::Checked)),
        "a5 packed surface",
        refusal,
        &format_args!("a5 packed NURBS surface record at byte {source_offset}"),
        Some(crate::nurbs::SourceFrame {
            kind: A5_NURBS_SURFACE_PART,
            offset: source_offset,
            bytes: frame_bytes,
        }),
    )?;
    if geometry.is_some() {
        refusal.push_nurbs_interiors_inferred(
            source_offset,
            [u_axis.inferred_degree, v_axis.inferred_degree],
        );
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
        *at = at.checked_add(8_usize)?;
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

fn scan_a8_surface_layout(data: &[u8], frame: &ObjectFrame) -> Option<A8SurfaceLayout> {
    let (payload, end) = (frame.payload_start(), frame.end);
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
    at = at.checked_add(1_usize)?;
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
        at = at.checked_add(8_usize)?;
    }
    let mut multiplicities = Vec::new();

    at = layout.multiplicity_start;
    for _ in 0..layout.count {
        let value = compact_int(data, &mut at)?;
        multiplicities.push(value);
    }
    A8KnotLane::try_new(distinct, multiplicities)
}

fn parse_a8_surface_header(data: &[u8], frame: &ObjectFrame) -> Option<ParsedA8SurfaceHeader> {
    let layout = (frame.family == 0xa8 && frame.class == 0x34)
        .then(|| scan_a8_surface_layout(data, frame))
        .flatten()?;
    let u_knots = materialize_a8_lane(data, layout.u)?;
    let v_knots = materialize_a8_lane(data, layout.v)?;
    Some(ParsedA8SurfaceHeader {
        header: A8SurfaceHeader {
            pos: frame.start,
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

#[derive(Clone, Copy)]
enum A8Refusal<'a> {
    GiveUp(&'a dyn Fn(usize) -> usize),
    Note,
}

fn a8_surface_from_parsed(
    ctx: &DecodeContext<'_>,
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
    let Some(end_poles) = poles
        .checked_mul(24)
        .and_then(|bytes| pole_start.checked_add(bytes))
    else {
        return Ok(None);
    };
    if end_poles > end {
        return Ok(None);
    }
    let Some(mut pole_view) = View::over_retained(data).child(pole_start, end_poles) else {
        return Ok(None);
    };
    let Some(control_points) =
        crate::nurbs::read_surface_poles(ctx, &mut pole_view, poles, "catia_a8_nurbs_poles")?
    else {
        return Ok(None);
    };
    pole_start = end_poles;
    let weights = if rational {
        let Some(end_weights) = poles
            .checked_mul(8)
            .and_then(|bytes| pole_start.checked_add(bytes))
        else {
            return Ok(None);
        };
        if end_weights > end {
            return Ok(None);
        }
        let Some(mut weight_view) = View::over_retained(data).child(pole_start, end_weights) else {
            return Ok(None);
        };
        let Some(weights) = crate::nurbs::read_surface_weights(
            ctx,
            &mut weight_view,
            poles,
            "catia_a8_nurbs_weights",
        )?
        else {
            return Ok(None);
        };
        pole_start = end_weights;
        Some(weights)
    } else {
        None
    };
    if data.get(pole_start..end).is_none() {
        return Ok(None);
    }

    let note_at = match on_refusal {
        A8Refusal::GiveUp(physical) => physical(pos),
        A8Refusal::Note => pos,
    };
    let Some(tail_end) = a8_surface_suffix_start(data, pole_start, end) else {
        return Ok(None);
    };
    let tail = surface_tail(data, pole_start, tail_end, TailOwner::Object);
    if let Some(tail) = tail.as_ref().filter(|tail| !tail.from_first_patch) {
        refusal.push_surface_parameters_not_transferred(note_at, tail.parameters);
    }
    let alternate_terminal = tail.is_some_and(|tail| tail.alternate_terminal);
    let Some(frame_bytes) = data.get(pos..end) else {
        return Ok(None);
    };
    let give_up = match on_refusal {
        A8Refusal::GiveUp(_) => Some(crate::nurbs::SourceFrame {
            kind: A8_NURBS_SURFACE_PART,
            offset: note_at,
            bytes: frame_bytes,
        }),
        A8Refusal::Note => None,
    };
    let record = format_args!("a8 NURBS surface record #{object_id} at byte {pos}");
    let geometry = match header.expanded_knots() {
        Ok((u_knots, v_knots)) => crate::nurbs::assemble_nurbs_surface(
            [
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(u_degree, u_knots, false),
                cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(v_degree, v_knots, false),
            ],
            v_count,
            (
                control_points,
                weights.map(crate::nurbs::SurfaceWeights::Raw),
            ),
            "a8 surface",
            refusal,
            &record,
            give_up,
        )?,
        Err(error) => match give_up {
            Some(frame) => crate::nurbs::give_up_refused(Err(error), refusal, record, frame),
            None => crate::nurbs::note_refusal(Err(error), refusal, record),
        },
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

fn consume_array_marker(bytes: &[u8], at: usize) -> Option<usize> {
    if *bytes.get(at)? == 0x08 {
        bytes
            .get(at.checked_add(1_usize)?)
            .and(at.checked_add(2_usize))
    } else {
        at.checked_add(1_usize)
    }
}

fn a5_int(byte: u8) -> Option<u32> {
    (byte % 4 == 1).then(|| byte.checked_sub(1_u8).map(|value| u32::from(value / 4)))?
}

fn a5_distinct_count(bytes: &[u8], at: &mut usize) -> Option<usize> {
    usize::try_from(compact_int(bytes, at)?).ok()
}

/// Read an array marker, and return the count of knots before the first patch.
fn a5_array_marker(
    bytes: &[u8],
    at: &mut usize,
    owned: bool,
    degree: u32,
    distinct_count: usize,
) -> Option<usize> {
    let (width, leading) = match bytes.get(*at..at.checked_add(2_usize)?)? {
        [0x0c, ..] => (1_usize, 0),
        [0x0e, ..] if owned && degree == 1 && distinct_count == 2 => (1_usize, 0),
        &[0x08, code] if code % 4 == 1 && (owned || (0x05..=0x15).contains(&code)) => {
            (2_usize, code / 4)
        }
        _ => return None,
    };
    *at = at.checked_add(width)?;
    Some(usize::from(leading))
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
        *at = at.checked_add(8_usize)?;
    }
    Some(values)
}

struct WeightProgram {
    values: Vec<NonZeroReal>,
    inferred: bool,
}

fn fill_weights(view: &mut View<'_>, dst: &mut [NonZeroReal]) -> Option<()> {
    view.counted(u64_from_index(dst.len()), 8)?;
    for slot in dst {
        *slot = NonZeroReal::new(view.f64_le()?)?;
    }
    Some(())
}

#[cfg(test)]
fn a5_weights(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: &mut usize,
    rows: usize,
    cols: usize,
    end: usize,
) -> Result<Option<WeightProgram>, CodecError> {
    let start = *at;
    if let Some(program) = a5_weights_rows(ctx, bytes, at, rows, cols, end)? {
        return Ok(Some(program));
    }
    *at = start;
    a5_weights_flat(ctx, bytes, at, rows, cols, end, FlatWeights::Marked)
}

#[derive(Clone, Copy)]
enum FlatWeights {
    Marked,
    UnmarkedPositive,
}

fn a5_weights_flat(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: &mut usize,
    rows: usize,
    cols: usize,
    end: usize,
    mode: FlatWeights,
) -> Result<Option<WeightProgram>, CodecError> {
    let Some(mut view) = bytes.get(*at..end).map(View::over_retained) else {
        return Ok(None);
    };
    if matches!(mode, FlatWeights::Marked) && view.u8() != Some(0x00) {
        return Ok(None);
    }
    let Some(count) = crate::nurbs_surface_control_count(rows, cols)
        .filter(|&count| view.counted(u64_from_index(count), 8).is_some())
    else {
        return Ok(None);
    };
    let mut values = ctx.alloc_filled(count, NonZeroReal::ONE, "catia_a5_nurbs_weights")?;
    if fill_weights(&mut view, &mut values).is_none()
        || (matches!(mode, FlatWeights::UnmarkedPositive)
            && values.iter().any(|weight| weight.get() <= 0.0))
    {
        return Ok(None);
    }
    let Some(next) = end.checked_sub(view.remaining()) else {
        return Ok(None);
    };
    *at = next;
    Ok(Some(WeightProgram {
        values,
        inferred: false,
    }))
}

fn a5_weights_rows(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    at: &mut usize,
    rows: usize,
    cols: usize,
    end: usize,
) -> Result<Option<WeightProgram>, CodecError> {
    use crate::layout::{
        surface_weight_repeat_row_prefix as repeat_row, surface_weight_row_prefix as row_prefix,
        surface_weight_symmetric_03_prefix as symmetric_03,
        surface_weight_symmetric_07_prefix as symmetric_07,
    };

    let Some(mut view) = bytes.get(*at..end).map(View::over_retained) else {
        return Ok(None);
    };
    let Some(total) = crate::nurbs_surface_control_count(rows, cols) else {
        return Ok(None);
    };
    if rows > 0 {
        let mut first = View::over_retained(view.unread());
        let first_ok = (|| {
            first.seek(row_prefix::COMMAND)?;
            let command = first.u8()?;
            matches!(
                command,
                0x00 | symmetric_03::COMMAND_VALUE | repeat_row::COMMAND_VALUE
            )
            .then_some(command)
            .filter(|&command| command != 0x00 || first.counted(u64_from_index(cols), 8).is_some())
        })();
        if first_ok.is_none() {
            return Ok(None);
        }
    }
    let mut weights = ctx.alloc_filled(total, NonZeroReal::ONE, "catia_a5_nurbs_weights")?;
    let decode = (|| -> Option<(bool, usize)> {
        let mut inferred = false;
        for row in 0..rows {
            let mut prefix = View::over_retained(view.unread());
            prefix.seek(row_prefix::COMMAND)?;
            let command = prefix.u8()?;
            let row_start = row.checked_mul(cols)?;
            let row_end = row_start.checked_add(cols)?;
            if command == 0x00 {
                view.u8()?;
                fill_weights(&mut view, weights.get_mut(row_start..row_end)?)?;
                continue;
            }
            if command == 0x02 {
                view.u8()?;
                let previous_start = row_start.checked_sub(cols)?;
                weights.copy_within(previous_start..row_start, row_start);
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
            inferred |= !symmetric;
            let half = cols / 2;
            let row_dst = weights.get_mut(row_start..row_end)?;
            for k in 0..half {
                let left = if k > 0 && k <= repeat {
                    *row_dst.first()?
                } else {
                    NonZeroReal::new(view.f64_le()?)?
                };
                *row_dst.get_mut(k)? = left;
                let mirrored = symmetric
                    || u32::try_from(k)
                        .ok()
                        .and_then(|shift| mirror.checked_shr(shift))
                        .is_some_and(|bits| bits & 1 != 0);
                let right_col = cols.checked_sub(1_usize)?.checked_sub(k)?;
                let right = if mirrored {
                    left
                } else if right_col <= repeat {
                    *row_dst.first()?
                } else {
                    NonZeroReal::new(view.f64_le()?)?
                };
                *row_dst.get_mut(right_col)? = right;
            }
            if cols % 2 == 1 {
                let center = if half > 0 && half <= repeat {
                    *row_dst.first()?
                } else {
                    NonZeroReal::new(view.f64_le()?)?
                };
                *row_dst.get_mut(half)? = center;
            }
        }
        Some((inferred, end.checked_sub(view.remaining())?))
    })();
    let Some((inferred, next)) = decode else {
        return Ok(None);
    };
    *at = next;
    Ok(Some(WeightProgram {
        values: weights,
        inferred,
    }))
}

#[cfg(test)]
mod tests;
