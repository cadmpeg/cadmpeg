// SPDX-License-Identifier: Apache-2.0
//! Edge endpoint stations bound by vertex incidence records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;

use crate::families::consolidated::records::class25::{self, Class25SourceRelation};
use crate::families::parameter_map::{
    constant_shift, interpolated_image, is_identity_map, site_image, AffineMap,
};
use crate::layout::consolidated_vertex_wide_roster as wide_roster;
use crate::nurbs::LaneRefusals;
use crate::wire::bytes::{
    allocation_reference, compact_int, AllocationReference, AllocationReferenceEncoding,
};
use crate::wire::records::{
    owned_pcurve_from_record, ConsolidatedFamily as Family, ConsolidatedRecord,
};

use super::payload;

const STATION_TOLERANCE: f64 = 1.0e-9;

#[derive(Clone, Copy)]
pub(super) struct Domain<'a> {
    pub(super) range: [f64; 2],
    pub(super) knots: Option<(&'a [f64], usize, usize)>,
    pub(super) line: bool,
}

fn wide_roster_reference(bytes: &[u8]) -> Option<AllocationReference> {
    (bytes.len() == wide_roster::LEN
        && bytes[wide_roster::MARKER] == wide_roster::MARKER_VALUE
        && bytes[wide_roster::TERMINAL] == wide_roster::TERMINAL_VALUE)
        .then_some(AllocationReference {
            value: View::u24_le_at(bytes, wide_roster::ORDINAL)?,
            encoding: AllocationReferenceEncoding::TaggedU24,
        })
}

fn plain_roster_reference(bytes: &[u8]) -> Option<AllocationReference> {
    let mut at = 0;
    let reference = allocation_reference(bytes, &mut at)?;
    (bytes.get(at..)? == [0]).then_some(reference)
}

/// The records of one allocation scope and the way their references resolve.
pub(super) struct StationLookup<'a, F> {
    pub(super) bytes: &'a [u8],
    pub(super) records: &'a [ConsolidatedRecord],
    pub(super) resolve: &'a F,
}

/// The knots of a class-`20` curve and the arc numbering of its stations.
struct SplineArcs {
    range: [f64; 2],
    knots: Vec<f64>,
    extrapolation_sites: usize,
}

impl<'a, F: Fn(usize, AllocationReference) -> Option<usize>> StationLookup<'a, F> {
    fn b_payload(&self, index: usize, class: u8) -> Option<&'a [u8]> {
        let record = self.records.get(index)?;
        (record.family() == Family::B && record.class() == class)
            .then(|| payload(self.bytes, record))?
    }

    pub(super) fn parameter(
        &self,
        [vertex, curve]: [usize; 2],
        domain: Domain<'_>,
        refusal: &mut LaneRefusals,
    ) -> Option<f64> {
        let reference = plain_roster_reference(self.b_payload(vertex, 0x5d)?)?;
        self.roster_parameter([vertex, curve], reference, domain, refusal)
    }

    pub(super) fn wide_parameter(
        &self,
        [vertex, curve]: [usize; 2],
        domain: Domain<'_>,
        refusal: &mut LaneRefusals,
    ) -> Option<f64> {
        let reference = wide_roster_reference(self.b_payload(vertex, 0x5d)?)?;
        self.roster_parameter([vertex, curve], reference, domain, refusal)
            .filter(|t| {
                let [lo, hi] = domain.range;
                (lo.min(hi)..=lo.max(hi)).contains(t)
            })
    }

    fn roster_parameter(
        &self,
        [vertex, curve]: [usize; 2],
        reference: AllocationReference,
        domain: Domain<'_>,
        refusal: &mut LaneRefusals,
    ) -> Option<f64> {
        let roster = (self.resolve)(vertex, reference)?;
        let roster_bytes = self.b_payload(roster, 0x05)?;
        let count = roster_bytes.first()?.checked_sub(0x80)?;
        let mut at = 1;
        let mut found: Option<f64> = None;
        for _ in 0..count {
            let incidence = (self.resolve)(roster, allocation_reference(roster_bytes, &mut at)?)?;
            if let Some((t, _)) = self.edge_station(incidence, curve, domain, refusal) {
                if found.is_some_and(|prior| (prior - t).abs() > STATION_TOLERANCE) {
                    return None;
                }
                found = Some(t);
            }
        }
        (at == roster_bytes.len()).then_some(found).flatten()
    }

    pub(super) fn edge_station(
        &self,
        incidence: usize,
        curve: usize,
        domain: Domain<'_>,
        refusal: &mut LaneRefusals,
    ) -> Option<(f64, bool)> {
        let bytes = self.b_payload(incidence, 0x06)?;
        incidence_parameter(bytes, incidence, curve, domain, self.resolve, refusal)
    }

    fn mapping(&self, index: usize) -> Option<class25::Class25ParameterMap> {
        let record = self.records.get(index)?;
        let bytes = payload(self.bytes, record)?;
        match (record.family(), record.class()) {
            (Family::A | Family::B, 0x23..=0x25) => class25::parse(bytes),
            _ => None,
        }
    }

    fn operands(&self, mapping: &class25::Class25ParameterMap, index: usize) -> Option<[usize; 2]> {
        Some([
            (self.resolve)(index, mapping.target_operand)?,
            (self.resolve)(index, mapping.source_operand)?,
        ])
    }

    fn spline_arcs(&self, record: &ConsolidatedRecord) -> Option<SplineArcs> {
        let spline = owned_pcurve_from_record(self.bytes, record)?;
        let knots = spline.sites.iter().map(|site| site.knot.get());
        let knots = knots.collect::<Vec<_>>();
        Some(SplineArcs {
            range: spline.range.endpoints(),
            extrapolation_sites: leading_extrapolation_sites(&knots, spline.extrapolation_sites),
            knots,
        })
    }

    pub(super) fn mapped_range(&self, map: usize, curve: usize) -> Option<([f64; 2], bool)> {
        let mapping = self.mapping(map)?;
        let affine = matches!(mapping.source, Class25SourceRelation::Affine { .. });
        let source = mapping.source.range()?;
        let [first, second] = self.operands(&mapping, map)?;
        match (first == curve, second == curve) {
            (true, false) => Some((mapping.target_range.endpoints(), affine)),
            (false, true) => Some((source.endpoints(), affine)),
            _ => None,
        }
    }

    pub(super) fn mapped_fit_tolerance(&self, map: usize, curve: usize) -> Option<f64> {
        let mapping = self.mapping(map)?;
        let [first, second] = self.operands(&mapping, map)?;
        if first == second || (first != curve && second != curve) {
            return None;
        }
        if matches!(mapping.source, Class25SourceRelation::Absent) {
            return None;
        }
        match mapping.accuracy {
            class25::Class25Accuracy::Fitted { fit_tolerance, .. } => Some(fit_tolerance.get()),
            class25::Class25Accuracy::Elided { .. } => None,
        }
    }

    pub(super) fn mapped_station(
        &self,
        [vertex, map, curve, incidence]: [usize; 4],
        allow_spline_companion: bool,
        refusal: &mut LaneRefusals,
    ) -> Option<(f64, bool)> {
        let mapping = self.mapping(map)?;
        let range = mapping.source.range()?;
        let [first, second] = self.operands(&mapping, map)?;
        if first != second && (first == curve || second == curve) {
            if let Some(t) = self
                .map_station(incidence, map, first)
                .filter(|&t| mapping.target_range.lower() <= t && t <= mapping.target_range.upper())
            {
                if first == curve {
                    return Some((t, true));
                }
                if let Some(t) = map_parameter(&mapping.source, fit_tolerance(&mapping), 0, t) {
                    return Some((t, true));
                }
            }
        }
        let (axis, companion, limits) = match (first == curve, second == curve) {
            (true, false) => (1, second, range.endpoints()),
            (false, true) => (0, first, mapping.target_range.endpoints()),
            _ => return None,
        };
        let record = self.records.get(companion)?;
        let arcs;
        let domain = if (record.family(), record.class()) == (Family::B, 0x18) {
            Domain {
                range: limits,
                knots: None,
                line: true,
            }
        } else if allow_spline_companion
            && matches!(record.family(), Family::A | Family::B)
            && record.class() == 0x20
        {
            arcs = self.spline_arcs(record)?;
            let first_arc = spline_first_arc(payload(self.bytes, record)?, &arcs.knots)?;
            Domain {
                range: arcs.range,
                knots: Some((&arcs.knots, first_arc, arcs.extrapolation_sites)),
                line: false,
            }
        } else {
            return None;
        };
        let t = self
            .edge_station(incidence, companion, domain, refusal)
            .map(|(parameter, _)| parameter)
            .or_else(|| self.parameter([vertex, companion], domain, refusal))?;
        if t < limits[0] - STATION_TOLERANCE || t > limits[1] + STATION_TOLERANCE {
            return None;
        }
        map_parameter(&mapping.source, fit_tolerance(&mapping), axis, t).map(|t| (t, false))
    }

    pub(super) fn sampled_line_station(
        &self,
        [map, curve, incidence]: [usize; 3],
        refusal: &mut LaneRefusals,
    ) -> Option<f64> {
        let record = self.records.get(curve)?;
        if (record.family(), record.class()) != (Family::B, 0x18) {
            return None;
        }
        let mapping = self.mapping(map)?;
        let [spline, line] = self.operands(&mapping, map)?;
        if spline == line || line != curve {
            return None;
        }
        let t = self.map_station(incidence, map, spline)?;
        if !(mapping.target_range.lower()..=mapping.target_range.upper()).contains(&t) {
            return None;
        }
        let Class25SourceRelation::Sampled { samples, .. } = &mapping.source else {
            return None;
        };
        let (first, last) = (samples.pairs().next()?, samples.pairs().last()?);
        if !(first[0].min(last[0])..=first[0].max(last[0])).contains(&t) {
            return None;
        }
        let parameter = if is_identity_map(samples.pairs()) {
            t
        } else if let Some(shift) =
            fit_tolerance(&mapping).and_then(|tol| constant_shift(samples.pairs(), tol))
        {
            t + shift
        } else {
            let parameter = interpolated_image(samples.pairs(), t)?;
            refusal.push_sampled_endpoint_station_inferred(
                format_args!("allocation {incidence}"),
                format_args!("allocation {map}"),
                parameter,
            );
            parameter
        };
        Some(parameter)
    }

    fn map_station(&self, incidence: usize, map: usize, chart: usize) -> Option<f64> {
        let raw = self.b_payload(incidence, 0x06)?;
        if raw.first() != Some(&0x82) {
            return None;
        }
        let mut at = 1;
        for _ in 0..2 {
            if (self.resolve)(incidence, allocation_reference(raw, &mut at)?)? != map {
                return None;
            }
        }
        let tail = raw.get(at..)?;
        if tail.len() != 10 || tail[0] != 0x80 || tail[9] % 4 != 1 {
            return None;
        }
        let local = View::f64_le_at(tail, 1)?;
        let record = self.records.get(chart)?;
        let arcs = self.spline_arcs(record)?;
        let first_arc = spline_first_arc(payload(self.bytes, record)?, &arcs.knots)?;
        arc_parameter(
            local,
            tail[9],
            &arcs.knots,
            first_arc,
            arcs.extrapolation_sites,
        )
    }

    pub(super) fn mapped_circle_endpoint(
        &self,
        [station, map, circle]: [usize; 3],
        endpoint: usize,
        range: [f64; 2],
    ) -> Option<f64> {
        let mapping = class25::parse(self.b_payload(map, 0x25)?)?;
        let Class25SourceRelation::Affine {
            range: from,
            scale,
            offset,
        } = mapping.source
        else {
            return None;
        };
        let [target, source] = self.operands(&mapping, map)?;
        if target != circle || mapping.target_range.endpoints() != range {
            return None;
        }
        let station_bytes = self.b_payload(station, 0x06)?;
        let mut at = 1;
        if station_bytes.first() != Some(&0x83)
            || (self.resolve)(station, allocation_reference(station_bytes, &mut at)?)? != map
            || (self.resolve)(station, allocation_reference(station_bytes, &mut at)?)? != source
            || (self.resolve)(station, allocation_reference(station_bytes, &mut at)?)? != circle
        {
            return None;
        }
        let tail = station_bytes.get(at..)?;
        if tail.len() != 9 || !matches!((endpoint, tail[0]), (0, 0x22) | (1, 0x11)) {
            return None;
        }
        let t = View::f64_le_at(tail, 1)?;
        if t < from.lower() - STATION_TOLERANCE || t > from.upper() + STATION_TOLERANCE {
            return None;
        }
        let uv = AffineMap { scale, offset }.image(t);
        (uv.is_finite() && (uv - range[endpoint]).abs() <= STATION_TOLERANCE)
            .then_some(range[endpoint])
    }

    pub(super) fn mapped_spline_parameter(
        &self,
        [vertex, map, curve]: [usize; 3],
        range: [f64; 2],
        refusal: &mut LaneRefusals,
    ) -> Option<f64> {
        let record = self.records.get(map)?;
        if record.family() != Family::B || !matches!(record.class(), 0x23 | 0x25) {
            return None;
        }
        let mapping = class25::parse(payload(self.bytes, record)?)?;
        let Class25SourceRelation::Affine {
            range: from,
            scale,
            offset,
        } = mapping.source
        else {
            return None;
        };
        let [target, source] = self.operands(&mapping, map)?;
        if target != curve || mapping.target_range.endpoints() != range {
            return None;
        }
        let companion = self.records.get(source)?;
        let arcs = self.spline_arcs(companion)?;
        let first_arc = if record.class() == 0x23 && scale.get() == 1.0 && offset.get() == 0.0 {
            spline_first_arc(payload(self.bytes, companion)?, &arcs.knots)?
        } else {
            1
        };
        let domain = Domain {
            range: from.endpoints(),
            knots: Some((&arcs.knots, first_arc, arcs.extrapolation_sites)),
            line: false,
        };
        let t = self.parameter([vertex, source], domain, refusal)?;
        let uv = AffineMap { scale, offset }.image(t);
        (uv.is_finite() && uv >= range[0] - STATION_TOLERANCE && uv <= range[1] + STATION_TOLERANCE)
            .then(|| uv.clamp(range[0], range[1]))
    }
}

fn fit_tolerance(mapping: &class25::Class25ParameterMap) -> Option<f64> {
    match mapping.accuracy {
        class25::Class25Accuracy::Fitted { fit_tolerance, .. } => Some(fit_tolerance.get()),
        class25::Class25Accuracy::Elided { .. } => None,
    }
}

fn map_parameter(
    relation: &Class25SourceRelation,
    fit_tolerance: Option<f64>,
    axis: usize,
    t: f64,
) -> Option<f64> {
    match relation {
        &Class25SourceRelation::Affine { scale, offset, .. } => {
            let map = AffineMap { scale, offset };
            Some(if axis == 0 {
                map.preimage(t)
            } else {
                map.image(t)
            })
        }
        Class25SourceRelation::Sampled { samples, .. } => {
            let other_axis = 1_usize.checked_sub(axis)?;
            let pairs = samples.pairs().map(|pair| [pair[axis], pair[other_axis]]);
            if let Some(image) = site_image(pairs.clone(), t) {
                return Some(image);
            }
            let (first, last) = (pairs.clone().next()?, pairs.clone().last()?);
            if !(first[0].min(last[0])..=first[0].max(last[0])).contains(&t) {
                return None;
            }
            is_identity_map(pairs.clone()).then_some(t).or_else(|| {
                fit_tolerance
                    .and_then(|tol| constant_shift(pairs, tol))
                    .map(|shift| t + shift)
            })
        }
        Class25SourceRelation::Absent => None,
    }
}

pub(super) fn spline_first_arc(bytes: &[u8], knots: &[f64]) -> Option<usize> {
    if !knots.first().is_some_and(|&knot| knot > 0.0) {
        return Some(1);
    }
    let mut at = 0;
    if compact_int(bytes, &mut at).is_some()
        && View::u32_le_at(bytes, at) == Some(5)
        && View::u32_le_at(bytes, at.checked_add(4)?) == u32::try_from(knots.len()).ok()
    {
        return Some(1);
    }
    let mut at = 0;
    for _ in 0..3 {
        compact_int(bytes, &mut at)?;
    }
    Some(match bytes.get(at..at.checked_add(2)?)? {
        [0x08, code] if code % 4 == 3 => usize::from(code / 4).checked_add(2)?,
        _ => 1,
    })
}

pub(super) fn leading_extrapolation_sites(knots: &[f64], encoded: u32) -> usize {
    let count = knots
        .iter()
        .take_while(|&&k| k < -STATION_TOLERANCE)
        .count();
    if u32::try_from(count).ok() == Some(encoded)
        && knots
            .get(count)
            .is_some_and(|k| k.abs() <= STATION_TOLERANCE)
    {
        count
    } else {
        0
    }
}

fn arc_parameter(
    t: f64,
    code: u8,
    knots: &[f64],
    first_arc: usize,
    extrapolation_sites: usize,
) -> Option<f64> {
    let shifted = i64::from(code.checked_sub(1)? / 4)
        .checked_add(1)?
        .checked_add(i64::try_from(extrapolation_sites).ok()?)?
        .checked_sub(i64::try_from(first_arc).ok()?)?;
    let arc = crate::families::knot_lane::arc_start(0, u32::try_from(shifted).ok()?)?;
    parameter_on_arc(t, knots, arc)
}

fn parameter_on_arc(t: f64, knots: &[f64], arc: usize) -> Option<f64> {
    crate::families::knot_lane::arc_local(
        *knots.get(arc)?,
        *knots.get(arc.checked_add(1)?)?,
        t,
        STATION_TOLERANCE,
        true,
    )
}

fn incidence_parameter(
    bytes: &[u8],
    record: usize,
    curve: usize,
    Domain {
        range: [lo, hi],
        knots,
        line,
    }: Domain<'_>,
    resolve: &impl Fn(usize, AllocationReference) -> Option<usize>,
    refusal: &mut LaneRefusals,
) -> Option<(f64, bool)> {
    let count: usize = match bytes.first()? {
        0x82 => 2,
        0x83 => 3,
        0x84 => 4,
        _ => return None,
    };
    let mut at = 1;
    let mut lane = None;
    for index in 0..count {
        if resolve(record, allocation_reference(bytes, &mut at)?)? == curve
            && lane.replace(index).is_some()
        {
            return None;
        }
    }
    let lane = lane?;
    let tail = bytes.get(at..)?;
    let scalar = |at: usize, tagged: bool| {
        let t = View::f64_le_at(tail, at)?;
        let tag = tagged
            .then(|| at.checked_add(8).and_then(|start| tail.get(start..)))
            .flatten();
        match (knots, tag) {
            (Some((knots, first_arc, extrapolation_sites)), Some([1, ..]))
                if extrapolation_sites >= first_arc =>
            {
                arc_parameter(t, 1, knots, first_arc, extrapolation_sites)
            }
            (Some((knots, _, _)), Some([0x04, code, ..])) => {
                parameter_on_arc(t, knots, usize::from(code.checked_sub(0x44)?))
            }
            (Some((knots, first_arc, extrapolation_sites)), Some([code, ..])) if *code > 1 => {
                arc_parameter(t, *code, knots, first_arc, extrapolation_sites)
            }
            _ => Some(t),
        }
    };
    let [min, max] = if let Some((knots, _, _)) = knots {
        [*knots.first()?, *knots.last()?]
    } else {
        [lo.min(hi), lo.max(hi)]
    };
    let valid = |t: f64| {
        t.is_finite() && (line || (t >= min - STATION_TOLERANCE && t <= max + STATION_TOLERANCE))
    };
    if Some(tail.len()) == count.checked_mul(12) {
        let base = lane.checked_mul(12)?;
        let local = View::f64_le_at(tail, base)?;
        let arc = usize::try_from(View::u32_le_at(tail, base.checked_add(8)?)?).ok()?;
        let t = if let Some((knots, first_arc, extrapolation_sites)) = knots {
            let span = arc
                .checked_add(extrapolation_sites)?
                .checked_sub(first_arc)?;
            parameter_on_arc(local, knots, span)?
        } else {
            (arc == 1).then_some(local)?
        };
        if !valid(t) {
            return None;
        }
        return Some((if line { t } else { t.clamp(min, max) }, knots.is_some()));
    }
    let decode_count3_bitfield = |code: u8, lane: usize, tail: &[u8]| -> Option<f64> {
        let elided_lane0 = code & 0xc0 == 0x80;
        if !elided_lane0 && (code & 0xc0 != 0) {
            return None;
        }
        let flags = if elided_lane0 {
            if lane == 0 {
                return None;
            }
            [3_u8, code.checked_shr(2)? & 3, code & 3]
        } else {
            [code.checked_shr(4)? & 3, code.checked_shr(2)? & 3, code & 3]
        };
        let active_start = usize::from(elided_lane0);
        if flags[active_start..].contains(&3) {
            return None;
        }
        let explicit_count: usize = flags[active_start..]
            .iter()
            .map(|&f| usize::from(f == 0))
            .sum();
        let flag = flags[lane];
        match explicit_count {
            0 => (tail.len() == 1).then_some(if flag == 1 { hi } else { lo }),
            1 => {
                if tail.len() == 11 && tail[9] == 0x04 {
                    return (flag == 0).then(|| scalar(1, true)).flatten();
                }
                let valid_len = tail.len() == 9 || (tail.len() == 10 && tail[9] % 4 == 1);
                if !valid_len {
                    return None;
                }
                match flag {
                    1 => Some(hi),
                    2 => Some(lo),
                    0 => scalar(1, tail.len() > 9),
                    _ => None,
                }
            }
            2 => {
                let slot: usize = flags[active_start..lane]
                    .iter()
                    .map(|&f| usize::from(f == 0))
                    .sum();
                match tail.len() {
                    17 => match flag {
                        1 => Some(hi),
                        2 => Some(lo),
                        0 => scalar(slot.checked_mul(8)?.checked_add(1)?, false),
                        _ => None,
                    },
                    18 if tail[9] % 4 == 1 && (elided_lane0 || tail[17] % 4 != 1) => match flag {
                        1 => Some(hi),
                        2 => Some(lo),
                        0 => scalar(if slot == 0 { 1 } else { 10 }, slot == 0),
                        _ => None,
                    },
                    18 if tail[17] % 4 == 1 && !elided_lane0 => match flag {
                        1 => Some(hi),
                        2 => Some(lo),
                        0 => scalar(if slot == 0 { 1 } else { 9 }, slot == 1),
                        _ => None,
                    },
                    19 if tail[9] % 4 == 1 && tail[18] % 4 == 1 => match flag {
                        1 => Some(hi),
                        2 => Some(lo),
                        0 => scalar(slot.checked_mul(9)?.checked_add(1)?, true),
                        _ => None,
                    },
                    19 if tail[9] == 0x04 => match flag {
                        1 => Some(hi),
                        2 => Some(lo),
                        0 => scalar(if slot == 0 { 1 } else { 11 }, slot == 0),
                        _ => None,
                    },
                    _ => None,
                }
            }
            _ => None,
        }
    };
    let mut inferred = None;
    let t = match (count, lane, tail) {
        (2, 1, [0x84]) => hi,
        (2, 1, [0x88]) => lo,
        (2, 1, [0x80, ..]) if tail.len() == 9 => scalar(1, false)?,
        (2, 1, [0x80, ..]) if tail.len() == 10 && tail[9] % 4 == 1 => scalar(1, true)?,
        (2, 1, [0x80, ..]) if tail.len() == 11 && tail[9] == 0x04 => scalar(1, true)?,
        (2, _, [0, ..]) if tail.len() == 19 && tail[9] == 0x04 => scalar([1, 11][lane], lane == 0)?,
        (2, _, [0, ..]) if tail.len() == 19 && tail[9] % 4 == 1 && tail[18] % 4 == 1 => {
            scalar(lane.checked_mul(9)?.checked_add(1)?, true)?
        }
        (2, _, [0, ..]) if tail.len() == 18 && tail[9] % 4 == 1 => {
            scalar(lane.checked_mul(9)?.checked_add(1)?, lane == 0)?
        }
        (4, 2 | 3, [0x80, ..])
            if tail.len() == 28 && tail[9] % 4 == 1 && tail[18] % 4 == 1 && tail[19] == 0 =>
        {
            scalar(if lane == 2 { 10 } else { 20 }, lane == 2)?
        }
        (4, 2 | 3, [0x80, ..]) if tail.len() == 27 && tail[9] % 4 == 1 && tail[18] == 0 => {
            scalar(lane.checked_sub(1)?.checked_mul(9)?.checked_add(1)?, false)?
        }
        (3, _, [0, ..])
            if tail.len() == 28 && [9, 18, 27].into_iter().all(|i| tail[i] % 4 == 1) =>
        {
            scalar(lane.checked_mul(9)?.checked_add(1)?, true)?
        }
        (3, _, [0, ..]) if tail.len() == 27 && tail[9] % 4 == 1 && tail[26] % 4 == 1 => {
            scalar([1, 10, 18][lane], lane != 1)?
        }
        (3, _, [0, ..]) if tail.len() == 29 && tail[9] == 0x04 && tail[27] == 0x04 => {
            scalar([1, 11, 19][lane], lane != 1)?
        }
        (3, 1 | 2, [0x80, ..]) if tail.len() == 18 => {
            let first_tag = tail[9] % 4 == 1;
            let final_tag = tail[17] % 4 == 1;
            let legacy_layout = first_tag || (line && lane == 2 && tail[9] % 2 == 1);
            let legacy = if legacy_layout {
                scalar(if lane == 1 { 1 } else { 10 }, lane == 1).filter(|&t| valid(t))
            } else {
                None
            };
            let extended = final_tag
                .then(|| scalar(if lane == 1 { 1 } else { 9 }, lane == 2))
                .flatten()
                .filter(|&t| valid(t));
            let t = legacy.or(extended)?;
            if legacy_layout && final_tag {
                inferred = Some(legacy.is_some());
            }
            t
        }
        (3, _, [code, ..]) if *code != 0 => decode_count3_bitfield(*code, lane, tail)?,
        _ => return None,
    };
    if !valid(t) {
        return None;
    }
    if let Some(first_tag) = inferred {
        let reading = if first_tag {
            "first-scalar tag"
        } else {
            "final-scalar tag"
        };
        refusal.push_note(
            crate::loss::CatiaLossCode::TopologyEndpointStationReadingInferred,
            format!(
                "For incidence allocation {record} and curve allocation {curve}, chose the {reading} reading of an ambiguous three-lane endpoint station; native parameter {t}."
            ),
        );
    }
    let arc_station = count == 2
        && knots.is_some()
        && (matches!(tail, [0x80, _, _, _, _, _, _, _, _, code] if *code > 1)
            || matches!(tail, [0x80, _, _, _, _, _, _, _, _, 0x04, _]));
    Some((if line { t } else { t.clamp(min, max) }, arc_station))
}

#[cfg(test)]
mod tests {
    use super::*;

    mod map_identity;

    #[test]
    fn tagged_arc_and_absolute_station_share_a_two_lane_incidence() {
        let mut bytes = vec![0x82, 5, 9, 0];
        bytes.extend_from_slice(&0.25_f64.to_le_bytes());
        bytes.extend_from_slice(&[4, 0x45]);
        bytes.extend_from_slice(&2.25_f64.to_le_bytes());
        let read = |bytes: &[u8], curve| {
            incidence_parameter(
                bytes,
                0,
                curve,
                Domain {
                    range: [0., 4.],
                    knots: Some((&[0., 2., 4.], 1, 0)),
                    line: false,
                },
                &|_, r| usize::try_from(r.value).ok(),
                &mut LaneRefusals::new(),
            )
            .map(|r| r.0)
        };
        assert_eq!(read(&bytes, 1), Some(2.25));
        assert_eq!(read(&bytes, 2), Some(2.25));
        bytes[13] = 0x46;
        assert_eq!(read(&bytes, 1), None);
        bytes.pop();
        assert_eq!(read(&bytes, 2), None);
    }
}
