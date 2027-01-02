<!-- Generated from docs/layouts/sldprt.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `sldprt` record layouts

Source of truth: [`docs/formats/sldprt.md`](../../docs/formats/sldprt.md).
Table source: `docs/layouts/sldprt.toml`.

Covers the container envelopes (§1, §1.1-§1.3), the nested Parasolid
construction records (§2), and the entity records (§5). XT node framing is in
`parasolid.toml`. §2 documents about 125 distinct ResolvedFeatures marker
layouts in prose; the fixed-offset profile, sketch-input, reference-plane,
temporary-axis, and
cosmetic-thread carrier layouts and Hole Wizard headers are tabulated below, and the remaining layouts
are listed under "Not tabulated" with a coverage note.

Endianness is stated per lane: §1 container words are little-endian, and
Parasolid payload words are big-endian. Where a §1 field states no endianness
the table says `unstated` and says so in the field note.

## `hole_wizard_data_header`

Spec §Extrusion feature objects · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/hole_data.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `end_condition` | `u32` | little | spec | a little-endian u32 end condition |
| 4 | 2 | `zero` | `u16` | little | spec | u16 `0` · value `0` |
| 6 | 8 | `depth` | `f64` | little | spec | a little-endian f64 depth |
| 14 | 4 | `one` | `u32` | little | spec | and little-endian u32 `1` · value `1` |

## `hole_wizard_second_data_form`

Spec §Extrusion feature objects · layout: byte offsets · size: 56 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/holes/catalog.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `first_sign` | `f64` | little | spec | four little-endian f64 `-1`, `1`, `1` and `-1` · value `-1.0` |
| 8 | 8 | `first_unit` | `f64` | little | spec | four little-endian f64 `-1`, `1`, `1` and `-1` · value `1.0` |
| 16 | 8 | `second_unit` | `f64` | little | spec | four little-endian f64 `-1`, `1`, `1` and `-1` · value `1.0` |
| 24 | 8 | `second_sign` | `f64` | little | spec | four little-endian f64 `-1`, `1`, `1` and `-1` · value `-1.0` |
| 32 | 4 | `separator` | `u32` | little | spec | u32 `0`, a first u32 identifier · value `0` |
| 36 | 4 | `first_identifier` | `u32` | little | spec | a first u32 identifier |
| 40 | 4 | `second_identifier` | `u32` | little | spec | a second u32 identifier |
| 44 | 8 | `depth` | `f64` | little | spec | f64 `0` and u32 `1` before the parameter names · value `0.0` |
| 52 | 4 | `one` | `u32` | little | spec | f64 `0` and u32 `1` before the parameter names · value `1` |

## `hole_wizard_catalog_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/hole_data.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_one` | `u32` | little | spec | little-endian u32 `1`, u32 `1` · value `1` |
| 4 | 4 | `second_one` | `u32` | little | spec | little-endian u32 `1`, u32 `1` · value `1` |
| 8 | 4 | `sentinel` | `u32` | little | spec | u32 `0xffffffff` · value `4294967295` |
| 12 | 8 | `native_cell` | `bytes[8]` | n/a | spec | eight native bytes |

## `hole_wizard_catalog_tail_short`

Spec §Extrusion feature objects · layout: byte offsets · size: 12 B

The same prefix where the eight native bytes are absent, in a file that states a `swVersion` below 10000, and the `ff fe ff` string marker of the long form does not follow it. The next object or the end of the stream follows it at once.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/hole_data.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_one` | `u32` | little | spec | little-endian u32 `1`, u32 `1` · value `1` |
| 4 | 4 | `second_one` | `u32` | little | spec | little-endian u32 `1`, u32 `1` · value `1` |
| 8 | 4 | `sentinel` | `u32` | little | spec | u32 `0xffffffff` · value `4294967295` |

## `hole_wizard_record_end_sentinel`

Spec §Extrusion feature objects · layout: byte offsets · size: 20 B

The end of a Hole Wizard record after its f64, in place of u32 `1` and eight zero bytes. Zero bytes up to the next object or the end of the stream follow it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/hole_data.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `zeros` | `bytes[16]` | little | spec | sixteen zero bytes |
| 16 | 4 | `sentinel` | `u32` | little | spec | u32 `0xffffffff` after its f64 · value `4294967295` |

## `feature_input_shifted_scalar_trailer`

Spec §2 · layout: byte offsets · size: 35 B

The value-only scalar's fixed trailer prefix. Variable-count feature_input_operand_cell12 records follow at +35.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/relation_records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `zero_prefix` | `bytes[3]` | little | spec | three zero bytes |
| 3 | 4 | `object_id` | `u32` | little | spec | little-endian u32 object identifier at trailer +3 |
| 7 | 14 | `zero_object_tail` | `bytes[14]` | little | spec | fourteen zero bytes at trailer +7 |
| 21 | 6 | `layout_marker` | `bytes[6]` | little | spec | `01 00 00 00 02 00` at trailer +21 |
| 27 | 1 | `role` | `u8` | little | spec | a role byte at trailer +27 |
| 28 | 7 | `zero_tail` | `bytes[7]` | little | spec | seven zero bytes at trailer +28 |

## `feature_input_padded_scalar_cell`

Spec §2 · layout: byte offsets · size: 19 B

Offsets from the end of the 14-byte value-only header: the 18-byte header's last four bytes, the f64, and the opening of a trailer of the first form.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/scalars.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `padding` | `bytes[4]` | little | spec | four zero bytes follow the 14-byte value-only header |
| 4 | 8 | `value` | `f64` | little | spec | the f64 begins at the 18-byte header's end |
| 12 | 3 | `trailer_zero_prefix` | `bytes[3]` | little | spec | the trailer begins after the f64 |
| 15 | 4 | `object_id` | `u32` | little | spec | three zero bytes and the scalar object identifier |

## `feature_input_class_reference_trailer`

Spec §2 · layout: byte offsets · size: 3 B

The opening of a padded value-only scalar's trailer of the second form, at the padded cell's trailer offset. A class declaration's `ff ff` marker can stand where the token is.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/scalars.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `zero` | `u8` | little | spec | with a zero byte and a class token |
| 1 | 2 | `class_reference` | `u16` | little | spec | a class token or class declaration |

## `feature_input_padded_sketch_trailer`

Spec §2 · layout: byte offsets · size: 45 B

Offsets from the end of the f64 behind the zero-padded 22-byte header, in a lane that writes that header. The decoder reads the operand cells and no role.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/scalars.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `zero_prefix` | `bytes[3]` | little | spec | stores three zero bytes |
| 3 | 4 | `object_id` | `u32` | little | spec | the scalar object identifier at trailer +3 |
| 7 | 8 | `zero_object_tail` | `bytes[8]` | little | spec | eight zero bytes at trailer +7 |
| 15 | 6 | `layout_marker` | `bytes[6]` | little | spec | `xx 00 00 00 02 00` or `xx 00 00 00 03 00` at trailer +15 |
| 21 | 1 | `flag` | `u8` | little | spec | a byte `0` or `1` at trailer +21 |
| 22 | 7 | `zero_tail` | `bytes[7]` | little | spec | seven zero bytes at trailer +22 |
| 29 | 8 | `first_operand` | `bytes[8]` | little | spec | two eight-byte operand cells at trailer +29 |
| 37 | 8 | `second_operand` | `bytes[8]` | little | spec | and trailer +37 |

## `feature_input_operand_cell12`

Spec §2 · layout: byte offsets · size: 12 B

Primary and legacy named-scalar operand cell. A lane-local class declaration can begin immediately after this cell.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/scalars.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | little-endian u16 tag at +0 |
| 2 | 2 | `marker_address` | `u16` | little | spec | u16 marker address at +2 |
| 4 | 4 | `reference_sentinel` | `bytes[4]` | little | spec | `ff ff ff ff` at +4 |
| 8 | 4 | `zero_trailer` | `bytes[4]` | little | spec | four zero bytes at +8 |

## `feature_input_scalar_class_prefix`

Spec §2 · layout: byte offsets · size: 8 B

The relation and parameter classes of a sketch dimension's named scalar in the token form; the scalar's name record begins at +8. The parameter-class token at +6 is the two bytes before the name record of every named scalar in the token form. A relation class declared in place ends at +2, and the zero u32 at +2 and the parameter-class token at +6 follow it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/parameter_classes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `relation_class_token` | `u16` | little | spec | the relation class token at prefix +0 |
| 2 | 4 | `zero` | `u32` | little | spec | a zero u32 at prefix +2 |
| 6 | 2 | `parameter_class_token` | `u16` | little | spec | the parameter class token at prefix +6 |

## `outer_header`

Spec §1.1 · layout: byte offsets · size: 8 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `file_id` | `u32` | unstated | spec | The spec states the width but not the byte order of this field, unlike `version` on the same line. |
| 4 | 4 | `version` | `u32` | big | spec | `version` (u32 **big-endian**; observed value `0x00000004`) |

## `block_frame_header`

Spec §1.1 · layout: byte offsets · size: 26 B

Marker-relative zero-extra-length projection of the native ZIP local header; the marker starts four bytes after the substituted local signature. Names and compressed bytes follow this prefix. Existing constant names denote packed ZIP fields.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 6 | `marker` | `bytes[6]` | little | spec | The bytes are 14 00 06 00 08 00 in the native DEFLATE profile. · value `[20, 0, 6, 0, 8, 0]` |
| 6 | 4 | `type_id` | `u32` | little | spec | Low u16 is MS-DOS time; high u16 is MS-DOS date. |
| 10 | 4 | `crc32` | `u32` | little | spec | crc32 u32 LE ; CRC-32 of decompressed payload |
| 14 | 4 | `comp_sz` | `u32` | little | spec | comp_sz u32 LE ; compressed size |
| 18 | 4 | `uncomp_sz` | `u32` | little | spec | uncomp_sz u32 LE ; uncompressed size |
| 22 | 4 | `pre_sz` | `u32` | little | spec | Compatibility projection of adjacent u16 name length and zero u16 extra length. |

## `cache_cell_header`

Spec §1.2 · layout: byte offsets · size: 26 B

Marker-relative prefix. Its packed time/date word copies an attached physical successor local member; it is not selected through the decoded cell name.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 6 | `marker` | `bytes[6]` | little | spec | cache.marker at +0 |
| 6 | 4 | `type_id` | `u32` | little | spec | Packed ZIP modification time/date; no member-family or type discriminator. |
| 10 | 4 | `two_l` | `u32` | little | spec | field@+10 == 2*L |
| 14 | 4 | `half_l` | `u32` | little | spec | field@+14 == L // 2 |
| 18 | 4 | `l` | `u32` | little | spec | field@+18 == L |
| 22 | 4 | `name_len` | `u32` | little | spec | field@+22 == name_len |

## `tail_directory_entry`

Spec §1.3 · layout: byte offsets · size: 40 B

Compatibility scan projection for an empty local member with zero extra length. It is a subset of central-directory fields, not a separate native record family. Bytes after the name belong to the following central record or other archive structure.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 6 | `marker` | `bytes[6]` | little | spec | tail.marker at +0 |
| 6 | 4 | `type_id` | `u32` | little | spec | Packed ZIP modification time/date. |
| 10 | 4 | `zero_at_10` | `u32` | little | spec | ZIP CRC-32 is zero in this empty-member projection. |
| 14 | 4 | `size` | `u32` | little | spec | ZIP compressed size; the raw-DEFLATE empty payload occupies two bytes. |
| 18 | 4 | `zero_at_18` | `u32` | little | spec | ZIP uncompressed size is zero in this empty-member projection. |
| 22 | 4 | `name_len` | `u32` | little | spec | Packed name length u16 plus zero extra length u16. |
| 26 | 14 | `descriptor` | `bytes[14]` | little | spec | Five ZIP fields, individually defined by zip_central_descriptor. |

## `zip_local_header`

Spec §1.1 · layout: byte offsets · size: 30 B

Complete ZIP local header from its substituted signature. Name, extra bytes, then compressed data follow.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `signature` | `bytes[4]` | little | spec | \| +0 \| bytes[4] \| signature \| |
| 4 | 2 | `version_needed` | `u16` | little | spec | \| +4 \| u16 \| version_needed \| |
| 6 | 2 | `flags` | `u16` | little | spec | \| +6 \| u16 \| flags \| |
| 8 | 2 | `method` | `u16` | little | spec | \| +8 \| u16 \| method \| |
| 10 | 2 | `mod_time` | `u16` | little | spec | \| +10 \| u16 \| mod_time \| |
| 12 | 2 | `mod_date` | `u16` | little | spec | \| +12 \| u16 \| mod_date \| |
| 14 | 4 | `crc32` | `u32` | little | spec | \| +14 \| u32 \| crc32 \| |
| 18 | 4 | `comp_sz` | `u32` | little | spec | \| +18 \| u32 \| comp_sz \| |
| 22 | 4 | `uncomp_sz` | `u32` | little | spec | \| +22 \| u32 \| uncomp_sz \| |
| 26 | 2 | `name_len` | `u16` | little | spec | \| +26 \| u16 \| name_len \| |
| 28 | 2 | `extra_len` | `u16` | little | spec | \| +28 \| u16 \| extra_len \| |

## `zip_central_header`

Spec §1.3 · layout: byte offsets · size: 46 B

Complete ZIP central header from its substituted signature. Name, extra bytes, then comment follow. Local offset is relative to archive base at absolute file offset 8.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `signature` | `bytes[4]` | little | spec | \| +0 \| bytes[4] \| signature \| |
| 4 | 2 | `version_made_by` | `u16` | little | spec | \| +4 \| u16 \| version_made_by \| |
| 6 | 2 | `version_needed` | `u16` | little | spec | \| +6 \| u16 \| version_needed \| |
| 8 | 2 | `flags` | `u16` | little | spec | \| +8 \| u16 \| flags \| |
| 10 | 2 | `method` | `u16` | little | spec | \| +10 \| u16 \| method \| |
| 12 | 2 | `mod_time` | `u16` | little | spec | \| +12 \| u16 \| mod_time \| |
| 14 | 2 | `mod_date` | `u16` | little | spec | \| +14 \| u16 \| mod_date \| |
| 16 | 4 | `crc32` | `u32` | little | spec | \| +16 \| u32 \| crc32 \| |
| 20 | 4 | `comp_sz` | `u32` | little | spec | \| +20 \| u32 \| comp_sz \| |
| 24 | 4 | `uncomp_sz` | `u32` | little | spec | \| +24 \| u32 \| uncomp_sz \| |
| 28 | 2 | `name_len` | `u16` | little | spec | \| +28 \| u16 \| name_len \| |
| 30 | 2 | `extra_len` | `u16` | little | spec | \| +30 \| u16 \| extra_len \| |
| 32 | 2 | `comment_len` | `u16` | little | spec | \| +32 \| u16 \| comment_len \| |
| 34 | 2 | `disk_start` | `u16` | little | spec | \| +34 \| u16 \| disk_start \| |
| 36 | 2 | `internal_attrs` | `u16` | little | spec | \| +36 \| u16 \| internal_attrs \| |
| 38 | 4 | `external_attrs` | `u32` | little | spec | \| +38 \| u32 \| external_attrs \| |
| 42 | 4 | `local_offset` | `u32` | little | spec | \| +42 \| u32 \| local_offset \| |

## `zip_central_descriptor`

Spec §1.3 · layout: byte offsets · size: 14 B

Final fourteen fixed bytes of a ZIP central header, beginning at central signature plus 32.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `comment_len` | `u16` | little | spec | \| +0 \| u16 \| comment_len \| |
| 2 | 2 | `disk_start` | `u16` | little | spec | \| +2 \| u16 \| disk_start \| |
| 4 | 2 | `internal_attrs` | `u16` | little | spec | \| +4 \| u16 \| internal_attrs \| |
| 6 | 4 | `external_attrs` | `u32` | little | spec | \| +6 \| u32 \| external_attrs \| |
| 10 | 4 | `local_offset` | `u32` | little | spec | \| +10 \| u32 \| local_offset \| |

## `zlb_wrapper_header`

Spec §1 · layout: byte offsets · size: 24 B

Fixed prefix only; the zlib member follows and an 8-byte trailer closes the wrapper.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `magic` | `bytes[16]` | little | spec | The wrapper is the 16-byte magic `23 1d d5 71 da 81 48 a2 a8 58 98 b2 1b 89 ef 99` · value `[35, 29, 213, 113, 218, 129, 72, 162, 168, 88, 152, 178, 27, 137, 239, 153]` |
| 16 | 4 | `uncompressed_size` | `u32` | little | spec | followed by the uncompressed byte count as u32 LE |
| 20 | 4 | `zlib_member_size` | `u32` | little | spec | the complete zlib-member byte count as u32 LE |

## `parasolid_chain_section_header`

Spec §1 · layout: byte offsets · size: 20 B

The chain length is followed by the wrapper magic; frame headers and zero padding follow.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/parasolid.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `chain_len` | `u32` | little | spec | `chain_len` is the number of bytes after the `chain_len` field and before the next `chain_len` field, or the end of the payload |
| 4 | 16 | `magic` | `bytes[16]` | little | spec | The magic is the same 16-byte value as the compound wrapper. · value `[35, 29, 213, 113, 218, 129, 72, 162, 168, 88, 152, 178, 27, 137, 239, 153]` |

## `parasolid_chain_frame_header`

Spec §1 · layout: byte offsets · size: 8 B

The zlib member immediately follows this fixed header and occupies the declared member size.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/parasolid.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `uncompressed_size` | `u32` | little | spec | Each frame inflates to exactly `uncompressed_size` |
| 4 | 4 | `zlib_member_size` | `u32` | little | spec | the declared member extent is the complete zlib member |

## `current_extended_zero_tail_92_profile_curve`

Spec §2 · layout: byte offsets · size: 92 B

Endpoint values are zero-based positions in the feature-owned coordinate-bearing geometry roster; the following bytes may be relation payload.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A current- or extended-prefix zero-tail 92-byte profile curve |
| 5 | 12 | `header` | `bytes[12]` | little | spec | A coordinate-bearing marker has the 12-byte prefix · value `[255, 255, 255, 255, 255, 255, 255, 255, 0, 0, 128, 191]` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value `0`, `1`, or `2` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` · value `[4, 0, 2, 0]` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | state u16 `1` · value `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` · value `[0, 0, 128, 191, 0, 0, 4, 0]` |
| 48 | 8 | `state_scalar` | `f64` | little | spec | f64 `1` · value `1.0` |
| 56 | 8 | `zero_endpoint_prefix` | `bytes[8]` | little | spec | zero bytes at marker +56 through +63 · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 64 | 2 | `endpoint_first` | `u16` | little | spec | zero-based positions in the feature-owned coordinate-bearing geometry roster |
| 66 | 2 | `endpoint_second` | `u16` | little | spec | zero-based positions in the feature-owned coordinate-bearing geometry roster |
| 68 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` · value `1` |
| 72 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` · value `-1.0` |
| 80 | 12 | `zero_tail` | `bytes[12]` | little | spec | twelve zero bytes at marker +80 · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

Unstated regions:

- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_wide_104_profile_curve`

Spec §2 · layout: byte offsets · size: 104 B

The endpoint fields are zero-based ordinals in the feature-owned coordinate-bearing geometry roster.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix 104-byte wide indexed profile curve |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind u32 `0`, `1`, or `2` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `profile_selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 8 | `zero_endpoint_prefix` | `bytes[8]` | little | spec | zero bytes at marker +56 through +63 and +80 through +87 |
| 64 | 2 | `endpoint_first` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 66 | 2 | `endpoint_second` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 68 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +68 |
| 72 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +72 |
| 80 | 8 | `zero_trailer_prefix` | `bytes[8]` | little | spec | zero bytes at marker +56 through +63 and +80 through +87 |
| 88 | 4 | `trailer_tag0` | `bytes[4]` | little | spec | `00 00 01 00` at marker +88 and +92 |
| 92 | 4 | `trailer_tag1` | `bytes[4]` | little | spec | `00 00 01 00` at marker +88 and +92 |
| 96 | 4 | `zero_trailer_suffix` | `bytes[4]` | little | spec | zero bytes at marker +96 through +99 |
| 100 | 4 | `identity` | `u32` | little | spec | u32 `1` at marker +100 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this profile layout.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `legacy_wide_112_profile_roster_curve`

Spec §2 · layout: byte offsets · size: 112 B

The endpoint fields are zero-based ordinals in the complete feature-owned coordinate-bearing geometry roster; this state-zero trailer is distinct from the object-index wide curve trailer.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix 112-byte profile-roster curve |
| 17 | 4 | `native_kind` | `u32` | little | spec | native kind u32 `0`, `1`, or `2` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 8 | `zero_endpoint_prefix` | `bytes[8]` | little | spec | eight zero bytes at marker +56 |
| 64 | 2 | `endpoint_first` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 66 | 2 | `endpoint_second` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 68 | 4 | `endpoint_selector` | `u32` | little | spec | Marker +68 stores u32 `1` |
| 72 | 8 | `signed_selector` | `f64` | little | spec | marker +72 stores f64 `-1` |
| 80 | 4 | `trailer_selector` | `i32` | little | spec | marker +80 stores selector i32 `-1` or `1` |
| 84 | 2 | `local_state` | `u16` | little | spec | marker +84 stores zero u16 |
| 86 | 16 | `reference_sentinels` | `i32[4]` | little | spec | Four i32 `-2` reference sentinels occupy marker +86 through +101 |
| 102 | 2 | `zero_trailer` | `bytes[2]` | little | spec | marker +102 stores zero u16 |
| 104 | 4 | `identity_first` | `u32` | little | spec | distinct non-sentinel u32 identities occupy marker +104 and +108 |
| 108 | 4 | `identity_second` | `u32` | little | spec | distinct non-sentinel u32 identities occupy marker +104 and +108 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this profile layout.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `legacy_wide_104_profile_roster_curve`

Spec §2 · layout: byte offsets · size: 104 B

The endpoint fields are zero-based ordinals in the complete feature-owned coordinate-bearing geometry roster.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix 104-byte profile-roster curve |
| 17 | 4 | `native_kind` | `u32` | little | spec | native kind u32 `0`, `1`, or `2` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 8 | `zero_endpoint_prefix` | `bytes[8]` | little | spec | eight zero bytes at marker +56 |
| 64 | 2 | `endpoint_first` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 66 | 2 | `endpoint_second` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 68 | 4 | `endpoint_selector` | `u32` | little | spec | Marker +68 stores u32 `1` |
| 72 | 8 | `signed_selector` | `f64` | little | spec | marker +72 stores f64 `-1` |
| 80 | 8 | `zero_trailer_prefix` | `bytes[8]` | little | spec | marker +80 through +87 are zero |
| 88 | 4 | `local_id` | `u32` | little | spec | marker +88 stores the marker local identifier |
| 92 | 4 | `zero_trailer_gap` | `bytes[4]` | little | spec | marker +92 through +95 are zero |
| 96 | 4 | `trailer_tag` | `u32` | little | spec | marker +96 stores u32 `4` |
| 100 | 4 | `next_object_index` | `u32` | little | spec | marker +100 stores u32 `1` |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this profile layout.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_geometry_104_indexed_arc`

Spec §2 · layout: byte offsets · size: 104 B

Distinct endpoint indices define a minor arc; equal endpoint indices use the extended full-circle layout.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A second extended-prefix kind `0` geometry-locus 104-byte bounded-arc form |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind `0` geometry-locus |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry-locus 104-byte bounded-arc form |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector bytes `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | endpoint indices at marker +56 and +58 are zero-based positions |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | endpoint indices at marker +56 and +58 are zero-based positions |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +60 |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | f64 `-1` at marker +64 |
| 72 | 4 | `arc_selector` | `i32` | little | spec | signed selector `1` or `-1` at marker +72 |
| 76 | 2 | `center_index` | `u16` | little | spec | u16 center index at marker +76 |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | four i32 `-2` cells |
| 94 | 2 | `terminator` | `u16` | little | spec | marker +94 is zero u16 |
| 96 | 8 | `trailer_identities` | `u32[2]` | little | spec | two u32 trailer identities are at marker +96 and +100 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this geometry-locus layout.
- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_geometry_104_indexed_circle`

Spec §2 · layout: byte offsets · size: 104 B

The equal radial indices and the center index are zero-based positions in the points of the feature.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix kind `1` geometry-locus 104-byte record |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind `1` geometry-locus · value `1` |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry-locus 104-byte record · value `[5, 0, 1, 0]` |
| 27 | 2 | `role` | `u16` | little | spec | same fixed header · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | same fixed header |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector · value `[0, 0, 128, 191, 0, 0, 4, 0]` |
| 48 | 8 | `state_value` | `f64` | little | spec | state · value `1.0` |
| 56 | 2 | `radial_index` | `u16` | little | spec | same nonzero zero-based radial index |
| 58 | 2 | `radial_index_repeat` | `u16` | little | spec | same nonzero zero-based radial index |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | endpoint selector · value `1` |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | signed-radius selector · value `-1.0` |
| 72 | 4 | `arc_selector` | `i32` | little | spec | signed selector `-1` or `1` |
| 76 | 2 | `center_index` | `u16` | little | spec | zero-based center index |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | reference sentinels · value `[254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255]` |
| 94 | 2 | `terminator` | `u16` | little | spec | zero terminator · value `0` |
| 96 | 8 | `trailer_identities` | `u32[2]` | little | spec | trailer identities |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this geometry-locus layout.
- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `current_profile_104_indexed_circle`

Spec §2 · layout: byte offsets · size: 104 B

The repeated radial index and the center index at +76 are zero-based positions in the points of the feature.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | 104-byte compact profile-locus full circle |
| 17 | 4 | `native_kind` | `u32` | little | spec | current prefix with native code `1` · value `1` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile-locus full circle · value `[4, 0, 2, 0]` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | u16 `1` at marker +29 · value `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 · value `[0, 0, 128, 191, 0, 0, 4, 0]` |
| 48 | 8 | `state_scalar` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `radial_index` | `u16` | little | spec | equal nonzero u16 values at marker +56 and marker +58 |
| 58 | 2 | `radial_index_repeat` | `u16` | little | spec | equal nonzero u16 values at marker +56 and marker +58 |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +60 · value `1` |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | f64 `-1` at marker +64 · value `-1.0` |
| 72 | 4 | `arc_selector` | `i32` | little | spec | signed selector `1` or `-1` |
| 76 | 2 | `center_index` | `u16` | little | spec | Marker +76 stores the index of the center |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | four `fe ff ff ff` sentinels · value `[254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255]` |
| 94 | 2 | `terminator` | `u16` | little | spec | zero u16 at marker +94 · value `0` |
| 96 | 8 | `trailer_identities` | `u32[2]` | little | spec | trailer identities |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `current_profile_circle_dimension`

Spec §2 · layout: byte offsets · size: 145 B

The repeated radial index and the center index at +76 are zero-based positions in the points of the feature.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | current-prefix kind `1` profile-locus circle-dimension record |
| 17 | 4 | `native_kind` | `u32` | little | spec | current-prefix kind `1` profile-locus circle-dimension record · value `1` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile-locus · value `[4, 0, 2, 0]` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | u16 `1` at marker +29 · value `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 · value `[0, 0, 128, 191, 0, 0, 4, 0]` |
| 48 | 8 | `state_scalar` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `radial_index` | `u16` | little | spec | equal nonzero u16 values at marker +56 and marker +58 |
| 58 | 2 | `radial_index_repeat` | `u16` | little | spec | equal nonzero u16 values at marker +56 and marker +58 |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +60 · value `1` |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | f64 `-1` at marker +64 · value `-1.0` |
| 72 | 4 | `arc_selector` | `i32` | little | spec | signed selector `1` or `-1` at marker +72 |
| 76 | 2 | `center_index` | `u16` | little | spec | the center index at marker +76 |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | four `fe ff ff ff` sentinels · value `[254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255]` |
| 94 | 32 | `zero_trailer` | `bytes[32]` | little | spec | Marker +94 through marker +125 are zero · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 126 | 2 | `dimension_kind` | `u16` | little | spec | Marker +126 stores u16 `2` or `4` |
| 128 | 4 | `class_marker` | `bytes[4]` | little | spec | the class marker · value `[255, 255, 1, 0]` |
| 132 | 2 | `class_length` | `u16` | little | spec | length `11` · value `11` |
| 134 | 11 | `class_name` | `bytes[11]` | little | spec | class name `sgCircleDim` · value `[115, 103, 67, 105, 114, 99, 108, 101, 68, 105, 109]` |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_profile_104_indexed_arc`

Spec §2 · layout: byte offsets · size: 104 B

Distinct endpoint indices define a minor arc; one less than the smaller endpoint index selects the center under the profile-locus fallback rules.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix kind `0` bounded curve in the 104-byte compact indexed layout |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind `0` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | The profile-locus form carries selector `00 00 04 00` at marker +35 · value `[4, 0, 2, 0]` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | role u16 `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` · value `[0, 0, 128, 191, 0, 0, 4, 0]` |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | zero-based coordinate-roster endpoint indices at marker +56 and +58 |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | zero-based coordinate-roster endpoint indices at marker +56 and +58 |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +60 · value `1` |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | f64 `-1` at marker +64 · value `-1.0` |
| 72 | 4 | `arc_selector` | `i32` | little | spec | signed selector `1` or `-1` at marker +72 |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | four i32 `-2` cells · value `[255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255, 254]` |
| 94 | 2 | `terminator` | `u16` | little | spec | marker +94 is zero u16 · value `0` |
| 96 | 8 | `trailer_identities` | `u32[2]` | little | spec | two u32 trailer identities are at marker +96 and +100 |

Unstated regions:

- `76..78` (2 B): The profile-locus arc does not use the geometry-locus center-index field.
- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this profile-locus layout.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_profile_terminal_102_indexed_arc`

Spec §2 · layout: byte offsets · size: 102 B

The terminal record uses the same center resolution as the 104-byte compact indexed profile arc and has no following sketch marker.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix kind `0` profile-locus terminal 102-byte bounded-arc record |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind `0` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile-locus · value `[4, 0, 2, 0]` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | role u16 `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | the same header · value `[0, 0, 128, 191, 0, 0, 4, 0]` |
| 48 | 8 | `state_value` | `f64` | little | spec | same header · value `1.0` |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | same header, endpoint indices, arc selectors, and reference sentinels as the 104-byte compact indexed arc |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | same header, endpoint indices, arc selectors, and reference sentinels as the 104-byte compact indexed arc |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | same header, endpoint indices, arc selectors, and reference sentinels as the 104-byte compact indexed arc · value `1` |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | same header, endpoint indices, arc selectors, and reference sentinels as the 104-byte compact indexed arc · value `-1.0` |
| 72 | 4 | `arc_selector` | `i32` | little | spec | same header, endpoint indices, arc selectors, and reference sentinels as the 104-byte compact indexed arc |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | same header, endpoint indices, arc selectors, and reference sentinels as the 104-byte compact indexed arc · value `[255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255, 254, 255, 255, 255, 254]` |
| 94 | 8 | `zero_tail` | `bytes[8]` | little | spec | Marker +94 through marker +101 are zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0]` |

Unstated regions:

- `76..78` (2 B): The profile-locus arc does not use the geometry-locus center-index field.
- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this profile-locus layout.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_geometry_116_indexed_arc`

Spec §2 · layout: byte offsets · size: 116 B

The relation tail is bounded by the following sketch marker at +116.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The same geometry-locus arc header has a 116-byte relation-tail form |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind `0` geometry-locus |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry-locus 104-byte bounded-arc form |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector bytes `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | endpoint indices at marker +56 and +58 are zero-based positions |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | endpoint indices at marker +56 and +58 are zero-based positions |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +60 |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | f64 `-1` at marker +64 |
| 72 | 4 | `arc_selector` | `i32` | little | spec | signed selector `1` or `-1` at marker +72 |
| 76 | 2 | `center_index` | `u16` | little | spec | u16 center index at marker +76 |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | four i32 `-2` cells |
| 94 | 8 | `relation_tail_padding` | `bytes[8]` | little | spec | zero bytes at marker +94 through +101 |
| 102 | 4 | `relation_kind` | `u32` | little | spec | u32 `4` at marker +102 |
| 106 | 6 | `relation_padding` | `bytes[6]` | little | spec | zero bytes at marker +106 through +111 |
| 112 | 4 | `following_object_index` | `u32` | little | spec | nonzero, non-null u32 object index at marker +112 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this geometry-locus layout.
- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `compact_indexed_curve_continuation120`

Spec §2 · layout: byte offsets · size: 122 B

A valid class declaration may begin at the record boundary +122.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended- or current-prefix compact indexed curve |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind u32 `0`, `1`, or `2` |
| 23 | 4 | `locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | zero-based coordinate-roster ordinals at marker +56 and +58 |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | zero-based coordinate-roster ordinals at marker +56 and +58 |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +60 |
| 64 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +64 |
| 72 | 48 | `continuation_padding` | `bytes[48]` | little | spec | 48 zero bytes from marker +72 through +119 |
| 120 | 2 | `continuation_kind` | `u16` | little | spec | Marker +120 stores a nonzero, non-null u16 continuation discriminator |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this indexed curve layout.
- `21..23` (2 B): The locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `compact_legacy_140_relation_display_curve`

Spec §2 · layout: byte offsets · size: 140 B

The endpoint ordinals use the complete feature-local marker roster; relation endpoints make this a display carrier.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix 140-byte relation-display profile curve |
| 5 | 8 | `header` | `bytes[8]` | little | spec | Its header at marker +5 is eight `ff` bytes · value `[255, 255, 255, 255, 255, 255, 255, 255]` |
| 13 | 4 | `shared_selector` | `bytes[4]` | little | spec | shared selector at marker +13 is `00 00 80 bf` · value `[0, 0, 128, 191]` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native code `1` · value `1` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` · value `[4, 0, 2, 0]` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 `1` at marker +27 and +29 · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 `1` at marker +27 and +29 · value `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 · value `[0, 0, 128, 191, 0, 0, 4, 0]` |
| 48 | 8 | `state_scalar` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | distinct u16 endpoint ordinals at marker +56 and +58 |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | distinct u16 endpoint ordinals at marker +56 and +58 |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +60 · value `1` |
| 64 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +64 · value `-1.0` |
| 72 | 48 | `continuation_padding` | `bytes[48]` | little | spec | zero bytes from marker +72 through +119 |
| 120 | 2 | `continuation_kind` | `u16` | little | spec | nonzero, non-null u16 at marker +120 |
| 122 | 2 | `continuation_selector` | `bytes[2]` | little | spec | nonzero, non-null two-byte selector at marker +122 |
| 124 | 4 | `zero_selector_prefix` | `bytes[4]` | little | spec | four zero bytes at marker +124 · value `[0, 0, 0, 0]` |
| 128 | 4 | `relation_selectors` | `bytes[4]` | little | spec | two distinct nonzero, non-null two-byte selector tags at marker +128 |
| 132 | 8 | `continuation_tail` | `bytes[8]` | little | spec | `ff fe ff 02 44 00 31 00` at marker +132 · value `[255, 254, 255, 2, 68, 0, 49, 0]` |

Unstated regions:

- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `current_terminal_relation_carrier`

Spec §2 · layout: byte offsets · size: 136 B

The class declaration begins at the record boundary +136 and is owned by the matching feature relation.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A current-prefix terminal relation carrier |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind u32 `2` |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 8 | `zero_endpoint_prefix` | `bytes[8]` | little | spec | eight zero bytes at marker +56 |
| 64 | 4 | `terminal_header` | `bytes[4]` | little | spec | `01 00 01 00` at marker +64 |
| 68 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +68 |
| 72 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +72 |
| 80 | 4 | `terminal_selector` | `u32` | little | spec | u32 `1` at marker +80 |
| 84 | 2 | `terminal_state` | `u16` | little | spec | zero u16 at marker +84 |
| 86 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | four i32 `-2` cells at marker +86 |
| 102 | 32 | `zero_tail` | `bytes[32]` | little | spec | 32 zero bytes at marker +102 |
| 134 | 2 | `terminal_tag` | `u16` | little | spec | u16 `3` at marker +134 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this relation carrier.
- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_geometry_terminal_circle_dimension_tail`

Spec §2 · layout: byte offsets · size: 160 B

The repeated radial index and the center index at +76 are zero-based positions in the points of the feature.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An equal-index geometry-locus circle uses a terminal dimension tail |
| 17 | 4 | `native_kind` | `u32` | little | spec | extended-prefix kind `0` geometry-locus record |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | 104-byte compact indexed layout |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values are `1` |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values are `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector bytes at marker +31 are `00 00 80 bf 00 00 04 00` |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | Marker +56 and marker +58 contain the same nonzero index of the radial point |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | Marker +56 and marker +58 contain the same nonzero index of the radial point |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | marker +60 stores u32 `1` |
| 64 | 8 | `signed_radius_selector` | `f64` | little | spec | marker +64 stores f64 `-1` |
| 72 | 4 | `arc_selector` | `i32` | little | spec | marker +72 stores signed selector `1` or `-1` |
| 76 | 2 | `center_index` | `u16` | little | spec | Marker +76 stores the u16 index of the center |
| 78 | 16 | `reference_sentinels` | `bytes[16]` | little | spec | marker +78 contains four i32 `-2` cells |
| 94 | 34 | `terminal_padding` | `bytes[34]` | little | spec | marker +94 through +127 are zero |
| 128 | 2 | `dimension_kind` | `u16` | little | spec | marker +128 stores u16 `4` |
| 130 | 4 | `reference` | `u32` | little | spec | marker +130 stores a nonzero, non-null u32 reference |
| 134 | 2 | `dimension_state` | `u16` | little | spec | marker +134 stores zero u16 |
| 136 | 4 | `dimension_value` | `u32` | little | spec | marker +136 stores a nonzero, non-null u32 value |
| 140 | 8 | `dimension_suffix` | `bytes[8]` | little | spec | marker +140 through +147 stores `ff fe ff 02 44 00 31 00` |
| 148 | 8 | `trailing_value` | `f64` | little | spec | marker +148 stores f64 `2` |
| 156 | 4 | `terminal_sentinel` | `bytes[4]` | little | spec | marker +156 through +159 are `ff` |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this geometry-locus layout.
- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_selector44_indexed_line_continuation`

Spec §2 · layout: byte offsets · size: 84 B

The endpoint fields are zero-based indices in the feature-owned coordinate-bearing point roster.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix kind-`0` selector-`44` indexed line |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind-`0` selector-`44` indexed line |
| 23 | 4 | `locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` or geometry locus `05 00 01 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector bytes `00 00 80 bf 00 00 44 00` at marker +31 |
| 39 | 9 | `continuation_header` | `bytes[9]` | little | spec | A continuation ending instead stores `00 00 01 00 00 00 00 00 00` at marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | distinct zero-based indices in the feature-owned coordinate-bearing point roster |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | distinct zero-based indices in the feature-owned coordinate-bearing point roster |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | Marker +60 stores u32 `1` |
| 64 | 8 | `signed_selector` | `f64` | little | spec | marker +64 stores f64 `-1` |
| 72 | 12 | `continuation_body` | `bytes[12]` | little | spec | `00 00 01 00 02 00 00 00 02 00 00 00` at marker +72 through +83 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this indexed-line layout.
- `21..23` (2 B): The locus begins at +23; bytes +21 through +22 are reserved.

## `extended_selector44_indexed_line_control_terminal`

Spec §2 · layout: byte offsets · size: 170 B

The endpoint fields are zero-based indices in the feature-owned coordinate-bearing point roster.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix kind-`0` selector-`44` indexed line |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind-`0` selector-`44` indexed line |
| 23 | 4 | `locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` or geometry locus `05 00 01 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector bytes `00 00 80 bf 00 00 44 00` at marker +31 |
| 39 | 9 | `terminal_prefix` | `bytes[9]` | little | spec | Both terminal endings store zero bytes at marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | distinct zero-based indices in the feature-owned coordinate-bearing point roster |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | distinct zero-based indices in the feature-owned coordinate-bearing point roster |
| 60 | 4 | `endpoint_selector` | `u32` | little | spec | Marker +60 stores u32 `1` |
| 64 | 8 | `signed_selector` | `f64` | little | spec | marker +64 stores f64 `-1` |
| 72 | 70 | `terminal_padding` | `bytes[70]` | little | spec | A control terminal ending stores zero bytes at marker +72 through +141 |
| 142 | 2 | `terminal_tag` | `bytes[2]` | little | spec | `08 80` at marker +142 through +143 |
| 144 | 10 | `terminal_suffix` | `bytes[10]` | little | spec | zero bytes at marker +144 through +153 |
| 154 | 16 | `control_sequence` | `bytes[16]` | little | spec | the control sequence `01 00 01 00 02 00 00 00 03 00 00 00 02 00 00 00` at marker +154 through +169 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this indexed-line layout.
- `21..23` (2 B): The locus begins at +23; bytes +21 through +22 are reserved.

## `extended_terminal_164_wide_profile_curve`

Spec §2 · layout: byte offsets · size: 164 B

The endpoint fields are zero-based ordinals in the feature-owned coordinate-bearing geometry roster.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix terminal 164-byte wide indexed profile curve |
| 17 | 4 | `native_kind` | `u32` | little | spec | kind u32 `0`, `1`, or `2` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 29 | 2 | `state` | `u16` | little | spec | role and state u16 values `1` at marker +27 and +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 8 | `zero_endpoint_prefix` | `bytes[8]` | little | spec | zero bytes at marker +56 through +63 |
| 64 | 2 | `endpoint_first` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 66 | 2 | `endpoint_second` | `u16` | little | spec | zero-based coordinate-roster endpoint ordinals at marker +64 and +66 |
| 68 | 4 | `endpoint_selector` | `u32` | little | spec | u32 `1` at marker +68 |
| 72 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +72 |
| 80 | 54 | `zero_trailer` | `bytes[54]` | little | spec | zero bytes from marker +80 through +133 |
| 134 | 2 | `terminal_state` | `u16` | little | spec | u16 `3` at marker +134 |
| 136 | 8 | `zero_terminal_padding` | `bytes[8]` | little | spec | eight zero bytes at marker +136 |
| 144 | 4 | `null_identity` | `u32` | little | spec | the null u32 identity at marker +144 |
| 148 | 16 | `zero_terminal_suffix` | `bytes[16]` | little | spec | 16 zero bytes at marker +148 |

Unstated regions:

- `5..17` (12 B): The marker header does not define bytes +5 through +16 for this profile layout.
- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `legacy_140_single_incidence_profile_point`

Spec §2 · layout: byte offsets · size: 140 B

The record emits a point. The fixed layout includes the single-incidence and shared-f32 variants with their complete identity trailers.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The legacy prefix has a 140-byte single-incidence profile-point record |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native code u32 at marker +17 |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 through +22 |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `zero_state` | `u16` | little | spec | zero state u16 at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 39 | 9 | `zero_state_prefix` | `bytes[9]` | little | spec | f64 `1` at marker +48 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 74 | 2 | `zero_link_prefix` | `u16` | little | spec | Marker +74 is zero |
| 76 | 2 | `link_state` | `u16` | little | spec | native code and link-state u16 pairs `(0, 2)`, `(1, 2)`, or `(2, 1)` |
| 78 | 12 | `incidence_cell` | `bytes[12]` | little | spec | One 12-byte incidence cell at marker +78 |
| 90 | 6 | `link_terminator` | `bytes[6]` | little | spec | The terminator `fe ff ff ff 00 00` begins at marker +90 |
| 96 | 32 | `trailer_prefix` | `bytes[32]` | little | spec | zero bytes from marker +96 through +127 |
| 128 | 4 | `identity_first` | `u32` | little | spec | a nonzero, non-null u32 identity at marker +128 |
| 132 | 4 | `trailer_middle` | `bytes[4]` | little | spec | A paired trailer can also use the marker +128 identity and zero bytes at marker +132 through +135 |
| 136 | 4 | `identity_second` | `u32` | little | spec | a distinct nonzero, non-null u32 identity at marker +136 |

## `legacy_144_single_incidence_profile_point`

Spec §2 · layout: byte offsets · size: 144 B

The record emits a point. Its terminal identity and next-marker boundary are four bytes beyond the 140-byte shared-f32 form.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | 144-byte shared-f32 single-incidence profile point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native code `1` · value `1` |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 through +22 |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `zero_state` | `u16` | little | spec | zero state u16 at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 39 | 9 | `zero_state_prefix` | `bytes[9]` | little | spec | f64 `1` at marker +48 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 74 | 2 | `zero_link_prefix` | `u16` | little | spec | Marker +74 is zero |
| 76 | 2 | `link_state` | `u16` | little | spec | link-state u16 `1`, `2`, or `3` |
| 78 | 12 | `incidence_cell` | `bytes[12]` | little | spec | One 12-byte incidence cell at marker +78 |
| 90 | 4 | `zero_post_cell` | `bytes[4]` | little | spec | Four zero bytes occupy marker +90 through +93 |
| 94 | 6 | `link_terminator` | `bytes[6]` | little | spec | The terminator `fe ff ff ff 00 00` begins at marker +94 |
| 100 | 40 | `trailer_prefix` | `bytes[40]` | little | spec | zero bytes from marker +100 through +139 |
| 140 | 4 | `identity` | `u32` | little | spec | a nonzero, non-null u32 identity at marker +140 |

## `legacy_geometry_locus_alternate_134_point`

Spec §2 · layout: byte offsets · size: 134 B

The two fixed tails select an alternate-tag coordinate point; the next sketch marker begins at +134.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix geometry-locus alternate-tag point family |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value `0`, `1`, or `2` |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 and +22 |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` at marker +23 |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state` | `u16` | little | spec | state u16 `1` at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` or `00 00 80 bf 00 00 05 00` at marker +31 |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | zero bytes from marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `12 00`, `13 00`, or `16 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 74 | 10 | `tail_selector` | `bytes[10]` | little | spec | The 134-byte forms store either a nonzero, non-null u16 count at marker +74 |
| 84 | 4 | `tail_sentinel` | `i32` | little | spec | Both forms store i32 `-2` at marker +84 · value `-2` |
| 88 | 42 | `zero_trailer` | `bytes[42]` | little | spec | zero bytes from marker +88 through +129 |
| 130 | 4 | `identity` | `u32` | little | spec | a u32 value other than `ffff` at marker +130 |

## `legacy_geometry_locus_alternate_138_point`

Spec §2 · layout: byte offsets · size: 138 B

The repeated identity at +134 is the following marker's object identifier.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix geometry-locus alternate-tag point family |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value `0`, `1`, or `2` |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 and +22 |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` at marker +23 |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state` | `u16` | little | spec | state u16 `1` at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` or `00 00 80 bf 00 00 05 00` at marker +31 |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | zero bytes from marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `12 00`, `13 00`, or `16 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 74 | 10 | `zero_and_state` | `bytes[10]` | little | spec | The 138-byte form stores zero at marker +74 |
| 84 | 4 | `tail_sentinel` | `i32` | little | spec | i32 `-2` at marker +84 · value `-2` |
| 88 | 36 | `zero_identity_prefix` | `bytes[36]` | little | spec | zero bytes from marker +88 through +123 |
| 124 | 4 | `identity_first` | `u32` | little | spec | nonzero non-null u32 identities at marker +124 and +130 |
| 128 | 2 | `zero_before_identity_second` | `bytes[2]` | little | spec | zero bytes at marker +128 and +129 |
| 130 | 4 | `identity_second` | `u32` | little | spec | nonzero non-null u32 identities at marker +124 and +130 |
| 134 | 4 | `following_identity` | `u32` | little | spec | the marker +130 identity again at marker +134 |

## `legacy_geometry_locus_alternate_154_point`

Spec §2 · layout: byte offsets · size: 154 B

The two mixed-selector incidence cells identify the point record; they do not define curve endpoints.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix geometry-locus alternate-tag point family |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value `0`, `1`, or `2` |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 and +22 |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` at marker +23 |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state` | `u16` | little | spec | state u16 `1` at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` or `00 00 80 bf 00 00 05 00` at marker +31 |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | zero bytes from marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `12 00`, `13 00`, or `16 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 74 | 2 | `zero_link_prefix` | `bytes[2]` | little | spec | The 154-byte form stores zero at marker +74 |
| 76 | 2 | `link_count` | `u16` | little | spec | link count u16 `2` at marker +76 · value `2` |
| 78 | 12 | `incidence_first` | `bytes[12]` | little | spec | two typed 12-byte incidence cells at marker +78 and +90 |
| 90 | 12 | `incidence_second` | `bytes[12]` | little | spec | two typed 12-byte incidence cells at marker +78 and +90 |
| 102 | 6 | `link_terminator` | `bytes[6]` | little | spec | The terminator `00 00 fe ff ff ff` begins at marker +102 |
| 108 | 42 | `zero_trailer` | `bytes[42]` | little | spec | marker +108 through +149 are zero |
| 150 | 4 | `record_identity` | `u32` | little | spec | marker +150 stores a u32 value other than `ffff` |

## `extended_scaled_146_profile_point`

Spec §2 · layout: byte offsets · size: 146 B

The record emits a point; its link count is twice the trailer state.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A scaled extended-prefix 146-byte linked profile-point record |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | the little-endian f32 `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `0` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state_at_29` | `u16` | little | spec | zero state u16 at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 74 | 2 | `zero_link_prefix` | `bytes[2]` | little | spec | Marker +74 is zero |
| 76 | 2 | `link_count` | `u16` | little | spec | Marker +76 stores a link count equal to twice the u16 trailer state at marker +134 |
| 78 | 8 | `incidence_first` | `bytes[8]` | little | spec | incidence cells at marker +78 and +86 |
| 86 | 8 | `incidence_second` | `bytes[8]` | little | spec | incidence cells at marker +78 and +86 |
| 94 | 6 | `link_terminator` | `bytes[6]` | little | spec | The link terminator `00 00 fe ff ff ff` begins at marker +94 |
| 100 | 34 | `zero_trailer_prefix` | `bytes[34]` | little | spec | Bytes +100 through +133 and +136 through +141 are zero |
| 134 | 2 | `trailer_state` | `u16` | little | spec | the u16 trailer state at marker +134 |
| 136 | 6 | `zero_trailer_suffix` | `bytes[6]` | little | spec | Bytes +100 through +133 and +136 through +141 are zero |
| 142 | 4 | `identity` | `u32` | little | spec | marker +142 stores a non-null u32 identity |

Unstated regions:

- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_four_link_state_profile_point_prefix`

Spec §2 · layout: byte offsets · size: not stated

The fixed prefix emits a point; the trailer is variable and carries a family-specific marker prefix.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An extended-prefix four-link-state profile point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | the little-endian f32 `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `0` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state_at_29` | `u16` | little | spec | zero state u16 at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite f64 coordinates at marker +58 and +66 |
| 74 | 2 | `zero_link_prefix` | `bytes[2]` | little | spec | Marker +74 is zero |
| 76 | 2 | `link_count` | `u16` | little | spec | marker +76 stores link count `4` |
| 78 | 8 | `incidence_first` | `bytes[8]` | little | spec | incidence cells at marker +78 and +86 |
| 86 | 8 | `incidence_second` | `bytes[8]` | little | spec | incidence cells at marker +78 and +86 |
| 94 | 6 | `link_terminator` | `bytes[6]` | little | spec | The link terminator `00 00 fe ff ff ff` begins at marker +94 |
| 100 | 34 | `zero_trailer_prefix` | `bytes[34]` | little | spec | Bytes +100 through +133 are zero |
| 134 | 2 | `trailer_state` | `u16` | little | spec | marker +134 stores trailer state `2` |

Unstated regions:

- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_geometry_locus_138_point`

Spec §2 · layout: byte offsets · size: 138 B

The finite pair is a point coordinate; the two identity words are distinct record identities.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The extended prefix defines a 138-byte geometry-locus point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | header `ff ff ff ff ff ff ff ff` at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | the little-endian f32 `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `2` |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | locus `05 00 01 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state_at_29` | `u16` | little | spec | marker +29 u16 zero |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | `1e 00` at marker +56 |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates at marker +58 and +66 |
| 74 | 2 | `state_at_74` | `u16` | little | spec | Marker +74 stores u16 state `0` followed by u16 link count `1` |
| 76 | 2 | `link_count` | `u16` | little | spec | u16 link count `1` |
| 78 | 4 | `zero_link_cell` | `bytes[4]` | little | spec | marker +78 through +81 are zero |
| 82 | 4 | `link_sentinel` | `i32` | little | spec | marker +82 stores i32 `-1` |
| 86 | 38 | `zero_trailer` | `bytes[38]` | little | spec | marker +86 through +123 are zero |
| 124 | 4 | `identity_first` | `u32` | little | spec | marker +124 and +128 store distinct nonzero, non-null u32 identities |
| 128 | 4 | `identity_second` | `u32` | little | spec | marker +124 and +128 store distinct nonzero, non-null u32 identities |
| 132 | 6 | `identity_terminator` | `bytes[6]` | little | spec | marker +132 stores `00 00 01 00 00 00` |

Unstated regions:

- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `extended_geometry_locus_96_construction_line`

Spec §2 · layout: byte offsets · size: 96 B

The endpoint fields are direct feature-local object identifiers.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The extended prefix defines a 96-byte geometry-locus selected construction line |
| 5 | 8 | `header` | `bytes[8]` | little | spec | header `ff ff ff ff 04 00 ff ff` at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | the little-endian f32 `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `0` |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | locus `05 00 01 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `2` |
| 29 | 2 | `state` | `u16` | little | spec | marker +29 u16 zero |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 0c 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | distinct nonzero u16 endpoint object identifiers are at marker +56 and +58 |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | distinct nonzero u16 endpoint object identifiers are at marker +56 and +58 |
| 60 | 4 | `zero_endpoint_prefix` | `bytes[4]` | little | spec | marker +60 through +63 are zero |
| 64 | 8 | `signed_selector` | `f64` | little | spec | marker +64 stores f64 `-1` |
| 72 | 8 | `zero_selector_trailer` | `bytes[8]` | little | spec | marker +72 through +79 are zero |
| 80 | 4 | `tail_tag` | `bytes[4]` | little | spec | marker +80 stores `00 00 04 00` |
| 84 | 4 | `zero_tail_prefix` | `bytes[4]` | little | spec | marker +84 through +87 are zero |
| 88 | 4 | `identity_first` | `u32` | little | spec | nonzero, non-null u32 identities occupy marker +88 and +92 |
| 92 | 4 | `identity_second` | `u32` | little | spec | nonzero, non-null u32 identities occupy marker +88 and +92 |

Unstated regions:

- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `compact_legacy_96_profile_roster_curve`

Spec §2 · layout: byte offsets · size: 96 B

The endpoint fields are zero-based ordinals in the complete feature-local coordinate-bearing geometry-marker roster.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A compact-legacy 96-byte profile-roster curve |
| 5 | 8 | `header` | `bytes[8]` | little | spec | Its header at marker +5 is eight `ff` bytes or |
| 13 | 4 | `shared_selector` | `f32` | little | spec | marker +13 stores f32 `-1` · value `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | A compact-legacy 96-byte profile-roster curve has native kind u32 `1` · value `1` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `state_at_29` | `u16` | little | spec | zero state u16 at marker +29 · value `0` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 0c 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | Marker +48 stores f64 `1` · value `1.0` |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | marker +56 and marker +58 store distinct zero-based ordinals |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | marker +56 and marker +58 store distinct zero-based ordinals |
| 60 | 4 | `zero_endpoint_prefix` | `bytes[4]` | little | spec | marker +60 is zero u32 · value `[0, 0, 0, 0]` |
| 64 | 8 | `signed_selector` | `f64` | little | spec | marker +64 is f64 `-1` · value `-1.0` |
| 72 | 10 | `zero_selector_trailer` | `bytes[10]` | little | spec | marker +72 through +81 are zero · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 82 | 2 | `tail_state` | `u16` | little | spec | Marker +82 stores a nonzero, non-null u16 state |
| 84 | 2 | `tail_state_prefix` | `u16` | little | spec | marker +84 is zero u16 · value `0` |
| 86 | 2 | `tail_state_marker` | `u16` | little | spec | marker +86 is u16 `1` · value `1` |
| 88 | 4 | `zero_tail_identity` | `u32` | little | spec | marker +88 is zero u32 · value `0` |
| 92 | 4 | `one_tail_identity` | `u32` | little | spec | marker +92 is u32 `1` · value `1` |

Unstated regions:

- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `compact_legacy_84_construction_line`

Spec §2 · layout: byte offsets · size: 84 B

The endpoint fields are direct feature-local point-object identifiers.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A compact-legacy 84-byte construction line |
| 5 | 8 | `header` | `bytes[8]` | little | spec | Its header at marker +5 is either eight `ff` bytes or |
| 13 | 4 | `shared_selector` | `bytes[4]` | little | spec | A coordinate-bearing marker has the 12-byte prefix |
| 17 | 4 | `native_kind` | `u32` | little | spec | A compact-legacy 84-byte construction line has value u32 `2` · value `2` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `2` · value `2` |
| 29 | 2 | `state_at_29` | `u16` | little | spec | zero state at marker +29 · value `0` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 0c 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | distinct nonzero u16 point-object identifiers at marker +56 and marker +58 |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | distinct nonzero u16 point-object identifiers at marker +56 and marker +58 |
| 60 | 4 | `zero_endpoint_prefix` | `bytes[4]` | little | spec | Marker +60 is zero u32 · value `[0, 0, 0, 0]` |
| 64 | 8 | `signed_selector` | `f64` | little | spec | marker +64 stores f64 `-1` · value `-1.0` |
| 72 | 4 | `trailer_state` | `bytes[4]` | little | spec | State `00 00 01 00` at marker +72 pairs with zero at marker +76 |
| 76 | 4 | `identity_first` | `u32` | little | spec | State `00 00 00 00` pairs with the same nonzero, non-null u32 identity at marker +76 and marker +80 |
| 80 | 4 | `identity_second` | `u32` | little | spec | a nonzero, non-null u32 identity at marker +80 |

Unstated regions:

- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `compact_legacy_84_coordinate_roster_curve`

Spec §2 · layout: byte offsets · size: 84 B

The endpoint fields are zero-based ordinals in the complete feature-local coordinate-bearing marker roster.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An 84-byte compact-legacy roster curve |
| 5 | 8 | `header` | `bytes[8]` | little | spec | Its header at marker +5 is either eight `ff` bytes or |
| 13 | 4 | `shared_selector` | `bytes[4]` | little | spec | A coordinate-bearing marker has the 12-byte prefix |
| 17 | 4 | `native_kind` | `u32` | little | spec | An 84-byte compact-legacy roster curve uses native/role/selector combinations |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | An 84-byte compact-legacy roster curve uses native/role/selector combinations |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | An 84-byte compact-legacy roster curve uses native/role/selector combinations |
| 48 | 8 | `state_value` | `f64` | little | spec | with f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | Its distinct endpoint u16 values at marker +56 and +58 |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | Its distinct endpoint u16 values at marker +56 and +58 |
| 60 | 4 | `zero_endpoint_prefix` | `bytes[4]` | little | spec | zero u32 at marker +60 · value `[0, 0, 0, 0]` |
| 64 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +64 · value `-1.0` |
| 72 | 4 | `trailer_state` | `bytes[4]` | little | spec | Profile curves use trailer state `00 00 00 00` |
| 76 | 4 | `identity_first` | `u32` | little | spec | selected construction curves use state `00 00 01 00` |
| 80 | 4 | `identity_second` | `u32` | little | spec | one repeated nonzero non-null identity |

Unstated regions:

- `21..23` (2 B): The profile locus begins at +23; bytes +21 through +22 are reserved.
- `29..31` (2 B): The selector begins at +31; bytes +29 through +30 are zero.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `compact_legacy_84_geometry_indexed_curve`

Spec §2 · layout: byte offsets · size: 84 B

The endpoint fields are zero-based ordinals in the complete feature-local coordinate-bearing marker roster.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/endpoints.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix 84-byte geometry-locus indexed curve |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `shared_selector` | `bytes[4]` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `2` at marker +17 · value `2` |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` at marker +23 |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1`, state u16 `2` at marker +29 · value `1` |
| 29 | 2 | `state` | `u16` | little | spec | state u16 `2` at marker +29 · value `2` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_scalar` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `endpoint_first` | `u16` | little | spec | distinct endpoint u16 values at marker +56 and +58 |
| 58 | 2 | `endpoint_second` | `u16` | little | spec | distinct endpoint u16 values at marker +56 and +58 |
| 60 | 4 | `record_state` | `u32` | little | spec | Marker +60 stores u32 `1` · value `1` |
| 64 | 8 | `signed_selector` | `f64` | little | spec | marker +64 stores f64 `-1` · value `-1.0` |
| 72 | 4 | `trailer_state` | `u32` | little | spec | marker +72 stores zero u32 · value `0` |
| 76 | 4 | `identity_first` | `u32` | little | spec | distinct nonzero, non-null u32 identities occupy marker +76 and +80 |
| 80 | 4 | `identity_second` | `u32` | little | spec | distinct nonzero, non-null u32 identities occupy marker +76 and +80 |

Unstated regions:

- `21..23` (2 B): The geometry locus begins at +23; bytes +21 through +22 are zero.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are zero.

## `compact_legacy_68_profile_variant_curve`

Spec §2 · layout: byte offsets · size: 68 B

The role-1 profile-body variant uses u16 24 at +33 and carries two feature-local trailer object values.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The compact `ff ff 07 00 01` generation |
| 5 | 8 | `header` | `bytes[8]` | little | spec | Its header at marker +5 is either eight `ff` bytes |
| 13 | 4 | `native_kind` | `u32` | little | spec | stores its native value u32 at marker +13 |
| 17 | 2 | `zero_prefix` | `bytes[2]` | little | spec | bytes +17 through +18 are zero |
| 19 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` at marker +19 |
| 23 | 2 | `role` | `u16` | little | spec | role u16 at marker +23 |
| 25 | 2 | `state` | `u16` | little | spec | state u16 `1` at marker +25 |
| 27 | 4 | `zero_body_prefix` | `bytes[4]` | little | spec | bytes +27 through +30 are zero |
| 31 | 1 | `body_tag` | `u8` | little | spec | byte `04` at marker +31 |
| 32 | 1 | `body_zero` | `u8` | little | spec | zero byte at marker +32 |
| 33 | 2 | `profile_variant` | `u16` | little | spec | u16 `0` or `24` at marker +33 |
| 35 | 7 | `zero_body_suffix` | `bytes[7]` | little | spec | seven zero bytes at marker +35 through +41 |
| 42 | 2 | `endpoint_first` | `u16` | little | spec | zero-based endpoint u16 values at marker +42 and +44 |
| 44 | 2 | `endpoint_second` | `u16` | little | spec | zero-based endpoint u16 values at marker +42 and +44 |
| 46 | 4 | `selector_value` | `u32` | little | spec | u32 `1` at marker +46 |
| 50 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +50 |
| 58 | 2 | `tail_zero_first` | `u16` | little | spec | marker +58 stores zero u16 |
| 60 | 2 | `linked_object_first` | `u16` | little | spec | marker +60 stores a feature-local object u16 |
| 62 | 2 | `tail_zero_second` | `u16` | little | spec | marker +62 stores zero u16 |
| 64 | 2 | `linked_object_second` | `u16` | little | spec | marker +64 stores a feature-local object u16 |
| 66 | 2 | `tail_zero_third` | `u16` | little | spec | marker +66 stores zero u16 |

## `compact_legacy_90_geometry_line`

Spec §2 · layout: byte offsets · size: 90 B

Endpoint values are zero-based indices in the feature-owned sketch-marker roster. The terminal variant extends the fixed body to marker +138 and has the terminal suffix described by the spec.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The compact `ff ff 07 00 01` generation |
| 5 | 8 | `header` | `bytes[8]` | little | spec | Its header at marker +5 is either eight `ff` bytes |
| 13 | 4 | `native_kind` | `u32` | little | spec | The geometry-locus 90-byte form has native value `1` |
| 19 | 4 | `geometry_locus` | `bytes[4]` | little | spec | locus `05 00 01 00` at marker +19 |
| 23 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 25 | 2 | `state` | `u16` | little | spec | state u16 `1` |
| 31 | 11 | `body` | `bytes[11]` | little | spec | the same byte `04` body at marker +31 |
| 42 | 2 | `endpoint_first` | `u16` | little | spec | reads its endpoint values as zero-based ordinals |
| 44 | 2 | `endpoint_second` | `u16` | little | spec | reads its endpoint values as zero-based ordinals |
| 46 | 4 | `selector_value` | `u32` | little | spec | u32 `1` at marker +46 |
| 50 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1` at marker +50 |
| 58 | 4 | `tail_value` | `u32` | little | spec | u32 `1` at marker +58 |
| 64 | 16 | `sentinel_cells` | `i32[4]` | little | spec | four consecutive i32 `-2` cells at marker +64 |
| 80 | 2 | `tail_zero_suffix` | `u16` | little | spec | zero u16 at marker +80 |
| 82 | 4 | `identity_first` | `u32` | little | spec | nonzero non-null u32 identities at marker +82 and +86 |
| 86 | 4 | `identity_second` | `u32` | little | spec | nonzero non-null u32 identities at marker +82 and +86 |

Unstated regions:

- `17..19` (2 B): The geometry-locus prefix stores zero bytes at marker +17 through +18 before the locus.
- `27..31` (4 B): The geometry-locus body stores zero bytes at marker +27 through +30 before the body tag.
- `62..64` (2 B): Bytes +62 through +63 are not interpreted by this fixed form.

## `compact_legacy_142_profile_curve`

Spec §2 · layout: byte offsets · size: 142 B

The auxiliary pair is the arc-center candidate. Equal positive endpoint radii select a minor arc; otherwise the two endpoint pairs define a line. A four-byte separator may follow the 142-byte body before the next sketch marker.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/markers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The compact `ff ff 07 00 01` generation |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `shared_selector` | `f32` | little | spec | f32 `-1` at marker +13 · value `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `2`, profile locus `04 00 02 00` · value `2` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 64 | 2 | `curve_tag` | `bytes[2]` | little | spec | Marker +64 stores `12 00`, `16 00`, or `1a 00` |
| 66 | 8 | `auxiliary_first` | `f64` | little | spec | the finite auxiliary pair is at marker +66 and +74 |
| 74 | 8 | `auxiliary_second` | `f64` | little | spec | the finite auxiliary pair is at marker +66 and +74 |
| 82 | 4 | `body_kind` | `u32` | little | spec | Marker +82 stores u32 `11` · value `11` |
| 92 | 4 | `variant` | `u32` | little | spec | marker +92 stores an opaque variant u32 |
| 96 | 8 | `start_first` | `f64` | little | spec | The finite start and end pairs are at marker +96/+104 and marker +112/+120 |
| 104 | 8 | `start_second` | `f64` | little | spec | The finite start and end pairs are at marker +96/+104 and marker +112/+120 |
| 112 | 8 | `end_first` | `f64` | little | spec | The finite start and end pairs are at marker +96/+104 and marker +112/+120 |
| 120 | 8 | `end_second` | `f64` | little | spec | The finite start and end pairs are at marker +96/+104 and marker +112/+120 |
| 138 | 4 | `identity` | `u32` | little | spec | marker +138 stores a nonzero, non-null feature-local identity |

Unstated regions:

- `21..23` (2 B): Zero bytes at marker +21 through +22.
- `29..31` (2 B): Zero bytes at marker +29 through +30.
- `39..48` (9 B): The state value begins at marker +48; bytes +39 through +47 are reserved.
- `56..64` (8 B): Zero bytes at marker +56 through +63.
- `86..92` (6 B): Zero bytes at marker +86 through +91.
- `128..138` (10 B): Zero bytes at marker +128 through +137.

## `compact_legacy_code_two_profile_point`

Spec §2 · layout: byte offsets · size: 132 B

The record emits a point and contributes its coordinate to the raw coordinate roster.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A compact legacy code-`2` profile point is a 132-byte record |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `native_kind` | `u32` | little | spec | native code u32 `2` at marker +13 |
| 17 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +17 through +18 |
| 19 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 23 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 25 | 6 | `zero_state` | `bytes[6]` | little | spec | zero bytes at marker +25 through +30 |
| 31 | 11 | `selector` | `bytes[11]` | little | spec | selector bytes `04 00 00 00 00 00 00 00 00 00 00` at marker +31 |
| 42 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +42 |
| 44 | 8 | `coordinate_first` | `f64` | little | spec | finite f64 coordinates at marker +44 and +52 |
| 52 | 8 | `coordinate_second` | `f64` | little | spec | finite f64 coordinates at marker +44 and +52 |
| 60 | 2 | `zero_link_prefix` | `bytes[2]` | little | spec | Marker +60 through +61 are zero |
| 62 | 2 | `operand_tag` | `u16` | little | spec | marker +62 stores u16 `4` |
| 64 | 8 | `operand_first` | `bytes[8]` | little | spec | two homogeneous eight-byte operand cells begin at marker +64 and +72 |
| 72 | 8 | `operand_second` | `bytes[8]` | little | spec | two homogeneous eight-byte operand cells begin at marker +64 and +72 |
| 80 | 6 | `link_terminator` | `bytes[6]` | little | spec | Marker +80 stores `00 00 fe ff ff ff` |
| 86 | 34 | `zero_trailer` | `bytes[34]` | little | spec | marker +86 through +119 are zero |
| 120 | 4 | `trailer_kind` | `u32` | little | spec | marker +120 stores u32 `2` |
| 124 | 4 | `zero_identity_prefix` | `bytes[4]` | little | spec | marker +124 through +127 are zero |
| 128 | 4 | `identity` | `u32` | little | spec | marker +128 stores the non-null feature-local object identifier |

## `compact_legacy_embedded_geometry_handle`

Spec §2 · layout: byte offsets · size: 120 B

The record contributes its coordinate to the raw coordinate roster and emits no sketch entity.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An embedded compact legacy geometry handle is a 120-byte record |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `native_kind` | `u32` | little | spec | native code u32 `0` |
| 17 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +17 through +18 |
| 19 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` |
| 23 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 25 | 6 | `zero_state_prefix` | `bytes[6]` | little | spec | zero bytes at marker +25 through +30 |
| 31 | 11 | `selector` | `bytes[11]` | little | spec | selector bytes `05 00 00 00 00 00 00 00 00 00 00` at marker +31 |
| 42 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +42 |
| 44 | 8 | `coordinate_first` | `f64` | little | spec | finite f64 coordinates at marker +44 and +52 |
| 52 | 8 | `coordinate_second` | `f64` | little | spec | finite f64 coordinates at marker +44 and +52 |
| 60 | 4 | `state` | `u32` | little | spec | Its u32 state at marker +60 is zero or nonzero and non-null |
| 64 | 6 | `zero_link_prefix` | `bytes[6]` | little | spec | marker +64 through +69 are zero |
| 70 | 4 | `link_sentinel` | `i32` | little | spec | marker +70 stores i32 `-1` |
| 74 | 42 | `zero_trailer` | `bytes[42]` | little | spec | marker +74 through +115 are zero |
| 116 | 4 | `identity` | `u32` | little | spec | marker +116 stores a non-null feature-local identity |

## `compact_legacy_terminal_diameter_circle`

Spec §2 · layout: byte offsets · size: 121 B

The radial ordinal is zero-based in the feature-owned raw coordinate roster, including coordinate-bearing geometry handles that do not emit sketch entities.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A terminal compact legacy diameter-circle record has kind u32 `1` |
| 5 | 8 | `header` | `bytes[8]` | little | spec | follows its prefix with eight `ff` bytes |
| 13 | 4 | `native_kind` | `u32` | little | spec | kind u32 `1` |
| 17 | 2 | `zero_prefix` | `bytes[2]` | little | spec | Bytes +17 through +18 are zero |
| 19 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `04 00 02 00` |
| 23 | 2 | `role` | `u16` | little | spec | profile role u16 `1` |
| 25 | 2 | `state` | `u16` | little | spec | state u16 `1` |
| 27 | 4 | `zero_selector_prefix` | `bytes[4]` | little | spec | bytes +27 through +30 are zero |
| 31 | 11 | `selector` | `bytes[11]` | little | spec | selector bytes `04 00 00 00 00 00 00 00 00 00 00` at marker +31 |
| 42 | 2 | `radial_ordinal` | `u16` | little | spec | zero-based radial-roster ordinal at marker +42 |
| 44 | 2 | `radial_sentinel` | `u16` | little | spec | u16 `0` at marker +44 |
| 46 | 4 | `selector_value` | `u32` | little | spec | u32 `1` at marker +46 |
| 50 | 8 | `signed_selector` | `f64` | little | spec | f64 `-1.0` at marker +50 |
| 58 | 44 | `zero_trailer` | `bytes[44]` | little | spec | Bytes +58 through +101 are zero |
| 102 | 2 | `terminal_state` | `u16` | little | spec | u16 `3` is at marker +102 |
| 104 | 4 | `class_marker` | `bytes[4]` | little | spec | the terminal class declaration is `ff ff 01 00` |
| 108 | 2 | `class_length` | `u16` | little | spec | u16 length `11` |
| 110 | 11 | `class_name` | `bytes[11]` | little | spec | class name `sgCircleDim` at marker +110 |

## `legacy_geometry_locus_alternate_170_line_handle_point`

Spec §2 · layout: byte offsets · size: 170 B

The line-handle declaration makes the coordinate-bearing marker a point; the next sketch marker begins at +170.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix geometry-locus alternate-tag line-handle point is a 170-byte record |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value `0`, `1`, or `2` |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 and +22 |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` at marker +23 |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state` | `u16` | little | spec | state u16 `1` at marker +29 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` or `00 00 80 bf 00 00 05 00` at marker +31 |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | zero bytes from marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | The alternate coordinate tags are valid in these handle records |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 74 | 2 | `zero_handle_prefix` | `bytes[2]` | little | spec | handle state u16 `2` or `3` at marker +76 |
| 76 | 2 | `handle_state` | `u16` | little | spec | handle state u16 `2` or `3` at marker +76 |
| 78 | 6 | `class_marker_and_length` | `bytes[6]` | little | spec | `ff ff 01 00 0c 00` and `sgLineHandle` at marker +78 and +84 |
| 84 | 12 | `class_name` | `bytes[12]` | little | spec | `ff ff 01 00 0c 00` and `sgLineHandle` at marker +78 and +84 |
| 96 | 2 | `handle_identifier` | `u16` | little | spec | a non-`ffff` u16 handle identifier at marker +96 |
| 98 | 8 | `reference_tail` | `bytes[8]` | little | spec | The reference and terminator fields are `ff ff ff ff 00 00 00 00` at marker +98 |
| 106 | 4 | `zero_before_sentinel` | `bytes[4]` | little | spec | The reference and terminator fields are `ff ff ff ff 00 00 00 00` at marker +98 |
| 110 | 4 | `reference_sentinel` | `bytes[4]` | little | spec | `ff ff ff ff` at marker +110 |
| 114 | 4 | `reference_zero_tail` | `bytes[4]` | little | spec | `ff ff ff ff 00 00 00 00` at marker +98 |
| 118 | 6 | `terminator` | `bytes[6]` | little | spec | `00 00 fe ff ff ff` at marker +118 |
| 124 | 38 | `zero_trailer_prefix` | `bytes[38]` | little | spec | Zero bytes from marker +124 through +165 |
| 162 | 4 | `identity` | `u32` | little | spec | a complete identity trailer |
| 166 | 4 | `following_object_index` | `u32` | little | spec | the next sketch marker begins at marker +170 |

## `legacy_geometry_locus_alternate_169_arc_handle_point`

Spec §2 · layout: byte offsets · size: 169 B

The arc-handle declaration makes the coordinate-bearing marker a point; the next sketch marker begins at +169.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | The corresponding 169-byte arc-handle point has native value `1` or `2` |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `sentinel` | `f32` | little | spec | f32 `-1` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value `1` or `2` |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 and +22 |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` at marker +23 |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` |
| 29 | 2 | `state_before_handle` | `bytes[2]` | little | spec | handle state u16 `2` at marker +76 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` or `00 00 80 bf 00 00 05 00` at marker +31 |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | zero bytes from marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | The alternate coordinate tags are valid in these handle records |
| 58 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 66 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates are at marker +58 and +66 |
| 74 | 2 | `zero_handle_prefix` | `bytes[2]` | little | spec | handle state u16 `2` at marker +76 |
| 76 | 2 | `handle_state` | `u16` | little | spec | handle state u16 `2` at marker +76 · value `2` |
| 78 | 4 | `reference_cell` | `bytes[4]` | little | spec | a selector and u16 identifier at marker +78 |
| 82 | 8 | `reference_tail` | `bytes[8]` | little | spec | `ff ff ff ff 00 00 00 00` at marker +82 |
| 90 | 6 | `class_marker_and_length` | `bytes[6]` | little | spec | `ff ff 01 00 0b 00` and `sgArcHandle` at marker +90 and +96 |
| 96 | 11 | `class_name` | `bytes[11]` | little | spec | `ff ff 01 00 0b 00` and `sgArcHandle` at marker +90 and +96 |
| 107 | 2 | `handle_identifier` | `u16` | little | spec | zero u16 at marker +107 · value `0` |
| 109 | 8 | `reference_sentinel_and_zero_tail` | `bytes[8]` | little | spec | `ff ff ff ff 00 00 00 00` at marker +109 |
| 117 | 6 | `terminator` | `bytes[6]` | little | spec | `00 00 fe ff ff ff` at marker +117 |
| 123 | 42 | `zero_trailer` | `bytes[42]` | little | spec | 42 zero bytes at marker +123 |
| 165 | 4 | `identity` | `u32` | little | spec | a nonzero, non-null u32 identity at marker +165 |

## `legacy_geometry_locus_shifted_162_line_handle_point`

Spec §2 · layout: byte offsets · size: 162 B

The coordinate tag is admitted as a line-handle point only with the child declaration and the following marker boundary.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/markers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `prefix_sentinel` | `f32` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 17 | 4 | `native_kind` | `u32` | little | spec | native code `2` requires |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 27 | 2 | `role` | `u16` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 29 | 2 | `state` | `u16` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 48 | 8 | `state_value` | `f64` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 56 | 8 | `zero_before_coordinate_tag` | `bytes[8]` | little | spec | eight zero bytes at marker +56 through +63 |
| 64 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +64 |
| 66 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 74 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 84 | 2 | `handle_state` | `u16` | little | spec | `sgLineHandle` child declaration at marker +86 |
| 86 | 6 | `child_class_header` | `bytes[6]` | little | spec | `sgLineHandle` child declaration at marker +86 |
| 92 | 12 | `child_class_name` | `bytes[12]` | little | spec | `sgLineHandle` child declaration at marker +86 |
| 112 | 4 | `sentinel` | `bytes[4]` | little | spec | sentinels at marker +112 and +128 |
| 116 | 42 | `zero_trailer` | `bytes[42]` | little | spec | The following sketch marker begins at the record size |
| 158 | 4 | `identity` | `u32` | little | spec | The following sketch marker begins at the record size |

Unstated regions:

- `82..84` (2 B): The shifted line declaration state begins at marker +84.
- `104..112` (8 B): The short child-reference body precedes the framed sentinel.

## `legacy_geometry_locus_shifted_177_arc_handle_point`

Spec §2 · layout: byte offsets · size: 177 B

The arc child declaration and the following marker boundary make the coordinate-bearing marker a point.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/markers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `prefix_sentinel` | `f32` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 17 | 4 | `native_kind` | `u32` | little | spec | native code `1` requires |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 27 | 2 | `role` | `u16` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 29 | 2 | `state` | `u16` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 48 | 8 | `state_value` | `f64` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 56 | 8 | `zero_before_coordinate_tag` | `bytes[8]` | little | spec | eight zero bytes at marker +56 through +63 |
| 64 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +64 |
| 66 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 74 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 84 | 2 | `handle_state` | `u16` | little | spec | `sgArcHandle` child declaration at marker +98 |
| 98 | 6 | `child_class_header` | `bytes[6]` | little | spec | `sgArcHandle` child declaration at marker +98 |
| 104 | 11 | `child_class_name` | `bytes[11]` | little | spec | `sgArcHandle` child declaration at marker +98 |
| 127 | 4 | `sentinel` | `bytes[4]` | little | spec | sentinel at marker +127 |
| 131 | 42 | `zero_trailer` | `bytes[42]` | little | spec | The following sketch marker begins at the record size |
| 173 | 4 | `identity` | `u32` | little | spec | The following sketch marker begins at the record size |

Unstated regions:

- `82..84` (2 B): The shifted arc declaration state begins at marker +84.
- `86..98` (12 B): The arc child reference body precedes its class declaration.
- `115..127` (12 B): The arc child-reference body precedes the framed sentinel.

## `legacy_geometry_locus_shifted_178_line_handle_point`

Spec §2 · layout: byte offsets · size: 178 B

The extended line child body and the following marker boundary make the coordinate-bearing marker a point.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/markers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `prefix_sentinel` | `f32` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 17 | 4 | `native_kind` | `u32` | little | spec | native code `2` requires |
| 21 | 2 | `zero_prefix` | `bytes[2]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 27 | 2 | `role` | `u16` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 29 | 2 | `state` | `u16` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 48 | 8 | `state_value` | `f64` | little | spec | A legacy-prefix shifted geometry-locus handle point |
| 56 | 8 | `zero_before_coordinate_tag` | `bytes[8]` | little | spec | eight zero bytes at marker +56 through +63 |
| 64 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +64 |
| 66 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 74 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 84 | 2 | `handle_state` | `u16` | little | spec | `sgLineHandle` child declaration at marker +86 |
| 86 | 6 | `child_class_header` | `bytes[6]` | little | spec | `sgLineHandle` child declaration at marker +86 |
| 92 | 12 | `child_class_name` | `bytes[12]` | little | spec | `sgLineHandle` child declaration at marker +86 |
| 128 | 4 | `sentinel` | `bytes[4]` | little | spec | sentinels at marker +112 and +128 |
| 132 | 42 | `zero_trailer` | `bytes[42]` | little | spec | The following sketch marker begins at the record size |
| 174 | 4 | `identity` | `u32` | little | spec | The following sketch marker begins at the record size |

Unstated regions:

- `82..84` (2 B): The shifted line declaration state begins at marker +84.
- `104..128` (24 B): The extended child-reference body precedes the framed sentinel.

## `current_geometry_locus_arc_handle_point`

Spec §2 · layout: byte offsets · size: 167 B

The record includes the following marker's object index at +163; the following marker begins at +167.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | current-prefix 167-byte geometry-locus arc-handle point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes at marker +5 |
| 13 | 4 | `shared_selector` | `bytes[4]` | little | spec | `00 00 80 bf` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `0` at marker +17 · value `0` |
| 21 | 2 | `zero_locus_prefix` | `bytes[2]` | little | spec | zero bytes at marker +21 through +22 |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 29 | 2 | `zero_state` | `bytes[2]` | little | spec | zero bytes at marker +29 through +30 |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 39 | 9 | `zero_before_state_value` | `bytes[9]` | little | spec | zero bytes at marker +39 through +47 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 56 | 8 | `zero_before_coordinate` | `bytes[8]` | little | spec | zero bytes at marker +56 through +63 |
| 64 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +64 |
| 66 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 74 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 82 | 4 | `handle_prefix` | `bytes[4]` | little | spec | Marker +82 and marker +84 store `02 00` |
| 86 | 4 | `class_marker` | `bytes[4]` | little | spec | class declaration marker `ff ff 01 00` |
| 90 | 2 | `class_length` | `u16` | little | spec | marker +90 stores u16 class length `11` · value `11` |
| 92 | 11 | `class_name` | `bytes[11]` | little | spec | marker +92 stores `sgArcHandle` |
| 103 | 2 | `handle_id` | `u16` | little | spec | Marker +103 stores a u16 handle identifier |
| 105 | 4 | `reference_sentinel` | `bytes[4]` | little | spec | marker +105 stores `ff ff ff ff` |
| 109 | 8 | `zero_reference_tail` | `bytes[8]` | little | spec | marker +109 through +116 are zero |
| 117 | 4 | `terminator` | `bytes[4]` | little | spec | marker +117 stores `fe ff ff ff` |
| 121 | 42 | `zero_trailer` | `bytes[42]` | little | spec | marker +121 through +162 are zero |
| 163 | 4 | `following_object_index` | `u32` | little | spec | The following marker's object index is at marker +163 |

## `current_geometry_locus_arc_handle_point_terminal`

Spec §2 · layout: byte offsets · size: 171 B

The record includes a four-byte zero separator at +163, the following marker's object index at +167, and the following marker begins at +171.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | current-prefix 167-byte geometry-locus arc-handle point |
| 13 | 4 | `shared_selector` | `bytes[4]` | little | spec | `00 00 80 bf` at marker +13 |
| 17 | 4 | `native_kind` | `u32` | little | spec | native value u32 `0` at marker +17 · value `0` |
| 23 | 4 | `geometry_locus` | `bytes[4]` | little | spec | geometry locus `05 00 01 00` |
| 27 | 2 | `role` | `u16` | little | spec | role u16 `1` · value `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 · value `1.0` |
| 64 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `1e 00` at marker +64 |
| 66 | 8 | `coordinate_first` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 74 | 8 | `coordinate_second` | `f64` | little | spec | finite planar coordinates at marker +66 and +74 |
| 82 | 4 | `handle_prefix` | `bytes[4]` | little | spec | Marker +82 and marker +84 store `02 00` |
| 86 | 4 | `class_marker` | `bytes[4]` | little | spec | class declaration marker `ff ff 01 00` |
| 90 | 2 | `class_length` | `u16` | little | spec | marker +90 stores u16 class length `11` · value `11` |
| 92 | 11 | `class_name` | `bytes[11]` | little | spec | marker +92 stores `sgArcHandle` |
| 103 | 2 | `handle_id` | `u16` | little | spec | Marker +103 stores a u16 handle identifier |
| 105 | 4 | `reference_sentinel` | `bytes[4]` | little | spec | marker +105 stores `ff ff ff ff` |
| 109 | 8 | `zero_reference_tail` | `bytes[8]` | little | spec | marker +109 through +116 are zero |
| 117 | 4 | `terminator` | `bytes[4]` | little | spec | marker +117 stores `fe ff ff ff` |
| 121 | 46 | `zero_trailer` | `bytes[46]` | little | spec | marker +121 through +162 are zero |
| 167 | 4 | `following_object_index` | `u32` | little | spec | stores the following object index at marker +167 |

Unstated regions:

- `5..13` (8 B): The fixed eight-byte header is the same as the non-terminal variant.
- `21..23` (2 B): The zero prefix before the geometry locus is the same as the non-terminal variant.
- `29..31` (2 B): The zero state before the selector is the same as the non-terminal variant.
- `39..48` (9 B): The zero bytes before the state value are the same as the non-terminal variant.
- `56..64` (8 B): The zero bytes before the coordinate tag are the same as the non-terminal variant.

## `sketch_block_instance_name_tail`

Spec §2 · layout: byte offsets · size: 30 B

Offsets begin at the byte after the UTF-16LE feature name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 28 | 2 | `definition` | `u16` | little | spec | At name-end +28, a sketch-block instance writes a u16 LE |

Unstated regions:

- `0..28` (28 B): The named-object header and the head of the feature block.

## `reference_point_short_solved_cache`

Spec §2 · layout: byte offsets · size: 277 B

Offsets begin at the byte after the UTF-16LE feature name. Unlisted bytes belong to the native construction state.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `object_header` | `bytes[8]` | little | spec | At name-end +0, the object header is seven zero bytes and the schema byte `40` or `c0` |
| 8 | 4 | `object_id` | `u32` | little | spec | name-end +8 stores the feature object ID as u32 LE |
| 12 | 4 | `zero_after_id` | `bytes[4]` | little | spec | name-end +12 stores four zero bytes |
| 227 | 16 | `zero_before_position` | `bytes[16]` | little | spec | At name-end +227, +231 or +243, sixteen zero bytes precede the position |
| 243 | 24 | `position` | `f64[3]` | little | spec | At name-end +243, +247 or +259, three finite f64 LE values store xyz in metres |
| 267 | 2 | `construction_form` | `u16` | little | spec | At name-end +267, +271 or +283, a u16 LE construction form is `4` or `5` |
| 269 | 8 | `zero_trailer` | `bytes[8]` | little | spec | At name-end +269, +273 or +285, eight zero bytes terminate the solved-position cache |

Unstated regions:

- `16..227` (211 B): Native reference-point construction state; the solved datum position does not depend on its construction family.

## `reference_point_middle_solved_cache`

Spec §2 · layout: byte offsets · size: 281 B

Offsets begin at the byte after the UTF-16LE feature name. Unlisted bytes belong to the native construction state.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `object_header` | `bytes[8]` | little | spec | At name-end +0, the object header is seven zero bytes and the schema byte `40` or `c0` |
| 8 | 4 | `object_id` | `u32` | little | spec | name-end +8 stores the feature object ID as u32 LE |
| 12 | 4 | `zero_after_id` | `bytes[4]` | little | spec | name-end +12 stores four zero bytes |
| 231 | 16 | `zero_before_position` | `bytes[16]` | little | spec | At name-end +227, +231 or +243, sixteen zero bytes precede the position |
| 247 | 24 | `position` | `f64[3]` | little | spec | At name-end +243, +247 or +259, three finite f64 LE values store xyz in metres |
| 271 | 2 | `construction_form` | `u16` | little | spec | At name-end +267, +271 or +283, a u16 LE construction form is `4` or `5` |
| 273 | 8 | `zero_trailer` | `bytes[8]` | little | spec | At name-end +269, +273 or +285, eight zero bytes terminate the solved-position cache |

Unstated regions:

- `16..231` (215 B): Native reference-point construction state; the solved datum position does not depend on its construction family.

## `reference_point_long_solved_cache`

Spec §2 · layout: byte offsets · size: 293 B

Offsets begin at the byte after the UTF-16LE feature name. Unlisted bytes belong to the native construction state.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `object_header` | `bytes[8]` | little | spec | At name-end +0, the object header is seven zero bytes and the schema byte `40` or `c0` |
| 8 | 4 | `object_id` | `u32` | little | spec | name-end +8 stores the feature object ID as u32 LE |
| 12 | 4 | `zero_after_id` | `bytes[4]` | little | spec | name-end +12 stores four zero bytes |
| 243 | 16 | `zero_before_position` | `bytes[16]` | little | spec | At name-end +227, +231 or +243, sixteen zero bytes precede the position |
| 259 | 24 | `position` | `f64[3]` | little | spec | At name-end +243, +247 or +259, three finite f64 LE values store xyz in metres |
| 283 | 2 | `construction_form` | `u16` | little | spec | At name-end +267, +271 or +283, a u16 LE construction form is `4` or `5` |
| 285 | 8 | `zero_trailer` | `bytes[8]` | little | spec | At name-end +269, +273 or +285, eight zero bytes terminate the solved-position cache |

Unstated regions:

- `16..243` (227 B): Native reference-point construction state; the solved datum position does not depend on its construction family.

## `extrusion_sparse_operation_trailer`

Spec §2 · layout: byte offsets · size: 40 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/operations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_header` | `u32` | little | spec | followed by four zero bytes |
| 4 | 2 | `family` | `u16` | little | spec | The family word establishes the operation family independently of a shared class token |
| 6 | 1 | `operation` | `u8` | little | spec | a one-byte Boolean operation |
| 7 | 1 | `schema` | `u8` | little | spec | one schema byte |
| 8 | 4 | `object_id` | `u32` | little | spec | the repeated little-endian u32 object identifier |
| 12 | 4 | `zero_after_object` | `u32` | little | spec | and four zero bytes |
| 16 | 6 | `sparse_zero_prefix` | `bytes[6]` | little | spec | stores six zero bytes at trailer +16 |
| 22 | 2 | `sparse_marker` | `u16` | little | spec | u16 `1` at +22 |
| 24 | 2 | `first_token` | `u16` | little | spec | a nonzero u16 token at +24 |
| 26 | 4 | `optional_identity` | `u32` | little | spec | an optional u32 identity at +26 |
| 30 | 2 | `suppressed` | `u16` | little | spec | the u16 suppression flag of the lane's configuration at +30 |
| 32 | 6 | `zero_after_flag` | `bytes[6]` | little | spec | six zero bytes at +32 |
| 38 | 2 | `final_token` | `u16` | little | spec | a second nonzero u16 token at +38 |

## `extrusion_sparse_long_zero_operation_trailer`

Spec §2 · layout: byte offsets · size: 44 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/operations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_header` | `u32` | little | spec | followed by four zero bytes |
| 4 | 2 | `family` | `u16` | little | spec | The family word establishes the operation family independently of a shared class token |
| 6 | 1 | `operation` | `u8` | little | spec | a one-byte Boolean operation |
| 7 | 1 | `schema` | `u8` | little | spec | one schema byte |
| 8 | 4 | `object_id` | `u32` | little | spec | the repeated little-endian u32 object identifier |
| 12 | 4 | `zero_after_object` | `u32` | little | spec | and four zero bytes |
| 16 | 6 | `sparse_zero_prefix` | `bytes[6]` | little | spec | stores six zero bytes at trailer +16 |
| 22 | 2 | `sparse_marker` | `u16` | little | spec | u16 `1` at +22 |
| 24 | 2 | `first_token` | `u16` | little | spec | a nonzero u16 token at +24 |
| 26 | 4 | `optional_identity` | `u32` | little | spec | an optional u32 identity at +26 |
| 30 | 12 | `zero_before_final_token` | `bytes[12]` | little | spec | twelve zero bytes at +30 |
| 42 | 2 | `final_token` | `u16` | little | spec | a nonzero final token at +42 |

## `component_source_two_handle_record`

Spec §2 · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `feature_id` | `u32` | little | spec | nonzero u32 source ID at source +0 |
| 4 | 4 | `stamp` | `u32` | little | spec | a nonzero u32 stamp at source +4 |
| 12 | 4 | `zero_after_stamp_word` | `u32` | little | spec | Source +12, +20, and +28 are zero u32 values |
| 20 | 4 | `zero_after_kind` | `u32` | little | spec | Source +12, +20, and +28 are zero u32 values |
| 24 | 4 | `reference_word` | `u32` | little | spec | source +24 is zero or `ff ff ff ff` |
| 28 | 4 | `zero_after_reference` | `u32` | little | spec | Source +12, +20, and +28 are zero u32 values |
| 32 | 4 | `first_handle` | `u32` | little | spec | source +32 and +36 are `c7 cf ff ff` |
| 36 | 4 | `second_handle` | `u32` | little | spec | source +32 and +36 are `c7 cf ff ff` |
| 40 | 4 | `handle_end` | `u32` | little | spec | The two-handle record stores zero at source +40 |
| 44 | 4 | `version` | `u32` | little | spec | a u32 version word at source +44 |

Unstated regions:

- `8..12` (4 B): The specification assigns no meaning to source +8.
- `16..20` (4 B): The specification assigns no meaning to source +16.

## `component_source_three_handle_record`

Spec §2 · layout: byte offsets · size: 52 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `feature_id` | `u32` | little | spec | nonzero u32 source ID at source +0 |
| 4 | 4 | `stamp` | `u32` | little | spec | a nonzero u32 stamp at source +4 |
| 12 | 4 | `zero_after_stamp_word` | `u32` | little | spec | Source +12, +20, and +28 are zero u32 values |
| 20 | 4 | `zero_after_kind` | `u32` | little | spec | Source +12, +20, and +28 are zero u32 values |
| 24 | 4 | `reference_word` | `u32` | little | spec | source +24 is zero or `ff ff ff ff` |
| 28 | 4 | `zero_after_reference` | `u32` | little | spec | Source +12, +20, and +28 are zero u32 values |
| 32 | 4 | `first_handle` | `u32` | little | spec | source +32 and +36 are `c7 cf ff ff` |
| 36 | 4 | `second_handle` | `u32` | little | spec | source +32 and +36 are `c7 cf ff ff` |
| 40 | 4 | `third_handle` | `u32` | little | spec | The three-handle record stores `c7 cf ff ff` at source +40 |
| 44 | 4 | `handle_end` | `u32` | little | spec | zero at source +44 |
| 48 | 4 | `version` | `u32` | little | spec | the u32 version word at source +48 |

Unstated regions:

- `8..12` (4 B): The specification assigns no meaning to source +8.
- `16..20` (4 B): The specification assigns no meaning to source +16.

## `extrusion_boundary_operation_trailer`

Spec §2 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/operations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_header` | `u32` | little | spec | followed by four zero bytes |
| 4 | 2 | `family` | `u16` | little | spec | The family word establishes the operation family independently of a shared class token |
| 6 | 1 | `operation` | `u8` | little | spec | a one-byte Boolean operation |
| 7 | 1 | `schema` | `u8` | little | spec | one schema byte |
| 8 | 4 | `object_id` | `u32` | little | spec | the repeated little-endian u32 object identifier |
| 12 | 4 | `zero_after_object` | `u32` | little | spec | and four zero bytes |
| 16 | 6 | `zero_prefix` | `bytes[6]` | little | spec | The 24-byte boundary form stores six zero bytes at trailer +16 |
| 22 | 2 | `marker` | `u16` | little | spec | and u16 `1` at +22 |

## `extrusion_narrow_boundary_operation_trailer`

Spec §2 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/operations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_header` | `u32` | little | spec | followed by four zero bytes |
| 4 | 2 | `family` | `u16` | little | spec | The family word establishes the operation family independently of a shared class token |
| 6 | 1 | `operation` | `u8` | little | spec | a one-byte Boolean operation |
| 7 | 1 | `schema` | `u8` | little | spec | one schema byte |
| 8 | 4 | `object_id` | `u32` | little | spec | the repeated little-endian u32 object identifier |
| 12 | 4 | `zero_after_object` | `u32` | little | spec | and four zero bytes |
| 16 | 2 | `zero_prefix` | `bytes[2]` | little | spec | The 20-byte boundary form stores two zero bytes at trailer +16 |
| 18 | 2 | `marker` | `u16` | little | spec | and u16 `1` at +18 |

## `coordinate_system_component_point`

Spec §2 · layout: byte offsets · size: 151 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 10 | `prefix` | `bytes[10]` | little | spec | begins with family byte `2d` or `2f` and suffix `80 02 00 00 00 00 00 00 00` |
| 10 | 35 | `zero_header` | `bytes[35]` | little | spec | followed by 35 zero bytes |
| 45 | 16 | `sentinel` | `bytes[16]` | little | spec | sixteen `ff` bytes |
| 61 | 8 | `zero_before_source` | `bytes[8]` | little | spec | and eight zero bytes |
| 69 | 4 | `source_id` | `u32` | little | spec | Record +69 stores a nonzero u32 LE source ID |
| 73 | 4 | `source_stamp` | `u32` | little | spec | +73 stores a nonzero non-sentinel u32 LE source stamp |
| 77 | 2 | `zero_selector` | `u16` | little | spec | +77 stores u16 zero |
| 79 | 2 | `one_selector` | `u16` | little | spec | +79 stores u16 `1` |
| 81 | 6 | `zero_before_object` | `bytes[6]` | little | spec | +81 stores six zero bytes |
| 87 | 4 | `object_id` | `u32` | little | spec | +87 stores a nonzero u32 LE object ID |
| 91 | 12 | `zero_before_handles` | `bytes[12]` | little | spec | +91 stores twelve zero bytes |
| 103 | 8 | `handles` | `bytes[8]` | little | spec | Record +103 stores `c7 cf ff ff c7 cf ff ff` |
| 111 | 4 | `zero_before_generation` | `u32` | little | spec | +111 stores u32 zero |
| 115 | 4 | `generation` | `u32` | little | spec | +115 stores a nonzero non-sentinel u32 LE generation word |
| 119 | 8 | `zero_before_origin` | `bytes[8]` | little | spec | +119 stores eight zero bytes |
| 127 | 24 | `origin` | `f64[3]` | little | spec | Three finite f64 LE values at +127, +135, and +143 store the solved origin in metres |

## `coordinate_system_extended_component_point`

Spec §2 · layout: byte offsets · size: 165 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 77 | `prefix_and_source` | `bytes[77]` | little | spec | has the same prefix through the source stamp at +73 |
| 77 | 4 | `reference_id` | `u32` | little | spec | Record +77 stores a nonzero non-sentinel u32 reference ID |
| 81 | 4 | `sentinel` | `u32` | little | spec | +81 stores `ff ff ff ff` |
| 85 | 4 | `zero_before_count` | `u32` | little | spec | +85 stores u32 zero |
| 89 | 4 | `reference_count` | `u32` | little | spec | +89 stores a positive non-sentinel u32 reference count |
| 93 | 4 | `one` | `u32` | little | spec | +93 stores u32 `1` |
| 97 | 4 | `zero_before_object` | `u32` | little | spec | +97 stores u32 zero |
| 101 | 4 | `object_id` | `u32` | little | spec | +101 stores a nonzero u32 object ID |
| 105 | 12 | `zero_before_handles` | `bytes[12]` | little | spec | +105 stores twelve zero bytes |
| 117 | 8 | `handles` | `bytes[8]` | little | spec | Record +117 stores `c7 cf ff ff c7 cf ff ff` |
| 125 | 4 | `zero_before_generation` | `u32` | little | spec | +125 stores u32 zero |
| 129 | 4 | `generation` | `u32` | little | spec | +129 stores the shared nonzero non-sentinel generation word |
| 133 | 8 | `zero_before_origin` | `bytes[8]` | little | spec | +133 stores eight zero bytes |
| 141 | 24 | `origin` | `f64[3]` | little | spec | Three finite f64 LE values at +141, +149, and +157 store the solved origin in metres |

## `coordinate_system_component_path_prefix`

Spec §2 · layout: byte offsets · size: 110 B

The counted compact component path starts immediately after this prefix. Its byte length depends on its typed entries and separators.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 73 | `common_prefix_and_source` | `bytes[73]` | little | spec | has the same 69-byte prefix and nonzero source ID as the fixed component-point records |
| 73 | 7 | `sentinel` | `bytes[7]` | little | spec | Record +73 stores seven `ff` bytes |
| 80 | 4 | `path_entry_count` | `u32` | little | spec | Record +80 stores a positive u32 LE path-entry count |
| 84 | 4 | `path_kind` | `bytes[4]` | little | spec | +84 stores a component-vector selector whose byte 1 is `02`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero |
| 88 | 4 | `zero_before_marker` | `u32` | little | spec | +88 stores four zero bytes |
| 92 | 16 | `component_marker` | `bytes[16]` | little | spec | +92 stores the duplicated compact component marker |
| 108 | 2 | `zero_before_path` | `u16` | little | spec | +108 stores two zero bytes |

Cross-checked against code:

- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs` — The owning component-path parser starts counted entries 18 bytes after the compact marker.

## `coordinate_system_component_path_suffix`

Spec §2 · layout: byte offsets · size: 86 B

Path-end-relative. An optional eight-byte terminal null slot precedes this suffix and is not part of its size.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 14 | `zero_header` | `bytes[14]` | little | spec | fourteen zero bytes |
| 14 | 4 | `one` | `u32` | little | spec | u32 LE `1` |
| 18 | 4 | `zero_before_object` | `u32` | little | spec | four zero bytes |
| 22 | 4 | `object_id` | `u32` | little | spec | a nonzero non-sentinel u32 LE object ID |
| 26 | 12 | `zero_before_handles` | `bytes[12]` | little | spec | and twelve zero bytes precede the solved suffix |
| 38 | 8 | `handles` | `bytes[8]` | little | spec | stores `c7 cf ff ff c7 cf ff ff` |
| 46 | 4 | `zero_before_generation` | `u32` | little | spec | u32 zero |
| 50 | 4 | `generation` | `u32` | little | spec | the shared nonzero non-sentinel generation word |
| 54 | 8 | `zero_before_origin` | `bytes[8]` | little | spec | eight zero bytes |
| 62 | 24 | `origin` | `f64[3]` | little | spec | three finite f64 LE origin coordinates in metres |

## `coordinate_system_ordinal_axis_tail`

Spec §2 · layout: byte offsets · size: 35 B

Origin-end-relative. One or two nonzero u16 tokens follow this fixed core and terminate the feature object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `x_axis_ordinal` | `u16` | little | spec | Two distinct u16 LE values at tail +0 and +2 are in the range `1..3` |
| 2 | 2 | `y_axis_ordinal` | `u16` | little | spec | Two distinct u16 LE values at tail +0 and +2 are in the range `1..3` |
| 4 | 23 | `zero_before_origin_z` | `bytes[23]` | little | spec | Tail +4 stores 23 zero bytes |
| 27 | 8 | `origin_z` | `f64` | little | spec | The f64 LE value at tail +27 repeats the component-point origin Z coordinate in metres |

## `coordinate_system_two_point_separator`

Spec §2 · layout: byte offsets · size: 14 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 6 | `selectors` | `u16[3]` | little | spec | stores u16 LE values `2`, `1`, and `0` |
| 6 | 2 | `first_token` | `u16` | little | spec | a nonzero u16 token |
| 8 | 2 | `one` | `u16` | little | spec | u16 `1` |
| 10 | 4 | `final_tokens` | `u16[2]` | little | spec | and two nonzero u16 tokens |

## `coordinate_system_two_point_tail`

Spec §2 · layout: byte offsets · size: 94 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `origin_yz` | `f64[2]` | little | spec | Tail +0 and +8 repeat the first point's Y and Z coordinates in metres |
| 16 | 24 | `x_direction` | `f64[3]` | little | spec | A unit X direction occupies tail +16 through +39 |
| 40 | 1 | `separator` | `u8` | little | spec | Byte +40 is zero |
| 41 | 24 | `repeated_x_direction` | `f64[3]` | little | spec | the same direction is repeated at unaligned f64 offsets +41, +49, and +57 |
| 65 | 3 | `zero_before_origin` | `bytes[3]` | little | spec | Tail +65 stores three zero bytes |
| 68 | 24 | `origin` | `f64[3]` | little | spec | Three f64 LE values at +68 store the complete first point |
| 92 | 2 | `terminal_token` | `u16` | little | spec | tail +92 stores a nonzero u16 token |

## `coordinate_system_endpoint_path_prefix`

Spec §2 · layout: byte offsets · size: 110 B

The counted compact component path starts immediately after this fixed prefix.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 17 | `family` | `bytes[17]` | little | spec | begins with `2f 80 02 00 00 00 40 00 00 75 00 00 00 75 00 00 00` |
| 17 | 28 | `zero_header` | `bytes[28]` | little | spec | followed by 28 zero bytes |
| 45 | 16 | `sentinel` | `bytes[16]` | little | spec | sixteen `ff` bytes |
| 61 | 8 | `zero_before_selector` | `bytes[8]` | little | spec | and eight zero bytes |
| 69 | 4 | `selector` | `u32` | little | spec | Record +69 stores a nonzero non-sentinel u32 LE selector |
| 73 | 7 | `zero_before_count` | `bytes[7]` | little | spec | +73 stores seven zero bytes |
| 80 | 4 | `path_entry_count` | `u32` | little | spec | +80 stores a positive u32 LE path-entry count |
| 84 | 4 | `path_kind` | `bytes[4]` | little | spec | +84 stores a component-vector selector whose byte 1 is `02`, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero |
| 88 | 4 | `token` | `u32` | little | spec | +88 stores a nonzero non-sentinel u32 LE token |
| 92 | 16 | `component_marker` | `bytes[16]` | little | spec | +92 stores the duplicated compact component marker |
| 108 | 2 | `zero_before_path` | `u16` | little | spec | +108 stores two zero bytes |

## `coordinate_system_endpoint_path_suffix`

Spec §2 · layout: byte offsets · size: 142 B

Path-end-relative after the required eight-byte null slot.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 70 | `zero_header` | `bytes[70]` | little | spec | 70 zero bytes |
| 70 | 4 | `one` | `u32` | little | spec | u32 LE `1` |
| 74 | 4 | `zero_before_object` | `u32` | little | spec | four zero bytes |
| 78 | 4 | `object_id` | `u32` | little | spec | a nonzero non-sentinel u32 LE object ID |
| 82 | 12 | `zero_before_handles` | `bytes[12]` | little | spec | and twelve zero bytes precede the 48-byte solved suffix |
| 94 | 8 | `handles` | `bytes[8]` | little | spec | The solved suffix uses the component-path point handles |
| 102 | 4 | `zero_before_generation` | `u32` | little | spec | generation, zero padding |
| 106 | 4 | `generation` | `u32` | little | spec | generation, zero padding |
| 110 | 8 | `zero_before_origin` | `bytes[8]` | little | spec | generation, zero padding |
| 118 | 24 | `origin` | `f64[3]` | little | spec | finite origin-coordinate layout |

## `coordinate_system_line_axis`

Spec §2 · layout: byte offsets · size: 113 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `handles` | `bytes[8]` | little | spec | Record +0 stores `c7 cf ff ff c7 cf ff ff` |
| 8 | 4 | `zero_before_generation` | `u32` | little | spec | +8 stores u32 zero |
| 12 | 4 | `generation` | `u32` | little | spec | +12 stores the same generation word as the component-point record |
| 16 | 16 | `zero_before_scalar` | `bytes[16]` | little | spec | +16 stores sixteen zero bytes |
| 32 | 8 | `carrier_scalar` | `f64` | little | spec | Record +32 stores a positive finite f64 carrier scalar |
| 40 | 24 | `line_point` | `f64[3]` | little | spec | Three finite f64 LE values at +40 store a point on the selected line |
| 64 | 24 | `direction` | `f64[3]` | little | spec | Three f64 LE values at +64 store a unit direction |
| 88 | 1 | `separator` | `u8` | little | spec | Byte +88 is zero |
| 89 | 24 | `repeated_direction` | `f64[3]` | little | spec | The same direction is repeated as three f64 LE values at +89 |

## `coordinate_system_xy_tail`

Spec §2 · layout: byte offsets · size: 29 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `x_reversed` | `u8` | little | spec | Bytes +0, +1, and +2 are Boolean X, Y, and Z direction-reversal flags |
| 1 | 1 | `y_reversed` | `u8` | little | spec | Bytes +0, +1, and +2 are Boolean X, Y, and Z direction-reversal flags |
| 2 | 1 | `z_reversed` | `u8` | little | spec | The complete X/Y forms have a zero Z flag |
| 3 | 24 | `origin` | `f64[3]` | little | spec | Three finite f64 LE values at +3 store the origin in metres |
| 27 | 2 | `terminator` | `u16` | little | spec | The final u16 token is nonzero |

## `coordinate_system_numerical_frame`

Spec §2 · layout: byte offsets · size: 366 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 7 | `header_zeros` | `bytes[7]` | little | spec | Name-end +0 stores seven zero bytes and schema byte `40` or `c0` · value `[0, 0, 0, 0, 0, 0, 0]` |
| 7 | 1 | `schema` | `u8` | little | spec | Name-end +0 stores seven zero bytes and schema byte `40` or `c0` |
| 8 | 4 | `object_id` | `u32` | little | spec | +8 stores the feature object ID as u32 LE |
| 12 | 4 | `zero_after_id` | `bytes[4]` | little | spec | and +12 stores four zero bytes · value `[0, 0, 0, 0]` |
| 259 | 24 | `origin` | `f64[3]` | little | spec | Name-end +259 stores three finite f64 LE values as the origin in metres |
| 283 | 4 | `form_word` | `u32` | little | spec | +283 stores u32 LE `4` · value `4` |
| 287 | 12 | `zero_before_axes` | `bytes[12]` | little | spec | +287 stores twelve zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 299 | 2 | `x_axis_ordinal` | `u16` | little | spec | +299 stores u16 LE `1` · value `1` |
| 301 | 2 | `y_axis_ordinal` | `u16` | little | spec | +301 stores u16 LE `2` · value `2` |
| 303 | 7 | `zero_before_repeated_origin` | `bytes[7]` | little | spec | and +303 stores seven zero bytes · value `[0, 0, 0, 0, 0, 0, 0]` |
| 310 | 24 | `repeated_origin` | `f64[3]` | little | spec | Name-end +310 repeats the three finite f64 LE origin values in metres |
| 334 | 4 | `translation_flag` | `u32` | little | spec | Name-end +334 stores a u32 LE translation flag (`0` or `1`) |
| 338 | 4 | `rotation_flag` | `u32` | little | spec | +338 stores a u32 LE rotation flag (`0` or `1`) |
| 342 | 24 | `rotation_angles` | `f64[3]` | little | spec | and +342 stores three finite f64 LE rotation angles `(rx, ry, rz)` in radians |

Unstated regions:

- `16..259` (243 B): Feature block metadata, timestamps, and flags between the object ID header and the solved numerical origin.

## `constructed_reference_plane_fixed_frame`

Spec §2 · layout: byte offsets · size: 97 B

Offsets begin immediately after the data-class name. The pairwise-orthogonal form uses both basis triples; the `moFixedRefPlnData_c` repeated-normal form uses one in-plane triple and duplicates the normal in the other. A valid 121-byte matrix frame at the same offset owns this 97-byte prefix.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | Three f64 values at offsets `+0`, `+8`, and `+16` store xyz origin coordinates in metres |
| 24 | 24 | `normal` | `f64[3]` | little | spec | Three f64 values at `+24`, `+32`, and `+40` store the unit normal |
| 48 | 1 | `frame_marker` | `u8` | little | spec | Byte `+48` is `1` in the 97-byte frame |
| 49 | 24 | `u_axis` | `f64[3]` | little | spec | In the pairwise-orthogonal form, unit in-plane u- and v-axes occupy the unaligned f64 triples at `+49`, `+57`, `+65` and `+73`, `+81`, `+89` |
| 73 | 24 | `v_axis` | `f64[3]` | little | spec | In the pairwise-orthogonal form, unit in-plane u- and v-axes occupy the unaligned f64 triples at `+49`, `+57`, `+65` and `+73`, `+81`, `+89` |

## `reference_plane_data_head`

Spec §2 · layout: byte offsets · size: 49 B

Offsets begin after the plane-data object's class token or class declaration. With flag `1` the head is the first 49 bytes of the 97-byte `constructed_reference_plane_fixed_frame`.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `point` | `f64[3]` | little | spec | Its head is the plane's point (three f64, metres) |
| 24 | 24 | `normal` | `f64[3]` | little | spec | its unit normal (three f64) |
| 48 | 1 | `flag` | `u8` | little | spec | With flag `1` the head continues as the 97-byte frame |

## `constructed_reference_plane_matrix_frame`

Spec §2 · layout: byte offsets · size: 121 B

Offsets begin immediately after the `moConstraintCoincLineAtAnglePlaneRefplaneData_c`, `moConstraintCoincLinePerpPlaneRefplaneData_c`, `moFacePtRefPlnData_c`, `moFaceRefPlnData_c`, or `moPerLinePtRefPlnData_c` class name, or after the class token of a `moFaceRefPlnData_c` object.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | Its origin, normal, and byte `1` use offsets `+0` through `+48` of the 97-byte frame |
| 24 | 24 | `normal` | `f64[3]` | little | spec | Its origin, normal, and byte `1` use offsets `+0` through `+48` of the 97-byte frame |
| 48 | 1 | `frame_marker` | `u8` | little | spec | Its origin, normal, and byte `1` use offsets `+0` through `+48` of the 97-byte frame |
| 49 | 72 | `basis_matrix` | `f64[9]` | little | spec | A right-handed orthonormal 3×3 matrix occupies the unaligned f64 fields at offsets `+49` through `+113` in row-major order |

## `constructed_reference_plane_minimal_frame`

Spec §2 · layout: byte offsets · size: 81 B

Offsets begin immediately after the `moDefaultRefPlnData_c`, `moConstraintPrllPlnTanOneCylinderRefplaneData_c`, `moConstraintCoincLineParallelPlaneRefplaneData_c`, `moFaceRefPlnData_c`, or `moPerLinePtRefPlnData_c` class name, or after the class token of a `moFaceRefPlnData_c` object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | Three f64 values at offsets `+0`, `+8`, and `+16` store xyz origin coordinates in metres |
| 24 | 24 | `normal` | `f64[3]` | little | spec | Three f64 values at `+24`, `+32`, and `+40` store the unit normal |
| 48 | 1 | `frame_marker` | `u8` | little | spec | The 81-byte frame has byte `0` at `+48` |
| 49 | 24 | `translation` | `f64[3]` | little | spec | the negated origin as three f64 at `+49`, `+57`, and `+65` |
| 73 | 8 | `scale` | `f64` | little | spec | and f64 `1` at `+73` |

## `component_face_nested_reference_prefix`

Spec §2 · layout: byte offsets · size: 102 B

Offsets begin at the `moCompFace_c` body. The nested class declaration is variable within the fixed region; the component-path entries follow the marker tail.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | class token at `+0` |
| 2 | 4 | `record_version` | `u32` | little | spec | u32 `2` at `+2` |
| 6 | 2 | `flags` | `bytes[2]` | little | spec | zero flags at `+6` |
| 84 | 16 | `component_marker` | `bytes[16]` | little | spec | component marker at `+84` |
| 100 | 2 | `marker_tail` | `u16` | little | spec | zero marker tail at `+100..+101` |

Unstated regions:

- `8..84` (76 B): The nested `moFaceRef_c` class declaration occupies a variable position before the component marker.

## `component_face_compact_reference_prefix`

Spec §2 · layout: byte offsets · size: 82 B

Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | class token at `+0` |
| 2 | 4 | `record_version` | `u32` | little | spec | u32 `2` at `+2` |
| 6 | 2 | `flags` | `bytes[2]` | little | spec | fixed zero-flag prefix |
| 64 | 16 | `component_marker` | `bytes[16]` | little | spec | component-path marker 64 bytes after the body start |
| 80 | 2 | `marker_tail` | `u16` | little | spec | zero marker tail at `+80..+81` |

Unstated regions:

- `8..64` (56 B): Fixed carrier bytes before the component marker.

## `component_face_flagged_operation_prefix`

Spec §2 · layout: byte offsets · size: 86 B

Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | class token at `+0` |
| 2 | 4 | `record_version` | `u32` | little | spec | u32 `2` at `+2` |
| 6 | 2 | `flags` | `bytes[2]` | little | spec | `40 00` flags at `+6..+7` |
| 68 | 16 | `component_marker` | `bytes[16]` | little | spec | component-path marker 68 bytes after the body start |
| 84 | 2 | `marker_tail` | `u16` | little | spec | zero marker tail at `+84..+85` |

Unstated regions:

- `8..68` (60 B): Fixed carrier bytes before the component marker.

## `component_face_shell_operation_prefix`

Spec §2 · layout: byte offsets · size: 122 B

Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | class token at `+0` |
| 2 | 4 | `record_version` | `u32` | little | spec | u32 `2` at `+2` |
| 6 | 2 | `flags` | `bytes[2]` | little | spec | `40 00` flags at `+6..+7` |
| 104 | 16 | `component_marker` | `bytes[16]` | little | spec | has its component-path marker at `+104` |
| 120 | 2 | `marker_tail` | `u16` | little | spec | zero marker tail at `+120..+121` |

Unstated regions:

- `8..104` (96 B): Fixed carrier bytes before the component marker.

## `component_face_shell_extended_operation_prefix`

Spec §2 · layout: byte offsets · size: 126 B

Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | class token at `+0` |
| 2 | 4 | `record_version` | `u32` | little | spec | u32 `2` at `+2` |
| 6 | 2 | `flags` | `bytes[2]` | little | spec | `40 00` flags at `+6..+7` |
| 108 | 16 | `component_marker` | `bytes[16]` | little | spec | in the extended form, at `+108` |
| 124 | 2 | `marker_tail` | `u16` | little | spec | zero marker tail at `+124..+125` |

Unstated regions:

- `8..108` (100 B): Fixed carrier bytes before the component marker.

## `temporary_axis_reference_nine_scalar`

Spec §2 · layout: byte offsets · size: 311 B

Offsets begin at the class declaration. The complete nine-scalar body ends before its exact tagged or declared boundary.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/axes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `class_marker` | `bytes[4]` | little | spec | The declaration starts with `ff ff 01 00` · value `[255, 255, 1, 0]` |
| 4 | 2 | `name_length` | `u16` | little | spec | name length `15` at `+4` · value `15` |
| 6 | 15 | `name` | `bytes[15]` | little | spec | class name `moTempAxisRef_w` at `+6` · value `[109, 111, 84, 101, 109, 112, 65, 120, 105, 115, 82, 101, 102, 95, 119]` |
| 223 | 8 | `handles` | `bytes[8]` | little | spec | two `c7 cf ff ff` handle words at declaration offsets `+223` and `+227` · value `[199, 207, 255, 255, 199, 207, 255, 255]` |
| 231 | 4 | `zero_before_version` | `bytes[4]` | little | spec | followed by a zero u32 and a version-number word · value `[0, 0, 0, 0]` |
| 235 | 4 | `version` | `u32` | little | spec | followed by a zero u32 and a version-number word |
| 239 | 72 | `axis_frame` | `f64[9]` | little | spec | Nine little-endian f64 values begin at declaration offset `+239`. |

Unstated regions:

- `21..223` (202 B): Undecoded class-body bytes between the class name and the handle pair.

## `temporary_axis_compact_boundary`

Spec §2 · layout: byte offsets · size: 13 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/axes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 7 | `zero` | `bytes[7]` | little | spec | zero bytes at boundary offset `+0` · value `[0, 0, 0, 0, 0, 0, 0]` |
| 7 | 6 | `prologue` | `bytes[6]` | little | spec | the prologue at `+7` · value `[255, 254, 255, 0, 4, 0]` |

## `temporary_axis_declared_boundary_prefix`

Spec §2 · layout: byte offsets · size: 7 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/axes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `zero` | `bytes[1]` | little | spec | zero at `+0` · value `[0]` |
| 1 | 4 | `class_marker` | `bytes[4]` | little | spec | the class marker at `+1` · value `[255, 255, 1, 0]` |
| 5 | 2 | `name_length` | `u16` | little | spec | name length at `+5` |

## `cut_list_folder_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 43 B

The bytes a cut-list folder writes after its last item.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `one` | `u32` | little | spec | u32 `1`, i32 `-1`, a little-endian u32 count · value `1` |
| 4 | 4 | `minus_one` | `i32` | little | spec | i32 `-1`, a little-endian u32 count · value `-1` |
| 8 | 4 | `word` | `u32` | little | spec | a little-endian u32 count (`1`, `2` or `3`) |
| 12 | 23 | `zeros` | `bytes[23]` | little | spec | 23 zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 35 | 4 | `flag_after_zeros` | `u32` | little | spec | 23 zero bytes, u32 `1` or `0`, u32 `1` |
| 39 | 4 | `one_last` | `u32` | little | spec | 23 zero bytes, u32 `1` or `0`, u32 `1` · value `1` |

## `cut_list_sort_head`

Spec §Extrusion feature objects · layout: byte offsets · size: 10 B

The bytes a solid-body folder that holds a cut list writes before its `moCutListSortOptions_c`.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word` | `u32` | little | spec | u32 `0` or `1`, six zero bytes |
| 4 | 6 | `zeros` | `bytes[6]` | little | spec | six zero bytes and a `moCutListSortOptions_c` · value `[0, 0, 0, 0, 0, 0]` |

## `body_folder_zero_block_before_10000`

Spec §2.3 · layout: byte offsets · size: 10 B

The ten bytes a body folder writes after its feature-object block in a file whose `swVersion` is below 10000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `flag` | `u16` | little | spec | can be u16 `1` |
| 2 | 8 | `zeros` | `bytes[8]` | little | spec | the eight bytes after it are zero · value `[0, 0, 0, 0, 0, 0, 0, 0]` |

## `detail_folder_item_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 2 B

The bytes a detail folder writes after its 64-byte block tail when an object follows directly, before that object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `one` | `u16` | little | spec | a little-endian u16 `1` and then that object · value `1` |

## `stream_end_trailer`

Spec §2.2 · layout: byte offsets · size: 8 B

The last eight bytes of a `ResolvedFeatures` stream whose last object is a favourite handle.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/reader.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `marker` | `bytes[8]` | little | spec | the eight bytes i32 `-1` and u32 `0` · value `[255, 255, 255, 255, 0, 0, 0, 0]` |

## `detail_cabinet_link_tail`

Spec §2.3 · layout: byte offsets · size: 4 B

The bytes a detail cabinet writes after its two f64 in a file whose `swVersion` is below 10000, before the next object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `zeros` | `bytes[2]` | little | spec | followed by two zero bytes · value `[0, 0]` |
| 2 | 2 | `word` | `u16` | little | spec | a little-endian u16 link word |

## `sketch_relation_head_before_10000`

Spec §Sketch objects · layout: byte offsets · size: 30 B

The bytes a sketch relation writes after its i32 `-1` in a file whose `swVersion` is below 10000, before its operand handles.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 14 | `zeros` | `bytes[14]` | little | spec | fourteen zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 14 | 4 | `relation_type` | `u32` | little | spec | the u32 relation type |
| 18 | 2 | `operand_count` | `u16` | little | spec | the operand count, the row flag |
| 20 | 2 | `row_flag` | `u16` | little | spec | the operand count, the row flag |
| 22 | 4 | `third` | `u32` | little | spec | a u32 in place of the u16 (its high half is zero) |
| 26 | 4 | `last` | `u32` | little | spec | and the last u32 |

## `compact_plane_box_lead_before_9000`

Spec §Sketch objects · layout: byte offsets · size: 46 B

The bytes of a `moCompRefPlane_c` from the end of its time stamp to its box in a file whose `swVersion` is below 9000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 30 | 8 | `sentinels` | `bytes[8]` | little | spec | two i32 `-12345` at +30 · value `[199, 207, 255, 255, 199, 207, 255, 255]` |
| 38 | 4 | `zero` | `u32` | little | spec | u32 `0` at +38 · value `0` |
| 42 | 4 | `version` | `u32` | little | spec | the version at +42 |

Unstated regions:

- `0..30` (30 B): The handle block's fields before its `-12345` words.

## `box_plane_value_tail`

Spec §Sketch objects · layout: byte offsets · size: 89 B

The bytes a box-form plane writes after the f64 `1` of its frame. No field of the plane states how many values follow, so a decoder that reads the record asserts the count and reports `feature.archive-layout-assumed`.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 88 | `values` | `f64[11]` | little | spec | eleven f64 values |
| 88 | 1 | `zero` | `u8` | little | spec | a zero byte before the next object · value `0` |

## `sketch_dimension_tail_before_8000`

Spec §Sketch objects · layout: byte offsets · size: 10 B

The bytes a sketch dimension writes after its handle objects in a file whose `swVersion` is below 8000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 6 | `words` | `bytes[6]` | little | spec | three little-endian u16 values, each `1`, `2` or `3` |
| 6 | 4 | `zero` | `u32` | little | spec | and u32 `0` · value `0` |

## `scale_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 36 B

Offsets from the end of the scale's `moPMarkRecord_c`. The scaled bodies follow the body count.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/stored.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead_word` | `u32` | little | spec | then its scale tail: a little-endian u32 (`0` or `1`) |
| 4 | 24 | `factors` | `f64[3]` | little | spec | three little-endian f64 scale factors |
| 28 | 4 | `center` | `u32` | little | spec | `0` is read as the centroid of the scaled bodies and `1` as the model origin. Both readings are assumed. |
| 32 | 2 | `zero` | `u16` | little | spec | a little-endian u32 center word, u16 `0` · value `0` |
| 34 | 2 | `body_count` | `u16` | little | spec | a little-endian u16 count *b* of scaled bodies |

## `scale_body_reference`

Spec §Extrusion feature objects · layout: byte offsets · size: 63 B

One scaled-body reference. The first starts at the body count. Later references of the same tag pair sit later in the interval.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/scale_tail.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `body_tag` | `u16` | little | spec | A reference is a class tag |
| 2 | 2 | `child_tag` | `u16` | little | spec | a second class tag |
| 4 | 4 | `form` | `u32` | little | spec | u32 `2` · value `2` |
| 8 | 3 | `flags` | `bytes[3]` | little | spec | three zero bytes · value `[0, 0, 0]` |
| 11 | 4 | `identity` | `u32` | little | spec | a nonzero u32 identity |
| 15 | 4 | `identity_copy` | `u32` | little | spec | the same identity again |
| 19 | 28 | `zeros` | `bytes[28]` | little | spec | 28 zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 47 | 16 | `sentinel` | `bytes[16]` | little | spec | sixteen `ff` bytes · value `[255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255]` |

## `weldment_feature_own_bytes`

Spec §2.3 · layout: byte offsets · size: 8 B

The bytes a weldment feature writes after its feature-object block.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero` | `u32` | little | spec | writes little-endian u32 `0` · value `0` |
| 4 | 4 | `one` | `u32` | little | spec | u32 `1` of its own · value `1` |

## `body_move_transform`

Spec §2 · layout: byte offsets · size: 204 B

Offsets begin after the last body of the moMoveCopyBodyData_c. Lengths use metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/body_move.rs`
- `crates/cadmpeg-codec-sldprt/src/resolved_features/direct_edits.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 72 | `rotation` | `f64[9]` | little | spec | nine little-endian f64 of a 3 by 3 rotation |
| 72 | 8 | `words` | `u32[2]` | little | spec | two little-endian u32, the first `1` for the identity |
| 80 | 24 | `shift` | `f64[3]` | little | spec | the whole translation at +80 |
| 104 | 8 | `unit` | `f64` | little | spec | f64 `1.0` at +104 · value `1.0` |
| 112 | 8 | `zeros` | `bytes[8]` | little | spec | eight zero bytes at +112 · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 120 | 24 | `center` | `f64[3]` | little | spec | the center of the bodies at +120 |
| 144 | 4 | `zero` | `bytes[4]` | little | spec | four zero bytes at +144 · value `[0, 0, 0, 0]` |
| 148 | 24 | `angles` | `f64[3]` | little | spec | three angles in radians at +148 |
| 172 | 24 | `delta` | `f64[3]` | little | spec | the stated translation at +172 |
| 196 | 4 | `copy` | `u32` | little | spec | a little-endian u32 at +196 |
| 200 | 4 | `copies` | `u32` | little | spec | the little-endian u32 count of the copies at +200 |

## `revolution_turn_block`

Spec §Extrusion feature objects · layout: byte offsets · size: 9 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`
- `crates/cadmpeg-codec-sldprt/src/resolved_features/turn_sense.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `lead` | `bytes[2]` | little | spec | the nine-byte turn block: two zero bytes · value `[0, 0]` |
| 2 | 1 | `reverse` | `u8` | little | spec | the reverse byte at +2 |
| 3 | 2 | `pad` | `bytes[2]` | little | spec | two zero bytes at +3 · value `[0, 0]` |
| 5 | 4 | `word` | `u32` | little | spec | a little-endian u32 at +5 |

## `revolution_line_reference_record_tail`

Spec §2 · layout: byte offsets · size: 57 B

Offsets begin at the tail, the last seven values of an moLineRef_w scalar record and the zero byte after them. The tail states a segment of the line: its length, its start and its direction.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/axes.rs`
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `length` | `f64` | little | spec | the length of a segment of the line in metres, a positive value, at tail offset `+0` |
| 8 | 24 | `point` | `f64[3]` | little | spec | the start of the segment, a point on the axis in metres, at tail offset `+8` |
| 32 | 24 | `direction` | `f64[3]` | little | spec | the unit axis direction, from the start of the segment to its end, at tail offset `+32` |
| 56 | 1 | `zero` | `bytes[1]` | little | spec | one zero byte at tail offset `+56` · value `[0]` |

## `revolution_line_reference_source_cell`

Spec §2 · layout: byte offsets · size: 16 B

Offsets begin at the source cell; the handle words follow at +44 or +48 in the declared and addressed variants.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/axes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | the u32 source identifier of one profile object |
| 4 | 4 | `identity` | `u32` | little | spec | a nonzero opaque u32 identity |
| 8 | 2 | `token` | `u16` | little | spec | a non-null high-bit u16 class token of the line handle |
| 10 | 2 | `line` | `u16` | little | spec | the u16 position of the axis line |
| 12 | 4 | `marker` | `bytes[4]` | little | spec | and `ff ff ff ff` · value `[255, 255, 255, 255]` |

## `revolution_line_reference_versioned_prefix`

Spec §2 · layout: byte offsets · size: 32 B

Offsets begin at the end of the three handles; the axis tail follows at +32.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/axes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_word` | `bytes[4]` | little | spec | a zero u32 at +0 · value `[0, 0, 0, 0]` |
| 4 | 4 | `version` | `u32` | little | spec | a nonzero version number at +4 |
| 8 | 12 | `zero_run` | `bytes[12]` | little | spec | twelve zero bytes at +8 · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 20 | 4 | `marker` | `bytes[4]` | little | spec | four `ff` bytes at +20 · value `[255, 255, 255, 255]` |
| 24 | 8 | `zero_scalar` | `bytes[8]` | little | spec | a zero f64 at +24 · value `[0, 0, 0, 0, 0, 0, 0, 0]` |

## `revolution_end_spec`

Spec §Extrusion feature objects · layout: byte offsets · size: 52 B

Offsets begin after the class declaration or class token. An end at a face replaces the bytes from +16 with four zero bytes and the face reference.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead` | `u32` | little | spec | A `moRevEndSpec_c` body writes a little-endian u32 `1` · value `1` |
| 4 | 8 | `zero_run` | `bytes[8]` | little | spec | eight zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 12 | 4 | `condition` | `u32` | little | spec | the little-endian u32 end condition at body +12 |
| 16 | 12 | `zero_gap` | `bytes[12]` | little | spec | twelve zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 28 | 16 | `values` | `f64[2]` | little | spec | two f64 (`0.01`) |
| 44 | 8 | `zero_tail` | `bytes[8]` | little | spec | eight zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0]` |

## `linear_pattern_reverse_flags`

Spec §2 · layout: byte offsets · size: 6 B

Offsets begin at the reverse-flag u32; the first direction's reference follows at +6. Where the display objects leave the reader four bytes into the record, the u32 and the two zero bytes precede that position and the separator stands there (§2.3).

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/patterns.rs`
- `crates/cadmpeg-codec-sldprt/src/carchive/reader.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `first` | `u8` | little | spec | Its byte 0 is the flag of the first direction |
| 1 | 1 | `second` | `u8` | little | spec | its byte 1 is the flag of the second direction |
| 2 | 2 | `zero` | `bytes[2]` | little | spec | bytes 2 and 3 are zero · value `[0, 0]` |
| 4 | 2 | `separator` | `bytes[2]` | little | spec | The u32 before u16 `0` and the first direction's reference · value `[0, 0]` |

## `blend_options_block`

Spec §Extrusion feature objects · layout: byte offsets · size: 201 B

Offsets begin at the block, which follows the cross-sections and u32 `0` of a `moBlend_c` loft.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/blend.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `one` | `u32` | little | spec | u32 `1` at +4 · value `1` |
| 12 | 4 | `zero` | `u32` | little | spec | u32 `0` at +12 · value `0` |
| 32 | 8 | `zero_f64` | `bytes[8]` | little | spec | eight zero bytes at +32 · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 72 | 24 | `zero_run` | `bytes[24]` | little | spec | 24 zero bytes at +72 · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 99 | 8 | `unit_first` | `f64` | little | spec | f64 `1` at +99 · value `1.0` |
| 107 | 16 | `zero_gap` | `bytes[16]` | little | spec | sixteen zero bytes at +107 · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 123 | 8 | `unit_second` | `f64` | little | spec | f64 `1` at +123 · value `1.0` |
| 131 | 8 | `unit_third` | `f64` | little | spec | f64 `1` at +131 · value `1.0` |
| 160 | 16 | `flags_lead` | `bytes[16]` | little | spec | the sixteen bytes `01 00 00 00 00 00 00 00 00 00 00 00 01 00 00 00` at +160 · value `[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]` |
| 188 | 4 | `merge` | `u32` | little | spec | `0` for a result of its own, `1` or `2` for a join. |
| 192 | 9 | `flags_tail` | `bytes[9]` | little | spec | the nine bytes `01 01 01 01 01 00 00 00 00` at +192 · value `[1, 1, 1, 1, 1, 0, 0, 0, 0]` |

Unstated regions:

- `0..4` (4 B): The u32 word at +0; its meaning is open item DR-1191.
- `8..12` (4 B): The u32 word at +8; its meaning is open item DR-1191.
- `16..32` (16 B): The two f64 at +16; their meaning is open item DR-1191.
- `40..64` (24 B): The three f64 at +40; their meaning is open item DR-1191.
- `64..72` (8 B): The two u32 words at +64; their meaning is open item DR-1191.
- `96..99` (3 B): The three bytes at +96; their meaning is open item DR-1191.
- `139..160` (21 B): The 21 bytes at +139; their meaning is open item DR-1191.
- `176..188` (12 B): The twelve bytes at +176; their meaning is open item DR-1191.

## `axis_tail_version_15000_prefix`

Spec §Extrusion feature objects · layout: byte offsets · size: 24 B

Offsets begin at the handle block's version word; the seven f64 of the tail follow at +24.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | twenty zero bytes in files of `swVersion` 15000 · value `15000` |
| 4 | 20 | `zeros` | `bytes[20]` | little | spec | twenty zero bytes in files of `swVersion` 15000 · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `revolution_line_reference_nested_end`

Spec §2 · layout: byte offsets · size: 6 B

Offsets begin after the seventh value of the nested-sketch-handle moLineRef_w record.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/axes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `zero` | `bytes[5]` | little | spec | five zero bytes at end offset `+0` · value `[0, 0, 0, 0, 0]` |
| 5 | 1 | `selector` | `u8` | little | spec | a nonzero selector byte at end offset `+5` |

## `cosmetic_thread_component_edge_wrapper_prefix`

Spec §2 · layout: byte offsets · size: 17 B

Offsets begin at the component-edge body. The compact edge-selection vector or the immediate edge-reference child follows this fixed wrapper prefix.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `inner_class_token` | `u16` | little | spec | inner high-bit u16 class token at body +0 |
| 2 | 7 | `wrapper_flags` | `bytes[7]` | little | spec | byte `02` at +2, zero bytes at +3..+8 · value `[2, 0, 0, 0, 0, 0, 0]` |
| 9 | 4 | `component_count` | `u32` | little | spec | equal nonzero little-endian u32 component counts at +9 and +13 |
| 13 | 4 | `component_count_copy` | `u32` | little | spec | equal nonzero little-endian u32 component counts at +9 and +13 |

## `cosmetic_thread_repeated_edge_ref_prefix`

Spec §2 · layout: byte offsets · size: 8 B

Offsets begin at the body opened by the repeated edge-reference class token.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `prefix` | `bytes[8]` | little | spec | `01 00 00 00 00 00 00 00` · value `[1, 0, 0, 0, 0, 0, 0, 0]` |

## `display_lists_scene_source_binding`

Spec §8 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/tessellation.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `marker` | `bytes[12]` | little | spec | `00 00 00 00 00 00 30 40 00 00 00 00` · value `[0, 0, 0, 0, 0, 0, 48, 64, 0, 0, 0, 0]` |
| 12 | 4 | `source_id` | `u32` | little | spec | nonzero u32 LE source identifier |

## `display_lists_inline_visual_properties_prefix`

Spec §8 · layout: byte offsets · size: 22 B

The variable-length UTF-16LE material name begins at the end of this prefix. The class tag's value is the stream's own.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/appearance.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_tag` | `u16` | little | spec | class-reference tag, a u16 LE value with bit 15 set |
| 2 | 4 | `packed_color` | `u32` | little | spec | packed `0x00BBGGRR` colour is u32 LE at `+2` |
| 6 | 12 | `uninterpreted` | `bytes[12]` | little | derived | The bytes are retained without assigned semantics. |
| 18 | 3 | `name_marker` | `bytes[3]` | little | spec | Bytes `ff fe ff` at `+18` · value `[255, 254, 255]` |
| 21 | 1 | `name_length` | `u8` | little | spec | u8 UTF-16 code-unit count at `+21` |

## `decal_properties_body`

Spec §8 · layout: byte offsets · size: 84 B

The framed decal preset path begins at the end of this body.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 8 | `horizontal_location` | `f64` | little | spec | decal horizontal location as f64 LE at `+8` |
| 16 | 8 | `vertical_location` | `f64` | little | spec | decal vertical location as f64 LE at `+16` |
| 24 | 8 | `rotation` | `f64` | little | spec | decal rotation in degrees as f64 LE at `+24` |
| 32 | 8 | `width` | `f64` | little | spec | decal width as f64 LE at `+32` |
| 40 | 8 | `height` | `f64` | little | spec | decal height as f64 LE at `+40` |

Unstated regions:

- `0..8` (8 B): §8 states no field before the horizontal location.
- `48..84` (36 B): §8 states no field between the height and the preset path.

## `display_lists_decal_face_entry`

Spec §8 · layout: byte offsets · size: 32 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `face_id` | `u32` | little | spec | face identifier as u32 LE at `+0` |
| 4 | 16 | `zero_prefix` | `bytes[16]` | little | spec | 16 zero bytes at `+4` |
| 20 | 4 | `width` | `f32` | little | spec | extent pair as two f32 LE at `+20` and `+24` |
| 24 | 4 | `height` | `f32` | little | spec | extent pair as two f32 LE at `+20` and `+24` |
| 28 | 4 | `zero_tail` | `u32` | little | spec | a zero u32 LE at `+28` |

## `visual_states_feature_appearance_prefix`

Spec §8 · layout: byte offsets · size: 36 B

The prefix ends after the packed colour. The remaining visual-property payload is outside this fixed layout.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/appearance.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `prelude` | `u32` | little | spec | begins with an unconstrained u32 LE object prelude |
| 4 | 4 | `feature_source_id` | `u32` | little | spec | the feature source ID |
| 8 | 4 | `feature_timestamp` | `u32` | little | spec | the feature timestamp |
| 12 | 4 | `selector_one_a` | `u32` | little | spec | u32 LE values `1`, `1`, and `2` · value `1` |
| 16 | 4 | `selector_one_b` | `u32` | little | spec | u32 LE values `1`, `1`, and `2` · value `1` |
| 20 | 4 | `selector_two` | `u32` | little | spec | u32 LE values `1`, `1`, and `2` · value `2` |
| 24 | 6 | `instance_prefix` | `bytes[6]` | little | spec | bytes `07 80 01 00 00 00` · value `[7, 128, 1, 0, 0, 0]` |
| 30 | 2 | `marker` | `bytes[2]` | little | spec | marker `09 80` · value `[9, 128]` |
| 32 | 4 | `packed_color` | `u32` | little | spec | packed `0x00BBGGRR` colour follows the marker |

## `transformed_reference_plane_metadata`

Spec §8 · layout: byte offsets · size: 25 B

Body-relative fixed prologue; ten f64 values follow only when extent_present is one.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/metadata.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `opaque` | `bytes[24]` | little | spec | +0 \| bytes[24] \| opaque serializer prologue |
| 24 | 1 | `extent_present` | `u8` | little | spec | +24 \| u8 \| extent presence: 0 or 1 |

## `transformed_reference_enclosure_extent`

Spec §8 · layout: byte offsets · size: 80 B

Relative to the optional extent at class body +25. All fields are stored lengths in metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/metadata.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `center` | `f64[3]` | little | spec | +25 \| f64[3] \| stored enclosure center |
| 24 | 24 | `upper` | `f64[3]` | little | spec | +49 \| f64[3] \| axis-aligned upper |
| 48 | 24 | `lower` | `f64[3]` | little | spec | +73 \| f64[3] \| axis-aligned lower |
| 72 | 8 | `radius` | `f64` | little | spec | +97 \| f64 \| stored enclosing-sphere radius |

## `display_lists_compact_face_header`

Spec §8 · layout: byte offsets · size: 8 B

Offsets begin after the `uoTempFaceTessData_c` class token. The first descriptor starts at the end of this compact header.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `triangle_count` | `u32` | little | spec | triangle count as u32 LE at `+0` |
| 4 | 4 | `strip_count` | `u32` | little | spec | strip count as u32 LE at `+4` |

## `display_lists_extended_face_header`

Spec §8 · layout: byte offsets · size: 40 B

Offsets begin after the `uoTempFaceTessData_c` class token. The first descriptor starts at the end of this extended header.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/tessellation.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `triangle_count` | `u32` | little | spec | triangle count as u32 LE at `+0` |
| 4 | 4 | `strip_count` | `u32` | little | spec | strip count as u32 LE at `+4` |
| 8 | 4 | `form` | `u32` | little | spec | u32 LE values `1`, `0`, `0`, and one nonzero token at `+8`, `+12`, `+16`, and `+20` |
| 12 | 4 | `zero_at_12` | `u32` | little | spec | u32 LE values `1`, `0`, `0`, and one nonzero token at `+8`, `+12`, `+16`, and `+20` |
| 16 | 4 | `zero_at_16` | `u32` | little | spec | u32 LE values `1`, `0`, `0`, and one nonzero token at `+8`, `+12`, `+16`, and `+20` |
| 20 | 4 | `form_token` | `u32` | little | spec | u32 LE values `1`, `0`, `0`, and one nonzero token at `+8`, `+12`, `+16`, and `+20` |
| 24 | 16 | `zero_tail` | `bytes[16]` | little | spec | followed by 16 zero bytes at `+24` |

## `draft_plane_reference_prefix`

Spec §2 · layout: byte offsets · size: 112 B

The variable component-path entries follow this prefix. Offsets begin at the lane-scoped plane-reference token.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `token` | `u16` | little | spec | +0 \| u16 LE \| lane-scoped plane-reference token |
| 2 | 2 | `child_token` | `u16` | little | spec | +2 \| u16 LE \| non-`ffff` tagged child token |
| 4 | 4 | `form` | `u32` | little | spec | +4 \| u32 LE \| value `2` |
| 8 | 3 | `wrapper_flags` | `bytes[3]` | little | spec | +8 \| bytes[3] \| `00 00 00` or `40 00 00` wrapper flags |
| 11 | 4 | `identity` | `u32` | little | spec | +11 \| u32 LE \| nonzero reference identity |
| 15 | 4 | `identity_copy` | `u32` | little | spec | +15 \| u32 LE \| repeated reference identity |
| 47 | 16 | `sentinel` | `bytes[16]` | little | spec | +47 \| bytes[16] \| `ff` |
| 72 | 2 | `instance_token` | `u16` | little | spec | +72 \| u16 LE \| tagged instance token |
| 74 | 4 | `role` | `u32` | little | spec | +74 \| u32 LE \| role word |
| 78 | 4 | `zero_at_78` | `u32` | little | spec | +78 \| u32 LE \| zero |
| 82 | 4 | `cell_count` | `u32` | little | spec | +82 \| u32 LE \| component-vector cell count, two or more |
| 86 | 4 | `path_kind` | `bytes[4]` | little | spec | +86 \| bytes[4] \| component-vector selector: byte 1 is `02` or `03`, byte 0 is a lane-specific subtype, and bytes 2–3 are zero |
| 90 | 4 | `selector` | `u32` | little | spec | +90 \| u32 LE \| component selector |
| 94 | 16 | `component_marker` | `bytes[16]` | little | spec | +94 \| bytes[16] \| duplicated component-vector marker |
| 110 | 2 | `marker_tail` | `u16` | little | spec | +110 \| u16 LE \| zero marker tail |

Unstated regions:

- `19..47` (28 B): Zero bytes.
- `63..72` (9 B): Zero bytes.

## `component_vector_header`

Spec §2 · layout: byte offsets · size: 30 B

The cells of the component paths follow this header, which every component vector has.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `cell_count` | `u32` | little | spec | a nonzero u32 LE cell count |
| 4 | 4 | `selection_role` | `bytes[4]` | little | spec | a component-vector selector whose byte 1 is `02` for the parting-tool selection or `03` for a drafted-face selection, whose byte 0 is a lane-specific subtype, and whose final two bytes are zero |
| 8 | 4 | `selector` | `u32` | little | spec | a u32 LE selector |
| 12 | 16 | `component_marker` | `bytes[16]` | little | spec | the 16-byte duplicated component marker |
| 28 | 2 | `marker_tail` | `u16` | little | spec | a u16 LE zero tail |

## `draft_aligned_direction_frame`

Spec §2 · layout: byte offsets · size: 120 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `handles` | `bytes[8]` | little | spec | The frame starts with `c7 cf ff ff c7 cf ff ff` |
| 8 | 4 | `zero_at_8` | `u32` | little | spec | u32 zero |
| 12 | 4 | `address` | `u32` | little | spec | a nonzero u32 address |
| 96 | 24 | `pull_direction` | `f64[3]` | little | spec | the xyz pull-direction unit vector is the final three values at +96, +104, and +112 |

Unstated regions:

- `16..24` (8 B): Zero bytes.
- `24..96` (72 B): Nine finite f64 LE values precede the pull direction.

## `draft_extended_direction_frame`

Spec §2 · layout: byte offsets · size: 153 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `handles` | `bytes[8]` | little | spec | The frame starts with `c7 cf ff ff c7 cf ff ff` |
| 8 | 4 | `zero_at_8` | `u32` | little | spec | u32 zero |
| 12 | 4 | `address` | `u32` | little | spec | a nonzero u32 address |
| 129 | 24 | `pull_direction` | `f64[3]` | little | spec | an unaligned xyz unit vector occupies +129, +137, and +145 |

Unstated regions:

- `16..24` (8 B): Zero bytes.
- `24..120` (96 B): Twelve finite f64 LE values; the final three do not form a unit vector in this form.
- `120..129` (9 B): Zero-byte extended-form discriminator.

## `current_indexed_spatial_xyz_point_prefix`

Spec §2 · layout: byte offsets · size: 96 B

The fixed prefix ends at the relation terminator. An ordinary geometry point uses tail words `8`, `1`; a relation point uses `1`, `0`. The following native tail is bounded by a sketch marker at +158 or +162 after a four-byte separator, or by the terminal reference-table prefix.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A current-prefix indexed XYZ spatial point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes |
| 13 | 4 | `sentinel` | `f32` | little | spec | little-endian f32 `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | admitted native-kind/locus pairs |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `profile_role` | `u16` | little | spec | profile role u16 `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `0e 00` at marker +56 |
| 58 | 24 | `coordinates` | `f64[3]` | little | spec | xyz coordinates at marker +58 |
| 82 | 2 | `tail_word_0` | `u16` | little | spec | u16 `8` for an ordinary point or `1` for a relation point at marker +82 |
| 84 | 2 | `tail_word_1` | `u16` | little | spec | u16 `1` for an ordinary point or `0` for a relation point at marker +84 |
| 86 | 6 | `tail_zero` | `bytes[6]` | little | spec | six zero bytes at marker +86 |
| 92 | 4 | `terminator` | `bytes[4]` | little | spec | `fe ff ff ff` at marker +92 |

Unstated regions:

- `21..23` (2 B): Reserved bytes before the profile locus.
- `29..31` (2 B): Zero state prefix.
- `39..48` (9 B): Reserved bytes before the state value.

## `current_indexed_spatial_xyz_terminal_reference_prefix_short`

Spec §2 · layout: byte offsets · size: 330 B

The terminal prefix starts after the relation terminator. Its ten-byte alignment suffix places the table header at marker +232; the variable reference-table body follows the fixed control sequence.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 82 | 2 | `tail_word_0` | `u16` | little | spec | u16 `1` at marker +82 |
| 84 | 2 | `tail_word_1` | `u16` | little | spec | u16 `0` at marker +84 |
| 92 | 4 | `terminator` | `bytes[4]` | little | spec | `fe ff ff ff` at marker +92 |
| 96 | 124 | `zero_after_terminator` | `bytes[124]` | little | spec | zero bytes from marker +96 through +219 |
| 220 | 2 | `terminal_tag` | `bytes[2]` | little | spec | `08 80` at marker +220 |
| 222 | 10 | `zero_alignment_suffix` | `bytes[10]` | little | spec | short alignment form has ten zero alignment bytes |
| 232 | 4 | `table_header` | `bytes[4]` | little | spec | `01 00 01 00` |
| 236 | 4 | `first_count` | `u32` | little | spec | u32 values `1`, `2` |
| 240 | 4 | `second_count` | `u32` | little | spec | u32 values `1`, `2` |
| 244 | 48 | `one_run` | `bytes[48]` | little | spec | twelve u32 values `1` |
| 292 | 4 | `zero_after_one_run` | `u32` | little | spec | u32 `0`, u32 `1` |
| 296 | 4 | `one_after_zero` | `u32` | little | spec | u32 `1`, u32 `0` |
| 300 | 6 | `zero_before_control` | `bytes[6]` | little | spec | u32 `0`, two zero bytes |
| 306 | 24 | `control_sequence` | `bytes[24]` | little | spec | fixed terminal control sequence |

Unstated regions:

- `0..82` (82 B): The shared indexed XYZ point prefix ends after the xyz coordinates.
- `86..92` (6 B): Six zero bytes follow the terminal tail words.

## `current_indexed_spatial_xyz_terminal_reference_prefix_long`

Spec §2 · layout: byte offsets · size: 334 B

The terminal prefix starts after the relation terminator. Its fourteen-byte alignment suffix places the table header at marker +236; the variable reference-table body follows the fixed control sequence.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 82 | 2 | `tail_word_0` | `u16` | little | spec | u16 `1` at marker +82 |
| 84 | 2 | `tail_word_1` | `u16` | little | spec | u16 `0` at marker +84 |
| 92 | 4 | `terminator` | `bytes[4]` | little | spec | `fe ff ff ff` at marker +92 |
| 96 | 124 | `zero_after_terminator` | `bytes[124]` | little | spec | zero bytes from marker +96 through +219 |
| 220 | 2 | `terminal_tag` | `bytes[2]` | little | spec | `08 80` at marker +220 |
| 222 | 14 | `zero_alignment_suffix` | `bytes[14]` | little | spec | long form has fourteen zero alignment bytes |
| 236 | 4 | `table_header` | `bytes[4]` | little | spec | `01 00 01 00` |
| 240 | 4 | `first_count` | `u32` | little | spec | u32 values `1`, `2` |
| 244 | 4 | `second_count` | `u32` | little | spec | u32 values `1`, `2` |
| 248 | 48 | `one_run` | `bytes[48]` | little | spec | twelve u32 values `1` |
| 296 | 4 | `zero_after_one_run` | `u32` | little | spec | u32 `0`, u32 `1` |
| 300 | 4 | `one_after_zero` | `u32` | little | spec | u32 `1`, u32 `0` |
| 304 | 6 | `zero_before_control` | `bytes[6]` | little | spec | u32 `0`, two zero bytes |
| 310 | 24 | `control_sequence` | `bytes[24]` | little | spec | fixed terminal control sequence |

Unstated regions:

- `0..82` (82 B): The shared indexed XYZ point prefix ends after the xyz coordinates.
- `86..92` (6 B): Six zero bytes follow the terminal tail words.

## `compact_current_spatial_marker_point`

Spec §2 · layout: byte offsets · size: 82 B

The compact point prefix ends after the third coordinate. The compact form is complete only at a next sketch marker at +82, at a next marker after a four-byte separator at +86, or at the feature-input lane end.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | A current-prefix compact profile-locus spatial point |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes |
| 13 | 4 | `sentinel` | `f32` | little | spec | little-endian f32 `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | native kind u32 `0` or `1` |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | profile locus `04 00 02 00` |
| 27 | 2 | `profile_role` | `u16` | little | spec | profile role u16 `1` |
| 31 | 8 | `selector` | `bytes[8]` | little | spec | selector `00 00 80 bf 00 00 04 00` at marker +31 |
| 48 | 8 | `state_value` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | coordinate tag `0e 00` at marker +56 |
| 58 | 24 | `coordinates` | `f64[3]` | little | spec | xyz coordinates at marker +58 |

Unstated regions:

- `21..23` (2 B): Reserved bytes before the profile locus.
- `29..31` (2 B): The state prefix is reserved in this compact point form.
- `39..48` (9 B): The state value begins at +48; bytes +39 through +47 are reserved.

## `wide_spatial_marker_coordinate_prefix`

Spec §2 · layout: byte offsets · size: 90 B

The fixed coordinate prefix is shared by point and relation-handle markers. The record trailer follows the third coordinate.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | An object-indexed marker-backed spatial point begins with `ff ff 07 00 01`, `ff ff 1f 00 01`, or `ff ff 1f 00 03` |
| 5 | 8 | `header` | `bytes[8]` | little | spec | eight `ff` bytes |
| 13 | 4 | `sentinel` | `f32` | little | spec | little-endian f32 `-1.0` |
| 17 | 4 | `native_kind` | `u32` | little | spec | the native kind is at marker +17 |
| 23 | 4 | `profile_locus` | `bytes[4]` | little | spec | role bytes `04 00 02 00` |
| 27 | 2 | `profile_role` | `u16` | little | spec | profile role u16 `1` |
| 48 | 8 | `state_value` | `f64` | little | spec | marker +48 stores f64 `1` |
| 64 | 2 | `coordinate_tag` | `bytes[2]` | little | spec | marker +64 contains `0e 00` |
| 66 | 24 | `coordinates` | `f64[3]` | little | spec | the coordinates begin at marker +66 |

Unstated regions:

- `21..23` (2 B): Reserved bytes before the profile locus.
- `29..48` (19 B): Marker state, selector, and reserved bytes precede the state value.
- `56..64` (8 B): Zero bytes before the coordinate tag.

## `mate_list_header`

Spec §11.3 · layout: byte offsets · size: 6 B

The head of a Contents/Config-N-MatesList section.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `class_map_base` | `u32` | little | spec | the u32 class-map count |
| 4 | 2 | `mate_count` | `u16` | little | spec | then the u16 number of mates |

## `mate_name_tail`

Spec §11.3 · layout: byte offsets · size: 163 B

Offsets are from the end of the mate name. A D1 parameter name has the same first 16 bytes.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `mark` | `u32` | little | spec | the u32 `0x40000000` is at +4 · value `1073741824` |
| 8 | 4 | `source_id` | `u32` | little | spec | the u32 mate identifier is at +8 |
| 12 | 4 | `zero` | `u32` | little | spec | a u32 zero is at +12 · value `0` |
| 32 | 1 | `suppressed` | `u8` | little | spec | the suppression byte is at +32 |

Unstated regions:

- `0..4` (4 B): The byte at +1 is open (AS-07).
- `16..32` (16 B): The specification states no field.
- `33..163` (130 B): The specification states no field.

## `mate_operand_head`

Spec §11.3 · layout: byte offsets · size: 13 B

Offsets are from the end of the name tail.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/stored.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `alignment` | `u16` | little | spec | the u16 alignment |
| 2 | 1 | `flag` | `u8` | little | spec | the u8 flag, `1` or `0` |
| 3 | 2 | `zero_pair` | `bytes[2]` | n/a | spec | two zero bytes · value `[0, 0]` |
| 5 | 4 | `count` | `u32` | little | spec | the u32 operand count |
| 9 | 4 | `zero` | `u32` | little | spec | a u32 zero. The first operand follows the head · value `0` |

## `mate_parameter_value`

Spec §11.3 · layout: byte offsets · size: 30 B

Offsets are from the end of the D1 parameter name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 22 | 8 | `value` | `f64` | little | spec | its f64 value is at +22 from the end of the name |

Unstated regions:

- `0..22` (22 B): The name tail head, as in mate_name_tail, and bytes with no stated field.

## `mate_side_mark`

Spec §11.3 · layout: byte offsets · size: 20 B

Offsets are from the marker.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates/sides.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `marker` | `bytes[2]` | n/a | spec | a 2-byte marker |
| 2 | 2 | `two` | `u16` | little | spec | the bytes `02 00` · value `2` |
| 4 | 16 | `zero` | `bytes[16]` | n/a | spec | 16 zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `mate_concentric_tail`

Spec §11.3 · layout: byte offsets · size: 16 B

Offsets are from 16 bytes before the end of a concentric mate record.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `empty_strings` | `bytes[8]` | n/a | spec | two empty framed strings · value `[255, 254, 255, 0, 255, 254, 255, 0]` |
| 8 | 4 | `lock_rotation` | `u32` | little | spec | the u32 rotation lock |
| 12 | 4 | `end_mark` | `u32` | little | spec | and u32 `0xffffffff` · value `4294967295` |

## `mate_distance_tail`

Spec §11.3 · layout: byte offsets · size: 16 B

Offsets are from 16 bytes before the end of a distance mate record.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `unflipped` | `u16` | little | spec | the u16 distance flip word |
| 2 | 14 | `close` | `bytes[14]` | n/a | spec | then the bytes `01 00 03 00 00 00 03 00 00 00 00 00 00 00` · value `[1, 0, 3, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0]` |

## `mate_angle_tail`

Spec §11.3 · layout: byte offsets · size: 38 B

Offsets are from 38 bytes before the end of an angle mate record.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead` | `u32` | little | spec | u32 `24` · value `24` |
| 4 | 4 | `unflipped` | `u32` | little | spec | the u32 angle flip word |
| 22 | 16 | `unit_pair` | `bytes[16]` | n/a | spec | then the f64 values `1` and `-1` · value `[0, 0, 0, 0, 0, 0, 240, 63, 0, 0, 0, 0, 0, 0, 240, 191]` |

Unstated regions:

- `8..22` (14 B): The specification states no field.

## `swift_gtol_display_head`

Spec §2.1 · layout: byte offsets · size: 10 B

Opening bytes of each SWIFT geometric-tolerance display after the first, which declares moDisplayGtol_c.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/swift/presentation.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `display_tag` | `u16` | little | spec | u16 LE geometric-tolerance display tag `0x8008` · value `32776` |
| 2 | 2 | `display_word` | `u16` | little | spec | u16 LE display word |
| 4 | 4 | `body_word` | `u32` | little | spec | u32 LE display body word `6` · value `6` |
| 8 | 2 | `compound_tag` | `u16` | little | spec | u16 LE compound geometric-tolerance tag `0x800a` · value `32778` |

## `swift_feature_reference`

Spec §2.1 · layout: byte offsets · size: 10 B

A tagged moSwiftFR_c object; the declared form writes the class declaration in place of the tag.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/swift/presentation.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_tag` | `u16` | little | spec | u16 LE `moSwiftFR_c` class tag |
| 2 | 4 | `object_id` | `u32` | little | spec | u32 LE referenced presentation object identifier |
| 6 | 4 | `stamp` | `u32` | little | spec | u32 LE reference timestamp |

## `identity_reference_header`

Spec §2.3 · layout: byte offsets · size: 38 B

Header of a face or edge identity reference; the hop entries follow at +38.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/swift/presentation/faces.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `form` | `u32` | little | spec | a 38-byte header: little-endian u32 `1` · value `1` |
| 4 | 4 | `zero_word` | `u32` | little | spec | u32 `0`, u32 count *c* · value `0` |
| 8 | 4 | `hop_count` | `u32` | little | spec | u32 count *c* |
| 12 | 4 | `selector` | `bytes[4]` | little | spec | a four-byte selector |
| 16 | 4 | `record_id` | `u32` | little | spec | a little-endian u32 record identifier |
| 20 | 16 | `marker` | `bytes[16]` | little | spec | the 16 bytes `7d c3 94 25 ad 49 b2 54 7d c3 94 25 ad 49 b2 54` · value `[125, 195, 148, 37, 173, 73, 178, 84, 125, 195, 148, 37, 173, 73, 178, 84]` |
| 36 | 2 | `zero_tail` | `u16` | little | spec | and u16 `0` · value `0` |

## `identity_hop_body`

Spec §2.3 · layout: byte offsets · size: 14 B

Head of an identity-representation object whose `moFR_c` object is tagged and refers to a document already written.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/hops.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `zero` | `u16` | little | spec | declaration: u16 `0` · value `0` |
| 2 | 2 | `record_tag` | `u16` | little | spec | the u16 class tag of `moFR_c` |
| 4 | 2 | `document` | `u16` | little | spec | the u16 reference to the `moExtObject_c` object |
| 6 | 4 | `producer` | `u32` | little | spec | the u32 object identifier of the producing feature |
| 10 | 4 | `timestamp` | `u32` | little | spec | and the u32 time stamp |

## `three_int_identity_own`

Spec §2.3 · layout: byte offsets · size: 12 B

Own bytes of a three-integer identity representation; they follow its `moFR_c` object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/idrep.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word_0` | `u32` | little | spec | three little-endian u32 |
| 4 | 4 | `word_4` | `u32` | little | spec | three little-endian u32 |
| 8 | 4 | `word_8` | `u32` | little | spec | three little-endian u32 |

## `view_bytes`

Spec §Configuration objects · layout: byte offsets · size: 115 B

A view's bytes after its name and frame, in a part of swVersion below 15000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/writer/native/config.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 24 | 8 | `unit` | `f64` | little | spec | hold f64 `1` at +24 |
| 58 | 8 | `scale` | `f64` | little | spec | the view's scale as an f64 at +58 |
| 69 | 4 | `minus_one` | `i32` | little | spec | i32 `-1` at +69 |
| 73 | 8 | `minus_one_real` | `f64` | little | spec | f64 `-1` at +73 |
| 85 | 4 | `index` | `u32` | little | spec | the view's index as a little-endian u32 at +85 |

Unstated regions:

- `0..24` (24 B): Zero bytes.
- `32..58` (26 B): Zero bytes.
- `66..69` (3 B): Zero bytes.
- `81..85` (4 B): Zero bytes.
- `89..115` (26 B): Zero bytes.

## `annotation_view_tail`

Spec §Configuration objects · layout: byte offsets · size: 50 B

The bytes a `moAnnotationView_c` writes after the view bytes.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/writer/native/config.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 1 | `area` | `u8` | little | spec | a byte at +10 |
| 28 | 4 | `one` | `u32` | little | spec | little-endian u32 `1` at +28 · value `1` |
| 34 | 4 | `minus_one` | `i32` | little | spec | i32 `-1` at +34 |
| 38 | 4 | `word` | `u32` | little | spec | a little-endian u32 at +38 |
| 42 | 4 | `minus_one_second` | `i32` | little | spec | i32 `-1` at +42 and +46 |
| 46 | 4 | `minus_one_third` | `i32` | little | spec | i32 `-1` at +42 and +46 |

Unstated regions:

- `0..10` (10 B): Zero bytes.
- `11..28` (17 B): Zero bytes.
- `32..34` (2 B): Zero bytes.

## `named_object_header`

Spec §2.3 · layout: byte offsets · size: 16 B

Offsets from the end of the name object's string. A Unicode CString follows at +16.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word_0` | `u32` | little | spec | \| +0 \| little-endian u32 \| |
| 4 | 2 | `family_word` | `u16` | little | spec | little-endian u16 family word, one Boolean-operation byte and one schema byte |
| 6 | 1 | `boolean_operation` | `u8` | little | spec | one Boolean-operation byte |
| 7 | 1 | `schema` | `u8` | little | spec | one schema byte (§2) |
| 8 | 4 | `object_id` | `u32` | little | spec | little-endian u32 object identifier; `ff ff ff ff` when the object has none |
| 12 | 4 | `word_12` | `u32` | little | spec | \| +12 \| little-endian u32 \| |

## `named_object_header_before_6000`

Spec §2.3 · layout: byte offsets · size: 12 B

Offsets from the end of the name object's string in a file whose `swVersion` is below 6000: the header without its u32 at +12. The fields of the object's class follow at +12.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word_0` | `u32` | little | spec | \| +0 \| little-endian u32 \| |
| 4 | 2 | `family_word` | `u16` | little | spec | little-endian u16 family word, one Boolean-operation byte and one schema byte |
| 6 | 1 | `boolean_operation` | `u8` | little | spec | one Boolean-operation byte |
| 7 | 1 | `schema` | `u8` | little | spec | one schema byte (§2) |
| 8 | 4 | `object_id` | `u32` | little | spec | little-endian u32 object identifier; `ff ff ff ff` when the object has none |

## `model_header_log_tail`

Spec §2.3 · layout: byte offsets · size: 8 B

Offsets from the end of the last moLogs_c record's name CString in Contents/Config-N-ModelHeader and Header2.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `time_stamp` | `u32` | little | spec | come a little-endian u32 time stamp |
| 4 | 4 | `next_object_id` | `u32` | little | spec | the part's next object identifier |

## `feature_object_block_head`

Spec §2.3 · layout: byte offsets · size: 55 B

Offsets from the end of the named-object header's string, with an empty input list (n = 0); n inputs insert n object pointers at +8. An extrusion feature class writes two more bytes before +20. A Unicode CString follows at +55.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/suppression.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `input_zero` | `u32` | little | spec | \| +0 \| little-endian u32 `0` \| |
| 4 | 2 | `type_word` | `u16` | little | spec | \| +4 \| little-endian u16 \| |
| 6 | 2 | `input_count` | `u16` | little | spec | \| +6 \| little-endian u16 count *n*, then *n* object pointers \| |
| 8 | 4 | `input_word` | `u32` | little | spec | \| +8 \| little-endian u32 (after the *n* inputs) \| |
| 12 | 2 | `suppressed` | `u16` | little | spec | \| +12 \| little-endian u16 suppression flag: `0` built, `1` suppressed \| |
| 14 | 2 | `zero_14` | `u16` | little | spec | \| +14 \| little-endian u16 `0` \| |
| 16 | 4 | `word_16` | `u32` | little | spec | \| +16 \| little-endian u32 \| |
| 20 | 4 | `word_20` | `u32` | little | spec | \| +20 \| little-endian u32 \| |
| 24 | 4 | `word_24` | `u32` | little | spec | \| +24 \| little-endian u32 \| |
| 28 | 1 | `byte_28` | `u8` | little | spec | \| +28 \| one byte \| |
| 29 | 4 | `version_a` | `u32` | little | spec | \| +29 \| little-endian u32 version number \| |
| 33 | 4 | `date_a` | `u32` | little | spec | zero when +29 is zero |
| 37 | 4 | `version_b` | `u32` | little | spec | \| +37 \| little-endian u32 version number \| |
| 41 | 8 | `value_41` | `f64` | little | spec | \| +41 \| little-endian f64 \| |
| 49 | 4 | `date_b` | `u32` | little | spec | \| +49 \| little-endian u32 date, year × 1000 + day of year \| |
| 53 | 2 | `zero_53` | `u16` | little | spec | \| +53 \| little-endian u16 `0` \| |

## `profile_block_after_instance_prefix`

Spec §2.3 · layout: byte offsets · size: 11 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 11 | `zeros` | `bytes[11]` | n/a | spec | eleven zero bytes after that input · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `feature_object_block_tail`

Spec §2.3 · layout: byte offsets · size: 64 B

Offsets from the end of the head's +55 CString. The tail has 60, 64 or 68 bytes; the last two u32 fields are optional.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/net_blend.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | \| +0 \| a byte `0` or `1`, then `ff ff 00 00` \| |
| 5 | 1 | `slot` | `u8` | little | spec | \| +5 \| one byte, `01` or `03` \| |
| 6 | 8 | `all_ones` | `bytes[8]` | little | spec | \| +6 \| eight `ff` bytes \| |
| 14 | 4 | `minus_one` | `f32` | little | spec | \| +14 \| little-endian f32 `-1` \| |
| 18 | 24 | `words_18` | `bytes[24]` | little | spec | \| +18 \| six little-endian u32 \| |
| 42 | 4 | `word_42` | `u32` | little | spec | \| +42 \| little-endian u32 \| |
| 46 | 4 | `filetime_high` | `u32` | little | spec | FILETIME, its high u32 first and then its low u32 |
| 50 | 4 | `filetime_low` | `u32` | little | spec | FILETIME, its high u32 first and then its low u32 |
| 54 | 2 | `two` | `u16` | little | spec | \| +54 \| little-endian u16 `2` \| |
| 56 | 4 | `word_56` | `u32` | little | spec | \| +56 \| little-endian u32 \| |
| 60 | 4 | `word_60` | `u32` | little | spec | \| +60 \| optional little-endian u32 \| |

## `feature_object_block_tail_short`

Spec §2.3 · layout: byte offsets · size: 60 B

Offsets from the block tail marker. The body head follows the word at +56.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/mod.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | \| +0 \| a byte `0` or `1`, then `ff ff 00 00` \| |
| 5 | 1 | `slot` | `u8` | little | spec | \| +5 \| one byte, `01` or `03` \| |
| 6 | 8 | `all_ones` | `bytes[8]` | little | spec | \| +6 \| eight `ff` bytes \| |
| 14 | 4 | `minus_one` | `f32` | little | spec | \| +14 \| little-endian f32 `-1` \| |
| 18 | 24 | `words_18` | `bytes[24]` | little | spec | \| +18 \| six little-endian u32 \| |
| 42 | 4 | `word_42` | `u32` | little | spec | \| +42 \| little-endian u32 \| |
| 46 | 4 | `filetime_high` | `u32` | little | spec | FILETIME, its high u32 first and then its low u32 |
| 50 | 4 | `filetime_low` | `u32` | little | spec | FILETIME, its high u32 first and then its low u32 |
| 54 | 2 | `two` | `u16` | little | spec | \| +54 \| little-endian u16 `2` \| |
| 56 | 4 | `word_56` | `u32` | little | spec | \| +56 \| little-endian u32 \| |

## `feature_object_block_tail_compact`

Spec §2.3 · layout: byte offsets · size: 38 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/mod.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `marker` | `bytes[5]` | little | spec | \| +0 \| a byte `0` or `1`, then `ff ff 00 00` \| |

Unstated regions:

- `5..38` (33 B): Uninterpreted compact-tail fields before the body head.

## `feature_body_head_compact_end`

Spec §2.3 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `first_one` | `u16` | little | spec | little-endian u16 `1`, eighteen bytes · value `1` |
| 2 | 10 | `data` | `bytes[10]` | little | spec | A compact base-body head has ten bytes |
| 12 | 4 | `last_one` | `u32` | little | spec | and little-endian u32 `1` · value `1` |

## `atom_compact_null_header`

Spec §Configuration objects · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `name_tag` | `u16` | little | spec | has a null name pointer · value `0` |

Unstated regions:

- `2..16` (14 B): Uninterpreted compact atom header fields.

## `atom_data`

Spec §Configuration objects · layout: byte offsets · size: 64 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`
- `crates/cadmpeg-codec-sldprt/src/writer/native/config.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 64 | `data` | `bytes[64]` | little | spec | An atom's data region is 64 bytes |

## `ref_plane_body`

Spec §2.3 · layout: byte offsets · size: 140 B

Offsets from the end of the feature-object block. Ten zero bytes follow at +140, or six below swVersion 13000. A plane below swVersion 7000 writes 40 zero bytes at +68 and stands four bytes earlier from +108 (`ref_plane_body_short_lead_tail_six`, `ref_plane_body_short_lead_tail_four`).

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 34 | `zero_0` | `bytes[34]` | little | spec | \| +0 \| 34 zero bytes \| |
| 34 | 4 | `one_34` | `u32` | little | spec | \| +34 \| little-endian u32 `1` \| |
| 38 | 16 | `zero_38` | `bytes[16]` | little | spec | \| +38 \| sixteen zero bytes \| |
| 54 | 4 | `one_54` | `u32` | little | spec | \| +54 \| little-endian u32 `1` \| |
| 58 | 6 | `zero_58` | `bytes[6]` | little | spec | \| +58 \| six zero bytes \| |
| 64 | 4 | `word_64` | `u32` | little | spec | \| +64 \| little-endian u32 \| |
| 68 | 44 | `zero_68` | `bytes[44]` | little | spec | \| +68 \| 44 zero bytes \| |
| 112 | 8 | `value_112` | `f64` | little | spec | \| +112 \| little-endian f64 \| |
| 120 | 8 | `value_120` | `f64` | little | spec | \| +120 \| little-endian f64 \| |
| 128 | 8 | `value_128` | `f64` | little | spec | \| +128 \| little-endian f64 \| |
| 136 | 4 | `word_136` | `u32` | little | spec | \| +136 \| little-endian u32 \| |

## `ref_plane_body_short_lead_tail_six`

Spec §2.3 · layout: byte offsets · size: 142 B

Dialects: `sldprt:sw-version-pre-12000`

Offsets from the end of the feature-object block of a `moRefPlane_c` whose 40-byte zero run at +68 leaves the three f64 at +108 and whose tail holds six zero bytes. The plane's swVersion is from 5800 (with six zero bytes after the u32 at +136) up to 6999 (below the 44-byte run at +68). Its plane-data object follows at +142.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/ref_plane.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 34 | `zero_0` | `bytes[34]` | little | spec | \| +0 \| 34 zero bytes \| |
| 34 | 4 | `one_34` | `u32` | little | spec | \| +34 \| little-endian u32 `1` \| · value `1` |
| 38 | 16 | `zero_38` | `bytes[16]` | little | spec | \| +38 \| sixteen zero bytes \| |
| 54 | 4 | `one_54` | `u32` | little | spec | \| +54 \| little-endian u32 `1` \| · value `1` |
| 58 | 6 | `zero_58` | `bytes[6]` | little | spec | \| +58 \| six zero bytes \| |
| 64 | 4 | `word_64` | `u32` | little | spec | \| +64 \| little-endian u32 \| |
| 68 | 40 | `zero_68` | `bytes[40]` | little | spec | the plane writes 40 zero bytes at +68 |
| 108 | 8 | `value_108` | `f64` | little | derived | The first of the three f64, four bytes earlier than at +112. |
| 116 | 8 | `value_116` | `f64` | little | derived | The second of the three f64, four bytes earlier than at +120. |
| 124 | 8 | `value_124` | `f64` | little | derived | The third of the three f64, four bytes earlier than at +128. |
| 132 | 4 | `word_132` | `u32` | little | derived | The u32 that stands at +136 in the later layout. |
| 136 | 6 | `zero_136` | `bytes[6]` | little | spec | From `swVersion` 5800 the plane writes six zero bytes after the u32 |

## `ref_plane_body_short_lead_tail_four`

Spec §2.3 · layout: byte offsets · size: 140 B

Dialects: `sldprt:sw-version-pre-12000`

Offsets from the end of the feature-object block of a `moRefPlane_c` whose 40-byte zero run at +68 leaves the three f64 at +108 and whose tail holds four zero bytes, in a file whose swVersion is below 5800 (and therefore below 7000). Its plane-data object follows at +140.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/ref_plane.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 34 | `zero_0` | `bytes[34]` | little | spec | \| +0 \| 34 zero bytes \| |
| 34 | 4 | `one_34` | `u32` | little | spec | \| +34 \| little-endian u32 `1` \| · value `1` |
| 38 | 16 | `zero_38` | `bytes[16]` | little | spec | \| +38 \| sixteen zero bytes \| |
| 54 | 4 | `one_54` | `u32` | little | spec | \| +54 \| little-endian u32 `1` \| · value `1` |
| 58 | 6 | `zero_58` | `bytes[6]` | little | spec | \| +58 \| six zero bytes \| |
| 64 | 4 | `word_64` | `u32` | little | spec | \| +64 \| little-endian u32 \| |
| 68 | 40 | `zero_68` | `bytes[40]` | little | spec | the plane writes 40 zero bytes at +68 |
| 108 | 8 | `value_108` | `f64` | little | derived | The first of the three f64, four bytes earlier than at +112. |
| 116 | 8 | `value_116` | `f64` | little | derived | The second of the three f64, four bytes earlier than at +120. |
| 124 | 8 | `value_124` | `f64` | little | derived | The third of the three f64, four bytes earlier than at +128. |
| 132 | 4 | `word_132` | `u32` | little | derived | The u32 that stands at +136 in the later layout. |
| 136 | 4 | `zero_136` | `bytes[4]` | little | spec | and below 5800 it writes four |

## `ambient_light_head`

Spec §2.3 · layout: byte offsets · size: 44 B

Offsets from the end of the feature-object block. The light's name, a Unicode CString, follows at +44.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `value_0` | `f64` | little | spec | \| +0 \| little-endian f64 \| |
| 8 | 8 | `value_8` | `f64` | little | spec | \| +8 \| little-endian f64 \| |
| 16 | 8 | `value_16` | `f64` | little | spec | \| +16 \| little-endian f64 \| |
| 24 | 4 | `word_24` | `u32` | little | spec | \| +24 \| little-endian u32 \| |
| 28 | 4 | `word_28` | `u32` | little | spec | \| +28 \| little-endian u32 \| |
| 32 | 4 | `word_32` | `u32` | little | spec | \| +32 \| little-endian u32 \| |
| 36 | 4 | `word_36` | `u32` | little | spec | \| +36 \| little-endian u32 \| |
| 40 | 4 | `word_40` | `u32` | little | spec | \| +40 \| little-endian u32 \| |

## `ambient_light_tail`

Spec §2.3 · layout: byte offsets · size: 36 B

Offsets from the end of the ambient light's name string; the light's bytes end at +36.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_0` | `u32` | little | spec | \| +0 \| little-endian u32 `0` \| |
| 4 | 4 | `word_4` | `u32` | little | spec | \| +4 \| little-endian u32 \| |
| 8 | 4 | `zero_8` | `u32` | little | spec | \| +8 \| little-endian u32 `0` \| |
| 12 | 8 | `value_12` | `f64` | little | spec | \| +12 \| little-endian f64 \| |
| 20 | 4 | `word_20` | `u32` | little | spec | \| +20 \| little-endian u32 \| |
| 24 | 8 | `value_24` | `f64` | little | spec | \| +24 \| little-endian f64 \| |
| 32 | 4 | `word_32` | `u32` | little | spec | \| +32 \| little-endian u32 \| |

## `units_length_unit_compound_three_word`

Spec §Configuration objects · layout: byte offsets · size: 46 B

A `moLengthUserUnits_c` object after its class declaration, through its unit code, with the three-word base of a compound document. The table's `moNumberUserUnits_c` object is 44 bytes long.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/design_v11/units.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `display_decimals` | `u32` | little | spec | The number of decimal places at which the document displays lengths. |
| 8 | 8 | `value` | `f64` | little | spec | f64 value |
| 32 | 12 | `words` | `u32[3]` | little | spec | three or four u32 words |
| 44 | 2 | `unit_code` | `u16` | little | spec | The u16 a `moLengthUserUnits_c` adds after its base is the unit in which the document displays lengths |

Unstated regions:

- `4..8` (4 B): The u32 after the display decimal places.
- `16..32` (16 B): Two u32 and an f64. The first u32 is 4 or 10.

## `units_length_unit_compound_four_word`

Spec §Configuration objects · layout: byte offsets · size: 50 B

A `moLengthUserUnits_c` object after its class declaration, through its unit code, with the four-word base of a compound document. The table's `moNumberUserUnits_c` object is 48 bytes long.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/design_v11/units.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `display_decimals` | `u32` | little | spec | The number of decimal places at which the document displays lengths. |
| 8 | 8 | `value` | `f64` | little | spec | f64 value |
| 32 | 16 | `words` | `u32[4]` | little | spec | three or four u32 words |
| 48 | 2 | `unit_code` | `u16` | little | spec | The u16 a `moLengthUserUnits_c` adds after its base is the unit in which the document displays lengths |

Unstated regions:

- `4..8` (4 B): The u32 after the display decimal places.
- `16..32` (16 B): Two u32 and an f64. The first u32 is 4 or 10.

## `units_length_unit_block`

Spec §Configuration objects · layout: byte offsets · size: 64 B

A `moLengthUserUnits_c` object after its class declaration, through its unit code, in a block-container document. The table's `moNumberUserUnits_c` object is 62 bytes long.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/design_v11/units.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `display_decimals` | `u32` | little | spec | The number of decimal places at which the document displays lengths. |
| 8 | 8 | `value` | `f64` | little | spec | f64 value |
| 32 | 16 | `words` | `u32[4]` | little | spec | three or four u32 words |
| 62 | 2 | `unit_code` | `u16` | little | spec | The u16 a `moLengthUserUnits_c` adds after its base is the unit in which the document displays lengths |

Unstated regions:

- `4..8` (4 B): The u32 after the display decimal places.
- `16..32` (16 B): Two u32 and an f64. The first u32 is 4 or 10.
- `48..62` (14 B): The f64, u32 and u16 that follow the four words in a block-container document.

## `sketch_record_head`

Spec §Sketch objects · layout: byte offsets · size: 64 B

Head of every `sgSketch` record with a null object pointer at +35. In files before swVersion 11000 the eight zero bytes at +56 are absent.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `tag` | `bytes[2]` | little | spec | an attribute record: `ff ff` · value `[255, 255]` |
| 2 | 2 | `schema` | `u16` | little | spec | a little-endian u16 record schema version (`1f 00` or `07 00`) |
| 4 | 1 | `slot` | `u8` | little | spec | a slot byte |
| 5 | 4 | `attribute_word` | `i32` | little | spec | little-endian i32 `-1` · value `-1` |
| 9 | 4 | `attribute_pair` | `u16[2]` | little | spec | two little-endian u16 (usually `ff ff`) |
| 13 | 4 | `attribute_minus_one` | `f32` | little | spec | and little-endian f32 `-1` |
| 17 | 4 | `kind` | `u32` | little | spec | \| +17 \| little-endian u32 kind \| |
| 21 | 2 | `zero_word` | `u16` | little | spec | \| +21 \| little-endian u16 `0` \| · value `0` |
| 23 | 4 | `locus` | `bytes[4]` | little | spec | two little-endian u16, the locus (`04 00 02 00` profile, `05 00 01 00` geometry) |
| 27 | 2 | `role` | `u16` | little | spec | \| +27 \| little-endian u16 role \| |
| 29 | 2 | `state` | `u16` | little | spec | \| +29 \| little-endian u16 state \| |
| 31 | 4 | `minus_one` | `f32` | little | spec | \| +31 \| little-endian f32 `-1` \| |
| 35 | 2 | `object_pointer` | `u16` | little | derived | The null pointer fills the two bytes before the selector at +37; a nonzero word here opens an `sgExtEnt_c` object. |
| 37 | 2 | `selector` | `u16` | little | spec | \| +37 \| little-endian u16 selector \| |
| 39 | 9 | `opaque` | `bytes[9]` | little | spec | \| +39 \| nine bytes \| |
| 48 | 8 | `unit` | `f64` | little | spec | \| +48 \| little-endian f64 `1` \| |
| 56 | 8 | `zero_pad` | `bytes[8]` | little | spec | \| +56 \| eight zero bytes \| |

## `sketch_record_head_48`

Spec §Sketch objects · layout: byte offsets · size: 48 B

Head of a record of schema `07 00` without the f32 `-1` at +13 and +31, with f64 `1` at +40 or an object written at +27. Point and curve fields follow at +48.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `tag` | `bytes[2]` | little | spec | `ff ff`, the u16 schema version `07 00`, a slot byte · value `[255, 255]` |
| 2 | 2 | `schema` | `u16` | little | spec | the u16 schema version `07 00` · value `7` |
| 4 | 1 | `slot` | `u8` | little | spec | a slot byte, little-endian i32 `-1` |
| 5 | 4 | `attribute_word` | `i32` | little | spec | little-endian i32 `-1` and two little-endian u16 · value `-1` |
| 9 | 4 | `attribute_pair` | `u16[2]` | little | spec | little-endian i32 `-1` and two little-endian u16 |
| 13 | 4 | `kind` | `u32` | little | spec | \| +13 \| little-endian u32 kind \| little-endian u32 kind \| |
| 17 | 2 | `zero_word` | `u16` | little | spec | \| +17 \| little-endian u16 `0` \| little-endian u16 `0` \| · value `0` |
| 19 | 4 | `locus` | `bytes[4]` | little | spec | \| +19 \| the locus (two little-endian u16) \| |
| 23 | 2 | `role` | `u16` | little | spec | \| +23 \| little-endian u16 role \| |
| 25 | 2 | `state` | `u16` | little | spec | \| +25 \| little-endian u16 state \| |
| 27 | 2 | `object_pointer` | `u16` | little | spec | The null pointer fills the two bytes before the selector; a nonzero word here opens an `sgExtEnt_c` object. |
| 29 | 2 | `selector` | `u16` | little | spec | little-endian u16 selector of the 48-byte head |
| 31 | 9 | `opaque` | `bytes[9]` | little | spec | nine bytes of the 48-byte head |
| 40 | 8 | `unit` | `f64` | little | spec | \| +40 \| little-endian f64 `1` \| · value `1.0` |

## `sketch_record_head_42`

Spec §Sketch objects · layout: byte offsets · size: 42 B

Head of a record of schema `07 00` without the f32 `-1` at +13 and +31 and without f64 `1`. Point and curve fields follow at +42.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `tag` | `bytes[2]` | little | spec | `ff ff`, the u16 schema version `07 00`, a slot byte · value `[255, 255]` |
| 2 | 2 | `schema` | `u16` | little | spec | the u16 schema version `07 00` · value `7` |
| 4 | 1 | `slot` | `u8` | little | spec | a slot byte, little-endian i32 `-1` |
| 5 | 4 | `attribute_word` | `i32` | little | spec | little-endian i32 `-1` and two little-endian u16 · value `-1` |
| 9 | 4 | `attribute_pair` | `u16[2]` | little | spec | little-endian i32 `-1` and two little-endian u16 |
| 13 | 4 | `kind` | `u32` | little | spec | \| +13 \| little-endian u32 kind \| little-endian u32 kind \| |
| 17 | 2 | `zero_word` | `u16` | little | spec | \| +17 \| little-endian u16 `0` \| little-endian u16 `0` \| · value `0` |
| 19 | 4 | `locus` | `bytes[4]` | little | spec | \| +19 \| the locus (two little-endian u16) \| |
| 23 | 2 | `role` | `u16` | little | spec | \| +23 \| little-endian u16 role \| |
| 25 | 2 | `state` | `u16` | little | spec | \| +25 \| little-endian u16 state \| |
| 27 | 2 | `zero` | `u16` | little | spec | \| +27 \| an object pointer, at the start of a two-byte field \| little-endian u16 `0` \| · value `0` |
| 29 | 2 | `object_pointer` | `u16` | little | spec | The null pointer fills the two bytes before the selector; a nonzero word here opens an `sgExtEnt_c` object. |
| 31 | 2 | `selector` | `u16` | little | spec | little-endian u16 selector of the 42-byte head |
| 33 | 9 | `opaque` | `bytes[9]` | little | spec | nine bytes of the 42-byte head |

## `sketch_line_record_42`

Spec §Sketch objects · layout: byte offsets · size: 68 B

A line after a 42-byte head: no curve type stands between its f64 `-1` and its closing u16, u32 and u32 record identifier.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 42 | `head` | `bytes[42]` | little | spec | opens with a 48-byte head or a 42-byte head |
| 42 | 2 | `start` | `u16` | little | spec | A point record or a curve record continues at +48 or +42 with the fields that follow the 64-byte head |
| 44 | 2 | `end` | `u16` | little | spec | A point record or a curve record continues at +48 or +42 with the fields that follow the 64-byte head |
| 46 | 4 | `word` | `u32` | little | spec | A point record or a curve record continues at +48 or +42 with the fields that follow the 64-byte head |
| 50 | 8 | `minus_one` | `f64` | little | spec | is a line that writes no curve type · value `-1.0` |
| 58 | 2 | `tail` | `u16` | little | spec | the u16, the u32 and the u32 record identifier that end a curve record follow its f64 `-1` |
| 60 | 4 | `trailer` | `u32` | little | spec | the u16, the u32 and the u32 record identifier that end a curve record follow its f64 `-1` |
| 64 | 4 | `record_id` | `u32` | little | spec | the u16, the u32 and the u32 record identifier that end a curve record follow its f64 `-1` |

## `sketch_line_record`

Spec §Sketch objects · layout: byte offsets · size: 92 B

A curve record with curve type `0` after a 64-byte head. The endpoint indices are zero-based positions in the point records of the same `sgSketch` object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 64 | `head` | `bytes[64]` | little | spec | Every record opens with a 64-byte head |
| 64 | 2 | `start` | `u16` | little | spec | the endpoint indices stand at +64 and +66 |
| 66 | 2 | `end` | `u16` | little | spec | the endpoint indices stand at +64 and +66 |
| 68 | 4 | `word` | `u32` | little | spec | two little-endian u16 endpoint indices at +64, a little-endian u32 |
| 72 | 8 | `minus_one` | `f64` | little | spec | little-endian f64 `-1` at +72 |
| 80 | 2 | `curve_type` | `u16` | little | spec | a little-endian u16 curve type at +80 · value `0` |
| 82 | 2 | `tail_word` | `u16` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |
| 84 | 4 | `trailer` | `u32` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |
| 88 | 4 | `record_id` | `u32` | little | spec | a little-endian u32 record identifier: 92 bytes for a line |

## `sketch_parabola_record`

Spec §Sketch objects · layout: byte offsets · size: 124 B

A curve record that names its focus and its vertex in place of a curve type.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 64 | `head` | `bytes[64]` | little | spec | Every record opens with a 64-byte head |
| 64 | 2 | `start` | `u16` | little | spec | the endpoint indices stand at +64 and +66 |
| 66 | 2 | `end` | `u16` | little | spec | the endpoint indices stand at +64 and +66 |
| 68 | 4 | `word` | `u32` | little | spec | two little-endian u16 endpoint indices at +64, a little-endian u32 |
| 72 | 8 | `minus_one` | `f64` | little | spec | little-endian f64 `-1` at +72 |
| 80 | 4 | `focus` | `u32` | little | spec | two little-endian u32 point indices, those of its focus and its vertex, two i32 `-2`, two f64 and u16 `1` |
| 84 | 4 | `vertex` | `u32` | little | spec | two little-endian u32 point indices, those of its focus and its vertex, two i32 `-2`, two f64 and u16 `1` |
| 88 | 8 | `minus_two` | `i32[2]` | little | spec | two little-endian u32 point indices, those of its focus and its vertex, two i32 `-2`, two f64 and u16 `1` |
| 96 | 16 | `values` | `f64[2]` | little | spec | two little-endian u32 point indices, those of its focus and its vertex, two i32 `-2`, two f64 and u16 `1` |
| 112 | 2 | `one` | `u16` | little | spec | two little-endian u32 point indices, those of its focus and its vertex, two i32 `-2`, two f64 and u16 `1` |
| 114 | 2 | `tail_word` | `u16` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |
| 116 | 4 | `trailer` | `u32` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |
| 120 | 4 | `record_id` | `u32` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |

## `sketch_arc_record`

Spec §Sketch objects · layout: byte offsets · size: 112 B

A curve record with sense `1` or `-1` after a 64-byte head. Equal endpoint indices make the full circle about the centre point record.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 64 | `head` | `bytes[64]` | little | spec | Every record opens with a 64-byte head |
| 64 | 2 | `start` | `u16` | little | spec | the endpoint indices stand at +64 and +66 |
| 66 | 2 | `end` | `u16` | little | spec | the endpoint indices stand at +64 and +66 |
| 68 | 4 | `word` | `u32` | little | spec | two little-endian u16 endpoint indices at +64, a little-endian u32 |
| 72 | 8 | `minus_one` | `f64` | little | spec | little-endian f64 `-1` at +72 |
| 80 | 4 | `sense` | `i32` | little | spec | the sense at +80 and the centre index at +84 |
| 84 | 2 | `center` | `u16` | little | spec | the sense at +80 and the centre index at +84 |
| 86 | 16 | `minus_two` | `i32[4]` | little | spec | An arc then writes the little-endian u16 index of its centre point record and four little-endian i32 (`-2`) |
| 102 | 2 | `tail_word` | `u16` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |
| 104 | 4 | `trailer` | `u32` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |
| 108 | 4 | `record_id` | `u32` | little | spec | All four end with a little-endian u16, a little-endian u32 and a little-endian u32 record identifier |

## `sketch_line_record_legacy`

Spec §Sketch objects · layout: byte offsets · size: 84 B

sketch_line_record without the eight zero bytes of the head: every field after the head stands 8 bytes earlier.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 56 | `head` | `bytes[56]` | little | derived | The 64-byte head less its eight zero bytes at +56. |
| 56 | 2 | `start` | `u16` | little | spec | In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76 |
| 58 | 2 | `end` | `u16` | little | spec | In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76 |
| 60 | 4 | `word` | `u32` | little | derived | sketch_line_record.word at +68 less the eight absent bytes. |
| 64 | 8 | `minus_one` | `f64` | little | derived | sketch_line_record.minus_one at +72 less the eight absent bytes. |
| 72 | 2 | `curve_type` | `u16` | little | spec | In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76 · value `0` |
| 74 | 2 | `tail_word` | `u16` | little | derived | sketch_line_record.tail_word at +82 less the eight absent bytes. |
| 76 | 4 | `trailer` | `u32` | little | derived | sketch_line_record.trailer at +84 less the eight absent bytes. |
| 80 | 4 | `record_id` | `u32` | little | derived | sketch_line_record.record_id at +88 less the eight absent bytes. |

## `sketch_arc_record_legacy`

Spec §Sketch objects · layout: byte offsets · size: 104 B

sketch_arc_record without the eight zero bytes of the head: every field after the head stands 8 bytes earlier.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sketch_lists.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 56 | `head` | `bytes[56]` | little | derived | The 64-byte head less its eight zero bytes at +56. |
| 56 | 2 | `start` | `u16` | little | spec | In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76 |
| 58 | 2 | `end` | `u16` | little | spec | In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76 |
| 60 | 4 | `word` | `u32` | little | derived | sketch_arc_record.word at +68 less the eight absent bytes. |
| 64 | 8 | `minus_one` | `f64` | little | derived | sketch_arc_record.minus_one at +72 less the eight absent bytes. |
| 72 | 4 | `sense` | `i32` | little | spec | In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76 |
| 76 | 2 | `center` | `u16` | little | spec | In files before `swVersion` 11000 they stand at +56 and +58, +72 and +76 |
| 78 | 16 | `minus_two` | `i32[4]` | little | derived | sketch_arc_record.minus_two at +86 less the eight absent bytes. |
| 94 | 2 | `tail_word` | `u16` | little | derived | sketch_arc_record.tail_word at +102 less the eight absent bytes. |
| 96 | 4 | `trailer` | `u32` | little | derived | sketch_arc_record.trailer at +104 less the eight absent bytes. |
| 100 | 4 | `record_id` | `u32` | little | derived | sketch_arc_record.record_id at +108 less the eight absent bytes. |

## `display_lists_extended_metadata`

Spec §8 · layout: byte offsets · size: 128 B

Offsets begin at the exact sixth-descriptor payload end M. The complete interval ends before the next table header.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/tessellation.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 92 | 4 | `a` | `u32` | little | spec | `A` at `M+0x5c` |
| 96 | 4 | `state` | `u32` | little | spec | A Boolean word `S` at `M+0x60` is 0 or 1 |
| 100 | 4 | `face_key` | `u32` | little | spec | a face key `K` as u32 LE at `M+0x64` |
| 104 | 4 | `b` | `u32` | little | spec | `B` at `M+0x68` |
| 108 | 4 | `c` | `u32` | little | spec | `C` at `M+0x6c` |
| 112 | 16 | `tuple` | `bytes[16]` | little | spec | four-f32 LE tuple at `M+0x70` |

Unstated regions:

- `0..92` (92 B): Variable metadata before the three stored Boolean cells.

## `parasolid_nurbs_curve_short`

Spec §2 · layout: byte offsets · size: 25 B

Offsets begin after the type and optional first-of-type schema marker. This layout uses short XMT/pointer fields; extended indices shift subsequent fields.

Parsed by:
- `crates/cadmpeg-parasolid/src/records/primary.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `xmt` | `u16` | big | spec | XMT at `+0` |
| 2 | 2 | `degree` | `u16` | big | spec | u16 degree at `+2` |
| 4 | 4 | `vertex_count` | `u32` | big | spec | u32 vertex count at `+4` |
| 8 | 2 | `vertex_dimension` | `u16` | big | spec | u16 vertex dimension at `+8` |
| 10 | 4 | `knot_count` | `u32` | big | spec | u32 distinct-knot count at `+10` |
| 14 | 1 | `knot_type` | `u8` | big | spec | knot-type byte at `+14` |
| 15 | 1 | `periodic` | `u8` | big | spec | at `+15`/`+16`/`+17` |
| 16 | 1 | `closed` | `u8` | big | spec | at `+15`/`+16`/`+17` |
| 17 | 1 | `rational` | `u8` | big | spec | at `+15`/`+16`/`+17` |
| 18 | 1 | `curve_form` | `u8` | big | spec | curve-form byte at `+18` |
| 19 | 2 | `vertices` | `u16` | big | spec | control-vertex pointer at `+19` |
| 21 | 2 | `multiplicities` | `u16` | big | spec | multiplicity pointer at `+21` |
| 23 | 2 | `knots` | `u16` | big | spec | knot pointer at `+23` |

## `parasolid_construction_prefix`

Spec §2 · layout: byte offsets · size: 8 B

Relative to the end of the schema token. Zero user-field width and a first BODY define this supported construction-stream prefix.

Parsed by:
- `crates/cadmpeg-parasolid/src/records/primary.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `maximum_node_type` | `u16` | big | spec | u16 BE maximum node type at `+0` |
| 2 | 4 | `user_field_width` | `u32` | big | spec | u32 BE zero user-field width at `+2` · value `0` |
| 6 | 2 | `first_node_type` | `u16` | big | spec | u16 BE BODY type `12` at `+6` · value `12` |

## `visual_states_lead`

Spec §8 · layout: byte offsets · size: 8 B

The archive map of the stream counts from 1, and its first object follows.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/display_states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | the `swVersion` of the last save as u32 LE at `+0` |
| 4 | 4 | `word` | `u32` | little | spec | an opaque u32 LE at `+4` |

## `visual_component_face_end`

Spec §8 · layout: byte offsets · size: 2 B

Stands before the table of entries of a moCompFace_c, and can be absent. The first entry shows where the table starts. Without an entry, the object of the next component or the u32 0 that ends the components follows the count 0.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/display_states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `zero` | `bytes[2]` | little | spec | two zero bytes at `+0` · value `[0, 0]` |

## `visual_component_body_end`

Spec §8 · layout: byte offsets · size: 12 B

Follows the counted identifiers of a moCompSolidBody_c or moCompSurfaceBody_c.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/display_states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `words` | `bytes[12]` | little | spec | three opaque u32 LE at `+0` |

## `visual_component_entries_lead`

Spec §8 · layout: byte offsets · size: 12 B

The first entry continues with its two archive pointers.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/display_states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | the u32 LE count of entries at `+0` |
| 4 | 4 | `state_key` | `u32` | little | spec | the u32 LE key of a display state at `+4` |
| 8 | 4 | `attributes` | `u32` | little | spec | u32 LE `2` at `+8` · value `2` |

## `visual_component_body_prefix`

Spec §8 · layout: byte offsets · size: 17 B

Relative to a moCompSolidBody_c body. The identity scalar resolves only through a current BODY native attribute owner.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/appearance/visual_states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | u16 LE class token at `+0` |
| 2 | 7 | `zero_padding` | `bytes[7]` | little | spec | seven zero bytes at `+2..+8` · value `[0, 0, 0, 0, 0, 0, 0]` |
| 9 | 4 | `identity` | `u32` | little | spec | at `+9` and `+13` |
| 13 | 4 | `identity_copy` | `u32` | little | spec | at `+9` and `+13` |

## `visual_component_named_bodies`

Spec §8 · layout: byte offsets · size: 17 B

Relative to the body of the component object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/appearance/component_colours.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | the u16 LE class token at `+0` |
| 2 | 3 | `zero_padding` | `bytes[3]` | little | spec | three zero bytes at `+2` · value `[0, 0, 0]` |
| 5 | 4 | `kind` | `u32` | little | spec | a u32 LE kind at `+5` |
| 9 | 4 | `body` | `u32` | little | spec | the body u32 LE at `+9` |
| 13 | 4 | `earlier_body` | `u32` | little | spec | an earlier body u32 LE at `+13` |

## `named_padding_header`

Spec §1.4 · layout: byte offsets · size: 40 B

Marker-relative central-like padding prefix. The name follows at +40; the complete physical cell includes its opaque prefix and residual.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 6 | `marker` | `bytes[6]` | little | spec | \| +0 \| bytes[6] \| marker \| |
| 6 | 4 | `time_date` | `u32` | little | spec | \| +6 \| u32 \| time_date \| |
| 10 | 4 | `two_l` | `u32` | little | spec | \| +10 \| u32 \| two_l \| |
| 14 | 4 | `half_l` | `u32` | little | spec | \| +14 \| u32 \| half_l \| |
| 18 | 4 | `l` | `u32` | little | spec | \| +18 \| u32 \| l \| |
| 22 | 2 | `name_len` | `u16` | little | spec | \| +22 \| u16 \| name_len \| |
| 24 | 2 | `extra_len` | `u16` | little | spec | \| +24 \| u16 \| extra_len \| |
| 26 | 14 | `descriptor` | `bytes[14]` | little | spec | \| +26 \| bytes[14] \| descriptor \| |

## `footer_padding_body`

Spec §1.4 · layout: byte offsets · size: 18 B

Body-relative ordinary footer fields. Complete cell stride and body displacement come from the five_l scaling and exact footer tiling.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `disk_fields` | `u32` | little | spec | \| +0 \| u32 \| disk_fields \| |
| 4 | 2 | `entries_disk` | `u16` | little | spec | \| +4 \| u16 \| entries_disk \| |
| 6 | 2 | `entries_total` | `u16` | little | spec | \| +6 \| u16 \| entries_total \| |
| 8 | 4 | `named_stride` | `u32` | little | spec | \| +8 \| u32 \| named_stride \| |
| 12 | 4 | `five_l` | `u32` | little | spec | \| +12 \| u32 \| five_l \| |
| 16 | 2 | `comment_len` | `u16` | little | spec | \| +16 \| u16 \| comment_len \| |

## `zip_eocd_header`

Spec §1.4 · layout: byte offsets · size: 22 B

Native ZIP EOCD header, including substituted signature. Its count and both directory locators distinguish the real root from ordinary footer bodies.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `signature` | `bytes[4]` | little | spec | \| +0 \| bytes[4] \| signature \| |
| 4 | 2 | `disk_number` | `u16` | little | spec | \| +4 \| u16 \| disk_number \| |
| 6 | 2 | `central_disk` | `u16` | little | spec | \| +6 \| u16 \| central_disk \| |
| 8 | 2 | `entries_disk` | `u16` | little | spec | \| +8 \| u16 \| entries_disk \| |
| 10 | 2 | `entries_total` | `u16` | little | spec | \| +10 \| u16 \| entries_total \| |
| 12 | 4 | `central_size` | `u32` | little | spec | \| +12 \| u32 \| central_size \| |
| 16 | 4 | `central_offset` | `u32` | little | spec | \| +16 \| u32 \| central_offset \| |
| 20 | 2 | `comment_len` | `u16` | little | spec | \| +20 \| u16 \| comment_len \| |

## `mfc_new_class_header`

Spec §8 · layout: byte offsets · size: 6 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/declaration.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `tag` | `u16` | little | spec | `u16 LE 0xffff` |
| 2 | 2 | `schema` | `u16` | little | spec | a `u16 LE` schema |
| 4 | 2 | `name_length` | `u16` | little | spec | a `u16 LE` ASCII class-name byte count |

## `part_root_short`

Spec §8 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/metadata/part.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_word` | `u32` | little | spec | Its short direct scalar prefix is one u32 LE word |

## `part_root_long`

Spec §8 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/metadata/part.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_word` | `u32` | little | spec | Its long direct scalar prefix is three u32 LE words |
| 4 | 4 | `reserved` | `u32` | little | spec | with the middle word zero |
| 8 | 4 | `trailing_word` | `u32` | little | spec | The short prefix has no third word. |

## `component_edge_type_signature`

Spec §2 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections/edge_owners.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `opaque_prefix` | `bytes[4]` | little | spec | type-signature bytes 4 through 7 contain the native feature object ID |
| 4 | 4 | `native_feature_object_id` | `u32` | little | spec | type-signature bytes 4 through 7 contain the native feature object ID |
| 8 | 4 | `opaque_suffix` | `bytes[4]` | little | spec | type-signature bytes 4 through 7 contain the native feature object ID |

## `parasolid_terminal`

Spec §3.1.1 · layout: byte offsets · size: 4 B

Valid only at the effective-schema node cursor boundary.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/parasolid/weldment.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `node_type` | `u16` | big | spec | node type u16 BE at +0 is 1 · value `1` |
| 2 | 2 | `null_index_wire` | `u16` | big | spec | null-index wire u16 BE at +2 is 1 · value `1` |

## `weldment_xt_entry_prefix`

Spec §3.1.1 · layout: byte offsets · size: 8 B

Direct ThirdPty/WELDMENT_STORAGE carrier prefix; XT begins at +8.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/parasolid/weldment.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `leading_word` | `u32` | little | spec | leading_word u32 LE at +0 is 1 · value `1` |
| 4 | 4 | `stream_len` | `u32` | little | spec | stream_len u32 LE at +4 is the positive XT byte length |

## `equation_manager_settings_prefix`

Spec §2 · layout: byte offsets · size: 29 B

Starts at the parsed post-relation settings boundary H, not at a fixed displacement from moRelMgr_c. The remainder of the settings object follows this prefix.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `first_settings_scalar` | `f64` | little | spec | \| +0 \| f64 \| first_settings_scalar \| |
| 8 | 9 | `settings_between_scalars` | `bytes[9]` | little | spec | \| +8 \| bytes[9] \| settings_between_scalars \| |
| 17 | 8 | `second_settings_scalar` | `f64` | little | spec | \| +17 \| f64 \| second_settings_scalar \| |
| 25 | 3 | `settings_before_mode` | `bytes[3]` | little | spec | \| +25 \| bytes[3] \| settings_before_mode \| |
| 28 | 1 | `equation_angular_mode` | `u8` | little | spec | \| +28 \| u8 \| equation_angular_mode \| |

## `equation_token_words`

Spec §2 · layout: byte offsets · size: 16 B

Follows the counted string of each token of a relation side stored as tokens; the repeated assigned name has no words.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/design_v11/equations/stored.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `token_lead_word` | `u32` | little | spec | \| +0 \| u32 \| token_lead_word \| |
| 4 | 4 | `token_first_character` | `u32` | little | spec | \| +4 \| u32 \| token_first_character \| |
| 8 | 4 | `token_end_character` | `u32` | little | spec | \| +8 \| u32 \| token_end_character \| |
| 12 | 4 | `token_kind` | `u32` | little | spec | \| +12 \| u32 \| token_kind \| |

## `equation_expression_separator`

Spec §2 · layout: byte offsets · size: 10 B

The expression side's class tag and token count follow.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/design_v11/equations/stored.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `separator_lead` | `bytes[8]` | little | spec | \| +0 \| bytes[8] \| separator_lead, `00 00 00 00 01 00 00 00` \| · value `[0, 0, 0, 0, 1, 0, 0, 0]` |
| 8 | 2 | `separator_word` | `u16` | little | spec | \| +8 \| u16 \| separator_word \| |

## `equation_dimension_reference_token`

Spec §2 · layout: byte offsets · size: 16 B

The first reference of a stream declares the two classes in place of their repeat tokens; its four zero bytes and value follow the same way. The reference's handle objects and name token follow the value.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/design_v11/equations/stored.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `dimension_class_token` | `u16` | little | spec | \| +0 \| u16 \| dimension_class_token \| |
| 2 | 4 | `dimension_pad` | `bytes[4]` | little | spec | \| +2 \| bytes[4] \| dimension_pad, zero \| · value `[0, 0, 0, 0]` |
| 6 | 2 | `wrapper_class_token` | `u16` | little | spec | \| +6 \| u16 \| wrapper_class_token, `dimension_class_token` + 2 \| |
| 8 | 8 | `stored_value` | `f64` | little | spec | \| +8 \| f64 \| stored_value \| |

## `draft_declared_neutral_frame`

Spec §2 · layout: byte offsets · size: 120 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `handles` | `bytes[8]` | little | spec | handle pair `c7 cf ff ff c7 cf ff ff` at +0 |
| 8 | 4 | `zero_at_8` | `u32` | little | spec | u32 zero at +8 |
| 12 | 4 | `address` | `u32` | little | spec | nonzero u32 address at +12 |
| 16 | 8 | `prefix_zero` | `bytes[8]` | little | spec | eight zero bytes at +16 |
| 24 | 32 | `bounds` | `f64[4]` | little | spec | four f64 bounds `[-1,+1,+1,-1]` at +24 |
| 56 | 24 | `origin` | `f64[3]` | little | spec | finite plane origin in metres at +56 |
| 80 | 24 | `pull_direction` | `f64[3]` | little | spec | signed unit plane normal at +80 |
| 104 | 16 | `zero_tail` | `bytes[16]` | little | spec | sixteen zero bytes at +104 |

## `draft_pull_normal_at_16`

Spec §2 · layout: byte offsets · size: 96 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/drafts.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `handles` | `bytes[8]` | little | spec | handle pair `c7 cf ff ff c7 cf ff ff` |
| 8 | 4 | `zero_at_8` | `u32` | little | spec | the u32 at +8 is zero · value `0` |
| 12 | 4 | `version_word` | `u32` | little | spec | a version word or a zero word |
| 16 | 32 | `bounds` | `f64[4]` | little | spec | four f64 bounds `[-1,+1,+1,-1]` at +16 |
| 72 | 24 | `pull_direction` | `f64[3]` | little | spec | signed unit normal at +72 |

Unstated regions:

- `48..72` (24 B): Bytes between the bounds and the normal. The pull does not use them.

## `draft_pull_normal_at_28`

Spec §2 · layout: byte offsets · size: 108 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/drafts.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `handles` | `bytes[8]` | little | spec | handle pair `c7 cf ff ff c7 cf ff ff` |
| 8 | 4 | `zero_at_8` | `u32` | little | spec | the u32 at +8 is zero · value `0` |
| 12 | 4 | `version_word` | `u32` | little | spec | a version word or a zero word |
| 16 | 4 | `extra_zero` | `u32` | little | spec | the extra u32 at +16 is zero · value `0` |
| 20 | 8 | `pad` | `bytes[8]` | little | spec | the eight bytes at +20 are zero · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 28 | 32 | `bounds` | `f64[4]` | little | spec | four f64 bounds `[-1,+1,+1,-1]` at +28 |
| 84 | 24 | `pull_direction` | `f64[3]` | little | spec | signed unit normal at +84 |

Unstated regions:

- `60..84` (24 B): Bytes between the bounds and the normal. The pull does not use them.

## `relation_row_header`

Spec §2 · layout: byte offsets · size: 14 B

The operand handle cells follow at +14.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `code` | `u32` | little | spec | \| +0 \| u32 relation code. |
| 4 | 2 | `constant_two` | `u16` | little | spec | \| +4 \| `02 00` \| · value `2` |
| 6 | 2 | `flag` | `u16` | little | spec | \| +6 \| u16 row flag, `0` or `1` \| |
| 8 | 6 | `constant_tail` | `bytes[6]` | little | spec | \| +8 \| `00 00 fe ff 00 00` \| · value `[0, 0, 254, 255, 0, 0]` |

## `relation_handle_cell_narrow`

Spec §2 · layout: byte offsets · size: 12 B

The class reference is a u16 tag.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_tag` | `u16` | little | spec | The class reference is a u16 `0x8000 \| index` |
| 2 | 2 | `slot` | `u16` | little | spec | the u16 slot of the curve in the array of its kind |
| 4 | 4 | `sentinel` | `bytes[4]` | little | spec | `ff ff ff ff` · value `[255, 255, 255, 255]` |
| 8 | 4 | `zero_tail` | `bytes[4]` | little | spec | four zero bytes · value `[0, 0, 0, 0]` |

## `relation_handle_cell_wide`

Spec §2 · layout: byte offsets · size: 16 B

The wide class reference gives the cell four more bytes than the narrow form.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_lead` | `u16` | little | spec | a u16 `ff 7f` · value `32767` |
| 2 | 4 | `class_index` | `u32` | little | spec | and a u32 index |
| 6 | 2 | `slot` | `u16` | little | spec | the u16 slot of the curve in the array of its kind |
| 8 | 4 | `sentinel` | `bytes[4]` | little | spec | `ff ff ff ff` · value `[255, 255, 255, 255]` |
| 12 | 4 | `zero_tail` | `bytes[4]` | little | spec | four zero bytes · value `[0, 0, 0, 0]` |

## `relation_handle_cell_declared`

Spec §2 · layout: ordered slots (no stated byte offsets) · size: 16 B

The class name is variable length; the u16 slot follows it. The size excludes the name.

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `class_lead` | `u16` | little | spec | `ff ff`, a u16 schema, a u16 length and that many ASCII class-name bytes · value `65535` |
| 1 | `schema` | `u16` | little | spec | a u16 schema |
| 2 | `name_length` | `u16` | little | spec | a u16 length and that many ASCII class-name bytes |
| 3 | `class_name` | `text` | little | spec | that many ASCII class-name bytes |
| 4 | `slot` | `u16` | little | spec | the u16 slot of the curve in the array of its kind |
| 5 | `sentinel` | `bytes[4]` | little | spec | `ff ff ff ff` · value `[255, 255, 255, 255]` |
| 6 | `zero_tail` | `bytes[4]` | little | spec | four zero bytes · value `[0, 0, 0, 0]` |

## `relation_point_record_near`

Spec §2 · layout: byte offsets · size: 78 B

The handle cells follow at +78.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 56 | 2 | `coordinate_tag` | `u16` | little | spec | coordinate tag `1e 00` at marker +56 or marker +64 · value `30` |
| 58 | 8 | `u` | `f64` | little | spec | stores its planar coordinates as two f64 values after the tag |
| 66 | 8 | `v` | `f64` | little | spec | stores its planar coordinates as two f64 values after the tag |
| 74 | 4 | `zero_tail` | `bytes[4]` | little | spec | then four bytes, then the handle cells · value `[0, 0, 0, 0]` |

Unstated regions:

- `0..56` (56 B): The sketch-marker head precedes the coordinate tag.

## `relation_point_record_far`

Spec §2 · layout: byte offsets · size: 86 B

The handle cells follow at +86.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 64 | 2 | `coordinate_tag` | `u16` | little | spec | coordinate tag `1e 00` at marker +56 or marker +64 · value `30` |
| 66 | 8 | `u` | `f64` | little | spec | stores its planar coordinates as two f64 values after the tag |
| 74 | 8 | `v` | `f64` | little | spec | stores its planar coordinates as two f64 values after the tag |
| 82 | 4 | `zero_tail` | `bytes[4]` | little | spec | then four bytes, then the handle cells · value `[0, 0, 0, 0]` |

Unstated regions:

- `0..64` (64 B): The sketch-marker head precedes the coordinate tag.

## `configuration_manager_scalar_prefix`

Spec §8 · layout: byte offsets · size: 125 B

Read prefix only; it does not delimit the configuration graph.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/metadata/configuration_manager.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 66 | 4 | `minor_version` | `u32` | little | spec | The minor version is u32 LE at `+66` |
| 107 | 1 | `state_count` | `u8` | little | spec | the state count is u8 at `+107` |
| 117 | 8 | `filetime` | `u64` | little | spec | the FILETIME is u64 LE at `+117` |

Unstated regions:

- `0..66` (66 B): Opaque prefix before minor version.
- `70..107` (37 B): Opaque prefix between minor version and state count.
- `108..117` (9 B): Opaque prefix before FILETIME.

## `compact_principal_plane_component`

Spec §2 · layout: byte offsets · size: 138 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | The plane's feature number; a time stamp in the padded form (compact_principal_plane_component_padded). |
| 4 | 4 | `time_stamp` | `u32` | little | spec | A time stamp; zero in the padded form. |
| 8 | 2 | `reserved` | `bytes[2]` | little | spec | A principal-plane component record has the 138-byte extent |
| 10 | 4 | `selector` | `u32` | little | spec | Its selector is the principal-plane selector |
| 14 | 1 | `matrix_present` | `u8` | little | spec | Its f64 matrix is row-major |
| 15 | 72 | `basis` | `f64[9]` | little | spec | Row-major; the columns are the frame's u-axis, v-axis and normal. |
| 87 | 24 | `translation` | `f64[3]` | little | spec | Its translation `t`, in metres, has a zero normal component |
| 111 | 8 | `scale` | `f64` | little | spec | its homogeneous scale is `1` |
| 119 | 3 | `trailer_reserved` | `bytes[3]` | little | spec | A principal-plane component record has the 138-byte extent |
| 122 | 4 | `trailer_kind` | `u32` | little | spec | A principal-plane component record has the 138-byte extent |
| 126 | 4 | `trailer_sentinel` | `u32` | little | spec | A principal-plane component record has the 138-byte extent |

Unstated regions:

- `130..138` (8 B): Opaque continuation.

## `compact_principal_plane_component_padded`

Spec §2 · layout: byte offsets · size: 142 B

The principal-plane component record with its feature number one word earlier. The 138-byte record of compact_principal_plane_component starts at +4: its source word is the time stamp and its time-stamp word is the padding.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `feature_number` | `u32` | little | spec | The plane's feature number, the word before the 138-byte record. |
| 4 | 4 | `time_stamp` | `u32` | little | spec | A time stamp, at +0 of the 138-byte record. |
| 8 | 4 | `padding` | `u32` | little | spec | Zero, at +4 of the 138-byte record. · value `0` |
| 12 | 2 | `reserved` | `bytes[2]` | little | spec | From the reserved field on, the two forms are the same |
| 14 | 4 | `selector` | `u32` | little | spec | Its selector is the principal-plane selector |
| 18 | 1 | `matrix_present` | `u8` | little | spec | Its f64 matrix is row-major |
| 19 | 72 | `basis` | `f64[9]` | little | spec | Its f64 matrix is row-major |
| 91 | 24 | `translation` | `f64[3]` | little | spec | Its translation `t`, in metres, has a zero normal component |
| 115 | 8 | `scale` | `f64` | little | spec | its homogeneous scale is `1` |
| 123 | 3 | `trailer_reserved` | `bytes[3]` | little | spec | From the reserved field on, the two forms are the same |
| 126 | 4 | `trailer_kind` | `u32` | little | spec | From the reserved field on, the two forms are the same |
| 130 | 4 | `trailer_sentinel` | `u32` | little | spec | From the reserved field on, the two forms are the same |

Unstated regions:

- `134..142` (8 B): Opaque continuation.

## `compact_component_plane_frame`

Spec §2 · layout: byte offsets · size: 138 B

A component frame record with one frame: the sketch frame.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | The u32 at +0 is the feature number of the datum plane that the profile lies on, or zero |
| 4 | 4 | `time_stamp` | `u32` | little | spec | the u32 at +4 is a time stamp |
| 8 | 2 | `reserved` | `bytes[2]` | little | spec | Zero, or the u16 handle of the plane object where the source is not zero. |
| 10 | 4 | `selector` | `u32` | little | spec | has the fields of `compact_component_plane_frame` · value `0` |
| 14 | 1 | `matrix_present` | `u8` | little | spec | has the fields of `compact_component_plane_frame` · value `1` |
| 15 | 72 | `basis` | `f64[9]` | little | spec | Row-major; the columns are the sketch's u-axis, v-axis and normal. |
| 87 | 24 | `translation` | `f64[3]` | little | spec | Metres; the sketch origin is -M*t. |
| 111 | 8 | `scale` | `f64` | little | spec | has the fields of `compact_component_plane_frame` · value `1.0` |
| 119 | 3 | `trailer_reserved` | `bytes[3]` | little | spec | Three zero bytes, the trailer-kind word `4` or `3`, and the trailer-sentinel word `0xffffffff` follow the homogeneous scale `1` · value `[0, 0, 0]` |
| 122 | 4 | `trailer_kind` | `u32` | little | spec | `4` or `3`. |
| 126 | 4 | `trailer_sentinel` | `u32` | little | spec | Three zero bytes, the trailer-kind word `4` or `3`, and the trailer-sentinel word `0xffffffff` follow the homogeneous scale `1` · value `4294967295` |

Unstated regions:

- `130..138` (8 B): Opaque continuation.

## `compact_component_plane_second_translation`

Spec §2 · layout: byte offsets · size: 164 B

A component frame record whose first frame is followed by a second frame with no rotation. The first frame is the sketch frame.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | The u32 at +0 is the feature number of the datum plane that the profile lies on, or zero |
| 4 | 4 | `time_stamp` | `u32` | little | spec | the u32 at +4 is a time stamp |
| 8 | 2 | `reserved` | `bytes[2]` | little | spec | has the fields of `compact_component_plane_frame` |
| 10 | 4 | `selector` | `u32` | little | spec | has the fields of `compact_component_plane_frame` · value `0` |
| 14 | 1 | `matrix_present` | `u8` | little | spec | its row-major matrix `M` has the sketch's u-axis, v-axis, and normal as columns · value `1` |
| 15 | 72 | `basis` | `f64[9]` | little | spec | Row-major; the columns are the sketch's u-axis, v-axis and normal. |
| 87 | 24 | `translation` | `f64[3]` | little | spec | Metres; the sketch origin is -M * t. |
| 111 | 8 | `scale` | `f64` | little | spec | follow the homogeneous scale `1` |
| 119 | 3 | `second_marker` | `bytes[3]` | little | spec | the frame is followed by `00 01 00` and a second frame before the trailer |
| 122 | 1 | `second_flag` | `u8` | little | spec | in `compact_component_plane_second_translation` the second frame is the flag byte `0`, a zero translation and f64 `1` · value `0` |
| 123 | 24 | `second_translation` | `f64[3]` | little | spec | Zero. |
| 147 | 8 | `second_scale` | `f64` | little | spec | in `compact_component_plane_second_translation` the second frame is the flag byte `0`, a zero translation and f64 `1` |
| 155 | 1 | `trailer_reserved` | `u8` | little | spec | One zero byte, the trailer-kind word `4` or `3` and the trailer-sentinel word follow the second frame |
| 156 | 4 | `trailer_kind` | `u32` | little | spec | One zero byte, the trailer-kind word `4` or `3` and the trailer-sentinel word follow the second frame |
| 160 | 4 | `trailer_sentinel` | `u32` | little | spec | One zero byte, the trailer-kind word `4` or `3` and the trailer-sentinel word follow the second frame |

## `compact_component_plane_second_rotation`

Spec §2 · layout: byte offsets · size: 236 B

A component frame record whose first frame is followed by a second frame with a rotation. The first frame is the sketch frame.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | The u32 at +0 is the feature number of the datum plane that the profile lies on, or zero |
| 4 | 4 | `time_stamp` | `u32` | little | spec | the u32 at +4 is a time stamp |
| 8 | 2 | `reserved` | `bytes[2]` | little | spec | has the fields of `compact_component_plane_frame` |
| 10 | 4 | `selector` | `u32` | little | spec | has the fields of `compact_component_plane_frame` · value `0` |
| 14 | 1 | `matrix_present` | `u8` | little | spec | its row-major matrix `M` has the sketch's u-axis, v-axis, and normal as columns · value `1` |
| 15 | 72 | `basis` | `f64[9]` | little | spec | Row-major; the columns are the sketch's u-axis, v-axis and normal. |
| 87 | 24 | `translation` | `f64[3]` | little | spec | Metres; the sketch origin is -M * t. |
| 111 | 8 | `scale` | `f64` | little | spec | follow the homogeneous scale `1` |
| 119 | 3 | `second_marker` | `bytes[3]` | little | spec | the frame is followed by `00 01 00` and a second frame before the trailer |
| 122 | 1 | `second_flag` | `u8` | little | spec | in `compact_component_plane_second_rotation` it is the flag byte `1`, a row-major rotation, a translation in metres whose third component is zero and f64 `1` · value `1` |
| 123 | 72 | `second_basis` | `f64[9]` | little | spec | The identity or a half turn about one axis of the first frame. |
| 195 | 24 | `second_translation` | `f64[3]` | little | spec | Metres; the third component is zero. |
| 219 | 8 | `second_scale` | `f64` | little | spec | in `compact_component_plane_second_rotation` it is the flag byte `1`, a row-major rotation, a translation in metres whose third component is zero and f64 `1` |
| 227 | 1 | `trailer_reserved` | `u8` | little | spec | One zero byte, the trailer-kind word `4` or `3` and the trailer-sentinel word follow the second frame |
| 228 | 4 | `trailer_kind` | `u32` | little | spec | One zero byte, the trailer-kind word `4` or `3` and the trailer-sentinel word follow the second frame |
| 232 | 4 | `trailer_sentinel` | `u32` | little | spec | One zero byte, the trailer-kind word `4` or `3` and the trailer-sentinel word follow the second frame |

## `compact_principal_plane_component_second_translation`

Spec §2 · layout: byte offsets · size: 164 B

A principal-plane component record whose first frame is followed by a second frame with no rotation. The first frame is the sketch frame.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | The plane's feature number; a time stamp in the padded form. |
| 4 | 4 | `time_stamp` | `u32` | little | spec | A time stamp; zero in the padded form. |
| 8 | 2 | `reserved` | `bytes[2]` | little | spec | A principal-plane component record has the 138-byte extent |
| 10 | 4 | `selector` | `u32` | little | spec | `2` Top, `1` Right. |
| 14 | 1 | `matrix_present` | `u8` | little | spec | Its f64 matrix is row-major, with the sketch's u-axis, v-axis, and normal as columns · value `1` |
| 15 | 72 | `basis` | `f64[9]` | little | spec | Row-major; the columns are the sketch's u-axis, v-axis and normal. |
| 87 | 24 | `translation` | `f64[3]` | little | spec | In metres; the normal component is zero. |
| 111 | 8 | `scale` | `f64` | little | spec | its homogeneous scale is `1` |
| 119 | 3 | `second_marker` | `bytes[3]` | little | spec | The record can have a second frame after the scale: `00 01 00` |
| 122 | 1 | `second_flag` | `u8` | little | spec | in `compact_principal_plane_component_second_translation`, the flag byte `0`, the translation of the first frame and f64 `1` · value `0` |
| 123 | 24 | `second_translation` | `f64[3]` | little | spec | The translation of the first frame. |
| 147 | 8 | `second_scale` | `f64` | little | spec | in `compact_principal_plane_component_second_translation`, the flag byte `0`, the translation of the first frame and f64 `1` |
| 155 | 1 | `trailer_reserved` | `u8` | little | spec | then one zero byte, the trailer-kind word `2`, `3` or `4`, and the trailer-sentinel word |
| 156 | 4 | `trailer_kind` | `u32` | little | spec | then one zero byte, the trailer-kind word `2`, `3` or `4`, and the trailer-sentinel word |
| 160 | 4 | `trailer_sentinel` | `u32` | little | spec | then one zero byte, the trailer-kind word `2`, `3` or `4`, and the trailer-sentinel word |

## `compact_principal_plane_component_second_rotation`

Spec §2 · layout: byte offsets · size: 236 B

A principal-plane component record whose first frame is followed by a second frame with a rotation. The first frame is the sketch frame.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | The plane's feature number; a time stamp in the padded form. |
| 4 | 4 | `time_stamp` | `u32` | little | spec | A time stamp; zero in the padded form. |
| 8 | 2 | `reserved` | `bytes[2]` | little | spec | A principal-plane component record has the 138-byte extent |
| 10 | 4 | `selector` | `u32` | little | spec | `2` Top, `1` Right. |
| 14 | 1 | `matrix_present` | `u8` | little | spec | Its f64 matrix is row-major, with the sketch's u-axis, v-axis, and normal as columns · value `1` |
| 15 | 72 | `basis` | `f64[9]` | little | spec | Row-major; the columns are the sketch's u-axis, v-axis and normal. |
| 87 | 24 | `translation` | `f64[3]` | little | spec | In metres; the normal component is zero. |
| 111 | 8 | `scale` | `f64` | little | spec | its homogeneous scale is `1` |
| 119 | 3 | `second_marker` | `bytes[3]` | little | spec | The record can have a second frame after the scale: `00 01 00` |
| 122 | 1 | `second_flag` | `u8` | little | spec | in `compact_principal_plane_component_second_rotation`, the flag byte `1`, a row-major rotation, the translation of the first frame and f64 `1` · value `1` |
| 123 | 72 | `second_basis` | `f64[9]` | little | spec | The identity, a half turn about one axis of the first frame, or a turn about its normal. |
| 195 | 24 | `second_translation` | `f64[3]` | little | spec | The translation of the first frame. |
| 219 | 8 | `second_scale` | `f64` | little | spec | in `compact_principal_plane_component_second_rotation`, the flag byte `1`, a row-major rotation, the translation of the first frame and f64 `1` |
| 227 | 1 | `trailer_reserved` | `u8` | little | spec | then one zero byte, the trailer-kind word `2`, `3` or `4`, and the trailer-sentinel word |
| 228 | 4 | `trailer_kind` | `u32` | little | spec | then one zero byte, the trailer-kind word `2`, `3` or `4`, and the trailer-sentinel word |
| 232 | 4 | `trailer_sentinel` | `u32` | little | spec | then one zero byte, the trailer-kind word `2`, `3` or `4`, and the trailer-sentinel word |

## `compact_offset_front_plane_component`

Spec §2 · layout: byte offsets · size: 63 B

A component record with no matrix. The sketch frame has the Front axes and the origin -t.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/compact_reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | The feature number. |
| 4 | 4 | `time_stamp` | `u32` | little | spec | the u32 at +4 is a time stamp |
| 8 | 2 | `reserved` | `bytes[2]` | little | spec | In the matrix-free form, `compact_offset_front_plane_component` |
| 10 | 4 | `selector` | `u32` | little | spec | In the matrix-free form, `compact_offset_front_plane_component` · value `0` |
| 14 | 1 | `matrix_present` | `u8` | little | spec | the matrix-present byte is `0` · value `0` |
| 15 | 24 | `translation` | `f64[3]` | little | spec | Metres; nonzero. The sketch origin is -t. |
| 39 | 8 | `scale` | `f64` | little | spec | stores a nonzero feature number, a nonzero translation `t` and the scale `1` before the trailer of the declared record |
| 47 | 3 | `trailer_reserved` | `bytes[3]` | little | spec | stores a nonzero feature number, a nonzero translation `t` and the scale `1` before the trailer of the declared record |
| 50 | 4 | `trailer_kind` | `u32` | little | spec | 2, 3 or 4. |
| 54 | 4 | `trailer_sentinel` | `bytes[4]` | little | spec | f9, fb or ff, then three ff bytes. |
| 58 | 4 | `trailer_zero` | `bytes[4]` | little | spec | stores a nonzero feature number, a nonzero translation `t` and the scale `1` before the trailer of the declared record |
| 62 | 1 | `object_kind` | `u8` | little | spec | At least 0x65. |

## `sketch_array_first_entry_prefix`

Spec §2 · layout: byte offsets · size: 14 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/relation_table.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | array count u32 at prefix +0 |
| 4 | 2 | `external_reference` | `u16` | little | spec | external-reference flag u16 at prefix +4 |
| 6 | 4 | `contour_ordinal` | `u32` | little | spec | contour ordinal u32 at prefix +6 |
| 10 | 4 | `identifier` | `u32` | little | spec | identifier u32 at prefix +10 |

## `extrusion_compact_operation_trailer`

Spec §2 · layout: byte offsets · size: 40 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/operations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_header` | `u32` | little | spec | followed by four zero bytes |
| 4 | 2 | `family` | `u16` | little | spec | The family word establishes the operation family independently of a shared class token |
| 6 | 1 | `operation` | `u8` | little | spec | a one-byte Boolean operation |
| 7 | 1 | `schema` | `u8` | little | spec | one schema byte |
| 8 | 4 | `object_id` | `u32` | little | spec | the repeated little-endian u32 object identifier |
| 12 | 4 | `zero_after_object` | `u32` | little | spec | and four zero bytes |
| 16 | 2 | `continuation_word` | `u16` | little | spec | a little-endian u16 continuation word |
| 18 | 2 | `marker` | `u16` | little | spec | a u16 marker equal to `1` · value `1` |
| 20 | 2 | `reference` | `u16` | little | spec | a short archive object reference in `1..0x7fff` |
| 22 | 12 | `zero_after_reference` | `bytes[12]` | little | spec | twelve zero bytes, a nonzero u16 final token |
| 34 | 2 | `final_token` | `u16` | little | spec | a nonzero u16 final token |
| 36 | 4 | `zero_tail` | `bytes[4]` | little | spec | four zero tail bytes |

## `extrusion_end_spec_header`

Spec §2 · layout: byte offsets · size: 26 B

Offsets from the end-spec anchor: the class token, or the final `_c` bytes of a direct `moEndSpec_c` declaration. The compact blind form omits the second-direction word and begins its display-distance dimension child at +22; the other forms begin their continuation at +26.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/terminations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class` | `bytes[2]` | little | spec | The direct form uses the declaration's final `_c` bytes as its anchor |
| 2 | 2 | `zero_after_class` | `bytes[2]` | little | spec | Anchor +2 is zero |
| 4 | 4 | `direction_count` | `u32` | little | spec | The little-endian u32 at anchor +4 is the direction count |
| 8 | 4 | `boolean_word` | `u32` | little | spec | In a cut, `1` removes the material outside the profile and `0` the material inside it. |
| 12 | 4 | `reversal` | `u32` | little | spec | anchor +12 is the little-endian u32 reversal flag |
| 16 | 2 | `zero_before_codes` | `u16` | little | spec | anchor +16 is a zero u16 · value `0` |
| 18 | 4 | `first_code` | `u32` | little | spec | The little-endian u32 first-direction termination code is at anchor +18 |
| 22 | 4 | `second_code` | `u32` | little | spec | the little-endian u32 second-direction termination code is at anchor +22 |

## `extrusion_depth_dimension_travel`

Spec §2 · layout: byte offsets · size: 129 B

Offsets from the f64 value of an extrusion depth dimension. The points and the direction are in model coordinates; the points are in metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/terminations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `value` | `f64` | little | spec | Offsets count from the f64 value |
| 8 | 3 | `trailer_zero_prefix` | `bytes[3]` | little | spec | The value is followed by three zero bytes |
| 11 | 4 | `object_id` | `u32` | little | spec | the scalar object identifier at +11 |
| 15 | 16 | `zero_before_points` | `bytes[16]` | little | spec | sixteen zero bytes at +15 |
| 31 | 24 | `start_point` | `f64[3]` | little | spec | the start point at +31 |
| 55 | 24 | `end_point` | `f64[3]` | little | spec | the end point at +55 |
| 79 | 24 | `zero_after_points` | `bytes[24]` | little | spec | twenty-four zero bytes at +79 |
| 103 | 2 | `direction_marker` | `u16` | little | spec | the u16 `1` at +103 · value `1` |
| 105 | 24 | `direction` | `f64[3]` | little | spec | the unit direction at +105 |

## `extrusion_displayed_dimension_points`

Spec §2 · layout: byte offsets · size: 188 B

Offsets from the f64 value of the dimension. The points are in model coordinates, in metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/setbacks.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `value` | `f64` | little | spec | from the f64 value |
| 8 | 1 | `zero_after_value` | `u8` | little | spec | a zero byte at +8 |
| 9 | 2 | `handle` | `u16` | little | spec | an object handle at +9 |
| 11 | 4 | `object_id` | `u32` | little | spec | the parameter object identifier at +11 |
| 35 | 1 | `display_flag` | `u8` | little | spec | the byte `1` at +35 |
| 36 | 16 | `display_scale` | `f64[2]` | little | spec | two f64 `1` at +36 |
| 60 | 8 | `names` | `bytes[8]` | little | spec | two empty strings at +60 |
| 73 | 1 | `repeated_flag` | `u8` | little | spec | the byte `1` at +73 |
| 74 | 16 | `repeated_scale` | `f64[2]` | little | spec | two f64 `1` at +74 |
| 104 | 12 | `more_names` | `bytes[12]` | little | spec | three empty strings at +104 |
| 122 | 18 | `zero_before_points` | `bytes[18]` | little | spec | eighteen zero bytes at +122 |
| 140 | 24 | `start_point` | `f64[3]` | little | spec | the start point at +140 |
| 164 | 24 | `end_point` | `f64[3]` | little | spec | the end point at +164 |

Unstated regions:

- `15..35` (20 B): The bytes between the fields that identify the display and its points; their meaning is not established.
- `52..60` (8 B): The bytes between the fields that identify the display and its points; their meaning is not established.
- `68..73` (5 B): The bytes between the fields that identify the display and its points; their meaning is not established.
- `90..104` (14 B): The bytes between the fields that identify the display and its points; their meaning is not established.
- `116..122` (6 B): The bytes between the fields that identify the display and its points; their meaning is not established.

## `extrusion_draft_dimension_points`

Spec §2 · layout: byte offsets · size: 103 B

Offsets from the f64 value of the draft dimension. The points are in model coordinates, in metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/setbacks.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `value` | `f64` | little | spec | Offsets count from the f64 angle |
| 8 | 3 | `trailer_zero_prefix` | `bytes[3]` | little | spec | three zero bytes at +8 |
| 11 | 4 | `object_id` | `u32` | little | spec | the parameter object identifier at +11 |
| 15 | 16 | `zero_before_points` | `bytes[16]` | little | spec | sixteen zero bytes at +15 |
| 31 | 24 | `travel_point` | `f64[3]` | little | spec | the point along the travel at +31 |
| 55 | 24 | `wall_point` | `f64[3]` | little | spec | the point along the wall at +55 |
| 79 | 24 | `profile_point` | `f64[3]` | little | spec | the point of the profile at +79 |

## `extrusion_vertex_point_tail`

Spec §2 · layout: byte offsets · size: 8 B

Offsets from the end of the run of i32 -12345 words. As many zero u32 words as the run holds follow, then the position as three f64 values in metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/terminations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero_word` | `u32` | little | spec | a zero u32 at run +0 · value `0` |
| 4 | 4 | `version` | `u32` | little | spec | a nonzero u32 schema version at run +4 |

## `extrusion_depth_dimension_travel_extra_zero`

Spec §2 · layout: byte offsets · size: 130 B

The extrusion_depth_dimension_travel record with seventeen zero bytes before the points. Offsets from the f64 value of an extrusion depth dimension.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/terminations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `value` | `f64` | little | spec | Offsets count from the f64 value |
| 8 | 3 | `trailer_zero_prefix` | `bytes[3]` | little | spec | The value is followed by three zero bytes |
| 11 | 4 | `object_id` | `u32` | little | spec | the scalar object identifier at +11 |
| 15 | 17 | `zero_before_points` | `bytes[17]` | little | spec | Some parts write seventeen zero bytes at +15 |
| 32 | 24 | `start_point` | `f64[3]` | little | spec | the start point is then at +32 |
| 56 | 24 | `end_point` | `f64[3]` | little | spec | the end point at +56 |
| 80 | 24 | `zero_after_points` | `bytes[24]` | little | spec | the twenty-four zero bytes at +80 |
| 104 | 2 | `direction_marker` | `u16` | little | spec | the u16 `1` at +104 · value `1` |
| 106 | 24 | `direction` | `f64[3]` | little | spec | the direction at +106 |

## `pmark_record_head`

Spec §3.4 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/rollback.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `mark` | `u32` | little | spec | the mark, a little-endian u32 at +0 |
| 4 | 4 | `form` | `u32` | little | spec | the form, a little-endian u32 at +4 |
| 8 | 4 | `form_word` | `u32` | little | spec | the form word, a little-endian u32 at +8 |

## `wrap_values`

Spec §2.3 · layout: byte offsets · size: 13 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/wrap.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | a marker, a little-endian u32 `1` at +0 · value `1` |
| 4 | 8 | `depth` | `f64` | little | spec | its depth as a little-endian f64 in metres at +4 |
| 12 | 1 | `kind` | `u8` | little | spec | a byte for its kind at +12 |

## `sweep_wire_contact`

Spec §2 · layout: byte offsets · size: 62 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sweeps/read.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `first_vector` | `f64[3]` | little | spec | Its first vector |
| 24 | 4 | `zero` | `u32` | little | spec | a zero u32 · value `0` |
| 28 | 4 | `one` | `u32` | little | spec | a unit u32 · value `1` |
| 32 | 4 | `sentinel` | `i32` | little | spec | a signed sentinel i32 `-1` · value `-1` |
| 36 | 2 | `dimension` | `u16` | little | spec | a dimension u16 `2` · value `2` |
| 38 | 24 | `second_vector` | `f64[3]` | little | spec | second vector have finite components |

## `sweep_component_tail`

Spec §2 · layout: byte offsets · size: 33 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sweeps/read.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `leading_zeros` | `bytes[12]` | little | spec | a leading zero block of twelve bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 12 | 4 | `reference_sentinel` | `bytes[4]` | little | spec | a reference sentinel of four `ff` bytes · value `[255, 255, 255, 255]` |
| 16 | 8 | `second_zeros` | `bytes[8]` | little | spec | a second zero block of eight bytes · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 24 | 8 | `unit` | `f64` | little | spec | a unit f64 `1` · value `1.0` |
| 32 | 1 | `body_flag` | `u8` | little | spec | a body flag byte |

## `sweep_component_suffix`

Spec §2 · layout: byte offsets · size: 14 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/lofts.rs`
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sweeps/read.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `sentinel` | `bytes[8]` | little | spec | an eight-byte `ff` block · value `[255, 255, 255, 255, 255, 255, 255, 255]` |
| 8 | 6 | `zeros` | `bytes[6]` | little | spec | a six-byte zero block · value `[0, 0, 0, 0, 0, 0]` |

## `loft_section_tail`

Spec §2 · layout: byte offsets · size: 29 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/lofts.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 20 | `zeros` | `bytes[20]` | little | spec | a zero block of twenty bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 20 | 8 | `unit` | `f64` | little | spec | a unit f64 `1` · value `1.0` |
| 28 | 1 | `body_flag` | `u8` | little | spec | a body flag byte `0` · value `0` |

## `loft_section_short_tail`

Spec §2 · layout: byte offsets · size: 17 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/lofts.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `zeros` | `bytes[8]` | little | spec | a zero block of eight bytes in place of the twenty · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 8 | 8 | `unit` | `f64` | little | spec | a unit f64 `1` · value `1.0` |
| 16 | 1 | `body_flag` | `u8` | little | spec | a body flag byte `0` · value `0` |

## `loft_section_reference_tail`

Spec §2 · layout: byte offsets · size: 33 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/lofts.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `leading_zeros` | `bytes[12]` | little | spec | a leading zero block of twelve bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 12 | 4 | `reference_sentinel` | `bytes[4]` | little | spec | a reference sentinel of four `ff` bytes · value `[255, 255, 255, 255]` |
| 16 | 8 | `second_zeros` | `bytes[8]` | little | spec | a second zero block of eight bytes · value `[0, 0, 0, 0, 0, 0, 0, 0]` |
| 24 | 8 | `unit` | `f64` | little | spec | a unit f64 `1` · value `1.0` |
| 32 | 1 | `body_flag` | `u8` | little | spec | with body flag `0` · value `0` |

## `component_profile_source_placements`

Spec §2 · layout: byte offsets · size: 89 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | a lane-local non-sentinel high-bit u16 class token |
| 2 | 8 | `child_kind` | `bytes[8]` | little | spec | byte `02`, and seven zero bytes · value `[2, 0, 0, 0, 0, 0, 0, 0]` |
| 41 | 4 | `short_source` | `u32` | little | spec | with four fewer zero bytes before it, at prefix +41 |
| 45 | 4 | `source` | `u32` | little | spec | Other unextended children place the source record at prefix +45 |
| 69 | 4 | `extended_source` | `u32` | little | spec | the source record starts at prefix +69 or at prefix +81 |
| 81 | 4 | `late_extended_source` | `u32` | little | spec | the source record starts at prefix +69 or at prefix +81 |
| 85 | 4 | `versioned_source` | `u32` | little | spec | a u32 version word at prefix +81 and a complete source record at prefix +85 |

Unstated regions:

- `10..41` (31 B): Zero bytes of the child prefix before the short placement.
- `49..69` (20 B): Source record fields, or the `ff` block of an extended child.
- `73..81` (8 B): Source record fields of the +69 placement.

## `sweep_reference_blob_prefix`

Spec §2 · layout: byte offsets · size: 10 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sweeps/read.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `first_zero` | `u8` | little | spec | a first zero byte · value `0` |
| 1 | 4 | `outer_length` | `u32` | little | spec | an outer length u32 |
| 5 | 1 | `second_zero` | `u8` | little | spec | a second zero byte · value `0` |
| 6 | 4 | `inner_length` | `u32` | little | spec | an inner length u32 equal to the outer length minus five |

## `sweep_options`

Spec §2 · layout: byte offsets · size: 105 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sweeps/read.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 1 | `twist_lead` | `u8` | little | spec | the byte at +4 is `08` |
| 8 | 8 | `scale` | `f64` | little | spec | The options hold f64 `1` at +8 · value `1.0` |
| 34 | 1 | `twist_mark` | `u8` | little | spec | the byte at +34 is `02` |
| 35 | 1 | `thin` | `u8` | little | spec | a thin byte (`0` or `1`) at +35 |
| 36 | 8 | `thickness` | `f64` | little | spec | the wall thickness as an f64 in metres at +36 |
| 44 | 8 | `second_thickness` | `f64` | little | spec | a second f64 thickness at +44 |
| 52 | 4 | `wall_type` | `u32` | little | spec | the u32 wall type at +52 |
| 56 | 4 | `twist_first_word` | `u32` | little | spec | the u32 at +56 is `1` |
| 60 | 4 | `twist_second_word` | `u32` | little | spec | the u32 at +60 is `1` |
| 64 | 8 | `twist` | `f64` | little | spec | the twist as an f64 in radians at +64 |
| 72 | 8 | `turns` | `f64` | little | spec | the number of turns as an f64 at +72 |
| 86 | 2 | `circular_section` | `u16` | little | spec | Their circular-section selector u16 |
| 88 | 2 | `section_word` | `u16` | little | spec | A zero section word follows the selector · value `0` |
| 90 | 8 | `diameter` | `f64` | little | spec | The section diameter f64 is in metres |

Unstated regions:

- `0..4` (4 B): Sweep options before the byte at +4 that a twist sets.
- `5..8` (3 B): Sweep options between the byte at +4 and the f64 1.
- `16..34` (18 B): Sweep options between the f64 1 and the byte at +34 that a twist sets.
- `80..86` (6 B): Sweep options between the number of turns and the section fields.
- `98..105` (7 B): Sweep options after the section diameter.

## `sweep_reference_blob_trailer`

Spec §2 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/sweeps/read.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `opaque` | `bytes[8]` | n/a | spec | eight trailer bytes |

## `sweep_component_profile_extended_prefix`

Spec §2 · layout: byte offsets · size: 85 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 10 | `child_prefix` | `bytes[10]` | little | spec | its ten-byte child prefix |
| 45 | 16 | `reference_sentinel` | `bytes[16]` | little | spec | a sixteen-byte `ff` sentinel block · value `[255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255]` |
| 81 | 4 | `header_word` | `u32` | little | spec | a u32 header word before the complete component source record |

Unstated regions:

- `10..45` (35 B): Child data before the sentinel.
- `61..81` (20 B): Child data before the header word.

## `sweep_section_source_prefix`

Spec §2 · layout: byte offsets · size: 45 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/selections.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `class_token` | `u16` | little | spec | a lane-local non-sentinel high-bit u16 class token |
| 2 | 8 | `child_kind` | `bytes[8]` | little | spec | byte `02`, and seven zero bytes · value `[2, 0, 0, 0, 0, 0, 0, 0]` |
| 10 | 7 | `zero_block` | `bytes[7]` | little | spec | seven zero bytes at prefix +10 · value `[0, 0, 0, 0, 0, 0, 0]` |
| 17 | 4 | `schema_word` | `u32` | little | spec | a nonzero u32 word at prefix +17 |
| 21 | 24 | `zero_run` | `bytes[24]` | little | spec | zero bytes from prefix +21 through prefix +44 · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `profile_line_side_words`

Spec §5 · layout: byte offsets · size: 92 B

The words of the current-prefix 92-byte profile-locus line record (value 1 or 2, role and state 1, selector 04 00 at marker +37) that join the side faces of an extruded polygon to its lines. Bytes 0..80 are those of the profile curve records of section 2. Bytes 80..92 overlap the zero tail of current_extended_zero_tail_92_profile_curve, which stores zero at +80, +84 and +88 and so names no side face, and the direct profile line of section 2, whose +84 value 1 with a nonzero +88 is a selector and names no side face.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/markers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 80 | 4 | `line_state` | `u32` | little | spec | In a line record whose u32 at marker +80 is zero |
| 84 | 4 | `next_side` | `u32` | little | spec | the u32 at marker +84 is the local identifier of the side face that the next line record sweeps |
| 88 | 4 | `identity` | `u32` | little | spec | nonzero, non-null identity at +88 |

Unstated regions:

- `0..80` (80 B): Marker prefix, endpoint indices, selectors and constants of the profile curve records of section 2.

## `sketch_dimension_parameter_trailer`

Spec §Sketch objects · layout: byte offsets · size: 32 B

The trailer of a sketch dimension's moLengthParameter_c or moAngleParameter_c after its tolerance pointer.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/writer/native/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `object_id` | `u32` | little | spec | the parameter's object identifier as a little-endian u32 at trailer +0 |
| 20 | 4 | `measure` | `u32` | little | spec | the relation code of the dimension's measure as a little-endian u32 at trailer +20 |
| 24 | 2 | `operand_count` | `u16` | little | spec | the operand count as a little-endian u16 at trailer +24 |
| 26 | 4 | `word` | `u32` | little | spec | a little-endian u32 at trailer +26 |
| 30 | 2 | `placement` | `u16` | little | spec | In both forms the little-endian u16 at trailer +30 is the placement flag |

Unstated regions:

- `4..20` (16 B): Sixteen bytes.

## `sketch_dimension_parameter_trailer_before_10000`

Spec §Sketch objects · layout: byte offsets · size: 32 B

The trailer of a sketch dimension's moLengthParameter_c or moAngleParameter_c after its tolerance pointer in a file whose swVersion is below 10000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `object_id` | `u32` | little | spec | the parameter's object identifier as a little-endian u32 at trailer +0 |
| 18 | 4 | `measure` | `u32` | little | spec | the operand count stands at trailer +22 |
| 22 | 2 | `operand_count` | `u16` | little | spec | the operand count stands at trailer +22 |
| 24 | 4 | `word` | `u32` | little | spec | the u32 at trailer +24 |
| 28 | 2 | `flag` | `u16` | little | spec | Before 10000 the u16 at trailer +28 is a separate word |
| 30 | 2 | `placement` | `u16` | little | spec | In both forms the little-endian u16 at trailer +30 is the placement flag |

Unstated regions:

- `4..18` (14 B): Fourteen bytes.

## `sketch_external_handle_block_54`

Spec §Sketch objects · layout: byte offsets · size: 54 B

The 54-byte block after a `moCompSketchEntHandle_c` whose object pointer is null.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/writer/native/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `word_4` | `u32` | little | spec | a little-endian u32 at +4 |
| 20 | 4 | `first_sentinel` | `i32` | little | spec | three i32 `-12345` at +20 · value `-12345` |
| 24 | 4 | `second_sentinel` | `i32` | little | spec | three i32 `-12345` at +20 · value `-12345` |
| 28 | 4 | `third_sentinel` | `i32` | little | spec | three i32 `-12345` at +20 · value `-12345` |
| 36 | 4 | `version` | `u32` | little | spec | a version number at +36 |
| 40 | 14 | `trailing_zeros` | `bytes[14]` | little | spec | which end with fourteen zero bytes after the version · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

Unstated regions:

- `0..4` (4 B): Four bytes.
- `8..20` (12 B): Twelve bytes.
- `32..36` (4 B): Four bytes.

## `mate_list_compact_header`

Spec §11.3 · layout: byte offsets · size: 2 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mates.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `mate_count` | `u16` | little | spec | The compact list header holds only the u16 number of mates |

## `offset_surface_data`

Spec §Extrusion feature objects · layout: byte offsets · size: 6 B

Offsets start after the class name or class tag of `moOffsetSurfData_c`. The face references follow the count.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | a little-endian u32 `1` · value `1` |
| 4 | 2 | `face_count` | `u16` | little | spec | a little-endian u16 count and that many face references |

## `split_surface_prefix`

Spec §Split surface-reference prefix · layout: byte offsets · size: 64 B

Offsets start at the common tail marker. The wide prefix inserts four zero bytes before the count.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/split.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 60 | 2 | `count` | `u16` | little | spec | word-60 position |
| 62 | 2 | `first_reference_token` | `u16` | little | derived | The first reference follows the u16 count. |

Unstated regions:

- `0..60` (60 B): Common feature-block tail fields.

## `split_surface_wide_prefix`

Spec §Split surface-reference prefix · layout: byte offsets · size: 68 B

Offsets start at the common tail marker.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/split.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 60 | 4 | `padding` | `u32` | little | spec | four zero bytes before the count · value `0` |
| 64 | 2 | `count` | `u16` | little | derived | The narrow count position plus the four-byte zero word. |
| 66 | 2 | `first_reference_token` | `u16` | little | derived | The first reference follows the u16 count. |

Unstated regions:

- `0..60` (60 B): Common feature-block tail fields.

## `split_first_surface_identity_short`

Spec §Split surface-reference prefix · layout: byte offsets · size: 26 B

The body after the outer surface-identity class tag or declaration. The moFR class tag repeats and the producer pointer is short.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/split.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `word` | `u16` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |
| 2 | 2 | `fr_class_token` | `u16` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |
| 4 | 2 | `producer_token` | `u16` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |
| 6 | 4 | `feature_id` | `u32` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |
| 10 | 4 | `stamp` | `u32` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |
| 14 | 4 | `own_word_0` | `u32` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |
| 18 | 4 | `own_word_1` | `u32` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |
| 22 | 4 | `own_word_2` | `u32` | little | derived | Fields follow in the stated order. u16 fields occupy two bytes and u32 fields occupy four bytes. |

## `split_first_simple_surface_identity_short`

Spec §Split surface-reference prefix · layout: byte offsets · size: 18 B

The short moFR and producer-reference form, with one own identity word.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/split.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `word` | `u16` | little | derived | The shared short frame precedes the one identity word. |
| 2 | 2 | `fr_class_token` | `u16` | little | derived | The shared short frame precedes the one identity word. |
| 4 | 2 | `producer_token` | `u16` | little | derived | The shared short frame precedes the one identity word. |
| 6 | 4 | `feature_id` | `u32` | little | derived | The shared short frame precedes the one identity word. |
| 10 | 4 | `stamp` | `u32` | little | derived | The shared short frame precedes the one identity word. |
| 14 | 4 | `own_word_0` | `u32` | little | derived | The shared short frame precedes the one identity word. |

## `net_blend_controls`

Spec §Native net-blend inputs · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/net_blend.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `first` | `u16` | little | spec | a u16, four u32 cells, and a u16, all little-endian |
| 2 | 4 | `second` | `u32` | little | spec | a u16, four u32 cells, and a u16, all little-endian |
| 6 | 4 | `third` | `u32` | little | spec | a u16, four u32 cells, and a u16, all little-endian |
| 10 | 4 | `fourth` | `u32` | little | spec | a u16, four u32 cells, and a u16, all little-endian |
| 14 | 4 | `fifth` | `u32` | little | spec | a u16, four u32 cells, and a u16, all little-endian |
| 18 | 2 | `sixth` | `u16` | little | spec | a u16, four u32 cells, and a u16, all little-endian |

## `net_blend_reference_prefix`

Spec §Native net-blend inputs · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/net_blend.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `zero` | `u16` | little | spec | A zero u16 precedes two reference · value `0` |
| 2 | 4 | `first_marker` | `bytes[4]` | n/a | spec | four-byte marker `01 00 00 00` · value `[1, 0, 0, 0]` |
| 6 | 2 | `first_tag` | `u16` | little | spec | little-endian u16 `1` · value `1` |
| 8 | 2 | `first_reference` | `u16` | little | spec | positive little-endian u16 archive back-reference |
| 10 | 4 | `second_marker` | `bytes[4]` | n/a | spec | four-byte marker `01 00 00 00` · value `[1, 0, 0, 0]` |
| 14 | 2 | `second_tag` | `u16` | little | spec | little-endian u16 `1` · value `1` |
| 16 | 2 | `second_reference` | `u16` | little | spec | positive little-endian u16 archive back-reference |

## `cam_box_geometry`

Spec §13 · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/cam/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `x_min` | `f64` | little | spec | six little-endian f64 bounds |
| 8 | 8 | `x_max` | `f64` | little | spec | six little-endian f64 bounds |
| 16 | 8 | `y_min` | `f64` | little | spec | six little-endian f64 bounds |
| 24 | 8 | `y_max` | `f64` | little | spec | six little-endian f64 bounds |
| 32 | 8 | `z_min` | `f64` | little | spec | six little-endian f64 bounds |
| 40 | 8 | `z_max` | `f64` | little | spec | six little-endian f64 bounds |

## `cam_workpiece_offset`

Spec §13 · layout: byte offsets · size: 50 B

The fixed prefix of the offset object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/cam/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `reference` | `u16` | little | spec | archive reference word |
| 2 | 48 | `offsets` | `f64[6]` | little | spec | six little-endian f64 face offsets |

## `cam_tool_crib_prefix`

Spec §13 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/cam/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `identity` | `u32` | little | spec | counted name follows that prefix |

## `cam_machine_label`

Spec §13 · layout: byte offsets · size: 32 B

The window of a machine declaration body that holds its label.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/cam/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 32 | `label_window` | `bytes[32]` | little | spec | first 32 bytes of the declared body |

## `wrap_scalar_compact`

Spec §Wrap scalar records · layout: byte offsets · size: 73 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/wrap.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `header_value` | `f64` | little | spec | starts with f64 `2` |
| 55 | 8 | `scalar` | `f64` | little | spec | scalar at +55 |
| 63 | 2 | `reference` | `u16` | little | spec | token at +63 |
| 65 | 4 | `marker` | `u32` | little | spec | u32 `30` at +65 · value `30` |
| 69 | 4 | `empty_text` | `bytes[4]` | little | spec | CString at +69 · value `[255, 254, 255, 0]` |

Unstated regions:

- `8..55` (47 B): The prefix fields have unresolved meanings.

## `wrap_scalar_expanded`

Spec §Wrap scalar records · layout: byte offsets · size: 81 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/wrap.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `header_value` | `f64` | little | spec | starts with f64 `2` |
| 63 | 8 | `scalar` | `f64` | little | spec | scalar at +63 |
| 71 | 2 | `reference` | `u16` | little | spec | token at +71 |
| 73 | 4 | `marker` | `u32` | little | spec | marker at +73 · value `30` |
| 77 | 4 | `empty_text` | `bytes[4]` | little | spec | text at +77 · value `[255, 254, 255, 0]` |

Unstated regions:

- `8..63` (55 B): The prefix fields have unresolved meanings.

## `draft_addressed_face_reference`

Spec §2 · layout: byte offsets · size: 128 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 63 | `common_prefix` | `bytes[63]` | little | spec | Bytes +0 through +62 match the plane-reference prefix |
| 63 | 20 | `zero` | `bytes[20]` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 83 | 4 | `address` | `u32` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 87 | 1 | `zero_tail` | `u8` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 88 | 2 | `instance_token` | `u16` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 90 | 20 | `selection_header` | `bytes[20]` | little | spec | The fields at +88 through +127 match the plane-reference fields at +72 through +111 |
| 110 | 16 | `component_marker` | `bytes[16]` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 126 | 2 | `marker_tail` | `u16` | little | spec | The fields at +88 through +127 match the plane-reference fields at +72 through +111 |

## `draft_addressed_normal_frame`

Spec §2 · layout: byte offsets · size: 128 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `common_prefix` | `bytes[24]` | little | spec | Its fields through +23 match the 120-byte declared neutral frame |
| 24 | 4 | `zero` | `u32` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 28 | 4 | `sentinel` | `u32` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 32 | 32 | `bounds` | `f64[4]` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 64 | 24 | `origin` | `f64[3]` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 88 | 24 | `normal` | `f64[3]` | little | spec | An addressed Draft face-reference prefix has 128 bytes |
| 112 | 16 | `zero_tail` | `bytes[16]` | little | spec | An addressed Draft face-reference prefix has 128 bytes |

## `from_end_spec_stamped_start`

Spec §Extrusion feature objects · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/endspec.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `start_type` | `u32` | little | spec | writes a little-endian u32 `0` · value `0` |
| 4 | 16 | `stamp` | `bytes[16]` | n/a | spec | and a 16-byte stamp |

## `sheet_metal_flag_words`

Spec §Extrusion feature objects · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `flag` | `u32` | little | spec | u32 `0` or `1`, u32 `0` |
| 4 | 4 | `zero` | `u32` | little | spec | u32 `0`, four `CString` values · value `0` |

## `bend_block_trailer`

Spec §Extrusion feature objects · layout: byte offsets · size: 67 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `scale` | `f64` | little | spec | trailer: f64 `1` · value `1.0` |
| 8 | 1 | `flag` | `u8` | little | spec | f64 `1`, a zero byte · value `0` |
| 9 | 8 | `minus_ones` | `bytes[8]` | n/a | spec | a zero byte, eight `ff` bytes |
| 17 | 4 | `one_first` | `u32` | little | spec | eight `ff` bytes, u32 `1`, u32 `1` · value `1` |
| 21 | 4 | `one_second` | `u32` | little | spec | u32 `1`, u32 `1`, 26 zero bytes · value `1` |
| 25 | 26 | `zeros` | `bytes[26]` | n/a | spec | u32 `1`, 26 zero bytes |
| 51 | 4 | `word` | `u32` | little | spec | 26 zero bytes, a u32 word of `0` or `1` |
| 55 | 12 | `end_marks` | `bytes[12]` | n/a | spec | a u32 word of `0` or `1` and twelve `ff` bytes |

## `bend_line_reference_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 93 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/bend_data.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero` | `u32` | little | spec | u32 `0`, the version · value `0` |
| 4 | 4 | `version` | `u32` | little | spec | the version, twelve zero bytes |
| 8 | 12 | `version_gap` | `bytes[12]` | n/a | spec | twelve zero bytes, i32 `-1` |
| 20 | 4 | `minus_one` | `i32` | little | spec | i32 `-1`, eight zero bytes · value `-1` |
| 24 | 8 | `values_lead` | `bytes[8]` | n/a | spec | eight zero bytes, seven f64 |
| 32 | 56 | `values` | `bytes[56]` | n/a | spec | seven f64 (the point, the direction and one more value) |
| 88 | 5 | `trailer` | `bytes[5]` | n/a | spec | and five zero bytes |

## `bend_flange_block_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 47 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `zeros` | `bytes[12]` | n/a | spec | block (twelve zero bytes |
| 12 | 35 | `body` | `bytes[35]` | n/a | spec | twelve zero bytes, 35 bytes |

## `bend_table_axes_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 3 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `zero` | `u16` | little | spec | of the flange: u16 `0`, u8 `1` · value `0` |
| 2 | 1 | `one` | `u8` | little | spec | u16 `0`, u8 `1`, three axes · value `1` |

## `bend_table_axis`

Spec §Extrusion feature objects · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `element_size` | `u32` | little | spec | 16-byte head, u32 `8`, u32 `16` · value `8` |
| 4 | 4 | `kind` | `u32` | little | spec | u32 `8`, u32 `16`, u32 `1` · value `16` |
| 8 | 4 | `one` | `u32` | little | spec | u32 `16`, u32 `1` and a u32 count · value `1` |
| 12 | 4 | `count` | `u32` | little | spec | and a u32 count, and that many f64 values |

## `bend_table_axes_end`

Spec §Extrusion feature objects · layout: byte offsets · size: 5 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `axis_count` | `u32` | little | spec | bend table file), u32 `3` and u8 `1` · value `3` |
| 4 | 1 | `one` | `u8` | little | spec | u32 `3` and u8 `1` · value `1` |

## `bend_table_values_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `one` | `u32` | little | spec | that follow the first part: u32 `1`, u32 `0` · value `1` |
| 4 | 4 | `zero` | `u32` | little | spec | u32 `1`, u32 `0`, one f64 value · value `0` |

## `bend_table_values_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `one_first` | `u16` | little | spec | eight zero bytes, u16 `1`, a u16 back-reference · value `1` |
| 10 | 2 | `first_reference` | `u16` | little | spec | u16 `1`, a u16 back-reference, u32 `1` |
| 12 | 4 | `one_second` | `u32` | little | spec | a u16 back-reference, u32 `1` and a u16 back-reference · value `1` |
| 16 | 2 | `second_reference` | `u16` | little | spec | u32 `1` and a u16 back-reference. A display object begins after the tail |

Unstated regions:

- `0..8` (8 B): zero bytes.

## `flange_edge_data_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 18 | 2 | `count` | `u16` | little | spec | 18 zero bytes, a u16 count of edges and that many |

Unstated regions:

- `0..18` (18 B): zero bytes.

## `flange_edge_zeros`

Spec §Extrusion feature objects · layout: byte offsets · size: 66 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 66 | `zeros` | `bytes[66]` | n/a | spec | 66 zero bytes |

## `linear_edge_geometry`

Spec §Extrusion feature objects · layout: byte offsets · size: 124 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero` | `u32` | little | spec | object holds u32 `0` and fifteen f64 values · value `0` |

Unstated regions:

- `4..124` (120 B): Fifteen f64 values: two unit normals and three points. The rule reads none of them.

## `corner_relief_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 126 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 14 | `zeros_lead` | `bytes[14]` | n/a | spec | 126 bytes: 14 zero bytes |
| 14 | 4 | `word` | `u32` | little | spec | 14 zero bytes, a u32 word |
| 18 | 16 | `zeros_first` | `bytes[16]` | n/a | spec | a u32 word, 16 zero bytes |
| 34 | 4 | `one_first` | `u32` | little | spec | 16 zero bytes, u32 `1`, 16 zero bytes · value `1` |
| 38 | 16 | `zeros_second` | `bytes[16]` | n/a | spec | u32 `1`, 16 zero bytes, u32 `1` |
| 54 | 4 | `one_second` | `u32` | little | spec | 16 zero bytes, u32 `1`, a u16 class tag · value `1` |
| 58 | 2 | `class_tag` | `u16` | little | spec | u32 `1`, a u16 class tag |
| 68 | 4 | `object_one` | `u32` | little | spec | two u32 identifiers, u32 `1` and a u32 identifier · value `1` |
| 76 | 50 | `zeros_end` | `bytes[50]` | n/a | spec | and 50 zero bytes |

Unstated regions:

- `60..68` (8 B): The first two identifiers of the object the class tag opens (DR-1179).
- `72..76` (4 B): The third identifier of the object the class tag opens (DR-1179).

## `corner_relief_round_parameters`

Spec §Extrusion feature objects · layout: byte offsets · size: 62 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/corner_reliefs.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `shape_code` | `u32` | little | spec | u32 shape code `0` · value `0` |
| 30 | 4 | `words` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `8` |
| 34 | 4 | `one_first` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 38 | 4 | `one_second` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 42 | 4 | `count` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `2` |
| 54 | 8 | `radius` | `f64` | little | spec | the radius in metres |

Unstated regions:

- `4..8` (4 B): No reader checks these bytes (EV-247).
- `8..16` (8 B): The meaning of the f64 is open (EV-247).
- `16..30` (14 B): No reader checks these bytes (EV-247).
- `46..54` (8 B): The meaning of the f64 is open (EV-247).

## `corner_relief_round_parameters_long`

Spec §Extrusion feature objects · layout: byte offsets · size: 64 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/corner_reliefs.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `shape_code` | `u32` | little | spec | u32 shape code `0` · value `0` |
| 32 | 4 | `words` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `8` |
| 36 | 4 | `one_first` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 40 | 4 | `one_second` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 44 | 4 | `count` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `2` |
| 56 | 8 | `radius` | `f64` | little | spec | the radius in metres |

Unstated regions:

- `4..8` (4 B): No reader checks these bytes (EV-247).
- `8..16` (8 B): The meaning of the f64 is open (EV-247).
- `16..32` (16 B): No reader checks these bytes (EV-247).
- `48..56` (8 B): The meaning of the f64 is open (EV-247).

## `corner_relief_square_parameters`

Spec §Extrusion feature objects · layout: byte offsets · size: 78 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/corner_reliefs.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `shape_code` | `u32` | little | spec | u32 shape code `1` · value `1` |
| 38 | 4 | `words` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `8` |
| 42 | 4 | `one_first` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 46 | 4 | `one_second` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 50 | 4 | `count` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `3` |
| 62 | 8 | `width` | `f64` | little | spec | the width in metres |

Unstated regions:

- `4..8` (4 B): No reader checks these bytes (EV-247).
- `8..16` (8 B): The meaning of the f64 is open (EV-247).
- `16..38` (22 B): No reader checks these bytes (EV-247).
- `54..62` (8 B): The meaning of the f64 is open (EV-247).
- `70..78` (8 B): The meaning of the f64 is open (EV-247).

## `corner_relief_tear_parameters`

Spec §Extrusion feature objects · layout: byte offsets · size: 46 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/corner_reliefs.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `shape_code` | `u32` | little | spec | u32 shape code `3` · value `3` |
| 22 | 4 | `words` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `8` |
| 26 | 4 | `one_first` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 30 | 4 | `one_second` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |
| 34 | 4 | `count` | `u32` | little | spec | four u32 `8`, `1`, `1` and a count · value `1` |

Unstated regions:

- `4..8` (4 B): No reader checks these bytes (EV-247).
- `8..16` (8 B): The meaning of the f64 is open (EV-247).
- `16..22` (6 B): No reader checks these bytes (EV-247).
- `38..46` (8 B): The meaning of the f64 is open (EV-247).

## `corner_relief_bend_component`

Spec §Extrusion feature objects · layout: byte offsets · size: 93 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/corner_reliefs.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `component_tag` | `u16` | little | spec | the class tag of the unit component |
| 2 | 2 | `form` | `u16` | little | spec | u16 `2`, a u16 flag word, 39 zero bytes, sixteen `ff` bytes and 20 zero bytes · value `2` |
| 6 | 39 | `zeros_first` | `bytes[39]` | n/a | spec | u16 `2`, a u16 flag word, 39 zero bytes, sixteen `ff` bytes and 20 zero bytes |
| 45 | 16 | `ff_run` | `bytes[16]` | n/a | spec | u16 `2`, a u16 flag word, 39 zero bytes, sixteen `ff` bytes and 20 zero bytes |
| 61 | 20 | `zeros_second` | `bytes[20]` | n/a | spec | u16 `2`, a u16 flag word, 39 zero bytes, sixteen `ff` bytes and 20 zero bytes |
| 81 | 4 | `version` | `u32` | little | spec | the u32 version number |
| 85 | 4 | `feature` | `u32` | little | spec | the u32 object identifier of the bend |

Unstated regions:

- `4..6` (2 B): The flag word of the unit component; the reader does not check it.
- `89..93` (4 B): The time stamp of the bend; the reader does not check it.

## `block_definition_identity`

Spec §Extrusion feature objects · layout: byte offsets · size: 20 B

The identity a sketch block definition writes after the two zero counts of its plane trailer.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `guid` | `bytes[16]` | n/a | spec | a 16-byte GUID and a u32 follow the counts |
| 16 | 4 | `word` | `u32` | little | spec | a 16-byte GUID and a u32 follow the counts |

## `display_object_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 25 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `zeros` | `bytes[16]` | n/a | spec | followed by sixteen zero bytes |
| 16 | 9 | `marks` | `bytes[9]` | n/a | spec | two `ff` bytes, u16 `0`, u8 `3` and four `ff` bytes |

## `flat_pattern_tail_block`

Spec §Extrusion feature objects · layout: byte offsets · size: 168 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 128 | 16 | `run` | `bytes[16]` | n/a | spec | u32 `4` four times, a u32 identifier that is not zero |
| 144 | 4 | `id` | `u32` | little | spec | a u32 identifier that is not zero |
| 148 | 4 | `zero` | `u32` | little | spec | that is not zero, u32 `0`, a u32 flag · value `0` |
| 152 | 4 | `flag` | `u32` | little | spec | a u32 flag of `0` or `1` |
| 156 | 4 | `previous` | `u32` | little | spec | the identifier of the previous body when the flag is `1` |
| 160 | 4 | `minus_one` | `i32` | little | spec | i32 `-1` and u32 `0` (40 bytes · value `-1` |
| 164 | 4 | `end_zero` | `u32` | little | spec | and u32 `0` (40 bytes from the first u32 `4`) · value `0` |

Unstated regions:

- `0..128` (128 B): f64 values; the rule reads no field of them (DR-1174 holds the 104-byte form).

## `fold_head`

Spec §Extrusion feature objects · layout: byte offsets · size: 58 B

The bytes a sheet-metal fold (`moFold_c`) or unfold (`moUnFold_c`) writes after its feature-object block, before its mark record.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sheetmetal.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 14 | `zero_lead` | `bytes[14]` | n/a | spec | fourteen zero bytes and three little-endian u32 |

Unstated regions:

- `14..58` (44 B): Three little-endian u32 with zero bytes between them; the specification does not give their offsets, and the rule reads no field of them.

## `ui_bend_trailer`

Spec §Extrusion feature objects · layout: byte offsets · size: 130 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 34 | 4 | `first_one` | `u32` | little | spec | 34 zero bytes, u32 `1`, 16 zero bytes · value `1` |
| 54 | 4 | `second_one` | `u32` | little | spec | 16 zero bytes, u32 `1`, six zero bytes · value `1` |
| 64 | 4 | `word` | `u32` | little | spec | a u32 word that is zero in most files |
| 122 | 4 | `reference` | `u32` | little | spec | the u32 identifier of an earlier feature |
| 126 | 4 | `end_zero` | `u32` | little | spec | and u32 `0`. A `moBendSketchLineData_c` object follows · value `0` |

Unstated regions:

- `0..34` (34 B): zero bytes.
- `38..54` (16 B): zero bytes.
- `58..64` (6 B): zero bytes.
- `68..122` (54 B): zero bytes.

## `bend_line_data_head`

Spec §Extrusion feature objects · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `value` | `u32` | little | spec | `moBendSketchLineData_c` writes a u32 value |
| 4 | 4 | `minus_one` | `i32` | little | spec | value, i32 `-1`, in files · value `-1` |

## `byref_end_point_handle`

Spec §Extrusion feature objects · layout: byte offsets · size: 58 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `lead_zero` | `u16` | little | spec | a 58-byte handle block: u16 `0` · value `0` |
| 2 | 4 | `first_one` | `u32` | little | spec | u16 `0`, u32 `1`, u32 `0`, a u32 identifier · value `1` |
| 6 | 4 | `second_zero` | `u32` | little | spec | u16 `0`, u32 `1`, u32 `0`, a u32 identifier · value `0` |
| 10 | 4 | `identifier` | `u32` | little | spec | u32 `0`, a u32 identifier, 12 zero bytes |
| 26 | 4 | `first_sentinel` | `i32` | little | spec | three i32 `-12345` at +26 · value `-12345` |
| 30 | 4 | `second_sentinel` | `i32` | little | spec | three i32 `-12345` at +26 · value `-12345` |
| 34 | 4 | `third_sentinel` | `i32` | little | spec | three i32 `-12345` at +26 · value `-12345` |
| 38 | 4 | `third_zero` | `u32` | little | spec | at +26, u32 `0`, the u32 version word at +42 · value `0` |
| 42 | 4 | `version` | `u32` | little | spec | the u32 version word at +42 and 12 zero bytes |

Unstated regions:

- `14..26` (12 B): zero bytes.
- `46..58` (12 B): zero bytes.

## `byref_end_point_handle_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 8 | `value` | `f64` | little | spec | 16 zero bytes and an f64 follow the block |

Unstated regions:

- `0..16` (16 B): zero bytes.

## `plane_geometry_handle_short`

Spec §In-context references · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_sentinel` | `i32` | little | spec | the shorter form holds two i32 `-12345` · value `-12345` |
| 4 | 4 | `second_sentinel` | `i32` | little | spec | the shorter form holds two i32 `-12345` · value `-12345` |
| 8 | 4 | `zero` | `u32` | little | spec | two i32 `-12345`, u32 `0`, the u32 version word · value `0` |
| 12 | 4 | `version` | `u32` | little | spec | u32 `0`, the u32 version word and eight zero bytes |

Unstated regions:

- `16..24` (8 B): zero bytes.

## `reference_dimension_prefix`

Spec §Dimension display objects · layout: byte offsets · size: 29 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `kind` | `u32` | little | spec | u32 `2` at +0 |
| 4 | 4 | `first` | `u32` | little | spec | two native u32 words at +4 and +8 |
| 8 | 4 | `second` | `u32` | little | spec | two native u32 words at +4 and +8 |
| 12 | 16 | `zeros` | `bytes[16]` | little | spec | sixteen zero bytes at +12 (seventeen at 19000) |
| 28 | 1 | `frame_flag` | `u8` | little | spec | a frame flag at +28 (+29 at 19000) |

## `reference_dimension_prefix_narrow`

Spec §Dimension display objects · layout: byte offsets · size: 27 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/refdim.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `kind` | `u32` | little | spec | u32 `2` at +0 |
| 4 | 4 | `first` | `u32` | little | spec | two native u32 words at +4 and +8 |
| 8 | 4 | `second` | `u32` | little | spec | two native u32 words at +4 and +8 |
| 12 | 14 | `zeros` | `bytes[14]` | little | spec | fourteen zero bytes stand at +12 |
| 26 | 1 | `frame_flag` | `u8` | little | spec | the frame flag stands at +26 |

## `reference_dimension_prefix_extra_zero`

Spec §Dimension display objects · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `kind` | `u32` | little | spec | u32 `2` at +0 |
| 4 | 4 | `first` | `u32` | little | spec | two native u32 words at +4 and +8 |
| 8 | 4 | `second` | `u32` | little | spec | two native u32 words at +4 and +8 |
| 12 | 17 | `zeros` | `bytes[17]` | little | spec | sixteen zero bytes at +12 (seventeen at 19000) |
| 29 | 1 | `frame_flag` | `u8` | little | spec | a frame flag at +28 (+29 at 19000) |

## `reference_dimension_tail`

Spec §Dimension display objects · layout: byte offsets · size: 45 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `scale` | `f64` | little | spec | f64 scale `1` at +0 |
| 8 | 2 | `flags` | `bytes[2]` | little | spec | bytes `0`, `1` at +8 |
| 10 | 24 | `direction` | `f64[3]` | little | spec | three f64 direction components at +10 |
| 34 | 2 | `end_flags` | `bytes[2]` | little | spec | bytes `0`, `1` at +34 |
| 36 | 9 | `zeros` | `bytes[9]` | little | spec | nine zero bytes at +36 |

## `spatial_dim_handle_head`

Spec §Dimension display objects · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identifier` | `u16` | little | spec | a u16 identifier at +0 |
| 2 | 4 | `flag` | `u32` | little | spec | a u32 flag of `0` or `1` at +2 |
| 6 | 12 | `zeros` | `bytes[12]` | little | spec | twelve zero bytes at +6 |

## `sketch_block_map_entry`

Spec §2.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | a u32 count `1` at +0 · value `1` |
| 4 | 4 | `identifier` | `u32` | little | spec | a u32 instance identifier at +4 |

## `sketch_block_object_head`

Spec §2.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero` | `u32` | little | spec | an object with u32 `0` at +0 · value `0` |
| 4 | 4 | `identifier` | `u32` | little | spec | the same instance identifier at +4 |

## `extrusion_drafted_short_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/extrusion_block.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 22 | `leading_zeros` | `bytes[22]` | little | spec | 22 zero bytes, a little-endian u32 flag |
| 22 | 4 | `flag` | `u32` | little | spec | a little-endian u32 flag `1` · value `1` |
| 26 | 4 | `trailing_zeros` | `bytes[4]` | little | spec | and four zero bytes. A `moFromEndSpec_c` object follows this tail. |

## `extrusion_start_block`

Spec §Extrusion feature objects · layout: byte offsets · size: 76 B

The 72-byte block ends after four of the trailing zero bytes; the 74-byte block lacks the first two bytes.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/extrusion_start.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 2 | 6 | `anchor` | `bytes[6]` | little | spec | the bytes at +2 are `01 00 00 01 00 00` |
| 8 | 8 | `surface_offset` | `f64` | little | spec | the f64 at +8 is the offset of an up-to-surface end |
| 16 | 8 | `head_zeros` | `bytes[8]` | little | spec | the bytes from +16 to +24 are zero |
| 24 | 4 | `first_flag` | `u32` | little | spec | the little-endian u32 words at +24 and +28 are `0` or `1` |
| 28 | 4 | `second_flag` | `u32` | little | spec | the little-endian u32 words at +24 and +28 are `0` or `1` |
| 32 | 8 | `middle_zeros` | `bytes[8]` | little | spec | the bytes from +32 to +40 are zero |
| 40 | 2 | `pointer_slot` | `u16` | little | spec | the u16 at +40 is the pointer slot |
| 42 | 22 | `slot_zeros` | `bytes[22]` | little | spec | the bytes from +42 to +64 are zero |
| 64 | 4 | `word` | `u32` | little | spec | the little-endian u32 at +64 is `0` or `1`, and eight zero bytes end the block |
| 68 | 8 | `trailing_zeros` | `bytes[8]` | little | spec | eight zero bytes end the block |

Unstated regions:

- `0..2` (2 B): Zero in the plain block; an up-to-surface end writes a nonzero byte at +1. The 74-byte block lacks these bytes.

## `extrusion_vertex_block_head`

Spec §Extrusion feature objects · layout: byte offsets · size: 26 B

The run of i32 -12345 words follows at +26.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/extrusion_start.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `lead` | `bytes[5]` | little | spec | An extrusion that ends at a vertex writes `00 00 01 00 00` |
| 5 | 5 | `lead_zeros` | `bytes[5]` | little | spec | `00 00 01 00 00`, five zero bytes |
| 10 | 2 | `token` | `u16` | little | spec | five zero bytes, a little-endian u16, fourteen zero bytes |
| 12 | 14 | `zeros` | `bytes[14]` | little | spec | a little-endian u16, fourteen zero bytes |

## `named_two_sentinel_sketch_handle_before_9000`

Spec §Sketch objects · layout: byte offsets · size: 42 B

The handle block of a vertex with a name after its six zero bytes, in a file whose `swVersion` is below 9000; the name's string marker follows the block.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 8 | `sentinels` | `bytes[8]` | little | spec | the two i32 `-12345` stand 16 bytes into it · value `[199, 207, 255, 255, 199, 207, 255, 255]` |
| 24 | 4 | `reserved` | `u32` | little | spec | two little-endian i32 `-12345`, u32 `0`, a version word · value `0` |
| 28 | 4 | `version` | `u32` | little | spec | The version word can be zero |
| 32 | 10 | `tail` | `bytes[10]` | little | spec | the version word is followed by ten zero bytes in place of eighteen |

Unstated regions:

- `0..16` (16 B): Native handle fields.

## `named_two_sentinel_sketch_handle`

Spec §Sketch objects · layout: byte offsets · size: 54 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 20 | 4 | `first_sentinel` | `i32` | little | spec | two little-endian i32 `-12345`, u32 `0`, a version word and eighteen zero bytes · value `-12345` |
| 24 | 4 | `second_sentinel` | `i32` | little | spec | two little-endian i32 `-12345`, u32 `0`, a version word and eighteen zero bytes · value `-12345` |
| 28 | 4 | `reserved` | `u32` | little | spec | two little-endian i32 `-12345`, u32 `0`, a version word and eighteen zero bytes · value `0` |
| 32 | 4 | `version` | `u32` | little | spec | The version word can be zero |
| 36 | 18 | `tail` | `bytes[18]` | little | spec | two little-endian i32 `-12345`, u32 `0`, a version word and eighteen zero bytes |

Unstated regions:

- `0..20` (20 B): Native handle fields.

## `sketch_relation_head_10000`

Spec §Sketch objects · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 14 | `zeros` | `bytes[14]` | little | spec | At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes |
| 14 | 2 | `flag` | `u16` | little | spec | At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes |
| 16 | 4 | `relation_type` | `u32` | little | spec | At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes |
| 20 | 2 | `operand_count` | `u16` | little | spec | At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes |
| 22 | 2 | `row_flag` | `u16` | little | spec | At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes |
| 24 | 2 | `third` | `u16` | little | spec | At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes |
| 26 | 4 | `last` | `u32` | little | spec | At `swVersion` 10000 the 30-byte relation head has fourteen zero bytes |

## `sketch_pattern_member_relation`

Spec §Sketch objects · layout: byte offsets · size: 126 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `lead` | `bytes[8]` | little | spec | Each relation in this form is 126 bytes |
| 8 | 4 | `minus_one` | `i32` | little | spec | Each relation in this form is 126 bytes |
| 12 | 30 | `head` | `bytes[30]` | little | spec | Each relation in this form is 126 bytes |
| 42 | 12 | `first_handle` | `bytes[12]` | little | spec | Each relation in this form is 126 bytes |
| 54 | 12 | `second_handle` | `bytes[12]` | little | spec | Each relation in this form is 126 bytes |
| 66 | 6 | `operand_zeros` | `bytes[6]` | little | spec | Each relation in this form is 126 bytes |
| 72 | 2 | `operand_word` | `u16` | little | spec | Each relation in this form is 126 bytes |
| 74 | 8 | `operand_ff` | `bytes[8]` | little | spec | Each relation in this form is 126 bytes |
| 82 | 24 | `tail_zeros` | `bytes[24]` | little | spec | Each relation in this form is 126 bytes |
| 106 | 20 | `member_data` | `bytes[20]` | little | spec | Each relation in this form is 126 bytes |

## `sketch_group_member`

Spec §Sketch objects · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `entry` | `u16` | little | spec | each followed by a 20-byte group member record |
| 2 | 2 | `previous` | `u16` | little | spec | each followed by a 20-byte group member record |
| 4 | 2 | `next` | `u16` | little | spec | each followed by a 20-byte group member record |
| 6 | 2 | `own` | `u16` | little | spec | each followed by a 20-byte group member record |
| 8 | 2 | `step` | `u16` | little | spec | each followed by a 20-byte group member record |
| 10 | 2 | `one` | `u16` | little | spec | each followed by a 20-byte group member record |
| 12 | 2 | `first_steps` | `u16` | little | spec | each followed by a 20-byte group member record |
| 14 | 2 | `zero` | `u16` | little | spec | each followed by a 20-byte group member record |
| 16 | 2 | `second_steps` | `u16` | little | spec | each followed by a 20-byte group member record |
| 18 | 2 | `last_zero` | `u16` | little | spec | each followed by a 20-byte group member record |

## `compact_mirror_plane_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 260 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `lead` | `u16` | little | spec | A compact mirror-plane tail |
| 2 | 4 | `handle_kind` | `u32` | little | spec | A compact mirror-plane tail |
| 6 | 2 | `handle_flag` | `u16` | little | spec | A compact mirror-plane tail |
| 8 | 2 | `context` | `u16` | little | spec | A compact mirror-plane tail |
| 10 | 20 | `native_handle` | `bytes[20]` | little | spec | A compact mirror-plane tail |
| 30 | 8 | `sentinels` | `i32[2]` | little | spec | A compact mirror-plane tail |
| 38 | 16 | `reserved` | `bytes[16]` | little | spec | A compact mirror-plane tail |
| 54 | 32 | `bounds` | `f64[4]` | little | spec | A compact mirror-plane tail |
| 86 | 48 | `point_normal` | `f64[6]` | little | spec | A compact mirror-plane tail |
| 134 | 1 | `frame_flag` | `u8` | little | spec | A compact mirror-plane tail |
| 135 | 96 | `frame` | `f64[12]` | little | spec | A compact mirror-plane tail |
| 231 | 8 | `scale` | `f64` | little | spec | A compact mirror-plane tail |
| 239 | 21 | `trailer` | `bytes[21]` | little | spec | A compact mirror-plane tail |

## `favourite_view_string_tail`

Spec §Dimension display objects · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `zeros` | `bytes[12]` | little | spec | twelve zero bytes can follow the bit-7 `CString` · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `favourite_flag_lead_before_5000`

Spec §Dimension display objects · layout: byte offsets · size: 42 B

Offsets from the end of a favourite handle's four `CString` values in a file whose `swVersion` is below 5000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/favhandle.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `head` | `bytes[8]` | little | spec | The run opens with u32 `0` and i32 `-1` · value `[0, 0, 0, 0, 255, 255, 255, 255]` |
| 38 | 4 | `flag` | `u32` | little | spec | a run of bytes and the flag word |

Unstated regions:

- `8..38` (30 B): The rule reads no field of the run after its head.

## `favourite_flag_lead_before_6000`

Spec §Dimension display objects · layout: byte offsets · size: 44 B

Offsets from the end of a favourite handle's four `CString` values in a file whose `swVersion` is 5000 or above and below 6000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/favhandle.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `head` | `bytes[8]` | little | spec | The run opens with u32 `0` and i32 `-1` · value `[0, 0, 0, 0, 255, 255, 255, 255]` |
| 40 | 4 | `flag` | `u32` | little | spec | a run of bytes and the flag word |

Unstated regions:

- `8..40` (32 B): The rule reads no field of the run after its head.

## `favourite_flag_lead_before_7000`

Spec §Dimension display objects · layout: byte offsets · size: 72 B

Offsets from the end of a favourite handle's four `CString` values in a file whose `swVersion` is 6000 or above and below 7000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/favhandle.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `head` | `bytes[8]` | little | spec | The run opens with u32 `0` and i32 `-1` · value `[0, 0, 0, 0, 255, 255, 255, 255]` |
| 68 | 4 | `flag` | `u32` | little | spec | a run of bytes and the flag word |

Unstated regions:

- `8..68` (60 B): The rule reads no field of the run after its head.

## `display_object_string_before_7000`

Spec §Dimension display objects · layout: byte offsets · size: 82 B

Offsets from the end of a display-dimension object's identifiers in a file whose `swVersion` is below 7000, up to the marker of its `CString`.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 79 | 3 | `string_mark` | `bytes[3]` | little | spec | below 7000 after 79 bytes · value `[255, 254, 255]` |

Unstated regions:

- `0..79` (79 B): The rule reads no field of the gap.

## `dimension_handle_end_before_5000`

Spec §Dimension display objects · layout: byte offsets · size: 7 B

The zero byte, i32 `-1` and zero bytes that end a dimension handle in a file whose `swVersion` is below 5000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `zero` | `u8` | little | spec | a zero byte, little-endian i32 `-1` and six zero bytes · value `0` |
| 1 | 4 | `minus_one` | `bytes[4]` | little | spec | a zero byte, little-endian i32 `-1` and six zero bytes · value `[255, 255, 255, 255]` |
| 5 | 2 | `zeros` | `bytes[2]` | little | spec | writes two zero bytes after the i32 `-1` in place of the six · value `[0, 0]` |

## `ent_handle_body_before_7000`

Spec §Sketch objects · layout: byte offsets · size: 10 B

The body of an `sgEntHandle` after its class in a file whose `swVersion` is below 7000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `slot` | `u16` | little | spec | An `sgEntHandle` writes a little-endian u16, two little-endian u32 |
| 2 | 4 | `first_word` | `u32` | little | spec | two little-endian u32 |
| 6 | 4 | `second_word` | `u32` | little | spec | two little-endian u32 |

## `bbox_component_body_continuation`

Spec §Extrusion feature objects · layout: ordered slots (no stated byte offsets) · size: not stated

The selection role of the continuation is EV-106.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `box_close` | `u32` | little | spec | A component-body continuation closes the box · value `1` |
| 1 | `body_count` | `u16` | little | spec | A component-body continuation closes the box |
| 2 | `bodies` | `array` | little | spec | body_count moCompSolidBody_c objects. |
| 3 | `identifier_count` | `u32` | little | spec | A component-body continuation closes the box |
| 4 | `identifiers` | `array` | little | spec | identifier_count u32 identifiers. |
| 5 | `words` | `u32[4]` | little | spec | A component-body continuation closes the box |

## `split_body_single_input_head`

Spec §2.3 · layout: byte offsets · size: 66 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/split_body.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `prefix` | `bytes[12]` | little | spec | The `moSplitBody_c` single-input head · value `[0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0]` |
| 12 | 2 | `input_object` | `u16` | little | spec | The `moSplitBody_c` single-input head |
| 14 | 10 | `middle` | `bytes[10]` | little | spec | The `moSplitBody_c` single-input head · value `[0, 0, 0, 0, 0, 0, 1, 0, 0, 0]` |
| 24 | 4 | `m_value` | `u32` | little | spec | The `moSplitBody_c` single-input head |
| 28 | 16 | `suffix` | `bytes[16]` | little | spec | The `moSplitBody_c` single-input head · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0]` |
| 44 | 18 | `state` | `bytes[18]` | little | spec | The `moSplitBody_c` single-input head |
| 62 | 4 | `end_word` | `u32` | little | spec | The `moSplitBody_c` single-input head · value `1` |

## `component_mirror_plane`

Spec §11.7 · layout: byte offsets · size: 153 B

The form with the flag 1.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/mirror.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `point` | `f64[3]` | little | spec | a point (three f64) |
| 24 | 24 | `normal` | `f64[3]` | little | spec | a unit normal (three f64) |
| 48 | 1 | `flag` | `u8` | n/a | spec | a flag byte |
| 49 | 72 | `rotation` | `f64[9]` | little | spec | three rows of a rotation (nine f64) |
| 121 | 24 | `translation` | `f64[3]` | little | spec | a translation (three f64) |
| 145 | 8 | `scale` | `f64` | little | spec | a frame, and f64 `1` |

## `sketch_block_instance`

Spec §2 · layout: byte offsets · size: 256 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/reference_geometry.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 48 | 8 | `unit` | `f64` | little | spec | f64 `1` at marker +48 |
| 56 | 8 | `zero` | `bytes[8]` | little | spec | eight zero bytes at marker +56 |
| 64 | 72 | `axes` | `f64[9]` | little | spec | Nine f64 values at marker +64 |
| 136 | 4 | `identity` | `u32` | little | spec | The u32 at marker +136 |
| 140 | 4 | `padding` | `bytes[4]` | little | spec | the four bytes at marker +140 are padding with no defined value |
| 144 | 24 | `origin` | `f64[3]` | little | spec | Three f64 values at marker +144 |
| 168 | 8 | `scale` | `f64` | little | spec | The f64 at marker +168 |
| 176 | 8 | `mirror` | `u64` | little | spec | The u64 at marker +176 |
| 184 | 24 | `centre` | `f64[3]` | little | spec | Three f64 triples at marker +184, +208, and +232 |
| 208 | 24 | `maximum` | `f64[3]` | little | spec | Three f64 triples at marker +184, +208, and +232 |
| 232 | 24 | `minimum` | `f64[3]` | little | spec | Three f64 triples at marker +184, +208, and +232 |

Unstated regions:

- `0..48` (48 B): Sketch-marker prefix and header.

## `sheet_metal_allowance_form`

Spec §Extrusion feature objects · layout: byte offsets · size: 5 B

Complete allowance form after the bend-table Unicode CString.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `form` | `bytes[5]` | n/a | spec | K-factor form; other forms retain the native allowance. |

## `sheet_metal_template_thickness_cells`

Spec §Extrusion feature objects · layout: byte offsets · size: 202 B

The value cells of a sheet-metal template's thickness dimension object, from the first cell.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/template_dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `cell_first` | `f64` | little | spec | Thickness in metres. |
| 24 | 8 | `cell_second` | `f64` | little | spec | Thickness in metres. |
| 170 | 8 | `cell_third` | `f64` | little | spec | Thickness in metres. |
| 194 | 8 | `cell_fourth` | `f64` | little | spec | Thickness in metres. |

Unstated regions:

- `8..24` (16 B): The specification states no field between the first and second cell.
- `32..170` (138 B): The specification states no field between the second and third cell.
- `178..194` (16 B): The specification states no field between the third and fourth cell.

## `sheet_metal_base_flange_closing_block`

Spec §Extrusion feature objects · layout: byte offsets · size: 55 B

The last block of a sheet-metal base flange object; the next object follows it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/base_flanges.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_flag` | `u32` | little | spec | Equals the second flag, except that it is 0 where the second flag is 1. |
| 4 | 4 | `side_flag` | `u32` | little | spec | 1 places the thickness along the profile's oriented normal; 0 places it against the normal. |
| 8 | 4 | `one_first` | `u32` | little | spec | The other two words are · value `1` |
| 12 | 4 | `one_second` | `u32` | little | spec | 1, or 0x101 where its second byte is a flag. |
| 16 | 5 | `zero_run` | `bytes[5]` | little | spec | words, five zero bytes, an f64, a u16 `0`, an f64 and sixteen zero bytes · value `[0, 0, 0, 0, 0]` |
| 21 | 8 | `first_gap` | `f64` | little | spec | words, five zero bytes, an f64, a u16 `0`, an f64 and sixteen zero bytes |
| 29 | 2 | `gap_separator` | `bytes[2]` | little | spec | words, five zero bytes, an f64, a u16 `0`, an f64 and sixteen zero bytes · value `[0, 0]` |
| 31 | 8 | `second_gap` | `f64` | little | spec | words, five zero bytes, an f64, a u16 `0`, an f64 and sixteen zero bytes |
| 39 | 16 | `closing_zeros` | `bytes[16]` | little | spec | words, five zero bytes, an f64, a u16 `0`, an f64 and sixteen zero bytes · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `sheet_metal_edge_flange_bend_block`

Spec §Extrusion feature objects · layout: byte offsets · size: 68 B

The bend block of a sheet-metal edge flange, from its f64 angle to its height-datum word.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/edge_flanges.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `angle` | `f64` | little | spec | Radians. |
| 8 | 8 | `relief_ratio` | `f64` | little | spec | an f64 relief ratio, two f64 lengths in metres |
| 16 | 8 | `first_length` | `f64` | little | spec | Metres. Equal to the second length where the first flag is 1. |
| 24 | 8 | `radius` | `f64` | little | spec | Metres. |
| 32 | 4 | `first_flag` | `u32` | little | spec | The word at +32 is `0` or `1` |
| 36 | 4 | `second_flag` | `u32` | little | spec | Its meaning is open (DR-1172). |
| 40 | 4 | `bend_position` | `u32` | little | spec | 1 is material inside the plane of the edge, 2 is material outside it, 3 is a bend that starts at the edge, 6 is the outer sharp at the edge. |
| 48 | 16 | `zero_words` | `bytes[16]` | little | spec | the four words from +48 are `0` |
| 64 | 4 | `height_datum` | `u32` | little | spec | 1 measures from the intersection of the outer faces, 0 from the intersection of the inner faces. |

Unstated regions:

- `44..48` (4 B): A u32 word of `0`, `1` or `2` whose meaning is open (DR-1172).

## `sheet_metal_edge_flange_pick_points`

Spec §Extrusion feature objects · layout: byte offsets · size: 72 B

The three points of the edge record of a sheet-metal edge flange, from +76 of the class declaration of its linear edge geometry.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/edge_flanges.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `first_face_x` | `f64` | little | spec | Metres. |
| 8 | 8 | `first_face_y` | `f64` | little | spec | Metres. |
| 16 | 8 | `first_face_z` | `f64` | little | spec | Metres. |
| 24 | 8 | `second_face_x` | `f64` | little | spec | Metres. |
| 32 | 8 | `second_face_y` | `f64` | little | spec | Metres. |
| 40 | 8 | `second_face_z` | `f64` | little | spec | Metres. |
| 48 | 8 | `edge_x` | `f64` | little | spec | Metres. |
| 56 | 8 | `edge_y` | `f64` | little | spec | Metres. |
| 64 | 8 | `edge_z` | `f64` | little | spec | Metres. |

## `extrusion_drafted_compact_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 32 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/extrusion_block.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 20 | `leading_zeros` | `bytes[20]` | little | spec | 20 zero bytes, a little-endian u32 flag `1`, and eight zero bytes |
| 20 | 4 | `flag` | `u32` | little | spec | 20 zero bytes, a little-endian u32 flag `1`, and eight zero bytes · value `1` |
| 24 | 8 | `trailing_zeros` | `bytes[8]` | little | spec | 20 zero bytes, a little-endian u32 flag `1`, and eight zero bytes |

## `circular_identity_short_tail`

Spec §2.3 · layout: byte offsets · size: 6 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/idrep.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `instance` | `u32` | little | spec | little-endian u32 instance number and u16 zero |
| 4 | 2 | `zero` | `u16` | little | spec | little-endian u32 instance number and u16 zero · value `0` |

## `referenced_sketch_chain_words`

Spec §Extrusion feature objects · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first` | `u32` | little | spec | two equal little-endian u32 words |
| 4 | 4 | `second` | `u32` | little | spec | two equal little-endian u32 words |

## `pattern_body_identifier_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 13 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word` | `u32` | little | spec | a u32 word (`0xffffffff`, `0` or another value) |
| 4 | 8 | `zeros` | `bytes[8]` | little | spec | eight zero bytes, and one native byte |
| 12 | 1 | `native_byte` | `u8` | little | spec | one native byte |

## `dimension_handle_sentinel`

Spec §Dimension display objects · layout: byte offsets · size: 11 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `zero` | `u8` | little | spec | ends with a zero byte, little-endian i32 `-1` and six zero bytes |
| 1 | 4 | `sentinel` | `i32` | little | spec | little-endian i32 `-1` and six zero bytes |
| 5 | 6 | `zeros` | `bytes[6]` | little | spec | six zero bytes |

## `circular_axis_end`

Spec §Extrusion feature objects · layout: byte offsets · size: 2 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `zero` | `u8` | — | spec | the tail's zero byte |
| 1 | 1 | `flag` | `u8` | — | spec | its separate flag byte (`0` or `1`) |

## `circular_body_end_head`

Spec §Extrusion feature objects · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `marker` | `bytes[8]` | little | spec | existing eight-byte circular end marker |
| 8 | 4 | `row_count` | `u32` | little | spec | a little-endian u32 row count |

## `sheet_metal_convert_parameters_head`

Spec §Extrusion feature objects · layout: byte offsets · size: 103 B

The head of the parameters of a Convert to Sheet Metal, from the end of the `moCompSheetmetalFeat_c` declaration to its list of object references.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/conversions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 101 | 2 | `bend_reference_count` | `u16` | little | spec | at +101, a u16 count of object references |

Unstated regions:

- `0..101` (101 B): The component of the feature (93 bytes) and eight bytes whose role the specification does not state.

## `context_form_a_tail`

Spec §In-context references · layout: byte offsets · size: 20 B

The tail after the sixteen `ff` bytes of a form A context component, in a file of `swVersion` other than 11000 and 12000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/ctx.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 20 | `bytes` | `bytes[20]` | little | spec | 20 bytes in other files |

## `context_form_a_tail_short`

Spec §In-context references · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/ctx.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `zeros` | `bytes[8]` | little | spec | The form A tail is eight zero bytes in a file of `swVersion` 11000 |

## `context_form_a_tail_middle`

Spec §In-context references · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/ctx.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `zeros` | `bytes[16]` | little | spec | sixteen zero bytes in a file of `swVersion` 12000 |

## `context_old_lead`

Spec §In-context references · layout: byte offsets · size: 25 B

The lead of a form A context component that holds its referenced entity in place, in a file of `swVersion` below 11000; the entity's object follows it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/ctx.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zeros` | `bytes[4]` | little | spec | four zero bytes, u32 `1`, four zero bytes, u32 `0` or `1` and nine zero bytes |
| 4 | 4 | `one` | `u32` | little | spec | four zero bytes, u32 `1`, four zero bytes, u32 `0` or `1` and nine zero bytes · value `1` |
| 8 | 4 | `zeros_after_one` | `bytes[4]` | little | spec | four zero bytes, u32 `1`, four zero bytes, u32 `0` or `1` and nine zero bytes |
| 12 | 4 | `flag` | `u32` | little | spec | four zero bytes, u32 `1`, four zero bytes, u32 `0` or `1` and nine zero bytes |
| 16 | 9 | `tail` | `bytes[9]` | little | spec | four zero bytes, u32 `1`, four zero bytes, u32 `0` or `1` and nine zero bytes |

## `edge_context_lead`

Spec §In-context references · layout: byte offsets · size: 64 B

The zero bytes between an edge component whose context component holds the edge in place and its owner's next context component, in a file of `swVersion` 10000 or later.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/ctx.rs`
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 64 | `zeros` | `bytes[64]` | little | spec | an edge context lead of 64 zero bytes |

## `edge_context_lead_narrow`

Spec §In-context references · layout: byte offsets · size: 60 B

The edge context lead in a file of `swVersion` below 10000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/ctx.rs`
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 60 | `zeros` | `bytes[60]` | little | spec | (60 in a file of `swVersion` below 10000) |

## `context_vertex_name_tail`

Spec §In-context references · layout: byte offsets · size: 22 B

From the last of a form B context component's six u32 to the name of the in-context vertex that holds it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | its six u32 end with the handle block's version |
| 4 | 18 | `zeros` | `bytes[18]` | little | spec | eighteen zero bytes and the name follow it |

## `named_two_word_sketch_handle`

Spec §Sketch objects · layout: byte offsets · size: 54 B

The named handle block with two words in place of its sentinels; the name follows it. Below `swVersion` 10000 the block lacks its first four bytes.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 20 | 4 | `first_word` | `u32` | little | spec | Two other little-endian u32 can stand in place of the two i32 `-12345` of a named block |
| 24 | 4 | `second_word` | `u32` | little | spec | Two other little-endian u32 can stand in place of the two i32 `-12345` of a named block |
| 28 | 4 | `reserved` | `u32` | little | spec | two little-endian i32 `-12345`, u32 `0`, a version word and eighteen zero bytes · value `0` |
| 32 | 4 | `version` | `u32` | little | spec | when its version word is a multiple of 100 from 3000 |
| 36 | 18 | `tail` | `bytes[18]` | little | spec | two little-endian i32 `-12345`, u32 `0`, a version word and eighteen zero bytes |

Unstated regions:

- `0..20` (20 B): Native handle fields.

## `face_support_two_sentinel`

Spec §Extrusion feature objects · layout: byte offsets · size: 40 B

The face form of the in-context support sequence with two i32 `-12345`, from the end of its gap to its tail zero bytes.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `lead` | `bytes[8]` | little | spec | the two-sentinel face form writes eight zero bytes, a little-endian u32, twelve bytes |
| 8 | 4 | `word` | `u32` | little | spec | the two-sentinel face form writes eight zero bytes, a little-endian u32, twelve bytes |
| 12 | 12 | `frame` | `bytes[12]` | little | spec | twelve bytes (zero bytes, or four zero bytes, i32 `-1` and four zero bytes) |
| 24 | 4 | `first_sentinel` | `i32` | little | spec | the two i32 `-12345`, four zero bytes, the version word and eight or twelve zero bytes · value `-12345` |
| 28 | 4 | `second_sentinel` | `i32` | little | spec | the two i32 `-12345`, four zero bytes, the version word and eight or twelve zero bytes · value `-12345` |
| 32 | 4 | `reserved` | `u32` | little | spec | the two i32 `-12345`, four zero bytes, the version word and eight or twelve zero bytes · value `0` |
| 36 | 4 | `version` | `u32` | little | spec | the two i32 `-12345`, four zero bytes, the version word and eight or twelve zero bytes |

## `face_support_two_sentinel_narrow`

Spec §Extrusion feature objects · layout: byte offsets · size: 36 B

The two-sentinel face form in a file of `swVersion` below 10000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead` | `bytes[4]` | little | spec | the two-sentinel face form writes four zero bytes in place of the eight before its u32 |
| 4 | 4 | `word` | `u32` | little | spec | the two-sentinel face form writes eight zero bytes, a little-endian u32, twelve bytes |
| 8 | 12 | `frame` | `bytes[12]` | little | spec | twelve bytes (zero bytes, or four zero bytes, i32 `-1` and four zero bytes) |
| 20 | 4 | `first_sentinel` | `i32` | little | spec | the two i32 `-12345`, four zero bytes, the version word and eight or twelve zero bytes · value `-12345` |
| 24 | 4 | `second_sentinel` | `i32` | little | spec | the two i32 `-12345`, four zero bytes, the version word and eight or twelve zero bytes · value `-12345` |
| 28 | 4 | `reserved` | `u32` | little | spec | the two i32 `-12345`, four zero bytes, the version word and eight or twelve zero bytes · value `0` |
| 32 | 4 | `version` | `u32` | little | spec | its version word can be a multiple of 100 from 3000 |

## `up_to_surface_short_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 75 B

The bytes a swVersion 9000 up-to-surface end writes after its face references, before its moFromEndSpec_c object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/endspec.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_identifier` | `u32` | little | spec | the target's two little-endian u32 identifiers |
| 4 | 4 | `second_identifier` | `u32` | little | spec | the target's two little-endian u32 identifiers |
| 8 | 3 | `lead` | `bytes[3]` | little | spec | the 67-byte remainder of the extrusion's block: `01 00 00` · value `[1, 0, 0]` |
| 11 | 8 | `surface_offset` | `f64` | little | spec | `01 00 00`, the f64 offset, 48 zero bytes |
| 19 | 48 | `zeros` | `bytes[48]` | little | spec | the f64 offset, 48 zero bytes |
| 67 | 4 | `flag` | `u32` | little | spec | 48 zero bytes, u32 `0` or `1` and four zero bytes |
| 71 | 4 | `trailing_zeros` | `bytes[4]` | little | spec | u32 `0` or `1` and four zero bytes |

## `favourite_drafted_block_lead`

Spec §Dimension display objects · layout: byte offsets · size: 52 B

The tail of a swVersion 9000 favourite handle before a drafted extrusion block, with the block's first eight bytes.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/favhandle.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `flag` | `u32` | little | spec | a zero flag word, 36 zero bytes and a little-endian u32 of any value · value `0` |
| 4 | 36 | `zeros` | `bytes[36]` | little | spec | a zero flag word, 36 zero bytes and a little-endian u32 of any value |
| 40 | 4 | `word` | `u32` | little | spec | a zero flag word, 36 zero bytes and a little-endian u32 of any value |
| 44 | 8 | `block_lead` | `bytes[8]` | little | spec | whose lead `00 00 01 00 00 01 00 00` follows them · value `[0, 0, 1, 0, 0, 1, 0, 0]` |

## `hole_instance_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 52 B

The bytes after a Hole Wizard data record's instance table, before its CString.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/hole_data.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zeros_lead` | `bytes[4]` | little | spec | four zero bytes |
| 4 | 4 | `first_flag` | `u32` | little | spec | a little-endian u32 flag that is `0` or `1` (open item EV-150) |
| 8 | 40 | `zeros` | `bytes[40]` | little | spec | 40 zero bytes |
| 48 | 4 | `flag` | `u32` | little | spec | a little-endian u32 that is `0` or `1` (open item EV-150) |

## `extrusion_drafted_second_slot_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 28 B

The bytes of a swVersion 9000 drafted block after a second display object, before its moFromEndSpec_c object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/extrusion_block.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 20 | `leading_zeros` | `bytes[20]` | little | spec | 20 zero bytes, a little-endian u32 flag `1`, and four zero bytes |
| 20 | 4 | `flag` | `u32` | little | spec | 20 zero bytes, a little-endian u32 flag `1`, and four zero bytes · value `1` |
| 24 | 4 | `trailing_zeros` | `bytes[4]` | little | spec | 20 zero bytes, a little-endian u32 flag `1`, and four zero bytes |

## `hole_wizard_face_form_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 4 B

The u32 before the face reference of a Hole Wizard data record's face form.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/hole_data.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `flag` | `u32` | little | spec | a little-endian u32 (from `0` to `9`), a `moSingleFaceRef_w` object and its in-context support |

## `fillet_entry_tail_before_10000`

Spec §In-context references · layout: byte offsets · size: 58 B

The bytes after the moCompEdge_c of a fillet's radius entry in a file of swVersion 6000 to 9000, and in some files of swVersion 5000.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/fillet_tail.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 58 | `zeros` | `bytes[58]` | little | spec | is followed by 58 zero bytes in place of its 62-byte tail |

## `variable_fillet_lists_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 7 B

The bytes between the dimension lists of a variable fillet and its edge lists.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/variable_fillet.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `zero` | `u8` | little | spec | seven bytes (a zero byte, a flag byte that is `0` or `1` |
| 1 | 1 | `flag` | `u8` | little | spec | a flag byte that is `0` or `1` |
| 2 | 4 | `word` | `u32` | little | spec | a little-endian u32 that is `0` or `1`, and a zero byte |
| 6 | 1 | `close` | `u8` | little | spec | a little-endian u32 that is `0` or `1`, and a zero byte |

## `fillet_end_block_before_10000`

Spec §In-context references · layout: byte offsets · size: 35 B

A fillet's end block in a file of swVersion 7000 to 9000; a file of swVersion 6000, and some files of swVersion 5000, write its first 26 bytes.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/fillet_tail.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead` | `u32` | little | spec | u32 `6`, u16 `0`, five little-endian u32 (the first `0x5230`) · value `6` |
| 4 | 2 | `pad` | `u16` | little | spec | u32 `6`, u16 `0`, five little-endian u32 (the first `0x5230`) · value `0` |
| 6 | 4 | `first_word` | `u32` | little | spec | five little-endian u32 (the first `0x5230`) · value `21040` |
| 10 | 4 | `second_word` | `u32` | little | spec | five little-endian u32 (the first `0x5230`) |
| 14 | 4 | `third_word` | `u32` | little | spec | the third to fifth u32 are `0x5b2d`, `0x58b7` and `0x59d1` · value `23341` |
| 18 | 4 | `fourth_word` | `u32` | little | spec | the third to fifth u32 are `0x5b2d`, `0x58b7` and `0x59d1` · value `22711` |
| 22 | 4 | `fifth_word` | `u32` | little | spec | the third to fifth u32 are `0x5b2d`, `0x58b7` and `0x59d1` · value `22993` |
| 26 | 5 | `zeros` | `bytes[5]` | little | spec | five zero bytes, a byte `0` or `1` and three zero bytes |
| 31 | 1 | `byte` | `u8` | little | spec | five zero bytes, a byte `0` or `1` and three zero bytes |
| 32 | 3 | `trailing_zeros` | `bytes[3]` | little | spec | five zero bytes, a byte `0` or `1` and three zero bytes |

## `fillet_stream_end_zeros`

Spec §In-context references · layout: byte offsets · size: 22 B

The zero bytes that end a stream in place of a fillet's end block, in a file of swVersion 16000 or later.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/fillet_tail.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 22 | `zeros` | `bytes[22]` | little | spec | can write 22 zero bytes, the last bytes of the stream |

## `fillet_zero_block_before_6000`

Spec §In-context references · layout: byte offsets · size: 42 B

The zero block that a fillet of a file below swVersion 6000 writes in place of its end block, before the next object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `lead` | `bytes[5]` | little | spec | five zero bytes, a little-endian u32 twice and twenty-nine zero bytes before the next object |
| 5 | 4 | `first_word` | `u32` | little | spec | a little-endian u32 twice |
| 9 | 4 | `second_word` | `u32` | little | spec | a little-endian u32 twice |
| 13 | 29 | `zeros` | `bytes[29]` | little | spec | twenty-nine zero bytes before the next object |

Cross-checked against code:

- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs` — The zero block's trailing zero bytes start at the record's zero field.
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs` — The two u32 of the zero block are equal.

## `chamfer_surface_identity_lead`

Spec §Extrusion feature objects · layout: byte offsets · size: 66 B

The lead of a chamfer's surface-identity tail, and the count of identity reps that follows its zero run. The identity reps start at +66.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/chamfer.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_word` | `u32` | little | spec | a little-endian u32, u32 `1`, the same u32 again |
| 4 | 4 | `one` | `u32` | little | spec | a little-endian u32, u32 `1`, the same u32 again · value `1` |
| 8 | 4 | `second_word` | `u32` | little | spec | a little-endian u32, u32 `1`, the same u32 again |
| 12 | 50 | `zero_run` | `bytes[50]` | little | spec | fifty zero bytes at +12 |
| 62 | 4 | `rep_count` | `u32` | little | spec | the count of identity reps at +62 |

## `feature_object_block_tail_words`

Spec §2.3 · layout: byte offsets · size: 8 B

The two u32 that a feature-object block's tail can hold after its fixed 60 bytes: a block that holds the first ends at tail +64 and one that holds both ends at tail +68.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word_60` | `u32` | little | spec | \| +60 \| optional little-endian u32 \| |
| 4 | 4 | `word_64` | `u32` | little | spec | \| +64 \| optional little-endian u32 \| |

Cross-checked against code:

- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs` — A file from the named-string version ends the block one trailing word after its fixed 60 bytes.

## `folder_block_own_word`

Spec §2.3 · layout: byte offsets · size: 4 B

The u32 `0` that a folder class writes after its block tail, before its own bytes, in a file whose `swVersion` is 11000 or above.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word` | `u32` | little | spec | writes it in every folder class, at the end of the tail and before the folder's own bytes · value `0` |

Cross-checked against code:

- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs` — A file from `swVersion` 11000 writes the folder's u32 `0`.

## `sketch_feature_own_zeros`

Spec §2.3 · layout: byte offsets · size: 10 B

The ten zero bytes that a `moProfileFeature_c` or `mo3DProfileFeature_c` sketch feature writes after its feature-object block, before its `sgSketch` object.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 10 | `zeros` | `bytes[10]` | little | spec | writes ten zero bytes of its own, then its `sgSketch` object |

## `body_folder_own_zeros_before_10000`

Spec §2.3 · layout: byte offsets · size: 10 B

The zero lead that a body folder writes after its feature-object block in a file whose `swVersion` is below 10000, before the reference or the object that follows it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 10 | `zeros` | `bytes[10]` | little | spec | the twelve zero bytes of a body folder (ten below 10000) |

## `body_folder_own_zeros`

Spec §2.3 · layout: byte offsets · size: 12 B

The zero lead that a body folder writes after its feature-object block from `swVersion` 10000: the ten zero bytes of `body_folder_own_zeros_before_10000` and two further zero bytes, before the reference or the object that follows it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `zeros` | `bytes[12]` | little | derived | The ten zero bytes of a file below `swVersion` 10000 and two further zero bytes. |

## `selection_set_folder_own_bytes`

Spec §2.3 · layout: byte offsets · size: 6 B

The own bytes of a `moSelectionSetFolder_c` after its block tail, before the next object. A file from `swVersion` 11000 writes the folder's u32 `0` before them (`folder_block_own_word`).

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `count` | `u16` | little | spec | confirms the end with its own bytes, u16 `0` and u32 `1` · value `0` |
| 2 | 4 | `one` | `u32` | little | spec | u16 `0` and u32 `1`, and the next object after them · value `1` |

## `fillet_own_bytes`

Spec §2.3 · layout: byte offsets · size: 58 B

The first table of the own bytes that a fillet or a chamfer writes at the end of its feature-object block. The u32 at +58 follows the table only when the count at +14 is not zero, and the second table then starts after it; without it the second table starts at +58.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 14 | `zero_lead` | `bytes[14]` | little | spec | \| +0 \| fourteen zero bytes \| |
| 14 | 2 | `identity_count` | `u16` | little | spec | \| +14 \| little-endian u16 *k* \| |
| 16 | 4 | `count_gap` | `bytes[4]` | little | spec | \| +16 \| four zero bytes \| |
| 20 | 4 | `kind` | `u32` | little | spec | \| +20 \| little-endian u32, `3` in a fillet and `0` in a chamfer \| |
| 24 | 10 | `kind_gap` | `bytes[10]` | little | spec | \| +24 \| ten zero bytes \| |
| 34 | 4 | `one_34` | `u32` | little | spec | \| +34 \| little-endian u32 `1` \| · value `1` |
| 38 | 16 | `one_gap` | `bytes[16]` | little | spec | \| +38 \| sixteen zero bytes \| |
| 54 | 4 | `one_54` | `u32` | little | spec | \| +54 \| little-endian u32 `1` \| · value `1` |

## `fillet_own_tail`

Spec §2.3 · layout: byte offsets · size: 68 B

The second table of a fillet's own bytes, at the offsets that the specification gives from the end of the u32 at +54, or of the u32 at +58 when the count at +14 of `fillet_own_bytes` is not zero. The next object opens at the end of the table.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `count` | `u16` | little | spec | \| +0 \| little-endian u16 `0` \| · value `0` |
| 2 | 4 | `word` | `u32` | little | spec | \| +2 \| little-endian u32 \| |
| 6 | 4 | `flag` | `u32` | little | spec | \| +6 \| little-endian u32, `0` or `1` \| |
| 10 | 4 | `value` | `u32` | little | spec | \| +10 \| little-endian u32 \| |
| 14 | 16 | `gap` | `bytes[16]` | little | spec | \| +14 \| sixteen zero bytes \| |
| 30 | 4 | `word_30` | `u32` | little | spec | \| +30 \| little-endian u32 \| |
| 34 | 30 | `gap_30` | `bytes[30]` | little | spec | \| +34 \| thirty zero bytes \| |
| 64 | 4 | `last` | `u32` | little | spec | \| +64 \| little-endian u32 \| |

Cross-checked against code:

- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs` — The second table starts after the first table and the u32 that a nonzero count adds.
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/own_bytes.rs` — The next object opens at the end of the second table, which places the end of the block tail.

## `sketch_pattern_reference_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 54 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/patterns/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `zero_prefix` | `bytes[12]` | little | spec | A sketch-pattern reference tail stores twelve zero bytes, a u32 kind, a zero u16, three f64 coordinates in metres and twelve zero bytes. |
| 12 | 4 | `kind` | `u32` | little | spec | A sketch-pattern reference tail stores twelve zero bytes, a u32 kind, a zero u16, three f64 coordinates in metres and twelve zero bytes. |
| 16 | 2 | `separator` | `u16` | little | spec | A sketch-pattern reference tail stores twelve zero bytes, a u32 kind, a zero u16, three f64 coordinates in metres and twelve zero bytes. |
| 18 | 24 | `point` | `f64[3]` | little | spec | A sketch-pattern reference tail stores twelve zero bytes, a u32 kind, a zero u16, three f64 coordinates in metres and twelve zero bytes. |
| 42 | 12 | `zero_tail` | `bytes[12]` | little | spec | A sketch-pattern reference tail stores twelve zero bytes, a u32 kind, a zero u16, three f64 coordinates in metres and twelve zero bytes. |

## `sketch_pattern_signed_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 58 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/patterns/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `zero_prefix` | `bytes[12]` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. |
| 12 | 4 | `minus_one` | `bytes[4]` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. · value `[255, 255, 255, 255]` |
| 16 | 4 | `kind` | `u32` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. |
| 20 | 2 | `separator` | `u16` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. |
| 22 | 8 | `x` | `f64` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. |
| 30 | 8 | `y` | `f64` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. |
| 38 | 8 | `z` | `f64` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. |
| 46 | 12 | `zero_tail` | `bytes[12]` | little | spec | After a component with three handles, i32 `-1` stands between the twelve zero bytes and the kind. |

## `three_sentinel_box_block`

Spec §In-context references · layout: byte offsets · size: 64 B

The handle block of a face or an edge, from its run of i32 `-12345`, with the face's box after it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `sentinels` | `bytes[12]` | little | spec | three i32 `-12345`, u32 `0`, the version and twelve zero bytes · value `[199, 207, 255, 255, 199, 207, 255, 255, 199, 207, 255, 255]` |
| 12 | 4 | `zero` | `u32` | little | spec | three i32 `-12345`, u32 `0`, the version and twelve zero bytes · value `0` |
| 16 | 4 | `version` | `u32` | little | spec | three i32 `-12345`, u32 `0`, the version and twelve zero bytes |
| 20 | 12 | `zeros` | `bytes[12]` | little | spec | three i32 `-12345`, u32 `0`, the version and twelve zero bytes |
| 32 | 32 | `box` | `f64[4]` | little | spec | The box of a face that a sketch entity takes from another feature |

## `macro_curve_component_tail`

Spec §2.3 · layout: byte offsets · size: 15 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/macrofeature.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `flag` | `u8` | little | spec | a flag byte, two i32 `-1` and six zero bytes |
| 1 | 8 | `minus_ones` | `bytes[8]` | little | spec | a flag byte, two i32 `-1` and six zero bytes · value `[255, 255, 255, 255, 255, 255, 255, 255]` |
| 9 | 6 | `zeros` | `bytes[6]` | little | spec | a flag byte, two i32 `-1` and six zero bytes |

## `macro_mesh_vertex`

Spec §2.3 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/macro_meshes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | A vertex record is a little-endian u32 `3` and three little-endian f64, the coordinates in metres in the space of the model · value `3` |
| 4 | 24 | `coordinates` | `f64[3]` | little | spec | A vertex record is a little-endian u32 `3` and three little-endian f64, the coordinates in metres in the space of the model |

## `macro_mesh_face`

Spec §2.3 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/resolved_features/macro_meshes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | A triangle record is a little-endian u32 `3` and three little-endian u32, the zero-based positions of its vertices · value `3` |
| 4 | 12 | `vertices` | `u32[3]` | little | spec | A triangle record is a little-endian u32 `3` and three little-endian u32, the zero-based positions of its vertices |

## `held_line`

Spec §Extrusion feature objects · layout: byte offsets · size: 100 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/reader.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `run` | `bytes[12]` | little | spec | The block writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes and the line · value `[199, 207, 255, 255, 199, 207, 255, 255, 199, 207, 255, 255]` |
| 12 | 4 | `zero` | `u32` | little | spec | The block writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes and the line |
| 16 | 4 | `version` | `u32` | little | spec | The block writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes and the line |
| 20 | 12 | `zeros` | `bytes[12]` | little | spec | The block writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes and the line |
| 32 | 4 | `minus_one` | `bytes[4]` | little | spec | The block writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes and the line · value `[255, 255, 255, 255]` |
| 36 | 8 | `tail_zeros` | `bytes[8]` | little | spec | The block writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes and the line |
| 44 | 56 | `line` | `f64[7]` | little | spec | The block writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1`, eight zero bytes and the line |

## `held_line_short`

Spec §Extrusion feature objects · layout: byte offsets · size: 96 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/reader.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `run` | `bytes[12]` | little | spec | A short form writes twenty zero bytes after the version and then the line |
| 12 | 4 | `zero` | `u32` | little | spec | A short form writes twenty zero bytes after the version and then the line |
| 16 | 4 | `version` | `u32` | little | spec | A short form writes twenty zero bytes after the version and then the line |
| 20 | 20 | `zeros` | `bytes[20]` | little | spec | A short form writes twenty zero bytes after the version and then the line |
| 40 | 56 | `line` | `f64[7]` | little | spec | A short form writes twenty zero bytes after the version and then the line |

## `held_line_old`

Spec §Extrusion feature objects · layout: byte offsets · size: 88 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/reader.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `run` | `bytes[8]` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, sixteen zero bytes and the line · value `[199, 207, 255, 255, 199, 207, 255, 255]` |
| 8 | 4 | `zero` | `u32` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, sixteen zero bytes and the line |
| 12 | 4 | `version` | `u32` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, sixteen zero bytes and the line |
| 16 | 16 | `zeros` | `bytes[16]` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, sixteen zero bytes and the line |
| 32 | 56 | `line` | `f64[7]` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, sixteen zero bytes and the line |

## `flex_data`

Spec §2 · layout: byte offsets · size: 136 B

Offsets begin after the eight zero bytes of the last body of the moBendingData_c and a u16 0. Lengths use metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/flex.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | its origin, three f64 |
| 24 | 72 | `axes` | `f64[9]` | little | spec | the directions of three axes at +24 |
| 96 | 8 | `angle` | `f64` | little | spec | the angle in radians at +96 |
| 104 | 8 | `length` | `f64` | little | spec | the length between the trim planes at +104 |
| 112 | 4 | `kind` | `u32` | little | spec | a little-endian u32 kind at +112 |
| 116 | 8 | `below` | `f64` | little | spec | the distance from the origin back to the first trim plane at +116 |
| 124 | 8 | `above` | `f64` | little | spec | the distance from the origin on to the second one at +124 |
| 132 | 4 | `word` | `u32` | little | spec | u32 `1` at +132 · value `1` |

## `flex_tail`

Spec §2 · layout: byte offsets · size: 26 B

Offsets begin 26 bytes before the next feature object. Lengths use metres.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/flex.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `word` | `u32` | little | spec | u32 `1`, the two trims as signed f64 · value `1` |
| 4 | 16 | `trims` | `f64[2]` | little | spec | u32 `1`, the two trims as signed f64 |
| 20 | 4 | `last` | `u32` | little | spec | u32 `3` and u16 `0` · value `3` |
| 24 | 2 | `zero` | `bytes[2]` | little | spec | u32 `3` and u16 `0` · value `[0, 0]` |

## `listed_document_tail`

Spec §11.9 · layout: byte offsets · size: 27 B

Offsets are from the end of the document name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/documents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 24 | 3 | `configuration` | `bytes[3]` | little | spec | the configuration name (framed string) · value `[255, 254, 255]` |

Unstated regions:

- `0..24` (24 B): The spec gives no field here.

## `listed_document_end`

Spec §11.9 · layout: byte offsets · size: 12 B

Offsets are from the end of the configuration name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/documents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `number` | `u32` | little | spec | a u32 number, often `0xffffffff` |

Unstated regions:

- `4..12` (8 B): The spec gives no field here.

## `listed_root_tail`

Spec §11.9 · layout: byte offsets · size: 22 B

Offsets are from the end of the name of the assembly. The count is absent when the list flag is 0.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 7 | 1 | `form` | `u8` | little | spec | the form byte `40` or `c0` |
| 16 | 4 | `lists` | `u32` | little | spec | and the list flag |
| 20 | 2 | `count` | `u16` | little | spec | a u16 entry count |

Unstated regions:

- `0..7` (7 B): The spec gives no field here.
- `8..16` (8 B): The spec gives no field here.

## `listed_root_tail_short`

Spec §11.9 · layout: byte offsets · size: 18 B

Offsets are from the end of the name of the assembly. The count is absent when the list flag is 0.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 7 | 1 | `form` | `u8` | little | spec | the form byte `40` or `c0` |
| 12 | 4 | `lists` | `u32` | little | spec | and the list flag |
| 16 | 2 | `count` | `u16` | little | spec | a u16 entry count |

Unstated regions:

- `0..7` (7 B): The spec gives no field here.
- `8..12` (4 B): The spec gives no field here.

## `listed_entry_name_tail`

Spec §11.9 · layout: byte offsets · size: 41 B

Offsets are from the end of the name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 3 | `zeros` | `bytes[3]` | little | spec | three zero bytes · value `[0, 0, 0]` |
| 7 | 1 | `form` | `u8` | little | spec | the form byte `40` or `c0` |
| 8 | 4 | `source_id` | `u32` | little | spec | the u32 identifier |
| 40 | 1 | `message` | `u8` | little | spec | the message flag |

Unstated regions:

- `0..4` (4 B): The spec gives no field here.
- `12..40` (28 B): The spec gives no field here.

## `listed_entry_name_tail_short`

Spec §11.9 · layout: byte offsets · size: 37 B

Offsets are from the end of the name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 3 | `zeros` | `bytes[3]` | little | spec | three zero bytes · value `[0, 0, 0]` |
| 7 | 1 | `form` | `u8` | little | spec | the form byte `40` or `c0` |
| 8 | 4 | `source_id` | `u32` | little | spec | the u32 identifier |
| 36 | 1 | `message` | `u8` | little | spec | the message flag |

Unstated regions:

- `0..4` (4 B): The spec gives no field here.
- `12..36` (24 B): The spec gives no field here.

## `listed_entry_message_tail`

Spec §11.9 · layout: byte offsets · size: 33 B

Offsets are from the end of the message, or of the name tail when there is no message.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 30 | 3 | `comment` | `bytes[3]` | little | spec | The comment (framed string, often empty) · value `[255, 254, 255]` |

Unstated regions:

- `0..30` (30 B): The spec gives no field here.

## `listed_component_comment_tail`

Spec §11.9 · layout: byte offsets · size: 57 B

Offsets are from the end of the comment.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 54 | 1 | `mark` | `u8` | little | spec | a mark byte `0` or `2` |
| 55 | 1 | `zero` | `u8` | little | spec | a zero byte · value `0` |
| 56 | 1 | `one` | `u8` | little | spec | and a byte `1` · value `1` |

Unstated regions:

- `0..54` (54 B): The spec gives no field here.

## `listed_component_comment_tail_short`

Spec §11.9 · layout: byte offsets · size: 47 B

Offsets are from the end of the comment.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 42 | 4 | `mark` | `bytes[4]` | little | spec | has four `ff` bytes · value `[255, 255, 255, 255]` |
| 46 | 1 | `one` | `u8` | little | spec | and a byte `1` · value `1` |

Unstated regions:

- `0..42` (42 B): The spec gives no field here.

## `listed_component_placement`

Spec §11.9 · layout: byte offsets · size: 33 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `turned` | `u8` | little | spec | With the rotation flag `0` · value `0` |
| 1 | 24 | `translation` | `f64[3]` | little | spec | the translation (three f64) in metres |
| 25 | 8 | `scale` | `f64` | little | spec | the f64 scale `1` |

## `listed_component_placement_turned`

Spec §11.9 · layout: byte offsets · size: 105 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `turned` | `u8` | little | spec | With the rotation flag `1` · value `1` |
| 1 | 72 | `rotation` | `f64[9]` | little | spec | nine f64 come first |
| 73 | 24 | `translation` | `f64[3]` | little | spec | the translation (three f64) in metres |
| 97 | 8 | `scale` | `f64` | little | spec | the f64 scale `1` |

## `listed_component_box_absent`

Spec §11.9 · layout: byte offsets · size: 2 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `flag` | `bytes[2]` | little | spec | the bytes `00 00` · value `[0, 0]` |

## `listed_component_box`

Spec §11.9 · layout: byte offsets · size: 82 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `flag` | `bytes[2]` | little | spec | or `00 01` and ten f64 · value `[0, 1]` |
| 2 | 80 | `values` | `f64[10]` | little | spec | or `00 01` and ten f64 |

## `listed_component_document_tail`

Spec §11.9 · layout: byte offsets · size: 11 B

Offsets are from the end of the object reference.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 3 | `configuration` | `bytes[3]` | little | spec | The configuration name (framed string) · value `[255, 254, 255]` |

Unstated regions:

- `0..8` (8 B): The spec gives no field here.

## `listed_component_configuration_tail`

Spec §11.9 · layout: byte offsets · size: 14 B

Offsets are from the end of the configuration name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/components.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 4 | `stamp` | `u32` | little | spec | the u32 component stamp |

Unstated regions:

- `0..10` (10 B): The spec gives no field here.

## `managed_component_state`

Spec §11.9 · layout: byte offsets · size: 40 B

The display state name follows the words.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `visibility` | `u32` | little | spec | the visibility words |
| 8 | 4 | `shown` | `u32` | little | spec | the visibility words |
| 16 | 4 | `resolution` | `u32` | little | spec | The resolution word |
| 20 | 4 | `suppressed` | `u32` | little | spec | The suppression word |
| 24 | 4 | `zero` | `u32` | little | spec | The last four are `0`, `6`, `1`, `0` · value `0` |
| 28 | 4 | `six` | `u32` | little | spec | The last four are `0`, `6`, `1`, `0` · value `6` |
| 32 | 4 | `one` | `u32` | little | spec | The last four are `0`, `6`, `1`, `0` · value `1` |
| 36 | 4 | `end` | `u32` | little | spec | The last four are `0`, `6`, `1`, `0` · value `0` |

Unstated regions:

- `4..8` (4 B): Word 1 is open (AS-5315).
- `12..16` (4 B): Word 3 is open (AS-5315).

## `managed_component_display_tail`

Spec §11.9 · layout: byte offsets · size: 22 B

Offsets are from the end of the display state name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 20 | 2 | `component` | `u16` | little | spec | and a `moContextChainComponent_c` object follow |

Unstated regions:

- `0..20` (20 B): The spec gives no field here.

## `managed_component_display_tail_short`

Spec §11.9 · layout: byte offsets · size: 18 B

Offsets are from the end of the display state name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 2 | `component` | `u16` | little | spec | and a `moContextChainComponent_c` object follow |

Unstated regions:

- `0..16` (16 B): The spec gives no field here.

## `managed_component_display_tail_bare`

Spec §11.9 · layout: byte offsets · size: 6 B

Offsets are from the end of the display state name.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 2 | `component` | `u16` | little | spec | and a `moContextChainComponent_c` object follow |

Unstated regions:

- `0..4` (4 B): The spec gives no field here.

## `managed_component_assembly_tail`

Spec §11.9 · layout: byte offsets · size: 7 B

Offsets are from the end of the title of the assembly.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `kind` | `u16` | little | spec | with the u16 `3` · value `3` |

Unstated regions:

- `2..7` (5 B): The spec gives no field here.

## `managed_component_feature_tail`

Spec §11.9 · layout: byte offsets · size: 9 B

Offsets are from the end of the framed string.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/assembly/listed/states.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 5 | 4 | `source_id` | `u32` | little | spec | which ends with the u32 identifier |

Unstated regions:

- `0..5` (5 B): The spec gives no field here.

## `face_move_lead`

Spec §2.3 · layout: byte offsets · size: 16 B

The words of a face move before its first face.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/face_moves.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `motion` | `u32` | little | spec | a little-endian u32 motion word, u16 `0`, a little-endian u32 reversal flag, u32 `1`, a u16 count and that many faces |
| 4 | 2 | `zero` | `u16` | little | spec | a little-endian u32 motion word, u16 `0`, a little-endian u32 reversal flag, u32 `1`, a u16 count and that many faces · value `0` |
| 6 | 4 | `reversed` | `u32` | little | spec | a little-endian u32 motion word, u16 `0`, a little-endian u32 reversal flag, u32 `1`, a u16 count and that many faces |
| 10 | 4 | `one` | `u32` | little | spec | a little-endian u32 motion word, u16 `0`, a little-endian u32 reversal flag, u32 `1`, a u16 count and that many faces · value `1` |
| 14 | 2 | `face_count` | `u16` | little | spec | a little-endian u32 motion word, u16 `0`, a little-endian u32 reversal flag, u32 `1`, a u16 count and that many faces |

## `face_move_frame_tail`

Spec §2.3 · layout: byte offsets · size: 200 B

The frame of a face move from its rotation to the bytes that close it.

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/face_moves.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 72 | `rotation` | `f64[9]` | little | spec | a rotation (nine f64) and, after u32 `0`, a translation (three f64), all in metres |
| 72 | 4 | `zero` | `u32` | little | spec | a rotation (nine f64) and, after u32 `0`, a translation (three f64), all in metres · value `0` |
| 76 | 24 | `translation` | `f64[3]` | little | spec | a rotation (nine f64) and, after u32 `0`, a translation (three f64), all in metres |
| 186 | 14 | `end` | `bytes[14]` | little | spec | `03 02` and twelve zero bytes stand 186 bytes after the start of the rotation · value `[3, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

Unstated regions:

- `100..186` (86 B): Undecoded bytes between the translation and the closing bytes.

## `stored_face_head`

Spec §2.3 · layout: byte offsets · size: 50 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/brep/stored_face.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `minus_one` | `bytes[4]` | little | spec | It is an i32 LE `-1` · value `[255, 255, 255, 255]` |
| 4 | 8 | `first_sign` | `f64` | little | spec | the four f64 LE `-1`, `1`, `1`, `-1` · value `-1.0` |
| 12 | 8 | `first_unit` | `f64` | little | spec | the four f64 LE `-1`, `1`, `1`, `-1` · value `1.0` |
| 20 | 8 | `second_unit` | `f64` | little | spec | the four f64 LE `-1`, `1`, `1`, `-1` · value `1.0` |
| 28 | 8 | `second_sign` | `f64` | little | spec | the four f64 LE `-1`, `1`, `1`, `-1` · value `-1.0` |
| 36 | 4 | `one` | `u32` | little | spec | a u32 LE `1`, a zero byte · value `1` |
| 40 | 1 | `first_zero` | `u8` | little | spec | a u32 LE `1`, a zero byte · value `0` |
| 41 | 4 | `outer_length` | `u32` | little | spec | a u32 LE length, a zero byte |
| 45 | 1 | `second_zero` | `u8` | little | spec | a u32 LE length, a zero byte · value `0` |
| 46 | 4 | `inner_length` | `u32` | little | spec | a u32 LE length that is the first one minus 5 |

## `held_point`

Spec §Structural members · layout: byte offsets · size: 60 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/reader.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `run` | `bytes[12]` | little | spec | A reference that holds a point writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1` and the point · value `[199, 207, 255, 255, 199, 207, 255, 255, 199, 207, 255, 255]` |
| 12 | 4 | `zero` | `u32` | little | spec | A reference that holds a point writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1` and the point |
| 16 | 4 | `version` | `u32` | little | spec | A reference that holds a point writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1` and the point |
| 20 | 12 | `zeros` | `bytes[12]` | little | spec | A reference that holds a point writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1` and the point |
| 32 | 4 | `minus_one` | `bytes[4]` | little | spec | A reference that holds a point writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1` and the point · value `[255, 255, 255, 255]` |
| 36 | 24 | `point` | `f64[3]` | little | spec | A reference that holds a point writes three i32 `-12345`, u32 `0`, the version, twelve zero bytes, i32 `-1` and the point |

## `held_point_old`

Spec §Structural members · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/reader.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `run` | `bytes[8]` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, eight zero bytes and the point · value `[199, 207, 255, 255, 199, 207, 255, 255]` |
| 8 | 4 | `zero` | `u32` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, eight zero bytes and the point |
| 12 | 4 | `version` | `u32` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, eight zero bytes and the point |
| 16 | 8 | `zeros` | `bytes[8]` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, eight zero bytes and the point |
| 24 | 24 | `point` | `f64[3]` | little | spec | A file of `swVersion` 11000 writes two i32 `-12345`, u32 `0`, the version, eight zero bytes and the point |

## `modeled_thread_method_block`

Spec §Extrusion feature objects · layout: byte offsets · size: 74 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/thread.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `zero_lead` | `bytes[8]` | little | spec | and are zero elsewhere |
| 8 | 4 | `lead_first` | `u32` | little | spec | their roles are open (EV-21) |
| 12 | 4 | `zero_12` | `bytes[4]` | little | spec | and are zero elsewhere |
| 16 | 4 | `lead_second` | `u32` | little | spec | their roles are open (EV-21) |
| 20 | 8 | `zero_20` | `bytes[8]` | little | spec | and are zero elsewhere |
| 28 | 4 | `method` | `u32` | little | spec | Method `0` cuts the profile out of the body, and method `1` adds the profile to the body |
| 32 | 4 | `end_reference` | `u32` | little | spec | The flag at +32 is `1` where the thread ends at a face or an edge |
| 36 | 4 | `zero_36` | `bytes[4]` | little | spec | and are zero elsewhere |
| 40 | 4 | `tail_first` | `u32` | little | spec | their roles are open (EV-21) |
| 44 | 4 | `tail_second` | `u32` | little | spec | their roles are open (EV-21) |
| 48 | 26 | `zero_tail` | `bytes[26]` | little | spec | and are zero elsewhere |

## `loft_group_member_tail`

Spec §Extrusion feature objects · layout: byte offsets · size: 142 B

Parsed by:
- `crates/cadmpeg-codec-sldprt/src/carchive/rules/feature/loft.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 66 | `zeros_first` | `bytes[66]` | n/a | spec | 142 bytes stand between them: 66 zero bytes, the five bytes `02 00 00 00 02` and 71 zero bytes |
| 66 | 5 | `words` | `bytes[5]` | n/a | spec | 142 bytes stand between them: 66 zero bytes, the five bytes `02 00 00 00 02` and 71 zero bytes · value `[2, 0, 0, 0, 2]` |
| 71 | 71 | `zeros_last` | `bytes[71]` | n/a | spec | 142 bytes stand between them: 66 zero bytes, the five bytes `02 00 00 00 02` and 71 zero bytes |

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| ResolvedFeatures sketch and feature-input markers (§2) | §2 | The remaining marker layouts are about 125 distinct records, each one prose paragraph stating marker-relative offsets for a specific record length. The fixed-offset layouts above cover the currently tabulated profile, sketch-input, and reference-plane forms; the remaining paragraphs are transcribable in principle and can be added incrementally. |
| Body records (§6) | §6 | The typed BODY, SHELL, REGION, and FACE nodes use variable-length pointer fields; no fixed-offset table describes their complete records. |
| SWIFT semantic PMI object graph (§2.1) | §2.1 | Token-framed variable-length grammar. Every entity and section is delimited by Pascal-string tokens and counted key/value or relation rosters; no field has a fixed offset from the stream or entity start. |
| Compound File Binary directory entry (§1) | §1 | The spec states the 128-byte entry size and names the fields but states no offset for any of them; the layout is the external CFB specification, not a cadmpeg finding. |
