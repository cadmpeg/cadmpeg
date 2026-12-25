<!-- Generated from docs/layouts/catia.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `catia` record layouts

Source of truth: [`docs/formats/catia.md`](../../docs/formats/catia.md).
Table source: `docs/layouts/catia.toml`.

Covers the container headers and stream directory (§3), the `SurfacicReps`
roster rows and analytic surface records (§3.5, §5.8), the `0x60` curve-support
row (§5.5), the consolidated record framing families (§6), the outer schema
records (§7), the zero-entity `a9 03` framing (§8), and the E5 framing (§9).

§1 states the global rule: all multi-byte integers are little-endian unless
explicitly marked BE, and float coordinates are in millimetres. Records that use
the big-endian lane say so per field.

## Tag inventory

| Tag | Name | Payload | Meaning | Spec |
| --- | ---- | ------: | ------- | ---- |
| `FINJPL  ` | named stream block | variable | starts named stream blocks after the outer preamble; two trailing spaces are part of the marker | §4 |
| `7C 02` | source-schema string catalog | variable | total-length-framed source-schema string catalog in the outer preamble | §4 |
| `7C D9` | literal float data | variable | literal float-data bytes; not a framed record family | §4 |
| `10 24 04 ff ff 00 00 00` | standard edge-table delimiter | 0 B | delimits the standard edge table in the inner body | §4 |
| `05 08 01` | vertex XYZ record | 12 B | 15-byte vertex XYZ record: the three-byte marker plus three little-endian f32 coordinates | §4 |
| `a9 03` | zero-entity record family | variable | zero-entity native record family in the outer preamble | §4 |
| `E5 0D 03` | E5 record family | variable | E5 native record family in the preamble or a FINJPL segment | §4 |

## `outer_header`

Spec §3.1 · layout: byte offsets · size: 64 B

`directory_offset + directory_length <= file_size`. The parser reads the magic, the directory words, and the fill. Matching fill selects an outer body that starts at byte 64. `hdr_flags` are not read.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `magic` | `bytes[8]` | little | spec | 0x00..0x07 magic = "V5_CFV2\0" · value `"V5_CFV2\u0000"` |
| 8 | 4 | `directory_offset` | `u32` | big | spec | 0x08..0x0B directory_offset = u32 BE |
| 12 | 4 | `directory_length` | `u32` | big | spec | 0x0C..0x0F directory_length = u32 BE |
| 16 | 8 | `fill_ff` | `bytes[8]` | little | spec | 0x10..0x17 fill_ff = ff * 8 |
| 24 | 32 | `fill_00` | `bytes[32]` | little | spec | 0x18..0x37 fill_00 = 00 * 32 |
| 56 | 8 | `hdr_flags` | `bytes[8]` | little | spec | 0x38..0x3F hdr_flags = 8 raw bytes (not constant) |

## `preview_stream_prefix`

Spec §3.3 · layout: byte offsets · size: 4 B

Four-byte prefix preceding a JPEG preview in the outer `CATPreview` stream.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `reserved` | `bytes[4]` | little | spec | four-byte zero prefix (`00 00 00 00`) · value `[0, 0, 0, 0]` |

## `property_sets_header`

Spec §3.3 · layout: byte offsets · size: 7 B

Header of an outer `CATPropertySets` stream. `byte_order` selects little-endian (`01 01 00`) or big-endian (`00 00 01`) encoding for `set_count` and every multi-byte integer in the stream.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/property_sets.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `byte_order` | `bytes[3]` | little | spec | a three-byte byte-order marker (`01 01 00` for little-endian or `00 00 01` for big-endian) |
| 3 | 4 | `set_count` | `u32` | unstated | spec | Byte order is selected by `byte_order`: `01 01 00` is little-endian and `00 00 01` is big-endian. |

## `container_declaration_header`

Spec §3.1 · layout: byte offsets · size: 40 B

The two names, the terminal `03 00 f7 00 03 00 00 00`, and the 16-byte identifier follow this header. The three first blocks end at `64 + 8*ceil((n1+n2+2)/8)`; `length_units` includes the later blocks.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `stored_word_0` | `u32` | little | spec | a `u32le` at `r+0` |
| 4 | 4 | `length_units` | `u32` | little | spec | The word at `r+4` is the length of the complete declaration |
| 8 | 4 | `table_id` | `u32` | little | spec | The table identifier is a `u32le` at `r+8` |
| 12 | 4 | `ordinal` | `u32` | little | spec | The ordinal is a `u32le` at `r+12` |
| 16 | 8 | `declaration_prefix` | `bytes[8]` | little | spec | Bytes `r+16..r+24` are `01 00 6c 00 02 00 00 00` · value `[1, 0, 108, 0, 2, 0, 0, 0]` |
| 24 | 4 | `stored_word_2` | `u32` | little | spec | a `u32le` at `r+24` |
| 28 | 4 | `zero_word` | `u32` | little | spec | The `u32le` at `r+28` is zero · value `0` |
| 32 | 4 | `class_anchor` | `bytes[4]` | little | spec | Bytes `r+32..r+36` are `02 00 81 20` · value `[2, 0, 129, 32]` |
| 36 | 4 | `name_units` | `u32` | little | spec | The `u32le` at `r+36` equals `ceil((n1+n2+2)/8)+1` |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/container.rs` — The parser admits the three table identifiers named in §3.1.
- `crates/cadmpeg-codec-catia/src/container.rs` — The parser checks the name-unit word against the two stored names.

## `inner_header`

Spec §3.2 · layout: byte offsets · size: 16 B

Sixteen-byte nested header. Eight `ff` bytes and eight zero bytes follow it in a store that the outer directory lists (§3.2). `diroff = inner + A`.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `magic` | `bytes[8]` | little | spec | inner = first "V5_CFV2\0" after outer byte 8 |
| 8 | 4 | `directory_offset_delta` | `u32` | big | spec | A = u32be(inner + 8) # directory offset-delta |
| 12 | 4 | `directory_length` | `u32` | big | spec | B = u32be(inner + 12) # directory length |

## `catalog_entry0_discriminator`

Spec §3.2 · layout: byte offsets · size: 174 B

Prefix of a stream-directory catalog. The entry-0 discriminator separates an embedded document from the nested stream store.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/nested_store.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 165 | 9 | `entry0` | `bytes[9]` | little | spec | the byte `01`, a big-endian u32, and a big-endian zero |

Unstated regions:

- `0..165` (165 B): Catalog bytes before the entry-0 discriminator are not fixed fields of this prefix.

## `stream_descriptor_header`

Spec §3.4 · layout: byte offsets · size: 84 B

Descriptor-relative. `k` extent structs of 20 bytes each follow at ds+0x54. The standard name form ends at the three-byte tail ds-3..ds (`00 00 00`); the legacy form starts at ds+0x10 and ends with the same UTF-16LE terminator, with zero fill through ds+0x50.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 12 | 4 | `logical_stream_length` | `u32` | big | spec | ds+0x0c : logical_stream_length (u32be) |
| 80 | 4 | `extent_count` | `u32` | big | spec | ds+0x50 : extent_count k (u32be) |

Unstated regions:

- `0..12` (12 B): The spec states no field between the descriptor start and the logical stream length at ds+0x0c.
- `16..80` (64 B): The standard name lies before ds and ends at the fixed tail ds-3..ds. In the legacy form, ds+0x10 starts the variable-length printable UTF-16LE run; its terminator and the remaining bytes through ds+0x50 are zero.

## `extent_struct`

Spec §3.4 · layout: byte offsets · size: 20 B

`inner + phys_off + phys_len <= filesize`, `phys_len != 0`, `log_len == phys_len`, `sum(log_len) == logical_stream_length`, and the extents tile the stream in `log_off` order.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `phys_off` | `u32` | big | spec | phys_off u32be # measured from the inner magic |
| 4 | 4 | `phys_len` | `u32` | big | spec | phys_len u32be |
| 8 | 4 | `log_len` | `u32` | big | spec | log_len u32be |
| 12 | 4 | `log_off` | `u32` | big | spec | log_off u32be |
| 16 | 4 | `trailing_word` | `u32` | big | spec | trailing_word u32be |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/container.rs` — The parser's directory magic matches the stated `file[diroff : diroff+16]` value.

## `visible_body_list_prefix`

Spec §3.1 · layout: byte offsets · size: 4 B

Each of the five lists starts with this count, and count u32le values follow it.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/body_selection.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | little | spec | <count:u32le> |

## `vertex_roster_row`

Spec §3.5 · layout: byte offsets · size: 7 B

The tags are unique and strictly increasing across the run.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | 7-byte records `54 <tag_u32le> 00 00` |
| 1 | 4 | `tag` | `u32` | little | spec | `54 <tag_u32le> 00 00` |
| 5 | 2 | `zero_run` | `bytes[2]` | little | spec | `54 <tag_u32le> 00 00`, with unique, strictly increasing tags |

## `freeform_surface_core`

Spec §3.5 · layout: byte offsets · size: 47 B

`mid` is `00 00` or `ff ff`. `f[0:3]` is the trimmed face's AABB centre, `f[3:6]` its AABB half-extents, `f[6:9]` its bounding-sphere centre, and `f[9]` the bounding-sphere radius. The containment invariant `|f[i]−f[6+i]| + f[3+i] ≤ f[9]` holds.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `tag` | `u32` | little | spec | `<tag_u32le> <mid> <10×f32le> <sign_i8>` (47 bytes) |
| 4 | 2 | `zero_run` | `bytes[2]` | little | spec | `<tag_u32le> <mid> <10×f32le> <sign_i8>` (47 bytes) |
| 6 | 40 | `bounds` | `f32[10]` | little | spec | `<tag_u32le> <mid> <10×f32le> <sign_i8>` (47 bytes) |
| 46 | 1 | `sign` | `i8` | little | spec | `sign ∈ {+1=0x01, −1=0xff}` |

## `surfacic_reps_header`

Spec §5.8 · layout: byte offsets · size: 14 B

Nine-byte prefix, header at byte 9, and one further byte. When that byte is `00`, the SURFACE section begins at byte 14.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 9 | `prefix` | `bytes[9]` | little | spec | opens with a nine-byte prefix |
| 9 | 4 | `magic` | `bytes[4]` | little | spec | the header `a5 d4 68 53` at byte 9 |
| 13 | 1 | `form` | `u8` | little | spec | When that byte is `00`, the SURFACE section begins at byte 14 |

## `analytic_surface_plane`

Spec §5.8 · layout: byte offsets · size: 49 B

Record start is `marker_pos − 5`. Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>`. The payload holds BE f32 parameters; the spec states its slot order but no per-slot offsets.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `target_tag` | `u32` | little | spec | Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>`, record start = `marker_pos − 5`. |
| 4 | 1 | `parameter_length` | `u8` | little | spec | \| plane \| `0x32` \| `0x02` \| 49 \| start+48 \| |
| 5 | 2 | `marker` | `bytes[2]` | little | spec | `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 7 | 1 | `kind` | `u8` | little | spec | \| plane \| `0x32` \| `0x02` \| 49 \| start+48 \| |
| 8 | 40 | `bounds` | `f32[10]` | little | spec | \| plane \| 0 \| `+8` \| |
| 48 | 1 | `sign` | `i8` | little | spec | The last byte stores a per-face orientation sign: `+1=0x01`, `−1=0xff`. |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/standard/records.rs` — The parser maps the plane marker to its analytic surface kind.
- `crates/cadmpeg-codec-catia/src/families/standard/records.rs` — The parser's kind-to-length low-byte map matches the spec table row for the plane.

## `analytic_surface_cylinder`

Spec §5.8 · layout: byte offsets · size: 73 B

Cylinder and cone share the parameter-length byte and record length; the kind byte distinguishes them. Payload slots are `[px py pz ax ay radius]` as BE f32.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `target_tag` | `u32` | little | spec | Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 4 | 1 | `parameter_length` | `u8` | little | spec | \| cylinder \| `0x33` \| `0x1a` \| 73 \| start+72 \| |
| 5 | 2 | `marker` | `bytes[2]` | little | spec | `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 7 | 1 | `kind` | `u8` | little | spec | \| cylinder \| `0x33` \| `0x1a` \| 73 \| start+72 \| |
| 8 | 24 | `carrier_parameters` | `f32[6]` | big | spec | Carrier parameters start at record-relative `+8`. Each scalar uses big-endian f32. |
| 32 | 40 | `bounds` | `f32[10]` | little | spec | \| cylinder \| 6 \| `+32` \| |
| 72 | 1 | `sign` | `i8` | little | spec | The last byte stores a per-face orientation sign: `+1=0x01`, `−1=0xff`. |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/standard/records.rs` — The parser maps the cylinder marker to its analytic surface kind.
- `crates/cadmpeg-codec-catia/src/families/standard/records.rs` — The parser's kind-to-length low-byte map matches the shared cylinder/cone row.

## `analytic_surface_cone`

Spec §5.8 · layout: byte offsets · size: 73 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `target_tag` | `u32` | little | spec | Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 4 | 1 | `parameter_length` | `u8` | little | spec | \| cone \| `0x34` \| `0x1a` \| 73 \| start+72 \| |
| 5 | 2 | `marker` | `bytes[2]` | little | spec | `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 7 | 1 | `kind` | `u8` | little | spec | \| cone \| `0x34` \| `0x1a` \| 73 \| start+72 \| |
| 8 | 24 | `carrier_parameters` | `f32[6]` | big | spec | Carrier parameters start at record-relative `+8`. Each scalar uses big-endian f32. |
| 32 | 40 | `bounds` | `f32[10]` | little | spec | \| cone \| 6 \| `+32` \| |
| 72 | 1 | `sign` | `i8` | little | spec | The last byte stores a per-face orientation sign: `+1=0x01`, `−1=0xff`. |

## `analytic_surface_sphere`

Spec §5.8 · layout: byte offsets · size: 65 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `target_tag` | `u32` | little | spec | Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 4 | 1 | `parameter_length` | `u8` | little | spec | \| sphere \| `0x35` \| `0x12` \| 65 \| start+64 \| |
| 5 | 2 | `marker` | `bytes[2]` | little | spec | `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 7 | 1 | `kind` | `u8` | little | spec | \| sphere \| `0x35` \| `0x12` \| 65 \| start+64 \| |
| 8 | 16 | `carrier_parameters` | `f32[4]` | big | spec | Carrier parameters start at record-relative `+8`. Each scalar uses big-endian f32. |
| 24 | 40 | `bounds` | `f32[10]` | little | spec | \| sphere \| 4 \| `+24` \| |
| 64 | 1 | `sign` | `i8` | little | spec | The last byte stores a per-face orientation sign: `+1=0x01`, `−1=0xff`. |

## `analytic_surface_torus`

Spec §5.8 · layout: byte offsets · size: 77 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `target_tag` | `u32` | little | spec | Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 4 | 1 | `parameter_length` | `u8` | little | spec | \| torus \| `0x38` \| `0x1e` \| 77 \| start+76 \| |
| 5 | 2 | `marker` | `bytes[2]` | little | spec | `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>` |
| 7 | 1 | `kind` | `u8` | little | spec | \| torus \| `0x38` \| `0x1e` \| 77 \| start+76 \| |
| 8 | 28 | `carrier_parameters` | `f32[7]` | big | spec | Carrier parameters start at record-relative `+8`. Each scalar uses big-endian f32. |
| 36 | 40 | `bounds` | `f32[10]` | little | spec | \| torus \| 7 \| `+36` \| |
| 76 | 1 | `sign` | `i8` | little | spec | The last byte stores a per-face orientation sign: `+1=0x01`, `−1=0xff`. |

## `standard_spline_support_row_u8`

Spec §5.5 · layout: byte offsets · size: 9 B

Both face references use the one-byte production. Widened face references change the row length; this fixed layout applies only to the one-byte form.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | marker `60` at `+0` |
| 1 | 4 | `allocation_tag` | `u32` | little | spec | allocation tag at `+1` through `+4` |
| 5 | 2 | `discriminator` | `bytes[2]` | little | spec | discriminator `00 00` or `ff ff` at `+5` through `+6` |
| 7 | 1 | `face_ref_0` | `u8` | little | spec | the references occupy `+7` and `+8` |
| 8 | 1 | `face_ref_1` | `u8` | little | spec | the references occupy `+7` and `+8` |

## `a_family_frame`

Spec §6 · layout: byte offsets · size: 7 B

Header only; the width-`W` header token occupies +7..+7+W and the payload starts at +7+W. `next = +7+W+payload_len`. The canonical header token is retained independently of the class-specific payload; it does not supply a per-record object id.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `family` | `u8` | little | spec | byte0 = 0xA4 + W (a5/a6/a7 for W=1/2/3) |
| 1 | 1 | `flag` | `u8` | little | spec | flag 0x03/0x13/0x83 |
| 2 | 1 | `class` | `u8` | little | spec | +2 class +3 payload_len:u32le +7 header_token (W bytes) |
| 3 | 4 | `payload_len` | `u32` | little | spec | +3 payload_len:u32le +7 header_token (W bytes) payload @ +7+W |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/wire/records.rs` — The parser derives the family width from `data[pos] - 0xa4`, matching the stated `0xA4 + W` rule.

## `b_family_frame`

Spec §6 · layout: byte offsets · size: 4 B

Header only; the width-`W` header token occupies +4..+4+W and the payload starts at +4+W. `next = +4+W+payload_len`.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `family` | `u8` | little | spec | byte0 = 0xB1 + W (b2/b3/b4) |
| 1 | 1 | `flag` | `u8` | little | spec | flag bytes 0x03/0x13/0x83 |
| 2 | 1 | `class` | `u8` | little | spec | +2 class +3 payload_len:u8 +4 header_token (W bytes) |
| 3 | 1 | `payload_len` | `u8` | little | spec | +3 payload_len:u8 +4 header_token (W bytes) payload @ +4+W |

## `allocation_journal_preface_frame`

Spec §6 · layout: byte offsets · size: 11 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/wire/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `lead` | `bytes[3]` | little | spec | \| `+0` \| `u8[3]` \| journal lead `a8 06 7a` \| · value `[168, 6, 122]` |
| 3 | 4 | `preface_word` | `u32` | little | spec | \| `+3` \| `u32le` \| retained preface word \| |
| 7 | 4 | `journal_length` | `u32` | little | spec | \| `+7` \| `u32le` \| journal length in bytes \| |

## `a8_object_stream_frame`

Spec §6.6 · layout: byte offsets · size: 11 B

`frame_flag` is `03`, `13`, `83`, or `93`. References inside the payload are compact tokens selecting an id width (`18` selects u16, `38` selects u24).

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `family` | `u8` | little | spec | Frame: `a8 <frame_flag> <cls> |
| 1 | 1 | `frame_flag` | `u8` | little | spec | where `frame_flag` is `03`, `13`, or `83` |
| 2 | 1 | `class` | `u8` | little | spec | `a8 <frame_flag> <cls> <payload_len:u32le @+3> |
| 3 | 4 | `payload_len` | `u32` | little | spec | <payload_len:u32le @+3> <object_id:u32le @+7> |
| 7 | 4 | `object_id` | `u32` | little | spec | <object_id:u32le @+7> <payload @+11> |

## `surface_of_revolution_b2_03_2d`

Spec §5.15 · layout: byte offsets · size: 179 B

Three normalized relations hold to f64 bit-equality: `angular_lo/scale==0.5`, `(angular_hi−angular_lo)/scale==2π`, and `mean/scale==π+0.5`.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 5 | 1 | `reference_token` | `u8` | little | spec | `+5` reference lead (`08` or `0a`) |
| 6 | 2 | `profile_reference` | `u16` | little | spec | `+6` nonzero profile reference (u16le) |
| 8 | 96 | `frame` | `f64[12]` | little | spec | `+8` 12×f64le (axis origin XYZ + three basis vectors) |
| 104 | 32 | `bounds` | `f64[4]` | little | spec | `+104` 4×f64le angular/profile bounds |
| 136 | 2 | `controls` | `u8[2]` | little | spec | `+136` controls `05 05` |
| 138 | 8 | `angular_scale` | `f64` | little | spec | `+138` positive angular scale (f64le) |
| 146 | 16 | `unit_scalars` | `f64[2]` | little | spec | `+146` fixed unit scalars `1,1` (2×f64le) |
| 162 | 8 | `zero` | `f64` | little | spec | `+162` fixed zero (f64le) |
| 170 | 1 | `terminal` | `u8` | little | spec | `+170` terminal `01` |
| 171 | 8 | `mean` | `f64` | little | spec | `+171` mean angular parameter (f64le) |

Unstated regions:

- `0..5` (5 B): Four-byte B-family prefix and one-byte header token; offsets are stated from the record start.

## `a9_03_frame`

Spec §8 · layout: byte offsets · size: 4 B

Header only; the payload of `YY + 8` bytes follows at +4, so the record length is `YY + 12`. Records reference each other by one-based global record ordinal into the `a9 03` stream.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/zero_entity/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `family` | `bytes[2]` | little | spec | Record framing `a9 03 XX YY <payload[YY+8]>` |
| 2 | 1 | `tag_hi` | `u8` | little | spec | `a9 03 XX YY <payload[YY+8]>` |
| 3 | 1 | `tag_lo_length_driver` | `u8` | little | spec | `record_length = YY + 12` |

## `zero_entity_edge_stride_5e1a`

Spec §8 · layout: byte offsets · size: 38 B

Each tagged allocation value is one tag byte plus a little-endian u32, so the five values run at stride 5.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 7 | 5 | `tagged_one_prefix` | `bytes[5]` | little | spec | the fixed tagged-one prefix `10 01 00 00 00` at `+7` |
| 12 | 25 | `allocations` | `bytes[25]` | little | spec | five nonzero tagged `u32le` allocation values `[T,X,Y,T−1,T−2]` at `+12,+17,+22,+27,+32` |
| 37 | 1 | `terminal` | `u8` | little | spec | terminal byte `21` at `+37` |

Unstated regions:

- `0..7` (7 B): `a9 03 5e 1a` framing bytes and the region before the tagged-one prefix; the spec states no field here.

## `zero_entity_vertex_owner_5d06`

Spec §8 · layout: byte offsets · size: 18 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 7 | 5 | `tagged_one_a` | `bytes[5]` | little | spec | containing tagged-one values at `+7` and `+12` |
| 12 | 5 | `tagged_one_b` | `bytes[5]` | little | spec | tagged-one values at `+7` and `+12` and terminal byte zero at `+17` |
| 17 | 1 | `terminal` | `u8` | little | spec | terminal byte zero at `+17` |

Unstated regions:

- `0..7` (7 B): `a9 03 5d 06` framing bytes and the region before the first tagged-one value.

## `zero_entity_pcurve_2171`

Spec §8 · layout: byte offsets · size: 125 B

One row of the §8 inline support-pcurve family table. Distinct f64 knots are followed by equally many tagged u32 multiplicities; `degree = first_multiplicity - 1` and `control_count = sum(multiplicities) - degree - 1`. The 125-byte total is the parser's required end for this tag; §8 states logical lengths only for `2145`, `2172`, and `219f`.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 67 | 16 | `knots` | `f64[2]` | little | spec | \| `2171` \| `+67,+75` \| `+83,+88` \| `+93` \| 1 / 2 \| none \| |
| 83 | 10 | `multiplicities` | `bytes[10]` | little | spec | \| `2171` \| `+67,+75` \| `+83,+88` \| `+93` \| 1 / 2 \| none \| |
| 93 | 32 | `poles` | `f64[4]` | little | spec | The same four f64 slots the family table lists as the pole start at +93; §8 names them `(u0,v0,u1,v1)` and states each of the four offsets. |

Unstated regions:

- `0..67` (67 B): `a9 03 21 71` framing and the record head. The spec's family table starts at the first distinct knot at +67 and states nothing before it.

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/zero_entity/records.rs` — The parser's family table carries the same knot, multiplicity, and pole offsets for this tag.

## `zero_entity_34c8_pole_grid`

Spec §8 · layout: byte offsets · size: 1176 B

This sub-layout starts at the carrier-relative pole-grid offset +167. The variable knot and dimension lanes before it are bounded by this fixed continuation boundary.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1176 | `poles` | `f64[147]` | little | derived | 49 poles × 3 coordinates, with a 24-byte f64le XYZ stride; offset 0 here is carrier-relative +167. |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/zero_entity/records.rs` — The parser selects the fixed carrier-relative grid offset and 7×7 control-point shape.

## `zero_entity_345e_pole_grid`

Spec §8 · layout: byte offsets · size: 840 B

This sub-layout starts at the carrier-relative pole-grid offset +141. The variable knot and dimension lanes before it are bounded by this fixed continuation boundary.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 840 | `poles` | `f64[105]` | little | derived | 35 poles × 3 coordinates, with a 24-byte f64le XYZ stride; offset 0 here is carrier-relative +141. |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/zero_entity/records.rs` — The parser selects the fixed carrier-relative grid offset and 5×7 control-point shape.

## `e5_record_frame`

Spec §9 · layout: byte offsets · size: 13 B

The 13-byte header precedes the counted payload; an initial payload reference-count byte is separate from the header.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `marker` | `bytes[3]` | little | spec | Framing `E5 0D 03 <cls> <sub> · value `[229, 13, 3]` |
| 3 | 1 | `class` | `u8` | little | spec | `E5 0D 03 <cls> <sub> <payload_size_u16le> |
| 4 | 1 | `sub` | `u8` | little | spec | <cls> <sub> <payload_size_u16le> 00 00 |
| 5 | 2 | `payload_size` | `u16` | little | spec | <payload_size_u16le> 00 00 <record_id_u32le> |
| 7 | 2 | `zero_run` | `bytes[2]` | little | spec | <payload_size_u16le> 00 00 <record_id_u32le> <payload> |
| 9 | 4 | `record_id` | `u32` | little | spec | <record_id_u32le> <payload>`, stride `payload_size + 13` |

## `early_geometry_header`

Spec §9.1 · layout: byte offsets · size: 9 B

`order` gives the byte order of the stream: `01` is little-endian and `00` is big-endian. The header text follows.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/early_form.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `order` | `u8` | unstated | spec | `order:u8 length:u32 text_length:u32 text:bytes[text_length]` |
| 1 | 4 | `byte_length` | `u32` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |
| 5 | 4 | `text_length` | `u32` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |

## `early_geometry_record`

Spec §9.1 · layout: byte offsets · size: 21 B

Frame of a wide record. Its integers have the byte order of the stream header. The counted payload follows.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/early_form.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `identity` | `u32` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |
| 4 | 2 | `class` | `u16` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |
| 6 | 2 | `mark` | `u16` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |
| 8 | 4 | `zero` | `u32` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |
| 12 | 4 | `payload_size` | `u32` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |
| 16 | 4 | `second_zero` | `u32` | unstated | spec | The specification omits a fixed endianness; `order` of the stream selects it. |
| 20 | 1 | `kind` | `u8` | unstated | spec | The wide kinds `00`, `80`, and `81` are the kinds `03`, `13`, and `53` |

## `e5_c8_plane_masked_prefix`

Spec §9 · layout: byte offsets · size: 26 B

Payload-relative prefix of a masked class-`0xc8` plane. The variable axis lane and the final 48-byte marker/bound tail follow this prefix.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `prefix` | `u8` | little | spec | prefix `0x80` at payload `+0` · value `128` |
| 1 | 24 | `origin` | `f64[3]` | little | spec | its origin at record `+14` (payload `+1`) |
| 25 | 1 | `zero_mask` | `u8` | little | spec | a zero-mask at payload `+25` |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/e5/records.rs` — The plane payload opens with the zero-reference prefix.
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs` — The zero-mask is the byte after the origin.

## `e5_c8_plane_axis_tail`

Spec §9 · layout: byte offsets · size: 48 B

Terminal lane of a masked class-`0xc8` payload. Offset 0 is the first marker, 48 bytes before the payload end.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `markers` | `f64[2]` | little | spec | followed by markers `(1.0, 1.0)` |
| 16 | 32 | `bounds` | `f64[4]` | little | spec | and four natural UV bounds |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/e5/records.rs` — The marker pair starts 48 bytes before the payload end.

## `e5_c8_plane_unmasked_payload`

Spec §9 · layout: byte offsets · size: 121 B

Complete unmasked class-`0xc8` payload. There is no zero-mask byte; the six axis components begin at the masked form's mask offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `prefix` | `u8` | little | spec | prefix `0x80` at payload `+0` · value `128` |
| 1 | 24 | `origin` | `f64[3]` | little | spec | its origin at record `+14` (payload `+1`) |
| 25 | 48 | `axes` | `f64[6]` | little | spec | six axis components, two markers, and four bounds |
| 73 | 16 | `markers` | `f64[2]` | little | spec | six axis components, two markers, and four bounds |
| 89 | 32 | `bounds` | `f64[4]` | little | spec | six axis components, two markers, and four bounds |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/families/e5/records.rs` — The unmasked plane payload is exactly 121 bytes.

## `numeric_pair_prefix`

Spec §7.3 · layout: byte offsets · size: 8 B

Each prefix atom is one byte. Slot zero follows at offset eight; nullable slots change subsequent offsets.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `prefix_atoms` | `bytes[2]` | little | spec | the two prefix atoms at offsets zero and one |
| 2 | 1 | `type_marker` | `u8` | little | spec | `E8` at two · value `232` |
| 3 | 2 | `type_atom` | `bytes[2]` | little | spec | `E4 07` at three |
| 5 | 1 | `separator` | `u8` | little | spec | `37` at five · value `55` |
| 6 | 1 | `layout_atom` | `u8` | little | spec | `83` at six · value `131` |
| 7 | 1 | `value_atom` | `u8` | little | spec | `81` at seven · value `129` |

## `numeric_pair_binary64`

Spec §7.3 · layout: byte offsets · size: 28 B

Both slots are binary64. Nullable slots use the variable-width production instead of this layout.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `prefix` | `bytes[8]` | little | spec | The prefix has eight bytes |
| 8 | 1 | `slot0_marker` | `u8` | little | spec | `E6` at eight and seventeen · value `230` |
| 9 | 8 | `slot0_bits` | `u64` | little | spec | the two `u64le` bit fields at nine and eighteen |
| 17 | 1 | `slot1_marker` | `u8` | little | spec | `E6` at eight and seventeen · value `230` |
| 18 | 8 | `slot1_bits` | `u64` | little | spec | the two `u64le` bit fields at nine and eighteen |
| 26 | 2 | `terminators` | `bytes[2]` | little | spec | `FE FE` at twenty-six |

## `sketch_placement_controls`

Spec §7.3 · layout: byte offsets · size: 18 B

Token-selected program. E7 denotes one and E8 denotes zero. Components encode horizontal axis, vertical axis, and origin; origin is in millimetres.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `prefix` | `bytes[8]` | little | spec | Its complete token production is `82 86 E8 E0 07 37 8A 81 |
| 8 | 3 | `horizontal` | `bytes[3]` | little | spec | The nine components start at program offset eight |
| 11 | 3 | `vertical` | `bytes[3]` | little | spec | They encode the horizontal axis, vertical axis, and origin, in that order. |
| 14 | 3 | `origin` | `bytes[3]` | little | spec | They encode the horizontal axis, vertical axis, and origin, in that order. |
| 17 | 1 | `terminator` | `u8` | little | spec | the terminator is at offset seventeen. · value `254` |

## `value_block_7c0b`

Spec §7.4 · layout: byte offsets · size: 6 B

Header only. `declared_len` measures from the `7C0B` marker through the byte before the terminator, so the complete block occupies `declared_len + 1` bytes: payload of `declared_len - 6` bytes at +6, the `FE` terminator at `+declared_len`, then the associated `7C02` catalog.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `marker` | `bytes[2]` | little | spec | value_block := 7C 0B <declared_len:u32le> |
| 2 | 4 | `declared_len` | `u32` | little | spec | 7C 0B <declared_len:u32le> <payload[declared_len-6]> FE 7C 02 |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/value_block.rs` — The parser checks the `FE` terminator at `pos + declared_len` and requires `7C 02` immediately after it.

## `outer_alias_row`

Spec §7.5 · layout: byte offsets · size: 24 B

Offsets are row-relative; the `01 00 04 00` marker sits at row offset 4. The lead is a u32 whose low byte is `0x01`, exact `0x8e`, or exact `0x8f`. The low 24 bits of `tag` are the persistent roster tag and the high byte remains part of the stored word.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead` | `u32` | little | spec | surface_alias_lead := <u32le whose low byte is 01> \| 8e 00 00 00 \| 8f 00 00 00 |
| 4 | 4 | `marker` | `bytes[4]` | little | spec | alias_row := surface_alias_lead 01 00 04 00 <tag:u32le> |
| 8 | 4 | `tag` | `u32` | little | spec | 01 00 04 00 <tag:u32le> <flag:u8> |
| 12 | 1 | `flag` | `u8` | little | spec | <tag:u32le> <flag:u8> <f1:3B> |
| 13 | 3 | `f1` | `bytes[3]` | little | spec | <flag:u8> <f1:3B> <f2:u32le> <f3:u32le> |
| 16 | 4 | `f2` | `u32` | little | spec | <f1:3B> <f2:u32le> <f3:u32le> |
| 20 | 4 | `f3` | `u32` | little | spec | <f2:u32le> <f3:u32le> |

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/object_graph.rs` — The parser masks the stored tag word to its low 24 bits, matching the stated persistent-roster-tag rule.

## `fbb_face_row`

Spec §7.4 · layout: byte offsets · size: 8 B

The leading byte of a colour-bearing FBB marker can set bit 7 without changing its face-row role. §5.2 gives the row's marker form as `(30|b0) 04 04 ff` at stride 8.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/standard/fbb.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `bytes[4]` | little | spec | stores that face's effective color as `marker[4] A B G R` |
| 4 | 1 | `alpha` | `u8` | little | spec | `marker[4] A B G R` |
| 5 | 1 | `blue` | `u8` | little | spec | `marker[4] A B G R` |
| 6 | 1 | `green` | `u8` | little | spec | `marker[4] A B G R` |
| 7 | 1 | `red` | `u8` | little | spec | `marker[4] A B G R` |

## `standard_edge_table_delimiter`

Spec §5.2 · layout: byte offsets · size: 8 B

The high digit F of the second byte is the delimiter family: 2 in a standard spine. The three color bytes select nothing.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/standard/fbb.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `opcode` | `u8` | little | spec | delimiter := 10 <F4> 04 ff ff <B> <G> <R> |
| 1 | 1 | `family` | `u8` | little | spec | delimiter := 10 <F4> 04 ff ff <B> <G> <R> |
| 2 | 2 | `suffix` | `bytes[2]` | little | spec | delimiter := 10 <F4> 04 ff ff <B> <G> <R> |
| 4 | 1 | `alpha` | `u8` | little | spec | delimiter := 10 <F4> 04 ff ff <B> <G> <R> |
| 5 | 1 | `blue` | `u8` | little | spec | delimiter := 10 <F4> 04 ff ff <B> <G> <R> |
| 6 | 1 | `green` | `u8` | little | spec | delimiter := 10 <F4> 04 ff ff <B> <G> <R> |
| 7 | 1 | `red` | `u8` | little | spec | delimiter := 10 <F4> 04 ff ff <B> <G> <R> |

## `storage_member_core`

Spec §7.6 · layout: byte offsets · size: 20 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `bytes[4]` | little | spec | The marker is at core offset zero |
| 4 | 4 | `tag` | `u32` | little | spec | the stored tag at offset four |
| 8 | 1 | `flag` | `u8` | little | spec | flag at offset eight |
| 9 | 2 | `prefix` | `bytes[2]` | little | spec | retained prefix at offset nine |
| 11 | 4 | `slot` | `u32` | little | spec | slot at offset eleven |
| 15 | 5 | `tail` | `bytes[5]` | little | spec | retained tail at offset fifteen |

## `storage_member_direct_prefix`

Spec §7.6 · layout: byte offsets · size: 4 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `lead` | `u32` | little | spec | A direct numbered member has prefix `01 00 00 00` |

## `storage_member_nullable_prefix`

Spec §7.6 · layout: byte offsets · size: 8 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `state` | `u32` | little | spec | with state at prefix offset zero |
| 4 | 4 | `discriminator` | `u32` | little | spec | discriminator at offset four |

## `storage_member_number_prefix`

Spec §7.6 · layout: byte offsets · size: 6 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `inclusive_length` | `u16` | little | spec | the inclusive `u16le` length is at offset zero |
| 2 | 4 | `digit_count` | `u32` | little | spec | the `u32le` digit count is at offset two |

## `inline_schema_words`

Spec §7.3 · layout: byte offsets · size: 12 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `open_count` | `u8` | little | spec | opening count at offset zero |
| 1 | 1 | `outer_marker` | `u8` | little | spec | outer selector marker `32` at offset one |
| 2 | 4 | `outer_selector` | `u32` | little | spec | outer selector `u32le` at offset two |
| 6 | 1 | `field_marker` | `u8` | little | spec | field selector marker `32` at offset six |
| 7 | 4 | `field_selector` | `u32` | little | spec | field selector `u32le` at offset seven |
| 11 | 1 | `close_count` | `u8` | little | spec | closing count at offset eleven |

## `e5_bound_parameter`

Spec §9 · layout: byte offsets · size: 12 B

Each tuple belongs to the representation at the same position in the counted reference lane. Repeated identities remain separate entries.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `local_parameter` | `f64` | little | spec | the local parameter occupies bytes `0..8` |
| 8 | 4 | `arc_number_bits` | `u32` | little | spec | the arc-number bits occupy bytes `8..12` |

## `e5_nurbs_pcurve_limits`

Spec §9 · layout: byte offsets · size: 37 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/limit_program.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `lower_arc` | `u16` | little | spec | \| `+0` \| `u16le` \| lower arc number \| |
| 2 | 2 | `upper_arc` | `u16` | little | spec | \| `+2` \| `u16le` \| upper arc number \| |
| 4 | 8 | `lower_local` | `f64` | little | spec | \| `+4` \| `f64le` \| lower arc-local parameter \| |
| 12 | 8 | `upper_local` | `f64` | little | spec | \| `+12` \| `f64le` \| upper arc-local parameter \| |
| 20 | 8 | `coefficient` | `f64` | little | spec | \| `+20` \| `f64le` \| original-to-active coefficient \| |
| 28 | 8 | `shift` | `f64` | little | spec | \| `+28` \| `f64le` \| original-to-active shift \| |
| 36 | 1 | `extrapolation` | `u8` | little | spec | \| `+36` \| `u8` \| extrapolation control \| |

## `e5_nurbs_surface_limits`

Spec §9 · layout: byte offsets · size: 148 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/limit_program.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `lower_u_patch` | `u16` | little | spec | \| `+0` \| `u16le` \| lower U patch number \| |
| 2 | 2 | `upper_u_patch` | `u16` | little | spec | \| `+2` \| `u16le` \| upper U patch number \| |
| 4 | 2 | `lower_v_patch` | `u16` | little | spec | \| `+4` \| `u16le` \| lower V patch number \| |
| 6 | 2 | `upper_v_patch` | `u16` | little | spec | \| `+6` \| `u16le` \| upper V patch number \| |
| 8 | 8 | `lower_u_local` | `f64` | little | spec | \| `+8` \| `f64le` \| lower U patch-local parameter \| |
| 16 | 8 | `upper_u_local` | `f64` | little | spec | \| `+16` \| `f64le` \| upper U patch-local parameter \| |
| 24 | 8 | `lower_v_local` | `f64` | little | spec | \| `+24` \| `f64le` \| lower V patch-local parameter \| |
| 32 | 8 | `upper_v_local` | `f64` | little | spec | \| `+32` \| `f64le` \| upper V patch-local parameter \| |
| 40 | 8 | `u_coefficient` | `f64` | little | spec | \| `+40` \| `f64le` \| U original-to-active coefficient \| |
| 48 | 8 | `u_shift` | `f64` | little | spec | \| `+48` \| `f64le` \| U original-to-active shift \| |
| 56 | 8 | `v_coefficient` | `f64` | little | spec | \| `+56` \| `f64le` \| V original-to-active coefficient \| |
| 64 | 8 | `v_shift` | `f64` | little | spec | \| `+64` \| `f64le` \| V original-to-active shift \| |
| 72 | 6 | `extrapolation_flags` | `u16[3]` | little | spec | \| `+72` \| `3×u16le` \| extrapolation flags \| |
| 78 | 64 | `extrapolation_continuation` | `f64[8]` | little | spec | \| `+78` \| `8×f64le` \| extrapolation continuation scalars \| |
| 142 | 6 | `extrapolation_suffix` | `u8[6]` | little | spec | \| `+142` \| `6×u8` \| extrapolation suffix controls, when neither descriptor has a second count \| |

## `e5_affine_support_tail`

Spec §9 · layout: byte offsets · size: 68 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/support.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `map_accuracy` | `f64` | little | spec | \| `+0` \| `f64le` \| map accuracy in millimetres \| |
| 8 | 16 | `co_limits` | `f64[2]` | little | spec | \| `+8` \| `2×f64le` \| useful co-facet limits \| |
| 24 | 8 | `scale` | `f64` | little | spec | \| `+24` \| `f64le` \| co-to-reference scale \| |
| 32 | 8 | `offset` | `f64` | little | spec | \| `+32` \| `f64le` \| co-to-reference offset \| |
| 40 | 16 | `active_reference_limits` | `f64[2]` | little | spec | \| `+40` \| `2×f64le` \| active reference limits \| |
| 56 | 8 | `fit_tolerance` | `f64` | little | spec | \| `+56` \| `f64le` \| fit tolerance in millimetres \| |
| 64 | 4 | `terminal` | `u32` | little | spec | \| `+64` \| `u32le` \| zero terminal \| |

## `e5_boundary_support_tail`

Spec §9 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/support.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `zero_tolerance` | `f64` | little | spec | \| `+0` \| `f64le` \| zero boundary tolerance \| |
| 8 | 4 | `terminal` | `u32` | little | spec | \| `+8` \| `u32le` \| zero boundary terminal \| |

## `e5_sampled_support_prefix`

Spec §9 · layout: byte offsets · size: 25 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/support.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `map_accuracy` | `f64` | little | spec | \| `+0` \| `f64le` \| sampled map accuracy \| |
| 8 | 16 | `co_limits` | `f64[2]` | little | spec | \| `+8` \| `2×f64le` \| sampled co-facet limits \| |
| 24 | 1 | `count` | `u8` | little | spec | \| `+24` \| `u8` \| sample count encoded as `80+n` \| |

## `e5_sampled_support_suffix`

Spec §9 · layout: byte offsets · size: 28 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/support.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `active_reference_limits` | `f64[2]` | little | spec | \| `+0` \| `2×f64le` \| sampled active reference limits \| |
| 16 | 8 | `fit_tolerance` | `f64` | little | spec | \| `+16` \| `f64le` \| sampled fit tolerance \| |
| 24 | 4 | `terminal` | `u32` | little | spec | \| `+24` \| `u32le` \| zero sampled terminal \| |

## `b5_loop_numeric_terminal`

Spec §6.7 · layout: byte offsets · size: 62 B

Terminal-relative offsets; all six compact controls use the canonical one-byte form.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | \| `+0` \| `u8` \| compact lead control \| |
| 1 | 32 | `scalars` | `f64[4]` | little | spec | \| `+1` \| `4×f64le` \| local coordinates U0, V0, U1, V1 \| |
| 33 | 5 | `trailing_controls` | `u8[5]` | little | spec | \| `+33` \| `5×u8` \| patch IDs U0, V0, U1, V1, then compact zero \| |
| 38 | 24 | `bounds` | `f32[6]` | little | spec | \| `+38` \| `6×f32le` \| Cartesian X low/high, Y low/high, Z low/high \| |

## `surface_terminal_span_tail`

Spec §6.6 · layout: byte offsets · size: 141 B

Fixed terminal-span production in section 6.6, with one-byte identifiers and a six-byte suffix. The surface_owned_tail slot layout in section 6.1 describes sheet-owned tails: compact identifier widths shift the following fields, and descriptor widths determine the suffix length.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `controls` | `bytes[4]` | little | spec | 4*(K_U-1)+1 |
| 4 | 64 | `parameters` | `bytes[64]` | little | spec | U[-1]-U[-2] |
| 68 | 3 | `flags` | `bytes[3]` | little | spec | Preserve the fixed flag, continuation and suffix bytes. |
| 71 | 64 | `continuation` | `bytes[64]` | little | spec | eight zero `f64le` values |
| 135 | 6 | `suffix` | `bytes[6]` | little | spec | 01 00 01 00 07 07 |

## `surface_owned_tail`

Spec §6.1 · layout: ordered slots (no stated byte offsets) · size: not stated

Variable total length. The fixed surface_terminal_span_tail record is the terminal-span production in section 6.6.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `patch_identifiers` | `token_stream` | little | spec | The four terminal patch identifiers also use compact unsigned integers. |
| 1 | `parameters` | `f64[8]` | little | spec | The eight parameter values follow the fourth identifier. |
| 2 | `flags` | `bytes[3]` | little | spec | then three flags |
| 3 | `continuation` | `array` | little | spec | The continuation has seven zero f64 values in the 133-byte form and eight finite f64 values in the other forms. |
| 4 | `axis_descriptors_and_terminal` | `token_stream` | little | spec | The sheet-owned tail suffix stores one extrapolation descriptor per axis in U, V order, followed by `07 07`. |

## `b5_cone_payload`

Spec §6.7 · layout: byte offsets · size: 185 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | \| `+0` \| `u8` \| lead `80` \| |
| 1 | 24 | `origin` | `f64[3]` | little | spec | \| `+1` \| `3f64le` \| reference cross-section origin \| |
| 25 | 24 | `direction_x` | `f64[3]` | little | spec | \| `+25` \| `3f64le` \| first radial direction \| |
| 49 | 24 | `direction_y` | `f64[3]` | little | spec | \| `+49` \| `3f64le` \| second radial direction \| |
| 73 | 24 | `axis` | `f64[3]` | little | spec | \| `+73` \| `3f64le` \| axis direction \| |
| 97 | 8 | `radial_angle` | `f64` | little | spec | \| `+97` \| `f64le` \| radial-plane generator angle \| |
| 105 | 8 | `reference_radius` | `f64` | little | spec | \| `+105` \| `f64le` \| reference radius \| |
| 113 | 16 | `angular_range` | `f64[2]` | little | spec | \| `+113` \| `2f64le` \| active angular interval \| |
| 129 | 16 | `slant_range` | `f64[2]` | little | spec | \| `+129` \| `2f64le` \| active slant interval \| |
| 145 | 8 | `angular_scale` | `f64` | little | spec | \| `+145` \| `f64le` \| angular divisor \| |
| 153 | 8 | `parameter_scale` | `f64` | little | spec | \| `+153` \| `f64le` \| parameter-map coefficient \| |
| 161 | 8 | `parameter_shift` | `f64` | little | spec | \| `+161` \| `f64le` \| parameter-map shift \| |
| 169 | 16 | `angular_domain` | `f64[2]` | little | spec | \| `+169` \| `2f64le` \| full-turn angular domain \| |

## `rolling_ball_tail_prefix`

Spec §6.2 · layout: byte offsets · size: 57 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 40 | `parameters` | `f64[5]` | little | spec | \| `+0` \| `f64le[5]` \| current U limits, current V limits, reference scalar \| |
| 40 | 1 | `control` | `u8` | little | spec | \| `+40` \| `u8` \| retained control `03` or `05` \| |
| 41 | 16 | `maximal_v` | `f64[2]` | little | spec | \| `+41` \| `f64le[2]` \| maximal V limits \| |

## `rolling_ball_tail_unmapped_suffix`

Spec §6.2 · layout: byte offsets · size: 22 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 6 | `branch` | `bytes[6]` | little | spec | \| `+0` \| `bytes[6]` \| absent scalar jet: `05 00 a b 00 00` \| |
| 6 | 16 | `maximal_u` | `f64[2]` | little | spec | \| `+6` \| `f64le[2]` \| maximal U limits \| |

## `consolidated_parameter_point_inline_prefix`

Spec §6.4 · layout: byte offsets · size: 10 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b2/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `inline_operand` | `u8` | little | spec | \| `+0` \| `u8` \| inline compact representation operand \| |
| 1 | 1 | `control` | `u8` | little | spec | \| `+1` \| `u8` \| scalar control \| |
| 2 | 8 | `first_scalar` | `f64` | little | spec | \| `+2` \| `f64le` \| first stored scalar \| |

## `class23_affine_map`

Spec §6.3 · layout: byte offsets · size: 70 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | \| `+0` \| `u8` \| map marker `82` \| · value `130` |
| 1 | 2 | `local_slots` | `u8[2]` | little | spec | \| `+1` \| `u8[2]` \| ordered local slots `05 09` or `09 05` \| |
| 3 | 3 | `fixed_operand` | `bytes[3]` | little | spec | \| `+3` \| `bytes[3]` \| fixed operand `0a 87 0d`, value 3463 \| · value `[10, 135, 13]` |
| 6 | 16 | `target_range` | `f64[2]` | little | spec | \| `+6` \| `f64le[2]` \| target parameter interval \| |
| 22 | 8 | `tolerance` | `f64` | little | spec | \| `+22` \| `f64le` \| positive endpoint tolerance \| |
| 30 | 16 | `source_range` | `f64[2]` | little | spec | \| `+30` \| `f64le[2]` \| source parameter interval \| |
| 46 | 8 | `scale` | `f64` | little | spec | \| `+46` \| `f64le` \| positive parameter scale \| |
| 54 | 8 | `offset` | `f64` | little | spec | \| `+54` \| `f64le` \| parameter offset \| |
| 62 | 8 | `repeated_tolerance` | `f64` | little | spec | \| `+62` \| `f64le` \| repeated endpoint tolerance \| |

## `class24_scalar_prefix`

Spec §6.3 · layout: byte offsets · size: 1 B

Two variable-width compact operands and a three-byte selector follow this marker.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/records/class24.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | \| `+0` \| `u8` \| domain-relation marker `82` \| · value `130` |

## `class24_target_domain`

Spec §6.3 · layout: byte offsets · size: 24 B

Offsets are relative to the first scalar after the selector; the selector determines the remaining scalar words.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/records/class24.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `lower` | `f64` | little | spec | \| `+0` \| `f64le` \| target lower parameter \| |
| 8 | 8 | `upper` | `f64` | little | spec | \| `+8` \| `f64le` \| target upper parameter \| |
| 16 | 8 | `signed_accuracy` | `f64` | little | spec | \| `+16` \| `f64le` \| signed accuracy \| |

## `class25_scalar_prefix`

Spec §6.3 · layout: byte offsets · size: 1 B

Two allocation operands and a three-byte selector follow the marker.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/records/class25.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | \| `+0` \| `u8` \| parameter-map marker `82` \| · value `130` |

## `class25_target_domain`

Spec §6.3 · layout: byte offsets · size: 24 B

Offsets are relative to the first scalar after the selector.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/records/class25.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `lower` | `f64` | little | spec | \| `+0` \| `f64le` \| target lower parameter \| |
| 8 | 8 | `upper` | `f64` | little | spec | \| `+8` \| `f64le` \| target upper parameter \| |
| 16 | 8 | `signed_accuracy` | `f64` | little | spec | \| `+16` \| `f64le` \| signed accuracy \| |

## `class25_affine_source`

Spec §6.3 · layout: byte offsets · size: 56 B

Offsets are relative to the first target scalar; the first 24 bytes contain the target interval and signed accuracy.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/records/class25.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 24 | 8 | `source_lower` | `f64` | little | spec | \| `+24` \| `f64le` \| source lower parameter \| |
| 32 | 8 | `source_upper` | `f64` | little | spec | \| `+32` \| `f64le` \| source upper parameter \| |
| 40 | 8 | `scale` | `f64` | little | spec | \| `+40` \| `f64le` \| source-to-target scale \| |
| 48 | 8 | `offset` | `f64` | little | spec | \| `+48` \| `f64le` \| source-to-target offset \| |

Unstated regions:

- `0..24` (24 B): The class25_target_domain table defines the target interval and signed accuracy at these offsets.

## `class25_sampled_source`

Spec §6.3 · layout: byte offsets · size: 41 B

Offsets are relative to the first target scalar. The count selects both subsequent sample arrays.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/records/class25.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 24 | 8 | `source_lower` | `f64` | little | spec | \| `+24` \| `f64le` \| sampled source lower parameter \| |
| 32 | 8 | `source_upper` | `f64` | little | spec | \| `+32` \| `f64le` \| sampled source upper parameter \| |
| 40 | 1 | `sample_count` | `u8` | little | spec | \| `+40` \| `u8` \| paired-sample count `80+n` \| |

Unstated regions:

- `0..24` (24 B): The class25_target_domain table defines the target interval and signed accuracy at these offsets.

## `a8_sampled_map_domains`

Spec §6.7 · layout: byte offsets · size: 40 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/parameter_map.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `reference_lower` | `f64` | little | spec | \| `+0` \| `f64le` \| sampled reference lower parameter \| |
| 8 | 8 | `reference_upper` | `f64` | little | spec | \| `+8` \| `f64le` \| sampled reference upper parameter \| |
| 16 | 8 | `fit_tolerance` | `f64` | little | spec | \| `+16` \| `f64le` \| sampled map fit tolerance \| |
| 24 | 8 | `co_lower` | `f64` | little | spec | \| `+24` \| `f64le` \| sampled co-curve lower parameter \| |
| 32 | 8 | `co_upper` | `f64` | little | spec | \| `+32` \| `f64le` \| sampled co-curve upper parameter \| |

## `a8_sampled_map_tail`

Spec §6.7 · layout: byte offsets · size: 25 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/parameter_map.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `active_reference_lower` | `f64` | little | spec | \| `+0` \| `f64le` \| sampled map active reference lower \| |
| 8 | 8 | `active_reference_upper` | `f64` | little | spec | \| `+8` \| `f64le` \| sampled map active reference upper \| |
| 16 | 8 | `repeated_fit` | `f64` | little | spec | \| `+16` \| `f64le` \| sampled map repeated fit tolerance \| |
| 24 | 1 | `terminal` | `u8` | little | spec | \| `+24` \| `u8` \| sampled map terminal `01` \| |

## `consolidated_cylinder_range_origin`

Spec §5.11 · layout: byte offsets · size: 98 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b2/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | \| `+0` \| `f64le[3]` \| cylinder origin \| |
| 24 | 1 | `frame_token` | `u8` | little | spec | \| `+24` \| `u8` \| cylinder frame token `0e` \| |
| 25 | 16 | `stored_vector` | `f64[2]` | little | spec | \| `+25` \| `f64le[2]` \| cylinder stored unit vector \| |
| 41 | 8 | `one` | `f64` | little | spec | \| `+41` \| `f64le` \| cylinder fixed unit scalar \| |
| 49 | 8 | `radius` | `f64` | little | spec | \| `+49` \| `f64le` \| cylinder radius \| |
| 57 | 16 | `u_range` | `f64[2]` | little | spec | \| `+57` \| `f64le[2]` \| cylinder U limits \| |
| 73 | 16 | `v_range` | `f64[2]` | little | spec | \| `+73` \| `f64le[2]` \| cylinder V limits \| |
| 89 | 1 | `terminal` | `u8` | little | spec | \| `+89` \| `u8` \| cylinder terminal `03` \| |
| 90 | 8 | `range_origin` | `f64` | little | spec | \| `+90` \| `f64le` \| cylinder redundant range origin \| |

## `standard_curve_support_header`

Spec §5.5 · layout: byte offsets · size: 6 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | edge_support_row := 60 <tag:u32le> <curve_body> <face_ref> <face_ref> |
| 1 | 4 | `allocation_tag` | `u32` | little | spec | edge_support_row := 60 <tag:u32le> <curve_body> <face_ref> <face_ref> |
| 5 | 1 | `parameter_length` | `u8` | little | spec | At row-relative `+5`, a `u8` parameter-length byte |

## `fixed_nine_owner_numeric_tail`

Spec §6.4 · layout: byte offsets · size: 62 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b2/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `header` | `bytes[5]` | little | spec | \| `+0` \| `bytes[5]` \| owner numeric header \| |
| 5 | 16 | `lower` | `f64[2]` | little | spec | \| `+5` \| `f64le[2]` \| owner lower U/V corner \| |
| 21 | 16 | `upper` | `f64[2]` | little | spec | \| `+21` \| `f64le[2]` \| owner upper U/V corner \| |
| 37 | 1 | `marker` | `u8` | little | spec | \| `+37` \| `u8` \| owner numeric marker `01` \| |
| 38 | 8 | `x_bounds` | `f32[2]` | little | spec | \| `+38` \| `f32le[2]` \| owner Cartesian X bounds \| |
| 46 | 8 | `y_bounds` | `f32[2]` | little | spec | \| `+46` \| `f32le[2]` \| owner Cartesian Y bounds \| |
| 54 | 8 | `z_bounds` | `f32[2]` | little | spec | \| `+54` \| `f32le[2]` \| owner Cartesian Z bounds \| |

## `counted_owner_numeric_body`

Spec §6.4 · layout: byte offsets · size: 57 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b2/counted_owner_tail.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `lower` | `f64[2]` | little | spec | \| `+0` \| `f64le[2]` \| counted owner lower U/V corner \| |
| 16 | 16 | `upper` | `f64[2]` | little | spec | \| `+16` \| `f64le[2]` \| counted owner upper U/V corner \| |
| 32 | 1 | `marker` | `u8` | little | spec | \| `+32` \| `u8` \| counted owner numeric marker `01` \| |
| 33 | 8 | `x_bounds` | `f32[2]` | little | spec | \| `+33` \| `f32le[2]` \| counted owner Cartesian X bounds \| |
| 41 | 8 | `y_bounds` | `f32[2]` | little | spec | \| `+41` \| `f32le[2]` \| counted owner Cartesian Y bounds \| |
| 49 | 8 | `z_bounds` | `f32[2]` | little | spec | \| `+49` \| `f32le[2]` \| counted owner Cartesian Z bounds \| |

## `eight_reference_construction_tail`

Spec §6.4 · layout: byte offsets · size: 14 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `controls` | `bytes[4]` | little | spec | \| `+0` \| `bytes[4]` \| construction controls `11 09 03 03` or `11 09 05 05` \| |
| 4 | 8 | `zeros` | `bytes[8]` | little | spec | \| `+4` \| `bytes[8]` \| construction zero lane \| |
| 12 | 2 | `terminal` | `bytes[2]` | little | spec | \| `+12` \| `bytes[2]` \| construction terminal `01 05` \| |

## `chamfer_control_scalar_tail`

Spec §6.7 · layout: byte offsets · size: 22 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/chamfer.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `result_kind` | `u8` | little | spec | \| `+0` \| `u8` \| result kind: `01` ruled surface, `05` cone, `09` plane \| |
| 1 | 1 | `contact_order` | `u8` | little | spec | \| `+1` \| `u8` \| support contact order: `01` lower/upper, `05` upper/lower \| |
| 2 | 1 | `fixed_literal` | `u8` | little | spec | \| `+2` \| `u8` \| fixed literal `01` \| · value `1` |
| 3 | 1 | `support0_side` | `u8` | little | spec | \| `+3` \| `u8` \| support-0 inward halfspace: `03` negative, `05` positive \| |
| 4 | 1 | `support1_side` | `u8` | little | spec | \| `+4` \| `u8` \| support-1 inward halfspace: `03` negative, `05` positive \| |
| 5 | 1 | `definition_mode` | `u8` | little | spec | \| `+5` \| `u8` \| definition mode: `0d` two lengths, `11` length and angle \| |
| 6 | 8 | `length1` | `f64` | little | spec | \| `+6` \| `f64le` \| positive support-0 setback Length1 \| |
| 14 | 8 | `length2_or_angle` | `f64` | little | spec | \| `+14` \| `f64le` \| positive support-1 setback Length2 for `0d`, acute result/support-0 angle for `11` \| |

## `consolidated_class60_count_prefix`

Spec §6.5 · layout: byte offsets · size: 1 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/native/class60.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `reference_count_prefix` | `u8` | little | spec | \| `+0` \| `u8` \| reference count prefix `80+n` \| |

## `consolidated_class61_count_prefix`

Spec §6.4 · layout: byte offsets · size: 1 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/native/class61.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `reference_count_prefix` | `u8` | little | spec | \| `+0` \| `u8` \| nonzero reference count prefix `80+n` \| |

## `consolidated_wide_face_roster_prefix`

Spec §6.4 · layout: byte offsets · size: 3 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/owned_patch/roster.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | \| `+0` \| `u8` \| wide count marker `18` \| |
| 1 | 2 | `face_count` | `u16` | little | spec | \| `+1` \| `u16le` \| nonzero face count \| |

## `consolidated_plane_implicit_axis_payload`

Spec §6.3 · layout: byte offsets · size: 50 B

Offsets are relative to the payload after the 4+w-byte B-family frame header. Header width and flag do not change the layout.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | `+0` marker `b4` |
| 1 | 1 | `selector` | `u8` | little | spec | `+1` selector |
| 2 | 16 | `point_xy` | `f64[2]` | little | spec | `+2` point XY (`2×f64le`) |
| 18 | 32 | `bounds` | `f64[4]` | little | spec | The 50-byte implicit-axis payload has bounds at `+18` |

## `consolidated_plane_one_component_payload`

Spec §6.3 · layout: byte offsets · size: 58 B

Offsets are relative to the payload after the 4+w-byte B-family frame header. Header width and flag do not change the layout.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | `+0` marker `b4` |
| 1 | 1 | `selector` | `u8` | little | spec | `+1` selector |
| 2 | 16 | `point_xy` | `f64[2]` | little | spec | `+2` point XY (`2×f64le`) |
| 18 | 8 | `direction_component` | `f64` | little | spec | `+18` direction component (`f64le`) |
| 26 | 32 | `bounds` | `f64[4]` | little | spec | the 58-byte one-component direction payload has bounds at `+26` |

## `consolidated_plane_two_component_payload`

Spec §6.3 · layout: byte offsets · size: 66 B

Offsets are relative to the payload after the 4+w-byte B-family frame header. Header width and flag do not change the layout.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | `+0` marker `b4` |
| 1 | 1 | `selector` | `u8` | little | spec | `+1` selector |
| 2 | 16 | `point_xy` | `f64[2]` | little | spec | `+2` point XY (`2×f64le`) |
| 18 | 16 | `direction_xy` | `f64[2]` | little | spec | `+18` direction XY (`2×f64le`) |
| 34 | 32 | `bounds` | `f64[4]` | little | spec | the 66-byte two-component direction payload has bounds at `+34` |

## `consolidated_plane_spatial_signed_y_payload`

Spec §6.3 · layout: byte offsets · size: 66 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | `+0` marker `b4` |
| 1 | 1 | `selector` | `u8` | little | spec | `+1` selector |
| 2 | 24 | `origin` | `f64[3]` | little | spec | `+2` origin XYZ (`3×f64le`) |
| 26 | 8 | `direction_y` | `f64` | little | spec | `+26` signed Y component (`f64le`) |
| 34 | 32 | `bounds` | `f64[4]` | little | spec | \| `(0,direction_y,0)` \| `+34` \| 66 \| |

## `consolidated_packed_plane_implicit_u_payload`

Spec §6.3 · layout: byte offsets · size: 43 B

Offsets are relative to the B27 payload after its B-family frame header. Controls 0x1968 and 0x1c38 select the implicit positive unit U component.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | packed marker `08` · value `8` |
| 1 | 2 | `control` | `u16` | little | spec | a two-byte little-endian control word |
| 3 | 24 | `origin` | `f64[3]` | little | spec | origin `(x,y,z)` |
| 27 | 16 | `v_components` | `f64[2]` | little | spec | Its two V components follow the origin. |

## `consolidated_packed_plane_explicit_u_payload`

Spec §6.3 · layout: byte offsets · size: 51 B

Offsets are relative to the B27 payload after its B-family frame header. Controls 0x1960 and 0x1c30 select one stored U component.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | packed marker `08` · value `8` |
| 1 | 2 | `control` | `u16` | little | spec | a two-byte little-endian control word |
| 3 | 24 | `origin` | `f64[3]` | little | spec | origin `(x,y,z)` |
| 27 | 8 | `u_component` | `f64` | little | spec | Its U component follows the origin |
| 35 | 16 | `v_components` | `f64[2]` | little | spec | then its two V components exhaust the payload. |

## `consolidated_class5b_interval_prefix`

Spec §6.4 · layout: byte offsets · size: 28 B

Fixed payload prefix only; the complete B-family frame retains a separate suffix.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `controls` | `u8[4]` | little | spec | `81 03 05 01` at payload `+0` |
| 4 | 8 | `interval0` | `f32[2]` | little | spec | three finite closed binary32 intervals at `+4`, `+12`, and `+20` |
| 12 | 8 | `interval1` | `f32[2]` | little | spec | three finite closed binary32 intervals at `+4`, `+12`, and `+20` |
| 20 | 8 | `interval2` | `f32[2]` | little | spec | three finite closed binary32 intervals at `+4`, `+12`, and `+20` |

## `consolidated_nine_reference_short_tail`

Spec §6.4 · layout: byte offsets · size: 5 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `header` | `u8[4]` | little | spec | `<header:u8[4]> 01`, exactly five bytes |
| 4 | 1 | `length_control` | `u8` | little | spec | Tail byte `+4` selects these two lengths |

## `consolidated_nine_reference_six_byte_tail`

Spec §6.4 · layout: byte offsets · size: 6 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `header` | `u8[4]` | little | spec | `<header:u8[4]> 00 <residue:u8>` |
| 4 | 1 | `length_control` | `u8` | little | spec | Tail byte `+4` selects these two lengths |
| 5 | 1 | `residue` | `u8` | little | spec | `<header:u8[4]> 00 <residue:u8>` |

## `fillet_control_scalar_tail`

Spec §6.7 · layout: byte offsets · size: 22 B

Tail-relative offsets after five variable-width object references.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `result_selector` | `u8` | little | spec | \| `+0` \| `u8` \| result selector: |
| 1 | 1 | `sentinel` | `u8` | little | spec | \| `+1` \| `u8` \| fixed literal `05` \| |
| 2 | 8 | `radius` | `f64` | little | spec | \| `+2` \| `f64le` \| positive construction radius R \| |
| 10 | 1 | `support0_side` | `u8` | little | spec | \| `+10` \| `u8` \| support-0 normal side: |
| 11 | 1 | `support1_side` | `u8` | little | spec | \| `+11` \| `u8` \| support-1 normal side: |
| 12 | 8 | `zero` | `f64` | little | spec | \| `+12` \| `f64le` \| bit-exact positive zero \| |
| 20 | 1 | `contact_order` | `u8` | little | spec | \| `+20` \| `u8` \| support contact order: |
| 21 | 1 | `closure` | `u8` | little | spec | \| `+21` \| `u8` \| sphere pole closure, or `05` for a non-sphere result \| |

## `b5_plane_payload`

Spec §6.7 · layout: byte offsets · size: 121 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | For `b5 03 27`, the 121-byte payload |
| 1 | 24 | `origin` | `f64[3]` | little | spec | For `b5 03 27`, the 121-byte payload |
| 25 | 24 | `direction_u` | `f64[3]` | little | spec | For `b5 03 27`, the 121-byte payload |
| 49 | 24 | `direction_v` | `f64[3]` | little | spec | For `b5 03 27`, the 121-byte payload |
| 73 | 16 | `fixed_values` | `f64[2]` | little | spec | For `b5 03 27`, the 121-byte payload |
| 89 | 16 | `u_range` | `f64[2]` | little | spec | For `b5 03 27`, the 121-byte payload |
| 105 | 16 | `v_range` | `f64[2]` | little | spec | For `b5 03 27`, the 121-byte payload |

## `b5_cylinder_payload`

Spec §6.7 · layout: byte offsets · size: 137 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | For `b5 03 28`, the 137-byte payload |
| 1 | 24 | `origin` | `f64[3]` | little | spec | For `b5 03 28`, the 137-byte payload |
| 25 | 24 | `reference_x` | `f64[3]` | little | spec | For `b5 03 28`, the 137-byte payload |
| 49 | 24 | `stored_v` | `f64[3]` | little | spec | For `b5 03 28`, the 137-byte payload |
| 73 | 8 | `radius` | `f64` | little | spec | For `b5 03 28`, the 137-byte payload |
| 81 | 16 | `u_range` | `f64[2]` | little | spec | For `b5 03 28`, the 137-byte payload |
| 97 | 16 | `v_range` | `f64[2]` | little | spec | For `b5 03 28`, the 137-byte payload |
| 113 | 8 | `angular_factor` | `f64` | little | spec | For `b5 03 28`, the 137-byte payload |
| 121 | 8 | `one` | `f64` | little | spec | For `b5 03 28`, the 137-byte payload |
| 129 | 8 | `chart_origin` | `f64` | little | spec | For `b5 03 28`, the 137-byte payload |

## `b5_sphere_payload`

Spec §6.7 · layout: byte offsets · size: 153 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 1 | 24 | `center` | `f64[3]` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 25 | 24 | `scaled_x` | `f64[3]` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 49 | 24 | `scaled_y` | `f64[3]` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 73 | 24 | `scaled_axis` | `f64[3]` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 97 | 8 | `radius` | `f64` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 105 | 16 | `azimuth_range` | `f64[2]` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 121 | 16 | `latitude_range` | `f64[2]` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 137 | 8 | `construction_radius` | `f64` | little | spec | For `b5 03 2a`, the 153-byte payload |
| 145 | 8 | `chart_origin` | `f64` | little | spec | For `b5 03 2a`, the 153-byte payload |

## `b5_torus_payload`

Spec §6.7 · layout: byte offsets · size: 201 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 1 | 24 | `center` | `f64[3]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 25 | 24 | `direction_x` | `f64[3]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 49 | 24 | `direction_y` | `f64[3]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 73 | 24 | `axis` | `f64[3]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 97 | 8 | `major_radius` | `f64` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 105 | 8 | `minor_radius` | `f64` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 113 | 16 | `major_range` | `f64[2]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 129 | 16 | `major_domain` | `f64[2]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 145 | 16 | `minor_range` | `f64[2]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 161 | 16 | `minor_domain` | `f64[2]` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 177 | 8 | `major_scale` | `f64` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 185 | 8 | `minor_scale` | `f64` | little | spec | For `b5 03 2b`, the 201-byte payload |
| 193 | 8 | `major_shift` | `f64` | little | spec | For `b5 03 2b`, the 201-byte payload |

## `indexed_visualization_point_row`

Spec §5.4.2 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/visualization_table.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `x` | `f32` | little | spec | world-space XYZ coordinate of trim handle |
| 4 | 4 | `y` | `f32` | little | spec | world-space XYZ coordinate of trim handle |
| 8 | 4 | `z` | `f32` | little | spec | world-space XYZ coordinate of trim handle |

## `compact_face_count_first_header`

Spec §5.4.3 · layout: byte offsets · size: 8 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/compact_mesh.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `marker` | `bytes[4]` | little | spec | or `ff ff 00 ff` and `scalar_count:u32le` |
| 4 | 4 | `scalar_count` | `u32` | little | spec | scalar_count:u32le |

## `compact_face_count_u8_header`

Spec §5.4.3 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/compact_mesh.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `marker` | `bytes[3]` | little | spec | or `ff ff 00` and a one-byte `scalar_count` other than `ff` |
| 3 | 1 | `scalar_count` | `u8` | little | spec | one-byte `scalar_count` other than `ff` |

## `compact_face_mesh_prefix`

Spec §5.4.3 · layout: byte offsets · size: 13 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/compact_mesh.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `sag` | `f32` | little | spec | sag:f32le |
| 4 | 4 | `angle` | `f32` | little | spec | angle:f32le |
| 8 | 4 | `magic` | `bytes[4]` | little | spec | a5 d4 68 53 |
| 12 | 1 | `kind` | `u8` | little | spec | The byte after the header is the coordinate kind |

## `compact_face_record_header`

Spec §5.4.3 · layout: byte offsets · size: 9 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/compact_mesh.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `color` | `u8` | little | spec | color `20`, `30`, or `b0` |
| 1 | 3 | `mark` | `bytes[3]` | little | spec | The mark prefix is `04 04 ff` · value `[4, 4, 255]` |
| 8 | 1 | `flag` | `u8` | little | spec | The flag at `+8` is `50` or `51` |

Unstated regions:

- `4..8` (4 B): Color `20` or `30` stores `ff` then three header bytes. Color `b0` stores four header bytes.

## `surfacic_face_mesh_marker`

Spec §5.4.4 · layout: byte offsets · size: 4 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/visualization_table.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `zero` | `u8` | little | spec | marker `00 <form:u8> 02 0a` |
| 1 | 1 | `form` | `u8` | little | spec | `00 <form:u8> 02 0a` |
| 2 | 2 | `marker` | `bytes[2]` | little | spec | marker `00 <form:u8> 02 0a` |

## `b_four_reference_edge_payload`

Spec §6.3 · layout: byte offsets · size: 5 B

Payload only; the surrounding B-family frame carries the independent width, flag and header token.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `operands` | `u8[4]` | little | spec | one-byte allocation references followed by one terminal |
| 4 | 1 | `terminal` | `u8` | little | spec | one-byte allocation references followed by one terminal |

## `rolling_ball_tail_scalar_branch`

Spec §6.2 · layout: byte offsets · size: 2 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `branch` | `bytes[2]` | little | spec | `01 01`, then three finite `f64le[K]` lanes in value, first-derivative, and · value `[1, 1]` |

## `e5_rolling_ball_tail`

Spec §9 · layout: byte offsets · size: 63 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 40 | `parameters` | `f64[5]` | little | spec | parameter_min:f64le parameter_max:f64le section_min:f64le section_max:f64le radius:f64le |
| 40 | 4 | `sense` | `i32` | little | spec | sense:i32le |
| 44 | 16 | `maximal_v` | `f64[2]` | little | spec | sense:i32le widest_min:f64le widest_max:f64le |
| 60 | 3 | `terminal` | `bytes[3]` | little | spec | sense:i32le widest_min:f64le widest_max:f64le 01 00 00 · value `[1, 0, 0]` |

## `e5_fillet_wrapper_tail`

Spec §9 · layout: byte offsets · size: 28 B

The tail follows the five references. Its start is not a fixed payload offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `kind` | `u16` | little | spec | kind:u16le |
| 2 | 2 | `flag` | `u16` | little | spec | flag:u16le |
| 4 | 8 | `scalar` | `f64` | little | spec | scalar:f64le |
| 12 | 2 | `sense0` | `i16` | little | spec | sense0:i16le |
| 14 | 2 | `sense1` | `i16` | little | spec | sense1:i16le |
| 16 | 8 | `extra` | `f64` | little | spec | extra:f64le |
| 24 | 2 | `mark0` | `i16` | little | spec | mark0:i16le |
| 26 | 2 | `mark1` | `i16` | little | spec | mark1:i16le |

## `e5_sphere`

Spec §9 · layout: byte offsets · size: 153 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | Its payload is `80 center:f64le[3] · value `128` |
| 1 | 24 | `center` | `f64[3]` | little | spec | center:f64le[3] |
| 25 | 24 | `axis_u` | `f64[3]` | little | spec | axis_u:f64le[3] |
| 49 | 24 | `axis_v` | `f64[3]` | little | spec | axis_v:f64le[3] |
| 73 | 24 | `axis_w` | `f64[3]` | little | spec | axis_w:f64le[3] |
| 97 | 8 | `radius` | `f64` | little | spec | radius:f64le azimuth:f64le[2] |
| 105 | 16 | `azimuth` | `f64[2]` | little | spec | azimuth:f64le[2] |
| 121 | 16 | `latitude` | `f64[2]` | little | spec | latitude:f64le[2] |
| 137 | 8 | `construction_radius` | `f64` | little | spec | construction_radius:f64le |
| 145 | 8 | `chart_origin` | `f64` | little | spec | chart_origin:f64le |

## `e5_cylinder_payload`

Spec §9 · layout: byte offsets · size: 129 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | Both lengths store `80 origin:f64le[3] · value `128` |
| 1 | 24 | `origin` | `f64[3]` | little | spec | origin:f64le[3] |
| 25 | 24 | `frame_u` | `f64[3]` | little | spec | frame_u:f64le[3] |
| 49 | 24 | `frame_v` | `f64[3]` | little | spec | frame_v:f64le[3] |
| 73 | 8 | `radius` | `f64` | little | spec | radius:f64le u_range:f64le[2] |
| 81 | 16 | `u_range` | `f64[2]` | little | spec | u_range:f64le[2] |
| 97 | 16 | `v_range` | `f64[2]` | little | spec | v_range:f64le[2] |
| 113 | 8 | `mark_u` | `f64` | little | spec | mark_u:f64le |
| 121 | 8 | `mark_v` | `f64` | little | spec | mark_v:f64le |

## `e5_cone_payload`

Spec §9 · layout: byte offsets · size: 185 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | A class-`0xca` payload is 185 bytes: `80 origin:f64le[3] · value `128` |
| 1 | 24 | `origin` | `f64[3]` | little | spec | origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] |
| 25 | 24 | `frame_u` | `f64[3]` | little | spec | frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] |
| 49 | 24 | `frame_v` | `f64[3]` | little | spec | frame_v:f64le[3] axis:f64le[3] |
| 73 | 24 | `axis` | `f64[3]` | little | spec | axis:f64le[3] angle:f64le |
| 97 | 8 | `angle` | `f64` | little | spec | angle:f64le reference_radius:f64le |
| 105 | 8 | `reference_radius` | `f64` | little | spec | reference_radius:f64le u_range:f64le[2] |
| 113 | 16 | `u_range` | `f64[2]` | little | spec | u_range:f64le[2] v_range:f64le[2] |
| 129 | 16 | `v_range` | `f64[2]` | little | spec | v_range:f64le[2] u_scale:f64le |
| 145 | 8 | `u_scale` | `f64` | little | spec | u_scale:f64le v_scale:f64le |
| 153 | 8 | `v_scale` | `f64` | little | spec | v_scale:f64le zero:f64le |
| 161 | 8 | `zero` | `f64` | little | spec | The stored zero is exactly 0 · value `0.0` |

Unstated regions:

- `169..185` (16 B): The final 16 bytes are unread.

## `e5_torus_payload`

Spec §9 · layout: byte offsets · size: 201 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | A class-`0xcc` payload is 201 bytes: `80 origin:f64le[3] · value `128` |
| 1 | 24 | `origin` | `f64[3]` | little | spec | 80 origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] major_radius:f64le |
| 25 | 24 | `frame_u` | `f64[3]` | little | spec | frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] major_radius:f64le |
| 49 | 24 | `frame_v` | `f64[3]` | little | spec | frame_v:f64le[3] axis:f64le[3] major_radius:f64le |
| 73 | 24 | `axis` | `f64[3]` | little | spec | axis:f64le[3] major_radius:f64le |
| 97 | 8 | `major_radius` | `f64` | little | spec | major_radius:f64le minor_radius:f64le |
| 105 | 8 | `minor_radius` | `f64` | little | spec | minor_radius:f64le u_angles:f64le[2] |
| 113 | 16 | `u_angles` | `f64[2]` | little | spec | u_angles:f64le[2] v_angles:f64le[2] |
| 129 | 16 | `v_angles` | `f64[2]` | little | spec | v_angles:f64le[2] limits:f64le[4] |
| 145 | 32 | `limits` | `f64[4]` | little | spec | limits:f64le[4] chart_major_radius:f64le |
| 177 | 8 | `chart_major_radius` | `f64` | little | spec | chart_major_radius:f64le chart_minor_radius:f64le |
| 185 | 8 | `chart_minor_radius` | `f64` | little | spec | chart_minor_radius:f64le last:f64le |
| 193 | 8 | `last` | `f64` | little | spec | chart_minor_radius:f64le last:f64le |

## `e5_extrusion_surface_tail`

Spec §9 · layout: byte offsets · size: 80 B

The tail follows the restricted references. Its start is not a fixed payload offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/sweeps.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `direction` | `f64[3]` | little | spec | direction:f64le[3] length_range:f64le[2] |
| 24 | 16 | `length_range` | `f64[2]` | little | spec | length_range:f64le[2] one:f64le |
| 40 | 8 | `one` | `f64` | little | spec | one:f64le zero:f64le slot:f64le · value `1.0` |
| 48 | 8 | `zero` | `f64` | little | spec | zero:f64le slot:f64le · value `0.0` |
| 56 | 8 | `slot` | `f64` | little | spec | slot:f64le profile_limit:f64le |
| 64 | 8 | `profile_limit` | `f64` | little | spec | profile_limit:f64le words:u32le[2] |
| 72 | 4 | `word0` | `u32` | little | spec | profile_limit:f64le words:u32le[2] |
| 76 | 4 | `word1` | `u32` | little | spec | profile_limit:f64le words:u32le[2] |

## `e5_ruled_surface_tail`

Spec §9 · layout: byte offsets · size: 48 B

The tail follows the channel lanes. Its start is not a fixed payload offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/ruled.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `parameter_range` | `f64[2]` | little | spec | parameter_range:f64le[2] section_range:f64le[2] |
| 16 | 16 | `section_range` | `f64[2]` | little | spec | section_range:f64le[2] widest_section:f64le[2] |
| 32 | 16 | `widest_section` | `f64[2]` | little | spec | widest_section:f64le[2] |

## `e5_revolution_surface_tail`

Spec §9 · layout: byte offsets · size: 180 B

The tail follows the restricted references. Its start is not a fixed payload offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/sweeps.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | origin:f64le[3] frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] angles:f64le[2] |
| 24 | 24 | `frame_u` | `f64[3]` | little | spec | frame_u:f64le[3] frame_v:f64le[3] axis:f64le[3] angles:f64le[2] |
| 48 | 24 | `frame_v` | `f64[3]` | little | spec | frame_v:f64le[3] axis:f64le[3] angles:f64le[2] |
| 72 | 24 | `axis` | `f64[3]` | little | spec | axis:f64le[3] angles:f64le[2] |
| 96 | 16 | `angles` | `f64[2]` | little | spec | angles:f64le[2] profile_range:f64le[2] |
| 112 | 16 | `profile_range` | `f64[2]` | little | spec | profile_range:f64le[2] words:u32le[2] |
| 128 | 4 | `word0` | `u32` | little | spec | words:u32le[2] angle_scale:f64le |
| 132 | 4 | `word1` | `u32` | little | spec | words:u32le[2] angle_scale:f64le |
| 136 | 8 | `angle_scale` | `f64` | little | spec | angle_scale:f64le ones:f64le[2] |
| 144 | 16 | `ones` | `f64[2]` | little | spec | ones:f64le[2] zero:f64le |
| 160 | 8 | `zero` | `f64` | little | spec | zero:f64le word:u32le · value `0.0` |
| 168 | 4 | `word2` | `u32` | little | spec | word:u32le last:f64le |
| 172 | 8 | `last` | `f64` | little | spec | word:u32le last:f64le |

## `e5_offset_result_tail`

Spec §9 · layout: byte offsets · size: 42 B

The tail follows the restricted references. Its start is not a fixed payload offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `distance` | `f64` | little | spec | distance:f64le kind:u16le |
| 8 | 2 | `kind` | `u16` | little | spec | kind:u16le first_range:f64le[2] |
| 10 | 16 | `first_range` | `f64[2]` | little | spec | first_range:f64le[2] second_range:f64le[2] |
| 26 | 16 | `second_range` | `f64[2]` | little | spec | second_range:f64le[2]` |

## `e5_offset_surface_tail`

Spec §9 · layout: byte offsets · size: 40 B

The tail follows the restricted reference. Its start is not a fixed payload offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/sweeps.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `distance` | `f64` | little | spec | distance:f64le u_lo:f64le |
| 8 | 8 | `u_lo` | `f64` | little | spec | u_lo:f64le v_lo:f64le |
| 16 | 8 | `v_lo` | `f64` | little | spec | v_lo:f64le u_hi:f64le |
| 24 | 8 | `u_hi` | `f64` | little | spec | u_hi:f64le v_hi:f64le |
| 32 | 8 | `v_hi` | `f64` | little | spec | v_hi:f64le` |

## `e5_parallel_curve_tail`

Spec §9 · layout: byte offsets · size: 68 B

The tail follows the restricted reference. Its start is not a fixed payload offset.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/e5/sweeps.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `source_range` | `f64[2]` | little | spec | source_range:f64le[2] word:u32le |
| 16 | 4 | `word` | `u32` | little | spec | word:u32le offset:f64le · value `1` |
| 20 | 8 | `offset` | `f64` | little | spec | offset:f64le normal:f64le[3] |
| 28 | 24 | `normal` | `f64[3]` | little | spec | normal:f64le[3] parameter_range:f64le[2] |
| 52 | 16 | `parameter_range` | `f64[2]` | little | spec | parameter_range:f64le[2]` |

## `b5_line_profile`

Spec §6.7 · layout: byte offsets · size: 73 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | For `b5 03 0e`, the 73-byte payload is |
| 1 | 24 | `point` | `f64[3]` | little | spec | For `b5 03 0e`, the 73-byte payload is |
| 25 | 24 | `direction` | `f64[3]` | little | spec | For `b5 03 0e`, the 73-byte payload is |
| 49 | 8 | `one` | `f64` | little | spec | For `b5 03 0e`, the 73-byte payload is |
| 57 | 16 | `parameter_range` | `f64[2]` | little | spec | For `b5 03 0e`, the 73-byte payload is |

## `b5_arc_profile`

Spec §6.7 · layout: byte offsets · size: 113 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | For `b5 03 0f`, the 113-byte payload is |
| 1 | 24 | `center` | `f64[3]` | little | spec | For `b5 03 0f`, the 113-byte payload is |
| 25 | 24 | `direction_x` | `f64[3]` | little | spec | For `b5 03 0f`, the 113-byte payload is |
| 49 | 24 | `direction_y` | `f64[3]` | little | spec | For `b5 03 0f`, the 113-byte payload is |
| 73 | 8 | `radius` | `f64` | little | spec | For `b5 03 0f`, the 113-byte payload is |
| 81 | 16 | `parameter_range` | `f64[2]` | little | spec | For `b5 03 0f`, the 113-byte payload is |
| 97 | 8 | `one` | `f64` | little | spec | For `b5 03 0f`, the 113-byte payload is |
| 105 | 8 | `chart_origin` | `f64` | little | spec | For `b5 03 0f`, the 113-byte payload is |

## `a5_guide_jet_tail`

Spec §6.4 · layout: byte offsets · size: 48 B

The tail ends the payload of the `a5 03 39` and `a8 03 39` guide jets.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `u_limits` | `f64[2]` | little | spec | `<u_limits:2f64le> <v_limits:2f64le> <guide_v:2f64le>` |
| 16 | 16 | `v_limits` | `f64[2]` | little | spec | `<u_limits:2f64le> <v_limits:2f64le> <guide_v:2f64le>` |
| 32 | 16 | `guide_v` | `f64[2]` | little | spec | `<u_limits:2f64le> <v_limits:2f64le> <guide_v:2f64le>` |

## `b5_surface_copy_tail`

Spec §6.7 · layout: byte offsets · size: 132 B

The tail starts after the variable-width base reference.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph/surface_copy.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 32 | `bounds` | `f64[4]` | little | spec | `<u0:f64le> <v0:f64le> <u1:f64le> <v1:f64le>` at `+0` |
| 32 | 4 | `ordinals` | `u8[4]` | little | spec | one compact knot ordinal for each bound at `+32` |
| 36 | 24 | `image_x` | `f64[3]` | little | spec | `<image_x:3f64le> <image_y:3f64le> <image_z:3f64le> <translation:3f64le>` at `+36` |
| 60 | 24 | `image_y` | `f64[3]` | little | spec | `<image_x:3f64le> <image_y:3f64le> <image_z:3f64le> <translation:3f64le>` at `+36` |
| 84 | 24 | `image_z` | `f64[3]` | little | spec | `<image_x:3f64le> <image_y:3f64le> <image_z:3f64le> <translation:3f64le>` at `+36` |
| 108 | 24 | `translation` | `f64[3]` | little | spec | `<image_x:3f64le> <image_y:3f64le> <image_z:3f64le> <translation:3f64le>` at `+36` |

## `b5_ellipse_pcurve_tail`

Spec §6.7 · layout: byte offsets · size: 74 B

The tail starts after the variable-width support reference.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `center` | `f64[2]` | little | spec | then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le` |
| 16 | 2 | `controls` | `bytes[2]` | little | spec | then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le` |
| 18 | 16 | `semi_axes` | `f64[2]` | little | spec | then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le` |
| 34 | 8 | `rotation` | `f64` | little | spec | then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le` |
| 42 | 16 | `stations` | `f64[2]` | little | spec | then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le` |
| 58 | 8 | `orientation` | `f64` | little | spec | then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le` |
| 66 | 8 | `period_origin` | `f64` | little | spec | then has exactly 74 bytes: `center:2f64le 05 05 semi_axes:2f64le rotation:f64le stations:2f64le orientation:f64le period_origin:f64le` |

## `b5_wide_fillet_tail`

Spec §6.7 · layout: byte offsets · size: 28 B

The tail starts after the five variable-width references.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `result` | `u16` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |
| 2 | 2 | `literal` | `u16` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |
| 4 | 8 | `radius` | `f64` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |
| 12 | 2 | `support0_side` | `u16` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |
| 14 | 2 | `support1_side` | `u16` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |
| 16 | 8 | `zero` | `f64` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |
| 24 | 2 | `contact_order` | `u16` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |
| 26 | 2 | `closure` | `u16` | little | spec | `<result:u16le> <one:u16le> <radius:f64le> <side0:u16le> <side1:u16le> <zero:f64le> <order:u16le> <closure:u16le>` |

## `b5_great_circle_pcurve_tail`

Spec §6.7 · layout: byte offsets · size: 99 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 32 | `bounds` | `f64[4]` | little | spec | In a `b5 03 1d` record, the principal form has 99 bytes after the support reference |
| 32 | 2 | `affine_tag` | `bytes[2]` | little | spec | In a `b5 03 1d` record, the principal form has 99 bytes after the support reference · value `[5, 129]` |
| 34 | 24 | `affine` | `f64[3]` | little | spec | In a `b5 03 1d` record, the principal form has 99 bytes after the support reference |
| 58 | 1 | `circle_tag` | `bytes[1]` | little | spec | In a `b5 03 1d` record, the principal form has 99 bytes after the support reference · value `[29]` |
| 59 | 40 | `circle` | `f64[5]` | little | spec | In a `b5 03 1d` record, the principal form has 99 bytes after the support reference |

## `b5_reflected_great_circle_pcurve_tail`

Spec §6.7 · layout: byte offsets · size: 218 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 32 | `bounds` | `f64[4]` | little | spec | The equator-reflected form has 218 bytes after it |
| 32 | 2 | `u_selector_tag` | `bytes[2]` | little | spec | the U selector is `11 82 (1,0,0)` · value `[17, 130]` |
| 34 | 24 | `u_selector` | `f64[3]` | little | spec | the U selector is `11 82 (1,0,0)` |
| 58 | 67 | `u_expression` | `bytes[67]` | little | spec | each inner expression is the 67-byte string |
| 125 | 2 | `v_selector_tag` | `bytes[2]` | little | spec | the V selector is `11 82 (0,-1,0)` · value `[17, 130]` |
| 127 | 24 | `v_selector` | `f64[3]` | little | spec | the V selector is `11 82 (0,-1,0)` |
| 151 | 67 | `v_expression` | `bytes[67]` | little | spec | each inner expression is the 67-byte string |

## `b5_revolution_carrier_tail`

Spec §6.7 · layout: byte offsets · size: 171 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/b5/graph.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 24 | 24 | `reference_x` | `f64[3]` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 48 | 24 | `reference_y` | `f64[3]` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 72 | 24 | `axis` | `f64[3]` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 96 | 16 | `angular_range` | `f64[2]` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 112 | 16 | `profile_range` | `f64[2]` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 128 | 2 | `controls` | `bytes[2]` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 130 | 8 | `angular_scale` | `f64` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 138 | 8 | `one0` | `f64` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 146 | 8 | `one1` | `f64` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 154 | 8 | `zero` | `f64` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 162 | 1 | `terminal` | `u8` | little | spec | the payload has exactly 171 bytes after that variable-width reference |
| 163 | 8 | `angular_middle` | `f64` | little | spec | the payload has exactly 171 bytes after that variable-width reference |

## `container_property_header`

Spec §3.1 · layout: byte offsets · size: 12 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/declared_contents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `total_size` | `u32` | big | spec | The metadata property table starts |
| 4 | 4 | `identity` | `u32` | big | spec | The metadata property table starts |
| 8 | 4 | `count` | `u32` | big | spec | The metadata property table starts |

## `container_property_record`

Spec §3.1 · layout: byte offsets · size: 14 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/declared_contents.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `size` | `u32` | big | spec | Each counted record starts |
| 4 | 4 | `identity` | `u32` | big | spec | Each counted record starts |
| 8 | 2 | `value_type` | `u16` | big | spec | Each counted record starts |
| 10 | 4 | `value_bytes` | `u32` | big | spec | Each counted record starts |

## `surface_weight_row_prefix`

Spec §6.1 · layout: byte offsets · size: 3 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `command` | `u8` | little | spec | row command `01` or `05` |
| 1 | 2 | `mirror` | `u16` | little | spec | row control |

## `surface_weight_repeat_row_prefix`

Spec §6.1 · layout: byte offsets · size: 5 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `command` | `u8` | little | spec | row command `01` or `05` · value `5` |
| 1 | 2 | `mirror` | `u16` | little | spec | row control |
| 3 | 2 | `leading_repeats` | `u16` | little | spec | leading-repeat count for command `05` |

## `surface_weight_symmetric_03_prefix`

Spec §6.1 · layout: byte offsets · size: 3 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `command` | `u8` | little | spec | Command `01` with row control `0003` or `0007` · value `1` |
| 1 | 2 | `control` | `u16` | little | spec | Command `01` with row control `0003` or `0007` · value `3` |

## `surface_weight_symmetric_07_prefix`

Spec §6.1 · layout: byte offsets · size: 3 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/a5a8/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `command` | `u8` | little | spec | Command `01` with row control `0003` or `0007` · value `1` |
| 1 | 2 | `control` | `u16` | little | spec | Command `01` with row control `0003` or `0007` · value `7` |

## `consolidated_vertex_wide_roster`

Spec §6.4 · layout: byte offsets · size: 5 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/owned_patch/stations.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | \| `+0` \| `u8` \| wide roster-reference marker `0e` \| · value `14` |
| 1 | 3 | `ordinal` | `u24` | little | spec | \| `+1` \| `u24le` \| forward allocation ordinal \| |
| 4 | 1 | `terminal` | `u8` | little | spec | \| `+4` \| `u8` \| roster-reference terminal `00` \| · value `0` |

## `consolidated_packed_plane_full_u_payload`

Spec §6.3 · layout: byte offsets · size: 67 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | packed marker `08` · value `8` |
| 1 | 2 | `control` | `u16` | little | spec | a two-byte little-endian control word · value `6400` |
| 3 | 24 | `origin` | `f64[3]` | little | spec | origin `(x,y,z)` |
| 27 | 24 | `u_axis` | `f64[3]` | little | spec | Control `1900` stores all three U components |
| 51 | 16 | `v_yz` | `f64[2]` | little | spec | `u_x,u_y,u_z,v_y,v_z` \| 67 \| |

## `sheet_plane_signed_v_payload`

Spec §6.4 · layout: byte offsets · size: 35 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `u8[3]` | little | spec | Selector `08 68 1d` stores origin XYZ |
| 3 | 24 | `origin` | `f64[3]` | little | spec | Selector `08 68 1d` stores origin XYZ |
| 27 | 8 | `direction_v_y` | `f64` | little | spec | Selector `08 68 1d` stores origin XYZ |

## `sheet_plane_implicit_v_payload`

Spec §6.4 · layout: byte offsets · size: 74 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `u8[2]` | little | spec | Selector `d4 a0` stores origin XYZ |
| 2 | 24 | `origin` | `f64[3]` | little | spec | Selector `d4 a0` stores origin XYZ |
| 26 | 8 | `direction_u_x` | `f64` | little | spec | Selector `d4 a0` stores origin XYZ |
| 34 | 8 | `direction_u_z` | `f64` | little | spec | Selector `d4 a0` stores origin XYZ |
| 42 | 32 | `bounds` | `f64[4]` | little | spec | Selector `d4 a0` stores origin XYZ |

## `sheet_plane_explicit_v_payload`

Spec §6.4 · layout: byte offsets · size: 82 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `u8[2]` | little | spec | Selector `d4 20` adds V's signed Y component |
| 2 | 24 | `origin` | `f64[3]` | little | spec | Selector `d4 20` adds V's signed Y component |
| 26 | 8 | `direction_u_x` | `f64` | little | spec | Selector `d4 20` adds V's signed Y component |
| 34 | 8 | `direction_u_z` | `f64` | little | spec | Selector `d4 20` adds V's signed Y component |
| 42 | 8 | `direction_v_y` | `f64` | little | spec | Selector `d4 20` adds V's signed Y component |
| 50 | 32 | `bounds` | `f64[4]` | little | spec | Selector `d4 20` adds V's signed Y component |

## `sheet_plane_explicit_v_a0_payload`

Spec §6.4 · layout: byte offsets · size: 82 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `u8[2]` | little | spec | The 82-byte `d4 a0` form stores V's signed Y component |
| 2 | 24 | `origin` | `f64[3]` | little | spec | The 82-byte `d4 a0` form stores V's signed Y component |
| 26 | 8 | `direction_u_x` | `f64` | little | spec | The 82-byte `d4 a0` form stores V's signed Y component |
| 34 | 8 | `direction_u_z` | `f64` | little | spec | The 82-byte `d4 a0` form stores V's signed Y component |
| 42 | 8 | `direction_v_y` | `f64` | little | spec | The 82-byte `d4 a0` form stores V's signed Y component |
| 50 | 32 | `bounds` | `f64[4]` | little | spec | The 82-byte `d4 a0` form stores V's signed Y component |

## `sphere_pcurve_coordinate_selector`

Spec §6.7 · layout: byte offsets · size: 27 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/owned_patch/trim_curves.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `tag` | `bytes[3]` | little | spec | 27-byte coordinate selector · value `[65, 17, 130]` |
| 3 | 24 | `coefficients` | `f64[3]` | little | spec | 27-byte coordinate selector |

## `owned_pcurve_wide_channel_header`

Spec §6.3 · layout: byte offsets · size: 3 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/wire/records.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `marker` | `u8` | little | spec | `14 <K:u16le>` · value `20` |
| 1 | 2 | `site_count` | `u16` | little | spec | This three-byte header repeats the definition-point count `K`. |

## `mds_bagrep_header`

Spec §3.6 · layout: byte offsets · size: 42 B

`BagRep` (`0x62`) header starting at the `04 FD FF` or `04 FF FF` marker. The generated marker value is the primary `04 FD FF` form.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/scene_tree.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `marker` | `bytes[3]` | little | spec | `marker` at `+0`: `04 FD FF` (3 bytes) · value `[4, 253, 255]` |
| 3 | 4 | `has_sphere` | `u32` | big | spec | `has_sphere` (`u32be`) at `+3`: `0` or `1` when the marker is `04 FD FF` |
| 28 | 4 | `entity_id` | `u32` | little | spec | `entity_id` (`u32le`) at `+28`: `CATPrtCont` entity identity |
| 32 | 2 | `kind` | `bytes[2]` | little | spec | `kind` (`bytes[2]`) at `+32`: `FF 03` or `FF FF` |
| 34 | 1 | `vis_byte` | `u8` | little | spec | `vis_byte` (`u8`) at `+34`: `0` hides the node and `1` shows the node |
| 38 | 4 | `child_count` | `u32` | little | spec | `child_count` (`u32le`) at `+38` |

Unstated regions:

- `7..28` (21 B): `reserved_a` (`bytes[21]`) at `+7`. Open item CN-03 tracks its fields.
- `35..38` (3 B): `reserved_b` (`bytes[3]`) at `+35`. Open item CN-03 tracks its fields.

Cross-checked against code:

- `crates/cadmpeg-codec-catia/src/container/scene_tree.rs` — The parser admits the alternate BagRep marker `04 FF FF`.

## `mds_rep_allocation_header`

Spec §3.6 · layout: byte offsets · size: 32 B

`3DRep` (`0x95`) and auxiliary (`0x64`/`0x78`) allocation-end header starting at `04 FD FF`.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/scene_tree.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `marker` | `bytes[3]` | little | spec | `marker` at `+0`: `04 FD FF` (3 bytes) · value `[4, 253, 255]` |
| 3 | 4 | `has_sphere` | `u32` | big | spec | `has_sphere` (`u32be`) at `+3`: `0` or `1` |
| 28 | 4 | `cgm_allocation_end` | `u32` | little | spec | `cgm_allocation_end` (`u32le`) at `+28`: matching `CATSeeBodyCont` allocation end in `CGMGeom` |

Unstated regions:

- `7..28` (21 B): `reserved` (`bytes[21]`) at `+7`. Open item CN-03 tracks its fields.

## `mds_point_symbol`

Spec §3.6 · layout: byte offsets · size: 58 B

Symbol of a point, from the marker of its allocation-end header.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/scene_tree.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 32 | 6 | `kind` | `bytes[6]` | little | spec | `kind` (`bytes[6]`) at `+32`: `FF FF 02 00 01 54` · value `[255, 255, 2, 0, 1, 84]` |
| 46 | 12 | `position` | `f32[3]` | little | spec | `position` (`f32le[3]`) at `+46` |

Unstated regions:

- `0..32` (32 B): The allocation-end header (`mds_rep_allocation_header`).
- `38..46` (8 B): The bytes before the position. Not read.

## `mds_plane_symbol`

Spec §3.6 · layout: byte offsets · size: 84 B

Symbol of a plane, from the marker of its allocation-end header.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/scene_tree.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 32 | 6 | `kind` | `bytes[6]` | little | spec | `kind` (`bytes[6]`) at `+32`: `FF FF 02 00 01 56` · value `[255, 255, 2, 0, 1, 86]` |
| 44 | 12 | `center` | `f32[3]` | little | spec | `center` (`f32le[3]`) at `+44` |
| 56 | 12 | `first_diagonal` | `f32[3]` | little | spec | `first_diagonal` (`f32le[3]`) at `+56` |
| 68 | 12 | `second_diagonal` | `f32[3]` | little | spec | `second_diagonal` (`f32le[3]`) at `+68` |
| 80 | 4 | `side` | `f32` | little | spec | `side` (`f32le`) at `+80` |

Unstated regions:

- `0..32` (32 B): The allocation-end header (`mds_rep_allocation_header`).
- `38..44` (6 B): The bytes before the center. Not read.

## `mds_line_symbol`

Spec §3.6 · layout: byte offsets · size: 83 B

Drawing of a line, from the marker of its allocation-end header.

Parsed by:
- `crates/cadmpeg-codec-catia/src/container/scene_tree.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 32 | 4 | `mark` | `bytes[4]` | little | spec | `mark` (`bytes[4]`) at `+32`: `FF FF 02 00` · value `[255, 255, 2, 0]` |
| 55 | 4 | `ends_mark` | `bytes[4]` | little | spec | `ends_mark` (`bytes[4]`) at `+55`: `33 36 02 01` · value `[51, 54, 2, 1]` |
| 59 | 12 | `start` | `f32[3]` | little | spec | `start` (`f32le[3]`) at `+59` |
| 71 | 12 | `end` | `f32[3]` | little | spec | `end` (`f32le[3]`) at `+71` |

Unstated regions:

- `0..32` (32 B): The allocation-end header (`mds_rep_allocation_header`).
- `36..55` (19 B): The line style. Not read.

## `entity_record_7c05_header`

Spec §7.3 · layout: byte offsets · size: 6 B

Header of a `7C05` entity-table record; `lead` follows at `+6`.

Parsed by:
- `crates/cadmpeg-codec-catia/src/entity_table.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `marker` | `bytes[2]` | little | spec | 7C 05 <total_len:u32le> · value `[124, 5]` |
| 2 | 4 | `total_len` | `u32` | little | spec | 7C 05 <total_len:u32le> |

## `entity_definition_7c06_header`

Spec §7.3 · layout: byte offsets · size: 6 B

Header of a nested `7C06` entity definition frame.

Parsed by:
- `crates/cadmpeg-codec-catia/src/entity_table.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `marker` | `bytes[2]` | little | spec | definition := 7C 06 <definition_len:u32le> · value `[124, 6]` |
| 2 | 4 | `definition_len` | `u32` | little | spec | definition := 7C 06 <definition_len:u32le> |

## `compact_definition_prefix_header`

Spec §7.3.2 · layout: byte offsets · size: 2 B

First two bytes of a compact `7C06` definition prefix before the class and second field tokens.

Parsed by:
- `crates/cadmpeg-codec-catia/src/wire/tokens.rs`
- `crates/cadmpeg-codec-catia/src/native/entity_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `lead` | `u8` | little | spec | \| `lead` \| 0 \| a value below `20` \| |
| 1 | 1 | `flags` | `u8` | little | spec | bit `04` marks a record that waits for an update |

## `entity_value_7c07_header`

Spec §7.3 · layout: byte offsets · size: 6 B

Header of a nested `7C07` entity value frame.

Parsed by:
- `crates/cadmpeg-codec-catia/src/entity_table.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `marker` | `bytes[2]` | little | spec | value := 7C 07 <value_len:u32le> · value `[124, 7]` |
| 2 | 4 | `value_len` | `u32` | little | spec | value := 7C 07 <value_len:u32le> |

## `b2_unbounded_bitmask_plane_header`

Spec §6.5 · layout: byte offsets · size: 3 B

Three-byte header of an unbounded `b2 03 27` bitmask plane payload.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `layout` | `u8` | little | spec | unbounded three-byte header `08 <mask:u8> <frame:u8>` · value `8` |
| 1 | 1 | `mask` | `u8` | little | spec | unbounded three-byte header `08 <mask:u8> <frame:u8>` |
| 2 | 1 | `frame` | `u8` | little | spec | unbounded three-byte header `08 <mask:u8> <frame:u8>` |

## `b2_uncompressed_unbounded_plane`

Spec §6.5 · layout: byte offsets · size: 73 B

Full 73-byte unbounded `b2 03 27` axis-mask plane payload with `zero_mask == 0`.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | Uncompressed `b2 03 27` axis-mask planes store `origin:f64le[3]` at `+0` |
| 24 | 1 | `mask` | `u8` | little | spec | `mask:u8` at `+24` · value `192` |
| 25 | 24 | `axis_u` | `f64[3]` | little | spec | when `zero_mask == 0`, the unbounded form is 73 bytes |
| 49 | 24 | `axis_v` | `f64[3]` | little | spec | when `zero_mask == 0`, the unbounded form is 73 bytes |

## `b2_uncompressed_bounded_plane`

Spec §6.5 · layout: byte offsets · size: 105 B

Full 105-byte bounded `b2 03 27` axis-mask plane payload with `zero_mask == 0`.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | Uncompressed `b2 03 27` axis-mask planes store `origin:f64le[3]` at `+0` |
| 24 | 1 | `mask` | `u8` | little | spec | `mask:u8` at `+24` · value `64` |
| 25 | 24 | `axis_u` | `f64[3]` | little | spec | and the bounded form is 105 bytes |
| 49 | 24 | `axis_v` | `f64[3]` | little | spec | and the bounded form is 105 bytes |
| 73 | 32 | `bounds` | `f64[4]` | little | spec | followed by four `f64le` bounds when bounded |

## `b2_18_uv_line`

Spec §6.3 · layout: byte offsets · size: 51 B

Fixed 51-byte `b2 03 18` UV line pcurve payload with a one-byte compact support reference.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/weighted_edges.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `support_ref` | `u8` | little | spec | <support_ref:u8> <marker:00 00> |
| 1 | 2 | `marker` | `bytes[2]` | little | spec | <support_ref:u8> <marker:00 00> · value `[0, 0]` |
| 3 | 16 | `origin_uv` | `f64[2]` | little | spec | <u0:f64le> <v0:f64le> |
| 19 | 16 | `direction_uv` | `f64[2]` | little | spec | <du:f64le> <dv:f64le> |
| 35 | 16 | `range` | `f64[2]` | little | spec | <t0:f64le> <t1:f64le> |

## `u32_jet_pcurve_range_tail`

Spec §6.3 · layout: byte offsets · size: 18 B

Trailing 18-byte parameter-interval tail of a `u32le`-headed class-`0x20` UV jet pcurve.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/standard_carriers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 16 | `range` | `f64[2]` | little | spec | <t0:f64le> <t1:f64le> fe ff |
| 16 | 2 | `terminal` | `bytes[2]` | little | spec | <t0:f64le> <t1:f64le> fe ff · value `[254, 255]` |

## `a5_u32_nurbs_tail`

Spec §6.3 · layout: byte offsets · size: 152 B

Minimum 152-byte trailing block of an uncompressed `u32le`-headed `A_34` NURBS surface.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/standard_carriers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `patch_limits` | `u16[4]` | little | spec | `<u_lo,u_hi,v_lo,v_hi:u16le[4]>` at `+0` |
| 8 | 64 | `domain_and_chart` | `f64[8]` | little | spec | `<u_min,u_max,v_min,v_max,u_scale,u_shift,v_scale,v_shift:f64le[8]>` at `+8` |
| 72 | 76 | `reserved` | `bytes[76]` | little | spec | 76 reserved bytes at `+72` |
| 148 | 4 | `terminal` | `u16[2]` | little | spec | one `u16le` terminal per axis at `+148` |

## `b2_axis_mask_cylinder_header`

Spec §5.11 · layout: byte offsets · size: 25 B

Fixed 25-byte prefix of a consolidated `b2 03 28` axis-mask cylinder before variable radial components.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/standard_carriers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | `origin:f64le[3]` |
| 24 | 1 | `zero_mask` | `u8` | little | spec | `zero-mask:u8` at `+24` |

## `b2_axis_mask_cylinder_full`

Spec §5.11 · layout: byte offsets · size: 114 B

Full 114-byte consolidated `b2 03 28` axis-mask cylinder with `zero-mask == 0` and terminal `07`.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/standard_carriers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | `origin:f64le[3]` |
| 24 | 1 | `zero_mask` | `u8` | little | spec | `zero-mask:u8` at `+24` · value `0` |
| 25 | 48 | `radial_directions` | `f64[6]` | little | spec | non-zero radial components |
| 73 | 8 | `radius` | `f64` | little | spec | `radius`, `u_range`, `v_range` |
| 81 | 16 | `u_range` | `f64[2]` | little | spec | `radius`, `u_range`, `v_range` |
| 97 | 16 | `v_range` | `f64[2]` | little | spec | `radius`, `u_range`, `v_range` |
| 113 | 1 | `terminal` | `u8` | little | spec | either `07` (114 bytes when `zero-mask == 0`) · value `7` |

## `b2_axis_mask_cylinder_partial`

Spec §5.11 · layout: byte offsets · size: 122 B

Full 122-byte consolidated `b2 03 28` axis-mask cylinder with `zero-mask == 0` and `03 <range_origin>` tail.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/freeform/standard_carriers.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 24 | `origin` | `f64[3]` | little | spec | `origin:f64le[3]` |
| 24 | 1 | `zero_mask` | `u8` | little | spec | `zero-mask:u8` at `+24` · value `0` |
| 25 | 48 | `radial_directions` | `f64[6]` | little | spec | non-zero radial components |
| 73 | 8 | `radius` | `f64` | little | spec | `radius`, `u_range`, `v_range` |
| 81 | 16 | `u_range` | `f64[2]` | little | spec | `radius`, `u_range`, `v_range` |
| 97 | 16 | `v_range` | `f64[2]` | little | spec | `radius`, `u_range`, `v_range` |
| 113 | 1 | `terminal` | `u8` | little | spec | `03 <range_origin:f64le>` (122 bytes when `zero-mask == 0`) · value `3` |
| 114 | 8 | `range_origin` | `f64` | little | spec | `03 <range_origin:f64le>` (122 bytes when `zero-mask == 0`) |

## `compact_bspline_pcurve_payload`

Spec §6.3 · layout: ordered slots (no stated byte offsets) · size: not stated

Compact `A_21`/`B_21` pcurve payload. The bits of `form` select the optional slots.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/spline_record.rs`

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `support_ref` | `token_stream` | little | spec | `<support_ref> <form:u8> [span_count:compact] |
| 1 | `form` | `u8` | little | spec | The bits of the form select the optional fields |
| 2 | `span_count` | `token_stream` | little | spec | have one active span and store no span count |
| 3 | `scalar` | `f64` | little | spec | Form `16` stores one positive scalar before the span length |
| 4 | `last_span` | `f64` | little | spec | `last_span` is the length of the last active span |
| 5 | `axis` | `subrecord` | little | spec | store a spline axis in one form: `<degree> <K> <marker> <knots:f64le[K]> [multiplicities]` |
| 6 | `poles` | `array` | little | spec | <poles:f64le[2*pole_count]> [trailing:compact] [terminal:compact]` |
| 7 | `trailing` | `token_stream` | little | spec | store the count of trailing spans after the poles |
| 8 | `terminal` | `token_stream` | little | spec | store a terminal control after that count |

## `compact_nurbs_curve_payload`

Spec §6.4 · layout: ordered slots (no stated byte offsets) · size: not stated

Compact `A_16`/`B_16` curve payload.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/spline_record.rs`

| # | Slot | Type | Endian | Src | Meaning |
| -: | ---- | ---- | ------ | --- | ------- |
| 0 | `axis` | `subrecord` | little | spec | with the spline axis of §6.3 |
| 1 | `rational` | `token_stream` | little | spec | `rational` is `1` when positive weights follow the control points |
| 2 | `control_points` | `array` | little | spec | <control_points:[f64le;3]^pole_count> |
| 3 | `weights` | `array` | little | spec | [weights:f64le[pole_count]] |
| 4 | `ordinals` | `token_stream` | little | spec | `first` and `last` are knot ordinals |
| 5 | `limits` | `f64[2]` | little | spec | <lower:f64le> <upper:f64le> <scale:f64le=1> |
| 6 | `scale` | `f64` | little | spec | <scale:f64le=1> <offset:f64le=0> |
| 7 | `offset` | `f64` | little | spec | <offset:f64le=0> <terminal>` |
| 8 | `terminal` | `bytes[2]` | little | spec | In a compact record, `rational`, `first`, and `last` are compact integers and the terminal is `00 07` · value `[0, 7]` |

## `sheet_plane_a4_00_payload`

Spec §6.4 · layout: byte offsets · size: 98 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `bytes[2]` | little | spec | Selector `a4 00` stores origin · value `[164, 0]` |
| 2 | 24 | `origin` | `f64[3]` | little | derived | Offset 2 is the 2-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 26 | 24 | `direction_u` | `f64[3]` | little | derived | Offset 26 is the 2-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 50 | 16 | `direction_v_xz` | `f64[2]` | little | derived | Offset 50 is the 2-byte selector plus 48 bytes of preceding binary64 fields; this field occupies 16 bytes. |
| 66 | 32 | `bounds` | `f64[4]` | little | derived | Offset 66 is the 2-byte selector plus 64 bytes of preceding binary64 fields; this field occupies 32 bytes. |

## `sheet_plane_b4_50_payload`

Spec §6.4 · layout: byte offsets · size: 74 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `bytes[2]` | little | spec | Selector `b4 50` stores origin · value `[180, 80]` |
| 2 | 24 | `origin` | `f64[3]` | little | derived | Offset 2 is the 2-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 26 | 8 | `direction_u_y` | `f64` | little | derived | Offset 26 is the 2-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 8 bytes. |
| 34 | 8 | `direction_v_z` | `f64` | little | derived | Offset 34 is the 2-byte selector plus 32 bytes of preceding binary64 fields; this field occupies 8 bytes. |
| 42 | 32 | `bounds` | `f64[4]` | little | derived | Offset 42 is the 2-byte selector plus 40 bytes of preceding binary64 fields; this field occupies 32 bytes. |

## `sheet_plane_d4_68_payload`

Spec §6.4 · layout: byte offsets · size: 66 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `bytes[2]` | little | spec | Selector `d4 68` stores origin · value `[212, 104]` |
| 2 | 24 | `origin` | `f64[3]` | little | derived | Offset 2 is the 2-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 26 | 8 | `direction_v_y` | `f64` | little | derived | Offset 26 is the 2-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 8 bytes. |
| 34 | 32 | `bounds` | `f64[4]` | little | derived | Offset 34 is the 2-byte selector plus 32 bytes of preceding binary64 fields; this field occupies 32 bytes. |

## `sheet_plane_b4_de_payload`

Spec §6.4 · layout: byte offsets · size: 42 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `bytes[2]` | little | spec | Selector `b4 de` stores origin · value `[180, 222]` |
| 2 | 8 | `origin_x` | `f64` | little | derived | Offset 2 is the 2-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 8 bytes. |
| 10 | 32 | `bounds` | `f64[4]` | little | derived | Offset 10 is the 2-byte selector plus 8 bytes of preceding binary64 fields; this field occupies 32 bytes. |

## `sheet_plane_d4_e8_payload`

Spec §6.4 · layout: byte offsets · size: 58 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `bytes[2]` | little | spec | Selector `d4 e8` stores origin · value `[212, 232]` |
| 2 | 24 | `origin` | `f64[3]` | little | derived | Offset 2 is the 2-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 26 | 32 | `bounds` | `f64[4]` | little | derived | Offset 26 is the 2-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 32 bytes. |

## `sheet_plane_e4_58_payload`

Spec §6.4 · layout: byte offsets · size: 66 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `header` | `bytes[2]` | little | spec | Selector `e4 58` stores origin · value `[228, 88]` |
| 2 | 24 | `origin` | `f64[3]` | little | derived | Offset 2 is the 2-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 26 | 8 | `direction_v_x` | `f64` | little | derived | Offset 26 is the 2-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 8 bytes. |
| 34 | 32 | `bounds` | `f64[4]` | little | derived | Offset 34 is the 2-byte selector plus 32 bytes of preceding binary64 fields; this field occupies 32 bytes. |

## `sheet_plane_08_00_1a_payload`

Spec §6.4 · layout: byte offsets · size: 67 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 00 1a` stores origin · value `[8, 0, 26]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 27 | 24 | `direction_u` | `f64[3]` | little | derived | Offset 27 is the 3-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 51 | 16 | `direction_v_xz` | `f64[2]` | little | derived | Offset 51 is the 3-byte selector plus 48 bytes of preceding binary64 fields; this field occupies 16 bytes. |

## `sheet_plane_08_40_1b_payload`

Spec §6.4 · layout: byte offsets · size: 51 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 40 1b` stores origin · value `[8, 64, 27]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 27 | 16 | `direction_u_xy` | `f64[2]` | little | derived | Offset 27 is the 3-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 16 bytes. |
| 43 | 8 | `direction_v_z` | `f64` | little | derived | Offset 43 is the 3-byte selector plus 40 bytes of preceding binary64 fields; this field occupies 8 bytes. |

## `sheet_plane_08_50_1b_payload`

Spec §6.4 · layout: byte offsets · size: 43 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 50 1b` stores origin · value `[8, 80, 27]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 27 | 8 | `direction_u_y` | `f64` | little | derived | Offset 27 is the 3-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 8 bytes. |
| 35 | 8 | `direction_v_z` | `f64` | little | derived | Offset 35 is the 3-byte selector plus 32 bytes of preceding binary64 fields; this field occupies 8 bytes. |

## `sheet_plane_08_58_1b_payload`

Spec §6.4 · layout: byte offsets · size: 35 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 58 1b` stores origin · value `[8, 88, 27]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 27 | 8 | `direction_v_z` | `f64` | little | derived | Offset 27 is the 3-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 8 bytes. |

## `sheet_plane_08_d0_1b_payload`

Spec §6.4 · layout: byte offsets · size: 35 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 d0 1b` stores origin · value `[8, 208, 27]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 27 | 8 | `direction_u_y` | `f64` | little | derived | Offset 27 is the 3-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 8 bytes. |

## `sheet_plane_08_d8_1b_payload`

Spec §6.4 · layout: byte offsets · size: 27 B

Selector bytes followed by the stated binary64 fields; size is their summed width.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 d8 1b` stores origin · value `[8, 216, 27]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |

## `sheet_plane_08_00_18_payload`

Spec §6.4 · layout: byte offsets · size: 75 B

Selector bytes followed by the stated binary64 fields; no bounds are stored.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 00 18` stores origin XYZ · value `[8, 0, 24]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 27 | 24 | `direction_u` | `f64[3]` | little | derived | Offset 27 is the 3-byte selector plus 24 bytes of preceding binary64 fields; this field occupies 24 bytes. |
| 51 | 24 | `direction_v` | `f64[3]` | little | derived | Offset 51 is the 3-byte selector plus 48 bytes of preceding binary64 fields; this field occupies 24 bytes. |

## `sheet_plane_08_e8_1d_payload`

Spec §6.4 · layout: byte offsets · size: 27 B

Selector bytes followed by the stated binary64 fields; no bounds are stored.

Parsed by:
- `crates/cadmpeg-codec-catia/src/families/consolidated/plane_record.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 3 | `header` | `bytes[3]` | little | spec | Selector `08 e8 1d` stores origin XYZ · value `[8, 232, 29]` |
| 3 | 24 | `origin` | `f64[3]` | little | derived | Offset 3 is the 3-byte selector plus 0 bytes of preceding binary64 fields; this field occupies 24 bytes. |

## `connector_proxy_point`

Spec §3.7.8 · layout: byte offsets · size: 38 B

The record is the last part of the inline body of a proxy. Other bytes can follow the terminator. The opening `A5 01 00 00 00` uses the same layout with big-endian coordinates.

Parsed by:
- `crates/cadmpeg-codec-catia/src/product/connectors.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `opening` | `bytes[5]` | little | spec | \| `+0` \| `A5 0D 00 00 00` \| opening, little-endian coordinates, with entity identity \| · value `[165, 13, 0, 0, 0]` |
| 5 | 4 | `side` | `i32` | little | spec | \| `+5` \| `i32le` \| side: 1, −1, or 0 \| |
| 9 | 24 | `point` | `f64[3]` | little | spec | \| `+9` \| 3 × `f64le` \| a point on the element, in component coordinates \| |
| 33 | 4 | `entity_id` | `u32` | little | spec | \| `+33` \| `u32le` \| entity identity \| |
| 37 | 1 | `terminator` | `u8` | little | spec | \| `+37` \| `FE` \| terminator \| |

## `connector_proxy_point_short`

Spec §3.7.8 · layout: byte offsets · size: 34 B

The opening `A1 01 00 00 00` uses the same layout with big-endian coordinates.

Parsed by:
- `crates/cadmpeg-codec-catia/src/product/connectors.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 5 | `opening` | `bytes[5]` | little | spec | \| `+0` \| `A1 0B 00 00 00` \| opening, little-endian coordinates \| · value `[161, 11, 0, 0, 0]` |
| 5 | 4 | `side` | `i32` | little | spec | \| `+5` \| `i32le` \| side: 1, −1, or 0 \| |
| 9 | 24 | `point` | `f64[3]` | little | spec | \| `+9` \| 3 × `f64le` \| a point on the element, in component coordinates \| |
| 33 | 1 | `terminator` | `u8` | little | spec | \| `+33` \| `FE` \| terminator \| |

## `connector_geometry_row_header`

Spec §3.7.8 · layout: byte offsets · size: 26 B

The cell count, the cells, and the carrier name follow the header.

Parsed by:
- `crates/cadmpeg-codec-catia/src/product/connectors.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `opening` | `bytes[2]` | little | spec | \| `+0` \| `02 00` \| row opening \| · value `[2, 0]` |
| 2 | 4 | `cell` | `u32` | little | spec | \| `+2` \| `u32le` \| cell \| |
| 6 | 4 | `body_length` | `u32` | little | spec | \| `+6` \| `u32le` \| number of bytes after this field \| |
| 10 | 1 | `body` | `bytes[1]` | little | spec | \| `+10` \| `00` \| opening of the row body \| · value `[0]` |
| 11 | 8 | `time` | `bytes[8]` | little | spec | \| `+11` \| 8 bytes \| time as `u32le`, and four bytes |
| 19 | 2 | `proxy_marker` | `bytes[2]` | little | spec | \| `+19` \| `04 00` \| proxy marker \| · value `[4, 0]` |
| 21 | 4 | `proxy` | `u32` | little | spec | \| `+21` \| `u32le` \| entity identity of the proxy \| |
| 25 | 1 | `cell_list` | `bytes[1]` | little | spec | \| `+25` \| `01` \| opening of the cell list \| · value `[1]` |

## `stored_identity_header`

Spec §7.3.4 · layout: byte offsets · size: 24 B

The `E5 <length:u32le>` prefix is not part of this record. The bytes of the first name follow it.

Parsed by:
- `crates/cadmpeg-codec-catia/src/wire/stored_identity.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `opening` | `bytes[2]` | little | spec | \| `+0` \| `11 03` \| opening \| · value `[17, 3]` |
| 2 | 16 | `document` | `bytes[16]` | little | spec | \| `+2` \| 16 bytes \| identity of the document \| |
| 18 | 4 | `names_length` | `u32` | little | spec | \| `+18` \| `u32le` \| length of the names with their length words \| |
| 22 | 2 | `name_length` | `u16` | little | spec | \| `+22` \| `u16le` \| length of the first name \| |

## `stored_identity_time`

Spec §7.3.4 · layout: byte offsets · size: 16 B

Parsed by:
- `crates/cadmpeg-codec-catia/src/wire/stored_identity.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 12 | `opening` | `bytes[12]` | little | spec | \| `+0` \| `0C`, ten zero bytes, and `04` \| opening \| · value `[12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4]` |
| 12 | 4 | `time` | `u32` | little | spec | \| `+12` \| `u32le` \| time of the document, in seconds since 1970-01-01 \| |

## `stored_identity_prefixed_name`

Spec §7.3.4 · layout: byte offsets · size: 18 B

The record is the name of a stored identity (section 7.3.4).

Parsed by:
- `crates/cadmpeg-codec-catia/src/wire/stored_identity.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `opening` | `bytes[2]` | big | spec | \| `+0` \| `02 10` \| opening \| · value `[2, 16]` |
| 2 | 12 | `prefix` | `bytes[12]` | big | spec | \| `+2` \| 12 bytes \| prefix of the number sequence \| |
| 14 | 4 | `number` | `u32` | big | spec | \| `+14` \| `u32be` \| number \| |

## `naming_report_row`

Spec §7.7 · layout: byte offsets · size: 10 B

The body follows the row opening and has the stored length.

Parsed by:
- `crates/cadmpeg-codec-catia/src/naming_report.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `kind` | `u16` | little | spec | \| `+0` \| `u16le` \| row kind: 2 for a result, 3 for a member \| |
| 2 | 4 | `id` | `u32` | little | spec | \| `+2` \| `u32le` \| row identity \| |
| 6 | 4 | `body_length` | `u32` | little | spec | \| `+6` \| `u32le` \| length of the row body \| |

## `naming_report_result_body`

Spec §7.7 · layout: byte offsets · size: 15 B

The flag, the member count, and the members follow. Sections 3.7.8 and 7.7 describe the same row for different results.

Parsed by:
- `crates/cadmpeg-codec-catia/src/naming_report.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 1 | `state` | `u8` | little | spec | \| `+0` \| `u8` \| 0 or 1, without a known meaning \| |
| 1 | 8 | `time` | `bytes[8]` | little | spec | \| `+1` \| 8 bytes \| time as `u32le`, and four bytes |
| 9 | 2 | `entity_kind` | `u16` | little | spec | \| `+9` \| `u16le` \| 4 \| |
| 11 | 4 | `entity` | `u32` | little | spec | \| `+11` \| `u32le` \| entity identity of the record that has the result \| |

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| `b5 03` frame header (§6.7) | §6.7 | §6.7 states payload grammars for about twenty `b5 03` classes but never states the frame header layout; it only says to advance by the declared frame length. The parser asserts an 8-byte header with `payload_len:u8` at +3 and `object_id:u32le` at +4, which the spec does not corroborate. Recorded in the pull request. |
| Trim records and the standard spine (§5.2, §5.3) | §5.3 | Every count in a trim packet is a variable-width `count()` atom and the spine tables are count-driven, so no field sits at a fixed offset. The stride-8 FBB row and the 15-byte vertex record are the exceptions and are tabled. |
| Analytic payload slots of `b2 03 19/28/29/2a/2b` (§5.9-§5.14) | §5.9 | These records state a total payload length and an ordered f64 slot list, but no per-slot byte offsets, and the leading compact record id has variable width in the circle case. They are slot layouts rather than byte layouts. |
| `7C09` inline object records and `7C0A` atom payloads (§7.3) | §7.3 | Reference tokens are one or two bytes depending on value, and the head forms vary in arity, so every later field position depends on preceding values. |
| Freeform surface and curve cores `a5 03 34` / `a5 03 32` (§6.1, §6.2) | §6.1 | Knot counts and pole grids drive every later position. The tail starts at a count-dependent offset. The fixed 141-byte surface tail and the A-family rolling-ball tail prefix and absent-jet suffix have separate relative layouts; the 59-byte `a8 03 32` jet tail starts after the variable jet grid. |
| `u32le`-headed class-`0x20`/`0x21`/`0x16`/`0x32` carriers, bitmask planes, and `b2 03 2c`/`30` wrappers (§6.2–§6.5) | §6.3 | Each record begins with variable-width `allocation_reference` tokens, variable-length knot/pole lanes, or omitted-coordinate bitmasks that shift every subsequent offset. |
