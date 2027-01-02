<!-- Generated from docs/layouts/solidedge.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `solidedge` record layouts

Source of truth: [`docs/formats/solidedge.md`](../../docs/formats/solidedge.md).
Table source: `docs/layouts/solidedge.toml`.

## `property_set_header`

Spec §2.1 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/settings.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `zero` | `u32` | little | spec | \| 0 \| `u32` zero word \| `0` \| · value `0` |
| 4 | 2 | `tag` | `u16` | little | spec | \| 4 \| `u16` set tag \| `0x5151` \| · value `20817` |
| 6 | 2 | `form` | `u16` | little | spec | \| 6 \| `u16` set form \| \| |
| 8 | 4 | `index` | `u32` | little | spec | \| 8 \| `u32` set index \| \| |
| 12 | 4 | `count` | `u32` | little | spec | \| 12 \| `u32` record count `N` \| \| |

## `material_set_header`

Spec §2.3 · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/material.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `byte_order` | `u16` | little | spec | \| 0 \| `u16` byte-order mark `0xFFFE` \| · value `65534` |
| 28 | 16 | `format_identifier` | `bytes[16]` | little | spec | \| 28 \| GUID format identifier of the first section \| · value `[202, 79, 2, 204, 181, 110, 206, 17, 138, 162, 8, 0, 54, 1, 233, 136]` |
| 44 | 4 | `section_offset` | `u32` | little | spec | \| 44 \| `u32` offset of the first section in the stream \| |

Unstated regions:

- `2..28` (26 B): Version, system identifier, class identifier and section count of the property-set stream.

## `material_section_header`

Spec §2.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/material.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `size` | `u32` | little | spec | its `u32` byte length and a `u32` |
| 4 | 4 | `count` | `u32` | little | spec | property count |

## `material_property_entry`

Spec §2.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/material.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `id` | `u32` | little | spec | the `u32` property identifier |
| 4 | 4 | `value_offset` | `u32` | little | spec | the `u32` offset of its value |

## `space_map_header`

Spec §3.1 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `bytes[4]` | little | spec | \| 0 \| ASCII `sseg` \| · value `"sseg"` |
| 4 | 2 | `item_count` | `u16` | little | spec | \| 4 \| `u16` item count `A` \| |
| 6 | 2 | `bodyless_count` | `u16` | little | spec | \| 6 \| `u16` count of items without a body \| |
| 8 | 2 | `next_serial` | `u16` | little | spec | \| 8 \| `u16` next free serial \| |
| 10 | 2 | `free_count` | `u16` | little | spec | \| 10 \| `u16` free-list count `F` \| |

## `space_map_item`

Spec §3.1 · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `length` | `u16` | little | spec | \| 0 \| `u16` length `L` \| |
| 2 | 4 | `object_offset` | `u32` | little | spec | \| 2 \| `u32` object offset in the cluster stream \| |
| 6 | 4 | `object_id` | `u32` | little | spec | \| 6 \| `u32` object identifier \| |
| 10 | 2 | `form_word` | `u16` | little | spec | \| 10 \| `u16` form word; bits 6 and above are the object's form \| |
| 12 | 2 | `word_a` | `u16` | little | spec | \| 12 \| `u16` \| |
| 14 | 2 | `word_b` | `u16` | little | spec | \| 14 \| `u16` \| |
| 16 | 2 | `flags` | `u16` | little | spec | \| 16 \| `u16` flags; bit `0x2000` selects the class rule in §3.3 \| |

## `cluster_header`

Spec §3.1 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `u32` | little | spec | A cluster stream starts with the `u32` value `0x6C90F544` · value `1821439300` |
| 4 | 4 | `object_count` | `u32` | little | spec | and a `u32` object |

## `object_frame`

Spec §3.1 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `tag` | `u16` | little | spec | \| 0 \| `u16` `0x5151` \| · value `20817` |
| 2 | 2 | `form` | `u16` | little | spec | \| 2 \| `u16` form, equal to the item's form word shifted right by 6 \| |
| 4 | 4 | `object_id` | `u32` | little | spec | \| 4 \| `u32` object identifier, equal to the item's identifier \| |

## `cluster_table_header`

Spec §3.1 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `bytes[4]` | little | spec | \| 0 \| ASCII `clst` \| `clst` \| · value `"clst"` |
| 4 | 4 | `entry_count` | `u32` | little | spec | \| 4 \| `u32` entry count `E` \| \| |
| 8 | 4 | `marker` | `u32` | little | spec | \| 8 \| `u32` marker \| `16` \| · value `16` |

## `cluster_table_entry`

Spec §3.1 · layout: byte offsets · size: 11 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `name_len` | `u32` | little | spec | \| 0 \| `u32` stream-name byte length `n` \| even, at least `2` \| |
| 4 | 1 | `flag` | `u8` | little | spec | \| 4 \| `u8` entry flag \| `1` \| · value `1` |
| 5 | 2 | `index` | `u16` | little | spec | \| 5 \| `u16` entry index \| `0` through `E` − 1 \| |
| 7 | 4 | `cluster_count` | `u32` | little | spec | \| 7 \| `u32` cluster count `C` \| \| |

## `type_table_section_header`

Spec §3.2 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `bytes[4]` | little | spec | header that starts with ASCII `ePyT`. · value `"ePyT"` |
| 10 | 2 | `count` | `u16` | little | spec | The `u16` values at header offsets 10 |
| 14 | 2 | `count_repeat` | `u16` | little | spec | and 14 are equal and give the section's record count. |

Unstated regions:

- `4..10` (6 B): §3.2 states no field between the magic and the count.
- `12..14` (2 B): §3.2 states no field between the two counts.
- `16..20` (4 B): §3.2 states no field after the second count.

## `type_declaration`

Spec §3.2 · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `class_guid` | `bytes[16]` | little | spec | \| 0 \| 16-byte class GUID \| |
| 16 | 4 | `index` | `u32` | little | spec | \| 16 \| `u32` declaration index |
| 20 | 2 | `marker_one` | `u16` | little | spec | \| 20 \| `u16` `1` \| · value `1` |
| 22 | 2 | `relation_word` | `u16` | little | spec | \| 22 \| `u16` relation word \| |
| 24 | 4 | `metadata` | `u32` | little | spec | \| 24 \| `u32` metadata word \| |
| 28 | 2 | `name_len` | `u16` | little | spec | \| 28 \| `u16` class-name byte count `n` \| |

## `type_compact_record`

Spec §3.2 · layout: byte offsets · size: 26 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/psm.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `guid` | `bytes[16]` | little | spec | a 16-byte GUID and ten bytes |
| 18 | 2 | `link` | `u16` | little | spec | `u16` value `V` at record offset 18 |

Unstated regions:

- `16..18` (2 B): §3.2 states no field before the value.
- `20..26` (6 B): §3.2 states no field after the value.

## `function_object`

Spec §4.2 · layout: byte offsets · size: 136 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `state` | `u32` | little | spec | The `u32` at object offset 8 of a `CLSID_JMPart` object is its state word. |
| 132 | 4 | `block_count` | `u32` | little | spec | 132 is a byte count `L` |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `12..132` (120 B): The prefix between the state word and the function block count.

## `navigator_prefix`

Spec §4.1 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `flags` | `u32` | little | spec | a `u32` flag word |
| 12 | 16 | `guid` | `bytes[16]` | little | spec | object offset 12. |

Unstated regions:

- `0..8` (8 B): The object frame.

## `group_feature_object`

Spec §4.3 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `suppressed` | `u32` | little | spec | The `u32` at object offset 12 of a `CLSID_JMGroup` object is its suppressed state. |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `8..12` (4 B): §4.3 states no field before the suppressed state.

## `folder_object`

Spec §4.3 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `member_count` | `u32` | little | spec | The `u32` at object offset 8 is the member count `c`. |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `profile`

Spec §5.1 · layout: byte offsets · size: 304 B

A navigator profile uses the same frame and member-list fields as a consumed profile; trailing bytes are not interpreted.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 1 | `kind` | `u8` | little | spec | \| 12 \| `u8` profile kind: `0` sketch profile (standalone, profile-set, or shared by a feature), `1` open or reference profile, `2` closed feature profile \| · value `0` |
| 13 | 1 | `kind_marker` | `u8` | little | spec | \| 13 \| `u8` `1` \| · value `1` |
| 14 | 2 | `curve_count` | `u16` | little | spec | \| 14 \| `u16` stored curve count (`0` on empty, unattached, or `CLSID_JProfileSet` profiles) \| |
| 26 | 24 | `origin` | `f64[3]` | little | spec | \| 26 \| three `f64`: origin in model space \| |
| 50 | 24 | `normal` | `f64[3]` | little | spec | \| 50 \| three `f64`: vector `A`, the plane normal \| |
| 74 | 24 | `x_axis` | `f64[3]` | little | spec | \| 74 \| three `f64`: vector `B`, the local x axis \| |
| 127 | 4 | `profile_2d` | `u32` | little | spec | \| 127 \| `u32` identifier of the `CLSID_JProfile2d` object \| |
| 292 | 4 | `plane_marker_a` | `u32` | little | spec | \| 292 \| `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane \| · value `16` |
| 296 | 4 | `plane_marker_b` | `u32` | little | spec | \| 292 \| `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane \| · value `2147483648` |
| 300 | 4 | `plane` | `u32` | little | spec | \| 292 \| `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane \| |

Unstated regions:

- `0..12` (12 B): §5.1 states no field before the profile kind byte.
- `16..26` (10 B): §5.1 states no field between the stored curve count and the origin.
- `98..127` (29 B): §5.1 states no field between the local x axis and the profile-2d identifier.
- `131..292` (161 B): §5.1 states no field between the profile-2d identifier and the plane reference.

## `profile_extended`

Spec §5.1 · layout: byte offsets · size: 312 B

The frame fields are shared with the profile record. The member and plane references have the extended offsets.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 26 | 24 | `origin` | `f64[3]` | little | spec | \| 26 \| three `f64`: origin in model space \| |
| 50 | 24 | `normal` | `f64[3]` | little | spec | \| 50 \| three `f64`: vector `A`, the plane normal \| |
| 74 | 24 | `x_axis` | `f64[3]` | little | spec | \| 74 \| three `f64`: vector `B`, the local x axis \| |
| 126 | 4 | `legacy_name_bytes` | `u32` | little | spec | the `u32` at 126 is `18` and bytes `130..148` hold · value `18` |
| 130 | 18 | `legacy_name` | `bytes[18]` | little | spec | UTF-16LE Profile2d (18 bytes). |
| 148 | 4 | `profile_2d` | `u32` | little | spec | \| 148 \| `u32` identifier of the `CLSID_JProfile2d` object \| |
| 300 | 4 | `plane_marker_a` | `u32` | little | spec | \| 300 \| `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane \| · value `16` |
| 304 | 4 | `plane_marker_b` | `u32` | little | spec | \| 300 \| `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane \| · value `2147483648` |
| 308 | 4 | `plane` | `u32` | little | spec | \| 300 \| `u32` `0x10`, `u32` `0x80000000`, `u32` identifier of the plane \| |

Unstated regions:

- `0..26` (26 B): §5.1 states no field before the origin.
- `98..126` (28 B): §5.1 states no field between the local x axis and the legacy profile-2d name.
- `152..300` (148 B): §5.1 states no field between the profile-2d identifier and the plane reference.

## `pattern_profile`

Spec §5.4 · layout: byte offsets · size: 20 B

The fixed part of a pattern profile with inline members. The repeated count, the curve entries and the frame follow the members.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/pattern_profile.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `member_count` | `u32` | little | spec | \| 12 \| `u32` member count `n` \| |
| 16 | 4 | `first_member` | `u32` | little | spec | \| 16 \| `n` `u32` member identifiers \| |

Unstated regions:

- `0..12` (12 B): §5.4 states no field before the member count.

## `profile_set`

Spec §5.1 · layout: byte offsets · size: 33 B

The fixed head of a CLSID_JProfileSet object. The first profile list, a second counted profile list, and the trailing marker follow.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/profile_sets.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 1 | `marker` | `u8` | little | spec | \| 8 \| `u8` `1` \| · value `1` |
| 9 | 16 | `class` | `bytes[16]` | little | spec | \| 9 \| the class identifier `{44F66D50-4DD1-11CE-BF4E-08003601C72A}` \| · value `[80, 109, 246, 68, 209, 77, 206, 17, 191, 78, 8, 0, 54, 1, 199, 42]` |
| 25 | 4 | `first_count` | `u32` | little | spec | \| 25 \| `u32` entry count `a` of the first profile list \| |
| 29 | 4 | `first_member` | `u32` | little | spec | \| 29 \| `a` `u32` `CLSID_JProfile` identifiers \| |

Unstated regions:

- `0..8` (8 B): §5.1 states no field before the marker byte; these bytes hold the cluster object frame.

## `profile_2d`

Spec §5.1 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `member_count` | `u32` | little | spec | offset 8 is the member count `n` |
| 12 | 4 | `first_member` | `u32` | little | spec | and `n` `u32` member identifiers follow |

Unstated regions:

- `0..8` (8 B): §5.1 states no field before the member count.

## `profile_2d_current_members`

Spec §5.1 · layout: byte offsets · size: 25 B

Offsets are relative to the end of the first member table.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/current_members.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | \| 0 \| `u8` `1` \| · value `1` |
| 1 | 16 | `class` | `bytes[16]` | little | spec | \| 1 \| the class identifier `{44F66D50-4DD1-11CE-BF4E-08003601C72A}` \| · value `[80, 109, 246, 68, 209, 77, 206, 17, 191, 78, 8, 0, 54, 1, 199, 42]` |
| 17 | 4 | `count` | `u32` | little | spec | \| 17 \| `u32` entry count `c` \| |
| 21 | 4 | `first_member` | `u32` | little | spec | \| 21 \| `c` `u32` member identifiers \| |

## `profile_2d_trailing_relations`

Spec §5.1 · layout: byte offsets · size: 8 B

Offsets are relative to the end of the second member table.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/current_members.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | \| 0 \| `u32` entry count `d` \| |
| 4 | 4 | `first_member` | `u32` | little | spec | \| 4 \| `d` `u32` detached dimension identifiers \| |

## `line_2d`

Spec §5.2 · layout: byte offsets · size: 46 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 8 | `x0` | `f64` | little | spec | object offsets 10, 18, 26 and 34 are x0, y0, x1 and y1 in the profile |
| 18 | 8 | `y0` | `f64` | little | spec | object offsets 10, 18, 26 and 34 are x0, y0, x1 and y1 in the profile |
| 26 | 8 | `x1` | `f64` | little | spec | object offsets 10, 18, 26 and 34 are x0, y0, x1 and y1 in the profile |
| 34 | 8 | `y1` | `f64` | little | spec | object offsets 10, 18, 26 and 34 are x0, y0, x1 and y1 in the profile |
| 42 | 4 | `flags` | `u32` | little | spec | at offset 42 stores its curve role flags |

Unstated regions:

- `0..10` (10 B): §5.2 states no field before the start x.

## `circle_2d`

Spec §5.2 · layout: byte offsets · size: 55 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 8 | `center_x` | `f64` | little | spec | object offsets 10 and 18 are the centre x and y in the profile frame |
| 18 | 8 | `center_y` | `f64` | little | spec | object offsets 10 and 18 are the centre x and y in the profile frame |
| 26 | 8 | `radius` | `f64` | little | spec | `f64` at offset 26 is the radius. |
| 51 | 4 | `flags` | `u32` | little | spec | at offset 51 stores its curve role flags |

Unstated regions:

- `0..10` (10 B): §5.2 states no field before the centre x.
- `34..51` (17 B): §5.2 states no field between the radius and the role flags.

## `arc_2d`

Spec §5.2 · layout: byte offsets · size: 55 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/arc_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 8 | `center_x` | `f64` | little | spec | \| 55 \| 10, 18, 26 \| 34 \| 35 \| 43 \| 51 \| |
| 18 | 8 | `center_y` | `f64` | little | spec | \| 55 \| 10, 18, 26 \| 34 \| 35 \| 43 \| 51 \| |
| 26 | 8 | `radius` | `f64` | little | spec | \| 55 \| 10, 18, 26 \| 34 \| 35 \| 43 \| 51 \| |
| 34 | 1 | `direction` | `u8` | little | spec | \| 55 \| 10, 18, 26 \| 34 \| 35 \| 43 \| 51 \| |
| 35 | 8 | `start_angle` | `f64` | little | spec | \| 55 \| 10, 18, 26 \| 34 \| 35 \| 43 \| 51 \| |
| 43 | 8 | `end_angle` | `f64` | little | spec | \| 55 \| 10, 18, 26 \| 34 \| 35 \| 43 \| 51 \| |
| 51 | 4 | `flags` | `u32` | little | spec | \| 55 \| 10, 18, 26 \| 34 \| 35 \| 43 \| 51 \| |

Unstated regions:

- `0..10` (10 B): §5.2 states no field before the centre x.

## `arc_2d_long`

Spec §5.2 · layout: byte offsets · size: 63 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/arc_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 8 | `center_x` | `f64` | little | spec | \| 63 \| 10, 18, 26 \| 42 \| 43 \| 51 \| 59 \| |
| 18 | 8 | `center_y` | `f64` | little | spec | \| 63 \| 10, 18, 26 \| 42 \| 43 \| 51 \| 59 \| |
| 26 | 8 | `radius` | `f64` | little | spec | \| 63 \| 10, 18, 26 \| 42 \| 43 \| 51 \| 59 \| |
| 34 | 8 | `unidentified` | `f64` | little | spec | In the 63-byte object, the `f64` at offset 34 lies between the radius and the direction. |
| 42 | 1 | `direction` | `u8` | little | spec | \| 63 \| 10, 18, 26 \| 42 \| 43 \| 51 \| 59 \| |
| 43 | 8 | `start_angle` | `f64` | little | spec | \| 63 \| 10, 18, 26 \| 42 \| 43 \| 51 \| 59 \| |
| 51 | 8 | `end_angle` | `f64` | little | spec | \| 63 \| 10, 18, 26 \| 42 \| 43 \| 51 \| 59 \| |
| 59 | 4 | `flags` | `u32` | little | spec | \| 63 \| 10, 18, 26 \| 42 \| 43 \| 51 \| 59 \| |

Unstated regions:

- `0..10` (10 B): §5.2 states no field before the centre x.

## `point_2d`

Spec §5.2 · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 8 | `x` | `f64` | little | spec | \| 10 \| `f64` x \| |
| 18 | 8 | `y` | `f64` | little | spec | \| 18 \| `f64` y \| |
| 26 | 4 | `flags` | `u32` | little | spec | \| 26 \| `u32` flags \| |

Unstated regions:

- `0..10` (10 B): The object frame and header bytes before x.

## `elliptical_arc_2d`

Spec §5.2 · layout: byte offsets · size: 67 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 8 | `center_x` | `f64` | little | spec | \| 10 \| two `f64`: centre x and y \| |
| 18 | 8 | `center_y` | `f64` | little | spec | \| 10 \| two `f64`: centre x and y \| |
| 26 | 8 | `axis_x` | `f64` | little | spec | \| 26 \| two `f64`: x and y of the axis vector \| |
| 34 | 8 | `axis_y` | `f64` | little | spec | \| 26 \| two `f64`: x and y of the axis vector \| |
| 42 | 8 | `ratio` | `f64` | little | spec | \| 42 \| `f64` ratio of the other radius to the length of the axis vector \| |
| 50 | 1 | `direction` | `u8` | little | spec | \| 50 \| `u8` direction, with the values of an arc \| |
| 51 | 8 | `start_angle` | `f64` | little | spec | \| 51 \| `f64` start angle \| |
| 59 | 8 | `end_angle` | `f64` | little | spec | \| 59 \| `f64` end angle \| |

Unstated regions:

- `0..10` (10 B): §5.2 states no field before the centre x.

## `keypoint_2d`

Spec §5.5 · layout: byte offsets · size: 46 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first curve \| |
| 12 | 4 | `second` | `u32` | little | spec | \| 12 \| `u32` identifier of the second curve \| |
| 34 | 4 | `first_selector` | `u32` | little | spec | \| 34 \| `u32` keypoint selector on the first curve \| |
| 42 | 4 | `second_selector` | `u32` | little | spec | \| 42 \| `u32` keypoint selector on the second curve \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `16..34` (18 B): Sub-indices and flags before the first keypoint selector.
- `38..42` (4 B): Sub-index between the two keypoint selectors.

## `point_on_2d`

Spec §5.5 · layout: byte offsets · size: 34 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `point_owner` | `u32` | little | spec | \| 8 \| `u32` identifier of the curve whose keypoint lies on the other curve \| |
| 12 | 4 | `curve` | `u32` | little | spec | \| 12 \| `u32` identifier of the host curve \| |
| 30 | 4 | `point_selector` | `u32` | little | spec | \| 30 \| `u32` keypoint selector on the curve at offset 8 \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `16..30` (14 B): Sub-index and flags before the keypoint selector.

## `align_2d`

Spec §5.5 · layout: byte offsets · size: 74 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `ref_word` | `u32` | little | spec | \| 8 \| `u32` `0` \| · value `0` |
| 12 | 4 | `first` | `u32` | little | spec | \| 12 \| `u32` identifier of the first curve \| |
| 16 | 4 | `second` | `u32` | little | spec | \| 16 \| `u32` identifier of the second curve \| |
| 46 | 4 | `first_selector` | `u32` | little | spec | \| 46 \| `u32` keypoint selector on the first curve \| |
| 54 | 4 | `second_selector` | `u32` | little | spec | \| 54 \| `u32` keypoint selector on the second curve \| |
| 58 | 8 | `dir_x` | `f64` | little | spec | \| 58 \| `f64` reference direction x \| |
| 66 | 8 | `dir_y` | `f64` | little | spec | \| 66 \| `f64` reference direction y \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `20..46` (26 B): Sub-indices and flags before the first keypoint selector.
- `50..54` (4 B): Sub-index between the two keypoint selectors.

## `intersect_2d`

Spec §5.5 · layout: byte offsets · size: 38 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `target` | `u32` | little | spec | \| 8 \| `u32` identifier of the curve that holds the keypoint \| |
| 12 | 4 | `first_curve` | `u32` | little | spec | \| 12 \| `u32` identifier of the first intersecting curve \| |
| 16 | 4 | `second_curve` | `u32` | little | spec | \| 16 \| `u32` identifier of the second intersecting curve \| |
| 34 | 4 | `target_selector` | `u32` | little | spec | \| 34 \| `u32` keypoint selector on the curve at offset 8 \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `20..34` (14 B): Sub-indices and flags before the keypoint selector.

## `orientation_2d`

Spec §5.5 · layout: byte offsets · size: 38 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `entity` | `u32` | little | spec | \| 8 \| `u32` identifier of the line \| |
| 12 | 4 | `ref_entity` | `u32` | little | spec | \| 12 \| `u32` reference entity identifier (`0` for the sketch axes) \| |
| 22 | 8 | `dir_x` | `f64` | little | spec | \| 22 \| `f64` reference direction x \| |
| 30 | 8 | `dir_y` | `f64` | little | spec | \| 30 \| `f64` reference direction y \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `16..22` (6 B): Flags before the reference direction vector.

## `pair_relation_2d`

Spec §5.5 · layout: byte offsets · size: 22 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first curve \| |
| 12 | 4 | `second` | `u32` | little | spec | \| 12 \| `u32` identifier of the second curve \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `16..22` (6 B): Flags after the two curve identifiers.

## `numbered_points_2d`

Spec §5.5 · layout: byte offsets · size: 26 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first curve \| |
| 12 | 4 | `second` | `u32` | little | spec | \| 12 \| `u32` identifier of the second curve \| |
| 16 | 4 | `first_number` | `u32` | little | spec | \| 16 \| `u32` point number on the first curve \| |
| 20 | 4 | `second_number` | `u32` | little | spec | \| 20 \| `u32` point number on the second curve \| |
| 24 | 2 | `tail` | `bytes[2]` | little | spec | \| 24 \| zero bytes to the end \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `numbered_points_2d_padded`

Spec §5.5 · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first curve \| |
| 12 | 4 | `second` | `u32` | little | spec | \| 12 \| `u32` identifier of the second curve \| |
| 16 | 4 | `first_number` | `u32` | little | spec | \| 16 \| `u32` point number on the first curve \| |
| 20 | 4 | `second_number` | `u32` | little | spec | \| 20 \| `u32` point number on the second curve \| |
| 24 | 6 | `tail` | `bytes[6]` | little | spec | \| 24 \| zero bytes to the end \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `numbered_align_2d`

Spec §5.5 · layout: byte offsets · size: 46 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first curve \| |
| 12 | 4 | `second` | `u32` | little | spec | \| 12 \| `u32` identifier of the second curve \| |
| 16 | 4 | `first_number` | `u32` | little | spec | \| 16 \| `u32` point number on the first curve \| |
| 20 | 4 | `second_number` | `u32` | little | spec | \| 20 \| `u32` point number on the second curve \| |
| 30 | 4 | `first_number_repeat` | `u32` | little | spec | \| 30 \| `u32` point number on the first curve, again \| |
| 34 | 4 | `first_selector` | `u32` | little | spec | \| 34 \| `u32` keypoint selector on the first curve \| |
| 38 | 4 | `second_number_repeat` | `u32` | little | spec | \| 38 \| `u32` point number on the second curve, again \| |
| 42 | 4 | `second_selector` | `u32` | little | spec | \| 42 \| `u32` keypoint selector on the second curve \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `24..30` (6 B): §5.5 states no field between the point numbers and their repetition.

## `numbered_point_on_2d`

Spec §5.5 · layout: byte offsets · size: 22 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `point_owner` | `u32` | little | spec | \| 8 \| `u32` identifier of the curve whose keypoint lies on the other curve \| |
| 12 | 4 | `curve` | `u32` | little | spec | \| 12 \| `u32` identifier of the host curve \| |
| 16 | 4 | `point_number` | `u32` | little | spec | \| 16 \| `u32` point number on the curve at offset 8 \| |
| 20 | 2 | `tail` | `bytes[2]` | little | spec | \| 20 \| zero bytes to the end \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `numbered_point_on_2d_padded`

Spec §5.5 · layout: byte offsets · size: 26 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `point_owner` | `u32` | little | spec | \| 8 \| `u32` identifier of the curve whose keypoint lies on the other curve \| |
| 12 | 4 | `curve` | `u32` | little | spec | \| 12 \| `u32` identifier of the host curve \| |
| 16 | 4 | `point_number` | `u32` | little | spec | \| 16 \| `u32` point number on the curve at offset 8 \| |
| 20 | 6 | `tail` | `bytes[6]` | little | spec | \| 20 \| zero bytes to the end \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `plain_orientation_2d`

Spec §5.5 · layout: byte offsets · size: 14 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `entity` | `u32` | little | spec | \| 8 \| `u32` identifier of the line \| |
| 12 | 2 | `tail` | `bytes[2]` | little | spec | \| 12 \| two zero bytes \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `plain_orientation_2d_marked`

Spec §5.5 · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `entity` | `u32` | little | spec | \| 8 \| `u32` identifier of the line \| |
| 12 | 2 | `zeros` | `bytes[2]` | little | spec | \| 12 \| two zero bytes \| |
| 14 | 4 | `mark` | `u32` | little | spec | \| 14 \| `u32` `0` or `4`, in the 18-byte record only \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `plain_pair_2d`

Spec §5.5 · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/operands.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first curve \| |
| 12 | 4 | `second` | `u32` | little | spec | \| 12 \| `u32` identifier of the second curve \| |
| 16 | 2 | `tail` | `bytes[2]` | little | spec | \| 16 \| two zero bytes \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `fix_2d`

Spec §5.5 · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `entity` | `u32` | little | spec | \| 8 \| `u32` identifier of the fixed curve \| |
| 12 | 4 | `point` | `u32` | little | spec | \| 12 \| `u32` point number \| |
| 16 | 6 | `zero` | `bytes[6]` | little | spec | \| 16 \| six zero bytes \| · value `[0, 0, 0, 0, 0, 0]` |
| 22 | 4 | `point_repeat` | `u32` | little | spec | \| 22 \| `u32` point number, repeated \| |
| 26 | 4 | `selector` | `u32` | little | spec | \| 26 \| `u32` selector of the fixed part \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `symmetric_2d`

Spec §5.5 · layout: byte offsets · size: 26 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `axis` | `u32` | little | spec | \| 8 \| `u32` identifier of the symmetry axis \| |
| 12 | 4 | `first` | `u32` | little | spec | \| 12 \| `u32` identifier of the first operand \| |
| 16 | 4 | `second` | `u32` | little | spec | \| 16 \| `u32` identifier of the second operand \| |
| 22 | 4 | `selector` | `u32` | little | spec | \| 22 \| `u32` operand selector |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `20..22` (2 B): Zero bytes before the operand selector.

## `fillet_cns_2d`

Spec §5.5 · layout: byte offsets · size: 62 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first curve \| |
| 12 | 4 | `arc` | `u32` | little | spec | \| 12 \| `u32` identifier of the fillet arc \| |
| 16 | 4 | `second` | `u32` | little | spec | \| 16 \| `u32` identifier of the second curve \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `20..62` (42 B): Flags and endpoint selectors after the three curve identifiers.

## `offset_cns_2d`

Spec §5.5 · layout: byte offsets · size: 36 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `count` | `u32` | little | spec | \| 8 \| `u32` pair count `N` \| |
| 12 | 8 | `distance` | `f64` | little | spec | \| 12 \| `f64` signed offset distance \| |
| 32 | 4 | `source_kind` | `u32` | little | spec | \| 32 \| `u32` source kind \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `20..32` (12 B): Bytes after the distance.

Cross-checked against code:

- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric.rs` — Length without entries and first entry offset of the three forms of CLSID_JOffsetCns2d.

## `offset_cns_2d_entry`

Spec §5.5 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `source` | `u32` | little | spec | holds a source curve identifier, a result curve identifier and a zero word. |
| 4 | 4 | `result` | `u32` | little | spec | holds a source curve identifier, a result curve identifier and a zero word. |
| 8 | 4 | `zero` | `u32` | little | spec | holds a source curve identifier, a result curve identifier and a zero word. |

## `link_cns_2d`

Spec §5.5 · layout: byte offsets · size: 26 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric/projection.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `source` | `u32` | little | spec | \| 8 \| `u32` identifier of the source proxy \| |
| 12 | 4 | `result` | `u32` | little | spec | \| 12 \| `u32` identifier of the linked sketch curve \| |
| 16 | 4 | `curve_kind` | `u32` | little | spec | \| 16 \| `u32` linked curve kind \| |
| 20 | 6 | `zeros` | `bytes[6]` | little | spec | \| 20 \| six zero bytes \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `link_cns_2d_long`

Spec §5.5 · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/geometric/projection.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `source` | `u32` | little | spec | \| 8 \| `u32` identifier of the source proxy \| |
| 12 | 4 | `result` | `u32` | little | spec | \| 12 \| `u32` identifier of the linked sketch curve \| |
| 16 | 4 | `curve_kind` | `u32` | little | spec | \| 16 \| `u32` linked curve kind \| |
| 20 | 6 | `zeros` | `bytes[6]` | little | spec | \| 20 \| six zero bytes \| |
| 26 | 4 | `last_word` | `u32` | little | spec | \| 26 \| `u32` `0` or `4`, only in the 30-byte form \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `embedded_spline_2d`

Spec §5.5 · layout: byte offsets · size: 51 B

Offsets start at the marker, which has no fixed offset in the proxy.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/origin_proxy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 19 | `marker` | `bytes[19]` | little | spec | `02 00 43 83 94 E1 D3 CD 11 8A EA 08 00 36 01 B4 4A 00 00` · value `[2, 0, 67, 131, 148, 225, 211, 205, 17, 138, 234, 8, 0, 54, 1, 180, 74, 0, 0]` |
| 19 | 32 | `body` | `bytes[32]` | little | spec | The spline body of §5.2 follows this marker. |

## `sketch_dim_header`

Spec §5.5 · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 1 | `kind` | `u8` | little | spec | \| 8 \| `u8` dimension kind \| |
| 11 | 1 | `orientation` | `u8` | little | spec | \| 11 \| `u8` linear orientation flags |
| 12 | 1 | `radial_flag` | `u8` | little | spec | \| 12 \| `u8` radial-difference flag |
| 15 | 1 | `state` | `u8` | little | spec | \| 15 \| `u8` state flags; bit `0x01` is set for a driving dimension \| |
| 17 | 1 | `measure` | `u8` | little | spec | \| 17 \| `u8` legacy measure flags; bit `0x01` selects an axis distance \| |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `9..11` (2 B): Header bytes between the kind byte and the linear orientation flags.
- `13..15` (2 B): Header bytes before the dimension state.
- `16..17` (1 B): Header byte before the legacy measure flags.

Cross-checked against code:

- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs` — Candidate operand-count offsets across releases.

## `sketch_dim_operand`

Spec §5.5 · layout: byte offsets · size: 38 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `entity` | `u32` | little | spec | \| 0 \| `u32` identifier of the referenced curve \| |
| 26 | 4 | `selector` | `u32` | little | spec | \| 26 \| `u32` keypoint selector on the curve |

Unstated regions:

- `4..26` (22 B): Type code, curve parameter and sub-indices before the selector.
- `30..38` (8 B): Trailing words in the operand entry.

## `sketch_dim_legacy_counts`

Spec §5.5 · layout: byte offsets · size: 116 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 88 | 4 | `short` | `u32` | little | spec | \| `88` \| 22 \| |
| 92 | 4 | `compact` | `u32` | little | spec | \| `92` \| 30 \| |
| 100 | 4 | `reduced` | `u32` | little | spec | \| `100` \| 38 \| |
| 112 | 4 | `standard` | `u32` | little | spec | \| `112` \| 38 \| |

Unstated regions:

- `0..88` (88 B): Uninterpreted prefix bytes.
- `96..100` (4 B): Uninterpreted prefix bytes.
- `104..112` (8 B): Uninterpreted prefix bytes.

## `sketch_dim_legacy_operand`

Spec §5.5 · layout: byte offsets · size: 38 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `entity` | `u32` | little | spec | Each entry starts with the `u32` curve identifier. |
| 18 | 4 | `point_index` | `u32` | little | spec | A two-operand record with the count at `112` stores a point index at entry offset 18. |

Unstated regions:

- `4..18` (14 B): Uninterpreted bytes before the point index.
- `22..38` (16 B): Uninterpreted operand bytes.

## `sketch_dim_compact_operand`

Spec §5.5 · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `entity` | `u32` | little | spec | Each entry starts with the `u32` curve identifier. |
| 26 | 4 | `selector` | `u32` | little | spec | An entry of 30 bytes stores the keypoint selector at entry offset 26. |

Unstated regions:

- `4..26` (22 B): Uninterpreted operand bytes.

## `sketch_dim_short_operand`

Spec §5.5 · layout: byte offsets · size: 22 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `entity` | `u32` | little | spec | Each entry starts with the `u32` curve identifier. |
| 18 | 4 | `point_index` | `u32` | little | spec | A two-operand record with the count at `88` stores a point index at entry offset 18. |

Unstated regions:

- `4..18` (14 B): Uninterpreted bytes before the point index.

## `sketch_dim_after_operands`

Spec §5.5 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/relations/dimensions.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `reference_line` | `u32` | little | spec | Read at the count offsets 144, 124, 112, 100, 92 and 88. An angle with one operand reads only when the word is zero. |
| 16 | 8 | `value` | `f64` | little | spec | The value starts 16 bytes after the |

Unstated regions:

- `0..8` (8 B): Uninterpreted fields after the operand list.
- `12..16` (4 B): Uninterpreted field before the measured value.

## `double_value`

Spec §6.1 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 8 | `value` | `f64` | little | spec | as the `f64` at object offset 8. |

Unstated regions:

- `0..8` (8 B): §6.1 states no field before the value.

## `dimension`

Spec §7.1 · layout: byte offsets · size: 210 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 144 | 4 | `marker` | `u32` | little | spec | A `CLSID_JDim` object stores the `u32` value `1`, then the identifier `T` of · value `1` |
| 148 | 4 | `target` | `u32` | little | spec | the object it dimensions at offset `p`, then a `u32` type code. The `u32` at |
| 198 | 4 | `target_repeat` | `u32` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |
| 202 | 8 | `value` | `f64` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |

Unstated regions:

- `0..144` (144 B): §7.1 states no field before the marker.
- `152..198` (46 B): §7.1 states a type code at this offset and no value between the target and its repeat; the type code is not read.

## `dimension_compact`

Spec §7.1 · layout: byte offsets · size: 206 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 140 | 4 | `marker` | `u32` | little | spec | A `CLSID_JDim` object stores the `u32` value `1`, then the identifier `T` of · value `1` |
| 144 | 4 | `target` | `u32` | little | spec | the object it dimensions at offset `p`, then a `u32` type code. The `u32` at |
| 194 | 4 | `target_repeat` | `u32` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |
| 198 | 8 | `value` | `f64` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |

Unstated regions:

- `0..140` (140 B): §7.1 states no field before the marker.
- `148..194` (46 B): §7.1 states a type code at this offset and no value between the target and its repeat; the type code is not read.

## `dimension_older_434`

Spec §7.1 · layout: byte offsets · size: 190 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 124 | 4 | `marker` | `u32` | little | spec | A `CLSID_JDim` object stores the `u32` value `1`, then the identifier `T` of · value `1` |
| 128 | 4 | `target` | `u32` | little | spec | the object it dimensions at offset `p`, then a `u32` type code. The `u32` at |
| 178 | 4 | `target_repeat` | `u32` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |
| 182 | 8 | `value` | `f64` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |

Unstated regions:

- `0..124` (124 B): §7.1 states no field before the marker.
- `132..178` (46 B): §7.1 states a type code at this offset and no value between the target and its repeat; the type code is not read.

## `dimension_older_423`

Spec §7.1 · layout: byte offsets · size: 186 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 120 | 4 | `marker` | `u32` | little | spec | A `CLSID_JDim` object stores the `u32` value `1`, then the identifier `T` of · value `1` |
| 124 | 4 | `target` | `u32` | little | spec | the object it dimensions at offset `p`, then a `u32` type code. The `u32` at |
| 174 | 4 | `target_repeat` | `u32` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |
| 178 | 8 | `value` | `f64` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |

Unstated regions:

- `0..120` (120 B): §7.1 states no field before the marker.
- `128..174` (46 B): §7.1 states a type code at this offset and no value between the target and its repeat; the type code is not read.

## `dimension_older_402`

Spec §7.1 · layout: byte offsets · size: 178 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 112 | 4 | `marker` | `u32` | little | spec | A `CLSID_JDim` object stores the `u32` value `1`, then the identifier `T` of · value `1` |
| 116 | 4 | `target` | `u32` | little | spec | the object it dimensions at offset `p`, then a `u32` type code. The `u32` at |
| 166 | 4 | `target_repeat` | `u32` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |
| 170 | 8 | `value` | `f64` | little | spec | `p` + 50 is `T` again, and the `f64` at `p` + 54 is the value. `p` is 148 in |

Unstated regions:

- `0..112` (112 B): §7.1 states no field before the marker.
- `120..166` (46 B): §7.1 states a type code at this offset and no value between the target and its repeat; the type code is not read.

## `hole_prop_data`

Spec §7.2 · layout: byte offsets · size: 100 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `hole_type` | `u32` | little | spec | \| 8 \| `u32` hole type: `0` simple, `1` countersink, `2` counterbore, `3` tapped \| |
| 12 | 8 | `diameter` | `f64` | little | spec | \| 12 \| `f64` hole diameter in metres, even in inch documents; the tap drill or nominal thread diameter of a tapped hole \| |
| 20 | 8 | `head_diameter` | `f64` | little | spec | \| 20 \| `f64` counterbore or countersink diameter in metres, even in inch documents \| |
| 28 | 8 | `head_depth` | `f64` | little | spec | \| 28 \| `f64` counterbore depth in metres, even in inch documents \| |
| 36 | 8 | `sink_angle` | `f64` | little | spec | \| 36 \| `f64` countersink angle, in degrees \| |
| 72 | 8 | `depth` | `f64` | little | spec | \| 72 \| `f64` hole depth in metres, even in inch documents \| |
| 80 | 4 | `threaded` | `u32` | little | spec | \| 80 \| `u32` threaded flag: `1` for a tapped hole, `0` otherwise \| |
| 92 | 8 | `thread_depth` | `f64` | little | spec | \| 92 \| `f64` thread depth: in millimetres for fixed-offset threads, and in the thread standard's unit (`mm` for `DIN Metric`, `in` for `ANSI Inch`) for inline threaded holes \| |

Unstated regions:

- `0..8` (8 B): §7.2 states no field before the hole type.
- `44..72` (28 B): §7.2 states no field between the countersink angle and the hole depth.
- `84..92` (8 B): §7.2 states no field between the threaded flag and the thread depth.

## `hole_2d`

Spec §7.2 · layout: byte offsets · size: 74 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 8 | `x` | `f64` | little | spec | values at object offsets 8 and 16 are the position x and y in the profile |
| 16 | 8 | `y` | `f64` | little | spec | values at object offsets 8 and 16 are the position x and y in the profile |
| 40 | 8 | `bore_diameter` | `f64` | little | spec | When present, the `f64` at object offset 40 is the bore diameter |
| 66 | 8 | `radius` | `f64` | little | spec | the `f64` at object offset 66 is the radius of that bore |

Unstated regions:

- `0..8` (8 B): §7.2 states no field before the position x.
- `24..40` (16 B): §7.2 states no field between position y and bore diameter.
- `48..66` (18 B): §7.2 states no field between the bore diameter and the radius.

## `hole_thread`

Spec §7.2 · layout: byte offsets · size: 1073 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 1045 | 8 | `nominal_diameter` | `f64` | little | spec | \| 1045 \| `f64` nominal thread diameter, in millimetres \| |
| 1053 | 8 | `minor_diameter` | `f64` | little | spec | \| 1053 \| `f64` thread minor diameter, in millimetres \| |
| 1061 | 8 | `major_diameter` | `f64` | little | spec | \| 1061 \| `f64` thread major diameter, in millimetres \| |
| 1069 | 4 | `designation_length` | `u32` | little | spec | \| 1069 \| `u32` thread designation length `k`, in UTF-16 code units \| |

Unstated regions:

- `0..1045` (1045 B): §7.2 states the fields before the thread in the hole_prop_data record.

## `ref_axis`

Spec §6.4 · layout: byte offsets · size: 77 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 1 | `marker` | `u8` | little | spec | object offset 12 is `3`. · value `3` |
| 13 | 24 | `point` | `f64[3]` | little | spec | The three `f64` at offset 13 are a point on the |
| 37 | 24 | `direction` | `f64[3]` | little | spec | axis in model space, and the three `f64` at offset 37 are the unit axis |
| 69 | 8 | `length` | `f64` | little | spec | When present, the `f64` at offset 69 is the finite axis length in |

Unstated regions:

- `0..12` (12 B): §6.4 states no field before the axis marker.
- `61..69` (8 B): §6.4 states no field between the direction and the length.

## `ref_axis_source`

Spec §6.4 · layout: byte offsets · size: 48 B

Offsets are from the start of the block. The start varies with the length of the axis object.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/axis_source.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `class_id` | `bytes[16]` | little | spec | \| 0 \| class identifier `D0 81 00 D6 01 12 CE 11 8E 3B 08 00 36 01 EC 31` \| · value `[208, 129, 0, 214, 1, 18, 206, 17, 142, 59, 8, 0, 54, 1, 236, 49]` |
| 16 | 4 | `opening` | `u32` | little | spec | \| 16 \| `u32` `16` \| · value `16` |
| 20 | 4 | `mark` | `u32` | little | spec | \| 20 \| `u32` `0x80000000` \| · value `2147483648` |
| 24 | 4 | `source` | `u32` | little | spec | \| 24 \| `u32` identifier of the source object \| |
| 28 | 16 | `end_id` | `bytes[16]` | little | spec | \| 28 \| identifier `C0 FD 6A A1 C5 AE CD 11 8B A4 08 00 36 24 FC 01` \| · value `[192, 253, 106, 161, 197, 174, 205, 17, 139, 164, 8, 0, 54, 36, 252, 1]` |
| 44 | 4 | `closing` | `u32` | little | spec | \| 44 \| `u32` `16` \| · value `16` |

## `pattern_group`

Spec §8.1 · layout: byte offsets · size: 341 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 106 | 4 | `fast_pattern_part` | `u32` | little | spec | \| 106 \| `u32` identifier of the `CLSID_JMPart` object with function `JMFastPatternFunction` \| |
| 337 | 4 | `seed` | `u32` | little | spec | \| 337 \| `u32` identifier of the seed feature \| |

Unstated regions:

- `0..106` (106 B): §8.1 states no field before the fast-pattern part identifier.
- `110..337` (227 B): §8.1 states no field between the fast-pattern part identifier and the seed.

## `pattern_group_older`

Spec §8.1 · layout: byte offsets · size: 343 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 107 | 4 | `fast_pattern_part` | `u32` | little | spec | \| 107 \| `u32` identifier of the pattern part \| |
| 339 | 4 | `seed` | `u32` | little | spec | \| 339 \| `u32` identifier of the seed feature \| |

Unstated regions:

- `0..107` (107 B): §8.1 states no field before the pattern part identifier.
- `111..339` (228 B): §8.1 states no field between the pattern part identifier and the seed.

## `mirror_group`

Spec §8.2 · layout: byte offsets · size: 329 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 92 | 4 | `seed_count` | `u32` | little | spec | \| 92 \| `u32` seed count `c` \| |
| 96 | 4 | `first_seed` | `u32` | little | spec | \| 96 \| `c` `u32` seed feature identifiers \| |

Unstated regions:

- `0..92` (92 B): §8.2 states no field before the seed count.
- `100..329` (229 B): Offsets after the seed list move with the seed count c. §8.2 states the copy list identifier at 106 + 4·c and the mirror plane identifier at 325 + 4·c. §8.3 states the function name length at 232 + 4·c.

## `dummy_fast_pattern_slots`

Spec §8.1 · layout: byte offsets · size: 72 B

Offsets start after the counted function name JMGroupDummyFastPatternFunction including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 32 | 4 | `carrier_tag` | `u32` | little | spec | \| 32 \| `u32` `0x10` \| · value `16` |
| 36 | 4 | `carrier_mark` | `u32` | little | spec | \| 36 \| `u32` `0x80000000` \| · value `2147483648` |
| 40 | 4 | `carrier` | `u32` | little | spec | \| 40 \| `u32` identifier of the carrier `CLSID_JMPart` |
| 60 | 4 | `seed_tag` | `u32` | little | spec | \| 60 \| `u32` `0x10` \| · value `16` |
| 64 | 4 | `seed_mark` | `u32` | little | spec | \| 64 \| `u32` `0x80000000` \| · value `2147483648` |
| 68 | 4 | `seed` | `u32` | little | spec | \| 68 \| `u32` identifier of the seed feature \| |

Unstated regions:

- `0..32` (32 B): Self reference triple and GUID.
- `44..60` (16 B): Carrier reference GUID.

## `smart_pattern_group`

Spec §8.3 · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns/occurrences.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 40 | 4 | `first_count` | `u32` | little | spec | \| 40 \| `u32` first count \| |
| 44 | 4 | `second_count` | `u32` | little | spec | \| 44 \| `u32` second count, `1` for a circular pattern \| |

Unstated regions:

- `0..40` (40 B): Fields before the instance counts.

## `smart_pattern_driver`

Spec §8.3 · layout: byte offsets · size: 72 B

Offsets start after the counted function name JMSmartPatternFunction including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `driver` | `u32` | little | spec | \| 68 \| `u32` identifier of the pattern driver |

Unstated regions:

- `0..68` (68 B): Other slots after the function name are not read.

## `pattern_result_group`

Spec §8.3 · layout: byte offsets · size: 56 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 40 | 4 | `entry_count` | `u32` | little | spec | \| 40 \| `u32` entry count `m` \| |
| 44 | 12 | `header` | `u32[3]` | little | spec | \| 44 \| three `u32` header words: `1`, `1`, `1` \| |

Unstated regions:

- `0..40` (40 B): §8.3 states no field before the entry count.

## `reference_plane`

Spec §8.2 · layout: byte offsets · size: 61 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 13 | 24 | `point` | `f64[3]` | little | spec | is mirrored. Its object stores three `f64` at offset 13, a point on the plane, |
| 37 | 24 | `normal` | `f64[3]` | little | spec | and three `f64` at offset 37, the unit plane normal. |

Unstated regions:

- `0..13` (13 B): §8.2 states no field before the plane point.

## `references_collection`

Spec §9.1 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/collection.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 15 | 1 | `form` | `u8` | little | spec | The `u8` at object offset 15 is the form |
| 16 | 4 | `count` | `u32` | little | spec | The `u32` at object offset 16 is the |

Unstated regions:

- `0..15` (15 B): §9.1 states no field before the form byte.

## `assembly_reference`

Spec §9.2 · layout: byte offsets · size: 229 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 14 | 1 | `role` | `u8` | little | spec | \| 14 \| `u8` pattern role: `0x20` for the seed of an assembly pattern, `0x40` for a copy of one, `0` otherwise \| |
| 16 | 4 | `state` | `u32` | little | spec | \| 16 \| `u32` state word: `2` for a grounded occurrence, `1` or `4` for an occurrence that is not grounded \| |
| 113 | 4 | `site` | `u32` | little | spec | \| 113 \| `u32` identifier of the `CLSID_JSite` or `JSite` object of the referenced document \| |
| 125 | 72 | `rotation` | `f64[9]` | little | spec | \| 125 \| nine `f64`: the rotation `R`, row-major \| |
| 197 | 24 | `translation` | `f64[3]` | little | spec | \| 197 \| three `f64`: the translation `t`, in metres \| |
| 221 | 8 | `unit` | `f64` | little | spec | \| 221 \| `f64` `1` \| · value `1.0` |

Unstated regions:

- `0..14` (14 B): §9.2 states no field before the pattern role.
- `15..16` (1 B): §9.2 states no field between the pattern role and the state word.
- `20..113` (93 B): §9.2 states no other field between the state word and the site identifier.
- `117..125` (8 B): §9.2 states no field between the site identifier and the rotation.

## `assembly_reference_middle_tail`

Spec §9.2 · layout: byte offsets · size: 225 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 4 | `state` | `u32` | little | spec | The middle tail starts at offset 109. |
| 109 | 4 | `site` | `u32` | little | spec | The middle tail starts at offset 109. |
| 121 | 72 | `rotation` | `f64[9]` | little | spec | The middle tail starts at offset 109. |
| 193 | 24 | `translation` | `f64[3]` | little | spec | The middle tail starts at offset 109. |
| 217 | 8 | `unit` | `f64` | little | spec | The middle tail starts at offset 109. · value `1.0` |

Unstated regions:

- `0..16` (16 B): §9.2 states no field before the state word.
- `20..109` (89 B): §9.2 states no other field between the state word and the site identifier.
- `113..121` (8 B): §9.2 states no field between the site identifier and the rotation.

## `assembly_reference_early_tail`

Spec §9.2 · layout: byte offsets · size: 217 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 4 | `state` | `u32` | little | spec | The earlier tail starts at offset 101. |
| 101 | 4 | `site` | `u32` | little | spec | The earlier tail starts at offset 101. |
| 113 | 72 | `rotation` | `f64[9]` | little | spec | The earlier tail starts at offset 101. |
| 185 | 24 | `translation` | `f64[3]` | little | spec | The earlier tail starts at offset 101. |
| 209 | 8 | `unit` | `f64` | little | spec | The earlier tail starts at offset 101. · value `1.0` |

Unstated regions:

- `0..16` (16 B): §9.2 states no field before the state word.
- `20..101` (81 B): §9.2 states no other field between the state word and the site identifier.
- `105..113` (8 B): §9.2 states no field between the site identifier and the rotation.

## `occurrence_structure_header`

Spec §9.4 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 4 | `count` | `u32` | little | spec | A 20-byte header holds a `u32` item count `n` at offset 16. |

Unstated regions:

- `0..16` (16 B): §9.4 states no field before the entry count.

## `file_moniker`

Spec §9.3 · layout: byte offsets · size: 22 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `clsid` | `bytes[16]` | little | spec | \| 0 \| the file moniker CLSID `{00000303-0000-0000-C000-000000000046}` \| · value `[3, 3, 0, 0, 0, 0, 0, 0, 192, 0, 0, 0, 0, 0, 0, 70]` |
| 16 | 2 | `up_level` | `u16` | little | spec | \| 16 \| `u16` up-level count, `0` \| |
| 18 | 4 | `path_len` | `u32` | little | spec | \| 18 \| `u32` byte count `n` \| |

## `attachments_header`

Spec §9.3 · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/attachments.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `guid` | `bytes[16]` | little | spec | starts with the 16-byte identifier `b09dd8deb645ce11b3070800363a1e02` · value `[176, 157, 216, 222, 182, 69, 206, 17, 179, 7, 8, 0, 54, 58, 30, 2]` |
| 16 | 4 | `version` | `u32` | little | spec | a `u32` version (`5` up to release 220, `7` from release 221) |
| 20 | 4 | `site_count` | `u32` | little | spec | the site record count, the direct occurrence count |
| 24 | 4 | `occ_count` | `u32` | little | spec | the site record count, the direct occurrence count |
| 28 | 4 | `total_site_count` | `u32` | little | spec | the total referenced document count, and the total occurrence count. |
| 32 | 4 | `total_occ_count` | `u32` | little | spec | the total referenced document count, and the total occurrence count. |

Unstated regions:

- `36..48` (12 B): Trailing header bytes before the first site record.

## `assembly_ground`

Spec §9.6 · layout: byte offsets · size: 116 B

The size is the length through the unit word; an object can be longer.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `reference` | `u32` | little | spec | \| 8 \| `u32` identifier of the grounded `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 72 | `rotation` | `f64[9]` | little | spec | \| 12 \| nine `f64`: the rotation of the occurrence, row-major \| |
| 84 | 24 | `translation` | `f64[3]` | little | spec | \| 84 \| three `f64`: the translation of the occurrence, in metres \| |
| 108 | 8 | `unit` | `f64` | little | spec | \| 108 \| `f64` `1` \| · value `1.0` |

Unstated regions:

- `0..8` (8 B): §9.6 states no field before the occurrence identifier.

## `assembly_planar`

Spec §9.7 · layout: byte offsets · size: 52 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| identifier of the first operand `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 4 | `operand_second` | `u32` | little | spec | \| 12 \| identifier of the second operand `CLSID_JAsmReference` object \| |
| 16 | 4 | `pick_first` | `u32` | little | spec | \| 16 \| identifier of the `CLSID_JMembassy` pick object of the first operand \| |
| 20 | 4 | `pick_second` | `u32` | little | spec | \| 20 \| identifier of the `CLSID_JMembassy` pick object of the second operand \| |
| 32 | 8 | `offset` | `f64` | little | spec | \| 32 \| `f64` offset between the two planes, in metres \| |
| 40 | 4 | `one` | `u32` | little | spec | \| 40 \| `u32` relation state \| |
| 44 | 4 | `flags` | `u32` | little | spec | \| 44 \| `u32` flags: bit `0x2` is set when the plane normals oppose and clear when they point the same way \| |
| 48 | 4 | `dimension` | `u32` | little | spec | \| 48 \| `u32` identifier of the `CLSID_JDim` object of the offset \| |

Unstated regions:

- `0..8` (8 B): §9.7 states no field before the first operand.
- `24..32` (8 B): §9.7 states no field between the pick identifiers and offset 32.

## `assembly_axial`

Spec §9.7 · layout: byte offsets · size: 64 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| identifier of the first operand `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 4 | `operand_second` | `u32` | little | spec | \| 12 \| identifier of the second operand `CLSID_JAsmReference` object \| |
| 16 | 4 | `pick_first` | `u32` | little | spec | \| 16 \| identifier of the `CLSID_JMembassy` pick object of the first operand \| |
| 20 | 4 | `pick_second` | `u32` | little | spec | \| 20 \| identifier of the `CLSID_JMembassy` pick object of the second operand \| |
| 32 | 4 | `one` | `u32` | little | spec | \| 32 \| `u32` relation state \| |
| 36 | 4 | `flags` | `u32` | little | spec | \| 36 \| `u32` flags \| |
| 40 | 8 | `offset` | `f64` | little | spec | \| 40 \| `f64` parallel-axis offset, in metres \| |
| 52 | 4 | `tail` | `u32` | little | spec | \| 52 \| `u32` `1` \| · value `1` |

Unstated regions:

- `0..8` (8 B): §9.7 states no field before the first operand.
- `24..32` (8 B): §9.7 states no field between the pick identifiers and offset 32.
- `48..52` (4 B): §9.7 states these bytes as zero.
- `56..64` (8 B): §9.7 states these bytes as zero.

## `assembly_axial_compact`

Spec §9.7 · layout: byte offsets · size: 56 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| identifier of the first operand `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 4 | `operand_second` | `u32` | little | spec | \| 12 \| identifier of the second operand `CLSID_JAsmReference` object \| |
| 16 | 4 | `pick_first` | `u32` | little | spec | \| 16 \| identifier of the `CLSID_JMembassy` pick object of the first operand \| |
| 20 | 4 | `pick_second` | `u32` | little | spec | \| 20 \| identifier of the `CLSID_JMembassy` pick object of the second operand \| |
| 32 | 4 | `one` | `u32` | little | spec | \| 32 \| `u32` relation state \| |
| 36 | 4 | `flags` | `u32` | little | spec | \| 36 \| `u32` flags \| |
| 40 | 8 | `offset` | `f64` | little | spec | \| 40 \| `f64` parallel-axis offset, in metres \| |
| 52 | 4 | `tail` | `u32` | little | spec | The word at offset 52 takes the values `0`, `1` and `3`. |

Unstated regions:

- `0..8` (8 B): §9.7 states no field before the first operand.
- `24..32` (8 B): §9.7 states no field between the pick identifiers and offset 32.
- `48..52` (4 B): §9.7 states these bytes as zero.

## `assembly_tangent`

Spec §9.7 · layout: byte offsets · size: 60 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| identifier of the first operand `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 4 | `operand_second` | `u32` | little | spec | \| 12 \| identifier of the second operand `CLSID_JAsmReference` object \| |
| 16 | 4 | `pick_first` | `u32` | little | spec | \| 16 \| identifier of the `CLSID_JMembassy` pick object of the first operand \| |
| 20 | 4 | `pick_second` | `u32` | little | spec | \| 20 \| identifier of the `CLSID_JMembassy` pick object of the second operand \| |
| 32 | 4 | `one` | `u32` | little | spec | \| 32 \| `u32` relation state \| |
| 36 | 4 | `flags` | `u32` | little | spec | \| 36 \| `u32` flags \| |
| 40 | 4 | `dimension` | `u32` | little | spec | \| 40 \| `u32` identifier of the `CLSID_JDim` object of the relation \| |
| 52 | 4 | `tail` | `u32` | little | spec | \| 52 \| `u32` `4` \| · value `4` |

Unstated regions:

- `0..8` (8 B): §9.7 states no field before the first operand.
- `24..32` (8 B): §9.7 states no field between the pick identifiers and offset 32.
- `44..52` (8 B): §9.7 states these bytes as zero.
- `56..60` (4 B): §9.7 states these bytes as zero.

## `assembly_angular_operand`

Spec §9.8 · layout: byte offsets · size: 13 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `reference` | `u32` | little | spec | identifier of an operand `CLSID_JAsmReference` object, the `u32` identifier of |
| 4 | 4 | `pick` | `u32` | little | spec | its `CLSID_JMembassy` pick object, a direction byte, and the operand identifier |
| 8 | 1 | `tag` | `u8` | little | spec | its `CLSID_JMembassy` pick object, a direction byte, and the operand identifier |
| 9 | 4 | `reference_again` | `u32` | little | spec | its `CLSID_JMembassy` pick object, a direction byte, and the operand identifier |

## `assembly_angular`

Spec §9.8 · layout: byte offsets · size: 54 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 13 | `first_group` | `bytes[13]` | little | spec | operand groups of 13 bytes, at offsets 8 and 21. A group is the `u32` |
| 21 | 13 | `second_group` | `bytes[13]` | little | spec | operand groups of 13 bytes, at offsets 8 and 21. A group is the `u32` |
| 34 | 8 | `angle` | `f64` | little | spec | \| 34 \| `f64` angle between the two picked entities, in radians \| |
| 42 | 4 | `one` | `u32` | little | spec | \| 42 \| `u32` relation state \| |
| 46 | 4 | `flags` | `u32` | little | spec | \| 46 \| `u32` flags \| |
| 50 | 4 | `dimension` | `u32` | little | spec | \| 50 \| `u32` identifier of the `CLSID_JDim` object of the angle \| |

Unstated regions:

- `0..8` (8 B): §9.8 states no field before the first operand group.

## `assembly_angular_three_picks`

Spec §9.8 · layout: byte offsets · size: 50 B

The 54-byte form appends the dimension identifier at offset 50.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| `u32` identifier of the first operand `CLSID_JAsmReference` object \| |
| 12 | 4 | `pick_first` | `u32` | little | spec | \| 12 \| `u32` identifier of the first operand pick \| |
| 16 | 1 | `direction_first` | `u8` | little | spec | \| 16 \| `u8` first control byte; value `2`, meaning unsettled \| · value `2` |
| 17 | 4 | `zero` | `u32` | little | spec | \| 17 \| `u32` word with value `0` \| · value `0` |
| 21 | 4 | `operand_second` | `u32` | little | spec | \| 21 \| `u32` identifier of the second operand `CLSID_JAsmReference` object \| |
| 25 | 4 | `pick_second` | `u32` | little | spec | \| 25 \| `u32` identifier of the second operand pick \| |
| 29 | 1 | `direction_second` | `u8` | little | spec | \| 29 \| `u8` second control byte; value `0x12`, meaning unsettled \| · value `18` |
| 30 | 4 | `pick_third` | `u32` | little | spec | \| 30 \| `u32` third pick identifier; role unsettled \| |
| 34 | 8 | `angle` | `f64` | little | spec | \| 34 \| `f64` angle between the two picked entities, in radians \| |
| 42 | 4 | `state` | `u32` | little | spec | \| 42 \| `u32` relation state \| |
| 46 | 4 | `flags` | `u32` | little | spec | \| 46 \| `u32` flags \| |

Unstated regions:

- `0..8` (8 B): §9.8 states no field before the first operand.

## `file_moniker_extension`

Spec §9.3 · layout: byte offsets · size: 30 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 20 | `reserved` | `bytes[20]` | little | spec | \| 0 \| 20 reserved bytes \| |
| 20 | 4 | `size` | `u32` | little | spec | \| 20 \| `u32` size `s` of the remaining extension, `0` when the moniker stores no Unicode path \| |
| 24 | 4 | `path_bytes` | `u32` | little | spec | \| 24 \| `u32` byte count `m` of the Unicode path; `s` is `m` + 6 \| |
| 28 | 2 | `key` | `u16` | little | spec | \| 28 \| `u16` key value \| |

## `parts_lite_body_entry`

Spec §12.2 · layout: byte offsets · size: 32 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/parts_lite.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `bytes[4]` | little | spec | \| 0 \| ASCII `QQQQ` \| · value `"QQQQ"` |
| 4 | 4 | `marker_word` | `u32` | little | spec | \| 4 \| `u32` `8` \| · value `8` |
| 8 | 4 | `flags` | `u32` | little | spec | \| 8 \| `u32` flag word \| |
| 12 | 4 | `word_a` | `u32` | little | spec | \| 12 \| `u32` \| |
| 16 | 4 | `kind` | `u32` | little | spec | \| 16 \| `u32` entry kind: `1` first design body, `2` construction body, `15` design body added after the first \| |
| 20 | 4 | `body_id` | `u32` | little | spec | \| 20 \| `u32` body identifier \| |
| 24 | 4 | `ordinal` | `u32` | little | spec | \| 24 \| `u32` entry ordinal \| |
| 28 | 4 | `name_count` | `u32` | little | spec | \| 28 \| `u32` feature name count `n` \| |

## `parts_lite_older_body_entry`

Spec §12.2 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/parts_lite.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `magic` | `bytes[4]` | little | spec | \| 0 \| ASCII `QQQQ`, older entry \| · value `"QQQQ"` |
| 4 | 4 | `marker_word` | `u32` | little | spec | \| 4 \| `u32` `4` \| · value `4` |
| 8 | 4 | `flags` | `u32` | little | spec | \| 8 \| `u32` flag word of the older entry \| |
| 12 | 4 | `kind` | `u32` | little | spec | \| 12 \| `u32` older entry kind: `1` design body, `2` construction body \| |
| 16 | 4 | `body_id` | `u32` | little | spec | \| 16 \| `u32` body identifier of the older entry \| |
| 20 | 4 | `name_count` | `u32` | little | spec | \| 20 \| `u32` older feature name count `n` \| |

## `parts_lite_body_name`

Spec §12.2 · layout: byte offsets · size: 80 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/parts_lite.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 76 | 4 | `count` | `u32` | little | spec | \| 76 \| `u32` body name count `k` \| |

Unstated regions:

- `0..76` (76 B): §12.2 states no field between the end of the feature name and the body name count.

## `assembly_plane_pick`

Spec §9.7 · layout: byte offsets · size: 71 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `marker` | `u16` | little | spec | \| 8 \| `u16` pick marker `0x280C` \| · value `10252` |
| 22 | 1 | `tag` | `u8` | little | spec | \| 22 \| byte `14` \| · value `14` |
| 23 | 24 | `point` | `f64[3]` | little | spec | \| 23 \| three `f64` coordinates of a point on the plane, in metres \| |
| 47 | 24 | `normal` | `f64[3]` | little | spec | \| 47 \| three `f64` components of the outward unit normal \| |

Unstated regions:

- `0..8` (8 B): Object frame.
- `10..22` (12 B): Bytes 10 and 11 vary per pick; bytes 12 through 21 are unspecified pick header fields.

## `assembly_axis_pick`

Spec §9.7 · layout: byte offsets · size: 71 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `marker` | `u16` | little | spec | \| 8 \| `u16` pick marker `0x280C` \| · value `10252` |
| 22 | 1 | `tag` | `u8` | little | spec | byte `3` or `23` at offset 22. |
| 23 | 24 | `point` | `f64[3]` | little | spec | three `f64` coordinates of a point on the axis at offset 23, in metres |
| 47 | 24 | `direction` | `f64[3]` | little | spec | three `f64` components of the unit axis direction at offset 47. |

Unstated regions:

- `0..8` (8 B): Object frame.
- `10..22` (12 B): Bytes 10 and 11 vary per pick; bytes 12 through 21 are unspecified pick header fields.

## `assembly_point`

Spec §9.9 · layout: byte offsets · size: 62 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. |
| 12 | 4 | `pick_first` | `u32` | little | spec | An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. |
| 16 | 1 | `selector_first` | `u8` | little | spec | An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. |
| 17 | 4 | `operand_second` | `u32` | little | spec | An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. |
| 21 | 4 | `pick_second` | `u32` | little | spec | An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. |
| 25 | 1 | `selector_second` | `u8` | little | spec | An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. |
| 26 | 4 | `state` | `u32` | little | spec | The `u32` at offset 26 holds the |
| 30 | 4 | `flags` | `u32` | little | spec | An object of class `CLSID_JAsmPointConstraint` or `JAsmPointConstraint` is 62 bytes long. |

Unstated regions:

- `0..8` (8 B): No field is stated in this range.
- `34..62` (28 B): No field is stated in this range. The 34-byte form ends before it.

## `assembly_gear`

Spec §9.10 · layout: byte offsets · size: 41 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 12 | 4 | `operand_second` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 16 | 4 | `pick_first` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 20 | 4 | `pick_second` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 24 | 4 | `ratio_first` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 28 | 4 | `ratio_second` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 32 | 4 | `one` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 36 | 4 | `flags` | `u32` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |
| 40 | 1 | `mode` | `u8` | little | spec | An object of class `CLSID_JAsmGearConstraint` or `JAsmGearConstraint` is 41 bytes long. |

Unstated regions:

- `0..8` (8 B): No field is stated in this range.

## `assembly_ratio_value`

Spec §9.10 · layout: byte offsets · size: 16 B

The size ends after the value; the object can be longer.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 8 | `value` | `f64` | little | spec | has class `CLSID_JDoubleValue` and stores its dimensionless `f64` value at |

Unstated regions:

- `0..8` (8 B): No field is stated in this range.

## `assembly_rigid_set`

Spec §9.11 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `state` | `u32` | little | spec | A `CLSID_SEAssemblyRigidSetConstraint` object is 28 bytes long. |
| 20 | 8 | `references` | `u32[2]` | little | spec | A `CLSID_SEAssemblyRigidSetConstraint` object is 28 bytes long. |

Unstated regions:

- `0..8` (8 B): No field is stated in this range.
- `12..20` (8 B): No field is stated in this range.

## `assembly_coordinate_system`

Spec §9.11 · layout: byte offsets · size: 180 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 8 | `references_first` | `u32[2]` | little | spec | A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long. |
| 16 | 8 | `picks_first` | `u32[2]` | little | spec | A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long. |
| 24 | 4 | `state` | `u32` | little | spec | A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long. |
| 60 | 8 | `references_second` | `u32[2]` | little | spec | A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long. |
| 68 | 8 | `picks_second` | `u32[2]` | little | spec | A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long. |
| 124 | 8 | `references_third` | `u32[2]` | little | spec | A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long. |
| 132 | 8 | `picks_third` | `u32[2]` | little | spec | A `CLSID_JAsmCoordinateSystemConstraint` object is 180 bytes long. |

Unstated regions:

- `0..8` (8 B): No field is stated in this range.
- `28..60` (32 B): No field is stated in this range.
- `76..124` (48 B): No field is stated in this range.
- `140..180` (40 B): No field is stated in this range.

## `assembly_center_plane`

Spec §9.11 · layout: byte offsets · size: 52 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 16 | `references` | `u32[4]` | little | spec | A `CLSID_SECenterPlaneConstraint` object is 52 bytes long. |
| 24 | 16 | `picks` | `u32[4]` | little | spec | A `CLSID_SECenterPlaneConstraint` object is 52 bytes long. |
| 40 | 4 | `state` | `u32` | little | spec | The `u32` at offset 40 holds the relation state. |

Unstated regions:

- `0..8` (8 B): No field is stated in this range.
- `44..52` (8 B): No field is stated in this range.

## `sheet_dimension_pair`

Spec §14.2 · layout: byte offsets · size: 16 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `height` | `f64` | little | spec | \| 0 \| `f64` height in metres \| |
| 8 | 8 | `width` | `f64` | little | spec | \| 8 \| `f64` width in metres \| |

## `sheet_name_header`

Spec §14.2 · layout: byte offsets · size: 4 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `code_units` | `u32` | little | spec | the count is at offset 0 and the text starts |

## `working_sheet_reference_prefix`

Spec §14.2 · layout: byte offsets · size: 12 B

The size ends after the first reference. Further references follow.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `first_reference` | `u32` | little | spec | sheet, the initial sequence of four-byte object references starts at object |

Unstated regions:

- `0..8` (8 B): PSM object frame.

## `sheet_collection_prefix`

Spec §14.3 · layout: byte offsets · size: 36 B

Prefix through the view-section count; variable view-section references follow.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `background_count` | `u32` | little | spec | The background count is at object offset 12; |
| 16 | 16 | `background_references` | `u32[4]` | little | spec | its four references start at offset 16. |
| 32 | 4 | `view_section_count` | `u32` | little | spec | The view-section count is at offset 32; |

Unstated regions:

- `0..12` (12 B): Object frame and unresolved prefix.

## `sheet_collection_entry`

Spec §14.3 · layout: byte offsets · size: 5 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `sheet` | `u32` | little | spec | `u32` sheet reference at offset 0 |
| 4 | 1 | `reserved` | `u8` | little | spec | and a zero byte at offset 4. |

## `working_sheet_group_prefix`

Spec §14.3 · layout: byte offsets · size: 12 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `count` | `u32` | little | spec | `u32` count is at object offset 8. |

Unstated regions:

- `0..8` (8 B): PSM frame or unresolved prefix.

## `drawing_view_set`

Spec §14.3 · layout: byte offsets · size: 24 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `identity` | `u32` | little | spec | its own object identity at offset 4 |
| 8 | 4 | `sheet` | `u32` | little | spec | a sheet reference at offset 8 |
| 12 | 4 | `reserved` | `u32` | little | spec | a zero word at offset 12 |
| 16 | 4 | `count` | `u32` | little | spec | 1 at offset 16 |
| 20 | 4 | `sheet_view` | `u32` | little | spec | a `SheetView` reference at offset 20 |

Unstated regions:

- `0..4` (4 B): PSM frame or unresolved prefix.

## `sheet_reference_end`

Spec §14.2 · layout: byte offsets · size: 8 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `terminator` | `u32` | little | spec | The reference sequence ends with a zero `u32` at `E`. |
| 4 | 4 | `form` | `u32` | little | spec | The word at |

## `sheet_name_locator`

Spec §14.2 · layout: byte offsets · size: 49 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 48 | 1 | `extension` | `u8` | little | spec | A byte at `D + 48` selects the |

Unstated regions:

- `0..48` (48 B): Dimension pair and unresolved properties. Relative to D.

## `sheet_short_dimension_prefix`

Spec §14.2 · layout: byte offsets · size: 36 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 20 | 8 | `height` | `f64` | little | spec | \| 0 \| `f64` height in metres \| |
| 28 | 8 | `width` | `f64` | little | spec | \| 8 \| `f64` width in metres \| |

Unstated regions:

- `0..20` (20 B): Reference-sequence terminator, prefix-form selector, and opaque property block. Relative to E.

## `sheet_long_dimension_prefix`

Spec §14.2 · layout: byte offsets · size: 126 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 110 | 8 | `height` | `f64` | little | spec | \| 0 \| `f64` height in metres \| |
| 118 | 8 | `width` | `f64` | little | spec | \| 8 \| `f64` width in metres \| |

Unstated regions:

- `0..110` (110 B): Reference-sequence terminator, prefix-form selector, and opaque property block. Relative to E.

## `sheet_short_name_prefix`

Spec §14.2 · layout: byte offsets · size: 61 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 57 | 4 | `name_count` | `u32` | little | spec | Zero puts the name count at `D + 57` |

Unstated regions:

- `0..57` (57 B): Dimension pair, name-prefix selector, and unresolved properties. Relative to D.

## `sheet_long_name_prefix`

Spec §14.2 · layout: byte offsets · size: 79 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 75 | 4 | `name_count` | `u32` | little | spec | puts the name count at `D + 75` |

Unstated regions:

- `0..75` (75 B): Dimension pair, name-prefix selector, 18-byte extension, and unresolved properties. Relative to D.

## `drawing_view_623_prefix`

Spec §14.4 · layout: byte offsets · size: 291 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 50 | 8 | `diagonal_x` | `f64` | little | spec | 50, 82 and 114. |
| 82 | 8 | `diagonal_y` | `f64` | little | spec | 50, 82 and 114. |
| 114 | 8 | `diagonal_z` | `f64` | little | spec | 50, 82 and 114. |
| 122 | 8 | `x` | `f64` | little | spec | in metres at body offsets 122 and 130. |
| 130 | 8 | `y` | `f64` | little | spec | in metres at body offsets 122 and 130. |
| 146 | 8 | `scale` | `f64` | little | spec | The scale factor at body offset 146 |
| 267 | 8 | `later_numeric_1` | `f64` | little | spec | offsets 267, 275 and 283 have unresolved meanings |
| 275 | 8 | `later_numeric_2` | `f64` | little | spec | offsets 267, 275 and 283 have unresolved meanings |
| 283 | 8 | `later_numeric_3` | `f64` | little | spec | offsets 267, 275 and 283 have unresolved meanings |

Unstated regions:

- `0..50` (50 B): Unresolved view prefix.
- `58..82` (24 B): Unresolved matrix entries.
- `90..114` (24 B): Unresolved matrix entries.
- `138..146` (8 B): Unresolved coordinate.
- `154..267` (113 B): Unresolved view properties.

## `drawing_view_header`

Spec §14.4 · layout: byte offsets · size: 34 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 1 | 1 | `kind` | `u8` | little | spec | The view header stores |
| 9 | 4 | `related_kind` | `u32` | little | spec | The view header stores |
| 30 | 4 | `label_bytes` | `u32` | little | spec | The view header stores |

Unstated regions:

- `0..1` (1 B): Unresolved view properties.
- `2..9` (7 B): Unresolved view properties.
- `13..30` (17 B): Unresolved view properties.

## `drawing_view_numeric`

Spec §14.4 · layout: byte offsets · size: 104 B

Offsets are relative to the numeric base after the two counted UTF-16LE strings and four unresolved bytes.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `diagonal_x` | `f64` | little | spec | The numeric base follows |
| 32 | 8 | `diagonal_y` | `f64` | little | spec | The numeric base follows |
| 64 | 8 | `diagonal_z` | `f64` | little | spec | The numeric base follows |
| 72 | 8 | `x` | `f64` | little | spec | The numeric base follows |
| 80 | 8 | `y` | `f64` | little | spec | The numeric base follows |
| 96 | 8 | `scale` | `f64` | little | spec | The numeric base follows |

Unstated regions:

- `8..32` (24 B): Unresolved numeric fields.
- `40..64` (24 B): Unresolved numeric fields.
- `88..96` (8 B): Unresolved numeric fields.

## `drawing_view_orientation`

Spec §14.4 · layout: byte offsets · size: 373 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 50 | 8 | `numeric_base` | `f64` | little | spec | the numeric base is at body offset 50 |
| 365 | 8 | `rotation` | `f64` | little | spec | body offset 365, in radians |

Unstated regions:

- `0..50` (50 B): View prefix.
- `58..365` (307 B): Numeric prefix and unresolved view fields.

## `occurrence_structure_head`

Spec §9.4 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `flags` | `u32` | little | spec | \| 0 \| `u32` flags \| |
| 4 | 4 | `detail` | `u32` | little | spec | \| 4 \| `u32` detail \| |
| 8 | 4 | `object` | `u32` | little | spec | \| 8 \| `u32` identifier of the `CLSID_JAsmReference` object (§9.2) \| |

## `occurrence_structure_placement`

Spec §9.4 · layout: byte offsets · size: 160 B

The placement block of a structure entry. It states no visibility.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `head` | `u32[2]` | little | spec | A structure placement block has 160 bytes |
| 8 | 20 | `words` | `u32[5]` | little | spec | A structure placement block has 160 bytes |
| 28 | 128 | `values` | `f64[16]` | little | spec | A structure placement block has 160 bytes |
| 156 | 4 | `last` | `u32` | little | spec | A structure placement block has 160 bytes |

## `occurrence_structure_property`

Spec §9.4 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `key` | `u32` | little | spec | `p` pairs of two `u32` |
| 4 | 4 | `zero` | `u32` | little | spec | The second value of a pair is `0`. · value `0` |

## `asm_pattern`

Spec §9.14 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/pattern.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 4 | `seed` | `u32` | little | spec | \| 16 \| `u32` identifier of the seed `CLSID_JAsmReference` object \| |
| 20 | 4 | `layout` | `u32` | little | spec | \| 20 \| `u32` identifier of the `CLSID_JPattern2d` object of the layout sketch \| |

Unstated regions:

- `0..16` (16 B): §9.14 states no field before the seed.

## `asm_pattern_occurrence`

Spec §9.14 · layout: byte offsets · size: 40 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/pattern.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `second_index` | `u32` | little | spec | \| 12 \| `u32` index of the copy along the second run \| |
| 16 | 4 | `first_index` | `u32` | little | spec | \| 16 \| `u32` index of the copy along the first run; for a circular pattern, the index of the copy \| |
| 24 | 4 | `seed` | `u32` | little | spec | \| 24 \| `u32` identifier of the seed `CLSID_JAsmReference` object \| |
| 36 | 4 | `reference` | `u32` | little | spec | \| 36 \| `u32` identifier of the `CLSID_JAsmReference` object of the copy \| |

Unstated regions:

- `0..12` (12 B): §9.14 states no field before the second index.
- `20..24` (4 B): §9.14 states no field between the first index and the seed.
- `28..36` (8 B): §9.14 states no field between the seed and the copy.

## `assembly_copy_header`

Spec §9.16 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `name_units` | `u32` | little | spec | \| 12 \| `u32` name code-unit count `n` \| |

Unstated regions:

- `0..12` (12 B): Object frame and four bytes.

## `assembly_copy_links`

Spec §9.16 · layout: byte offsets · size: 32 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `kind` | `u32` | little | spec | The `u32` at `T` + 0 is the copy kind |
| 4 | 4 | `reference` | `u32` | little | spec | The `u32` at `T` + 4 names a |
| 8 | 4 | `plane` | `u32` | little | spec | For a mirror copy, the `u32` at `T` + 8 |
| 28 | 4 | `excluded_count` | `u32` | little | spec | at `T` + 28. It names the excluded seeds. |

Unstated regions:

- `12..28` (16 B): 16 zero bytes follow the plane identifier.

## `assembly_copy_external`

Spec §9.16 · layout: byte offsets · size: 251 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/mirror.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 56 | 4 | `flags` | `u32` | little | spec | \| 56 \| `u32` flags; bit `0x4` is set for a rotated part and clear for a mirrored part \| |
| 68 | 72 | `rotation` | `f64[9]` | little | spec | \| 68 \| nine `f64`: the rotation of the seed, row-major as in §9.2 \| |
| 140 | 24 | `translation` | `f64[3]` | little | spec | \| 140 \| three `f64`: the translation of the seed, in metres \| |
| 164 | 8 | `unit` | `f64` | little | spec | \| 164 \| `f64` `1` \| |
| 172 | 1 | `copy_flag` | `u8` | little | spec | \| 172 \| copy-mode byte `1` \| |
| 175 | 4 | `part_plane_kind` | `u32` | little | spec | \| 175 \| `u32` kind of the part plane \| |
| 179 | 24 | `part_plane_point` | `f64[3]` | little | spec | \| 179 \| three `f64`: a point on the part plane, in metres \| |
| 203 | 24 | `part_plane_normal` | `f64[3]` | little | spec | \| 203 \| three `f64`: the unit normal of the part plane \| |
| 227 | 24 | `part_plane_x_axis` | `f64[3]` | little | spec | \| 227 \| three `f64`: a unit direction of the part plane \| |

Unstated regions:

- `0..56` (56 B): Object frame and unread header.
- `60..68` (8 B): Unread words.
- `173..175` (2 B): Unread copy controls.

## `assembly_plane_header`

Spec §9.16 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/mirror.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `tag` | `u32` | little | spec | `u32 0x4101` at offset 8 · value `16641` |
| 12 | 4 | `name_units` | `u32` | little | spec | name code-unit count at offset 12. |

Unstated regions:

- `0..8` (8 B): Object frame.

## `assembly_plane_tail`

Spec §9.16 · layout: byte offsets · size: 80 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/mirror.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `header` | `bytes[8]` | little | spec | \| 0 \| header bytes `01 19 00 07 00 00 00 0E` \| · value `[1, 25, 0, 7, 0, 0, 0, 14]` |
| 8 | 24 | `point` | `f64[3]` | little | spec | \| 8 \| three `f64`: a point on the assembly plane, in metres \| |
| 32 | 24 | `normal` | `f64[3]` | little | spec | \| 32 \| three `f64`: the unit normal of the assembly plane \| |
| 56 | 24 | `x_axis` | `f64[3]` | little | spec | \| 56 \| three `f64`: an orthogonal unit X-axis of the assembly plane \| |

## `drawing_dimension_header`

Spec §14.5 · layout: byte offsets · size: 156 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `kind` | `u16` | little | spec | 257 selects linear, 258 radius, 259 angular and 261 diameter. |
| 63 | 4 | `text_offset_x` | `f32` | little | spec | The text offset is two f32 fields |
| 67 | 4 | `text_offset_y` | `f32` | little | spec | The text offset is two f32 fields |
| 136 | 4 | `reference_count` | `u32` | little | spec | The dimension numeric base |
| 140 | 4 | `member` | `u32` | little | spec | The dimension member reference |

Unstated regions:

- `2..63` (61 B): Unresolved dimension fields.
- `71..136` (65 B): Unresolved dimension fields.
- `144..156` (12 B): Unresolved dimension fields.

## `drawing_dimension_reference`

Spec §14.5 · layout: byte offsets · size: 38 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 22 | 4 | `member` | `u32` | little | spec | entry can name a second member association |

Unstated regions:

- `0..22` (22 B): Unresolved reference fields.
- `26..38` (12 B): Unresolved reference fields.

## `drawing_dimension_value`

Spec §14.5 · layout: byte offsets · size: 97 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `measured` | `f64` | little | spec | The dimension numeric base |
| 16 | 8 | `anchor_x` | `f64` | little | spec | Anchor coordinates |
| 24 | 8 | `anchor_y` | `f64` | little | spec | Anchor coordinates |
| 65 | 8 | `radial_copy` | `f64` | little | spec | The dimension numeric base |
| 89 | 8 | `linear_copy` | `f64` | little | spec | The dimension numeric base |

Unstated regions:

- `8..16` (8 B): Unresolved dimension fields.
- `32..65` (33 B): Unresolved dimension fields.
- `73..89` (16 B): Unresolved dimension fields.

## `drawing_member_association`

Spec §14.5 · layout: byte offsets · size: 11 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 5 | 1 | `form` | `u8` | little | spec | The member association list · value `1` |
| 6 | 4 | `count` | `u32` | little | spec | The member association list |

Unstated regions:

- `0..5` (5 B): Unresolved member association fields.
- `10..11` (1 B): Unresolved member association byte.

## `drawing_member_entry`

Spec §14.5 · layout: byte offsets · size: 9 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `member` | `u32` | little | spec | Each member entry |
| 4 | 1 | `tag` | `u8` | little | spec | Each member entry · value `16` |
| 5 | 4 | `target` | `u32` | little | spec | Each member entry |

## `drawing_view_members`

Spec §14.5 · layout: byte offsets · size: 250 B

Offsets are relative to the drawing view numeric base.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 244 | 1 | `form` | `u8` | little | spec | A drawing view stores the same entry grammar · value `3` |
| 245 | 4 | `count` | `u32` | little | spec | A drawing view stores the same entry grammar |

Unstated regions:

- `0..244` (244 B): Numeric fields in drawing_view_numeric and unresolved view fields.
- `249..250` (1 B): Unresolved view member byte.

## `drawing_edge_broker`

Spec §14.5 · layout: byte offsets · size: 82 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 73 | 4 | `occurrence` | `u32` | little | spec | The edge broker stores |
| 78 | 4 | `count` | `u32` | little | spec | The edge broker stores |

Unstated regions:

- `0..73` (73 B): Unresolved edge broker fields.
- `77..78` (1 B): Unresolved edge broker byte.

## `drawing_curve_table`

Spec §14.6 · layout: byte offsets · size: 90 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 8 | `half_x` | `f64` | little | spec | The view curve table |
| 12 | 8 | `half_y` | `f64` | little | spec | The view curve table |
| 20 | 8 | `half_z` | `f64` | little | spec | The view curve table |
| 28 | 8 | `direction_x` | `f64` | little | spec | The view curve table |
| 36 | 8 | `direction_y` | `f64` | little | spec | The view curve table |
| 44 | 8 | `direction_z` | `f64` | little | spec | The view curve table |
| 52 | 8 | `x_direction_x` | `f64` | little | spec | The view curve table |
| 60 | 8 | `x_direction_y` | `f64` | little | spec | The view curve table |
| 68 | 8 | `x_direction_z` | `f64` | little | spec | The view curve table |
| 86 | 4 | `entry_count` | `u32` | little | spec | the `u32` count of prefix entries |

Unstated regions:

- `0..4` (4 B): Unresolved prefix.
- `76..86` (10 B): Unresolved fields.

## `drawing_curve_table_entry`

Spec §14.6 · layout: byte offsets · size: 33 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 33 | `content` | `bytes[33]` | little | spec | Each prefix entry has 33 bytes |

## `drawing_curve_group_list`

Spec §14.6 · layout: byte offsets · size: 5 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 1 | 4 | `group_count` | `u32` | little | spec | The curve group list follows the prefix entries |

Unstated regions:

- `0..1` (1 B): Unresolved byte.

## `drawing_curve_group`

Spec §14.6 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `marker` | `u32` | little | spec | A curve group starts with · value `4294967295` |
| 8 | 4 | `count` | `u32` | little | spec | A curve group starts with |

Unstated regions:

- `0..4` (4 B): Unresolved group reference.

## `drawing_curve_group_tail`

Spec §14.6 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first` | `u32` | little | spec | Two zero words and a pair count follow |
| 4 | 4 | `second` | `u32` | little | spec | Two zero words and a pair count follow |
| 8 | 4 | `pair_count` | `u32` | little | spec | Two zero words and a pair count follow |

## `drawing_curve_line`

Spec §14.6 · layout: byte offsets · size: 54 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | The view curve table |
| 1 | 8 | `x` | `f64` | little | spec | The view curve table |
| 9 | 8 | `y` | `f64` | little | spec | The view curve table |
| 17 | 8 | `dx` | `f64` | little | spec | The view curve table |
| 25 | 8 | `dy` | `f64` | little | spec | The view curve table |
| 33 | 8 | `parameter_start` | `f64` | little | spec | The view curve table |
| 41 | 8 | `parameter_end` | `f64` | little | spec | The view curve table |
| 49 | 1 | `flag` | `u8` | little | spec | The view curve table |
| 50 | 4 | `edge` | `u32` | little | spec | Each primary record ends with its u32 model identifier |

## `drawing_curve_circle`

Spec §14.6 · layout: byte offsets · size: 47 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | The view curve table |
| 1 | 8 | `x` | `f64` | little | spec | The view curve table |
| 9 | 8 | `y` | `f64` | little | spec | The view curve table |
| 17 | 8 | `radius` | `f64` | little | spec | The view curve table |
| 25 | 8 | `rotation` | `f64` | little | spec | The view curve table |
| 33 | 8 | `ratio` | `f64` | little | spec | The view curve table |
| 41 | 1 | `flag` | `u8` | little | spec | The view curve table |
| 42 | 1 | `flag2` | `u8` | little | spec | The view curve table |
| 43 | 4 | `edge` | `u32` | little | spec | Each primary record ends with its u32 model identifier |

## `drawing_curve_link`

Spec §14.6 · layout: byte offsets · size: 311 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 307 | 4 | `table` | `u32` | little | spec | The view curve table |

Unstated regions:

- `0..307` (307 B): Unresolved fields.

## `drawing_conic_header`

Spec §14.6 · layout: byte offsets · size: 43 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | The view curve table |
| 1 | 8 | `x` | `f64` | little | spec | The view curve table |
| 9 | 8 | `y` | `f64` | little | spec | The view curve table |
| 17 | 8 | `radius` | `f64` | little | spec | The view curve table |
| 25 | 8 | `rotation` | `f64` | little | spec | The view curve table |
| 33 | 8 | `ratio` | `f64` | little | spec | The view curve table |
| 41 | 1 | `flag` | `u8` | little | spec | The view curve table |
| 42 | 1 | `form` | `u8` | little | spec | The view curve table |

## `drawing_arc`

Spec §14.6 · layout: byte offsets · size: 63 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 42 | `prefix` | `bytes[42]` | little | spec | The view curve table |
| 42 | 8 | `start` | `f64` | little | spec | The view curve table |
| 50 | 8 | `end` | `f64` | little | spec | The view curve table |
| 58 | 1 | `flag` | `u8` | little | spec | The view curve table |
| 59 | 4 | `edge` | `u32` | little | spec | The view curve table |

## `drawing_segment_header`

Spec §14.6 · layout: byte offsets · size: 47 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 43 | `prefix` | `bytes[43]` | little | spec | The view curve table |
| 43 | 4 | `count` | `u32` | little | spec | The view curve table |

## `drawing_spline_header`

Spec §14.6 · layout: byte offsets · size: 5 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | The view curve table |
| 1 | 4 | `count` | `u32` | little | spec | The view curve table |

## `drawing_spline_tail`

Spec §14.6 · layout: byte offsets · size: 18 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `auxiliary` | `f64` | little | spec | The view curve table |
| 8 | 1 | `flag` | `u8` | little | spec | The view curve table |
| 9 | 1 | `order` | `u8` | little | spec | The view curve table |
| 10 | 1 | `polynomial` | `u8` | little | spec | The view curve table |
| 11 | 1 | `flag2` | `u8` | little | spec | The view curve table |
| 12 | 1 | `closed` | `u8` | little | spec | The view curve table |
| 13 | 1 | `flag3` | `u8` | little | spec | The view curve table |
| 14 | 4 | `edge` | `u32` | little | spec | The view curve table |

## `multi_profile_slots`

Spec §6.1 · layout: byte offsets · size: 160 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 156 | 4 | `profile_side` | `u32` | little | spec | \| 156 \| the profile side \| |

Unstated regions:

- `0..156` (156 B): Other feature fields.

## `cutout_target_slot`

Spec §6.1 · layout: byte offsets · size: 472 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_targets/recorded.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 468 | 4 | `target` | `u32` | little | spec | A `JMCutoutFunction` feature with one profile stores its target slot 468 bytes |

Unstated regions:

- `0..468` (468 B): Other feature fields.

## `reference_plane_construction`

Spec §8.2 · layout: byte offsets · size: 526 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 438 | 4 | `kind` | `u32` | little | spec | The referenced scalar is the construction selector. |
| 466 | 4 | `first_parent` | `u32` | little | spec | Object identifiers at offsets 466, 494 |
| 494 | 4 | `second_parent` | `u32` | little | spec | Object identifiers at offsets 466, 494 |
| 522 | 4 | `third_parent` | `u32` | little | spec | and 522 select construction parents. |

Unstated regions:

- `0..438` (438 B): Resolved plane and other object data.
- `442..466` (24 B): Other construction fields.
- `470..494` (24 B): Other construction fields.
- `498..522` (24 B): Other construction fields.

## `bsp_curve_2d`

Spec §5.2 · layout: byte offsets · size: 42 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 10 | 32 | `body` | `bytes[32]` | little | spec | The spline body starts at object offset 10. |

Unstated regions:

- `0..10` (10 B): §5.2 states no field before the spline body.

## `spline_body_2d`

Spec §5.2 · layout: byte offsets · size: 32 B

Offsets start at the spline body. The poles, one byte, the knot count, the multiplicities and the knots follow from `first_pole_x`.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/spline_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_word` | `u32` | little | spec | \| 0 \| `u32` `1` or `2`, not part of the curve \| |
| 4 | 4 | `flags` | `u32` | little | spec | \| 4 \| `u32` flag word, not part of the curve \| |
| 8 | 4 | `pole_count` | `u32` | little | spec | \| 8 \| `u32` pole count `n` \| |
| 16 | 8 | `first_pole_x` | `f64` | little | spec | \| 16 \| `n` pairs of `f64` x and y in the profile frame \| |
| 24 | 8 | `first_pole_y` | `f64` | little | spec | \| 16 \| `n` pairs of `f64` x and y in the profile frame \| |

Unstated regions:

- `12..16` (4 B): §5.2 states no field between the pole count and the first pole.

## `part_copy`

Spec §6.6 · layout: byte offsets · size: 520 B

Offsets start after the counted function name and its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features/part_copy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `source` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |
| 96 | 4 | `double_1` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |
| 124 | 4 | `double_2` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |
| 152 | 4 | `double_3` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |
| 180 | 4 | `optional_plane` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |
| 208 | 4 | `double_4` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |
| 264 | 4 | `plane` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |
| 516 | 4 | `second_source` | `u32` | little | spec | Each slot below is a little-endian `u32` object identifier |

Unstated regions:

- `0..68` (68 B): Unstated bytes.
- `72..96` (24 B): Unstated bytes.
- `100..124` (24 B): Unstated bytes.
- `128..152` (24 B): Unstated bytes.
- `156..180` (24 B): Unstated bytes.
- `184..208` (24 B): Unstated bytes.
- `212..264` (52 B): Unstated bytes.
- `268..516` (248 B): Unstated bytes.

## `part_reference`

Spec §6.6 · layout: byte offsets · size: 32 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features/part_copy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 28 | 4 | `site` | `u32` | little | spec | with the `u32` at object offset 28. |

Unstated regions:

- `0..28` (28 B): Unstated prefix.

## `fast_mirror_slots`

Spec §8.2 · layout: byte offsets · size: 72 B

Offsets start after the function name, including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `plane` | `u32` | little | spec | stores the `ReferencePlaneObject` identifier 68 bytes after the end of its |

Unstated regions:

- `0..68` (68 B): Other function slots are not read.

## `fast_mirror_seed_list`

Spec §8.1 · layout: byte offsets · size: 104 B

Offsets start after the function name, including its zero byte. Entries repeat at stride 20.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 88 | 4 | `tag` | `u32` | little | spec | header `0x80000010` at offset 88 · value `2147483664` |
| 92 | 4 | `count` | `u32` | little | spec | `u32` seed count at 92 |
| 96 | 4 | `mark` | `u32` | little | spec | mark `0x80000000` (or `0x10` when the count is zero) at 96 |
| 100 | 4 | `first_seed` | `u32` | little | spec | starting 100 bytes after the |

Unstated regions:

- `0..88` (88 B): Plane slot and other function fields precede the seed list header.

## `fast_pattern_seed_list`

Spec §8.1 · layout: byte offsets · size: 132 B

Offsets start after the function name, including its zero byte. Entries repeat at stride 20.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 116 | 4 | `tag` | `u32` | little | spec | header `0x80000010` at offset 116 · value `2147483664` |
| 120 | 4 | `count` | `u32` | little | spec | `u32` seed count at 120 |
| 124 | 4 | `mark` | `u32` | little | spec | mark `0x80000000` or `0x10` at 124 |
| 128 | 4 | `first_seed` | `u32` | little | spec | starting 128 bytes after the name end |

Unstated regions:

- `0..116` (116 B): Profile slot and other function fields precede the seed list header.

## `construction_extrude_slots`

Spec §12.1 · layout: byte offsets · size: 412 B

Offsets start after the function name, including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/construction_features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 72 | 4 | `profile` | `u32` | little | spec | \| 72 \| surface profile (§5.3) \| |
| 100 | 4 | `kind` | `u32` | little | spec | \| 100 \| surface extent kind `Double Value Object` \| |
| 128 | 4 | `side` | `u32` | little | spec | \| 128 \| surface side `Double Value Object` \| |
| 156 | 4 | `depth` | `u32` | little | spec | \| 156 \| surface depth dimension or key-point extent \| |
| 352 | 4 | `second_kind` | `u32` | little | spec | \| 352 \| second direction: extent kind \| |
| 380 | 4 | `second_side` | `u32` | little | spec | \| 380 \| second direction: side \| |
| 408 | 4 | `second_depth` | `u32` | little | spec | \| 408 \| second direction: depth dimension or key-point extent \| |

Unstated regions:

- `0..72` (72 B): Other fields.
- `76..100` (24 B): Other fields.
- `104..128` (24 B): Other fields.
- `132..156` (24 B): Other fields.
- `160..352` (192 B): Other fields.
- `356..380` (24 B): Other fields.
- `384..408` (24 B): Other fields.

## `construction_loft_slots`

Spec §12.1 · layout: byte offsets · size: 420 B

Offsets are relative to the end of the function name, plus 20 bytes for each section.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/construction_features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 112 | 4 | `first_end` | `u32` | little | spec | \| 112 + 20·`n` \| end kind at the first section, a `Double Value Object` \| |
| 140 | 4 | `last_end` | `u32` | little | spec | \| 140 + 20·`n` \| end kind at the last section, a `Double Value Object` \| |
| 168 | 4 | `first_value` | `u32` | little | spec | \| 168 + 20·`n` \| value for the first section, a `Double Value Object` \| |
| 236 | 4 | `last_value` | `u32` | little | spec | \| 236 + 20·`n` \| value for the last section, a `Double Value Object` \| |
| 416 | 4 | `part` | `u32` | little | spec | \| 416 + 20·`n` \| a `CLSID_JMPart` object, or `0` \| |

Unstated regions:

- `0..112` (112 B): Other feature fields.
- `116..140` (24 B): Other feature fields.
- `144..168` (24 B): Other feature fields.
- `172..236` (64 B): Other feature fields.
- `240..416` (176 B): Other feature fields.

## `construction_intersection_slots`

Spec §12.1 · layout: byte offsets · size: 100 B

Offsets start after the function name, including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/construction_features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `first` | `u32` | little | spec | \| 68 \| first face set proxy \| |
| 96 | 4 | `second` | `u32` | little | spec | \| 96 \| second face set proxy \| |

Unstated regions:

- `0..68` (68 B): Other fields.
- `72..96` (24 B): Other fields.

## `all_faces_proxy`

Spec §12.1 · layout: byte offsets · size: 26 B

Offsets start after the counted name `JMGetAllFacesOfFeature`, including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/construction_features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 22 | 4 | `feature` | `u32` | little | spec | identifier at 22 bytes after that name |

Unstated regions:

- `0..22` (22 B): Other fields.

## `smooth_edge_proxy`

Spec §5.3 · layout: byte offsets · size: 10 B

Offsets start after the counted name `JMGetSmoothEdgeSeq`, including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sweeps.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 6 | 4 | `feature` | `u32` | little | spec | identifier at 6 |

Unstated regions:

- `0..6` (6 B): Other fields.

## `construction_offset_slots`

Spec §12.1 · layout: byte offsets · size: 128 B

Offsets start after the function name, including its zero byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/construction_features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 40 | 4 | `source` | `u32` | little | spec | \| 40 \| source feature \| |
| 68 | 4 | `faces` | `u32` | little | spec | \| 68 \| face topology proxy \| |
| 96 | 4 | `side` | `u32` | little | spec | \| 96 \| side `Double Value Object` \| |
| 124 | 4 | `distance` | `u32` | little | spec | \| 124 \| distance dimension \| |

Unstated regions:

- `0..40` (40 B): Fields before the source identifier.
- `44..68` (24 B): Fields before the face proxy identifier.
- `72..96` (24 B): Fields before the side identifier.
- `100..124` (24 B): Fields before the distance dimension identifier.

## `key_point_extent`

Spec §6.2 · layout: byte offsets · size: 360 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 200 | 4 | `vertex` | `u32` | little | spec | \| 200 \| `u32` identifier of the limiting `CLSID_JMTopologyProxy` \| |
| 228 | 4 | `plane` | `u32` | little | spec | \| 228 \| `u32` identifier of a `ReferencePlaneObject` \| |
| 280 | 8 | `depth` | `f64` | little | spec | \| 280 \| `f64` finite depth in metres \| |
| 288 | 24 | `direction` | `f64[3]` | little | spec | \| 288 \| three `f64` direction components \| |

Unstated regions:

- `0..200` (200 B): Function parameters before the limiting vertex.
- `204..228` (24 B): Parameter slot framing.
- `232..280` (48 B): Parameter slots between the plane and the depth.
- `312..360` (48 B): Trailing parameter slots.

## `between_planes_slots`

Spec §6.2 · layout: byte offsets · size: 300 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 240 | 4 | `end_face` | `u32` | little | spec | +296 is zero and +240 names an end-face `CLSID_JMTopologyProxy`. |
| 268 | 4 | `start_plane` | `u32` | little | spec | all material. For kind `15`, slot +268 names the start |
| 296 | 4 | `end_plane` | `u32` | little | spec | `ReferencePlaneObject` (§8.2); this can be the profile plane. Slot +296 names |

Unstated regions:

- `0..240` (240 B): Function parameters before the limiting operands.
- `244..268` (24 B): Parameter slot framing.
- `272..296` (24 B): Parameter slot framing.

## `sweep_profile_lists`

Spec §5.3 · layout: byte offsets · size: 64 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 60 | 4 | `first_header` | `u32` | little | spec | The header of the first list starts 60 bytes after the end of the function name. · value `2147483664` |

Unstated regions:

- `0..60` (60 B): Unstated fields after the function name.

## `sweep_list_header`

Spec §5.3 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `opening` | `u32` | little | spec | the `u32` `0x80000010`, the `u32` entry count `n` · value `2147483664` |
| 4 | 4 | `count` | `u32` | little | spec | the `u32` entry count `n` |
| 8 | 4 | `closing` | `u32` | little | spec | and the `u32` `0x80000000` · value `2147483648` |

## `sweep_list_entry`

Spec §5.3 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `profile` | `u32` | little | spec | the `u32` identifier of a `CLSID_JProfile` object |
| 4 | 16 | `class_guid` | `bytes[16]` | little | spec | the 16-byte class identifier of that object |

## `sweep_scale`

Spec §5.3 · layout: byte offsets · size: 632 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sweeps.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 600 | 4 | `start` | `u32` | little | spec | the start reference is at byte 600 |
| 628 | 4 | `end` | `u32` | little | spec | the end reference is at byte 628 |

Unstated regions:

- `0..600` (600 B): Unstated fields after the section list.
- `604..628` (24 B): Unstated fields between scale references.

## `drawing_preference_value`

Spec §14.4 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `identifier` | `u32` | little | spec | \| 0 \| `u32` property identifier \| |
| 4 | 4 | `flag` | `u32` | little | spec | \| 4 \| `u32` property flag \| |
| 8 | 4 | `kind` | `u32` | little | spec | \| 8 \| `u32` value type, `6` for the projection preference \| |
| 12 | 4 | `value` | `u32` | little | spec | \| 12 \| `u32` value, `0` for first angle and `1` for third angle \| |

## `drawing_typed_relation`

Spec §14.4 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 4 | `source` | `u32` | little | spec | \| 16 \| `u32` source object reference \| |
| 20 | 4 | `target` | `u32` | little | spec | \| 20 \| `u32` target object reference \| |

Unstated regions:

- `0..16` (16 B): | 0 | 16 unresolved bytes |
- `24..28` (4 B): | 24 | 4 unresolved bytes |

## `drawing_model_occurrence`

Spec §14.4 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 4 | `site` | `u32` | little | spec | `JSite` reference at offset 16. |

Unstated regions:

- `0..16` (16 B): The `CLSID_JModelOccurrence` body starts with 16 bytes followed by a `u32`

## `drawing_dimension_legacy_header`

Spec §14.5 · layout: byte offsets · size: 136 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 116 | 4 | `count` | `u32` | little | spec | The shortened linear prefix stores |
| 120 | 4 | `member` | `u32` | little | spec | the member reference at 120 |

Unstated regions:

- `0..116` (116 B): Shortened prefix fields remain unresolved.
- `124..136` (12 B): Shortened prefix fields remain unresolved.

## `drawing_dimension_legacy_end`

Spec §14.5 · layout: byte offsets · size: 117 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 101 | 8 | `x` | `f64` | little | spec | base plus 101 and 109 |
| 109 | 8 | `y` | `f64` | little | spec | base plus 101 and 109 |

Unstated regions:

- `0..101` (101 B): The numeric base precedes the second definition point.

## `drawing_note_text`

Spec §14.7 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 8 | `x` | `f64` | little | spec | Two `f64` at object offsets 8 and 16 are the x and y of the text box |
| 16 | 8 | `y` | `f64` | little | spec | Two `f64` at object offsets 8 and 16 are the x and y of the text box |
| 24 | 4 | `count` | `u32` | little | spec | The `u32` at offset 24 is the count of UTF-16LE code units |

Unstated regions:

- `0..8` (8 B): The object frame.

## `drawing_balloon_text`

Spec §14.7 · layout: byte offsets · size: 67 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 65 | 2 | `count` | `u16` | little | spec | The `u16` at offset 65 is its count of UTF-16LE code units |

Unstated regions:

- `0..65` (65 B): Annotation prefix is unresolved.

## `drawing_background_wrapper`

Spec §14.7 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/drawing.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `sheet` | `u32` | little | spec | A background wrapper stores its sheet reference at object offset 8. |

Unstated regions:

- `0..8` (8 B): PSM object frame.

## `assembly_planar_short`

Spec §9.7 · layout: byte offsets · size: 40 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| identifier of the first operand `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 4 | `operand_second` | `u32` | little | spec | \| 12 \| identifier of the second operand `CLSID_JAsmReference` object \| |
| 16 | 4 | `pick_first` | `u32` | little | spec | \| 16 \| identifier of the `CLSID_JMembassy` pick object of the first operand \| |
| 20 | 4 | `pick_second` | `u32` | little | spec | \| 20 \| identifier of the `CLSID_JMembassy` pick object of the second operand \| |

Unstated regions:

- `0..8` (8 B): Object header.
- `24..40` (16 B): Control bytes kept without interpretation.

## `assembly_axial_short`

Spec §9.7 · layout: byte offsets · size: 32 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| identifier of the first operand `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 4 | `operand_second` | `u32` | little | spec | \| 12 \| identifier of the second operand `CLSID_JAsmReference` object \| |
| 16 | 4 | `pick_first` | `u32` | little | spec | \| 16 \| identifier of the `CLSID_JMembassy` pick object of the first operand \| |
| 20 | 4 | `pick_second` | `u32` | little | spec | \| 20 \| identifier of the `CLSID_JMembassy` pick object of the second operand \| |

Unstated regions:

- `0..8` (8 B): Object header.
- `24..32` (8 B): Control bytes kept without interpretation.

## `assembly_axial_intermediate`

Spec §9.7 · layout: byte offsets · size: 52 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `operand_first` | `u32` | little | spec | \| 8 \| identifier of the first operand `CLSID_JAsmReference` object (§9.2) \| |
| 12 | 4 | `operand_second` | `u32` | little | spec | \| 12 \| identifier of the second operand `CLSID_JAsmReference` object \| |
| 16 | 4 | `pick_first` | `u32` | little | spec | \| 16 \| identifier of the `CLSID_JMembassy` pick object of the first operand \| |
| 20 | 4 | `pick_second` | `u32` | little | spec | \| 20 \| identifier of the `CLSID_JMembassy` pick object of the second operand \| |

Unstated regions:

- `0..8` (8 B): Object header.
- `24..52` (28 B): Control bytes kept without interpretation.

## `old_constraints_collection`

Spec §9.5 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `u32` | little | spec | The old collection header stores a marker |
| 4 | 4 | `self_reference` | `u32` | little | spec | The old collection header stores a marker |
| 8 | 4 | `document_reference` | `u32` | little | spec | The old collection header stores a marker |
| 12 | 1 | `tag` | `u8` | little | spec | The old collection header stores a marker |
| 13 | 2 | `type_word` | `u16` | little | spec | The old collection header stores a marker |
| 15 | 1 | `form` | `u8` | little | spec | The old collection header stores a marker |
| 16 | 4 | `count` | `u32` | little | spec | The old collection header stores a marker |
| 20 | 4 | `control` | `u32` | little | spec | The old collection header stores a marker |

## `old_constraint_entry`

Spec §9.5 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `object` | `u32` | little | spec | Each eight-byte entry stores a relation identifier and an entry control word. |
| 4 | 4 | `control` | `u32` | little | spec | Each eight-byte entry stores a relation identifier and an entry control word. |

## `scale_body`

Spec §7.7 · layout: byte offsets · size: 260 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/scale.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 72 | 4 | `body` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |
| 100 | 4 | `origin` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |
| 160 | 4 | `sx` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |
| 180 | 4 | `sy` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |
| 200 | 4 | `sz` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |
| 220 | 4 | `reserved_a` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |
| 240 | 4 | `reserved_b` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |

Unstated regions:

- `0..72` (72 B): Other scale data.
- `76..100` (24 B): Other scale data.
- `104..160` (56 B): Other scale data.
- `164..180` (16 B): Other scale data.
- `184..200` (16 B): Other scale data.
- `204..220` (16 B): Other scale data.
- `224..240` (16 B): Other scale data.
- `244..260` (16 B): Other scale data.

## `scale_body_proxy`

Spec §7.7 · layout: byte offsets · size: 25 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/scale.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 21 | 4 | `key` | `u32` | little | spec | `JMScaleBodyFunction` scales one body |

Unstated regions:

- `0..21` (21 B): Other scale data.

## `scale_vertex_proxy`

Spec §7.7 · layout: byte offsets · size: 160 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/scale.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 136 | 24 | `point` | `f64[3]` | little | spec | `JMScaleBodyFunction` scales one body |

Unstated regions:

- `0..136` (136 B): Other scale data.

## `variable_table_header`

Spec §15.1 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | It starts with a `u32` record count `n` and a `u32` |
| 4 | 4 | `version` | `u32` | little | spec | version `1`. `n` records of 24 bytes follow: · value `1` |

## `variable_record`

Spec §15.1 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `key` | `u32` | little | spec | \| 0 \| `u32` key \| |
| 4 | 4 | `index` | `u32` | little | spec | \| 4 \| `u32` index \| |
| 8 | 4 | `object` | `u32` | little | spec | \| 8 \| `u32` identifier of the cluster-0 `Double Value Object` that holds the variable \| |
| 12 | 2 | `unit` | `u16` | little | spec | \| 12 \| `u16` unit type: `1` length in metres, `16` density, `58` unitless \| |
| 14 | 2 | `reserved` | `u16` | little | spec | \| 14 \| `u16` zero \| · value `0` |
| 16 | 8 | `value` | `f64` | little | spec | \| 16 \| `f64` value, equal to the value of the referenced object \| |

## `base_tab_slots`

Spec §15.2 · layout: byte offsets · size: 104 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 100 | 4 | `thickness` | `u32` | little | spec | variable object (§15.1) 100 bytes after the end of its function name |

Unstated regions:

- `0..100` (100 B): Other feature fields.

## `standard_relation`

Spec §15.3 · layout: byte offsets · size: 161 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 99 | 4 | `own_object` | `u32` | little | spec | Relation implementation` object of 161 bytes. The `u32` at object offset 99 |
| 127 | 4 | `variable_object` | `u32` | little | spec | is the identifier of the flange object. The `u32` at object offset 127 is |

Unstated regions:

- `0..99` (99 B): §15.3 states no field before the flange object identifier.
- `103..127` (24 B): §15.3 states no field between the flange object identifier and the document variable identifier.
- `131..161` (30 B): §15.3 states no field after the document variable identifier.

## `flange_slots`

Spec §15.3 · layout: byte offsets · size: 892 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/flange.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 72 | 4 | `edge` | `u32` | little | spec | \| 72 \| the `CLSID_JMTopologyProxy` edge selection (§7.6) \| |
| 100 | 4 | `length` | `u32` | little | spec | \| 100 \| `CLSID_JDim` flange length \| |
| 128 | 4 | `angle` | `u32` | little | spec | \| 128 \| `CLSID_JDim` entered angle \| |
| 184 | 4 | `extent` | `u32` | little | spec | \| 184 \| `Double Value Object` extent kind \| |
| 212 | 4 | `material_side` | `u32` | little | spec | \| 212 \| `Double Value Object` material side \| |
| 240 | 4 | `side` | `u32` | little | spec | \| 240 \| `Double Value Object` side \| |
| 268 | 4 | `dimension_side` | `u32` | little | spec | \| 268 \| `Double Value Object` dimension side \| |
| 296 | 4 | `radius` | `u32` | little | spec | \| 296 \| `Double Value Object` inside bend radius \| |
| 324 | 4 | `neutral_factor` | `u32` | little | spec | \| 324 \| `Double Value Object` neutral factor \| |
| 380 | 4 | `relief_width` | `u32` | little | spec | \| 380 \| `Double Value Object` relief width \| |
| 408 | 4 | `relief_length` | `u32` | little | spec | \| 408 \| `Double Value Object` relief length \| |
| 440 | 4 | `relief_extension` | `u32` | little | spec | \| 440 \| `Double Value Object` relief-extension kind \| |
| 460 | 4 | `option_mask` | `u32` | little | spec | \| 460 \| `Double Value Object` option mask \| |
| 492 | 4 | `partial_width` | `u32` | little | spec | \| 492 \| `CLSID_JDim` partial width where the extent kind is `135`; offset where the extent kind is `138` or `139`; setback from the start of the edge where the extent kind is `140` \| |
| 496 | 4 | `relief_type` | `u32` | little | spec | \| 496 \| `Double Value Object` relief type, where the extent kind is `134` \| |
| 512 | 4 | `width` | `u32` | little | spec | \| 512 \| `CLSID_JDim` width where the extent kind is `138` or `139`; setback from the end of the edge where the extent kind is `140` \| |
| 524 | 4 | `corner_relief` | `u32` | little | spec | \| 524 \| `Double Value Object` corner-relief kind, where the extent kind is `134` \| |
| 832 | 4 | `bend_method` | `u32` | little | spec | \| 832 \| `Double Value Object` bend method, the document variable of §15.1 index 13 \| |
| 860 | 4 | `bend_deduction` | `u32` | little | spec | \| 860 \| `Double Value Object` bend deduction, the document variable of §15.1 index 11 \| |
| 888 | 4 | `bend_allowance` | `u32` | little | spec | \| 888 \| `Double Value Object` bend allowance, the document variable of §15.1 index 12 \| |

Unstated regions:

- `0..72` (72 B): Other feature fields.
- `76..100` (24 B): Other feature fields.
- `104..128` (24 B): Other feature fields.
- `132..184` (52 B): Other feature fields.
- `188..212` (24 B): Other feature fields.
- `216..240` (24 B): Other feature fields.
- `244..268` (24 B): Other feature fields.
- `272..296` (24 B): Other feature fields.
- `300..324` (24 B): Other feature fields.
- `328..380` (52 B): Other feature fields.
- `384..408` (24 B): Other feature fields.
- `412..440` (28 B): Other feature fields.
- `444..460` (16 B): Other feature fields.
- `464..492` (28 B): Other feature fields.
- `500..512` (12 B): Other feature fields.
- `516..524` (8 B): Other feature fields.
- `528..832` (304 B): Other feature fields.
- `836..860` (24 B): Other feature fields.
- `864..888` (24 B): Other feature fields.

## `flange_centred_extension`

Spec §15.3 · layout: byte offsets · size: 24 B

Bytes that a centred partial width inserts before the slot at offset 492.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/flange.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `inserted` | `bytes[24]` | little | spec | The slots from offset 492 on are 24 bytes later |

## `flange_offset_extension`

Spec §15.3 · layout: byte offsets · size: 44 B

Bytes that an offset and a width insert before the slots from offset 492 on.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/flange.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 44 | `inserted` | `bytes[44]` | little | spec | and 44 bytes later where the extent kind is |

## `hem_slots`

Spec §15.4 · layout: byte offsets · size: 324 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/hem.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `edge` | `u32` | little | spec | \| 68 \| the `CLSID_JMTopologyProxy` edge selection (§7.6) \| |
| 96 | 4 | `form` | `u32` | little | spec | \| 96 \| `Double Value Object` form code \| |
| 124 | 4 | `side` | `u32` | little | spec | \| 124 \| `Double Value Object` bend side code \| |
| 208 | 4 | `radius` | `u32` | little | spec | \| 208 \| `Double Value Object` inner bend radius \| |
| 236 | 4 | `straight` | `u32` | little | spec | \| 236 \| `Double Value Object` length of the straight part \| |
| 264 | 4 | `second_radius` | `u32` | little | spec | \| 264 \| `Double Value Object`, second bend radius; half the sheet thickness for forms `207` to `210` and `212` \| |
| 292 | 4 | `second_length` | `u32` | little | spec | \| 292 \| `Double Value Object`, second flange length; four times the sheet thickness for forms `207` to `210` and `212` \| |
| 320 | 4 | `sweep` | `u32` | little | spec | \| 320 \| `Double Value Object` sweep angle for forms `211` and `213` \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.
- `100..124` (24 B): Other feature fields.
- `128..208` (80 B): Other feature fields.
- `212..236` (24 B): Other feature fields.
- `240..264` (24 B): Other feature fields.
- `268..292` (24 B): Other feature fields.
- `296..320` (24 B): Other feature fields.

## `contour_slots`

Spec §15.5 · layout: byte offsets · size: 688 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/contour.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `profile` | `u32` | little | spec | \| 68 \| the `CLSID_JProfile` open profile (§5.3) \| |
| 96 | 4 | `thickness` | `u32` | little | spec | \| 96 \| `Double Value Object` sheet thickness \| |
| 124 | 4 | `thickness_side` | `u32` | little | spec | \| 124 \| `Double Value Object` thickness side \| |
| 152 | 4 | `kind` | `u32` | little | spec | \| 152 \| `Double Value Object` extent kind, `13` for a finite extent (§6.2) \| |
| 180 | 4 | `projection_side` | `u32` | little | spec | \| 180 \| `Double Value Object` projection side \| |
| 208 | 4 | `width` | `u32` | little | spec | \| 208 \| `CLSID_JDim` extent distance along the profile normal \| |
| 236 | 4 | `radius` | `u32` | little | spec | \| 236 \| `Double Value Object` inside bend radius \| |
| 264 | 4 | `neutral_factor` | `u32` | little | spec | \| 264 \| `Double Value Object` neutral factor \| |
| 292 | 4 | `first_code` | `u32` | little | spec | \| 292 \| `Double Value Object` first code; `57` is stored \| |
| 320 | 4 | `miter_position` | `u32` | little | spec | \| 320 \| `Double Value Object` miter position code \| |
| 348 | 4 | `miter_type_1` | `u32` | little | spec | \| 348 \| `Double Value Object` first miter type code \| |
| 376 | 4 | `miter_type_2` | `u32` | little | spec | \| 376 \| `Double Value Object` second miter type code \| |
| 404 | 4 | `miter_side_1` | `u32` | little | spec | \| 404 \| `Double Value Object` first miter side code \| |
| 432 | 4 | `miter_side_2` | `u32` | little | spec | \| 432 \| `Double Value Object` second miter side code \| |
| 460 | 4 | `miter_value_kind_1` | `u32` | little | spec | \| 460 \| `Double Value Object` kind code of the first miter angle \| |
| 488 | 4 | `miter_value_kind_2` | `u32` | little | spec | \| 488 \| `Double Value Object` kind code of the second miter angle \| |
| 516 | 4 | `miter_angle_1` | `u32` | little | spec | \| 516 \| `Double Value Object` first miter angle \| |
| 544 | 4 | `miter_angle_2` | `u32` | little | spec | \| 544 \| `Double Value Object` second miter angle \| |
| 572 | 4 | `miter_cut_type` | `u32` | little | spec | \| 572 \| `Double Value Object` miter cut type code \| |
| 628 | 4 | `bend_method` | `u32` | little | spec | \| 628 \| `Double Value Object` bend method \| |
| 656 | 4 | `bend_deduction` | `u32` | little | spec | \| 656 \| `Double Value Object` bend deduction \| |
| 684 | 4 | `bend_allowance` | `u32` | little | spec | \| 684 \| `Double Value Object` bend allowance \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.
- `100..124` (24 B): Other feature fields.
- `128..152` (24 B): Other feature fields.
- `156..180` (24 B): Other feature fields.
- `184..208` (24 B): Other feature fields.
- `212..236` (24 B): Other feature fields.
- `240..264` (24 B): Other feature fields.
- `268..292` (24 B): Other feature fields.
- `296..320` (24 B): Other feature fields.
- `324..348` (24 B): Other feature fields.
- `352..376` (24 B): Other feature fields.
- `380..404` (24 B): Other feature fields.
- `408..432` (24 B): Other feature fields.
- `436..460` (24 B): Other feature fields.
- `464..488` (24 B): Other feature fields.
- `492..516` (24 B): Other feature fields.
- `520..544` (24 B): Other feature fields.
- `548..572` (24 B): Other feature fields.
- `576..628` (52 B): Other feature fields.
- `632..656` (24 B): Other feature fields.
- `660..684` (24 B): Other feature fields.

## `unfold_slots`

Spec §15.6 · layout: byte offsets · size: 100 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/unfold.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `fixed` | `u32` | little | spec | \| unfold \| 68 \| `JMGetSMFaceLayerFaces` \| the stationary face \| |
| 96 | 4 | `bends` | `u32` | little | spec | \| unfold \| 96 \| `JMGetSMBendLayerFaces` \| the bends \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.

## `lofted_flange_slots`

Spec §15.8 · layout: byte offsets · size: 228 B

Offsets are relative to the end of the function name, plus 20 bytes for each section.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/lofted.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 112 | 4 | `thickness` | `u32` | little | spec | \| 112 + 20·`n` \| `Double Value Object`, read as the sheet thickness \| |
| 140 | 4 | `thickness_side` | `u32` | little | spec | \| 140 + 20·`n` \| `Double Value Object`, read as the thickness side \| |
| 168 | 4 | `radius` | `u32` | little | spec | \| 168 + 20·`n` \| `Double Value Object`, read as the inside bend radius \| |
| 196 | 4 | `neutral_factor` | `u32` | little | spec | \| 196 + 20·`n` \| `Double Value Object`, read as the neutral factor \| |
| 224 | 4 | `option_code` | `u32` | little | spec | \| 224 + 20·`n` \| `Double Value Object`, read as the option code \| |

Unstated regions:

- `0..112` (112 B): Other feature fields.
- `116..140` (24 B): Other feature fields.
- `144..168` (24 B): Other feature fields.
- `172..196` (24 B): Other feature fields.
- `200..224` (24 B): Other feature fields.

## `refold_slots`

Spec §15.6 · layout: byte offsets · size: 72 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/unfold.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `bends` | `u32` | little | spec | \| refold \| 68 \| `JMGetSMBendLayerFaces` \| the bends \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.

## `bend_proxy`

Spec §15.6 · layout: byte offsets · size: 1410 B

The proxy of one selected bend.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/unfold/bends.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 66 | 16 | `document` | `bytes[16]` | little | spec | proxy offset 66, 16 bytes |
| 90 | 4 | `number` | `u32` | little | spec | the `u32` at offset 90 is the number of the selected bend |
| 237 | 334 | `first_group` | `bytes[334]` | little | spec | group starts at proxy offset 237 |
| 695 | 334 | `second_group` | `bytes[334]` | little | spec | the second group at offset 695 |

Unstated regions:

- `0..66` (66 B): Other proxy fields.
- `82..90` (8 B): Other proxy fields.
- `94..237` (143 B): Other proxy fields.
- `571..695` (124 B): Other proxy fields.
- `1029..1410` (381 B): Other proxy fields.

## `bend_group_marker`

Spec §15.6 · layout: byte offsets · size: 10 B

The edge records follow the marker.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/unfold/bends.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `opening` | `u32` | little | spec | A group starts with `u32` `1`, `u32` `k` and `u16` `2` · value `1` |
| 4 | 4 | `count` | `u32` | little | spec | A group starts with `u32` `1`, `u32` `k` and `u16` `2` |
| 8 | 2 | `closing` | `u16` | little | spec | A group starts with `u32` `1`, `u32` `k` and `u16` `2` · value `2` |

## `bend_line`

Spec §15.6 · layout: byte offsets · size: 65 B

Offsets are relative to the kind byte.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/unfold/bends.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | \| `3` \| straight edge \| 65 \| · value `3` |
| 1 | 24 | `start` | `f64[3]` | little | spec | \| `3` \| straight edge \| 65 \| |
| 25 | 24 | `direction` | `f64[3]` | little | spec | \| `3` \| straight edge \| 65 \| |
| 49 | 8 | `zero` | `f64` | little | spec | \| `3` \| straight edge \| 65 \| |
| 57 | 8 | `length` | `f64` | little | spec | \| `3` \| straight edge \| 65 \| |

## `bend_arc`

Spec §15.6 · layout: byte offsets · size: 97 B

Offsets are relative to the kind byte. Topology proxy geometry in section 7.6 uses the same vector offsets, the arc start-angle and end-angle offsets, and an 85-byte circular edge record ending with a u32 0 at offset 81.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/unfold/bends.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | \| `16` \| circular arc \| 97 \| · value `16` |
| 1 | 24 | `center` | `f64[3]` | little | spec | \| `16` \| circular arc \| 97 \| |
| 25 | 24 | `normal` | `f64[3]` | little | spec | \| `16` \| circular arc \| 97 \| |
| 49 | 24 | `radius_vector` | `f64[3]` | little | spec | \| `16` \| circular arc \| 97 \| |
| 73 | 8 | `one` | `f64` | little | spec | \| `16` \| circular arc \| 97 \| |
| 81 | 8 | `start_angle` | `f64` | little | spec | \| `16` \| circular arc \| 97 \| |
| 89 | 8 | `end_angle` | `f64` | little | spec | \| `16` \| circular arc \| 97 \| |

## `corner_slots`

Spec §15.7 · layout: byte offsets · size: 424 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/corner.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `corner` | `u32` | little | spec | \| 68 \| the `CLSID_JMTopologyProxy` selection of the corner \| |
| 124 | 4 | `closure` | `u32` | little | spec | \| 124 \| `Double Value Object` closure code \| |
| 152 | 4 | `relief` | `u32` | little | spec | \| 152 \| `Double Value Object` treatment code \| |
| 180 | 4 | `size` | `u32` | little | spec | \| 180 \| `Double Value Object` relief size \| |
| 244 | 4 | `gap` | `u32` | little | spec | \| 244 \| `CLSID_JDim` corner gap \| |
| 272 | 4 | `overlap` | `u32` | little | spec | \| 272 \| `Double Value Object` overlap ratio \| |
| 364 | 4 | `offset` | `u32` | little | spec | \| 364 \| `Double Value Object` relief offset \| |
| 392 | 4 | `angle` | `u32` | little | spec | \| 392 \| `Double Value Object` cut angle \| |
| 420 | 4 | `side` | `u32` | little | spec | \| 420 \| `Double Value Object` square side \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..124` (52 B): Other feature fields.
- `128..152` (24 B): Other feature fields.
- `156..180` (24 B): Other feature fields.
- `184..244` (60 B): Other feature fields.
- `248..272` (24 B): Other feature fields.
- `276..364` (88 B): Other feature fields.
- `368..392` (24 B): Other feature fields.
- `396..420` (24 B): Other feature fields.

## `helix_options`

Spec §6.5 · layout: byte offsets · size: 720 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/helix.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `axis` | `u32` | little | spec | \| 68 \| `CLSID_JMRefAxis` helix axis (§6.4) \| |
| 96 | 4 | `start_end` | `u32` | little | spec | \| 96 \| `Double Value Object` start-end \| |
| 128 | 4 | `profile` | `u32` | little | spec | \| 128 \| the profile (§5.3) \| |
| 156 | 4 | `extent_kind` | `u32` | little | spec | \| 156 \| `Double Value Object` extent kind \| |
| 184 | 4 | `height` | `u32` | little | spec | \| 184 \| `Double Value Object` height \| |
| 212 | 4 | `pitch` | `u32` | little | spec | \| 212 \| `Double Value Object` pitch \| |
| 240 | 4 | `turns` | `u32` | little | spec | \| 240 \| `Double Value Object` revolution count \| |
| 268 | 4 | `hand` | `u32` | little | spec | \| 268 \| `Double Value Object` hand \| |
| 296 | 4 | `first_limit` | `u32` | little | spec | \| 296 \| `ReferencePlaneObject` first limit \| |
| 324 | 4 | `second_limit` | `u32` | little | spec | \| 324 \| `ReferencePlaneObject` second limit \| |
| 352 | 4 | `taper_angle` | `u32` | little | spec | \| 352 \| `Double Value Object` |
| 380 | 4 | `taper_side` | `u32` | little | spec | \| 380 \| `Double Value Object` taper side \| |
| 408 | 4 | `end_pitch` | `u32` | little | spec | \| 408 \| `Double Value Object` |
| 436 | 4 | `pitch_increment` | `u32` | little | spec | DeltaPitch is a dimensionless pitch ratio per turn. Axial distance is quadratic in turns. |
| 464 | 4 | `start_radius` | `u32` | little | spec | \| 464 \| `Double Value Object` |
| 492 | 4 | `end_radius` | `u32` | little | spec | \| 492 \| `Double Value Object` |
| 520 | 4 | `option_selector` | `u32` | little | spec | \| 520 \| `Double Value Object` |
| 636 | 4 | `thin_wall_enabled` | `u32` | little | spec | \| 636 \| thin-wall enabled object \| |
| 656 | 4 | `thin_wall_end_caps` | `u32` | little | spec | \| 656 \| thin-wall end-cap object \| |
| 676 | 4 | `thin_wall_remove_inside` | `u32` | little | spec | \| 676 \| thin-wall remove-inside object \| |
| 696 | 4 | `thin_wall_thickness` | `u32` | little | spec | \| 696 \| thin-wall thickness object \| |
| 716 | 4 | `thin_wall_side` | `u32` | little | spec | \| 716 \| thin-wall side object \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.
- `100..128` (28 B): Other feature fields.
- `132..156` (24 B): Other feature fields.
- `160..184` (24 B): Other feature fields.
- `188..212` (24 B): Other feature fields.
- `216..240` (24 B): Other feature fields.
- `244..268` (24 B): Other feature fields.
- `272..296` (24 B): Other feature fields.
- `300..324` (24 B): Other feature fields.
- `328..352` (24 B): Other feature fields.
- `356..380` (24 B): Other feature fields.
- `384..408` (24 B): Other feature fields.
- `412..436` (24 B): Other feature fields.
- `440..464` (24 B): Other feature fields.
- `468..492` (24 B): Other feature fields.
- `496..520` (24 B): Other feature fields.
- `524..636` (112 B): Other feature fields.
- `640..656` (16 B): Other feature fields.
- `660..676` (16 B): Other feature fields.
- `680..696` (16 B): Other feature fields.
- `700..716` (16 B): Other feature fields.

## `helix_first_limit`

Spec §6.5 · layout: byte offsets · size: 29 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/helix.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 21 | 8 | `offset` | `f64` | little | spec | The first limit object stores the `f64` at offset 21 |

Unstated regions:

- `0..21` (21 B): §6.5 states no field before the offset distance.

## `extent_slots`

Spec §6.1 · layout: byte offsets · size: 412 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 72 | 4 | `profile` | `u32` | little | spec | \| 72 \| the profile (§5.3) \| |
| 100 | 4 | `kind` | `u32` | little | spec | \| 100 \| the extent kind \| |
| 128 | 4 | `side` | `u32` | little | spec | \| 128 \| the side \| |
| 184 | 4 | `depth` | `u32` | little | spec | \| 184 \| the depth of an extruded feature, or the axis of a revolved feature \| |
| 352 | 4 | `second_kind` | `u32` | little | spec | \| 352 \| the second extent kind of an extruded feature \| |
| 380 | 4 | `second_side` | `u32` | little | spec | \| 380 \| the second side \| |
| 408 | 4 | `second_depth` | `u32` | little | spec | \| 408 \| the second depth \| |

Unstated regions:

- `0..72` (72 B): Other feature fields.
- `76..100` (24 B): Other feature fields.
- `104..128` (24 B): Other feature fields.
- `132..184` (52 B): Other feature fields.
- `188..352` (164 B): Other feature fields.
- `356..380` (24 B): Other feature fields.
- `384..408` (24 B): Other feature fields.

## `revolve_slots`

Spec §6.1 · layout: byte offsets · size: 216 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 184 | 4 | `axis` | `u32` | little | spec | \| 184 \| the depth of an extruded feature, or the axis of a revolved feature \| |
| 212 | 4 | `angle` | `u32` | little | spec | \| 212 \| the sweep angle of a revolved feature \| |

Unstated regions:

- `0..184` (184 B): Other feature fields.
- `188..212` (24 B): Other feature fields.

## `hole_slots`

Spec §7.2 · layout: byte offsets · size: 520 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`
- `crates/cadmpeg-codec-solidedge/src/variables/links.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `profile` | `u32` | little | spec | \| 68 \| the profile (§5) \| |
| 96 | 4 | `properties` | `u32` | little | spec | \| 96 \| the `CLSID_JMHolePropData` object \| |
| 124 | 4 | `counterbore_depth` | `u32` | little | spec | \| 124 \| the counterbore depth, a `CLSID_JDim` or `Double Value Object`, or `0` \| |
| 152 | 4 | `sink_angle` | `u32` | little | spec | \| 152 \| the countersink angle, a `CLSID_JDim`, or `0` \| |
| 208 | 4 | `kind` | `u32` | little | spec | \| 208 \| the extent kind (§6.2) \| |
| 236 | 4 | `side` | `u32` | little | spec | \| 236 \| the side (§6.2) \| |
| 264 | 4 | `depth` | `u32` | little | spec | \| 264 \| the depth of a finite hole, a `CLSID_JDim` or `Double Value Object`, or `0` \| |
| 292 | 4 | `from_plane` | `u32` | little | spec | \| 292 \| the first plane of a hole between two planes \| |
| 320 | 4 | `to_plane` | `u32` | little | spec | \| 320 \| the second plane of a hole between two planes \| |
| 460 | 4 | `thread_depth` | `u32` | little | spec | \| 460 \| the thread depth, a `Double Value Object`, or `0` \| |
| 488 | 4 | `diameter` | `u32` | little | spec | \| 488 \| the hole diameter, a `Double Value Object`, or `0` \| |
| 516 | 4 | `head_diameter` | `u32` | little | spec | \| 516 \| the counterbore or countersink diameter, a `Double Value Object`, or `0` \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.
- `100..124` (24 B): Other feature fields.
- `128..152` (24 B): Other feature fields.
- `156..208` (52 B): Other feature fields.
- `212..236` (24 B): Other feature fields.
- `240..264` (24 B): Other feature fields.
- `268..292` (24 B): Other feature fields.
- `296..320` (24 B): Other feature fields.
- `324..460` (136 B): Other feature fields.
- `464..488` (24 B): Other feature fields.
- `492..516` (24 B): Other feature fields.

## `round_slots`

Spec §7.3 · layout: byte offsets · size: 100 B

Base offsets relative to the end of the function name; set stride is 20 bytes (`kind` shifts by `20 * n` and `radius` shifts by `40 * n`).

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`
- `crates/cadmpeg-codec-solidedge/src/variables/links.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 72 | 4 | `proxy` | `u32` | little | spec | \| 72 + 20·k \| the `CLSID_JMTopologyProxy` that selects the edges of set `k` \| |
| 84 | 4 | `kind` | `u32` | little | spec | \| 84 + 20·n + 20·k \| the kind of set `k`, a `Double Value Object` \| |
| 96 | 4 | `radius` | `u32` | little | spec | \| 96 + 40·n + 20·k \| the radius of set `k`, a `CLSID_JDim` \| |

Unstated regions:

- `0..72` (72 B): Other feature fields.
- `76..84` (8 B): Other feature fields.
- `88..96` (8 B): Other feature fields.

## `chamfer_slots`

Spec §7.4 · layout: byte offsets · size: 188 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `kind` | `u32` | little | spec | \| 68 \| the chamfer type, a `Double Value Object` \| |
| 96 | 4 | `reference` | `u32` | little | spec | \| 96 \| the `CLSID_JMTopologyProxy` of the reference face, or `0` \| |
| 128 | 4 | `edges` | `u32` | little | spec | \| 128 \| the `CLSID_JMTopologyProxy` of the edges \| |
| 156 | 4 | `first` | `u32` | little | spec | \| 156 \| the first setback, a `CLSID_JDim` \| |
| 184 | 4 | `second` | `u32` | little | spec | \| 184 \| the second setback or the angle, a `CLSID_JDim`, or `0` \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.
- `100..128` (28 B): Other feature fields.
- `132..156` (24 B): Other feature fields.
- `160..184` (24 B): Other feature fields.

## `thin_wall_slots`

Spec §7.5 · layout: byte offsets · size: 128 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `kind` | `u32` | little | spec | \| 68 \| the thin-wall type, a `Double Value Object` \| |
| 96 | 4 | `thickness` | `u32` | little | spec | \| 96 \| the wall thickness, a `CLSID_JDim` \| |
| 124 | 4 | `faces` | `u32` | little | spec | \| 124 \| the `CLSID_JMTopologyProxy` of the open faces \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.
- `100..124` (24 B): Other feature fields.

## `loft_slots`

Spec §5.3 · layout: byte offsets · size: 444 B

Offsets are relative to the end of the function name, plus 20 bytes for each section.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/lofts.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 140 | 4 | `first_extent` | `u32` | little | spec | Two `Double Value Object` identifiers are 140 + 20·`n` and 224 + 20·`n` bytes |
| 224 | 4 | `second_extent` | `u32` | little | spec | Two `Double Value Object` identifiers are 140 + 20·`n` and 224 + 20·`n` bytes |
| 440 | 4 | `guide_count` | `u32` | little | spec | The guide count `g` is the `u32` 440 + 20·`n` bytes after |

Unstated regions:

- `0..140` (140 B): Other feature fields.
- `144..224` (80 B): Other feature fields.
- `228..440` (212 B): Other feature fields.

## `operand_slot`

Spec §5.3 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/loft_guides.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `opening` | `u32` | little | spec | Its first `u32` is `0x00000010` · value `16` |
| 8 | 4 | `object` | `u32` | little | spec | identifier of its object is 8 bytes after its start |
| 12 | 16 | `class_guid` | `bytes[16]` | little | spec | The 16-byte class identifier of the object follows. |

Unstated regions:

- `4..8` (4 B): Unstated word.

## `operand_end`

Spec §5.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sketches/loft_guides.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `marker` | `u32` | little | spec | bytes after the start of that word is `1` · value `1` |

Unstated regions:

- `0..4` (4 B): Unstated word.

## `link_stream_header`

Spec §9.3 · layout: byte offsets · size: 12 B

The first file moniker follows the header.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `header` | `bytes[12]` | little | spec | then a file moniker at offset 12 |

## `visibility_header`

Spec §9.12 · layout: byte offsets · size: 4 B

The root node follows the form word.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/visibility.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `form` | `u32` | little | spec | The stream is a `u32` form word and one root node |

## `visibility_placement`

Spec §9.12 · layout: byte offsets · size: 140 B

The placement block of an entry. It states no visibility.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/visibility.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `head` | `u32[2]` | little | spec | A placement block has 140 bytes |
| 8 | 4 | `identifier` | `u32` | little | spec | A placement block has 140 bytes |
| 12 | 128 | `values` | `f64[16]` | little | spec | A placement block has 140 bytes |

## `visibility_property`

Spec §9.12 · layout: byte offsets · size: 12 B

Three words of a node property. They state no visibility.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/visibility.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `words` | `u32[3]` | little | spec | `p` property records of 12 bytes |

## `visibility_record`

Spec §9.12 · layout: byte offsets · size: 12 B

The head of an entry or a node of form 2.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/visibility.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `flags` | `u32` | little | spec | \| 0 \| `u32` flags \| |
| 4 | 4 | `reserved` | `u32` | little | spec | \| 4 \| `u32` `0` \| |
| 8 | 4 | `occurrence` | `u32` | little | spec | \| 8 \| `u32` object identifier \| |

## `family_member_header`

Spec §9.13 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/family.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `tag` | `bytes[4]` | little | spec | starts with the bytes `51 51 51 00` |
| 4 | 4 | `member` | `u32` | little | spec | the `u32` member identifier |

## `family_excluded_entry`

Spec §9.13 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/family.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `occurrence` | `u32` | little | spec | each a `u32` object identifier |

## `family_replacement_entry`

Spec §9.13 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/family.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `occurrence` | `u32` | little | spec | A replacement entry starts with an occurrence identifier |
| 4 | 4 | `first_word` | `u32` | little | spec | \| `r` replacement entries, each three `u32` words \| 12 `r` \| |
| 8 | 4 | `second_word` | `u32` | little | spec | \| `r` replacement entries, each three `u32` words \| 12 `r` \| |

## `family_replacement_tail`

Spec §9.13 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/family.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `first_zero` | `u32` | little | spec | \| two `u32` zero words \| 8 \| · value `0` |
| 4 | 4 | `second_zero` | `u32` | little | spec | \| two `u32` zero words \| 8 \| · value `0` |

## `family_block`

Spec §9.13 · layout: byte offsets · size: 24 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/family.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `opening` | `u32` | little | spec | two blocks, each a `u32` `1`, a 16-byte class identifier and a `u32` `0` · value `1` |
| 4 | 16 | `class_guid` | `bytes[16]` | little | spec | two blocks, each a `u32` `1`, a 16-byte class identifier and a `u32` `0` |
| 20 | 4 | `closing` | `u32` | little | spec | two blocks, each a `u32` `1`, a 16-byte class identifier and a `u32` `0` · value `0` |

## `family_occurrence_entry`

Spec §9.13 · layout: byte offsets · size: 111 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/family.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `occurrence` | `u32` | little | spec | An entry of the second list is the `u32` identifier |
| 4 | 104 | `placement` | `f64[13]` | little | spec | the 13 `f64` words of the placement |
| 108 | 3 | `trailing` | `bytes[3]` | little | spec | and 3 bytes |

## `feature_predecessor`

Spec §4.2 · layout: byte offsets · size: 44 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 40 | 4 | `previous` | `u32` | little | spec | function-name end + 40 |

Unstated regions:

- `0..40` (40 B): Offsets start after the counted function name.

## `section_view_owner`

Spec §4.1 · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features/unlisted.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `name_length` | `u32` | little | spec | \| 12 \| `u32` `19`, the byte count of the name with its zero byte \| · value `19` |
| 16 | 18 | `name` | `bytes[18]` | little | spec | \| 16 \| ASCII `SECTIONVIEWMANAGER` and one zero byte \| · value `"SECTIONVIEWMANAGER"` |
| 44 | 4 | `entry_count` | `u32` | little | spec | \| 44 \| `u32` count `N` of section views \| |

Unstated regions:

- `0..12` (12 B): Object frame and flag word.
- `34..44` (10 B): The zero byte of the name, then bytes that §4.1 does not state.

## `procedure_owner`

Spec §4.1 · layout: byte offsets · size: 63 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features/unlisted.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `name_length` | `u32` | little | spec | \| 12 \| `u32` `10`, the byte count of the name with its zero byte \| · value `10` |
| 16 | 9 | `name` | `bytes[9]` | little | spec | \| 16 \| ASCII `PROCEDURE` and one zero byte \| · value `"PROCEDURE"` |
| 58 | 1 | `form` | `u8` | little | spec | \| 58 \| `u8` `3` \| · value `3` |
| 59 | 4 | `entry_count` | `u32` | little | spec | \| 59 \| `u32` count `N` of procedural entries \| |

Unstated regions:

- `0..12` (12 B): Object frame and flag word.
- `25..58` (33 B): The zero byte of the name, then bytes that §4.1 does not state.

## `part_owner_rollback`

Spec §4.3 · layout: byte offsets · size: 72 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 60 | 4 | `marker` | `u32` | little | spec | 60, 64 and 68 are `16`, `0x80000000` |
| 64 | 4 | `flags` | `u32` | little | spec | 60, 64 and 68 are `16`, `0x80000000` |
| 68 | 4 | `last_feature` | `u32` | little | spec | 60, 64 and 68 are `16`, `0x80000000` |

Unstated regions:

- `0..60` (60 B): Offsets start after the zero byte of the function name.

## `dimension_older_450`

Spec §7.1 · layout: byte offsets · size: 202 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 136 | 4 | `marker` | `u32` | little | spec | The 450-byte dimension form · value `1` |
| 140 | 4 | `target` | `u32` | little | spec | The 450-byte dimension form |
| 190 | 4 | `target_repeat` | `u32` | little | spec | The 450-byte dimension form |
| 194 | 8 | `value` | `f64` | little | spec | The 450-byte dimension form |

Unstated regions:

- `0..136` (136 B): Fields before the marker are not read.
- `144..190` (46 B): Fields between the target references are not read.

## `dimension_older_410`

Spec §7.1 · layout: byte offsets · size: 182 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 116 | 4 | `marker` | `u32` | little | spec | The 410-byte dimension form · value `1` |
| 120 | 4 | `target` | `u32` | little | spec | The 410-byte dimension form |
| 170 | 4 | `target_repeat` | `u32` | little | spec | The 410-byte dimension form |
| 174 | 8 | `value` | `f64` | little | spec | The 410-byte dimension form |

Unstated regions:

- `0..116` (116 B): Fields before the marker are not read.
- `124..170` (46 B): Fields between the target references are not read.

## `dimension_older_358`

Spec §7.1 · layout: byte offsets · size: 170 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 104 | 4 | `marker` | `u32` | little | spec | The 358-byte dimension form · value `1` |
| 108 | 4 | `target` | `u32` | little | spec | The 358-byte dimension form |
| 158 | 4 | `target_repeat` | `u32` | little | spec | The 358-byte dimension form |
| 162 | 8 | `value` | `f64` | little | spec | The 358-byte dimension form |

Unstated regions:

- `0..104` (104 B): Fields before the marker are not read.
- `112..158` (46 B): Fields between the target references are not read.

## `dimension_older_348`

Spec §7.1 · layout: byte offsets · size: 166 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 100 | 4 | `marker` | `u32` | little | spec | The 348-byte dimension form · value `1` |
| 104 | 4 | `target` | `u32` | little | spec | The 348-byte dimension form |
| 154 | 4 | `target_repeat` | `u32` | little | spec | The 348-byte dimension form |
| 158 | 8 | `value` | `f64` | little | spec | The 348-byte dimension form |

Unstated regions:

- `0..100` (100 B): Fields before the marker are not read.
- `108..154` (46 B): Fields between the target references are not read.

## `dimension_legacy_317`

Spec §7.1 · layout: byte offsets · size: 142 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 92 | 4 | `marker` | `u32` | little | spec | The 317-byte dimension form · value `1` |
| 96 | 4 | `target` | `u32` | little | spec | The 317-byte dimension form |
| 130 | 4 | `target_repeat` | `u32` | little | spec | The 317-byte dimension form |
| 134 | 8 | `value` | `f64` | little | spec | The 317-byte dimension form |

Unstated regions:

- `0..92` (92 B): Fields before the marker are not read.
- `100..130` (30 B): Fields between the target references are not read.

## `dimension_legacy_325`

Spec §7.1 · layout: byte offsets · size: 150 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 92 | 4 | `marker` | `u32` | little | spec | The 325-byte · value `1` |
| 96 | 4 | `target` | `u32` | little | spec | The 325-byte |
| 138 | 4 | `target_repeat` | `u32` | little | spec | The 325-byte |
| 142 | 8 | `value` | `f64` | little | spec | The 325-byte |

Unstated regions:

- `0..92` (92 B): Fields before the marker are not read.
- `100..138` (38 B): Fields between the target references are not read.

## `dimension_legacy_289`

Spec §7.1 · layout: byte offsets · size: 138 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dimension.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 88 | 4 | `marker` | `u32` | little | spec | The 289-byte · value `1` |
| 92 | 4 | `target` | `u32` | little | spec | The 289-byte |
| 126 | 4 | `target_repeat` | `u32` | little | spec | The 289-byte |
| 130 | 8 | `value` | `f64` | little | spec | The 289-byte |

Unstated regions:

- `0..88` (88 B): Fields before the marker are not read.
- `96..126` (30 B): Fields between the target references are not read.

## `topology_proxy`

Spec §7.6 · layout: byte offsets · size: 34 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/proxy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 1 | `marker` | `u8` | little | spec | \| 16 \| `u8` `0xC8` \| · value `200` |
| 17 | 1 | `entity_kind` | `u8` | little | spec | \| 17 \| `u8` entity kind: |
| 21 | 4 | `body_key` | `u32` | little | spec | \| 21 \| `u32` body identifier (§12.1) for entity kind `15` \| |
| 30 | 4 | `face_name_count` | `u32` | little | spec | \| 30 \| `u32` count of named faces, `0` for entity kind `15` \| |

Unstated regions:

- `0..16` (16 B): Fields before the marker are not read.
- `18..21` (3 B): Fields before the body identifier are not read.
- `25..30` (5 B): Fields before the face name count are not read.

## `topology_proxy_bodies`

Spec §7.6 · layout: byte offsets · size: 29 B

The entries of the bodies follow the record.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/proxy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 1 | `marker` | `u8` | little | spec | \| 16 \| `u8` `0xC8` \| · value `200` |
| 17 | 1 | `entity_kind` | `u8` | little | spec | \| 17 \| `u8` entity kind: |
| 25 | 4 | `count` | `u32` | little | spec | It stores a `u32` body count at object offset 25 |

Unstated regions:

- `0..16` (16 B): Fields before the marker are not read.
- `18..25` (7 B): Fields before the body count are not read.

## `topology_proxy_body`

Spec §7.6 · layout: byte offsets · size: 17 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/proxy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `entity_kind` | `u8` | little | spec | \| 0 \| `u8` entity kind `15` \| |
| 4 | 4 | `body_key` | `u32` | little | spec | \| 4 \| `u32` body identifier (§12.1) \| |

Unstated regions:

- `1..4` (3 B): Fields before the body identifier are not read.
- `8..17` (9 B): Fields after the body identifier are not read.

## `spline_face`

Spec §7.6 · layout: byte offsets · size: 9 B

Offsets are relative to the kind byte. The poles follow the record.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/proxy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | \| 0 \| `u8` `24` \| · value `24` |
| 1 | 4 | `u_count` | `u32` | little | spec | \| 1 \| `u32` pole count `nu` in the u direction \| |
| 5 | 4 | `v_count` | `u32` | little | spec | \| 5 \| `u32` pole count `nv` in the v direction \| |

## `part_owner_bodies`

Spec §12.3 · layout: byte offsets · size: 59 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 33 | 4 | `entry_count` | `u32` | little | spec | holds a `u32` count `N` at offset 33 |

Unstated regions:

- `0..33` (33 B): §12.3 states no field before the entry count.
- `37..59` (22 B): §12.3 states no field between the entry count and the first entry.

## `part_owner_body_entry`

Spec §12.3 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `feature_object` | `u32` | little | spec | is an entry: a feature object identifier |
| 4 | 4 | `marker` | `bytes[4]` | little | spec | are `2c 04 04 01` for a `CLSID_JMGroup` object |
| 8 | 4 | `owner_object` | `u32` | little | spec | four bytes, the owner object |
| 12 | 4 | `feature_object_repeat` | `u32` | little | spec | feature object identifier again |

## `part_owner_body_count`

Spec §12.3 · layout: byte offsets · size: 403 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 399 | 4 | `record_count` | `u32` | little | spec | `E + 16N + 399` |

Unstated regions:

- `0..399` (399 B): Offsets count from the end of the entry table.

## `part_owner_body_record`

Spec §12.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `flags` | `u8` | little | spec | \| 0 \| `u8` flags: bit `0x01` set while the body is displayed \| |
| 1 | 1 | `zero` | `u8` | little | spec | \| 1 \| `u8` `0` \| · value `0` |
| 2 | 1 | `kind` | `u8` | little | spec | \| 2 \| `u8` kind: `1` design body, `2` construction body \| |
| 3 | 1 | `marker` | `u8` | little | spec | \| 3 \| `u8` marker: `0x84` and the optional bits `0x02`, `0x08` and `0x10` \| |
| 4 | 4 | `form` | `u32` | little | spec | \| 4 \| `u32` record form \| |

## `part_owner_body_zeros`

Spec §12.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `zeros` | `bytes[8]` | little | spec | 8 zero bytes follow the header |

## `group_member_slots`

Spec §4.2 · layout: byte offsets · size: 48 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/part_groups.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 32 | 4 | `tag` | `u32` | little | spec | \| 32 \| `u32` `0x80000010` \| · value `2147483664` |
| 36 | 4 | `count` | `u32` | little | spec | \| 36 \| `u32` member count `c` \| |
| 40 | 4 | `mark` | `u32` | little | spec | \| 40 \| `u32` `0x80000000` \| · value `2147483648` |
| 44 | 4 | `first_member` | `u32` | little | spec | \| 44 + 20·`k` \| `u32` identifier of member `k`, from 0 to `c` − 1 \| |

Unstated regions:

- `0..32` (32 B): Offsets start after the counted function name. §4.2 states no field before the marker.

## `group_mirror_slots`

Spec §4.2 · layout: byte offsets · size: 104 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/part_groups.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `plane` | `u32` | little | spec | \| 68 \| `u32` identifier of the mirror plane \| |
| 88 | 4 | `tag` | `u32` | little | spec | \| 88 \| `u32` `0x80000010` \| · value `2147483664` |
| 92 | 4 | `count` | `u32` | little | spec | \| 92 \| `u32` seed count `s` \| |
| 96 | 4 | `mark` | `u32` | little | spec | \| 96 \| `u32` `0x80000000` \| · value `2147483648` |
| 100 | 4 | `first_seed` | `u32` | little | spec | \| 100 + 20·`k` \| `u32` identifier of seed `k`, from 0 to `s` − 1 \| |

Unstated regions:

- `0..68` (68 B): Offsets start after the counted function name. The predecessor at 40 is the `feature_predecessor` record.
- `72..88` (16 B): §4.2 states no field between the mirror plane and the seed list.

## `part_owner_body_tail`

Spec §12.3 · layout: byte offsets · size: 17 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `body_id` | `u32` | little | spec | \| 0 \| `u32` body identifier \| |
| 4 | 4 | `style` | `u32` | little | spec | \| 4 \| `u32` style: `0`, or bit 31 set and the style index in the low bits \| |
| 8 | 1 | `one` | `u8` | little | spec | \| 8 \| `u8` `1` \| · value `1` |
| 9 | 4 | `feature` | `u32` | little | spec | \| 9 \| `u32` identifier of the feature object \| |
| 13 | 4 | `feature_count` | `u32` | little | spec | \| 13 \| `u32` feature count `m` \| |

## `part_owner_older_body_start`

Spec §12.3 · layout: byte offsets · size: 410 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records/older.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 399 | 11 | `prefix` | `bytes[11]` | little | spec | are `01 00 01` and eight zero bytes · value `[1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]` |

Unstated regions:

- `0..399` (399 B): Offsets count from the end of the entry table.

## `part_owner_older_body_record`

Spec §12.3 · layout: byte offsets · size: 17 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records/older.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `flags` | `u8` | little | spec | \| 0 \| `u8` flags \| |
| 1 | 1 | `zero` | `u8` | little | spec | \| 1 \| `u8` value `0` \| · value `0` |
| 2 | 1 | `kind` | `u8` | little | spec | \| 2 \| `u8` body kind: `1` design body, `2` construction body \| |
| 3 | 1 | `marker` | `u8` | little | spec | \| 3 \| `u8` marker: `0x06` for a design body, `0x05` for a construction body \| |
| 4 | 4 | `creator` | `u32` | little | spec | \| 4 \| `u32` identifier of the creator object \| |
| 8 | 4 | `style` | `u32` | little | spec | \| 8 \| `u32` style of the body \| |
| 12 | 1 | `one` | `u8` | little | spec | \| 12 \| `u8` value `1` \| · value `1` |
| 13 | 4 | `creator_repeat` | `u32` | little | spec | \| 13 \| `u32` identifier of the creator object again \| |

## `part_owner_older_body_ones`

Spec §12.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records/older.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `one` | `u32` | little | spec | two `u32` words of value 1 follow · value `1` |
| 4 | 4 | `one_repeat` | `u32` | little | spec | two `u32` words of value 1 follow · value `1` |

## `part_owner_function_end`

Spec §12.3 · layout: byte offsets · size: 68 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/body_records/older.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `reference_count` | `u32` | little | spec | The first four of these bytes are the `u32` value 2 · value `2` |

Unstated regions:

- `4..68` (64 B): The bytes after the count are not read.

## `sheet_cutout_slots`

Spec §6.1 · layout: byte offsets · size: 356 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents/sheet_cut.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 352 | 4 | `cut_option` | `u32` | little | spec | names the cut option, a `Double Value Object`. |

Unstated regions:

- `0..352` (352 B): Cutout slots and other feature fields.

## `reference_engine`

Spec §9.17 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/embedded.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `site` | `u32` | little | spec | \| 8 \| `u32` identifier of the `CLSID_JSite` object of the embedded document \| |

Unstated regions:

- `0..8` (8 B): §9.17 states no field before `site` at these bytes.

## `weld_part_tail`

Spec §9.17 · layout: byte offsets · size: 44 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/embedded.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 40 | 4 | `reference` | `u32` | little | spec | \| 40 \| `u32` identifier of the `CLSID_JExtRefObject` object \| |

Unstated regions:

- `0..40` (40 B): §9.17 states no field before `reference` at these bytes.

## `external_reference`

Spec §9.17 · layout: byte offsets · size: 160 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/embedded.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 20 | 4 | `node` | `u32` | little | spec | \| 20 \| `u32` identifier of the `CLSID_JInterPartNode` object of the assembly \| |
| 56 | 72 | `rotation` | `f64[9]` | little | spec | \| 56 \| nine `f64`: the rotation of the occurrence, row-major \| |
| 128 | 24 | `translation` | `f64[3]` | little | spec | \| 128 \| three `f64`: the translation of the occurrence, in metres \| |
| 152 | 8 | `unit` | `f64` | little | spec | \| 152 \| `f64` `1` \| · value `1.0` |

Unstated regions:

- `0..20` (20 B): §9.17 states no field before `node` at these bytes.
- `24..56` (32 B): §9.17 states no field before `rotation` at these bytes.

## `inter_part_node`

Spec §9.17 · layout: byte offsets · size: 72 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/embedded.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 20 | 4 | `occurrence` | `u32` | little | spec | \| 20 \| `u32` identifier of the `CLSID_JAsmReference` object \| |
| 24 | 4 | `reference` | `u32` | little | spec | \| 24 \| `u32` identifier of the `CLSID_JExtRefObject` object of the embedded document \| |
| 68 | 4 | `occurrence_repeat` | `u32` | little | spec | \| 68 \| `u32` identifier of the `CLSID_JAsmReference` object again \| |

Unstated regions:

- `0..20` (20 B): §9.17 states no field before `occurrence` at these bytes.
- `28..68` (40 B): §9.17 states no field before `occurrence_repeat` at these bytes.

## `spline_edge`

Spec §7.6 · layout: byte offsets · size: 5 B

Offsets are relative to the kind byte. The poles follow the record.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/proxy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `kind` | `u8` | little | spec | \| 0 \| `u8` `27` \| · value `27` |
| 1 | 4 | `pole_count` | `u32` | little | spec | \| 1 \| `u32` pole count `n` \| |

## `default_styles`

Spec §16.2 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/display/library.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `version` | `u32` | little | spec | `u32 1` · value `1` |
| 4 | 4 | `model_key` | `u32` | little | spec | `u32` model style key |
| 8 | 4 | `construction_key` | `u32` | little | spec | `u32` construction style key |

## `display_style_record_header`

Spec §16.2 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/display/library.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `magic` | `bytes[2]` | little | spec | magic `07 00` · value `[7, 0]` |
| 2 | 1 | `version` | `u8` | little | spec | `u8 version` |
| 3 | 1 | `form` | `u8` | little | spec | `u8 form` |
| 4 | 4 | `tag` | `u32` | little | spec | `u32 5` · value `5` |
| 8 | 4 | `kind` | `u32` | little | spec | `u32 kind` |
| 12 | 4 | `key` | `u32` | little | spec | `u32 key` |
| 16 | 4 | `name_units` | `u32` | little | spec | `u32` UTF-16 code-unit count |

## `display_cache_info_header`

Spec §16.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/display/cache.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `magic` | `bytes[2]` | little | spec | magic `05 00` · value `[5, 0]` |
| 2 | 1 | `version` | `u8` | little | spec | `u8 version` |
| 3 | 1 | `flag` | `u8` | little | spec | `u8 flag` |
| 4 | 4 | `size` | `u32` | little | spec | `u32 size` |

## `display_cache_level_header`

Spec §16.3 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/display/cache.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `magic` | `bytes[2]` | little | spec | magic `04 00` · value `[4, 0]` |
| 2 | 1 | `version` | `u8` | little | spec | `u8 version` |
| 3 | 1 | `flag` | `u8` | little | spec | `u8 flag` |

## `display_cache_face_header`

Spec §16.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/display/cache.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `magic` | `bytes[2]` | little | spec | magic `03 00` · value `[3, 0]` |
| 2 | 1 | `version` | `u8` | little | spec | `u8 version` |
| 3 | 1 | `flag` | `u8` | little | spec | `u8 flag` |
| 4 | 4 | `hdr_size` | `u32` | little | spec | `u32 hdr_size` |

## `display_cache_mesh_header`

Spec §16.3 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/display/cache.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `magic` | `bytes[2]` | little | spec | magic `02 00` · value `[2, 0]` |
| 2 | 1 | `version` | `u8` | little | spec | `u8 version` |
| 3 | 1 | `flag` | `u8` | little | spec | `u8 flag` |
| 4 | 4 | `mesh_size` | `u32` | little | spec | `u32 mesh_size` |
| 8 | 4 | `vertex_count` | `u32` | little | spec | `u32 vertex_count` |
| 12 | 4 | `strip_ends` | `u32` | little | spec | `u32 strip_ends` |
| 16 | 4 | `flags` | `bytes[4]` | little | spec | four flag bytes `[f0, f1, f2, f3]` |

## `name_manager_header`

Spec §17.1 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/variables.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `count` | `u32` | little | spec | count `N` at object offset `8`, followed by `N` entries starting at object |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `double_value_object`

Spec §17.2 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/variables.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 8 | `value` | `f64` | little | spec | units at object offset `8`, a `u16` unit code at offset `16`, and a `u16` |
| 16 | 2 | `unit` | `u16` | little | spec | a `u16` unit code at offset `16`, and a `u16` |
| 18 | 2 | `flags` | `u16` | little | spec | flag word at offset `18`. |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `jdim_kind_header`

Spec §17.2 · layout: byte offsets · size: 9 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/variables.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 1 | `kind` | `u8` | little | spec | A `CLSID_JDim` object stores a `u8` dimension kind at object offset `8` |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).

## `assoc_relation_header`

Spec §17.3 · layout: byte offsets · size: 74 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/variables.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 70 | 4 | `sig_len` | `u32` | little | spec | port-signature byte count at object offset `70`. |

Unstated regions:

- `0..8` (8 B): The object frame (§3.1).
- `8..70` (62 B): Fixed header bytes before the port-signature byte count (§17.3).

## `assoc_relation_port`

Spec §17.3 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/variables.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 6 | 2 | `flag` | `u16` | little | spec | record offset `6` (`0x4000` for output port `0`, `0x8000` for input ports |
| 8 | 4 | `object_id` | `u32` | little | spec | and a `u32` object identifier at record offset `8`. |

Unstated regions:

- `0..6` (6 B): §17.3 states no field before the port flag.
- `12..28` (16 B): §17.3 states no field after the object identifier.

## `reference_plane_display`

Spec §8.2 · layout: byte offsets · size: 222 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 61 | 24 | `x_axis` | `f64[3]` | little | spec | offset 61, and a five-point closed coplanar orthogonal display rectangle at |
| 102 | 24 | `rect_corner_0` | `f64[3]` | little | spec | offsets 102, 126, 150, 174 and 198 (stride 24 bytes, in metres). |
| 126 | 24 | `rect_corner_1` | `f64[3]` | little | spec | offsets 102, 126, 150, 174 and 198 (stride 24 bytes, in metres). |
| 150 | 24 | `rect_corner_2` | `f64[3]` | little | spec | offsets 102, 126, 150, 174 and 198 (stride 24 bytes, in metres). |
| 174 | 24 | `rect_corner_3` | `f64[3]` | little | spec | offsets 102, 126, 150, 174 and 198 (stride 24 bytes, in metres). |
| 198 | 24 | `rect_corner_4` | `f64[3]` | little | spec | offsets 102, 126, 150, 174 and 198 (stride 24 bytes, in metres). |

Unstated regions:

- `0..61` (61 B): Point, normal, and object header covered by reference_plane.
- `85..102` (17 B): Header bytes before the five-point display rectangle.

## `reference_plane_construction_current`

Spec §8.2 · layout: byte offsets · size: 613 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/reference_planes.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 433 | 4 | `slot_tag` | `u32` | little | spec | When the slot header lies at offset 433, · value `16` |
| 437 | 4 | `slot_mark` | `u32` | little | spec | Those offsets apply when the slot header `(0x10, 0x80000000)` · value `2147483648` |
| 441 | 4 | `kind` | `u32` | little | spec | the selector is at offset 441, the three parent slots are at offsets 469, 497 |
| 469 | 4 | `first_parent` | `u32` | little | spec | the selector is at offset 441, the three parent slots are at offsets 469, 497 |
| 497 | 4 | `second_parent` | `u32` | little | spec | the selector is at offset 441, the three parent slots are at offsets 469, 497 |
| 525 | 4 | `third_parent` | `u32` | little | spec | and 525, the dimension or `Double Value Object` parameter is at offset 553, |
| 553 | 4 | `value` | `u32` | little | spec | and 525, the dimension or `Double Value Object` parameter is at offset 553, |
| 581 | 4 | `side` | `u32` | little | spec | and optional side and mode scalar slots lie at offsets 581 and 609. |
| 609 | 4 | `option` | `u32` | little | spec | and optional side and mode scalar slots lie at offsets 581 and 609. |

Unstated regions:

- `0..433` (433 B): Resolved plane, display rectangle, and object header.
- `445..469` (24 B): Slot GUID and next slot header.
- `473..497` (24 B): Slot GUID and next slot header.
- `501..525` (24 B): Slot GUID and next slot header.
- `529..553` (24 B): Slot GUID and next slot header.
- `557..581` (24 B): Slot GUID and next slot header.
- `585..609` (24 B): Slot GUID and next slot header.

## `coord_system_transform`

Spec §8.2 · layout: byte offsets · size: 1831 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/coord_system.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 1727 | 24 | `x_axis` | `f64[3]` | little | spec | nine row-major |
| 1751 | 24 | `y_axis` | `f64[3]` | little | spec | nine row-major |
| 1775 | 24 | `z_axis` | `f64[3]` | little | spec | nine row-major |
| 1799 | 24 | `origin` | `f64[3]` | little | spec | three origin coordinates in |
| 1823 | 8 | `one` | `f64` | little | spec | and `1.0` at offset 1823. |

Unstated regions:

- `0..1727` (1727 B): Header, associative function name, scalar slots, and parent reference.

## `thread_slots`

Spec §7.2 · layout: ordered slots (no stated byte offsets) · size: not stated

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/thread.rs`

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `properties` | `u32` | little | spec | \| 60 \| single \| the `CLSID_JMHolePropData` object with type `5` \| |
| 1 | `face` | `u32` | little | spec | \| 88 \| list of 1 \| the `CLSID_JMTopologyProxy` that selects the cylindrical face \| |
| 2 | `direction` | `u32` | little | spec | \| 120 \| list of 1 \| a `Double Value Object` direction code \| |
| 3 | `start` | `u32` | little | spec | \| 152 \| list of 1 \| the start `CLSID_JMTopologyProxy` (edge or vertex) \| |
| 4 | `depth` | `u32` | little | spec | \| 184 \| single \| a `Double Value Object` blind depth in metres, or `0` for full length \| |

## `draft_slots`

Spec §7.8 · layout: ordered slots (no stated byte offsets) · size: not stated

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/draft_move.rs`

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `angle` | `u32` | little | spec | \| 60 \| list of 1 \| a `CLSID_JDim` draft angle in radians \| |
| 1 | `faces` | `u32` | little | spec | \| 92 \| list of 1 \| the drafted `CLSID_JMTopologyProxy` faces \| |
| 2 | `mode` | `u32` | little | spec | \| 124 \| single \| a `Double Value Object` mode code \| |
| 3 | `neutral` | `u32` | little | spec | \| 152 \| single \| the neutral `ReferencePlaneObject` (§8.2) \| |

## `move_face_slots`

Spec §7.8 · layout: ordered slots (no stated byte offsets) · size: not stated

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/draft_move.rs`

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `faces` | `u32` | little | spec | \| 60 \| single \| the moved `CLSID_JMTopologyProxy` face or faces \| |
| 1 | `references` | `u32` | little | spec | \| 88, 116, 144 \| single \| optional reference `CLSID_JMTopologyProxy` objects \| |
| 2 | `distance` | `u32` | little | spec | \| 172 \| single \| a `CLSID_JDim` or `Double Value Object` distance in metres \| |
| 3 | `modes` | `u32` | little | spec | \| 200, 228, 256, 340, 368, 396 \| single \| `Double Value Object` mode codes \| |

## `insert_bend_slots`

Spec §15.2 · layout: byte offsets · size: 288 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal.rs`
- `crates/cadmpeg-codec-solidedge/src/variables/links.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 96 | 4 | `thickness` | `u32` | little | spec | thickness at + 96 |
| 124 | 4 | `code_1` | `u32` | little | spec | option codes at + 124, + 152, and + 180 |
| 152 | 4 | `code_2` | `u32` | little | spec | option codes at + 124, + 152, and + 180 |
| 180 | 4 | `code_3` | `u32` | little | spec | option codes at + 124, + 152, and + 180 |
| 208 | 4 | `radius` | `u32` | little | spec | inside radius at + 208 |
| 236 | 4 | `angle` | `u32` | little | spec | deflection angle (`CLSID_JDim`) at + 236 |
| 264 | 4 | `neutral_factor` | `u32` | little | spec | neutral factor at + 264 |
| 284 | 4 | `extra_scalar` | `u32` | little | spec | unread scalar at + 284 |

Unstated regions:

- `0..96` (96 B): Profile slot and preceding fields.
- `100..124` (24 B): Unstated fields.
- `128..152` (24 B): Unstated fields.
- `156..180` (24 B): Unstated fields.
- `184..208` (24 B): Unstated fields.
- `212..236` (24 B): Unstated fields.
- `240..264` (24 B): Unstated fields.
- `268..284` (16 B): Unstated fields.

## `sketch_3d_slots`

Spec §12.1 · layout: byte offsets · size: 100 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/spatial_sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 88 | 4 | `header` | `u32` | little | spec | single-slot header at name end + 88 |
| 96 | 4 | `sketch` | `u32` | little | spec | `CLSID_JMSketch3D` identifier at + 96 |

Unstated regions:

- `0..88` (88 B): Unstated fields.
- `92..96` (4 B): Slot mark word.

## `sketch_3d`

Spec §12.1 · layout: byte offsets · size: 24 B

A variable-length bitmap and member identifier list follow at offset 24.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/spatial_sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 20 | 4 | `count` | `u32` | little | spec | member count `n` (`u32`) at offset 20 |

Unstated regions:

- `0..20` (20 B): Object frame and unstated fields.

## `jline`

Spec §12.1 · layout: byte offsets · size: 73 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/spatial_sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 1 | `kind` | `u8` | little | spec | kind byte `3` at offset 8 · value `3` |
| 9 | 24 | `start` | `f64[3]` | little | spec | start point (`f64[3]`, metres) at 9 |
| 33 | 24 | `direction` | `f64[3]` | little | spec | unit direction (`f64[3]`) at 33 |
| 57 | 8 | `t0` | `f64` | little | spec | start parameter (`f64`, metres) at 57 |
| 65 | 8 | `length` | `f64` | little | spec | positive length (`f64`, metres) at 65 |

Unstated regions:

- `0..8` (8 B): Object frame.

## `curve_by_table_slots`

Spec §12.1 · layout: byte offsets · size: 100 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/spatial_sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 60 | 4 | `point_set_header` | `u32` | little | spec | single-slot `CLSID_JPointSet` |
| 68 | 4 | `point_set` | `u32` | little | spec | identifier at name end + 68 |
| 88 | 4 | `csys_header` | `u32` | little | spec | single-slot `CLSID_JMCoordinateSystem` |
| 96 | 4 | `csys` | `u32` | little | spec | identifier at + 96 |

Unstated regions:

- `0..60` (60 B): Unstated fields.
- `64..68` (4 B): Slot mark word.
- `72..88` (16 B): Unstated fields.
- `92..96` (4 B): Slot mark word.

## `point_set`

Spec §12.1 · layout: byte offsets · size: 412 B

Point coordinates follow from offset 412.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/spatial_sketch.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 408 | 4 | `count` | `u32` | little | spec | point count `n` (`u32`) at offset 408 |

Unstated regions:

- `0..408` (408 B): Unstated fields.

## `older_body_box_long`

Spec §6.7 · layout: byte offsets · size: 84 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents/open_join.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `prefix` | `bytes[12]` | little | spec | 12 bytes `00 00 00 00 88 00 00 0b 00 00 00 00` · value `[0, 0, 0, 0, 136, 0, 0, 11, 0, 0, 0, 0]` |
| 12 | 24 | `low` | `f64[3]` | little | spec | three `f64`: least x, y and z |
| 36 | 24 | `high` | `f64[3]` | little | spec | three `f64`: greatest x, y and z |
| 60 | 24 | `suffix` | `bytes[24]` | little | spec | 24 zero bytes follow the box · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |

## `older_body_box_short`

Spec §6.7 · layout: byte offsets · size: 64 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents/open_join.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `prefix` | `bytes[12]` | little | spec | 12 zero bytes come before the box · value `[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` |
| 12 | 24 | `low` | `f64[3]` | little | spec | three `f64`: least x, y and z |
| 36 | 24 | `high` | `f64[3]` | little | spec | three `f64`: greatest x, y and z |
| 60 | 4 | `suffix` | `bytes[4]` | little | spec | four zero bytes follow it · value `[0, 0, 0, 0]` |

## `pattern_occurrence_table`

Spec §8.1 · layout: byte offsets · size: 78 B

Offsets start after the parameter GUID, with the older parameter shift when applicable.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns/occurrences.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 74 | 4 | `count` | `u32` | little | spec | \| `E` + 74 \| `u32` occurrence count `n` \| |

Unstated regions:

- `0..74` (74 B): Fields before the occurrence count.

## `pattern_occurrence`

Spec §8.1 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns/occurrences.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `first_index` | `u16` | little | spec | \| 0 \| `u16` index along the first direction, from 0 \| |
| 2 | 2 | `second_index` | `u16` | little | spec | \| 2 \| `u16` index along the second direction, from 0 \| |
| 4 | 4 | `suppressed` | `u32` | little | spec | \| 4 \| `u32` suppression state: `0` active, `1` suppressed \| |
| 8 | 4 | `suppressed_repeat` | `u32` | little | spec | \| 8 \| `u32` suppression state, repeated \| |

## `smart_pattern_occurrence`

Spec §8.3 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/patterns/occurrences.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `made` | `u32` | little | spec | \| 0 \| `u32` made state: `1` for a copy, `0` for the seed or a suppressed occurrence \| |
| 4 | 4 | `separator` | `u32` | little | spec | \| 4 \| `u32` `1` \| |
| 8 | 4 | `name_length` | `u32` | little | spec | \| 8 \| `u32` name byte count, with its zero byte \| |

## `external_vertex_record`

Spec §6.2 · layout: byte offsets · size: 32 B

Offsets start after the geometry class identifier.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents/external_vertex.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `point` | `f64[3]` | little | spec | \| 0 \| three `f64` point components in metres \| |

Unstated regions:

- `24..32` (8 B): The eight bytes after the point.

## `external_text`

Spec §6.2 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/extents/external_vertex.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `units` | `u32` | little | spec | \| 4 \| `u32` count of UTF-16LE code units \| |

Unstated regions:

- `0..4` (4 B): The word before the code-unit count.

## `construction_object`

Spec §12.1 · layout: byte offsets · size: 140 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/features.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `state` | `u32` | little | spec | \| 12 \| `u32` state word \| |
| 136 | 4 | `block_count` | `u32` | little | spec | \| 136 \| `u32` byte count `L`; `L` bytes, a `u32` byte count and the function name follow \| |

Unstated regions:

- `0..12` (12 B): The object frame and the word before the state.
- `16..136` (120 B): The prefix between the state and the function block count.

## `external_vertex_link`

Spec §6.2 · layout: byte offsets · size: 20 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 16 | 4 | `reverse_site` | `u32` | little | spec | at offset 16 names a `CLSID_JReverseSite` object |

Unstated regions:

- `0..16` (16 B): The object frame and fields before the reverse-site reference.

## `attached_contour_slots`

Spec §15.9 · layout: byte offsets · size: 972 B

Offsets are relative to the end of the function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/sheet_metal/attached_contour.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 68 | 4 | `profile` | `u32` | little | spec | \| 68 \| the `CLSID_JProfile` open profile (§5.3) \| |
| 96 | 4 | `edge` | `u32` | little | spec | \| 96 \| the `CLSID_JMTopologyProxy` first edge (§7.6) \| |
| 124 | 4 | `thickness_side` | `u32` | little | spec | \| 124 \| `Double Value Object` thickness side \| |
| 152 | 4 | `thickness` | `u32` | little | spec | \| 152 \| `Double Value Object` sheet thickness \| |
| 180 | 4 | `kind` | `u32` | little | spec | \| 180 \| `Double Value Object` extent kind \| |
| 208 | 4 | `projection_side` | `u32` | little | spec | \| 208 \| `Double Value Object` projection side \| |
| 236 | 4 | `distance` | `u32` | little | spec | \| 236 \| `CLSID_JDim` extent distance \| |
| 264 | 4 | `radius` | `u32` | little | spec | \| 264 \| `Double Value Object` inside bend radius \| |
| 292 | 4 | `neutral_factor` | `u32` | little | spec | \| 292 \| `Double Value Object` neutral factor \| |
| 348 | 4 | `relief_type` | `u32` | little | spec | \| 348 \| `Double Value Object` relief type \| |
| 376 | 4 | `relief_width` | `u32` | little | spec | \| 376 \| `Double Value Object` relief width \| |
| 404 | 4 | `relief_length` | `u32` | little | spec | \| 404 \| `Double Value Object` relief length \| |
| 432 | 4 | `corner_relief` | `u32` | little | spec | \| 432 \| `Double Value Object` corner relief kind \| |
| 460 | 4 | `miter_position` | `u32` | little | spec | \| 460 \| `Double Value Object` miter position code \| |
| 488 | 4 | `miter_type_1` | `u32` | little | spec | \| 488 \| `Double Value Object` first miter type code \| |
| 516 | 4 | `miter_type_2` | `u32` | little | spec | \| 516 \| `Double Value Object` second miter type code \| |
| 544 | 4 | `miter_side_1` | `u32` | little | spec | \| 544 \| `Double Value Object` first miter side code \| |
| 572 | 4 | `miter_side_2` | `u32` | little | spec | \| 572 \| `Double Value Object` second miter side code \| |
| 656 | 4 | `miter_angle_1` | `u32` | little | spec | \| 656 \| `Double Value Object` first miter angle \| |
| 684 | 4 | `miter_angle_2` | `u32` | little | spec | \| 684 \| `Double Value Object` second miter angle \| |
| 740 | 4 | `more_edges` | `u32` | little | spec | \| 740 \| the `CLSID_JMTopologyProxy` further edges (§7.6) \| |
| 828 | 4 | `corner_treatment` | `u32` | little | spec | \| 828 \| `Double Value Object` corner treatment code \| |
| 884 | 4 | `corner_gap` | `u32` | little | spec | \| 884 \| `Double Value Object` corner gap \| |
| 912 | 4 | `bend_method` | `u32` | little | spec | \| 912 \| `Double Value Object` bend method \| |
| 940 | 4 | `bend_deduction` | `u32` | little | spec | \| 940 \| `Double Value Object` bend deduction \| |
| 968 | 4 | `bend_allowance` | `u32` | little | spec | \| 968 \| `Double Value Object` bend allowance \| |

Unstated regions:

- `0..68` (68 B): Other feature fields.
- `72..96` (24 B): Other feature fields.
- `100..124` (24 B): Other feature fields.
- `128..152` (24 B): Other feature fields.
- `156..180` (24 B): Other feature fields.
- `184..208` (24 B): Other feature fields.
- `212..236` (24 B): Other feature fields.
- `240..264` (24 B): Other feature fields.
- `268..292` (24 B): Other feature fields.
- `296..348` (52 B): Other feature fields.
- `352..376` (24 B): Other feature fields.
- `380..404` (24 B): Other feature fields.
- `408..432` (24 B): Other feature fields.
- `436..460` (24 B): Other feature fields.
- `464..488` (24 B): Other feature fields.
- `492..516` (24 B): Other feature fields.
- `520..544` (24 B): Other feature fields.
- `548..572` (24 B): Other feature fields.
- `576..656` (80 B): Other feature fields.
- `660..684` (24 B): Other feature fields.
- `688..740` (52 B): Other feature fields.
- `744..828` (84 B): Other feature fields.
- `832..884` (52 B): Other feature fields.
- `888..912` (24 B): Other feature fields.
- `916..940` (24 B): Other feature fields.
- `944..968` (24 B): Other feature fields.

## `reference_plane_parent_slots`

Spec §8.2 · layout: byte offsets · size: 268 B

Offsets are relative to the end of the counted construction function name.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/reference_planes/parents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 40 | 4 | `kind` | `u32` | little | spec | \| 40 \| identifier of a `Double Value Object`, the construction type \| |
| 68 | 4 | `first_parent` | `u32` | little | spec | \| 68 \| first parent \| |
| 96 | 4 | `second_parent` | `u32` | little | spec | \| 96 \| second parent \| |
| 124 | 4 | `edge` | `u32` | little | spec | \| 124 \| edge or third point \| |
| 152 | 4 | `measure` | `u32` | little | spec | \| 152 \| distance or angle scalar, or curve-end scalar \| |
| 180 | 4 | `side` | `u32` | little | spec | \| 180 \| identifier of a `Double Value Object`, the side \| |
| 208 | 4 | `edge_sense` | `u32` | little | spec | \| 208 \| identifier of a `Double Value Object`, the edge sense \| |
| 264 | 4 | `key_point` | `u32` | little | spec | \| 264 \| key point \| |

Unstated regions:

- `0..40` (40 B): Other operand data and slot headers.
- `44..68` (24 B): Other operand data and slot headers.
- `72..96` (24 B): Other operand data and slot headers.
- `100..124` (24 B): Other operand data and slot headers.
- `128..152` (24 B): Other operand data and slot headers.
- `156..180` (24 B): Other operand data and slot headers.
- `184..208` (24 B): Other operand data and slot headers.
- `212..264` (52 B): Other operand data and slot headers.

## `assembly_ref_plane_prefix`

Spec §9.7 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 4 | `word` | `u32` | little | spec | \| 8 \| Reference-plane control word. \| |
| 12 | 4 | `name_count` | `u32` | little | spec | \| 12 \| UTF-16LE code-unit count of the plane name. \| |

Unstated regions:

- `0..8` (8 B): Object header before the reference-plane fields.

## `assembly_ref_plane_frame`

Spec §9.7 · layout: byte offsets · size: 80 B

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/assembly/relations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `header` | `bytes[8]` | little | spec | \| 0 \| Plane geometry header. \| · value `[1, 25, 0, 7, 0, 0, 0, 14]` |
| 8 | 24 | `point` | `f64[3]` | little | spec | \| 8 \| Point on the plane, in metres. \| |
| 32 | 24 | `normal` | `f64[3]` | little | spec | \| 32 \| Unit plane normal. \| |
| 56 | 24 | `x_axis` | `f64[3]` | little | spec | \| 56 \| Orthogonal unit local X-axis. \| |

## `hole_thread_names`

Spec §7.2 · layout: byte offsets · size: 102 B

Offsets are relative to the designation end.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 98 | 4 | `first_name_length` | `u32` | little | spec | The first starts 98 bytes |

Unstated regions:

- `0..98` (98 B): Uninterpreted thread fields.

## `hole_thread_drill`

Spec §7.2 · layout: byte offsets · size: 72 B

Offsets are relative to the third name end.

Parsed by:
- `crates/cadmpeg-codec-solidedge/src/dressup.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 64 | 8 | `tap_drill` | `f64` | little | spec | starts 64 bytes after the third name end |

Unstated regions:

- `0..64` (64 B): Uninterpreted thread fields.

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| Navigator entry grammar | §4.1 | Counted identifier lists and the counted name set the positions of the constant blocks and words. Their lengths are fixed (147 bytes before the name, 68 after it, 115 before the optional solver name, and 8 before the section count); their object offsets are variable. Each counted section has four words and its pairs. The first three entries in build order are base planes, a fixed count in this variable grammar. After the final state word the tail is absent, one word, or an opaque 32-byte block. |
