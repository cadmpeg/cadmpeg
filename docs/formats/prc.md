<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# PRC and 3D PDF `.prc` and `.pdf` format specification

## 1. Containers

Product Representation Compact (PRC, ISO 14739-1) data appears in two container forms:

1. **Standalone PRC stream (`.prc`).** A binary stream that opens at byte 0 with the 3-byte ASCII signature `PRC` (`50 52 43`).
2. **3D PDF document (`.pdf`).** A PDF container (ISO 32000-1 / ISO 32000-2) opening with `%PDF-M.m` within the first 1,024 bytes and carrying one or more embedded PRC streams.

### 1.1 Embedded PRC streams in 3D PDF

A 3D PDF embeds a PRC stream in one of two PDF stream structures:

- **3D stream annotation:** A PDF indirect stream object whose top-level stream dictionary specifies `/Subtype /PRC` (typically paired with `/Type /3D`). The stream body is stored uncompressed or with a `/Filter` chain (§1.3).
- **RichMedia / embedded file stream:** A PDF indirect stream object referenced by a `/Type /Filespec` entry (`/EF << /F N G R >>`), stored uncompressed or with a `/Filter` chain (§1.3), whose decoded payload begins with a valid ISO 14739-1 PRC global `FileHeader`.

PDF files that contain neither a `/Subtype /PRC` stream nor an embedded stream opening with a valid PRC header (including 2D PDFs and U3D-only 3D PDFs with `/Subtype /U3D`) are outside the PRC format.

### 1.2 3D PDF annotations, views, and occurrence identity

Alongside `/Subtype /PRC` streams, 3D PDF containers carry ISO 32000-1 §13.6 indirect dictionaries:

- **3D annotations (`/Subtype /3D`):** Reference a 3D stream via `/3DD N G R`, optional activation settings via `/3DA`, a default view via `/3DV N G R`, and a view array via `/3DVA [ N G R ... ]`.
- **3D views (`/Type /3DView`):** Carry display names (`/XN`, `/IN`), camera-to-world basis and eye position (`/C2W`), center of orbit (`/CO`), projection (`/P`, perspective `/FOV` or orthographic `/OS`), node overrides (`/NA` referencing `/Type /3DNode` dictionaries with `/N`, `/V`, `/O`, `/M`), and cross-sections (`/SA` referencing `/Type /3DCrossSection` dictionaries with `/C`, `/O`, `/PO`, `/IV`).
- **Graphic callouts:** Markup annotations (`/FreeText`, `/Text`, `/Callout`, `/Markup`, `/Highlight`) may reference `/3DV` and `/3DNode`, but remain graphic-only and never establish semantic PMI requirements.

Stream, annotation, view, node, and cross-section identity follows owning PDF object numbers `(obj, gen)` and indirect references resolved over the document object index regardless of object order. Missing or failed targets are reported explicitly without substituting another readable stream or view. In mixed containers, non-PRC 3D payloads (such as `/Subtype /U3D` or other `/Type /3D` subtypes) are recorded separately from PRC streams.

When comparing a selected 3D PDF view against an external product assembly (such as a STEP AP242 delivery), association requires explicit persistent-ID mappings. Matching filenames, part labels, camera display names, callout text, or spatial proximity never establish or reattach an occurrence association. Exact geometry, semantic PMI, and occurrence association losses are tracked separately. The PRC codec is currently decode-only and refuses unsupported lossless write requests.

A `/Type /3DNode` name `/N` that addresses a PRC entity ends in that entity's reference: the file structure identifier (four words), the entity type and the persistent identifier, each as a PRC variable `u32`, padded to whole bytes and written as lowercase hexadecimal digits. A product occurrence is `<name>.<reference>`; an occurrence without a name repeats the reference (`node.<reference><reference>`). A representation item is `<name>.<item reference><occurrence reference>`, with the reference of the occurrence that places the item's part.

### 1.3 PDF container

- Objects are located with cross-reference tables, cross-reference streams, hybrid `/XRefStm` files, `/Prev` update chains, and `/Type /ObjStm` object streams. If the cross-reference data is missing or damaged, the objects are found by a scan of the file, and the decode reports the loss `pdf.xref-rebuilt`.
- The stream filters are `FlateDecode`, `LZWDecode`, `ASCIIHexDecode`, `ASCII85Decode`, `RunLengthDecode`, and `Crypt`, with TIFF and PNG predictors. A PRC stream with a different filter is not read.
- A document encrypted by the standard security handler is read if the empty user password opens it (RC4 or AES). A document that requires a password is not read.
- Embedded files that are not 3D models are not decoded. `inspect` lists them, and the decode reports the loss `pdf.attachment-not-decoded` with the name and kind of each one.
- The stream payload ends at the file size that its PRC header declares.

## 2. PRC binary framing

All fixed-width header fields in ISO 14739-1 are little-endian unsigned integers.

### 2.1 Global `FileHeader`

| Offset / order | Type | Field | Meaning |
| --- | --- | --- | --- |
| 0 | `[u8; 3]` | `signature` | ASCII `PRC` (`50 52 43`). |
| 3 | `u32` | `minimal_version_for_read` | Minimum ISO 14739-1 reader version required (`> 0`). |
| 7 | `u32` | `authoring_version` | ISO 14739-1 version written (`>= minimal_version_for_read`, for example `7094`, `8137`, `15083`). |
| 11 | `[u32; 4]` | `file_structure_uuid` | 128-bit unique identifier of the model file. |
| 27 | `[u32; 4]` | `application_uuid` | 128-bit authoring application identifier (all zeros when unregistered). |
| 43 | `u32` | `number_of_file_structures` | Count of `FileStructureInformation` records (`>= 1`). |

Each `FileStructureInformation` record holds:

- `uuid`: `[u32; 4]` — unique identifier of the `FileStructure`.
- `reserved`: `u32` — reserved field (`0`).
- `number_of_offsets`: `u32` — count of section byte offsets (`6` for ISO 14739-1).
- `offsets`: `[u32; number_of_offsets]` — byte offsets from byte 0 of the PRC stream to each section.

The global header ends with:

- `model_file_offset`: `u32` — byte offset from byte 0 to the compressed `ModelFileData` section.
- `file_size`: `u32` — total byte length of the PRC stream.
- `number_of_uncompressed_files`: `u32` — count of auxiliary uncompressed file blocks.
- Repeated `number_of_uncompressed_files` times: `size: u32` followed by `size` raw bytes.

### 2.2 `FileStructure` sections

Each `FileStructure` contains six ordered sections addressed by its `offsets` array:

| Index | Section | Storage | Entity type ID | Content |
| --- | --- | --- | --- | --- |
| 0 | `FileStructureHeader` | Uncompressed | — | Local header with `PRC` signature, versions, UUIDs, and per-structure uncompressed file blocks (for example embedded pictures). |
| 1 | `FileStructureGlobals` | Zlib bitstream | `303` | Leading schema extension table, referenced file-structure UUIDs, tessellation ratios, font keys, RGB colors, pictures (`703`), texture definitions (`712`), materials (`702`) and texture applications (`711`), line patterns (`721`), styles (`701`), fill patterns (`723`–`726`), and reference coordinate systems (`240`). |
| 2 | `FileStructureTree` | Zlib bitstream | `304` | Part definitions (`311`), product occurrences (`310`), representation items (`231`–`240`), markups (`502`), leaders (`503`), annotation entities (`504`–`506`), views (`501`), filters (`320`), scene display parameters (`741`), and trailing `FileStructure` internal record (`302`). |
| 3 | `FileStructureTessellation` | Zlib bitstream | `305` | Triangulated display meshes (`172`, `173`, face groups `174`), wireframe polylines (`175`), and markup tessellations (`176`). |
| 4 | `FileStructureGeometry` | Zlib bitstream | `306` | Exact B-rep topological contexts (`141`) with plain (`153`, `154`, `157`) and compressed (`155`, `156`) bodies. |
| 5 | `FileStructureExtraGeometry` | Zlib bitstream | `307` | Topological context summary (`BodyInformation` serial type and optional tolerance) plus per-element graphics overrides. |

Each `FileStructureHeader` (section 0) repeats the 47-byte fixed header prefix (`PRC`, `minimal_version_for_read`, `authoring_version`, `file_structure_uuid`, `application_uuid`, `number_of_uncompressed_files`) followed by its uncompressed file blocks.

### 2.3 `ModelFileData` section

The `ModelFileData` section starts at `model_file_offset` and extends to `file_size`. It begins with a schema extension table, followed by `PRC_TYPE_ASM_ModelFile` (`301`): `ContentPRCBase`, `units_from_cad_file` (`bool`), `units_in_mm` (`double`), `root_product_occurrences` (each carrying compressed `Uuid128`, `root_index`, and `is_active`), one `file_structure_index_in_model_file` (`u32`) per file structure declared in the global header, schema extensions for `301`, and `UserData`.

## 3. PRC entity type identifiers

| Family | Type IDs |
| --- | --- |
| Base | `0` root, `1` base, `2` base with graphics |
| Curves (`CRV`) | `12`–`26` (`13` NURBS, `14` circle, `15` composite, `16` on-surface, `17` ellipse, `18` equation, `19` helix, `20` hyperbola, `21` intersection, `22` line, `23` offset, `24` parabola, `25` polyline, `26` transform) |
| Surfaces (`SURF`) | `77`–`94` (`80` NURBS, `81` cone, `82` cylinder, `84` offset, `85` pipe, `86` plane, `87` ruled, `88` sphere, `89` revolution, `90` extrusion, `91` from-curves, `92` torus, `93` transform, `77`–`79`/`94` blends) |
| Topology (`TOPO`) | `141` context, `143` multiple vertex, `144` unique vertex, `145` wire edge, `146` edge, `147` coedge, `148` loop, `149` face, `150` shell, `151` connex, `153` single wire body, `154` B-rep data, `155` compressed single wire body, `156` compressed B-rep data, `157` wire body |
| Tessellation (`TESS`) | `172` 3D solid mesh, `173` compressed 3D solid mesh, `174` face, `175` 3D wire, `176` markup |
| Miscellaneous (`MISC`) | `201` attribute, `202` Cartesian transformation, `203` entity reference, `204` markup linked item, `205` reference on PRC base, `206` reference on topology, `207` general transformation |
| Representation items (`RI`) | `231` wrapper, `232` B-rep model, `233` curve, `234` direction, `235` plane, `236` point set, `237` poly B-rep model, `238` poly wire, `239` set, `240` coordinate system |
| Assembly (`ASM`) | `301` model file, `302` file structure, `303` globals, `304` tree, `305` tessellation, `306` geometry, `307` extra geometry, `310` product occurrence, `311` part definition, `320` filter |
| Markup (`MKP`) | `501` view, `502` markup, `503` leader, `504` annotation item, `505` annotation set, `506` annotation reference |
| Graphics (`GRAPH`) | `701` style, `702` material, `703` picture, `711` texture application, `712` texture definition, `713` texture transformation, `721` line pattern, `723` dotting pattern, `724` hatching pattern, `725` solid pattern, `726` vpicture pattern, `731`–`734` lights, `741` scene display parameters, `742` camera |
| Math operators (`MATH`) | `902`–`906` 1D functions, `911`–`912` 3D functions |

## 4. PRC bitstream primitive encodings

Compressed PRC sections store fields packed MSB-first within each byte with no alignment padding between fields:

- **Boolean / bit:** 1 bit (`0` = false, `1` = true).
- **Unsigned byte / signed byte:** 8 consecutive bits, MSB first.
- **Unsigned 16-bit / 32-bit fixed integer and float32:** 2 or 4 bytes in little-endian byte order.
- **Unsigned 32-bit variable integer:** Up to four `(continue_bit = 1, byte)` groups in little-endian byte order, terminated by a `0` bit (`0` encodes as a single `0` bit).
- **Signed 32-bit variable integer:** Up to four `(continue_bit = 1, byte)` groups terminated by a `0` bit, sign-extended from bit 7 of the last byte read (`0` when no bytes precede the `0` bit).
- **String:** 1-bit presence flag (`0` = empty; `1` followed by variable `u32` byte length and raw UTF-8 bytes, with Latin-1 fallback for legacy non-UTF-8 bytes).
- **Name and graphics state:** Each compressed section resets `current_name` to empty and `current_graphics` to `(layer = 0, style = 0, behavior = 0x0001)`. A `same` bit reuses the section-local value; otherwise new values are read and replace it.
- **Compressed IEEE-754 binary64:** Complete prefix code table of 2,077 codes up to 22 bits (exact value or exponent template). Code `01` (2 bits) denotes `+0.0` with no sign bit. All other codes are followed by a 1-bit sign. Exponent templates add a `has_mantissa` bit, the top 4 mantissa bits, and bytes 5 down to 0 encoded either as `(1, literal_byte)` or `(0, 3-bit offset)` (`0` repeats the previous byte to the end, `6` repeats until byte 1 and reads a literal byte 0, and `1`–`5`/`7` copy from `current + offset`).
- **Huffman arrays:** Stored as a word-aligned LSB-first bitstream inside `word_count` 32-bit words followed by `bits_in_last_word` (`<= 32`). A single-leaf table with code length `0` repeats that leaf's symbol `element_count` times.
- **Schema extensions:** `FileStructureGlobals` and `ModelFileData` open with a table of `(entity_type, token_count, tokens[])` programs (tokens `0`–`40`). Programs run at the end of matching entities (before `UserData`) with bounded recursion depth and step budget. `Block_Version` blocks execute only when their version exceeds the reader's native version (`8137`).
- **Transforms:** `GeneralTransformation` (`207`) stores 16 doubles in column-major order (`m[12..15]` is translation). `CartesianTransformation` (`202`) encodes column axes controlled by behavior bits (`0x01` translate, `0x02` rotate, `0x04` mirror, `0x08` uniform scale, `0x10` non-uniform scale, `0x20` non-orthogonal basis, `0x40` homogeneous bottom row).
- **Version-gated view and fill fields:** `MKP_View` (`501`) gates `scene_display_parameters` presence on `authoring_version >= 7046`, `is_annotation_view` on `>= 7309`, and `is_default_view`, `is_direction`, `linked_items`, and `filters` on `>= 8016`. `VPicturePattern` (`726`) stores two `pattern_dimensions` doubles followed by an inline `PRC_TYPE_TESS_Markup` (`176`).

## 5. Shared entity contents

Vectors are consecutive doubles. A `u32` count precedes each array.

- **Compressed unique identifier:** four variable `u32` words.
- **`ContentPRCBase`:** attribute count, that many `PRC_TYPE_MISC_Attribute` (`201`) records, then the name: a `same` bit, followed by a string when it is clear.
- **Attribute:** the tag `201`, a title, a pair count and that many `(title, type, value)` pairs. A title is a bit followed by a `u32` (bit set) or a string (bit clear). Pair types are `0` none, `1` signed integer, `2` double, `3` time (signed integer), `4` string, and `5` 64-bit time as a signed high word and an unsigned low word.
- **`ContentPRCRefBase`:** `ContentPRCBase`, then three `u32`: the non-persistent identifier, the persistent CAD identifier and the persistent identifier.
- **`PRCBaseWithGraphics`:** `ContentPRCRefBase`, then a `same` bit. When it is clear, the layer index and the line style index (each a `u32`, `0` = none, otherwise the index plus one) and a 16-bit behaviour field follow.
- **Representation item content:** `PRCBaseWithGraphics`, then the biased local coordinate system index and the biased tessellation index.
- **Reference on PRC base (`205`):** target type, a `same file structure` bit, the unique identifier of the other file structure when that bit is clear, then the persistent identifier of the target.
- **Reference on topology (`206`):** target type and a presence bit. When it is set: the `same file structure` bit and optional unique identifier, the topological context index, the body index, an index count and the indices.
- **User data:** a `u32` bit count followed by that many opaque bits.

## 6. Exact geometry (`FileStructureGeometry`)

- The section holds topological contexts (`141`). A context states behavior, granularity, tolerance, smallest thickness, an optional scale, and its bodies. Context coordinates times the scale times the file unit give millimetres.
- Topology items, surfaces, and curves each have their own reference table per context. A table numbers its items from 1 in the order in which their definitions start, so a definition has its number before the items nested in it. A later pointer names an item by that number.
- `TOPO_Coedge` states the orientation of its edge in the loop (`0` opposite, `1` same, `2` unknown) and of its parameter curve in the loop. A `TOPO_Loop` states whether it agrees with the surface (`0` opposite, `1` same). The stored coedge order and coedge orientations are relative to the loop: when the loop flag differs from the face flag, the loop traverses its face in the reverse coedge order with each orientation inverted. After this composition, outer loops run counterclockwise about the face normal and inner loops clockwise.
- A `TOPO_Face` states its surface, an optional trim domain in the declared `(u, v)` of that surface, an optional tolerance, the index of its outer loop, and its loops. A face without a loop covers the rectangle of its trim domain, or of the surface domain where it states no trim domain; a spline surface ends at its knots. An angle of a cylinder, cone, sphere, torus or surface of revolution covers no more than one turn: a wider range is cut to one turn from its low end. A copy or an offset of a surface follows the rules of that surface. The surface decides which sides of the rectangle bound the face, for each surface type. Two opposite sides that are one curve along their whole length, weights included, are a seam and bound nothing. A side that is one point is a pole or an apex. Points are one within the tolerance of the face or of its context, the larger, but no less than 1e-6 mm and no more than 0.1 mm. Where no side is left, the face covers a surface that closes on itself, unless the surface between the sides stays within the tolerance of one of them: then the face has no area and its boundary is not known. Where one pair of sides is a seam, each other side is a loop of its own: a closed curve, or a vertex at a pole or an apex. Where neither pair is a seam, the sides make one loop. The loops run counterclockwise about the face normal. The file does not state that two such faces touch, so they share no edge. A rectangle that passes over a pole of a sphere or the apex of a cone, a surface that has no parameter map, and a surface that cannot be evaluated along its sides, give no boundary. The sides of the spline faces of one body repeat at most 8388608 poles; each face past that limit gets no boundary. A body that has a face whose boundary is not known is not a solid.
- The normal of a surface is that of its declared `u` and `v` in this order. A negative coefficient or `swap_uv` turns it against the normal of the implicit parameters, and two of these cancel.
- A face in a `TOPO_Shell` states `0` where its normal is opposite to the surface normal, `1` where the two agree, and `2` where the orientation is unknown. The decoder takes an unknown orientation as the surface normal.
- A curve with parameterization `(a, b)` is evaluated at the implicit parameter `a t + b` of an edge parameter `t`. An edge starts at its start vertex at `t = min`, also where `a < 0`.
- A surface evaluates an implicit `(u, v)` from a declared `(u, v)`: the first declared value is scaled by `u_coeff_a` and moved by `u_coeff_b`, the second by `v_coeff_a` and `v_coeff_b`, and then the pair is exchanged where `swap_uv` is set. A domain is stated in the declared order. Angles are radians. Lengths are in context units. A surface of extrusion runs in `u` along its profile curve and in `v` along its sweep vector. A surface of revolution runs, along its profile curve, in the declared parameter of that curve, which the curve's own coefficients take to its implicit one. A ruled surface runs in implicit `u` across, between its two curves, and in implicit `v` along them.
- A 2D parameter curve is stated in the declared `(u, v)` of its face's surface. A coedge states a parameter curve only where its edge has no 3D curve.
- A rolling-ball blend (`SURF_Blend03`) runs its arc from the first rail at `v = 0` to the second rail at the stored second-rail `v`, and its stored station parameters are `u`.
- A `SURF_Blend01` is a ball swept along its center curve: `u` is the angle about the center curve and `v` the parameter of the center and origin curves. The radius at `v` is the distance between their points at `v`.
- A `SURF_Blend02` states its center curve, two bound surfaces, and one radius and one sense flag for each. `u` is the parameter of the center curve and `v` runs from `0` on the first bound surface to `1` on the second. The center lies the stated radius from each bound surface, along the surface normal where the sense flag is set and against it where the flag is clear.

## 7. Compressed B-rep and wire bodies

### 7.1 Body framing and dual reference tables

Compressed exact-topology bodies in `FileStructureGeometry` (`306`) carry no inline bounding box:

- `PRC_TYPE_TOPO_BrepDataCompress` (`156`): `ContentBody` (`BaseTopology`, `bounding_box_behavior`), `tolerance` (`f64`), `ref_bits` (5-bit width + unsigned value, `<= 32`), `iso_vertex_refs` (`ref_bits` bits), `iso_edge_refs` (`ref_bits` bits), connex/shell hierarchy, and one trailing `BaseTopology` per face in storage order.
- `PRC_TYPE_TOPO_SingleWireBodyCompress` (`155`): `ContentBody`, `tolerance`, a `curve_is_not_already_stored` flag, and one compressed curve.

Quantized scales derive directly from the body `tolerance`:

- Compressed points: `point_tol = tolerance / 100`.
- Compressed NURBS control-net offsets: `nurbs_tol = tolerance / 5`.
- Compressed cubic Hermite interior deltas and tangents: `hermite_tol = tolerance / 2`.

Vertex and curve references use dual ranges: indices below `iso_vertex_refs` (or `iso_edge_refs`) address entities created inside isoparametric faces (`2..=7`), while indices at or above that threshold address entities created inside analytic faces (`8..=14`) offset by `iso_*_refs`. When `iso_vertex_refs == 0` (or `iso_edge_refs == 0`), both ranges merge into one contiguous zero-based table.

### 7.2 Compressed points, vertices, and curves

A `CompressedPoint` reads a 6-bit width `w`:

- `1 <= w <= 30`: three signed variable-bit coordinates (`sign` + `w - 1` magnitude bits) multiplied by `point_tol`.
- `w == 31` or `w == 32`: three full compressed IEEE-754 doubles.
- `w == 0` or `w >= 33`: a tagged `PRC_TYPE_TOPO_UniqueVertex` (`144`) record (`BaseTopology`, position, optional explicit tolerance).

Compressed entity tags begin with `is_curve` (1 bit). Curve tags read a 2-bit code (`0` = `Line`, `1` = `Circle`, `2` = `BsplineHermiteCurve`, `3` followed by 2 bits: `0` = reserved `Ellipse` with no defined layout, `1` = `CompositeCurve`). Endpoints depend on context: omitted on `IsoNURBS` sides, stored as `CompressedVertex` references/definitions on face trims, and stored as inline `CompressedPoint` pairs inside wire bodies and `CompositeCurve` members.

- **`Circle`:**
  - `particular = true, full = true`: center and normal (`CompressedPoint`).
  - `particular = true, full = false`: middle point (`CompressedPoint`). When the middle point departs from the start-end semicircle beyond tolerance, the arc is reconstructed by a three-point circumcircle fit.
  - `particular = false`: center (`CompressedPoint`) and `over_half_turn` flag selecting the long sweep (`2π - θ`).
- **`BsplineHermiteCurve`:** `count_width` (4 bits), point count `n` (`count_width` bits), `point_bits` (6 bits), `n - 2` interior points stored as cumulative deltas from the preceding point scaled by `hermite_tol` (or plain vectors when `point_bits > 30`), `tangent_bits` (6 bits), and `n` tangent vectors scaled by `hermite_tol` (or plain vectors when `tangent_bits > 30`). Lowers losslessly to a clamped degree-3 piecewise Bezier B-spline curve.
- **`CompositeCurve`:** dimension (`u32`), `is_closed` (`bool`), member count, and referenced or inline member curves whose endpoints are encoded as inline `CompressedPoint` values.

### 7.3 Compressed NURBS surfaces

A compressed NURBS surface stores `degree_u` and `degree_v` (5 bits each), distinct knot counts (16 bits each) with multiplicities (reuse flag plus `ceil(log2(degree + 2))` bits, or 2 bits for degree `0`; reuse on index `0` denotes multiplicity `1`), `closed_u` and `closed_v` flags, 20-bit `bits_isomin` and `bits_rest` widths (sign + `bits` magnitude, up to width `32`), U-major control points, U and V knot vectors, and optional rational weights.

Control point `[0][0]` is a full 3D vector. Row `0` (`v = 1..count_v`) and column `0` (`u = 1..count_u`) store incremental offsets at width `bits_isomin + 1`. Interior points predict `p[u-1][v-1] + (p[u][v-1] - p[u-1][v-1]) + (p[u-1][v] - p[u-1][v-1])` and read a 2-bit mode: `0` keeps the prediction, `1` adds a local `Z` offset, `2` adds local `(X, Y)` offsets, and `3` adds a world `(X, Y, Z)` offset at width `bits_rest + 1`. Modes `1` and `2` use the orthonormal frame `(U / |U|, N × U / |N × U|, N / |N|)` with `N = U × V`, falling back to world axes when `|U|`, `|V|`, or `|N|` is below `1e-12`.

Knot vectors encode either uniform spacing on `[0.0, 1.0]`, cumulative positive steps (`unknown_form = true` or `is_pseudo_uniform = false`, with `nb > 30` storing plain doubles and `nb <= 30` storing signed `nb + 1`-bit values scaled by `2^(1 - nb)`), or two boundary-span parameters (`is_pseudo_uniform = true`, [PRC-18](prc-open-items.md)). Rational weights read a 6-bit width `nb`: `nb > 30` reads plain doubles, `1 <= nb <= 30` reads `weight_tolerance` (`f64`) and multiplies each signed `nb + 1`-bit value by `weight_tolerance`, and `nb == 0` omits weights.

### 7.4 Compressed shells and faces

Each shell reads `single_face` (1 bit) and, when clear, a variable-width face count, followed by all faces stored **isoparametric-first**, followed by `count` `is_iso` bits (one bit is always read even when `single_face == true`). The `is_iso` flags map storage order back to original shell face order. A body can declare a shell with no face.

Non-curve entity tags read a 4-bit code (`0` = new loop marker, `1` = end loop marker, `2..=7` = `IsoPlane`, `IsoCylinder`, `IsoTorus`, `IsoSphere`, `IsoCone`, `IsoNURBS`; `8..=14` = `AnaPlane`, `AnaCylinder`, `AnaTorus`, `AnaSphere`, `AnaCone`, `AnaNURBS`, `AnaGenericFace`):

- `IsoPlane` / `AnaPlane`: `nx`, `ny` (`f64`), `positive_z` (`bool`). The unit normal is `(nx, ny, ±sqrt(1 - nx^2 - ny^2))`; the plane passes through the vertices of the face.
- `IsoCylinder`: bounded by a line and circular arc; oblique cylinders whose axis is not perpendicular to the circle plane lower as exact extrusion surfaces rather than right circular cylinders. A face of this type can have two arcs as its first sides. Where the two arcs lie on one ring torus, the decoder reads that torus and records a loss ([PRC-21](prc-open-items.md)).
- `IsoTorus`: `first_is_major` (`bool`).
- `IsoNURBS`: `loop_ori`, `sense_array[3]` (selecting starting side `s0 + 2*s1` and step `s2 ? 1 : 3` modulo `4` over `[Umin, Vmin, Umax, Vmax]`), compressed NURBS surface, four side records (referenced curve, natural iso boundary, omitted-endpoint circle, or implicit line), and corner vertices between adjacent non-referenced sides.
- `AnaCylinder` / `AnaCone`: two `CompressedPoint` values (axis point + direction, or two points of the axis). The second point of an `AnaCone` is usually the apex, and the outermost vertex of the face then gives the half angle. Where a vertex is off that cone, the decoder reads the cone about the same axis through the vertices of the face ([PRC-22](prc-open-items.md)).
- `AnaSphere`: center (`CompressedPoint`). The radius is the distance from the center to the vertices of the face.
- `AnaTorus`: center (`CompressedPoint`), `x_axis` (`CompressedPoint`), and `y_axis` (plain 3D double vector); the length of `x_axis` is the major radius and the length of `y_axis` the minor radius. A `point_on_torus` follows when every trim loop consists solely of a single inline line.
- `AnaGenericFace`: embeds a standard tagged uncompressed surface record.

### 7.5 Loops, edge directions, and vertices

An analytic face lists the curves of a loop in traversal order: each curve ends where the next one starts, and the last ends where the first starts. An isoparametric face has one loop of four sides in the same order.

A loop follows a curve from its stored start to its stored end where the body stores the curve, and from end to start where the loop refers to a curve that the body stored before. The rule holds for analytic and isoparametric faces. A curve that stores no endpoint has no stored direction: its neighbours in the loop give it. Where a loop refers to two such curves that the body stored before, one after the other, neither has a direction to give: they meet at whichever of their ends fit the rest of the loop. Where those two are the whole loop, both directions fit, and the first is read from end to start. Where the stored directions do not close a loop, the decoder takes the directions that break it in the fewest places.

`surface_orientation_with_shell` states whether the face normal is the surface normal. A loop whose orientation flag differs from it is stored against the face normal, and is walked in the reverse order.

The loop order therefore names every vertex. The curve ends that meet in any loop are one vertex, also where a curve stores no endpoint. Where no loop gives the fourth corner of an isoparametric face a stored vertex, the corner closes the rectangle of the first two sides in the parameter space of the surface.

Corner `i` of an `IsoNURBS` face joins side `i - 1` to side `i`. Each side of the face is the boundary curve of the patch, also a side that a neighbouring face stores as implicit. An implicit side of an isoparametric face whose ends and middle are one point is a degenerate edge.

## 8. Tessellation section

`FileStructureTessellation` (`305`) holds a base record, a count, that many entries (`172`, `173`, `175`, `176`), and user data. Entries carry no length. Representation items refer to an entry by a biased index in this list. Coordinates are in the unit of the file structure.

### 8.1 Plain solid mesh (`172`)

In order: `is_calculated`, the coordinate array (doubles, three per point), `has_faces`, `has_loops` (authoring version `>= 7039`), `must_calculate_normals` (`>= 7047`) followed when set by a flags byte and the crease angle in degrees, the normal array, `wire_indices`, `triangulated_indices`, the faces (`174`), and texture coordinates.

Every entry of `triangulated_indices` and `wire_indices` is an offset into a flat array: point and normal offsets are multiples of 3, texture offsets multiples of 2. A texture offset with bit 31 set means the corner has no texture coordinate.

A face holds line attributes, `start_wire`, `sizes_wire`, `used_entities_flag`, `start_triangulated`, `triangulated_data`, the number of texture indices per point, optional vertex colours, and a behaviour word when it has line attributes.

The bits of `used_entities_flag`, in ascending order, each select one primitive group; `triangulated_data` lists for each group a primitive count, then for fans and strips one point count per primitive.

| Bits | Group |
| --- | --- |
| `0x0002`, `0x0020`, `0x0200`, `0x2000` | triangles |
| `0x0004`, `0x0040`, `0x0400`, `0x4000` | fans |
| `0x0008`, `0x0080`, `0x0800`, `0x8000` | strips |
| `0x0001`, `0x0010`, `0x0100`, `0x1000` | reserved |

`0x00F0` and `0xF000` mark groups with one normal per primitive; `0xFF00` marks textured groups. A point of a primitive is stored as its normal offset, then its texture offsets, then its point offset. In a one-normal group the normal offset appears once before the points. For fans and strips of a one-normal group, bit 30 of the point count selects that layout; without it, the normal offset slot of each of the first `n - 2` points belongs to one triangle. Every second triangle of a strip has its first two corners exchanged.

When `must_calculate_normals` is set no normal offsets are stored. `start_triangulated` still counts them, so the faces are read back to back in ascending order of that field. Normals are smoothed across edges whose dihedral angle does not exceed the crease angle.

`sizes_wire` describes the boundary polylines of a face: each word gives a point count in its low bits, read consecutively from `wire_indices` starting at `start_wire`. Flag `0x4000` marks a polyline that is not drawn; `0x8000` marks the polyline that ends a loop and adds no segment.

Vertex colours are an RGBA flag, an optimised flag, then one colour per point reference: the first as bytes, each later one preceded by a "same as previous" bit.

### 8.2 Compressed solid mesh (`173`)

The entry holds, in order: `is_calculated`, `has_faces`, the quantisation tolerance, a three-float origin (authoring version `>= 7031`), and coded arrays for point offsets, edge status, and the face number of each triangle; a bit array and a reference array for repeated points; then either reversed-triangle flags, crease angle and flags (normals recalculated) or the angle width, a bit array, the angle array and a planar-face bit array (normals stored); colours, line attributes, texture data, and behaviours. Texture data holds its bit array as 32-bit words with the number of bits used in the last word; `0` states that the last word is full.

Triangles are built in order from a stack of open edges ("gates"). A triangle that starts a component reads three points: offsets from the origin, from the first point, and from the midpoint of the first two. A triangle attached to a gate reads one apex in a local frame of the gate edge and the opposite point of the triangle that opened the gate. A point bit that is set takes an earlier point from the reference array instead of new offsets. All offsets are integers times the tolerance. The low two bits of the edge status open gates on the two new edges. An edge shared by two triangles opens no further gate.

A stored normal is three bits (reverse the reference axis, reverse X, reverse Y) and two angles, each an integer times `(pi/2) / (2^bits - 1)`, in a frame chosen from the triangle corner closest to a right angle. A point keeps its normals: a later use either repeats the only one, stores a new one, or refers back to an earlier one. A planar face stores one normal. A triangle whose stored normal opposes its derived normal is reversed.

### 8.3 3D wire (`175`)

The entry holds the point array, `wire_indices`, and optional colours with a per-segment flag. With no indices the points form one polyline in order. Otherwise each polyline starts with a word holding its point count in the low 28 bits, `0x10000000` (closing: the first point is repeated at the end) and `0x20000000` (continuous: it starts at the previous polyline's last point), followed by point offsets.

### 8.4 Faces of the exact body

The faces of the tessellation correspond one to one, in order, to the faces of the body taken connex by connex, shell by shell, in the shell's face order. A compressed shell stores its isoparametric faces first; the correspondence uses the face order restored from the shell's per-face flags. A compressed solid mesh states no face count, so the body can have faces after the last face that has a triangle.

## 9. Markups, markup tessellation, fonts, and views

### 9.1 Markup and annotation tree records

A `PartDefinition` (`311`) and a `ProductOccurrence` (`310`) each carry a `MarkupData` block containing four ordered lists:

- **`PRC_TYPE_MISC_MarkupLinkedItem` (`204`):** Base entity with graphics, `biased_index_local_coordinate_system` (1-based into globals reference coordinate systems, `0` when absent), optional primary `ReferenceData` (`205` `ReferenceOnPRCBase` or `206` `ReferenceOnTopology` identifying `Face` `149` or `Edge` `146` with topological context index, body index, and entity indices), optional extended `ReferenceData` (typically naming the owning `ProductOccurrence` `310`), and four booleans. The first two state that a markup which lists the item is hidden, and is deleted, together with the entity that the item points at; the last two state the same for a leader. None of the four states whether the item is visible: the show bit of the item's graphics behaviour states that, and a view shows or hides the markup of a linked item that it lists accordingly.
- **`PRC_TYPE_MKP_Leader` (`503`):** Base entity with graphics, optional first and second `ReferenceOnPRCBase` (`205`) links, and `biased_index_tessellation` (1-based into `FileStructureTessellation`, `0` when absent).
- **`PRC_TYPE_MKP_Markup` (`502`):** Base entity with graphics, `markup_type`, `markup_subtype`, lists of `ReferenceOnPRCBase` links to linked items and leaders, and `biased_index_tessellation`. `markup_subtype` restarts at `1` for each `markup_type` (`0` means unspecified):
  - `markup_type`: `0` Unknown, `1` Text, `2` Dimension, `3` Arrow, `4` Balloon, `5` CircleCenter, `6` Coordinate, `7` Datum, `8` Fastener, `9` Gdt, `10` Locator, `11` MeasurementPoint, `12` Roughness, `13` Welding, `14` Table, `15` Other.
  - `Datum` (`7`): `1` Ident, `2` Target.
  - `Dimension` (`2`): `1` Distance, `2` DistanceOffset, `3` DistanceCumulate, `4` Chamfer, `5` Slope, `6` Ordinate, `7` Radius, `8` RadiusTangent, `9` RadiusCylinder, `10` RadiusEdge, `11` Diameter, `12` DiameterTangent, `13` DiameterCylinder, `14` DiameterEdge, `15` DiameterCone, `16` Length, `17` LengthCurvilinear, `18` LengthCircular, `19` Angle.
  - `Gdt` (`9`): `1` Fcf.
  - `Welding` (`13`): `1` Line, `2` Spot.
  - `Other` (`15`): `1` SymbolUser, `2` SymbolUtility, `3` SymbolCustom, `4` GeometricReference.
- **`AnnotationEntity` (`504`–`506`):** Recursive list of `AnnotationItem` (`504`, referencing one markup), `AnnotationSet` (`505`, containing nested `AnnotationEntity` entries), and `AnnotationReference` (`506`, referencing linked items).

A reference names an entity by its unique identifier inside the current file structure, or inside the file structure whose identifier it states. A `ReferenceOnTopology` counts topological contexts and the bodies of a context from one. Its face index counts from zero, through the faces of the body connex by connex, shell by shell, in the face order of the shell. On a compressed exact body (`156`), that order is the one restored from the per-face flags, not the storage order (section 7.4).

The `scale` field of `PRC_TYPE_TOPO_Context` converts the coordinates of its bodies into the units of markup and leader coordinates.

### 9.2 Markup tessellation (`PRC_TYPE_TESS_Markup`, `176`)

A `PRC_TYPE_TESS_Markup` (`176`) record stores `ContentBaseTessData` (`is_calculated` and flat `coordinates` doubles), `code_numbers` (`u32` command stream), `text_strings` (UTF-8 strings), `tessellation_label`, and an 8-bit `behavior` field (`0x01` hidden, `0x02` has frame, `0x04` not modifiable, `0x08` zoomable, `0x10` on top, `0x20` flippable).

Each command begins with `(header, double_count)`:

- `IsMatrix` (`0x0800_0000`): when the inner-code count `header & 0x000F_FFFF` or `double_count` is not `0`, the command opens a block with a column-major 4x4 matrix of 16 doubles; `double_count` then counts the doubles of the whole block. When both are `0`, the command closes the block. Nested matrices compose as `parent * child`.
- `IsExtraData` (`0x0400_0000`): `(header & 0x03E0_0000) >> 21` selects the entity kind and `header & 0x000F_FFFF` gives the inner-code count:
  - `0` Pattern, `1` Picture, `2` Triangles (9 doubles each), `3` Quads (12 doubles each), `6` FaceViewMode, `7` FrameDrawMode, `8` FixedSizeMode, `9` Symbol (3 doubles, 1 inner code), `10` Cylinder (3 doubles), `11` Color (0 doubles, 1 inner code holding `3 * color_index`, 0-based), `12` LineStipple (10 doubles with 0 inner codes, or 0 doubles with 0–1 inner code), `13` Font (0 doubles, 1 inner code holding the 1-based index into the flattened global font-key table), `14` Text (2 doubles for `(width, height)`, 1 inner code holding the 0-based index into `text_strings`), `15` Points (3 doubles each), `16` Polygon (9 doubles / 3 points -> filled triangle; 4+ points -> closed outline), `17` LineWidth (0 or 1 double).
  - Block modes (`6`, `7`, `8`) open a block with 3 origin doubles; `double_count` counts the doubles of the whole block. A command with both counts `0` closes the block.
- When neither `IsMatrix` nor `IsExtraData` is set, the command defines a polyline consuming `double_count` doubles (`3` per vertex).

### 9.3 Global font table (`MarkupSerializationHelper`)

`FileStructureGlobals` (`303`) stores `default_font_family_name` followed by `FontKeysSameFont` groups (`font_name`, `character_set`, and a list of `FontKey` records carrying `font_size` and `font_attributes`). Markup tessellation font indices address the flattened sequence of `(font_name, character_set, font_size, font_attributes)` entries 1-based. `character_set` uses `0..=31` for standard script identifiers and bit `0x4000_0000` as a flag bit. `font_attributes` carries `0x02` bold, `0x04` italic, `0x08` underlined, `0x10` struck out, `0x20` overlined, `0x40` stretched, and `0x80` wired.

### 9.4 Views (`PRC_TYPE_MKP_View`, `501`), cameras (`742`), and clipping planes

Each `PartDefinition` and `ProductOccurrence` carries a list of `PRC_TYPE_MKP_View` (`501`) records containing base graphics, annotation references (`505`), an `annotation_plane` (`PRC_TYPE_SURF_Plane` `86`), optional `PRC_TYPE_GRAPH_SceneDisplayParameters` (`741` with lights `731`–`734`, optional `PRC_TYPE_GRAPH_Camera` `742`, rotation center, `clipping_planes` of type `86`, background/default styles, and `is_absolute`), and version-gated fields (`is_annotation_view`, `is_default_view`, `is_direction`, `linked_items`, and `PRC_TYPE_ASM_Filter` `320` entries).

In `PRC_TYPE_GRAPH_Camera` (`742`), `position` is the eye point, `look` is the target point, `up` is an upward direction (which may require orthogonalization against `look - position`), `x` and `y` are the half width and half height of the view volume in model units, and `zoom == 0.0` represents unit zoom (`1.0`). Each clipping plane's `Transformation3d` places a point on the plane at its translation column and its normal along the Z column. The lengths of a 3D PDF `/Type /3DView` dictionary (the `/C2W` eye position, `/CO`, the orthographic height and the cross-section center) are in the length unit of the stream that the view shows. In paired dictionaries, `/C2W` row 2 points from the eye toward the target (`target = eye + row2 * co`), `/C2W` row 1 (`up`) can also require orthogonalization against the sight line, and `/IN` may append a dot-separated hexadecimal suffix to the PRC view's display name.

### 9.5 Neutral PMI and view lowering

Each markup gives one `PmiAnnotation` with a `Presentation`: the text of its text runs in drawing order, the font height and family of the first run, the plane of the first run when its axes are orthonormal, one polyline curve for each stroke of the markup and of its leaders, and one `Tessellation` (`Meshed::Presentation`) for their filled triangles. A leader that no markup lists gives its own presentation. A text run starts a new line when it leaves the baseline of the run before it. Single characters that a producer places one at a time join into one number.

Strokes and triangles inside a `FaceViewMode`, `FrameDrawMode`, or `FixedSizeMode` block have no position in model space and are not transferred. Text in such a block keeps its characters and takes the block origin as its placement.

A `Datum`, `Dimension`, or `GeometricTolerance` record accompanies the presentation only when the markup type, its subtype, and the text have a fixed form. The format does not state the unit of a number in markup text, and that unit can differ from the model unit. An angle carries its degree sign and lowers with its value. A length stays in the text: the dimension or tolerance record states its kind, datums, modifiers, and targets without the value, and the decoder reports `prc:pmi.value-unit-unstated`. Two equal deviations of an angle state no tolerance and stay in the annotation options `prc:lower_deviation` and `prc:upper_deviation`.

A link to a part definition or product occurrence gives a `Product` target. A face link into an exact body takes the face index as the position of the face in the body and reports `prc:pmi.face-order-assumed`. Every other link keeps its identity in an `Unresolved` target.

PRC and PDF views lower into `SavedView` with the camera up direction made normal to the line of sight, clipping planes as section planes, and at most one `home` view for each definition. A PDF view that has the name and camera of a PRC view gives no second record; the PDF name can carry a dot-separated hexadecimal suffix. A presentation lists the saved views that show or hide its markup in its source settings. Saved views do not state which parts they show, their annotation plane, their lights, or their filters.

## 10. Graphics and appearance

### 10.1 Tables and indices

`FileStructureGlobals` holds the graphics tables of its file structure: colors, pictures, texture definitions, materials, line patterns, styles and fill patterns. A reference into one of these tables counts from one, and `0` states none. A color reference counts color components, not entries: entry `i` of the color table is referenced as `1 + 3i`.

### 10.2 Styles

A style (`701`) holds a line width, a flag that selects a fill pattern instead of a line pattern, a pattern index, a flag that selects a material instead of a color, the color or material index, an optional transparency byte and three optional parameter bytes. A transparency byte of `255` is opaque and `0` is invisible. The opacity of a styled entity is the transparency byte of its style when that byte is less than `255`; the alpha values of a material do not scale it. In all other cases the opacity is the diffuse alpha of the material, and a diffuse alpha of `0` states no opacity. A table color channel outside 0 to 1 is clamped, a material alpha outside 0 to 1 is read as opaque, and either is reported. A material index names an entry of the material table, which is either a generic material (`702`) or a texture application (`711`). A generic material names four table colors (ambient, diffuse, emissive, specular) and holds a shininess and one alpha value for each color. A texture application names a generic material, a texture definition (`712`), the next texture application of a chain, and a texture-coordinate set.

### 10.3 Pictures

A picture (`703`) names one of the uncompressed files of its file structure header, counted from one. Format `0` is PNG and `1` is JPEG; the file holds the encoded image, and the pixel width and height of the record can be `0`. Formats `2` (RGB), `3` (RGBA), `4` (gray) and `5` (gray with alpha) are 8-bit pixels of the stated width and height, stored raw or as one zlib stream, with the bottom row first.

### 10.4 Inheritance

The graphics content of an entity holds a layer index, a style index and a 16-bit behavior field. A style passes from an entity to the entities below it. A son that states a style takes it, unless a father's bit holds that property over its sons and the son does not keep its own. The bits are independent for each property:

| Property | Son keeps its own | Father holds over sons |
| --- | --- | --- |
| Color | `0x0008` | `0x0010` |
| Transparency | `0x0080` | `0x0100` |
| Line pattern | `0x0200` | `0x0400` |
| Line width | `0x0800` | `0x1000` |

### 10.5 Faces

The faces of a mesh state style indices after the same rule, below the representation item that shows the mesh. A plain mesh face (`172`) lists its style indices with the face. A compressed mesh (`173`) holds one list for all faces, in the order in which its triangles first use the faces: one entry for a face, or one entry for each triangle of a face that the multi-style flags mark. A face without a triangle has no entry. The multi-style flags and the behavior words follow the face numbers. A compressed mesh that states no faces holds one entry for the whole mesh. A face of a mesh stays visible when its behavior field does not set the show bit.

`FileStructureExtraGeometry` (`307`) states the styles of exact faces for each topological context. The list holds one element for each face of all bodies of the context, in body, connex, shell and face order.

## 11. Neutral model mapping

- Canonical CADIR length is millimetres. One unit holds for a whole stream: `ModelFileData.units_in_mm` when `units_from_cad_file` is set; else the unit of the first product occurrence with `unit_from_cad_file`; else `units_in_mm`. A product occurrence unit that differs from the stream unit is not a second scale: the placements already hold the conversion.

### 11.1 Product structure

- `ModelFileData.root_product_occurrences` names the roots, by file structure identifier and one-based occurrence index. It takes precedence over the root index of the file structure record. A root that is not active is hidden when another root is active. Each stream has its own root `ProductDefinition`; the roots of several streams stand below one root of the document.
- Son indices of a product occurrence are zero-based and address the file structure of the occurrence that holds them. Part, prototype and external-data indices are one-based.
- A product occurrence shows its own part and sons, else those of its prototype or external data, through as many of them as it takes. The first of them that states a name or a placement gives it to an occurrence that states none; placements are not composed along the chain.
- A `PartDefinition` (`311`) is one `ProductDefinition` however many occurrences place it. A product occurrence with sons is its own definition; a part it also has is placed by one more occurrence below it.
- A representation item with a local coordinate system other than identity is placed by an occurrence below its part. The coordinate systems of the sets above it compose with its own.
- An entity reference of a product occurrence acts on its target in that occurrence: a set removed bit or a clear show bit hides the target, and a nonzero coordinate system index, read in the table of the referencing file structure, replaces the target's own. An outer reference takes precedence over an inner one.
- An entity is hidden when it is removed, when it is suppressed or belongs to a view or to a configuration that is not shown, or else by the show bit that inheritance selects: the lowest occurrence with `SonHeritShow`, else the highest with `FatherHeritShow`, else the entity's own. A clear show bit of a product occurrence with neither inheritance bit hides nothing. The shown configuration is the one with the default flag, else the first. Hidden entities stay in the model.
- An active filter keeps the layers it lists when inclusive, and the other layers when exclusive; an entity on no layer passes.
- A point set is a `PointCloud`. A direction, a coordinate system, and a plane without geometry are attributes of their part's definition.
- Product, part, item and model attributes keep their titles; nested titles are joined as `outer/inner`. Recognised titles also state the title, description, part number, volume, area, mass, density and material of a definition.
- A reference to a view or a markup that hides or moves it is not applied.
- The default view of a PDF annotation sets the visibility of the occurrences and items that its nodes name.
- When an `RI_BrepModel` (`232`) has both exact B-rep geometry and a display tessellation, the exact body is emitted once and the mesh links to it via `Meshed::Body`. Tessellation-only items (`RI_PolyBrepModel` `237`, or `RI_BrepModel` without exact geometry) emit `Meshed::Definition`.
- Biased global table indices are 1-based (`0` means absent).
