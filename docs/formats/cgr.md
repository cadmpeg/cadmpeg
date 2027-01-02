<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CATIA Graphical Representation (`.cgr`): Format Specification

A standalone CATIA V5 Graphical Representation (`.cgr`) file stores a lightweight tessellated visualization representation inside the `V5_CFV2` compound container defined in [`catia.md`](catia.md). All multi-byte integers are big-endian inside the container framing unless explicitly marked **LE**.

## 1. Container identification and dialect families

A standalone `.cgr` file begins with the 8-byte ASCII signature `V5_CFV2\0` and a valid outer `CATIA_V5 CB0001\0` stream directory whose descriptors catalogue `SceneGraph` without `Data`. A `MainDataStream` is permitted only when it begins with a scene tree (§2.3) ([`catia.md` §3.1](catia.md#31-outer-v5_cfv2)).

| Dialect | Discriminant |
| --- | --- |
| `cgr:v5-cfv2` | Standalone `V5_CFV2` container cataloguing `SceneGraph` (without `Data`) whose `SceneGraph` payload uses an opaque or other layout. |
| `cgr:v5-cfv2-nested` | Standalone `V5_CFV2` container whose `SceneGraph` logical stream begins with a nested `V5_CFV2\0` container header and valid directory. |
| `cgr:v5-cfv2-bagrep` | Standalone `V5_CFV2` container whose `SceneGraph` logical stream begins with the `A3 FF` `BagRep`/`3DRep` scene-tree prefix. |
| `cgr:unknown` | `V5_CFV2\0` input whose outer directory is truncated, unreadable, or lacks a `SceneGraph` descriptor when opened with forced codec selection. |

### 1.1 Outer `V5_CFV2` header (`0x00..0x40`)

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 8 | `[u8; 8]` | ASCII magic `V5_CFV2\0` (`56 35 5F 43 46 56 32 00`). |
| `0x08` | 4 | `u32` BE | `directory_offset`: file offset of the outer stream directory. |
| `0x0C` | 4 | `u32` BE | `directory_length`: byte length of the outer stream directory. |
| `0x10` | 8 | `[u8; 8]` | Fill block (`0xFF * 8` in canonical headers). |
| `0x18` | 32 | `[u8; 32]` | Zero fill block (`0x00 * 32` in canonical headers). |
| `0x38` | 8 | `[u8; 8]` | Header flag bytes (not constant). |

The directory range `[directory_offset, directory_offset + directory_length)` lies within the file size. A directory that does not end at the file size begins with `CATIA_V5 CB0001\0`. A canonical directory begins with `CATIA_V5 CB0001\0` and ends with `CB__END`.

### 1.2 Stream directory and extents

The outer stream directory uses the descriptor and extent grammar of [`catia.md` §3.4](catia.md#34-nested-container-stream-directory), with `phys_off` measured from file offset `0`:

- `ds + 0x0C`: `logical_stream_length` (`u32` BE).
- `ds + 0x50`: `extent_count` (`u32` BE).
- `ds + 0x54`: `extent_count` extent records of 20 bytes each (`phys_off`, `phys_len`, `log_len`, `log_off`, `trailing_word`, all `u32` BE).

Every extent satisfies `phys_off + phys_len <= file_size`, `phys_len > 0`, `log_len == phys_len`, and exact gap-free non-overlapping coverage of `[0, logical_stream_length)` in `log_off` order. A standard descriptor name is the UTF-16LE printable-ASCII run terminated by `00 00 00` immediately before `ds`, excluding an optional leading `u16` LE byte-length cell matching the remaining name bytes plus the 2-byte terminator. A legacy descriptor name lies at `ds + 0x10` with a UTF-16LE terminator and zero fill through `ds + 0x50`.

Extent trailing words are `0x00000000` in the zero directory form or `1..=k` in descriptor-local order in the ordinal directory form. Unrecognized trailing words are retained as `extent_words` metadata and reported as non-canonical.

`cgr/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Logical streams and scene graph

### 2.1 Outer stream roles

| Stream name | Role |
| --- | --- |
| `SceneGraph` | Primary visualization scene graph and graphical representations. |
| `Header` | Container header metadata stream. |
| `CATPropertySets` | Document property sets (`CATSummaryInformation`, `CATUserProperties`, `CATPreview`). |
| `CATPreview` | Optional 4-byte zero prefix (`00 00 00 00`) followed by a JPEG (`FF D8`..`FF D9`) thumbnail. |
| `CATDocumentProperty` | Document property container stream. |

### 2.2 Nested `V5_CFV2` store

When the reconstructed `SceneGraph` logical stream begins with `V5_CFV2\0` and a valid `CATIA_V5 CB0001\0` directory (offsets relative to the start of `SceneGraph`), the stream is a nested `V5_CFV2` store ([`catia.md` §3.2](catia.md#32-inner-v5_cfv2)). Its nested descriptor names and logical lengths are inventoried.

### 2.3 Scene trees

A scene tree begins with `A3 FF`, a `u32` LE length, and the root node at offset `6`, or with `62 00` or `62 FF` and the root node at offset `2`. A long `A3 FF` tree ends with a `00 00 80 3F` (`1.0` `f32` LE) trailer inside its declared length. In a `V5_CFV2` container a tree is the content of a `SceneGraph` or `MainDataStream` logical stream, directly or inside a nested store. In a `V5_CFV3` container a tree is the content of the `Skeleton` logical stream reconstructed from its directory (§2.5); the length after `A3 FF` counts the bytes of the tree after the first two.

A node begins with the marker `04 FD FF`, `04 FF FF` or `0C FF FF`, at most eight bytes after the start of the node. Offsets from the marker:

| Offset | Type | Meaning |
| --- | --- | --- |
| `+3` | `u32` BE | Bounding-sphere presence. |
| `+8` | `f32` LE | Bounding-sphere radius. |
| `+16` | `f32[3]` LE | Bounding-sphere centre. |
| `+28` | `u32` LE | Entity identifier. |
| `+34` | `u8` | `0` hides the node and its descendants, except on a root node carrying `FF FF 00` at `+32..+35`. |
| `+35` | `u8` | `0`: the child count is at `+38`. `1`: the child count follows the first `01 00 FF` or `02 00 FF` after `+38`, and four more bytes precede the first child. |

A child is a lead byte, an opcode, and its content; one `01` byte can precede the lead byte. Opcode `0x62` is a node. Opcodes `0x95` (`3DRep`), `0x93`, `0x73` and `0xA1` store a length byte, or `FF` and a `u32` LE length, then the span body; a long span whose last byte is `FF` has four more bytes. Opcodes `0x64` and `0x78` store `FF`, a signed `u32` LE length whose magnitude counts the bytes from the opcode, then the body.

### 2.4 `3DRep` spans

A representation header starts with a node marker at most ten bytes into the span body. The representation kind is at marker `+32`: `FF FF 02 00 01` and `FF FF 00 00 01` are surface representations, and `FF FF 02 00 00` is a wire representation. Other values have no established layout.

Below, `count` is one byte, or `FF` and a `u32` LE. All coordinates are millimetres in the frame of the representation.

A surface representation stores, in this order:

1. A point table: `count n`, `count m` (`m <= n`), then `00 00 00`, or `01 00 01 k` and `n*k` `f32` values of unknown meaning; then the mode (a byte, or one bit in the packed form of §2.5). Mode `1` stores `n` points as `f32[3]`. Mode `0` stores `ceil(n/4)` control bytes of two bits per point, lowest first, then `count` and that many `f32`. Control `0` reads x, y and z; `1` repeats the previous point; `2` repeats x and y and reads z; `3` repeats x and reads y and z. The point before the first is the origin.
2. Optional shading normals for the first `m` points: `count w`, `w` `u16` LE words, then `ceil(m/2)` code bytes, one nibble per normal, low nibble first. Codes `0..5` take the next two words as signed fractions of `32767`, and the third component is the positive root that completes a unit vector, negated for an odd code; `code / 2` names the omitted axis (x, y, z). Codes `6..11` are the axis `(code - 6) / 2`, negated for an odd code, and take no words. The block is absent when the chain head follows the point table.
3. The chain head: `f32` deflection, `00`, one form byte, `02 0A`, `count` packets.
4. The trim packets of [`catia.md`](catia.md), one per face. A handle is a row of the point table, stored in one byte when `n <= 255`, two when `n <= 65535`, and three otherwise, big-endian.
5. One eight-byte record per packet: a flag byte, `04 04 FF`, then alpha, red, green, blue.
6. One or more trailing blocks separated by `10 <14|24> 04 FF FF 00 00 00`. Each block begins with `01`, a kind byte and `count`. Kinds `00`, `01` and `02` store edges: each edge is `02`, `count`, and that many handles, or `03`, `count`, `01`, and that many `f32[3]` points. Kind `06` stores vertex point rows, each `05 08 01` and `f32[3]`, which repeat points from the point table. The final separator is followed by `00`, or by `FF` and a `u32` LE value (exact-surface reference offset or length).

A surface representation of kind `FF FF 00 00 01` (unpacked containers only) stores the same point table with `m = 0`, no shading-normal block, the chain head and trim packets, and one eight-byte record per packet (`flag 04 04 FF alpha red green blue` for an explicit colour, or `flag 04 04 F8 FF 00 00 00` for no explicit colour). It has no trailing edge blocks and ends with `00`, or with `FF` and a `u32` LE value.

A wire representation stores an `f32` deflection (`>= 0`), `00`, a section count (`2` or `3`), and then:

1. When the section count is `3`: `01 03`, `count` point rows of `05 05 01` and `f32[3]`, and `00 04 04 F9 FF 00 00 00`.
2. `01 04`, `count` point rows of `05 08 01` and `f32[3]`, and `00 04 04 F8 FF 00 00 00`.
3. `02 08`, `count` edges, and each edge as `03`, `count`, `01`, and that many `f32[3]` points.
4. One eight-byte attribute record per edge (`00 ... FF ...`, byte `+0` is `00` and byte `+3` is `FF`).
5. A one-byte trailer, or `FF` and a `u32` LE value.

A wire representation reads no bits from the packed index stream of §2.5.

### 2.5 `V5_CFV3` directory and packed indices

A `V5_CFV3` container begins with the 8-byte signature `V5_CFV3\0`, `directory_offset: u32 BE` at `0x08` and `directory_length: u32 BE` at `0x0C`. Its directory ends with `CB__END` and catalogues named logical streams (`Skeleton`, `SurfacicReps`, `MainDataStream`, `V4V5_FDT`). Logical streams can be split across interleaved physical extents. Each named descriptor ends with:

- `name_length: u32 BE` and the UTF-16BE ASCII NUL-terminated stream name of `name_length` bytes;
- `payload_length: u32 BE` (`34 + 20 * extent_count`) and `stream_id: u32 BE`;
- `00 02 00 00 00 02`, `logical_length: u32 BE`, `0: u32 BE`, a `u64` BE timestamp and `extent_count: u32 BE`;
- `extent_count` 20-byte big-endian extent records (`phys_off`, `phys_len`, `log_len`, `log_off`, `trailing_word`), covering `[0, logical_length)` with no gaps and no overlaps inside `[0, directory_offset)`;
- a 4-byte trailing field.

The `Skeleton` stream holds the scene tree (§2.3). A `V5_CFV3` surface representation stores its indices in a bit stream of `u32` LE words, lowest bit first. One stream runs through all representations of the container, in stream order: bits that one representation does not use belong to the next. When fewer bits are left than a value needs, the next word is read from the current reading position, between the bytes of the other structures.

A value has `w` bits, where `w` is the number of binary digits of the point count `n` of its table. The structures of §2.4 change as follows:

- The mode of the point table is one bit of the stream, not a byte.
- A trim packet stores `01`, its kind byte, its primitive counts, `FF`, the `u32` LE handle count `h` and the optional face normal as bytes. The strip and fan lengths and then the `h` handles are values of the stream. The packet stores no length lane and no handle lane.
- The handles of an `02` edge in any trailing block of kind `00`, `01` or `02` are values of the stream.

A trailing block of kind `06` and the trailing `00` or `FF u32 LE` terminator read no bits from the stream. A packed representation that is not read to the exact end of its span leaves the position in the stream unknown. The stream rule for the other representation kinds is not established ([`3dxml-open-items.md`](3dxml-open-items.md)).

### 2.6 Exact surface data

`SurfacicReps` streams, and nodes that begin with `A5 D4 68 53` after an edge section, hold exact surfaces. They are not part of the tessellation.

### 2.7 Embedded `.3dxml` relation

Inside `.3dxml` ZIP packages ([`3dxml.md`](3dxml.md)), binary representation members are read by their `V5_CFV2` or `V5_CFV3` magic. `format="UVR"` members are `V5_CFV3` containers.

## 3. Metadata, previews, and storage properties

- **`CATPropertySets`:** Opens with a 3-byte byte-order marker (`01 01 00` LE or `00 00 01` BE) and `set_count: u32`. Set layouts and typed values (`2`, `3`, `4`, `7`, `12`, `13`, `14`) match [`catia.md` §3.3](catia.md#33-finjpl-segments). `CATSummaryInformation` extracts `LastSaveVersion`, `FirstStreamed`, `MinimalVersionToRead`, `CATBuildLevel`, `Author`, and `OMBDocument_0001`. `CATUserProperties` extracts type-`14` key/value pairs. Identical repeated summaries collapse to one; conflicting summaries are dropped with `cgr/metadata.unreadable`. ASCII control characters are stripped with `cgr/metadata.header-controls-omitted`.
- **`CATPreview`:** Strips a leading `00 00 00 00` prefix when present and validates a complete JPEG stream (`FF D8` through `FF D9`) to extract pixel width, height, and component count from its start-of-frame marker. Bytes behind the prefix that are no complete JPEG stream are reported by `cgr/metadata.preview-unreadable`.
- **`FINJPL  ` segments and `CATStorageProperty`:** Scans the outer body `[body_start, directory_offset)` for `FINJPL  ` markers, big-endian type words (`Storage`, `ProjectFlags`, `Other`), and optional primary names ([`catia.md` §3.3](catia.md#33-finjpl-segments)). Unique save-time document names ending in `.CATPart`, `.CATProduct`, `.CATShape`, or `.cgr` populate `document_name`; non-null external targets are counted as external document references.
