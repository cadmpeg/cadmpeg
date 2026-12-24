// SPDX-License-Identifier: Apache-2.0
//! Decode selected native wire bodies (`b2 13 5b` -> `b2 03 5c` -> `b2 03 5e`).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::PositiveReal;

use crate::families::b2::records::owned_edge_nodes;
use crate::wire::bytes::{
    allocation_reference, compact_int, f64_le, f64_point, AllocationReference,
};
use crate::wire::records::{
    ConsolidatedFamily as Family, ConsolidatedFrameFlag as Flag, ConsolidatedRecord,
};

use super::{curve_point, near, payload, GAP_MM};

pub(super) struct WireEdge {
    pub(super) edge: usize,
    pub(super) vertices: [(usize, Point3); 2],
    pub(super) curve: NurbsCurve,
}

pub(super) struct WireBody {
    pub(super) root: usize,
    pub(super) source: usize,
    pub(super) edges: Vec<WireEdge>,
}

#[derive(Clone, Copy)]
pub(super) struct WireRoot {
    pub(super) group_index: usize,
    pub(super) source: usize,
    pub(super) physical: usize,
}

pub(super) fn decode_body(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
    root: WireRoot,
    domain_slots: &[usize],
    resolve: impl Fn(usize, AllocationReference, bool) -> Option<usize>,
    physical: impl Fn(usize) -> Option<usize>,
) -> Option<WireBody> {
    if domain_slots.is_empty() {
        return None;
    }
    let mut edges = Vec::new();
    let mut vertex_sites = BTreeMap::<usize, Point3>::new();
    for &slot in domain_slots {
        let wire_ref = AllocationReference {
            value: u32::try_from(slot).ok()?,
            encoding: crate::wire::bytes::AllocationReferenceEncoding::OwnedChild,
        };
        let wire_index = resolve(root.group_index, wire_ref, true)?;
        let wire_frame = records.get(wire_index)?;
        if wire_frame.family() != Family::B
            || wire_frame.flag() != Flag::Flag03
            || wire_frame.class() != 0x5c
        {
            return None;
        }
        let wire_bytes = payload(bytes, wire_frame)?;
        let edge_count = usize::from(wire_bytes.first()?.checked_sub(0x80)?);
        if edge_count == 0 {
            return None;
        }
        let mut at = 1;
        let mut edge_refs = Vec::new();
        for _ in 0..edge_count {
            edge_refs.push(allocation_reference(wire_bytes, &mut at)?);
        }
        if *wire_bytes.get(at)? != u8::try_from(0x80 + edge_count).ok()? {
            return None;
        }
        at += 1;
        let mut tail = View::over_retained(wire_bytes.get(at..)?);
        for _ in 0..edge_count {
            let orient = tail.u16_le()?;
            if !matches!(orient, 1 | 0xffff) {
                return None;
            }
        }
        for _ in 0..edge_count {
            let flag = tail.u16_le()?;
            if flag != 1 {
                return None;
            }
        }
        if tail.take(2)? != [0x05, 0x0d] || !tail.is_empty() {
            return None;
        }
        for edge_ref in edge_refs {
            let edge_index = resolve(wire_index, edge_ref, true)?;
            let edge_frame = records.get(edge_index)?;
            if edge_frame.family() != Family::B
                || edge_frame.flag() != Flag::Flag03
                || edge_frame.class() != 0x5e
            {
                return None;
            }
            let node = owned_edge_nodes(bytes, &records[edge_index..=edge_index]).next()?;
            let curve_map_index = resolve(
                edge_index,
                AllocationReference {
                    value: node.curve_ref,
                    encoding: node.reference_encodings[0],
                },
                true,
            )?;
            let curve = decode_edge_curve(bytes, records, curve_map_index, &resolve)?;
            let [lo, hi] = curve.full_knot_endpoints().endpoints();
            let p_lo = curve_point(&curve, lo)?;
            let p_hi = curve_point(&curve, hi)?;
            let resolve_vertex = |value, encoding| {
                let idx = resolve(edge_index, AllocationReference { value, encoding }, true)?;
                let frame = records.get(idx)?;
                (frame.family() == Family::B && frame.class() == 0x5d)
                    .then(|| physical(frame.byte_offset()))
                    .flatten()
            };
            let v_start = resolve_vertex(node.start_vertex_ref, node.reference_encodings[1])?;
            let v_end = resolve_vertex(node.end_vertex_ref, node.reference_encodings[2])?;
            let vertices = match node.tail {
                0x21 => [(v_start, p_lo), (v_end, p_hi)],
                0x22 => [(v_end, p_lo), (v_start, p_hi)],
                _ => return None,
            };
            for &(vid, point) in &vertices {
                if let Some(&prior) = vertex_sites.get(&vid) {
                    if prior.distance(point) > GAP_MM {
                        return None;
                    }
                } else {
                    vertex_sites.insert(vid, point);
                }
            }
            edges.push(WireEdge {
                edge: physical(edge_frame.byte_offset())?,
                vertices,
                curve,
            });
        }
    }
    if edges.is_empty() {
        return None;
    }
    Some(WireBody {
        root: root.physical,
        source: root.source,
        edges,
    })
}

fn decode_edge_curve(
    bytes: &[u8],
    records: &[ConsolidatedRecord],
    map_index: usize,
    resolve: &impl Fn(usize, AllocationReference, bool) -> Option<usize>,
) -> Option<NurbsCurve> {
    let map_frame = records.get(map_index)?;
    if map_frame.family() != Family::B
        || map_frame.flag() != Flag::Flag03
        || map_frame.class() != 0x24
    {
        return None;
    }
    let map_bytes = payload(bytes, map_frame)?;
    if *map_bytes.first()? != 0x81 {
        return None;
    }
    let mut at = 1;
    let curve_ref = allocation_reference(map_bytes, &mut at)?;
    let mut tail = View::over_retained(map_bytes.get(at..)?);
    if tail.take(2)? != [0x0f, 0x84] {
        return None;
    }
    let limit_lo = tail.f64_le()?;
    let limit_hi = tail.f64_le()?;
    if !tail.is_empty() || !limit_lo.is_finite() || !limit_hi.is_finite() || limit_lo >= limit_hi {
        return None;
    }
    let curve_index = resolve(map_index, curve_ref, false)?;
    let curve_frame = records.get(curve_index)?;
    let curve = decode_spline_curve(bytes, curve_frame)?;
    let [lo, hi] = curve.full_knot_endpoints().endpoints();
    if !near(lo, limit_lo) || !near(hi, limit_hi) {
        return None;
    }
    Some(curve)
}

pub(super) fn decode_spline_curve(bytes: &[u8], frame: &ConsolidatedRecord) -> Option<NurbsCurve> {
    if !matches!(frame.family(), Family::A | Family::B)
        || frame.flag() != Flag::Flag03
        || frame.class() != 0x16
    {
        return None;
    }
    let data = payload(bytes, frame)?;
    let mut at = 0;
    let degree = compact_int(data, &mut at)?;
    let knot_count = usize::try_from(compact_int(data, &mut at)?).ok()?;
    if !(1..=64).contains(&degree) || knot_count < 2 {
        return None;
    }
    let tag = *data.get(at)?;
    at += 1;
    if at.checked_add(knot_count.checked_mul(8)?)? > data.len() {
        return None;
    }
    let mut distinct_knots = Vec::with_capacity(knot_count);
    for _ in 0..knot_count {
        let k = f64_le(data, at)?.get();
        at += 8;
        if distinct_knots.last().is_some_and(|&prev| k <= prev) {
            return None;
        }
        distinct_knots.push(k);
    }
    let mut multiplicities = Vec::new();
    match tag {
        0x04 => {
            if at.checked_add(knot_count)? > data.len() {
                return None;
            }
            for _ in 0..knot_count {
                let m = usize::try_from(compact_int(data, &mut at)?).ok()?;
                if m == 0 || m > usize::try_from(degree).ok()? + 1 {
                    return None;
                }
                multiplicities.push(m);
            }
        }
        0x0c if knot_count == 2 => {
            let clamp = usize::try_from(degree).ok()? + 1;
            multiplicities.push(clamp);
            multiplicities.push(clamp);
        }
        _ => return None,
    }
    let total_knots: usize = multiplicities
        .iter()
        .copied()
        .try_fold(0usize, usize::checked_add)?;
    let degree_usize = usize::try_from(degree).ok()?;
    let control_count = total_knots.checked_sub(degree_usize.checked_add(1)?)?;
    if control_count <= degree_usize {
        return None;
    }
    let rational = compact_int(data, &mut at)?;
    if !matches!(rational, 0 | 1) {
        return None;
    }
    let bytes_per_pole = if rational == 1 { 32 } else { 24 };
    if at.checked_add(control_count.checked_mul(bytes_per_pole)?)? > data.len() {
        return None;
    }
    let mut control_points = Vec::with_capacity(control_count);
    for _ in 0..control_count {
        control_points.push(f64_point(data, at)?.get());
        at += 24;
    }
    let weights = if rational == 1 {
        let mut w = Vec::new();
        for _ in 0..control_count {
            let val = f64_le(data, at)?.get();
            at += 8;
            PositiveReal::new(val)?;
            w.push(val);
        }
        Some(w)
    } else {
        None
    };
    if *data.get(at)? != 0x05 {
        return None;
    }
    at += 1;
    let spans = usize::try_from(compact_int(data, &mut at)?).ok()?;
    if spans != knot_count - 1 {
        return None;
    }
    let mut tail = View::over_retained(data.get(at..)?);
    let _param_lo = tail.f64_le().filter(|v| v.is_finite())?;
    let _param_hi = tail.f64_le().filter(|v| v.is_finite())?;
    let _scale = tail.f64_le().filter(|v| v.is_finite())?;
    let _shift = tail.f64_le().filter(|v| v.is_finite())?;
    if tail.take(2)? != [0x00, 0x07] || !tail.is_empty() {
        return None;
    }
    let mut flat_knots = Vec::new();
    for (k, mult) in distinct_knots.into_iter().zip(multiplicities) {
        for _ in 0..mult {
            flat_knots.push(k);
        }
    }
    NurbsCurve::from_lanes(degree, flat_knots, control_points, weights, false).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::records::parse_consolidated_allocation_record;

    fn build_spline_payload(
        degree: u8,
        knots: &[f64],
        mults: Option<&[u8]>,
        points: &[[f64; 3]],
    ) -> Vec<u8> {
        let mut pl = Vec::new();
        pl.push(degree * 4 + 1);
        pl.push(u8::try_from(knots.len()).expect("knots") * 4 + 1);
        pl.push(if mults.is_some() { 0x04 } else { 0x0c });
        for &k in knots {
            pl.extend(k.to_le_bytes());
        }
        if let Some(mults) = mults {
            for &m in mults {
                pl.push(m * 4 + 1);
            }
        }
        pl.push(0x01); // non-rational
        for pt in points {
            for c in pt {
                pl.extend(c.to_le_bytes());
            }
        }
        pl.push(0x05);
        pl.push(u8::try_from(knots.len() - 1).expect("spans") * 4 + 1);
        for v in [0.0_f64, knots[knots.len() - 1] - knots[0], 1.0, 0.0] {
            pl.extend(v.to_le_bytes());
        }
        pl.extend([0x00, 0x07]);
        pl
    }

    #[test]
    fn decodes_clamped_and_multispan_nonrational_wire_splines() {
        let single = build_spline_payload(
            2,
            &[1.0, 4.0],
            None,
            &[[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]],
        );
        let mut frame_bytes = vec![
            0xb2,
            0x03,
            0x16,
            u8::try_from(single.len()).expect("len"),
            0x05,
        ];
        frame_bytes.extend(&single);
        let frame = parse_consolidated_allocation_record(&frame_bytes, 0, frame_bytes.len())
            .expect("single-span frame");
        let curve = decode_spline_curve(&frame_bytes, &frame).expect("single-span curve");
        assert_eq!(curve.degree(), 2);
        assert_eq!(curve.full_knot_endpoints().endpoints(), [1.0, 4.0]);
        assert_eq!(curve.control_points().len(), 3);

        let mut hostile = vec![0xb2, 0x03, 0x16, 12, 0x05];
        hostile.extend([0x05, 0x08, 0x00, 0x00, 0x00, 0x40, 0x04, 0, 0, 0, 0, 0]);
        let hostile_frame =
            parse_consolidated_allocation_record(&hostile, 0, hostile.len()).expect("hostile");
        assert!(decode_spline_curve(&hostile, &hostile_frame).is_none());

        let multi = build_spline_payload(
            2,
            &[0.0, 2.0, 5.0],
            Some(&[3, 1, 3]),
            &[
                [0.0, 0.0, 0.0],
                [1.0, 1.0, 0.0],
                [2.0, 1.0, 0.0],
                [3.0, 0.0, 0.0],
            ],
        );
        let mut a5_bytes = vec![0xa5, 0x03, 0x16];
        a5_bytes.extend(u32::try_from(multi.len()).expect("len").to_le_bytes());
        a5_bytes.push(0x05);
        a5_bytes.extend(&multi);
        let a5_frame = parse_consolidated_allocation_record(&a5_bytes, 0, a5_bytes.len())
            .expect("multi-span a5 frame");
        let multi_curve = decode_spline_curve(&a5_bytes, &a5_frame).expect("multi-span curve");
        assert_eq!(multi_curve.degree(), 2);
        assert_eq!(multi_curve.full_knot_endpoints().endpoints(), [0.0, 5.0]);
        assert_eq!(multi_curve.control_points().len(), 4);
    }
}
