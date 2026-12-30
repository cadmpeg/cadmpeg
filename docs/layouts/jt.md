<!-- Generated from docs/layouts/jt.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `jt` record layouts

Source of truth: [`docs/formats/jt.md`](../../docs/formats/jt.md).
Table source: `docs/layouts/jt.toml`.

Fixed-offset record layouts for Siemens JT (ISO 14306) file headers, table-of-contents entries, segment headers, and JT 9 shape-LOD elements.

## `jt_document_header`

Spec §1 · layout: byte offsets · size: 105 B

JT 8 and JT 9 document header. Multi-byte fields use the file's declared byte_order (0 = little-endian, 1 = big-endian). Field offsets are derived by laying the ordered field list out from the header start.

Parsed by:
- `crates/cadmpeg-jt/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 80 | `version_field` | `bytes[80]` | little | spec | In JT major versions below 10, the header is 105 bytes: `version_field[80], byte_order:u8 |
| 80 | 1 | `byte_order` | `u8` | little | derived | Offset derived from the stated 80-byte version field. |
| 81 | 4 | `reserved` | `u32` | little | derived | Offset derived by laying the stated ordered field list out from the header start. |
| 85 | 4 | `toc_offset` | `u32` | little | derived | Offset derived by laying the stated ordered field list out from the header start. |
| 89 | 16 | `lsg_segment_id` | `bytes[16]` | little | derived | Offset derived by laying the stated ordered field list out from the header start. |

## `jt_document_header_v10`

Spec §1 · layout: byte offsets · size: 109 B

JT 10+ document header with 64-bit toc_offset. Multi-byte fields use the file's declared byte_order. Field offsets are derived by laying the ordered field list out from the header start.

Parsed by:
- `crates/cadmpeg-jt/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 80 | `version_field` | `bytes[80]` | little | spec | header is 109 bytes: `version_field[80], byte_order:u8 |
| 80 | 1 | `byte_order` | `u8` | little | derived | Offset derived from the stated 80-byte version field. |
| 81 | 4 | `reserved` | `u32` | little | derived | Offset derived by laying the stated ordered field list out from the header start. |
| 85 | 8 | `toc_offset` | `u64` | little | derived | Offset derived by laying the stated ordered field list out from the header start. |
| 93 | 16 | `lsg_segment_id` | `bytes[16]` | little | derived | Offset derived by laying the stated ordered field list out from the header start. |

## `jt_toc_entry`

Spec §1 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-jt/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `segment_id` | `bytes[16]` | little | spec | 28 bytes: `segment_id[16], segment_offset:u32 |
| 16 | 4 | `segment_offset` | `u32` | little | derived | Offset derived from the 16-byte segment_id. |
| 20 | 4 | `segment_byte_len` | `u32` | little | derived | Offset derived from segment_id and 4-byte segment_offset. |
| 24 | 4 | `attributes` | `bytes[4]` | little | derived | Offset derived from preceding 24 bytes. |

## `jt_toc_entry_v10`

Spec §1 · layout: byte offsets · size: 32 B

Parsed by:
- `crates/cadmpeg-jt/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `segment_id` | `bytes[16]` | little | spec | 32 bytes: `segment_id[16], segment_offset:u64 |
| 16 | 8 | `segment_offset` | `u64` | little | derived | Offset derived from the 16-byte segment_id. |
| 24 | 4 | `segment_byte_len` | `u32` | little | derived | Offset derived from segment_id and 8-byte segment_offset. |
| 28 | 4 | `attributes` | `bytes[4]` | little | derived | Offset derived from preceding 28 bytes. |

## `jt_segment_header`

Spec §2 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-jt/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `segment_id` | `bytes[16]` | little | spec | 24-byte segment header `segment_id[16], segment_type:u32 |
| 16 | 4 | `segment_type` | `u32` | little | derived | Offset derived from the 16-byte segment_id. |
| 20 | 4 | `segment_byte_len` | `u32` | little | derived | Offset derived from segment_id and 4-byte segment_type. |

## `jt_shape_lod_element_header`

Spec §3 · layout: byte offsets · size: 25 B

`element_byte_len` counts every byte after its own word, so `body` has length `element_byte_len - 21`.

Parsed by:
- `crates/cadmpeg-jt/src/elements.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `element_byte_len` | `u32` | little | spec | `element_byte_len:u32, object_type_id[16] |
| 4 | 16 | `object_type_id` | `bytes[16]` | little | derived | Offset derived from the 4-byte element_byte_len. |
| 20 | 1 | `object_base_type` | `u8` | little | derived | Offset derived from element_byte_len and 16-byte object_type_id. |
| 21 | 4 | `object_id` | `u32` | little | derived | Offset derived from preceding 21 bytes. |

## `jt_tristrip_shape_node_family_data`

Spec §4 · layout: byte offsets · size: 100 B

Offsets are derived by laying the spec's ordered field list out from the block start; the stated 100-byte total for vertex version 1 confirms the arithmetic. Vertex version 2 appends `version_2_vertex_bindings:u64 LE` and occupies 108 bytes.

Parsed by:
- `crates/cadmpeg-jt/src/elements.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `shape_version` | `u16` | little | spec | Its family data is `shape_version:u16 LE = 1, reserved_bounds[6]:f32 LE |
| 2 | 24 | `reserved_bounds` | `f32[6]` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 26 | 24 | `untransformed_bounds` | `f32[6]` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 50 | 4 | `area` | `f32` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 54 | 8 | `vertex_count_range` | `i32[2]` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 62 | 8 | `node_count_range` | `i32[2]` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 70 | 8 | `polygon_count_range` | `i32[2]` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 78 | 4 | `memory_byte_len` | `u32` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 82 | 4 | `compression_level` | `f32` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 86 | 2 | `vertex_version` | `u16` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 88 | 8 | `vertex_bindings` | `u64` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 96 | 1 | `vertex_quantization_bits` | `u8` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 97 | 1 | `normal_quantization_factor` | `u8` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 98 | 1 | `texture_quantization_bits` | `u8` | little | derived | Offset derived by laying the stated ordered field list out from the block start. |
| 99 | 1 | `color_quantization_bits` | `u8` | little | derived | Offset derived by laying the stated ordered field list out from the block start; it closes the stated 100-byte total exactly. |

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| Int32 Compressed Data Packet Mk. 2 (§5) | §5 | A most-significant-bit-first bit stream with `u6` and `u3` sub-fields; there are no byte offsets to state. |
