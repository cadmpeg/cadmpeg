// SPDX-License-Identifier: Apache-2.0
//! Decode selected native wire bodies (`b2 13 5b` -> `b2 03 5c` -> `b2 03 5e`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point3;

use crate::families::b2::records::owned_edge_nodes;
use crate::families::spline_record::space_spline;
use crate::wire::bytes::{allocation_reference, AllocationReference};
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
    refusal: &mut crate::nurbs::LaneRefusals,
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
        let marker = *wire_bytes.first()?;
        let edge_count = usize::from(marker.checked_sub(0x80)?);
        if edge_count == 0 {
            return None;
        }
        let mut at = 1_usize;
        let mut edge_refs = Vec::new();
        for _ in 0..edge_count {
            edge_refs.push(allocation_reference(wire_bytes, &mut at)?);
        }
        if *wire_bytes.get(at)? != marker {
            return None;
        }
        at = at.checked_add(1)?;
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
            let curve = decode_edge_curve(
                bytes,
                records,
                curve_map_index,
                &resolve,
                &physical,
                refusal,
            )?;
            let [lo, hi] = curve.full_knot_endpoints();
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
    physical: &impl Fn(usize) -> Option<usize>,
    refusal: &mut crate::nurbs::LaneRefusals,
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
    if curve_frame.class() != 0x16 {
        return None;
    }
    let spline = space_spline(payload(bytes, curve_frame)?)?.ok()?;
    if spline.inferred_degree.is_some() {
        if let Some(offset) = physical(curve_frame.byte_offset()) {
            refusal.push_nurbs_interiors_inferred(offset, [spline.inferred_degree, None]);
        }
    }
    let curve = spline.nurbs;
    let [lo, hi] = curve.full_knot_endpoints();
    if !near(lo, limit_lo) || !near(hi, limit_hi) {
        return None;
    }
    Some(curve)
}
