<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# PRC and 3D PDF `.prc` and `.pdf` format specification

## 1. Containers

Product Representation Compact (PRC, ISO 14739-1) data appears in two container forms:

1. **Standalone PRC stream (`.prc`).** A binary stream that opens at byte 0 with the 3-byte ASCII signature `PRC` (`50 52 43`).
2. **3D PDF document (`.pdf`).** A PDF container (ISO 32000-1 / ISO 32000-2) opening with `%PDF-M.m` within the first 1,024 bytes and carrying one or more embedded PRC streams.

### 1.1 Embedded PRC streams in 3D PDF

A 3D PDF embeds a PRC stream in one of two PDF stream structures:

- **3D stream annotation:** A PDF indirect stream object whose top-level stream dictionary specifies `/Subtype /PRC` (typically paired with `/Type /3D`). The stream body is either stored uncompressed (no `/Filter` or an empty `/Filter []`) or compressed with a single `/Filter /FlateDecode` (or `/Filter [/FlateDecode]`) zlib stream.
- **RichMedia / embedded file stream:** A PDF indirect stream object referenced by a `/Type /Filespec` entry (`/EF << /F N G R >>`), stored uncompressed or with `/Filter /FlateDecode`, whose decoded payload begins with a valid ISO 14739-1 PRC global `FileHeader`.

PDF files that contain neither a `/Subtype /PRC` stream nor an embedded stream opening with a valid PRC header (including 2D PDFs and U3D-only 3D PDFs with `/Subtype /U3D`) are outside the PRC format.

### 1.2 3D PDF annotations, views, and occurrence identity

Alongside `/Subtype /PRC` streams, 3D PDF containers carry ISO 32000-1 §13.6 indirect dictionaries:

- **3D annotations (`/Subtype /3D`):** Reference a 3D stream via `/3DD N G R`, optional activation settings via `/3DA`, a default view via `/3DV N G R`, and a view array via `/3DVA [ N G R ... ]`.
- **3D views (`/Type /3DView`):** Carry display names (`/XN`, `/IN`), camera-to-world basis and eye position (`/C2W`), center of orbit (`/CO`), projection (`/P`, perspective `/FOV` or orthographic `/OS`), node overrides (`/NA` referencing `/Type /3DNode` dictionaries with `/N`, `/V`, `/O`, `/M`), and cross-sections (`/SA` referencing `/Type /3DCrossSection` dictionaries with `/C`, `/O`, `/PO`, `/IV`).
- **Graphic callouts:** Markup annotations (`/FreeText`, `/Text`, `/Callout`, `/Markup`, `/Highlight`) may reference `/3DV` and `/3DNode`, but remain graphic-only and never establish semantic PMI requirements.

Stream, annotation, view, node, and cross-section identity follows owning PDF object numbers `(obj, gen)` and indirect references resolved over the document object index regardless of object order. Missing or failed targets are reported explicitly without substituting another readable stream or view. In mixed containers, non-PRC 3D payloads (such as `/Subtype /U3D` or other `/Type /3D` subtypes) are recorded separately from PRC streams.

When comparing a selected 3D PDF view against an external product assembly (such as a STEP AP242 delivery), association requires explicit persistent-ID mappings. Matching filenames, part labels, camera display names, callout text, or spatial proximity never establish or reattach an occurrence association. Exact geometry, semantic PMI, and occurrence association losses are tracked separately. The PRC codec is currently decode-only and refuses unsupported lossless write requests.

## 2. PRC binary framing

All fixed-width header fields in ISO 14739-1 are little-endian unsigned integers.

### 2.1 Global `FileHeader`

| Offset / order | Type | Field | Meaning |
| --- | --- | --- | --- |
| 0 | `[u8; 3]` | `signature` | ASCII `PRC` (`50 52 43`). |
| 3 | `u32` | `minimal_version_for_read` | Minimum ISO 14739-1 reader version required (`> 0`). |
| 7 | `u32` | `authoring_version` | ISO 14739-1 version written (`>= minimal_version_for_read`, for example `8137`, `10001`, `15083`). |
| 11 | `[u32; 4]` | `file_structure_uuid` | 128-bit unique identifier of the model file. |
| 27 | `[u32; 4]` | `application_uuid` | 128-bit authoring application identifier (all zeros when unregistered). |
| 43 | `u32` | `number_of_file_structures` | Count of `FileStructureInformation` records (`>= 1`). |

Immediately following `number_of_file_structures`, `number_of_file_structures` variable-length `FileStructureInformation` records appear:

- `uuid`: `[u32; 4]` — unique identifier of the `FileStructure`.
- `reserved`: `u32` — reserved field (`0`).
- `number_of_offsets`: `u32` — count of section byte offsets (6 for standard ISO 14739-1 structures).
- `offsets`: `[u32; number_of_offsets]` — byte offsets from byte 0 of the PRC stream to each section.

The global header ends with:

- `model_file_offset`: `u32` — byte offset from byte 0 to the compressed `ModelFileData` section.
- `file_size`: `u32` — total byte length of the PRC stream.
- `number_of_uncompressed_files`: `u32` — count of auxiliary uncompressed file blocks.
- Repeated `number_of_uncompressed_files` times: `size: u32` followed by `size` raw bytes.

### 2.2 `FileStructure` sections

Each `FileStructure` consists of six ordered sections addressed by its `offsets` array:

| Index | Section | Storage | Entity type ID | Content |
| --- | --- | --- | --- | --- |
| 0 | `FileStructureHeader` | Uncompressed | — | Local header with `PRC` signature, versions, UUIDs, and per-structure uncompressed file blocks. |
| 1 | `FileStructureGlobals` | Zlib bitstream | `303` | Units, colors, materials, line styles, coordinate systems, and global settings. |
| 2 | `FileStructureTree` | Zlib bitstream | `304` | Product occurrence hierarchy, part definitions, representation items, and markup/PMI references. |
| 3 | `FileStructureTessellation` | Zlib bitstream | `305` | Triangle, strip, wire, and markup display tessellations. |
| 4 | `FileStructureGeometry` | Zlib bitstream | `306` | Exact B-rep topology bodies, shells, faces, loops, edges, vertices, surfaces, and curves. |
| 5 | `FileStructureExtraGeometry` | Zlib bitstream | `307` | Supplemental geometry and compressed geometry context records. |

Each `FileStructureHeader` (section 0) repeats the 47-byte fixed header prefix (`PRC`, `minimal_version_for_read`, `authoring_version`, `file_structure_uuid`, `application_uuid`, `number_of_uncompressed_files`) followed by its uncompressed file blocks.

### 2.3 `ModelFileData` section

The `ModelFileData` section begins at `model_file_offset` and extends to `file_size`. It is a zlib-compressed MSB-first PRC bitstream carrying:

1. `number_of_schema_entries` (PRC variable-length unsigned integer).
2. Schema description records when `number_of_schema_entries > 0`.
3. `PRC_TYPE_ASM_ModelFile` (`301`) entity record:
   - Attribute array (`number_of_attributes`, each beginning with `PRC_TYPE_MISC_Attribute` = `201`, title, and typed single-attribute pairs; `__PRC_RESERVED_ATTRIBUTE_PRCInternalVersion` stores the integer internal authoring version).
   - Model name string (`same_as_current` bit followed by length-prefixed UTF-8 bytes when clear).
   - CAD identifiers, unit flag, model unit scalar, and root `FileStructure` product occurrence references.

## 3. PRC bitstream primitive encodings

Compressed PRC sections store fields packed MSB-first in big-endian bit order within each byte:

- **Boolean / bit:** 1 bit (`0` = false, `1` = true).
- **Byte:** 8 consecutive bits, MSB first.
- **Unsigned 32-bit integer:** Repeated `(continue_bit, byte)` groups in little-endian byte order (`shift = 0, 8, 16, 24`) terminated by a `0` bit (`0` encodes as a single `0` bit).
- **Signed 32-bit integer:** Same `(continue_bit, byte)` groups, sign-extended from bit 7 of the final byte.
- **String:** 1-bit presence flag (`0` = empty string; `1` followed by unsigned byte length and raw UTF-8 bytes).
