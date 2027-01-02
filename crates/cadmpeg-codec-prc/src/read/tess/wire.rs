// SPDX-License-Identifier: Apache-2.0
//! Reader and polyline decoder for `PRC_TYPE_TESS_3D_Wire` (`175`).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::bits::{BitError, BitReader};
use crate::model::common::prc_type;
use crate::model::tess::Tess3dWire;
use crate::read::common::expect_tag;
use crate::read::common::ReadCtx;

use super::plain::{read_content_base_tess_data, read_vertex_colors};

/// Flag on a wire index count word: close the current polyline back to its
/// first point (adding one implicit point for vertex color counts).
pub(crate) const WIRE_FLAG_IS_CLOSING: u32 = 0x1000_0000;
/// Flag on a wire index count word: link the start of this polyline to the end
/// of the preceding polyline.
pub(crate) const WIRE_FLAG_IS_CONTINUOUS: u32 = 0x2000_0000;
/// Mask extracting the vertex index count from a wire header word.
pub(crate) const WIRE_COUNT_MASK: u32 = 0x0FFF_FFFF;

/// Decoded polyline element extracted from a `PRC_TYPE_TESS_3D_Wire`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct WirePolyline {
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) is_closing: bool,
    pub(crate) is_continuous: bool,
    /// Per-point RGB/RGBA colors when the wire carries point colors.
    pub(crate) point_colors: Vec<[u8; 4]>,
    /// Per-segment RGB/RGBA colors when the wire carries segment colors.
    pub(crate) segment_colors: Vec<[u8; 4]>,
}

/// Computes the number of vertex colors expected for a `PRC_TYPE_TESS_3D_Wire`.
pub(crate) fn wire_color_count(
    coord_len: usize,
    wire_indices: &[u32],
    is_segment_color: bool,
    bit_pos: usize,
) -> Result<usize, BitError> {
    if wire_indices.is_empty() {
        let pts = coord_len
            .checked_div(3)
            .ok_or_else(|| BitError::invalid(bit_pos, "wire coordinate division failed"))?;
        return Ok(if is_segment_color {
            pts.checked_sub(1).map_or(0, |v| v)
        } else {
            pts
        });
    }
    let mut total: usize = 0;
    let mut at: usize = 0;
    while at < wire_indices.len() {
        let &head = wire_indices
            .get(at)
            .ok_or_else(|| BitError::invalid(bit_pos, "wire header index out of range"))?;
        let raw_count = usize::try_from(head & WIRE_COUNT_MASK)
            .map_err(|_| BitError::invalid(bit_pos, "wire element count overflows usize"))?;
        let next = at
            .checked_add(1)
            .and_then(|v| v.checked_add(raw_count))
            .ok_or_else(|| BitError::invalid(bit_pos, "wire element offset overflow"))?;
        if next > wire_indices.len() {
            return Err(BitError::invalid(
                bit_pos,
                format!(
                    "wire element overruns wire_indices ({next} > {})",
                    wire_indices.len()
                ),
            ));
        }
        let closing = (head & WIRE_FLAG_IS_CLOSING) != 0;
        let pts = if closing {
            raw_count
                .checked_add(1)
                .ok_or_else(|| BitError::invalid(bit_pos, "wire closing point count overflow"))?
        } else {
            raw_count
        };
        let add = if is_segment_color {
            pts.checked_sub(1).map_or(0, |v| v)
        } else {
            pts
        };
        total = total
            .checked_add(add)
            .ok_or_else(|| BitError::invalid(bit_pos, "wire color count overflow"))?;
        at = next;
    }
    Ok(total)
}

/// Reads one `PRC_TYPE_TESS_3D_Wire` (`175`).
pub(crate) fn read_tess_3d_wire(
    reader: &mut BitReader<'_>,
    ctx: &mut ReadCtx<'_, '_>,
) -> Result<Tess3dWire, BitError> {
    let start = reader.bit_pos();
    expect_tag(reader, prc_type::TESS_3D_WIRE)?;
    let base = read_content_base_tess_data(reader, ctx)?;
    let n_wi = reader.read_length(1)?;
    let mut wire_indices = ctx.alloc_vec(n_wi, "PRC wire indices")?;
    for _ in 0..n_wi {
        wire_indices.push(reader.read_u32()?);
    }
    let has_vertex_colors = reader.read_bool()?;
    let vertex_colors = if has_vertex_colors {
        let saved = reader.bit_pos();
        // discarded-value: peeking past is_rgba to inspect is_segment before rewinding
        let _ = reader.read_bool()?;
        let is_segment = reader.read_bool()?;
        let color_count =
            wire_color_count(base.coordinates.len(), &wire_indices, is_segment, start)?;
        reader.seek(saved)?;
        let (vc, _) = read_vertex_colors(reader, ctx, color_count, true)?;
        Some(vc)
    } else {
        None
    };
    ctx.eval_schema(reader, prc_type::TESS_3D_WIRE)?;
    Ok(Tess3dWire {
        base,
        wire_indices,
        vertex_colors,
    })
}

/// Expands a [`Tess3dWire`] into typed polylines with flags and colors.
pub(crate) fn decode_wire_polylines(wire: &Tess3dWire) -> Result<Vec<WirePolyline>, BitError> {
    let coords = &wire.base.coordinates;
    let point_count = coords.len() / 3;
    let vc = wire.vertex_colors.as_ref().filter(|v| !v.is_optimized);
    let ch: usize = vc.map_or(0, |v| if v.is_rgba { 4 } else { 3 });
    let is_seg = vc.and_then(|v| v.is_segment_color).unwrap_or(false);
    let mut col_cur: usize = 0;

    let mut read_color = |vc_opt: Option<&crate::model::tess::VertexColors>| -> [u8; 4] {
        let Some(colors) = vc_opt else {
            return [255, 255, 255, 255];
        };
        let Some(start) = col_cur.checked_mul(ch) else {
            return [255, 255, 255, 255];
        };
        let Some(slice) = start
            .checked_add(ch)
            .and_then(|end| colors.bytes.get(start..end))
        else {
            return [255, 255, 255, 255];
        };
        col_cur = col_cur.checked_add(1).unwrap_or(col_cur);
        let byte = |at: usize| slice.get(at).copied().unwrap_or(255);
        let alpha = if colors.is_rgba { byte(3) } else { 255 };
        [byte(0), byte(1), byte(2), alpha]
    };

    let mut polylines = Vec::new();
    if wire.wire_indices.is_empty() {
        let mut points = Vec::new();
        points
            .try_reserve_exact(point_count)
            .map_err(|_| BitError::invalid(0, "wire points allocation failed"))?;
        for i in 0..point_count {
            let base = i
                .checked_mul(3)
                .ok_or_else(|| BitError::invalid(0, "wire point offset overflow"))?;
            let x = coords.get(base).copied().unwrap_or(0.0);
            let y = coords
                .get(base.checked_add(1).unwrap_or(0))
                .copied()
                .unwrap_or(0.0);
            let z = coords
                .get(base.checked_add(2).unwrap_or(0))
                .copied()
                .unwrap_or(0.0);
            points.push([x, y, z]);
        }
        let mut point_colors = Vec::new();
        let mut segment_colors = Vec::new();
        if vc.is_some() {
            if is_seg {
                let segs = points.len().checked_sub(1).map_or(0, |v| v);
                for _ in 0..segs {
                    segment_colors.push(read_color(vc));
                }
            } else {
                for _ in 0..points.len() {
                    point_colors.push(read_color(vc));
                }
            }
        }
        polylines.push(WirePolyline {
            points,
            is_closing: false,
            is_continuous: false,
            point_colors,
            segment_colors,
        });
        return Ok(polylines);
    }

    let mut at: usize = 0;
    let mut prev_end: Option<[f64; 3]> = None;
    while at < wire.wire_indices.len() {
        let &head = wire
            .wire_indices
            .get(at)
            .ok_or_else(|| BitError::invalid(0, "wire header out of range"))?;
        at = at
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(0, "wire cursor overflow"))?;
        let count = usize::try_from(head & WIRE_COUNT_MASK)
            .map_err(|_| BitError::invalid(0, "wire element count overflows usize"))?;
        let is_closing = (head & WIRE_FLAG_IS_CLOSING) != 0;
        let is_continuous = (head & WIRE_FLAG_IS_CONTINUOUS) != 0;
        let end = at
            .checked_add(count)
            .ok_or_else(|| BitError::invalid(0, "wire element end overflow"))?;
        let Some(indices) = wire.wire_indices.get(at..end) else {
            return Err(BitError::invalid(0, "wire element overruns wire_indices"));
        };
        at = end;

        let mut points = Vec::new();
        if is_continuous {
            if let Some(last) = prev_end {
                points.push(last);
            }
        }
        for &raw_idx in indices {
            let idx = usize::try_from(raw_idx)
                .map_err(|_| BitError::invalid(0, "wire coordinate index overflows usize"))?;
            if idx % 3 != 0 || idx / 3 >= point_count {
                return Err(BitError::invalid(
                    0,
                    format!(
                        "wire index {raw_idx} out of range for {} doubles",
                        coords.len()
                    ),
                ));
            }
            let x = coords.get(idx).copied().unwrap_or(0.0);
            let y = coords
                .get(idx.checked_add(1).unwrap_or(0))
                .copied()
                .unwrap_or(0.0);
            let z = coords
                .get(idx.checked_add(2).unwrap_or(0))
                .copied()
                .unwrap_or(0.0);
            points.push([x, y, z]);
        }
        if is_closing {
            if let Some(&first) = points.first() {
                points.push(first);
            }
        }
        let color_pts = if is_closing {
            count.checked_add(1).unwrap_or(count)
        } else {
            count
        };
        let mut point_colors = Vec::new();
        let mut segment_colors = Vec::new();
        if vc.is_some() {
            if is_seg {
                let segs = color_pts.checked_sub(1).map_or(0, |v| v);
                for _ in 0..segs {
                    segment_colors.push(read_color(vc));
                }
            } else {
                for _ in 0..color_pts {
                    point_colors.push(read_color(vc));
                }
            }
        }
        if let Some(&last) = points.last() {
            prev_end = Some(last);
        }
        polylines.push(WirePolyline {
            points,
            is_closing,
            is_continuous,
            point_colors,
            segment_colors,
        });
    }
    Ok(polylines)
}
