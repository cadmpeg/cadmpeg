// SPDX-License-Identifier: Apache-2.0
//! End-to-end JT 9 tri-strip shape-LOD mesh decoding on raw byte slices.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::{assemble_f32_le, assemble_u32_le, assemble_u64_le};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteBinary32;

use crate::elements::{
    decode_raw_u32_vec, jt9_topology_packet_frames, parse_jt9_tri_strip_lod_header,
    PREFIX_PACKET_COUNT, SPLIT_PACKET_COUNT,
};
use crate::packet_role::{TopologyContext, TopologyPacketRole};
use crate::packets::{
    decode_int32_cdp2, decode_vertex_colors, decode_vertex_coordinates, decode_vertex_flags,
    decode_vertex_normals, decode_vertex_texture_coordinates, unpack_predictor,
    ArithmeticWorkBound, DecodedVertexArray, Predictor, QuantizedRange,
};
use crate::topology::{self, AttributeMaskLanes, Polygon, SplitLanes};

/// One decoded texture-coordinate channel from a JT 9 tri-strip mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedTextureChannel {
    /// Zero-based texture-coordinate channel index (`0..=7`).
    pub channel: u8,
    /// Four-bit binding nibble from `vertex_bindings`.
    pub binding_nibble: u8,
    /// Per-attribute-record texture coordinate components (`1..=4` components each).
    pub values: Vec<Vec<FiniteBinary32>>,
}

/// Complete decoded geometry and vertex-attribute arrays of one JT 9 tri-strip shape LOD.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedJt9Mesh {
    /// Packed vertex-channel binding mask from the LOD and vertex headers.
    pub vertex_bindings: u64,
    /// Serialized object identifier of the vertex records block.
    pub vertex_records_object_id: u32,
    /// Reconstructed dual-mesh polygons with coordinate and optional attribute indices.
    pub polygons: Vec<Polygon>,
    /// Unique vertex coordinates in the JT file's coordinate unit (metres by default).
    pub points_m: Vec<[FiniteBinary32; 3]>,
    /// Optional per-attribute-record normal vectors.
    pub normals: Option<Vec<[FiniteBinary32; 3]>>,
    /// Optional per-attribute-record RGBA colors.
    pub colors: Option<Vec<[FiniteBinary32; 4]>>,
    /// Optional per-attribute-record texture coordinate channels in ascending channel order.
    pub texture_channels: Vec<DecodedTextureChannel>,
    /// Optional per-attribute-record binary vertex flags.
    pub vertex_flags: Option<Vec<u32>>,
}

/// Decodes a complete JT 9 tri-strip shape-LOD element body into [`DecodedJt9Mesh`].
///
/// Returns `Ok(None)` when the body fails structural or numeric validation
/// (leaving `work_bound.reached()` set if an arithmetic work cap was hit), and
/// `Err(CodecError::ResourceLimit(_))` on session ceiling refusal.
pub fn decode_jt9_tri_strip_mesh(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    lod_body: &[u8],
) -> Result<Option<DecodedJt9Mesh>, CodecError> {
    let Some((
        lod_vertex_bindings,
        _topological_mesh_version,
        vertex_records_object_id,
        _compressed_lod_version,
        representation,
    )) = parse_jt9_tri_strip_lod_header(lod_body)
    else {
        return Ok(None);
    };
    let Some(frames) =
        jt9_topology_packet_frames(ctx, work_bound, representation, lod_vertex_bindings)?
    else {
        return Ok(None);
    };
    let Some(high_degree_lane_count) = frames
        .len()
        .checked_sub(PREFIX_PACKET_COUNT)
        .and_then(|rest| rest.checked_sub(SPLIT_PACKET_COUNT))
    else {
        return Ok(None);
    };
    let roles = TopologyContext::ALL
        .map(TopologyPacketRole::FaceDegrees)
        .into_iter()
        .chain([
            TopologyPacketRole::VertexValences,
            TopologyPacketRole::VertexGroups,
            TopologyPacketRole::VertexFlags,
        ])
        .chain(TopologyContext::ALL.map(TopologyPacketRole::FaceAttributeMasks))
        .chain([
            TopologyPacketRole::FaceAttributeMasks7Next30,
            TopologyPacketRole::FaceAttributeMasks7Upper4,
        ])
        .chain((0..high_degree_lane_count).map(TopologyPacketRole::HighDegreeFaceAttributeMasks))
        .chain([
            TopologyPacketRole::SplitFaceSymbols,
            TopologyPacketRole::SplitFacePositions,
        ]);

    let mut cursor = 0usize;
    let mut degrees: [Vec<i32>; 8] = Default::default();
    let mut valences = Vec::new();
    let mut groups = Vec::new();
    let mut flags = Vec::new();
    let mut small_masks: [Vec<i32>; 8] = Default::default();
    let mut context_7_next_30 = Vec::new();
    let mut context_7_upper_4 = Vec::new();
    let mut large_words = Vec::new();
    let mut split_faces = Vec::new();
    let mut split_positions = Vec::new();

    for (role, (_value_count, codec, byte_len)) in roles.zip(frames) {
        let Some(remaining) = representation.get(cursor..) else {
            return Ok(None);
        };
        let Some((residuals, decoded_len)) =
            (if codec == 0 && matches!(role, TopologyPacketRole::HighDegreeFaceAttributeMasks(0)) {
                decode_raw_u32_vec(remaining)
            } else {
                decode_int32_cdp2(ctx, work_bound, remaining)?
            })
        else {
            return Ok(None);
        };
        if decoded_len != byte_len {
            return Ok(None);
        }
        let predictor = match role {
            TopologyPacketRole::VertexFlags | TopologyPacketRole::SplitFaceSymbols => {
                Predictor::Lag1
            }
            _ => Predictor::Null,
        };
        let values = unpack_predictor(&residuals, predictor);
        match role {
            TopologyPacketRole::FaceDegrees(c) => degrees[usize::from(u8::from(c))] = values,
            TopologyPacketRole::VertexValences => valences = values,
            TopologyPacketRole::VertexGroups => groups = values,
            TopologyPacketRole::VertexFlags => flags = values,
            TopologyPacketRole::FaceAttributeMasks(c) => {
                small_masks[usize::from(u8::from(c))] = values;
            }
            TopologyPacketRole::FaceAttributeMasks7Next30 => context_7_next_30 = values,
            TopologyPacketRole::FaceAttributeMasks7Upper4 => context_7_upper_4 = values,
            TopologyPacketRole::HighDegreeFaceAttributeMasks(_) => large_words.extend(values),
            TopologyPacketRole::SplitFaceSymbols => split_faces = values,
            TopologyPacketRole::SplitFacePositions => split_positions = values,
        }
        let Some(next) = cursor.checked_add(byte_len) else {
            return Ok(None);
        };
        cursor = next;
    }

    // Skip 4-byte composite hash.
    if View::u32_le_at(representation, cursor).is_none() {
        return Ok(None);
    }
    let Some(vertex_header_start) = cursor.checked_add(4) else {
        return Ok(None);
    };
    let Some(required_header_end) = vertex_header_start.checked_add(16) else {
        return Ok(None);
    };
    let Some(required_header) = representation
        .get(vertex_header_start..required_header_end)
        .and_then(|bytes| View::over_retained(bytes).array::<16>())
    else {
        return Ok(None);
    };
    let [bindings_bytes @ .., q0, q1, q2, q3, n0, n1, n2, n3] = required_header;
    let vertex_bindings = assemble_u64_le(bindings_bytes);
    if vertex_bindings != lod_vertex_bindings || q0 > 24 || q1 > 13 || q2 > 24 || q3 > 24 {
        return Ok(None);
    }
    let topological_vertex_count = assemble_u32_le([n0, n1, n2, n3]);
    let (vertex_attribute_count, arrays_offset) = if topological_vertex_count == 0 {
        (0u32, required_header_end)
    } else {
        let Some(attr_count) = View::u32_le_at(representation, required_header_end) else {
            return Ok(None);
        };
        let Some(end) = required_header_end.checked_add(4) else {
            return Ok(None);
        };
        (attr_count, end)
    };
    if i32::try_from(topological_vertex_count).is_err()
        || i32::try_from(vertex_attribute_count).is_err()
    {
        return Ok(None);
    }
    if valences.is_empty() || topological_vertex_count == 0 {
        return Ok(None);
    }

    let degree_slices = [
        degrees[0].as_slice(),
        degrees[1].as_slice(),
        degrees[2].as_slice(),
        degrees[3].as_slice(),
        degrees[4].as_slice(),
        degrees[5].as_slice(),
        degrees[6].as_slice(),
        degrees[7].as_slice(),
    ];
    let mask_slices = [
        small_masks[0].as_slice(),
        small_masks[1].as_slice(),
        small_masks[2].as_slice(),
        small_masks[3].as_slice(),
        small_masks[4].as_slice(),
        small_masks[5].as_slice(),
        small_masks[6].as_slice(),
        small_masks[7].as_slice(),
    ];
    let Some(polygons) = topology::decode(
        ctx,
        degree_slices,
        &valences,
        &groups,
        &flags,
        SplitLanes {
            faces: &split_faces,
            positions: &split_positions,
        },
        AttributeMaskLanes {
            small: mask_slices,
            context_7_next_30: &context_7_next_30,
            context_7_upper_4: &context_7_upper_4,
            large_words: &large_words,
        },
    )?
    else {
        return Ok(None);
    };
    if polygons.iter().any(|polygon| {
        polygon
            .corners
            .iter()
            .any(|&(index, _)| index >= topological_vertex_count)
    }) {
        return Ok(None);
    }

    let arrays = &representation[arrays_offset..];
    let Some(coord_header) = View::over_retained(arrays).array::<32>() else {
        return Ok(None);
    };
    let [u0, u1, u2, u3, component_count, ranges_raw @ ..] = coord_header;
    let unique_vertex_count = assemble_u32_le([u0, u1, u2, u3]);
    if unique_vertex_count != topological_vertex_count || component_count != 3 {
        return Ok(None);
    }
    let mut component_ranges = [QuantizedRange::ZERO; 3];
    let mut component_bits = [0u8; 3];
    for (component, &[m0, m1, m2, m3, x0, x1, x2, x3, bits]) in
        ranges_raw.as_chunks::<9>().0.iter().enumerate()
    {
        let minimum = assemble_f32_le([m0, m1, m2, m3]);
        let maximum = assemble_f32_le([x0, x1, x2, x3]);
        let Some(range) = QuantizedRange::new(minimum, maximum) else {
            return Ok(None);
        };
        if bits > 32 || bits != q0 {
            return Ok(None);
        }
        component_ranges[component] = range;
        component_bits[component] = bits;
    }

    let mut array_cursor = 32usize;
    let Some(DecodedVertexArray {
        values: points_m,
        byte_len: coord_len,
        ..
    }) = decode_vertex_coordinates(
        ctx,
        work_bound,
        arrays.get(array_cursor..).unwrap_or_default(),
        cadmpeg_core::decode::index_from_u32(unique_vertex_count),
        component_ranges,
        component_bits,
    )?
    else {
        return Ok(None);
    };
    let Some(next) = array_cursor.checked_add(coord_len) else {
        return Ok(None);
    };
    array_cursor = next;

    let attr_count = cadmpeg_core::decode::index_from_u32(vertex_attribute_count);

    let normals = if vertex_attribute_count > 0 && vertex_bindings & 0x8 != 0 {
        let Some(DecodedVertexArray {
            values, byte_len, ..
        }) = decode_vertex_normals(
            ctx,
            work_bound,
            arrays.get(array_cursor..).unwrap_or_default(),
            attr_count,
            q1,
        )?
        else {
            return Ok(None);
        };
        let Some(next) = array_cursor.checked_add(byte_len) else {
            return Ok(None);
        };
        array_cursor = next;
        Some(values)
    } else {
        None
    };

    let colors = if vertex_attribute_count > 0 && vertex_bindings & 0x30 != 0 {
        let Some(DecodedVertexArray {
            values, byte_len, ..
        }) = decode_vertex_colors(
            ctx,
            work_bound,
            arrays.get(array_cursor..).unwrap_or_default(),
            attr_count,
            q3,
        )?
        else {
            return Ok(None);
        };
        let Some(next) = array_cursor.checked_add(byte_len) else {
            return Ok(None);
        };
        array_cursor = next;
        Some(values)
    } else {
        None
    };

    let mut texture_channels = Vec::new();
    for (channel, shift) in (0..8_u8).zip([8_u32, 12, 16, 20, 24, 28, 32, 36]) {
        let Some(shifted) = vertex_bindings.checked_shr(shift) else {
            return Ok(None);
        };
        let Ok(nibble) = u8::try_from(shifted & 0xf) else {
            return Ok(None);
        };
        if nibble == 0 {
            continue;
        }
        if vertex_attribute_count == 0 {
            return Ok(None);
        }
        let Some(DecodedVertexArray {
            values, byte_len, ..
        }) = decode_vertex_texture_coordinates(
            ctx,
            work_bound,
            arrays.get(array_cursor..).unwrap_or_default(),
            attr_count,
            q2,
        )?
        else {
            return Ok(None);
        };
        let Some(next) = array_cursor.checked_add(byte_len) else {
            return Ok(None);
        };
        array_cursor = next;
        texture_channels.push(DecodedTextureChannel {
            channel,
            binding_nibble: nibble,
            values,
        });
    }

    let vertex_flags = if vertex_attribute_count > 0 && vertex_bindings & 0x40 != 0 {
        let Some((values, byte_len)) = decode_vertex_flags(
            ctx,
            work_bound,
            arrays.get(array_cursor..).unwrap_or_default(),
            attr_count,
        )?
        else {
            return Ok(None);
        };
        let Some(_next) = array_cursor.checked_add(byte_len) else {
            return Ok(None);
        };
        Some(values)
    } else {
        None
    };

    Ok(Some(DecodedJt9Mesh {
        vertex_bindings,
        vertex_records_object_id,
        polygons,
        points_m,
        normals,
        colors,
        texture_channels,
        vertex_flags,
    }))
}
