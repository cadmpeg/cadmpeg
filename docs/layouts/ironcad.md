<!-- Generated from docs/layouts/ironcad.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `ironcad` record layouts

Source of truth: [`docs/formats/ironcad.md`](../../docs/formats/ironcad.md).
Table source: `docs/layouts/ironcad.toml`.

Framed compound streams carry a fixed 20-byte header and one or more zlib
blocks (§2). The `Brep Data` payload is a tree of u64-length nodes and u32-length
kernel records; only the record header has fixed offsets (§3).

## Tag inventory

| Tag | Name | Payload | Meaning | Spec |
| --- | ---- | ------: | ------- | ---- |
| `0x80000001` | KERNEL_ACIS | variable | Kernel record holding one ACIS binary save stream. | §3 |
| `0x80000002` | KERNEL_PARASOLID | variable | Kernel record holding one little-endian Parasolid transmit. | §3 |

## `preview_bitmap_header`

Spec §1.3 · layout: byte offsets · size: 54 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/preview.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `signature` | `bytes[2]` | little | spec | \| 0 \| 2 \| `signature` \| `BM`. \| · value `[66, 77]` |
| 2 | 4 | `file_size` | `u32` | little | spec | \| 2 \| 4 \| `file_size` \| The stream length. \| |
| 6 | 4 | `reserved` | `bytes[4]` | little | spec | \| 6 \| 4 \| `reserved` \| Two `u16` words `0`. \| · value `[0, 0, 0, 0]` |
| 10 | 4 | `pixel_offset` | `u32` | little | spec | \| 10 \| 4 \| `pixel_offset` \| |
| 14 | 4 | `header_size` | `u32` | little | spec | \| 14 \| 4 \| `header_size` \| `40`. \| · value `40` |
| 18 | 4 | `width` | `i32` | little | spec | \| 18 \| 4 \| `width` \| |
| 22 | 4 | `height` | `i32` | little | spec | \| 22 \| 4 \| `height` \| |
| 26 | 2 | `planes` | `u16` | little | spec | \| 26 \| 2 \| `planes` \| `1`. \| · value `1` |
| 28 | 2 | `bit_count` | `u16` | little | spec | \| 28 \| 2 \| `bit_count` \| `8` or `24`. \| |
| 30 | 4 | `compression` | `u32` | little | spec | \| 30 \| 4 \| `compression` \| `0`: the pixels are not compressed. \| · value `0` |
| 34 | 4 | `image_size` | `u32` | little | spec | \| 34 \| 4 \| `image_size` \| |
| 38 | 4 | `x_pixels_per_metre` | `i32` | little | spec | \| 38 \| 4 \| `x_pixels_per_metre` \| |
| 42 | 4 | `y_pixels_per_metre` | `i32` | little | spec | \| 42 \| 4 \| `y_pixels_per_metre` \| |
| 46 | 4 | `colours_used` | `u32` | little | spec | \| 46 \| 4 \| `colours_used` \| `0`. \| · value `0` |
| 50 | 4 | `colours_important` | `u32` | little | spec | \| 50 \| 4 \| `colours_important` \| |

## `property_set_stream_header`

Spec §1.4 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/document_properties.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `byte_order` | `u16` | little | spec | \| 0 \| 2 \| `byte_order` \| `FFFE`. \| · value `65534` |
| 2 | 2 | `version` | `u16` | little | spec | \| 2 \| 2 \| `version` \| |
| 4 | 4 | `system_identifier` | `u32` | little | spec | \| 4 \| 4 \| `system_identifier` \| |
| 8 | 16 | `clsid` | `bytes[16]` | little | spec | \| 8 \| 16 \| `clsid` \| |
| 24 | 4 | `section_count` | `u32` | little | spec | \| 24 \| 4 \| `section_count` \| |

## `property_set_section_entry`

Spec §1.4 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/document_properties.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `fmtid` | `bytes[16]` | little | spec | the 16-byte format identifier (FMTID) of the |
| 16 | 4 | `section_offset` | `u32` | little | spec | then the `u32` offset of the section from the start of the stream |

## `property_set_section_header`

Spec §1.4 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/document_properties.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `size` | `u32` | little | spec | its `u32` byte size |
| 4 | 4 | `property_count` | `u32` | little | spec | its `u32` property count |

## `property_set_property_entry`

Spec §1.4 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/document_properties.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `property_id` | `u32` | little | spec | the `u32` property identifier, then the `u32` offset of the value |
| 4 | 4 | `value_offset` | `u32` | little | spec | the `u32` offset of the value from the start of the section |

## `property_set_value_header`

Spec §1.4 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/document_properties.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `type` | `u16` | little | spec | its `u16` type |
| 2 | 2 | `padding` | `bytes[2]` | little | spec | two padding bytes |

## `property_set_dictionary_entry`

Spec §1.4 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/document_properties.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `property_id` | `u32` | little | spec | the `u32` property identifier and the `u32` name length |
| 4 | 4 | `name_length` | `u32` | little | spec | the `u32` name length in code units |

## `frame_header`

Spec §2 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `u32` | little | spec | \| 0 \| 4 \| `magic` \| `0x3de3de00`. \| · value `1038343680` |
| 4 | 4 | `block_size` | `u32` | little | spec | \| 4 \| 4 \| `block_size` \| `0x40000`. · value `262144` |
| 8 | 8 | `payload_length` | `u64` | little | spec | \| 8 \| 8 \| `payload_length` \| |
| 16 | 4 | `compressed_length` | `u32` | little | spec | \| 16 \| 4 \| `compressed_length` \| |

## `tree_node_header`

Spec §3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/tree.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `length` | `u64` | little | spec | A **node** starts with a little-endian `u64` length. |

## `kernel_record_header`

Spec §3 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/tree.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `length` | `u32` | little | spec | \| 0 \| 4 \| `length` \| |
| 4 | 4 | `marker` | `u32` | little | spec | \| 4 \| 4 \| `marker` \| Low byte `0x01`; the upper 24 bits vary between records. \| |
| 8 | 4 | `kernel` | `u32` | little | spec | \| 8 \| 4 \| `kernel` \| |
| 12 | 12 | `words` | `u32[3]` | little | spec | \| 12 \| 12 \| `words` \| |
| 24 | 4 | `reserved` | `u32` | little | spec | \| 24 \| 4 \| `reserved` \| `0`, `1`, or `2`. \| |

## `scene_object_header`

Spec §5 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/placement.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | \| 0 \| 4 \| `version` \| |
| 4 | 4 | `class` | `u32` | little | spec | \| 4 \| 4 \| `class` \| |
| 8 | 12 | `class_tail` | `u8[12]` | little | spec | \| 8 \| 12 \| `class_tail` \| |

## `scene_record_matrix_short`

Spec §5 · layout: byte offsets · size: 161 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/placement.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 32 | `gap` | `u8[32]` | little | spec | \| 0 \| 32 \| `gap` \| Bytes after the `ModelGUID` text. \| |
| 32 | 1 | `flag` | `u8` | little | spec | \| 32 \| 1 \| `flag` \| `1`. \| · value `1` |
| 33 | 128 | `matrix` | `f64[16]` | little | spec | \| 33 \| 128 \| `matrix` \| |

## `scene_record_matrix`

Spec §5 · layout: byte offsets · size: 169 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/placement.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 32 | `gap` | `u8[32]` | little | spec | \| 0 \| 32 \| `gap` \| Bytes after the `ModelGUID` text. \| |
| 32 | 8 | `words` | `u32[2]` | little | spec | \| 32 \| 8 \| `words` \| |
| 40 | 1 | `flag` | `u8` | little | spec | \| 40 \| 1 \| `flag` \| `1`. \| · value `1` |
| 41 | 128 | `matrix` | `f64[16]` | little | spec | \| 41 \| 128 \| `matrix` \| |

## `shape_object_header`

Spec §6 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/shape_contents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | \| 0 \| 4 \| `version` \| `0x250`, `0x253`, or `0x26d`. \| |
| 4 | 8 | `end` | `u64` | little | spec | \| 4 \| 8 \| `end` \| |
| 12 | 4 | `reserved` | `u32` | little | spec | \| 12 \| 4 \| `reserved` \| `0`. \| |
| 16 | 4 | `id` | `u32` | little | spec | \| 16 \| 4 \| `id` \| |

## `shape_object_item`

Spec §6 · layout: byte offsets · size: 56 B

Parsed by:
- `crates/cadmpeg-codec-ironcad/src/shape_contents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `tag` | `u32` | little | spec | \| 0 \| 4 \| `tag` \| `4`. \| · value `4` |
| 4 | 8 | `handle` | `u64` | little | spec | \| 4 \| 8 \| `handle` \| |
| 12 | 2 | `kind` | `u16` | little | spec | \| 12 \| 2 \| `kind` \| |
| 14 | 2 | `count` | `u16` | little | spec | \| 14 \| 2 \| `count` \| `1`. \| · value `1` |
| 16 | 8 | `reserved` | `u64` | little | spec | \| 16 \| 8 \| `reserved` \| `0`. \| |
| 24 | 8 | `data_offset` | `u64` | little | spec | \| 24 \| 8 \| `data_offset` \| |
| 32 | 4 | `size_tag` | `u32` | little | spec | \| 32 \| 4 \| `size_tag` \| `16`. \| |
| 36 | 4 | `data_size` | `u32` | little | spec | \| 36 \| 4 \| `data_size` \| |
| 40 | 4 | `object_version` | `u32` | little | spec | \| 40 \| 4 \| `object_version` \| |
| 44 | 8 | `object_end` | `u64` | little | spec | \| 44 \| 8 \| `object_end` \| |
| 52 | 4 | `trailer` | `u32` | little | spec | \| 52 \| 4 \| `trailer` \| `0`. \| |

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| Parasolid kernel prologue | §3.1 | A lead byte, then a u16-length description and a u32-length schema token (parasolid.md §9); every later offset depends on those lengths. |
