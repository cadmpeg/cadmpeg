<!-- Generated from docs/layouts/edrawings.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `edrawings` record layouts

Source of truth: [`docs/formats/edrawings.md`](../../docs/formats/edrawings.md).
Table source: `docs/layouts/edrawings.toml`.

The optional 92-byte archive prefix and the wrapper of the `eModel` member have
fixed offsets. The model stream is a tag grammar whose records follow
version-driven length rules.

## `archive_prefix`

Spec §1.1 · layout: byte offsets · size: 92 B

Fixed 92-byte prefix before `PK\x03\x04` on prefixed eDrawings archives.

Parsed by:
- `crates/cadmpeg-codec-edrawings/src/detect.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 7 | `magic` | `bytes[7]` | little | spec | \| Magic \| 7 bytes \| · value `[91, 1, 0, 0, 0, 190, 13]` |
| 7 | 13 | `label` | `bytes[13]` | little | spec | \| Label \| 13 bytes \| · value `"2008+ archive"` |
| 88 | 4 | `sentinel` | `u32` | little | spec | \| Sentinel \| 4 bytes \| · value `2147483647` |

Unstated regions:

- `20..88` (68 B): Reserved zero bytes.

## `wrapper`

Spec §2.1 · layout: byte offsets · size: 47 B

Comment line, `I` record, `B` record, and the `Z` tag. The zlib stream starts at offset 47.

Parsed by:
- `crates/cadmpeg-codec-edrawings/src/stream.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 15 | `comment` | `bytes[15]` | little | spec | \| Comment line \| 15 bytes \| |
| 15 | 5 | `info` | `bytes[5]` | little | spec | \| `I` record \| 5 bytes \| |
| 20 | 26 | `bounds` | `bytes[26]` | little | spec | \| `B` record \| 26 bytes \| |
| 46 | 1 | `body_tag` | `u8` | little | spec | Tag `0x5a`, one zlib stream · value `90` |

## `wrapper_comment`

Spec §2.1 · layout: byte offsets · size: 15 B

Parsed by:
- `crates/cadmpeg-codec-edrawings/src/stream.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `prefix` | `bytes[8]` | little | spec | ASCII `;; HSF V<major>.<minor> ` · value `";; HSF V"` |

Unstated regions:

- `8..15` (7 B): The version number, a space, and the line end byte `0x0a`. The reader reads up to the line end byte.

## `wrapper_info`

Spec §2.1 · layout: byte offsets · size: 5 B

Parsed by:
- `crates/cadmpeg-codec-edrawings/src/stream.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `tag` | `u8` | little | spec | Tag `0x49`, then a `u32` little-endian. · value `73` |
| 1 | 4 | `value` | `u32` | little | spec | Tag `0x49`, then a `u32` little-endian. |

## `wrapper_bounds`

Spec §2.1 · layout: byte offsets · size: 26 B

Parsed by:
- `crates/cadmpeg-codec-edrawings/src/stream.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `tag` | `u8` | little | spec | Tag `0x42`, one flag byte · value `66` |
| 1 | 1 | `flag` | `u8` | little | spec | Tag `0x42`, one flag byte |
| 2 | 12 | `min` | `f32[3]` | little | spec | the minimum corner `x y z` |
| 14 | 12 | `max` | `f32[3]` | little | spec | the maximum corner `x y z` |

## `wrapper_bounds_precision`

Spec §2.1 · layout: byte offsets · size: 27 B

Parsed by:
- `crates/cadmpeg-codec-edrawings/src/stream.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `tag` | `u8` | little | spec | Tag `0x42`, one precision byte, one flag byte · value `66` |
| 1 | 1 | `precision` | `u8` | little | spec | one precision byte, one flag byte |
| 2 | 1 | `flag` | `u8` | little | spec | one precision byte, one flag byte |
| 3 | 12 | `min` | `f32[3]` | little | spec | the minimum corner `x y z` |
| 15 | 12 | `max` | `f32[3]` | little | spec | the maximum corner `x y z` |

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| Model stream records | §3 | A tag grammar: every opcode has its own length rule, and the record offsets depend on the preceding values. |
