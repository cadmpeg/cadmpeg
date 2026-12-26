<!-- Generated from docs/layouts/property_set.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `property_set` record layouts

Source of truth: [`docs/formats/property_set.md`](../../docs/formats/property_set.md).
Table source: `docs/layouts/property_set.toml`.

## `stream_header`

Spec §1 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-container/src/property_set/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `byte_order` | `u16` | little | spec | byte-order mark at offset 0 · value `65534` |
| 2 | 2 | `version` | `u16` | little | spec | version at offset 2 |
| 4 | 4 | `system_identifier` | `u32` | little | spec | system identifier is at offset 4 |
| 8 | 16 | `clsid` | `bytes[16]` | little | spec | class identifier at offset 8 |
| 24 | 4 | `section_count` | `u32` | little | spec | section count at offset 24 |

## `section_entry`

Spec §1 · layout: byte offsets · size: 20 B

Parsed by:
- `crates/cadmpeg-container/src/property_set/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `fmtid` | `bytes[16]` | little | spec | format identifier (FMTID) at offset 0 |
| 16 | 4 | `section_offset` | `u32` | little | spec | from the start of the stream at offset 16 |

## `section_header`

Spec §2 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-container/src/property_set/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `size` | `u32` | little | spec | size in bytes at offset 0 |
| 4 | 4 | `property_count` | `u32` | little | spec | property count at offset 4 |

## `property_entry`

Spec §2 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-container/src/property_set/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `property_id` | `u32` | little | spec | property identifier at offset 0 |
| 4 | 4 | `value_offset` | `u32` | little | spec | from the start of the section at offset 4 |

## `value_header`

Spec §3 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-container/src/property_set/value.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `type` | `u16` | little | spec | type at offset 0 |
| 2 | 2 | `padding` | `u16` | little | spec | padding of zero at offset 2 · value `0` |

## `dictionary_entry`

Spec §4 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-container/src/property_set/frame.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `property_id` | `u32` | little | spec | property identifier at offset 0 |
| 4 | 4 | `name_length` | `u32` | little | spec | name length at offset 4 |
