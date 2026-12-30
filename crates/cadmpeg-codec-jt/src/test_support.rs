// SPDX-License-Identifier: Apache-2.0
//! Synthetic JT file builders for unit, integration, and golden tests.

use std::io::Write as _;

use cadmpeg_jt::container::ByteOrder;
use cadmpeg_jt::elements::{
    END_OBJECT_TYPE, GEOMETRIC_TRANSFORM_TYPE, GROUP_NODE_TYPE, INSTANCE_NODE_TYPE,
    JT9_SEGMENT_TAIL, LATE_LOADED_PROPERTY_ATOM_TYPE, MATERIAL_ATTRIBUTE_TYPE, PARTITION_NODE_TYPE,
    RANGE_LOD_NODE_TYPE, SHAPE_IMPLEMENTATION_KEY, STRING_PROPERTY_ATOM_TYPE, TRI_STRIP_LOD_TYPE,
    TRI_STRIP_SHAPE_NODE_TYPE,
};
use flate2::write::ZlibEncoder;
use flate2::Compression;

pub(crate) const LSG_GUID: [u8; 16] = [
    0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0xf0, 0x01,
];
pub(crate) const SHAPE_GUID: [u8; 16] = [
    0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0xf0, 0x07,
];
pub(crate) const XT_GUID: [u8; 16] = [
    0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0xf0, 0x11,
];
pub(crate) const PMI_GUID: [u8; 16] = [
    0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0xf0, 0x03,
];

pub(crate) struct RawSegment {
    pub(crate) segment_id: [u8; 16],
    pub(crate) segment_type: u32,
    pub(crate) payload: Vec<u8>,
}

pub(crate) fn zlib_envelope(raw: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(raw).unwrap();
    let compressed = encoder.finish().unwrap();
    let mut out = Vec::with_capacity(9 + compressed.len());
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&u32::try_from(compressed.len() + 1).unwrap().to_le_bytes());
    out.push(2);
    out.extend_from_slice(&compressed);
    out
}

pub(crate) fn lzma_envelope(raw: &[u8]) -> Vec<u8> {
    let mut with_size = Vec::new();
    lzma_rs::lzma_compress(&mut std::io::Cursor::new(raw), &mut with_size).unwrap();
    // Strip the 8-byte unpacked size written by lzma_compress to keep 5-byte props + raw stream.
    let mut compressed = Vec::with_capacity(5 + with_size.len().saturating_sub(13));
    compressed.extend_from_slice(&with_size[..5]);
    compressed.extend_from_slice(&with_size[13..]);
    let mut out = Vec::with_capacity(9 + compressed.len());
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&u32::try_from(compressed.len() + 1).unwrap().to_le_bytes());
    out.push(3);
    out.extend_from_slice(&compressed);
    out
}

pub(crate) fn build_jt_document(
    version: &str,
    byte_order: ByteOrder,
    lsg_id: [u8; 16],
    segments: &[RawSegment],
    toc_at_end: bool,
) -> Vec<u8> {
    let is_v10 = version.contains("10.");
    let header_len = if is_v10 { 109usize } else { 105usize };
    let entry_len = if is_v10 { 32usize } else { 28usize };

    let mut seg_blobs = Vec::with_capacity(segments.len());
    for seg in segments {
        let total_len = u32::try_from(24 + seg.payload.len()).unwrap();
        let mut blob = Vec::with_capacity(24 + seg.payload.len());
        blob.extend_from_slice(&seg.segment_id);
        match byte_order {
            ByteOrder::Little => {
                blob.extend_from_slice(&seg.segment_type.to_le_bytes());
                blob.extend_from_slice(&total_len.to_le_bytes());
            }
            ByteOrder::Big => {
                blob.extend_from_slice(&seg.segment_type.to_be_bytes());
                blob.extend_from_slice(&total_len.to_be_bytes());
            }
        }
        blob.extend_from_slice(&seg.payload);
        seg_blobs.push(blob);
    }

    let toc_len = 4 + segments.len() * entry_len;
    let total_segs_len: usize = seg_blobs.iter().map(Vec::len).sum();
    let (toc_offset, seg_base) = if toc_at_end {
        (header_len + total_segs_len, header_len)
    } else {
        (header_len, header_len + toc_len)
    };

    let mut out = Vec::new();
    let banner = format!("{version:<80}");
    out.extend_from_slice(banner.as_bytes());
    out.push(byte_order.as_byte());
    out.extend_from_slice(&0u32.to_le_bytes());
    match (is_v10, byte_order) {
        (false, ByteOrder::Little) => {
            out.extend_from_slice(&u32::try_from(toc_offset).unwrap().to_le_bytes());
        }
        (false, ByteOrder::Big) => {
            out.extend_from_slice(&u32::try_from(toc_offset).unwrap().to_be_bytes());
        }
        (true, ByteOrder::Little) => {
            out.extend_from_slice(&u64::try_from(toc_offset).unwrap().to_le_bytes());
        }
        (true, ByteOrder::Big) => {
            out.extend_from_slice(&u64::try_from(toc_offset).unwrap().to_be_bytes());
        }
    }
    out.extend_from_slice(&lsg_id);

    let mut toc_bytes = Vec::with_capacity(toc_len);
    let count_u32 = u32::try_from(segments.len()).unwrap();
    match byte_order {
        ByteOrder::Little => toc_bytes.extend_from_slice(&count_u32.to_le_bytes()),
        ByteOrder::Big => toc_bytes.extend_from_slice(&count_u32.to_be_bytes()),
    }
    let mut cursor = seg_base;
    for (seg, blob) in segments.iter().zip(&seg_blobs) {
        toc_bytes.extend_from_slice(&seg.segment_id);
        match (is_v10, byte_order) {
            (false, ByteOrder::Little) => {
                toc_bytes.extend_from_slice(&u32::try_from(cursor).unwrap().to_le_bytes());
            }
            (false, ByteOrder::Big) => {
                toc_bytes.extend_from_slice(&u32::try_from(cursor).unwrap().to_be_bytes());
            }
            (true, ByteOrder::Little) => {
                toc_bytes.extend_from_slice(&u64::try_from(cursor).unwrap().to_le_bytes());
            }
            (true, ByteOrder::Big) => {
                toc_bytes.extend_from_slice(&u64::try_from(cursor).unwrap().to_be_bytes());
            }
        }
        let blen = u32::try_from(blob.len()).unwrap();
        let attr_word = seg.segment_type << 24;
        match byte_order {
            ByteOrder::Little => {
                toc_bytes.extend_from_slice(&blen.to_le_bytes());
                toc_bytes.extend_from_slice(&attr_word.to_le_bytes());
            }
            ByteOrder::Big => {
                toc_bytes.extend_from_slice(&blen.to_be_bytes());
                toc_bytes.extend_from_slice(&attr_word.to_be_bytes());
            }
        }
        cursor += blob.len();
    }

    if toc_at_end {
        for blob in seg_blobs {
            out.extend_from_slice(&blob);
        }
        out.extend_from_slice(&toc_bytes);
    } else {
        out.extend_from_slice(&toc_bytes);
        for blob in seg_blobs {
            out.extend_from_slice(&blob);
        }
    }
    out
}

pub(crate) fn push_element(
    out: &mut Vec<u8>,
    type_id: [u8; 16],
    base_type: u8,
    object_id: u32,
    body: &[u8],
) {
    let elem_len = u32::try_from(21 + body.len()).unwrap();
    out.extend_from_slice(&elem_len.to_le_bytes());
    out.extend_from_slice(&type_id);
    out.push(base_type);
    out.extend_from_slice(&object_id.to_le_bytes());
    out.extend_from_slice(body);
}

pub(crate) fn push_end_marker(out: &mut Vec<u8>) {
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&END_OBJECT_TYPE);
}

pub(crate) fn jt9_base_node(flags: u32, attrs: &[u32]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&flags.to_le_bytes());
    b.extend_from_slice(&u32::try_from(attrs.len()).unwrap().to_le_bytes());
    for &a in attrs {
        b.extend_from_slice(&a.to_le_bytes());
    }
    b
}

pub(crate) fn jt9_group_node(flags: u32, attrs: &[u32], children: &[u32]) -> Vec<u8> {
    let mut b = jt9_base_node(flags, attrs);
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&u32::try_from(children.len()).unwrap().to_le_bytes());
    for &c in children {
        b.extend_from_slice(&c.to_le_bytes());
    }
    b
}

pub(crate) fn jt9_partition_node(
    flags: u32,
    attrs: &[u32],
    children: &[u32],
    file_name: &str,
) -> Vec<u8> {
    let mut b = jt9_group_node(flags, attrs, children);
    b.extend_from_slice(&1u32.to_le_bytes()); // partition_flags = 1 (untransformed bounds)
    let units: Vec<u16> = file_name.encode_utf16().collect();
    b.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for u in units {
        b.extend_from_slice(&u.to_le_bytes());
    }
    // transformed bounds [0,0,0]..[1,1,1]
    for v in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&1.0f32.to_le_bytes()); // area
    for v in [0i32, 4, 0, 4, 0, 4] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    // untransformed bounds
    for v in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

pub(crate) fn jt9_instance_node(flags: u32, attrs: &[u32], child_id: u32) -> Vec<u8> {
    let mut b = jt9_base_node(flags, attrs);
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&child_id.to_le_bytes());
    b
}

pub(crate) fn jt9_range_lod_node(flags: u32, attrs: &[u32], children: &[u32]) -> Vec<u8> {
    let mut b = jt9_group_node(flags, attrs, children);
    b.extend_from_slice(&1u16.to_le_bytes()); // lod_version
    b.extend_from_slice(&0u32.to_le_bytes()); // reserved_count
    b.extend_from_slice(&0i32.to_le_bytes()); // reserved_value
    b.extend_from_slice(&1u16.to_le_bytes()); // range_version
    b.extend_from_slice(&0u32.to_le_bytes()); // range_count
    for v in [0.0f32, 0.0, 0.0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

pub(crate) fn jt9_tri_strip_shape_node(flags: u32, attrs: &[u32], bindings: u64) -> Vec<u8> {
    let mut b = jt9_base_node(flags, attrs);
    b.extend_from_slice(&1u16.to_le_bytes()); // shape_version
    for v in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    for v in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&1.0f32.to_le_bytes()); // area
    for v in [4i32, 4, 1, 1, 4, 4] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&128u32.to_le_bytes()); // memory_byte_len
    b.extend_from_slice(&0.5f32.to_le_bytes()); // compression_level
    b.extend_from_slice(&1u16.to_le_bytes()); // vertex_version
    b.extend_from_slice(&bindings.to_le_bytes());
    b.extend_from_slice(&[0, 0, 0, 0]); // lossless quantization
    b
}

pub(crate) fn jt9_translation_attr(state_flags: u8, tx: f32, ty: f32, tz: f32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&1u16.to_le_bytes()); // base_version
    b.push(state_flags);
    b.extend_from_slice(&0u32.to_le_bytes()); // field_inhibit
    b.extend_from_slice(&1u16.to_le_bytes()); // transform_version
                                              // Row 3 cols 0, 1, 2 are indices 12, 13, 14 -> bits 0x0008, 0x0004, 0x0002 = 0x000e
    b.extend_from_slice(&0x000eu16.to_le_bytes());
    for v in [tx, ty, tz] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b
}

pub(crate) fn jt9_material_attr(state_flags: u8, diffuse: [f32; 4]) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&1u16.to_le_bytes());
    b.push(state_flags);
    b.extend_from_slice(&0u32.to_le_bytes()); // field_inhibit
    b.extend_from_slice(&1u16.to_le_bytes()); // material_version
    b.extend_from_slice(&0u16.to_le_bytes()); // data_flags
    for color in [
        [0.1f32, 0.1, 0.1, 1.0],
        diffuse,
        [0.5, 0.5, 0.5, 1.0],
        [0.0, 0.0, 0.0, 1.0],
    ] {
        for c in color {
            b.extend_from_slice(&c.to_le_bytes());
        }
    }
    b.extend_from_slice(&32.0f32.to_le_bytes()); // shininess
    b
}

pub(crate) fn jt9_string_prop(value: &str) -> Vec<u8> {
    let mut b = vec![1, 0, 0, 0, 0, 0x40, 1, 0];
    let units: Vec<u16> = value.encode_utf16().collect();
    b.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for u in units {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

pub(crate) fn jt9_late_loaded_prop(
    segment_id: [u8; 16],
    segment_type: u32,
    payload_object_id: u32,
) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&segment_id);
    b.extend_from_slice(&segment_type.to_le_bytes());
    b.extend_from_slice(&payload_object_id.to_le_bytes());
    b.extend_from_slice(&1u32.to_le_bytes());
    b
}

pub(crate) fn encode_property_table(entries: &[(u32, &[(u32, u32)])]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
    for &(elem_id, pairs) in entries {
        out.extend_from_slice(&elem_id.to_le_bytes());
        for &(k, v) in pairs {
            out.extend_from_slice(&k.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out
}

/// Encodes one `Int32CDP2` fixed-width bitlength packet (codec = 1).
pub(crate) fn encode_cdp2_fixed(values: &[i32]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&u32::try_from(values.len()).unwrap().to_le_bytes());
    if values.is_empty() {
        return out;
    }
    out.push(1); // bitlength codec
    let min = *values.iter().min().unwrap();
    let max = *values.iter().max().unwrap();
    let span = u32::try_from(i64::from(max) - i64::from(min)).unwrap();
    let width = if span == 0 {
        0u8
    } else {
        u8::try_from(u32::BITS - span.leading_zeros()).unwrap()
    };
    let mut bits = Vec::<u8>::new();
    let push_bits = |bits: &mut Vec<u8>, value: u32, count: u8| {
        for shift in (0..count).rev() {
            bits.push(u8::try_from((value >> shift) & 1).unwrap());
        }
    };
    push_bits(&mut bits, 0, 1); // fixed mode
    push_bits(&mut bits, 32, 6); // min_bits = 32
    push_bits(&mut bits, 32, 6); // max_bits = 32
    push_bits(&mut bits, min.cast_unsigned(), 32);
    push_bits(&mut bits, max.cast_unsigned(), 32);
    for &v in values {
        let code = u32::try_from(i64::from(v) - i64::from(min)).unwrap();
        push_bits(&mut bits, code, width);
    }
    let bit_len = u32::try_from(bits.len()).unwrap();
    out.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in bits.chunks(32) {
        let mut word = 0u32;
        for (i, &bit) in chunk.iter().enumerate() {
            word |= u32::from(bit) << (31 - i);
        }
        out.extend_from_slice(&word.to_le_bytes());
    }
    out
}

/// Builds a valid JT 9 type-7 tri-strip shape-LOD segment payload for a closed tetrahedron.
pub(crate) fn tetrahedron_jt9_shape_lod_payload(payload_object_id: u32) -> Vec<u8> {
    let bindings = 0x7u64; // XYZ coordinates only
    let mut body = Vec::new();
    body.extend_from_slice(&1u16.to_le_bytes()); // base_version
    body.extend_from_slice(&1u16.to_le_bytes()); // vertex_version
    body.extend_from_slice(&bindings.to_le_bytes());
    body.extend_from_slice(&1u16.to_le_bytes()); // topological_mesh_version
    body.extend_from_slice(&payload_object_id.to_le_bytes()); // vertex_records_object_id
    body.extend_from_slice(&1u16.to_le_bytes()); // compressed_lod_version

    // Topology packets (21 prefix + 1 empty high-degree + 2 split = 24 packets)
    let packets: [&[i32]; 24] = [
        &[3, 3, 3],    // face_degrees_0
        &[3],          // face_degrees_1
        &[],           // face_degrees_2
        &[],           // face_degrees_3
        &[],           // face_degrees_4
        &[],           // face_degrees_5
        &[],           // face_degrees_6
        &[],           // face_degrees_7
        &[3, 3, 3, 3], // vertex_valences
        &[0, 0, 0, 0], // vertex_groups (nonnegative => rendered triangles)
        &[0, 0, 0, 0], // vertex_flags
        &[],           // face_attribute_masks_0
        &[0, 0, 0, 0], // face_attribute_masks_1
        &[],           // face_attribute_masks_2
        &[],           // face_attribute_masks_3
        &[],           // face_attribute_masks_4
        &[],           // face_attribute_masks_5
        &[],           // face_attribute_masks_6
        &[],           // face_attribute_masks_7
        &[],           // face_attribute_masks_7_next_30
        &[],           // face_attribute_masks_7_upper_4
        &[],           // high_degree_face_attribute_masks_0
        &[],           // split_face_symbols
        &[],           // split_face_positions
    ];
    for lane in packets {
        body.extend_from_slice(&encode_cdp2_fixed(lane));
    }
    body.extend_from_slice(&0u32.to_le_bytes()); // composite_hash

    // Vertex-records header
    body.extend_from_slice(&bindings.to_le_bytes());
    body.extend_from_slice(&[0u8, 0, 0, 0]); // lossless quantization
    body.extend_from_slice(&4u32.to_le_bytes()); // topological_vertex_count
    body.extend_from_slice(&0u32.to_le_bytes()); // vertex_attribute_count

    // Coordinate array header (32 bytes)
    body.extend_from_slice(&4u32.to_le_bytes()); // unique_vertex_count
    body.push(3); // component_count
    for _ in 0..3 {
        body.extend_from_slice(&0.0f32.to_le_bytes());
        body.extend_from_slice(&1.0f32.to_le_bytes());
        body.push(0); // lossless bits
    }

    // 4 tetrahedron vertices in metres: (0,0,0), (1,0,0), (0,1,0), (0,0,1)
    let coords = [
        [0.0f32, 1.0, 0.0, 0.0],
        [0.0f32, 0.0, 1.0, 0.0],
        [0.0f32, 0.0, 0.0, 1.0],
    ];
    for comp in coords {
        let exps: Vec<i32> = comp
            .iter()
            .map(|v| (v.to_bits() >> 23).cast_signed())
            .collect();
        let mants: Vec<i32> = comp
            .iter()
            .map(|v| (v.to_bits() & 0x7f_ffff).cast_signed())
            .collect();
        body.extend_from_slice(&encode_cdp2_fixed(&exps));
        body.extend_from_slice(&encode_cdp2_fixed(&mants));
    }
    body.extend_from_slice(&0u32.to_le_bytes()); // coordinate_hash

    let mut payload = Vec::new();
    push_element(
        &mut payload,
        TRI_STRIP_LOD_TYPE,
        4,
        payload_object_id,
        &body,
    );
    push_end_marker(&mut payload);
    payload.extend_from_slice(&JT9_SEGMENT_TAIL);
    payload
}

pub(crate) fn minimal_jt9_document(
    extra_segments: &[RawSegment],
    byte_order: ByteOrder,
) -> Vec<u8> {
    let mut lsg = Vec::new();
    push_element(
        &mut lsg,
        PARTITION_NODE_TYPE,
        1,
        0,
        &jt9_partition_node(0, &[], &[], "part.jt"),
    );
    push_end_marker(&mut lsg);
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[]));

    let mut segs = vec![RawSegment {
        segment_id: LSG_GUID,
        segment_type: 1,
        payload: zlib_envelope(&lsg),
    }];
    for s in extra_segments {
        segs.push(RawSegment {
            segment_id: s.segment_id,
            segment_type: s.segment_type,
            payload: s.payload.clone(),
        });
    }
    build_jt_document("Version 9.5 JT", byte_order, LSG_GUID, &segs, false)
}

pub(crate) fn minimal_jt10_document(
    extra_segments: &[RawSegment],
    byte_order: ByteOrder,
) -> Vec<u8> {
    let mut lsg = Vec::new();
    // Minimal JT 10 group node: u8 version=1, u32 flags=0, u32 attr_count=0, u8 grp_ver=1, u32 child_count=0
    let body = [1u8, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0];
    push_element(&mut lsg, GROUP_NODE_TYPE, 1, 0, &body);
    push_end_marker(&mut lsg);
    push_end_marker(&mut lsg);
    lsg.extend_from_slice(&encode_property_table(&[]));

    let mut segs = vec![RawSegment {
        segment_id: LSG_GUID,
        segment_type: 1,
        payload: lzma_envelope(&lsg),
    }];
    for s in extra_segments {
        segs.push(RawSegment {
            segment_id: s.segment_id,
            segment_type: s.segment_type,
            payload: s.payload.clone(),
        });
    }
    build_jt_document("Version 10.5 JT", byte_order, LSG_GUID, &segs, false)
}

/// Complete JT 9 document with a translated, colored tetrahedron mesh behind a
/// Range-LOD node (with one coarser LOD child) and an external child partition.
pub(crate) fn rich_jt9_mesh_document() -> Vec<u8> {
    jt9_mesh_document(&[1, 4])
}

/// The rich document with `root_children` below its root partition.
pub(crate) fn jt9_mesh_document(root_children: &[u32]) -> Vec<u8> {
    let mut lsg = Vec::new();
    // Root partition (id 0) -> children [1 (range LOD), 4 (instance of external part 5)]
    push_element(
        &mut lsg,
        PARTITION_NODE_TYPE,
        1,
        0,
        &jt9_partition_node(0, &[], root_children, "root.jt"),
    );
    // Range-LOD node (id 1) -> children [2 (finest shape), 3 (coarser group)]
    push_element(
        &mut lsg,
        RANGE_LOD_NODE_TYPE,
        1,
        1,
        &jt9_range_lod_node(0, &[10, 11], &[2, 3]),
    );
    // Tri-strip shape node (id 2)
    push_element(
        &mut lsg,
        TRI_STRIP_SHAPE_NODE_TYPE,
        2,
        2,
        &jt9_tri_strip_shape_node(0, &[], 0x7),
    );
    // Coarser placeholder group (id 3)
    push_element(
        &mut lsg,
        GROUP_NODE_TYPE,
        1,
        3,
        &jt9_group_node(0, &[], &[]),
    );
    // Instance node (id 4) -> child 5 (external partition) with transform 10
    push_element(
        &mut lsg,
        INSTANCE_NODE_TYPE,
        0,
        4,
        &jt9_instance_node(0, &[10], 5),
    );
    // External partition node (id 5), childless with external filename
    push_element(
        &mut lsg,
        PARTITION_NODE_TYPE,
        1,
        5,
        &jt9_partition_node(0, &[], &[], "sub/bolt.jt"),
    );
    // Transform attribute (id 10): translate (1, 2, 3) metres
    push_element(
        &mut lsg,
        GEOMETRIC_TRANSFORM_TYPE,
        3,
        10,
        &jt9_translation_attr(0, 1.0, 2.0, 3.0),
    );
    // Material attribute (id 11): red diffuse
    push_element(
        &mut lsg,
        MATERIAL_ATTRIBUTE_TYPE,
        3,
        11,
        &jt9_material_attr(0, [0.8, 0.1, 0.1, 1.0]),
    );
    push_end_marker(&mut lsg);

    // Property atoms
    push_element(
        &mut lsg,
        STRING_PROPERTY_ATOM_TYPE,
        5,
        100,
        &jt9_string_prop(SHAPE_IMPLEMENTATION_KEY),
    );
    push_element(
        &mut lsg,
        LATE_LOADED_PROPERTY_ATOM_TYPE,
        8,
        101,
        &jt9_late_loaded_prop(SHAPE_GUID, 7, 50),
    );
    push_element(
        &mut lsg,
        STRING_PROPERTY_ATOM_TYPE,
        5,
        102,
        &jt9_string_prop("JT_PROP_MEASUREMENT_UNITS"),
    );
    push_element(
        &mut lsg,
        STRING_PROPERTY_ATOM_TYPE,
        5,
        103,
        &jt9_string_prop("Meters"),
    );
    push_end_marker(&mut lsg);

    lsg.extend_from_slice(&encode_property_table(&[
        (0, &[(102, 103)]),
        (2, &[(100, 101)]),
    ]));

    let segs = vec![
        RawSegment {
            segment_id: LSG_GUID,
            segment_type: 1,
            payload: zlib_envelope(&lsg),
        },
        RawSegment {
            segment_id: SHAPE_GUID,
            segment_type: 7,
            payload: tetrahedron_jt9_shape_lod_payload(50),
        },
    ];
    build_jt_document("Version 9.5 JT", ByteOrder::Little, LSG_GUID, &segs, false)
}
