<!-- Generated from docs/layouts/nx.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `nx` record layouts

Source of truth: [`docs/formats/siemens_nx.md`](../../docs/formats/siemens_nx.md).
Table source: `docs/layouts/nx.toml`.

Covers the SPLMSSTR and legacy CFB containers (§2 and §2.4), the object-model
and FASTLOAD records (§3.3, §3.4, and §7.1), the native assembly-placement and
display-JT records, and the Toggle and EXTREF container records. The Parasolid
XT fixed-record layouts are in `docs/layouts/parasolid.toml`.

SPLMSSTR and UG_PART fields are little-endian. Each record states its own
endianness.

## `studio_post_branch_prefix`

Spec §7.1 · layout: byte offsets · size: 22 B

Relative to the byte immediately after the admitted eight-byte Studio branch terminator. Eight variable-width canonical object-index references follow.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/studio_references.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 22 | `discriminator` | `bytes[22]` | big | spec | Its fixed prefix is `00 00 00 00 00 00 00 00 00 01 04 02 01 01 01 05 01 01 01 01 01 09` (22 bytes) · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 4, 2, 1, 1, 1, 5, 1, 1, 1, 1, 1, 9]` |

## `studio_post_branch_suffix`

Spec §7.1 · layout: byte offsets · size: 36 B

Relative to the byte immediately after the eighth canonical post-branch object-index reference. The suffix ends at the trailing envelope prefix.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/studio_references.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 36 | `discriminator` | `bytes[36]` | big | spec | the fixed suffix `01 05 ff ff ff ff 15 01 10 04 04 02 02 a0 5a 50 08 08 02 02 01 01 01 01 02 02 01 05 2f a4 7a e1 47 ae 14 7b` (36 bytes) · value `[1, 5, 255, 255, 255, 255, 21, 1, 16, 4, 4, 2, 2, 160, 90, 80, 8, 8, 2, 2, 1, 1, 1, 1, 2, 2, 1, 5, 47, 164, 122, 225, 71, 174, 20, 123]` |

## `construction_binary64_prefix`

Spec §7.1 · layout: byte offsets · size: 18 B

One or more eight-byte shifted binary64 atoms and a zero terminator follow. Physical block boundaries do not delimit an atom.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 18 | `discriminator` | `bytes[18]` | big | spec | A lane is `25 25 41 00 04 01 07 01 c0 45 10 00 80 86 02 00 01 00, atom+, 00` · value `[37, 37, 65, 0, 4, 1, 7, 1, 192, 69, 16, 0, 128, 134, 2, 0, 1, 0]` |

## `assembly_placement_prefix`

Spec §2.3 · layout: byte offsets · size: 4 B

Sixteen variable-width matrix atoms follow this fixed prefix.

Parsed by:
- `crates/cadmpeg-codec-nx/src/native/assembly_placement.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `bytes[4]` | big | spec | `45 01 04 01`. Sixteen scalar atoms follow in row-major order as a · value `[69, 1, 4, 1]` |

## `splmsstr_header`

Spec §2 · layout: byte offsets · size: 31 B

Fixed prefix through the `HEADER` marker. The spec's byte map labels 0x1f as the start of the directory entries; the §2 prose and the parser both place `entry_count:u32 LE` there with the entries at 0x23. Recorded in the pull request.

Parsed by:
- `crates/cadmpeg-codec-nx/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `magic` | `bytes[8]` | little | spec | 0x00..0x07 ASCII "SPLMSSTR" · value `"SPLMSSTR"` |
| 8 | 1 | `version_tag` | `u8` | little | spec | 0x08 version tag, constant 0x06 |
| 9 | 8 | `part_offset` | `u64` | little | spec | 0x09..0x10 part offset:u64 LE (the first byte of the `/Root/UG_PART/UG_PART` content) |
| 17 | 8 | `footer_offset` | `u64` | little | spec | 0x11..0x18 FOOTER offset:u64 LE (points into the FOOTER region near EOF) |
| 25 | 6 | `header_marker` | `bytes[6]` | little | spec | 0x19..0x1e ASCII "HEADER" · value `"HEADER"` |

## `part_header_record`

Spec §2 · layout: byte offsets · size: 542 B

Relative to the word count. The checksum of the HEADER region follows the record.

Parsed by:
- `crates/cadmpeg-codec-nx/src/container/part_header.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `word_count` | `u16` | little | spec | The record has 270 words. · value `270` |
| 22 | 2 | `marks` | `u16` | little | spec | +22 marks:u16 |
| 32 | 2 | `status` | `u16` | little | spec | +32 status:u16 |
| 34 | 2 | `description_length` | `u16` | little | spec | +34 description_length:u16 |
| 36 | 132 | `description` | `bytes[132]` | little | spec | +36 description:bytes[132] |

Unstated regions:

- `2..22` (20 B): Bytes +2..+22. The spec states nothing for these bytes.
- `24..32` (8 B): Bytes +24..+32. The spec states nothing for these bytes.
- `168..542` (374 B): Bytes +168..+542. The spec states nothing for these bytes.

## `directory_entry`

Spec §2 · layout: byte offsets · size: 4 B

Only the leading count is at a fixed offset; `path[name_len]` and the 16-byte payload follow it. The path begins `/Root` and has length 6 through 128.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `name_len` | `u32` | little | spec | An entry is `name_len:u32 LE, ASCII path[name_len], payload[16]` |

## `directory_file_payload`

Spec §2 · layout: byte offsets · size: 16 B

The 16-byte payload of a directory entry when it names a file. Other payloads remain exact opaque bytes.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `file_offset` | `u64` | little | spec | A file payload is `file_offset:u64 LE, size:u64 LE` |
| 8 | 8 | `size` | `u64` | little | spec | `file_offset:u64 LE, size:u64 LE`, with nonzero size |

## `legacy_ugii_payload_prefix`

Spec §2.4 · layout: byte offsets · size: 9 B

The CFB directory path identifies the NX wrapper; the CFB signature alone is not sufficient.

Parsed by:
- `crates/cadmpeg-codec-nx/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `marker` | `bytes[2]` | — | spec | 0x00..0x01 bytes `0d 01` |
| 2 | 4 | `product` | `bytes[4]` | — | spec | 0x02..0x05 ASCII `UGII` |
| 6 | 2 | `padding` | `bytes[2]` | — | spec | 0x06..0x07 ASCII two spaces |
| 8 | 1 | `version` | `u8` | — | spec | 0x08 UGII version byte |

## `legacy_ugii_segment_table`

Spec §2.4 · layout: byte offsets · size: 552 B

Relative to the start of the payload. The rows follow.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/payload_sections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 540 | 4 | `version` | `u32` | little | spec | The segment table of §2 begins at byte `0x21c`, and its version is 1 · value `1` |
| 544 | 4 | `row_count` | `u32` | little | spec | The segment table of §2 begins at byte `0x21c` |
| 548 | 4 | `next_segment_id` | `u32` | little | spec | The segment table of §2 begins at byte `0x21c` |

Unstated regions:

- `0..540` (540 B): The start of the payload.

## `ug_part_segment_index_row`

Spec §2 · layout: byte offsets · size: 12 B

Row ordinal 1 has `type_code = 1`, `subtype_code = 1`, and a `value` equal to the payload-relative byte offset immediately after the index.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `type_code` | `u32` | little | spec | type_code:u32 subtype_code:u32 value:u32 |
| 4 | 4 | `subtype_code` | `u32` | little | spec | type_code:u32 subtype_code:u32 value:u32 |
| 8 | 4 | `value` | `u32` | little | spec | type_code:u32 subtype_code:u32 value:u32 |

## `segment_table_header`

Spec §2 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-nx/src/decode/current_bodies.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | version:u32 = 2 row_count:u32 next_segment_id:u32 · value `2` |
| 4 | 4 | `row_count` | `u32` | little | spec | version:u32 = 2 row_count:u32 next_segment_id:u32 |
| 8 | 4 | `next_segment_id` | `u32` | little | spec | version:u32 = 2 row_count:u32 next_segment_id:u32 |

## `segment_table_row`

Spec §2 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-nx/src/decode/current_bodies.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `segment_id` | `u32` | little | spec | segment_id:u32 segment_type:u32 offset:u64 reference:u32 |
| 4 | 4 | `segment_type` | `u32` | little | spec | segment_id:u32 segment_type:u32 offset:u64 reference:u32 |
| 8 | 8 | `offset` | `u64` | little | spec | segment_id:u32 segment_type:u32 offset:u64 reference:u32 |
| 16 | 4 | `reference` | `u32` | little | spec | segment_id:u32 segment_type:u32 offset:u64 reference:u32 |

## `segment_table_row_16`

Spec §2 · layout: byte offsets · size: 16 B

The row of a table whose version is 1.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/payload_sections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `segment_id` | `u32` | little | spec | segment_id:u32 segment_type:u32 offset:u32 reference:u32 |
| 4 | 4 | `segment_type` | `u32` | little | spec | segment_id:u32 segment_type:u32 offset:u32 reference:u32 |
| 8 | 4 | `offset` | `u32` | little | spec | segment_id:u32 segment_type:u32 offset:u32 reference:u32 |
| 12 | 4 | `reference` | `u32` | little | spec | segment_id:u32 segment_type:u32 offset:u32 reference:u32 |

## `segment_table_end`

Spec §2 · layout: byte offsets · size: 4 B

The four bytes immediately after the last row of the counted segment table.

Parsed by:
- `crates/cadmpeg-codec-nx/src/decode/current_bodies.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `bytes[4]` | n/a | spec | c0 d1 f1 ed · value `[192, 209, 241, 237]` |

## `segment_shared_wrapper`

Spec §2 · layout: byte offsets · size: 33 B

The prefix of the wrapper up to the owner. The wrapper has no compressed stream.

Parsed by:
- `crates/cadmpeg-codec-nx/src/decode/current_bodies.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | A body segment with the wrapper marker `40000000` has no stream of its own. · value `1073741824` |
| 24 | 4 | `share_kind` | `u32` | little | spec | `share_kind:u32 LE` at `+24` |
| 29 | 4 | `owner_segment_id` | `u32` | little | spec | `owner_segment_id:u32 LE` at `+29` |

Unstated regions:

- `4..24` (20 B): Bytes +4..+24. The spec states nothing for these bytes.
- `28..29` (1 B): Byte +28. The spec states nothing for this byte.

## `segment_stream_wrapper`

Spec §2 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-nx/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 4 | 4 | `compressed_byte_len` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |

## `segment_stream_wrapper_a0`

Spec §2 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-nx/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 4 | 4 | `compressed_byte_len` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 8 | 4 | `duplicate_byte_len` | `u32` | little | spec | `duplicate_byte_len:u32 LE` at `+8` |
| 12 | 4 | `zero` | `u32` | little | spec | `zero:u32 LE` at `+12` · value `0` |

## `segment_stream_wrapper_c0_33`

Spec §2 · layout: byte offsets · size: 33 B

Parsed by:
- `crates/cadmpeg-codec-nx/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 4 | 4 | `compressed_byte_len` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 8 | 4 | `header_code` | `u32` | little | spec | Its `header_code:u32 LE` at `+8` and `version:u16 LE` at `+12` · value `37` |
| 12 | 2 | `version` | `u16` | little | spec | Its `header_code:u32 LE` at `+8` and `version:u16 LE` at `+12` · value `4` |
| 14 | 4 | `zero` | `u32` | little | spec | with `zero:u32 LE` at `+14` equal to zero · value `0` |
| 18 | 15 | `opaque` | `bytes[15]` | n/a | spec | bytes `+18..+32` opaque |

## `segment_stream_wrapper_c0_45`

Spec §2 · layout: byte offsets · size: 45 B

Parsed by:
- `crates/cadmpeg-codec-nx/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 4 | 4 | `compressed_byte_len` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 8 | 4 | `header_code` | `u32` | little | spec | Its `header_code:u32 LE` at `+8` and `version:u16 LE` at `+12` · value `45` |
| 12 | 2 | `version` | `u16` | little | spec | Its `header_code:u32 LE` at `+8` and `version:u16 LE` at `+12` · value `5` |
| 14 | 4 | `duplicate_byte_len` | `u32` | little | spec | `duplicate_byte_len:u32 LE` at `+14` equal to `compressed_byte_len` |
| 18 | 27 | `opaque` | `bytes[27]` | n/a | spec | bytes `+18..+44` opaque |

## `segment_stream_wrapper_c0_57`

Spec §2 · layout: byte offsets · size: 57 B

Parsed by:
- `crates/cadmpeg-codec-nx/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 4 | 4 | `compressed_byte_len` | `u32` | little | spec | The common prefix is `marker:u32 LE, compressed_byte_len:u32 LE`. |
| 8 | 4 | `header_code` | `u32` | little | spec | Its `header_code:u32 LE` at `+8` and `version:u16 LE` at `+12` · value `61` |
| 12 | 2 | `version` | `u16` | little | spec | Its `header_code:u32 LE` at `+8` and `version:u16 LE` at `+12` · value `4` |
| 14 | 4 | `zero` | `u32` | little | spec | The `zero:u32 LE` at `+14` equals zero. · value `0` |
| 18 | 39 | `opaque` | `bytes[39]` | n/a | spec | Bytes `+18..+56` are opaque. |

## `fastload_structure_envelope`

Spec §2.3 · layout: byte offsets · size: 12 B

`payload_len + 12` equals the bounded directory-entry size. The payload begins `OM 01 01`.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `signature` | `bytes[4]` | — | spec | `ff ff ff ff 00 00 00 00 payload_len:u32 BE` |
| 4 | 4 | `zero_word` | `bytes[4]` | — | spec | `ff ff ff ff 00 00 00 00 payload_len:u32 BE` |
| 8 | 4 | `payload_len` | `u32` | big | spec | payload_len:u32 BE`. `payload_len + 12` equals the bounded directory-entry size |

## `toggle_information_stream`

Spec §2.2 · layout: byte offsets · size: 5 B

Fixed prefix only; `count` members of `byte_len:u16 LE, value:utf8[byte_len]` follow, then a four-byte trailer. `count` covers the members and the trailer.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `version` | `u8` | little | spec | version:u8 = 1 |
| 1 | 4 | `count` | `u32` | little | spec | count:u32 LE |

## `extrefstream_header`

Spec §2.3 · layout: byte offsets · size: 20 B

The spec's field list places the record region at byte 20. The parser expects the record region's leading `0x00` at byte 24 and the first directory pair at 25, leaving bytes 20..24 undescribed. Recorded in the pull request.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `magic` | `bytes[12]` | little | derived | Width derived from the length of the stated ASCII magic. |
| 12 | 4 | `version` | `u32` | little | spec | `version:u32 LE (3)` |
| 16 | 4 | `payload_size` | `u32` | little | spec | `payload_size:u32 LE`, four unassigned bytes, a record region |

## `extrefstream_handle_set_record`

Spec §9.1 · layout: byte offsets · size: 25 B

Fixed prefix only. `count - 1` occurrences of `e0 + handle:u32 BE` follow at +25, then a closing byte equal to `count`. `count` is the one-byte form of an object-id token; its two-byte form at +24 moves the handles by one byte and stands again behind them. Note the mixed lane: `n` is big-endian while the four ID slots are little-endian.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead` | `bytes[4]` | little | spec | begins `01 00 00 00`, then `n:u16 BE` |
| 4 | 2 | `n` | `u16` | big | spec | then `n:u16 BE`, `01`, four `u32 LE` ID slots |
| 6 | 1 | `marker_a` | `u8` | little | derived | Offset derived by laying the stated ordered field list out from the record start. |
| 7 | 16 | `id_slots` | `u32[4]` | little | derived | Offset derived by laying the stated ordered field list out from the record start. |
| 23 | 1 | `marker_b` | `u8` | little | derived | Offset derived by laying the stated ordered field list out from the record start. |
| 24 | 1 | `count` | `u8` | little | derived | Offset derived by laying the stated ordered field list out from the record start. |

Cross-checked against code:

- `crates/cadmpeg-codec-nx/src/container/extref_handles.rs` — The parser derives the same prefix, with the closing byte at +25 + 5 * handle_token_count.

## `fset_parameter_prefix`

Spec §7.1 · layout: byte offsets · size: 21 B

The counted, empty, or two-group construction field follows this fixed parameter prefix.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/fset_indices.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `class_index` | `u8` | little | spec | `class_index:u8, 00 00 01, zero[17]` |
| 1 | 3 | `fixed_prefix` | `bytes[3]` | little | spec | `class_index:u8, 00 00 01, zero[17]` · value `[0, 0, 1]` |
| 4 | 17 | `zeros` | `bytes[17]` | little | spec | `class_index:u8, 00 00 01, zero[17]` · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `named_construction_target_prefix`

Spec §7.1 · layout: byte offsets · size: 5 B

A canonical variable-width feature-object reference follows this fixed prefix.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/named_target.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `magic` | `bytes[5]` | big | spec | `e0 3c 01 16 a1` · value `[224, 60, 1, 22, 161]` |

## `named_construction_name_prefix`

Spec §7.1 · layout: byte offsets · size: 5 B

Offsets are relative to the first byte after the variable-width reference. The name length, printable bytes, and terminator follow.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/named_target.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `magic` | `bytes[5]` | big | spec | a7 01 66 32 03 · value `[167, 1, 102, 50, 3]` |

## `om_section_prefix`

Spec §3.4 · layout: byte offsets · size: 35 B

Relative to the start of the section. The platform bytes begin after the length word. Their length and the following file name length determine the start of the nine header words.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/rmfastload.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `signature` | `bytes[8]` | — | spec | +0 ff ff ff ff 00 00 00 00 · value `[255, 255, 255, 255, 0, 0, 0, 0]` |
| 8 | 4 | `payload_size` | `u32` | big | spec | +8 payload_size:u32 BE from byte 12 through the check words |
| 12 | 4 | `marker` | `bytes[4]` | — | spec | +12 4f 4d 01 01 · value `[79, 77, 1, 1]` |
| 16 | 4 | `frame_version` | `u32` | big | spec | version of the frame:u32 BE |
| 20 | 4 | `value_coding` | `u32` | big | spec | coding of the values:u32 BE |
| 24 | 3 | `flags` | `bytes[3]` | — | spec | three flag bytes; bit 0 of the first one states that member declarations follow the classes |
| 27 | 4 | `save_time` | `u32` | little | spec | time of the save:u32 LE, in seconds from 1970-01-01 UTC |
| 31 | 4 | `platform_length` | `u32` | little | spec | two texts, the platform and a file name, each length:u32 LE, text[length] |

## `om_section_words`

Spec §3.4 · layout: byte offsets · size: 36 B

Relative to the first byte after both length-prefixed texts. Places count from byte 12 of the section.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/rmfastload.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `record_count` | `u32` | little | spec | Header word 0 is the number of records |
| 4 | 4 | `main_record` | `u32` | little | spec | word 1 is the ordinal of the record that this link names |
| 8 | 4 | `word_2` | `u32` | little | spec | Words 2 and 7 have no assigned meaning. |
| 12 | 4 | `class_count` | `u32` | little | spec | word 3 the number of classes |
| 16 | 4 | `row_count` | `u32` | little | spec | word 4 the number of rows |
| 20 | 4 | `foreign_section_count` | `u32` | little | spec | Word 5 is the number of those sections that are in another file |
| 24 | 4 | `linked_section_count` | `u32` | little | spec | Word 6 is the number of sections that the rows lead to |
| 28 | 4 | `word_7` | `u32` | little | spec | Words 2 and 7 have no assigned meaning. |
| 32 | 4 | `row_table_place` | `u32` | little | spec | word 8 the place of the row table |

## `om_section_words_before_10`

Spec §3.4 · layout: byte offsets · size: 32 B

Relative to the first byte after both length-prefixed texts. Places count from byte 12 of the section.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/section_frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `record_count` | `u32` | little | spec | Header word 0 is the number of records |
| 4 | 4 | `main_record` | `u32` | little | spec | word 1 is the ordinal of the record that this link names |
| 8 | 4 | `word_2` | `u32` | little | spec | Words 2 and 7 have no assigned meaning. |
| 12 | 4 | `class_count` | `u32` | little | spec | word 3 the number of classes |
| 16 | 4 | `row_count` | `u32` | little | spec | word 4 the number of rows |
| 20 | 4 | `foreign_section_count` | `u32` | little | spec | Word 5 is the number of those sections that are in another file |
| 24 | 4 | `linked_section_count` | `u32` | little | spec | Word 6 is the number of sections that the rows lead to |
| 28 | 4 | `row_table_place` | `u32` | little | spec | so word 7 is the place of the row table |

## `extract_face_prefix`

Spec §7.1 · layout: byte offsets · size: 31 B

Relative to the start of the EXTRACT_FACE payload. Two variable-width counted relation lanes and the terminal/text suffix follow.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/extract_face.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `parameter_class_index` | `u8` | big | spec | The nonzero parameter class index is one-based in the owning OM section |
| 1 | 4 | `discriminator` | `bytes[4]` | big | spec | marker at offset 1, the four tagged words at offsets 5 through 24, and the · value `[0, 0, 1, 0]` |
| 5 | 20 | `tagged_words` | `bytes[20]` | big | spec | marker at offset 1, the four tagged words at offsets 5 through 24, and the |
| 25 | 6 | `reserved` | `bytes[6]` | big | spec | six zero bytes at offset 25. Each lane is `01, count:u8, triple[count - 1]` · value `[0, 0, 0, 0, 0, 0]` |

## `symbolic_thread_reference_prefix`

Spec §7.1 · layout: byte offsets · size: 2 B

Immediately after the two equal coordinate tuples. Three canonical variable-width payload references and an optional ff follow; the complete Cut/CUT text frame bounds the witness.

Parsed by:
- `crates/cadmpeg-codec-nx/src/om/symbolic_thread.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `reference_frame` | `bytes[2]` | big | spec | three-coordinate tuples followed by the fixed two-byte prefix `01 03` · value `[1, 3]` |

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| OM record grammars (§7.1) | §3.3 | About sixty fixed-literal token grammars with sequential field positions but no stated absolute offsets. They are slot layouts over a variable-width compact-index lane, so no byte arithmetic closes. |
