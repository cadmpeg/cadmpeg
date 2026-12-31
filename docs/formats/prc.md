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
| 1 | `FileStructureGlobals` | Zlib bitstream | `303` | Referenced file structures, tessellation parameters, unit scale, RGB color table, materials (`14`), styles (`15`), and 3D transforms (`204`, `205`). |
| 2 | `FileStructureTree` | Zlib bitstream | `304` | Product occurrence hierarchy (`302`), part definitions (`308`), and representation items (`231`–`235`). |
| 3 | `FileStructureTessellation` | Zlib bitstream | `305` | Triangulated display meshes (`172`, face groups `176` with triangle lists, strips, and fans) and wireframe polylines (`173`). |
| 4 | `FileStructureGeometry` | Zlib bitstream | `306` | Exact B-rep topology contexts (`140`), bodies (`143`–`151`, `141`–`152`), analytic & NURBS surfaces (`101`, `102`, `103`, `109`, `112`, `113`), 3D curves (`17`, `18`, `21`, `25`, `27`), and 2D UV pcurves; compressed B-rep (`142`) and unsupported entities emit `prc/geometry.decode-pending`. |
| 5 | `FileStructureExtraGeometry` | Zlib bitstream | `307` | Supplemental geometry records (non-empty `307` sections report `prc/geometry.decode-pending`). |

Each `FileStructureHeader` (section 0) repeats the 47-byte fixed header prefix (`PRC`, `minimal_version_for_read`, `authoring_version`, `file_structure_uuid`, `application_uuid`, `number_of_uncompressed_files`) followed by its uncompressed file blocks.

### 2.3 `ModelFileData` section

The `ModelFileData` section begins at `model_file_offset` and extends to `file_size`. It is a zlib-compressed MSB-first PRC bitstream carrying:

1. `number_of_schema_entries` (PRC variable-length unsigned integer).
2. Schema delta records when `number_of_schema_entries > 0`: each record stores `(entity_type: u32, token_count: u32, tokens: [u32; token_count])` and is skipped cleanly before reading entity `301`.
3. `PRC_TYPE_ASM_ModelFile` (`301`) entity record:
   - Attribute array (`number_of_attributes`, each beginning with `PRC_TYPE_MISC_Attribute` = `201`, title, and typed single-attribute pairs: `1` = signed integer, `2` = compressed IEEE-754 double, `3` = unsigned integer, `4` = string; `__PRC_RESERVED_ATTRIBUTE_PRCInternalVersion` stores the integer internal authoring version).
   - Model name string (`same_as_current` bit followed by length-prefixed UTF-8 bytes when clear).
   - Optional tail when remaining bits are not zero-alignment padding: `unit_from_CAD_file` (`bool`), `unit` scalar (`mm_per_unit`, positive finite compressed IEEE-754 double), and root `FileStructure` product occurrence references (`file_structure_uuid`, `occurrence_index`).

### 2.4 `FileStructureGlobals` (`303`), `FileStructureTree` (`304`), `FileStructureTessellation` (`305`), and `FileStructureGeometry` (`306`)

- **`FileStructureGlobals` (`303`):** Begins with `number_of_schema_entries` (skipped when non-zero) and entity tag `303`. An empty section ends immediately after `303`. Otherwise it encodes referenced file-structure UUIDs, optional tessellation parameters (`chord_height_ratio`, `angle_degree`), optional unit flag and `mm_per_unit` scalar, RGB color table (`[0.0, 1.0]`), `PRC_TYPE_GRAPH_Material` (`14`) records (`name`, `ambient`, `diffuse`, `emissive`, `specular`, `shininess`, `transparency`), `PRC_TYPE_GRAPH_Style` (`15`) records (color or material index, optional `line_width`, optional `transparency`), and optional tagged 3D transforms:
  - `PRC_TYPE_MISC_CartesianTransformation3d` (`204`): `behaviour`, `origin`, `x_axis`, `y_axis`, `scale`.
  - `PRC_TYPE_MISC_GeneralTransformation3d` (`205`): 12 compressed IEEE-754 doubles forming the row-major 3x4 affine matrix.
- **`FileStructureTree` (`304`):** Opens with entity tag `304`, followed (when non-empty) by an entity count and tagged records:
  - `PRC_TYPE_ASM_PartDefinition` (`308`): optional name, persistent identifier, and representation item index list.
  - `PRC_TYPE_ASM_ProductOccurrence` (`302`): optional name, persistent identifier, optional `part_index`, optional `prototype_index`, location mode (`0` = none, `1` = inline tagged transform, `2` = index into globals transform table), `son_occurrence_indices`, and optional visibility flag.
  - Representation items (`name`, optional `style_index`, optional `visible`): `PRC_TYPE_RI_Set` (`231`, child RI indices with cycle detection), `PRC_TYPE_RI_BrepModel` (`232`, optional `index_tessellation`), `PRC_TYPE_RI_PolyBrepModel` (`233`, `index_tessellation`), `PRC_TYPE_RI_PolyWire` (`234`, `index_tessellation`), and `PRC_TYPE_RI_PointSet` (`235`, 3D point list).
  - Unknown entity tags halt tree decoding for that section and trigger `prc/tree.decode-pending`. Cleanly decoded sections (including empty `304`) suppress `prc/tree.decode-pending`.
- **`FileStructureTessellation` (`305`):** Opens with entity tag `305`, followed (when non-empty) by an entry count and tagged records:
  - `PRC_TYPE_TESS_3D` (`172`): optional name, optional chordal deflection, coordinate array, unit normal array, and `PRC_TYPE_TESS_Face` (`176`) face groups carrying an optional `style_index` and primitive mode (`0` = indexed triangle list, `1` = triangle strips, `2` = triangle fans), each with optional normal indices.
  - `PRC_TYPE_TESS_3DWire` (`173`): optional name and array of 3D polylines.
  - Unknown tessellation or face tags halt decoding for that section and trigger `prc/tessellation.decode-pending`. Cleanly decoded sections (including empty `305`) suppress `prc/tessellation.decode-pending`.

- **`FileStructureGeometry` (`306`):** Opens with entity tag `306` (or `number_of_schema_entries` followed by schema delta records and `306`). An empty section ends immediately after `306`. Otherwise it stores `PRC_TYPE_TOPO_Context` (`140`: `behaviour`, `granularity`, `tolerance`, optional `smallest_face_thickness`, `scale`, `bodies[]`) containing:
  - `PRC_TYPE_TOPO_BrepData` (`143`) → `Connex` (`144`) → `Shell` (`145`, `shell_is_closed`) → `Face` (`146`, `base_surface`, optional trim domain, `orientation_surface_with_shell`, optional `outer_loop_index`, `loops[]`) → `Loop` (`147`, `orientation_with_surface`, `co_edges[]`) → `CoEdge` (`148`, `edge`, optional `uv_curve`, `orientation_with_loop`, `orientation_uv_with_loop`) → `Edge` (`149`, optional `curve_3d`, optional `vertex_start`/`vertex_end`, optional `tolerance`) → `UniqueVertex` (`150`) / `MultipleVertex` (`151`).
  - `PRC_TYPE_TOPO_SingleWireBody` (`141`) → `WireEdge` (`152`, `curve_3d`, optional `trim_interval`).
  - Analytic and NURBS surfaces (base UV domain + optional `CartesianTransformation3d` / `GeneralTransformation3d` + parameters): `Plane` (`109`), `Cylinder` (`103`), `Cone` (`102`), `Sphere` (`112`), `Torus` (`113`), and `NURBS` (`101`, polynomial or rational).
  - 3D curves (parameter interval + optional transform + parameters): `Line` (`25`), `Circle` (`18`), `Ellipse` (`21`), `NURBS` (`17`), and `PolyLine` (`27`); 2D UV pcurve forms support `Line`, `Circle`, `NURBS`, and `PolyLine`.
  - When lowering into neutral `cadmpeg-ir`, coordinates, radii, and curve/plane UV lengths are scaled by `mm_per_unit * context.scale`. Closed shells lower to `BodyKind::Solid`, open shells to `BodyKind::Sheet`, and `SingleWireBody` records to `BodyKind::Wire`, bound to owning `PartDefinition` records via `RI_BrepModel` (`232`) references (with a synthesized root part when standalone geometry carries no `RI_BrepModel` link). Shared vertices and edges are deduplicated and `Coedge::radial_next` rings are linked into involutive twins on manifold edges. Missing UV pcurves fall back to analytic projection onto planes, cylinders, cones, spheres, and tori where exact. `prc/geometry.decode-pending` is suppressed only when all `306` bodies decode and lower cleanly and `307` is empty; compressed B-rep (`PRC_TYPE_TOPO_BrepDataCompress` = `142`), unsupported surface/curve tags, and non-empty `FileStructureExtraGeometry` (`307`) continue to emit `prc/geometry.decode-pending`.

When lowering into neutral `cadmpeg-ir` (canonical unit: millimetres), vertex positions, polyline points, point-cloud positions, chordal deflections, and occurrence translation columns are scaled by the resolved `mm_per_unit` scalar (`ModelFileData.unit_mm`, falling back to `FileStructureGlobals.unit_mm`, defaulting to `1.0`). Uniform strip meshes without conflicting normals lower directly to `TessellationMesh::Strips` / `ShadedStrips`; mixed or corner-indexed meshes expand strips and fans to indexed lists (`List` / `CornerShadedList`). Face groups become `TessellationTriangleGroup` partitions with `AppearanceTarget::TriangleGroup` bindings.

## 3. PRC bitstream primitive encodings

Compressed PRC sections store fields packed MSB-first in big-endian bit order within each byte:

- **Boolean / bit:** 1 bit (`0` = false, `1` = true).
- **Byte:** 8 consecutive bits, MSB first.
- **Unsigned 32-bit integer:** Repeated `(continue_bit, byte)` groups in little-endian byte order (`shift = 0, 8, 16, 24`) terminated by a `0` bit (`0` encodes as a single `0` bit).
- **Signed 32-bit integer:** Same `(continue_bit, byte)` groups, sign-extended from bit 7 of the final byte.
- **String:** 1-bit presence flag (`0` = empty string; `1` followed by unsigned byte length and raw UTF-8 bytes).
- **Compressed IEEE-754 double:** Prefix-coded finite double backed by a bounded history dictionary:
  - `0` → `0.0`
  - `1 0 0` → `+1.0`
  - `1 0 1` → `-1.0`
  - `1 1 0 0` → dictionary repeat (`u32` index into history table)
  - `1 1 0 1` → full 64-bit IEEE-754 big-endian double (appended to history)
  - `1 1 1 0` → byte-difference mantissa/exponent patch against most recent history value (`u8` bitmask + changed BE bytes, appended to history)
  - `1 1 1 1` → byte-difference mantissa/exponent patch against indexed history value (`u32` base index + `u8` bitmask + changed BE bytes, appended to history)
  - Non-finite values (`NaN`, `±Inf`) and out-of-range dictionary indices are rejected.
