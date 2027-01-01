<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Universal 3D and 3D PDF `.u3d` and `.pdf` format specification

## 1. Containers

Universal 3D (U3D, ECMA-363 4th Edition) data appears in two container forms:

1. **Standalone U3D stream (`.u3d`).** A binary stream that opens at byte 0 with the 4-byte little-endian File Header Block type `0x00443355` (ASCII `U3D\0`, bytes `55 33 44 00`).
2. **3D PDF document (`.pdf`).** A PDF container (ISO 32000-1 / ISO 32000-2) opening with `%PDF-M.m` within the first 1,024 bytes and carrying one or more embedded U3D streams.

### 1.1 Embedded U3D streams in 3D PDF

A 3D PDF embeds a U3D stream in one of two PDF stream structures:

- **3D stream annotation:** A PDF indirect stream object whose top-level stream dictionary specifies `/Subtype /U3D` (typically paired with `/Type /3D`). The stream body is stored uncompressed or with a `/Filter` chain (§1.3).
- **RichMedia / embedded file stream:** A PDF indirect stream object stored uncompressed or with a `/Filter` chain (§1.3), whose decoded payload opens with a valid ECMA-363 File Header Block (`U3D\0`).

PDF files that contain neither a `/Subtype /U3D` stream nor an embedded stream opening with a valid U3D File Header Block (including ordinary 2D PDFs and PRC-only 3D PDFs with `/Subtype /PRC`) are outside the U3D format.

### 1.2 3D PDF annotations, views, and occurrence identity

Alongside `/Subtype /U3D` streams, 3D PDF containers carry ISO 32000-1 §13.6 indirect dictionaries:

- **3D annotations (`/Subtype /3D`):** Reference a 3D stream via `/3DD N G R`, optional activation settings via `/3DA`, a default view via `/3DV N G R`, and a view array via `/3DVA [ N G R ... ]`.
- **3D views (`/Type /3DView`):** Carry display names (`/XN`, `/IN`), camera-to-world basis and eye position (`/C2W`), center of orbit (`/CO`), projection (`/P`, perspective `/FOV` or orthographic `/OS`), node overrides (`/NA` referencing `/Type /3DNode` dictionaries with `/N`, `/V`, `/O`, `/M`), and cross-sections (`/SA` referencing `/Type /3DCrossSection` dictionaries with `/C`, `/O`, `/PO`, `/IV`).
- **Graphic callouts:** Markup annotations (`/FreeText`, `/Text`, `/Callout`, `/Markup`, `/Highlight`) may reference `/3DV` and `/3DNode`, but remain graphic-only and never establish semantic PMI requirements.

Stream, annotation, view, node, and cross-section identity follows owning PDF object numbers `(obj, gen)` and indirect references resolved over the document object index regardless of object order. Missing or failed targets are reported explicitly without substituting another readable stream or view. In mixed containers, non-U3D 3D payloads (such as `/Subtype /PRC` or other `/Type /3D` subtypes) are recorded separately from U3D streams.

When comparing a selected 3D PDF view against an external product assembly (such as a STEP AP242 delivery), association requires explicit persistent-ID mappings. Matching filenames, part labels, camera display names, callout text, or spatial proximity never establish or reattach an occurrence association. Exact geometry, semantic PMI, and occurrence association losses are tracked separately. The U3D codec is currently decode-only and refuses unsupported lossless write requests.

### 1.3 PDF container

- Objects are located with cross-reference tables, cross-reference streams, hybrid `/XRefStm` files, `/Prev` update chains, and `/Type /ObjStm` object streams. If the cross-reference data is missing or damaged, the objects are found by a scan of the file, and the decode reports the loss `pdf.xref-rebuilt`.
- The stream filters are `FlateDecode`, `LZWDecode`, `ASCIIHexDecode`, `ASCII85Decode`, `RunLengthDecode`, and `Crypt`, with TIFF and PNG predictors. A U3D stream with a different filter is not read.
- A document encrypted by the standard security handler is read if the empty user password opens it (RC4 or AES). A document that requires a password is not read.
- Embedded files that are not 3D models are not decoded. `inspect` lists them, and the decode reports the loss `pdf.attachment-not-decoded` with the name and kind of each one.
- The stream payload ends at the file size that its U3D header declares.

## 2. U3D binary framing

All fixed-width integer and IEEE-754 floating-point fields in ECMA-363 are little-endian. Strings are encoded as a `u16` byte length followed by raw character bytes with no null terminator (`character_encoding = 106` denotes UTF-8).

### 2.1 Block structure

A U3D stream is a sequence of 4-byte-aligned blocks (ECMA-363 §9.2):

| Offset | Type | Field | Meaning |
| --- | --- | --- | --- |
| 0 | `u32` | `block_type` | Block type identifier. |
| 4 | `u32` | `data_size` | Unpadded byte length of the Data section. |
| 8 | `u32` | `meta_data_size` | Unpadded byte length of the Meta Data section. |
| 12 | `[u8; data_size]` | `data` | Block payload, padded with 0–3 zero bytes to a 4-byte boundary. |
| `12 + align4(data_size)` | `[u8; meta_data_size]` | `meta_data` | Optional key-value metadata, padded with 0–3 zero bytes to a 4-byte boundary. |

### 2.2 File Header Block (`0x00443355`)

| Offset in Data | Type | Field | Meaning |
| --- | --- | --- | --- |
| 0 | `i16` | `major_version` | Format major version (`0` in ECMA-363 1st–4th editions). |
| 2 | `i16` | `minor_version` | Format minor version (`0` in ECMA-363 1st–4th editions). |
| 4 | `u32` | `profile_identifier` | Bit flags: `0x02` Extensible, `0x04` No Compression, `0x08` Defined Units. |
| 8 | `u32` | `declaration_size` | Byte length of the declaration section including the File Header Block. |
| 12 | `u64` | `file_size` | Total byte length of the U3D stream. |
| 20 | `u32` | `character_encoding` | MIBenum encoding (`106` = UTF-8). |
| 24 | `f64` | `units_scaling_factor` | Present when `(profile_identifier & 0x08) != 0` and `data_size >= 32`; meters per U3D coordinate unit. |

### 2.3 Key-Value Meta Data section

When `meta_data_size > 0`, the Meta Data section starts with `pair_count: u32` followed by `pair_count` records:

- `attributes: u32` — bit 0 (`0x01`) clear indicates a string value; bit 0 set indicates a binary value.
- `key: String` — `u16` length + UTF-8 bytes.
- If string: `value: String` (`u16` length + UTF-8 bytes).
- If binary: `binary_size: u32` + `binary_size` raw bytes.

## 3. Block inventory and modifier chains

| Block type | Name | Role |
| --- | --- | --- |
| `0x00443355` | File Header | Stream header, profile flags, optional units scaling factor, file metadata. |
| `0xFFFFFF12` | File Reference | External U3D file reference. |
| `0xFFFFFF14` | Modifier Chain | Wrapper containing a chain header (name, type, optional bounding sphere/AABB, 4-byte alignment, modifier count) followed by nested declaration/modifier blocks. |
| `0xFFFFFF15` | Priority Update | Streaming priority threshold update. |
| `0xFFFFFF16` | New Object Type | Extension block type declaration (`0x00000100`..=`0x00FFFFFF`). |
| `0xFFFFFF21` | Group Node | Scene graph group node with parent links and 4x4 row-vector transforms. |
| `0xFFFFFF22` | Model Node | Scene graph model instance referencing a geometry resource and visibility mask. |
| `0xFFFFFF23` | Light Node | Scene graph light instance referencing a Light Resource. |
| `0xFFFFFF24` | View Node | Scene graph camera instance referencing a View Resource. |
| `0xFFFFFF31` | CLOD Mesh Declaration | Mesh max counts, shading descriptions, CLOD resolution bounds, quantization parameters, and skeleton bone count. |
| `0xFFFFFF36` | Point Set Declaration | Point cloud counts, optional normal counts, shading descriptions, and inverse quantization metadata. |
| `0xFFFFFF37` | Line Set Declaration | Line set counts, optional normal counts, shading descriptions, and inverse quantization metadata. |
| `0xFFFFFF3B` | CLOD Base Mesh Continuation | Base positions, normals, diffuse colors, texture coordinates (UV channel 0), face corner indices, and per-face `shading_id`s (raw `u32` in No Compression mode; ECMA-363 §9.10 adaptive arithmetic-coded otherwise). |
| `0xFFFFFF3C` | CLOD Progressive Mesh Continuation | Vertex-split progressive mesh refinement blocks (split position index, dequantized position delta, normal additions, new faces, updated face corners, and UV channel 0 diffs). |
| `0xFFFFFF3E` | Point Set Continuation | Point set geometry continuation block (uncompressed or arithmetic-coded predicted positions/normals/shading IDs), lowered to CADIR `PointCloud`. |
| `0xFFFFFF3F` | Line Set Continuation | Line set geometry continuation block (uncompressed or arithmetic-coded predicted endpoints/segments), lowered to CADIR wire `Body` (`Edge` + `LineCurve`). |
| `0xFFFFFF41`–`0xFFFFFF44`, `0xFFFFFF46` | Modifier Blocks | 2D Glyph, Subdivision, Animation, Bone Weight, and CLOD modifiers (reported as unsupported modifiers). |
| `0xFFFFFF45` | Shading Modifier | Per-`shading_id` shader list mapping attached to a modifier chain for binding materials to whole meshes or per-face `TessellationTriangleGroup` partitions. |
| `0xFFFFFF51`–`0xFFFFFF52`, `0xFFFFFF56` | Light, View, Motion Resources | Light, View, and Motion resource blocks. |
| `0xFFFFFF53` | Lit Texture Shader | Shader attributes, alpha test/blend settings, shader channels, material reference, and texture layer references lowered onto CADIR `Appearance::textures` when backed by embedded PNG/JPEG assets. |
| `0xFFFFFF54` | Material Resource | Ambient, diffuse, specular, emissive RGB triples, reflectivity, and opacity lowered to CADIR `Appearance` records. A value outside 0 to 1 is moved to the range and reported (`u3d/material.value-clamped`). |
| `0xFFFFFF55` | Texture Declaration | ECMA-363 §9.8.5 texture metadata (name, dimensions, image type, continuation descriptors with compression code `1`=24-bit JPEG, `2`=PNG, `3`=8-bit JPEG, `4`=TIFF, channel masks, byte count, and external URL flag). |
| `0xFFFFFF5C` | Texture Continuation | ECMA-363 §9.8.6 embedded image payload bytes validated by magic signature and stored as CADIR `Asset` records (external URLs, TIFF, missing continuations, and corrupt signatures emit `u3d/shading.resources-pending`). |

### 3.1 Node transform convention

ECMA-363 §9.5.1 stores each parent transform as 16 `f32` values `m[0..16]` in row-vector convention (`v' = v * M`), placing translation in `m[12..15]` and `1.0` in `m[15]`. Converting to CADIR's column-vector affine matrix transposes the upper-left 3x3 block and scales `m[12..15]` by `units_scaling_factor * 1000.0` (millimeters per U3D unit).

### 3.2 Adaptive arithmetic bitstream (§9.10)

Compressed continuation blocks (`!PROFILE_NO_COMPRESSION`) decode through a bounded 16-bit adaptive arithmetic coder over bit-reversed 32-bit little-endian words (`u32::reverse_bits`):

- Interval registers `high`, `low`, and `code` operate over `0x0000..=0xFFFF` with `HALF = 0x8000`, `QUARTER = 0x4000`, and `NOT_THREE_QUARTER = 0x3FFF` for E1/E2/E3 (underflow) renormalization.
- Context IDs `>= 0x0400` (`STATIC_FULL + N`) read raw `N`-bit unsigned values.
- Dynamic contexts `< 0x0400` maintain adaptive symbol histograms initialized with escape symbol `0` (count `1`). Unseen values emit escape `0` followed by a uniform 4-byte symbol value, then insert the value. When cumulative frequency reaches `0x1FFF`, all counts halve while remaining `>= 1`.
- Bounds enforce maximum context count, symbol count, EOF zero-flush bits, and a per-continuation `WorkBudget`.
