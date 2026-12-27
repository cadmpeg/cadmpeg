# SolidWorks eDrawings package (`.eprt`, `.easm`, `.edrw`): Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

This specification covers the container of the eDrawings part (`.eprt`), assembly (`.easm`), and drawing (`.edrw`) package, bare HSF model streams, the wrapper around the model stream in its `eModel` member, and the model stream that the codec decodes. Unknown parts are in [`edrawings-open-items.md`](edrawings-open-items.md).

## 1. Package

### 1.1 Container

A package is a ZIP archive with the framing in [`zip.md`](zip.md), or a bare HSF model stream (§2) outside a ZIP archive. The first local member of a package is `eModel`. Members use the stored (0) or DEFLATE (8) method.

The optional 92-byte archive prefix precedes the ZIP archive:

| Part | Size | Content |
| ---- | ---- | ------- |
| Magic | 7 bytes | `5b 01 00 00 00 be 0d`. |
| Label | 13 bytes | ASCII `2008+ archive`. |
| Padding | 68 bytes | Zero bytes. |
| Sentinel | 4 bytes | `ff ff ff 7f` (`0x7fffffff` little-endian). |

The layout table `docs/layouts/edrawings.toml` records these offsets as `archive_prefix`. In a prefixed archive, central directory and local header offsets are either relative to the start of the ZIP archive or relative to the start of the file. The codec derives the archive base from the central directory start and its declared offset, so it reads both forms.

A ZIP central directory can list one member name more than once. When all declarations of a repeated name carry the same compression method, flags, CRC-32, declared sizes, and stored bytes, the codec keeps all declarations in inspection and reads the first declaration with no loss. When declarations of a repeated name differ, the codec reads the first declaration and reports `edrawings/container.duplicate-member`.

### 1.2 Members

| Member name | Present in | Role |
| ----------- | ---------- | ---- |
| `eModel` | part, assembly, drawing | The model stream (§2). |
| `preview.jpg`, `preview.png` | part, assembly, drawing | JPEG or PNG preview image (`preview-image`). |
| `OLE` | part, assembly, drawing | 12 bytes: a little-endian `u32` equal to `(year - 2007) * 1000` for the release year of the writer (for example 5000 for 2012, 19000 for 2026), followed by eight zero bytes. |
| `scene.xml` | part, assembly, drawing | XML `SceneData` root (`SceneDataVersion`) containing `Environment` (`IsSet`, `BGType`, `BGImageType`, `Color1`/`Color2`, `EnvMap`, `BGEnvMap`, `UpVector`), `Lighting` (`Ambient` with RGB, `Strength`, `DefaultGloss`, and `Lights` with `Light` elements carrying `Type`, `Ambient`, `Diffuse`, `Specular`, `Enabled`, `InModelSpace`, `Color`, `Direction`), and `Scene` (`IsSet`, `Walls`/`Wall`, `Floor`, `Corner1`..`Corner4`, `Normal`, `Tangent`, `Material`/`MaterialProps`, `RVAppearanceProps`, `TextureProps`, `FloorShadow`, `SelfShadow`, `FloorReflection`). |
| `materials.xml` | part, assembly, drawing | XML `Materials` root (`MaterialsVersion`, `RealViewEnabled`) containing `Entity` elements (`name` attribute matching a body segment path) (§3.11). Each `Entity` holds `Material` with `MaterialProps` (`Ambient`, `Diffuse`, `Emission`, `Shininess`, `Specular`, `Transparency`) and optional `RVAppearanceProps` (`MaterialName`, `TextureMappingMode`, `FaceWidth`, `ColorForm`, `Reflectivity`, `ColorMix`, `SurfaceFinishShaderType`, `BumpTextureFilename`, `BumpStrength`, `DisplacementDistance`, `CustomBumpIsNormalMap`, `CustomBumpIsStencilMap`, `MaterialColor1`, `MaterialColor2`, `UDir`, `VDir`, `Center`) and optional `TextureProps` (`TextureAngle`, `TextureFilename`, `TextureMirrored`, `TextureRenderMode`, `TextureScale`, `TextureTrans`). |
| `attachments.xml` | assembly | XML `Attachments` root (`AttachmentsVersion`, `AttachmentsArchivePath`) listing `Attachment` elements (`Type`, `File_Archive_Path`, `Configuration_Name`, `Preview_Image`). Mapped to `manifest`. |
| `Attachments.zip` | assembly | Nested ZIP archive (which may also carry the 92-byte archive prefix) holding the files named by `attachments.xml`. Mapped to `nested-archive`. |
| `AttachmentPreviews\<name>.jpg`, `.png` | assembly | Preview image of an attachment named by `attachments.xml` (one filename component, forward or backward slash prefix accepted). Mapped to `thumbnail`. |
| `*.markup` | part, assembly, drawing | Review markup stream in HSF wrapper format. Mapped to `auxiliary`. |
| `FileProperties.xml` | part, assembly | XML `FileProperties` root (`FilePropertiesVersion`) containing `Entity` elements (`PartName`, `Path`, `Visibility`) with `CustomProperties` (`PropCount`) and `ConfigSpecificProperties` (`ConfigCount`); entry child elements are unknown (open item EDR-06). Mapped to `properties`. |

The codec compares member names byte for byte except for the case-insensitive image extension of `AttachmentPreviews` entries, and requires only `eModel`. The order of the members has no meaning to the codec.

## 2. The `eModel` member

### 2.1 Layout

The member is one byte string in this order:

| Part | Size | Content |
| ---- | ---- | ------- |
| Comment line | 15 bytes | ASCII `;; HSF V<major>.<minor> ` and `0x0a`. |
| `I` record | 5 bytes | Tag `0x49`, then a `u32` little-endian. |
| `B` record | 26 bytes | Tag `0x42`, one flag byte, then six `f32` little-endian. |
| `B` record (20.90 and later) | 27 bytes | Tag `0x42`, one precision byte, one flag byte, then six `f32` little-endian. |
| `Z` record | to the end of the member | Tag `0x5a`, one zlib stream (§2.3), and the tail. |

The `B` record (and the short `b` record, tag `0x62`) carries an optional precision byte on stream version `20.90` and later: `0` selects single-precision `f32` coordinates; any other value is unsupported and refused. The flag byte selects the representation: `0` holds six `f32` little-endian values, the minimum corner `x y z` and the maximum corner `x y z` of a bounding box; `1` holds four `f32` little-endian values. The bounds values use the same coordinate unit as the vertices of the model stream (open item EDR-02). The `I` record holds a `u32` (values `0`, `4`, and `0x8004` occur; open item EDR-01).

Records follow in file order. Each starts with a tag byte, then the fields of that record, and the wrapper ends after the `Z` tag. A tag other than `I`, `B`, `b`, and `Z` is an error. Each record occurs at most once. At most seven records precede the `Z` tag (eight wrapper records including `Z`). The codec accepts any order of `I`, `B`, and `b` (including `b` before `B`, preferring `B` when both occur) and does not search for the `Z` tag. With the comment line, the `I` record, and the `B` record in this order, the zlib stream starts at offset 47 (15 + 5 + 26 + 1) before version `20.90` and at offset 48 (15 + 5 + 27 + 1) at version `20.90` and later; the layout table `docs/layouts/edrawings.toml` gives the offsets.

### 2.2 Stream version

The comment line states the HSF stream version. The codec maps the text `19.10` to the dialect `edrawings:hsf-19-10`, the text `18.00` to the dialect `edrawings:hsf-18-00`, the text `19.00` to the dialect `edrawings:hsf-19-00`, and the text `20.90` to the dialect `edrawings:hsf-20-90`. Every other version text is `edrawings:unknown`, and the record walker reads it with its declared `(major, minor)` version pair (defaulting to `19.10` if absent).

### 2.3 Zlib stream and tail

The zlib stream starts at the first byte after the `Z` tag. The stream ends with the Adler-32 sum, and its end is found by inflating, not by a stored length. If another `Z` tag immediately follows the end of a zlib stream, the codec inflates each consecutive `Z` block and concatenates the inflated bytes in order. The bytes after the end of the last zlib stream are the tail. The decoder transfers no tail byte (open item EDR-05). A tail other than one zero byte is kept out of the model and reported as `edrawings/stream.trailing-bytes`.

The inflated bytes are the HOOPS Stream Format body. Its first byte is `5b`, the ASCII character `[`. Section 3 gives the layout of the body.

The codec inflates under the session decompression caps. An inflated size above the per-expansion cap is a resource refusal, not a malformed file.

## 3. The model stream

The model stream is the inflated body of the `eModel` member. It is a sequence of HOOPS Stream Format records. Each record starts with an opcode byte. Every opcode has its own rule for the length of the record, driven by its flags and by the stream version pair `(major, minor)`, so the reader never searches for the next record. The walk from the first byte to the end record leaves no byte over.

### 3.1 Conventions

- All integers and floats are little-endian.
- A `pstr` is a `u8` length and that many bytes of text.
- A matrix is twelve `f32`: nine values for the three rows of a 3x3 block, then three values for the translation.
- A length is in metres by default. The codec multiplies coordinates and translations by `model_units=` when present and by `1000.0` otherwise (§3.8).
- In streams of version `20.90` and later, one precision byte (`0x00` for single precision) follows the opcode of `B`, `b`, `}`, `>`, `%`, `X`, `l`, `L`, `G`, `C`, `c`, `T`, `x`, `0x10`, `O`, `i`, and `S`. A non-zero precision byte stops the walk.

### 3.2 Stream layout

| Part | Content |
| ---- | ------- |
| Application header | `[`, declared `u32`, marker `0xbe`, structured header fields, `]` (§3.4). The decoder writes writer release, build string, and revision integer into source attributes (`hsf_writer`, `hsf_build`, `hsf_revision`) when present. |
| Camera / view | `}` (named view) or `>` (camera). |
| Attributes and tree | User options, line styles, segments, and references (§3.5). |
| Pause | One byte `0x01`. |
| Object store | Shells, repeat objects, and reopened segments (`s`) (§3.6–§3.9). |
| Application trailer | `[`, `u32` `9`, marker `0xbe`, `u32` revision, zero tail or DIB bitmaps, `]`, and `z` (§3.4). |

The reader accepts an application-data block `[` at offset 0 as the header and at a later offset as the trailer. The decoder does not depend on the order of the parts.

### 3.3 Records

| Opcode | Name | Operands after the opcode |
| ------ | ---- | ------------------------- |
| `[` | Application data | Header at offset 0, trailer at a later offset (§3.4). |
| `;` | Comment | Bytes through `0x0a`. |
| `I` | File info | `u32`. |
| `B`, `b` | Bounds | Optional precision byte, `u8` kind (`0` for 24 bytes, `1` for 16 bytes), bounds bytes. |
| `}` / `>` | View / camera | Optional precision byte, `u8` projection bits (`0x1c` selects up to 3 extra `f32`), `11 + popcount(projection & 0x1c)` `f32`, plus a `pstr` name for `}`. |
| `(` | Open segment | A `pstr` name. |
| `)` | Close | None. Closes a segment or reopened segment. |
| `s` | Reopen segment | `u32` object id; opens a scope closed by `)`. |
| `r` | Reference | `u32`. |
| `<`, `{` | Include, style | Before `20.90`: `u8` length and path; if the first byte is `0` and version is at least `11.50`, a `pstr` path and a `pstr` condition. From `20.90`: `0x00` and a `pstr` path. |
| `?` | Condition | Version at least `11.50`; length byte (`254` for `u16`, `255` for non-negative `u32`) and bytes. |
| `q` | Tag implicit | None. Assigns the next object slot id. |
| `U`, `0x16` | User option, wide | `u16` count (`0xffff` for non-negative `u32`), then `count` bytes (`U`) or `count` UTF-16LE code units (`0x16`). |
| `v` | User value | `u32`. |
| `n` | User index | Non-negative `u32` count, `count` `i32` indices, then `count` `i32` values. |
| `m` | User index data | Non-negative `u32` count, then `count` interleaved `(i32 index, u32 size, bytes[size])` entries. |
| `%` | Modelling matrix | Optional precision byte, twelve `f32`. |
| `$` | Texture matrix | Twelve `f32`. |
| `~` | Colour RGB | Colour mask (1 to 4 bytes; bit 7 chains), then RGB8. |
| `8`, `9` | Colour by index | Colour mask, then `u8` (`8`) or `u16` (`9`) index. |
| `0x0c` | Colour map | Format byte `0`, non-negative `u32` count (at most `65536`), `3 * count` RGB8 bytes. |
| `"` | Material | Colour mask, 1- or 2-byte channel mask (bit 7 chains; bits `0..=6`, `8`, `9`), then channel operands in bit order. Bits `0..=4` hold a length (`255` extends bit `0` to `u32`); length `0` precedes RGB8, non-zero precedes text. Bits `5` and `6` hold `f32`; bits `8` and `9` hold a `pstr`. |
| `V` | Visibility | Interleaved mask and value bytes: 1 byte each, plus `u16` each if mask bit 7 is set, plus 1 byte each (version at least `13.05`) if mask bit 23 is set. Bit 26 (`0x04000000`) is framed with no extra operand (EDR-03). |
| `H` | Heuristics | One or two `u16` mask words (bit 15 chains), matching `u16` value words, then enabled operands (`related_limit`, `internal_shell_limit`, `details`, `culling`, `ordered_weights`, `internal_polyline_limit`, `selection_level`, `culling_vector`, `culling_tolerance`). |
| `R` | Rendering options | One to three `u32` mask words (bit 31 chains), matching `u32` value words, then enabled operands (`hsr`, `technology_quantization`, `face_displacement`, `locks`, `fog_limits`, `debug`, `stereo_separation`, `stereo_distance`, `buffer_options`, `hidden_line`, `lod_options`, `transparency`, `depth_range`, `mask_transform`, `image_scale`, `simple_shadow`, `simple_reflection`, `image_tint`, `general_displacement`, `join_cutoff_angle`, `screen_range`, `display_list_level`). |
| `+`, `=`, `0x0e` | Marker size, line weight, edge weight | One `f32`; if negative, one unit byte (`0..=4`). |
| `-`, `0x0d`, `@` | Line pattern, edge pattern, marker symbol | `0xff` and a `pstr` name (version at least `11.60`), or an index (`u16` for `-`/`0x0d`, `u8` for `@`). |
| `J`, `j` | Line style, glyph | `pstr` name, `u16` definition length, definition bytes. |
| `f` | Font | Format `0`, `pstr` name, `u8` encoding, `pstr` lookup, non-negative `u32` data length, data bytes. |
| `F` | Text font | One, two, or four interleaved mask/value bytes, then enabled text-font operands. |
| `*`, `P`, `p` | Text alignment, face pattern, window pattern | One byte (`P` stops at `255`). |
| `W` | Window | Four `f32` (before `20.90`). |
| `O` | Clip region | Optional precision byte, `u8` options (`0`, `1`, or `5` from `18.00`), non-negative `u32` point count, `12 * count` bytes. |
| `!` | Selectability | One- or two-byte mask (bit 7 chains), then 5 bytes (10 when extended). |
| `0` | Priority | One `i32`. |
| `0x07` | Callback | `u16` length and bytes. |
| `h` | Handedness | One byte (`0` left, `1` right). |
| `t` | Texture | Extended `pstr` name and image name (`255` extends to `u32`), 1 or 2 `u16` flag words (bit 15 chains), then flag-selected operands. |
| `i` | Image | Optional precision byte, `3 f32` position, format word (`u8` before `19.00`, `u32` from `19.00`), `pstr` name, `u32` width and height, `u8` compression (`0` raw RGB/RGBA, `2` JPEG), payload, and for JPEG RGBA an alpha compression byte (`0` constant byte, `1` length-prefixed RLE). |
| `d` | Distant light | Three `f32`, plus one options byte from `11.70`. |
| `N` | NURBS curve | `u8` options, `u8` degree, non-negative `u32` count, control points, optional weights (bit 0), knots (bit 1, `count + degree + 1`), and start/end parameters (bits 2, 3). |
| `X`, `l`, `L`, `G`, `C`, `c`, `T`, `x` | Primitives | Optional precision byte, points (`X`/`T`/`x`: 1, `l`: 2, `L`/`G`: counted, `C`/`c`: 3 plus optional center from `12.15` when flag bit 0 is set); `T`/`x` add optional encoding (`x`), length-prefixed text (`254` for `u16`, `255` for `u32`), and from `10.02` an options byte (`1` adds a text region of 0–4 points). |
| `E`, `e` | Ellipse, elliptical arc | Three `f32` points (before `20.90`), plus two `f32` limits for `e`. |
| `0x10` | Poly-polyline | Optional precision byte, `u16` flags (bit 0 quantized, bit 1 explicit count, bits `8..14` axis modes), point count, primitive lengths (each at least 2), points, and restricted-axis values. |
| `M` | Grid mesh | `u8` flags (bit 0 quantized, bit 3 attributes), `u32` rows and columns (each at least 2), raw or quantized points, and optional attribute list (`3`, `17`, `27`, terminated by `0`). |
| `S` | Shell or null shell | See §3.6. |
| `&` | Repeat object | `u64` source id, `u64` own id, `u8` flag, twelve `f32` matrix. |
| `:` / `0x00` | Geometry attributes | `:` opens an attribute scope for the preceding geometry; `0x00` closes it. |
| `0x01` | Pause | None. |
| `z` | End | None. Depth and geometry-attribute scope must be closed, and no byte may follow it. |

An opcode or flag with no rule stops the walk with the byte offset, opcode, and flag value.

### 3.4 Application data blocks

The first `[` block at offset 0 carries a declared `u32` length, marker `0xbe`, four `pstr` values (writer release, build string, and two auxiliary strings), `flag0` (`0` or `1`), 64 bytes (`16` finite `f32`), and a `u32` internal revision. For revisions `44` and later, the remaining fields are `flag1` (`0` or `1`), 16 bytes, `include_path` (`pstr`), two blobs (`16` or `24`, then `16` bytes), active configuration (`pstr`), 2 bytes, a semicolon-terminated revision history string whose last entry equals the revision integer, an option byte, a third blob (`16` or `24` bytes), and a 48-byte tail (with 8 finite `f32` values at tail offsets `12..44`), closed by `]`. The end of the block follows from those fields and the closing `]`, without relying on the declared length (open item EDR-11). For revisions below `44`, the decoder keeps the writer release, build string, and revision integer and frames the block with the general bracket rule (`declared_length` plus 0 to 3 bytes followed by `]` and a known HSF opcode, or exact end of stream when the shortfall is zero). If a tail field check fails (unexpected `flag1`, blob size, revision history mismatch, or non-finite tail float) or revision `44` or later fails tail framing while the initial fields are valid, the decoder frames the block, keeps writer release, build string, and revision, drops `configuration` and `include_path`, and reports `edrawings/stream.trailing-bytes`. If an initial prefix field check fails (unexpected `flag0`, non-finite matrix float, or truncated prefix on a `0xbe` block), the decoder discards the header metadata and reports `edrawings/stream.trailing-bytes`. Non-UTF-8 header text assumes Latin-1 and stripped control characters are reported together under `edrawings/property.encoding-assumed`.

A later `[` block is the terminal envelope: declared length `9`, marker `0xbe`, and the `u32` revision (`44` and later). The plain form holds `12` zero bytes followed by `]z`. From revision `45`, a non-plain envelope holds a zero `u32`, a bitmap count, that many `(96-byte DIB carrier, u32 pixel length, BGR24 pixel bytes)` entries, a zero `u32`, and `]`. If a trailing `[` block fails these checks, the walker ends the stream there, keeps every earlier record, and reports `edrawings/stream.trailing-bytes`.

### 3.5 Segment tree

A segment has a name and holds records and other segments. The reader keeps the stack of open segments. A close without an open segment is an error, and an end record inside an open segment is an error. The depth limit is 256.

The instance tree is below the segment `includes`. It has these nodes:

- `assempart<N>` and `instance<N>` are placed instances. Each holds a `part` segment or a direct include record `<` of a body path. The `part` segment (or the node itself when no `part` segment is present) holds the matrix `%` and one or more includes `<` of body paths. A node without a matrix is placed at the identity. If a placed instance node also holds child nodes, the children keep their own placement and the decoder charges `edrawings/structure.placement-ignored`.
- `subassem<N>` is a sub-assembly. It holds nodes. Sub-assemblies carry no matrix in standard model streams; if a sub-assembly carries a matrix, the decoder records it on the sub-assembly occurrence and reports `edrawings/structure.subassembly-placement-assumed`.

A top-level `config<N>` segment (with `N` a canonical non-negative integer) holds one saved configuration. A configuration segment with a direct visibility record whose low 26 mask bits are set and whose value is `0` is inactive. When multiple configurations exist, the single configuration without that marker is active. The leading application block also stores an internal configuration identifier (such as `Config-<k>`), which can differ from both the segment number and the saved configuration name; the decoder uses it only as a fallback when visibility records do not select a unique configuration and it matches exactly one configuration name.

A node may hold a `U` record with `name=`, `mbd_comp_name=`, or `display name=` fields, a `UserIndexData` (`m`) record with key `name`, and a `reference` segment. The `reference` segment holds the segments `refname` and `path`, may hold a `configname` text slot (the referenced part or sub-assembly configuration name), and may hold a `refname=` option. Each slot segment holds a text slot. A node may also hold `name`, `fulldescriptionname`, and `componentdescription` child segments with text slots. A `reference` segment directly under the root, the active configuration, or `model_root`, or a `UserIndexData` (`m`) record on the root or `model_root` segment, names the document. Node names use a canonical non-negative decimal suffix (`assempart<N>`, `instance<N>`, or `subassem<N>`). A `displaystates` segment is read directly under the root or the active configuration. Repeated `config<N>` or display-state segment names are disambiguated with a deterministic suffix and reported as `edrawings/model.object-invalid`.

A library body is a segment whose name holds `/shared/body` (with an optional trailing `/sub<N>` component) and starts with `/include library/` or with `../`. The relative form is a chain of `../` components that ends in `<name>_include/shared/body<N>`. A path whose leading `../` count equals the depth of the enclosing segment plus one resolves under `/include library/`. Otherwise it resolves against the open segment path stack and the header include base. The first instance in stream order that uses a body defines it inside its `part` segment (or directly inside the node), even when that instance sits in an inactive `config<N>` segment. The definition holds the colour `~` and sub-segments. Each sub-segment holds shell placeholders. Further instances of a body, including instances in the active configuration, hold only the include `<`. The decoder indexes library body definitions and their sub-segment appearances across all configurations while building structure, occurrences, and display states from the active configuration only. If a later segment repeats an already-defined canonical library body path, the decoder merges its slots into the earlier body entry and reports `edrawings/model.object-invalid`. An include record outside node and `part` segments is not applied and is reported as `edrawings/model.object-invalid`.

In a drawing with more than one `sheet<M>/view<K>` whose `3dmodel/includes` subtree holds assembly or instance nodes, each such view becomes a group node owning the nodes below it. In a single-view drawing, part, or assembly, the nodes below `includes` sit directly below the root definition.

### 3.6 Object slots and shells

Every `q` takes the next object id, from 0. The k-th `q` of the stream refers to object k of the stream. A repeated id is reported, and the first object is kept. The scene builder assigns the slot kind from the preceding record: a null shell marks a shell slot, a visibility record marks a text slot, and a texture record marks a texture slot. A close or another `q` keeps the previous kind.

A shell record (`S`) starts with an optional precision byte (from `20.90`), a `u8` `flags`, and when `flags & 0x80` is set a `u16` `extended_flags`.

- When `extended_flags & 0x02` is set, the record is a null shell (for example `S 90 02 00 00`): only a `u8` `lod` follows.
- Otherwise, `refinement_index` (`u32`, used as the object id) follows when `flags & 0x10` is clear, then a `u8` `lod`.
- When `flags & 0x40` is set, the faces are a connectivity stream (scheme `5`, length-prefixed header layout `2` with opcode, table, and point sections). When `flags & 0x01` is clear, `vertex_count` raw `f32` triples follow the stream.
- Otherwise, the points are either quantized (when `flags & 0x01` is set: scheme `1`, count, 6 `f32` bounds, bit width `2..=31`, packed length and bytes) or raw (non-negative `u32` count and `12 * count` bytes), followed by face encoding `1`, byte length, index width (`8`, `16`, or `32`), and strip index bytes. A face list holds at least the 1-byte index width (a zero-byte face list is rejected); zero index bytes after the width hold zero triangles.
- When `flags & 0x08` is set, an attribute list terminated by `0x00` follows (§3.6.1). Each attribute family occurs at most once.

The index width is 8 when every vertex index and every strip length is at most 255 (up to 256 vertices when no strip holds more than 255 indices), 16 when either exceeds 255 and both are at most 65535, and 32 when either exceeds 65535. A strip of n indices gives n - 2 triangles. Triangle i of a strip s is (s[i], s[i+1], s[i+2]) for even i and (s[i+1], s[i], s[i+2]) for odd i. Every triangle is counter-clockwise seen from outside, and each inner edge of a closed body is used once in each direction. A strip index outside the shell, a strip longer than the list, or another width makes the shell invalid. The decoder leaves an invalid shell out of its body and reports it.

A rectangular grid record (`M`) stores `rows`, `columns` (each at least 2), and `rows * columns` positions in row-major order. It carries image textures and is not decoded as a body surface.

One shell is the display mesh of one surface patch. Shells do not share vertex indices, so the decoder welds points by position to rebuild the adjacency. Shells of neighbouring surface patches tessellate their common curved edge independently: a vertex of one shell can lie on an edge of the other shell instead of at one of its vertices (a T-junction). Copies of one point differ by about one single-precision step of the coordinate.

### 3.6.1 Shell attributes

When `flags & 0x08` is set, attribute entries follow the faces until a `0x00` byte:

| Opcode | Family | Payload |
| ------ | ------ | ------- |
| `1` | Compressed normals | Scheme (`1` trivial XYZ, `7` trivial polar, or `3` table codes at `7.00`), bit width (`2..=31`), packed length, packed bytes. Scheme `7` stores quantized polar `(theta, phi)` pairs packed MSB-first in little-endian `u32` words (`4 * ceil(2 * N * bits / 32)` bytes), with `theta` in `[-pi, pi]`, `phi` in `[0, pi]`, and unit normal `(sin(phi) cos(theta), cos(phi), sin(phi) sin(theta))`. |
| `17` | Raw normals | `vertex_count` `f32` XYZ triples (decoded as scheme `0`). |
| `3` | Quantized vertex parameters | Scheme `1`, width (`3` before `11.75`, else `u8`), `2 * width` `f32` bounds (minimum vector then maximum vector), bit width (`2..=31`), packed length, packed bytes. |
| `27` | Float vertex parameters | `u8` width, `vertex_count * width` `f32` values. |
| `28` | Opaque float vertex attributes | Same framing as `27` (widths `2` and `5` observed; EDR-03). |
| `5`, `7`, `9` | Vertex colours | Face, edge, or marker colours: scheme `1`, `8` bits, packed length, packed RGB bytes. |
| `99` | Entity metadata | Nested `U` and `0x16` user-option records (such as `swfaceid=<decimal>`) terminated by `0x00`. |

Vertex normals are optional: if a shell has an unsupported normal encoding or a malformed normal array, the decoder keeps its points and triangles, leaves its display mesh without shading normals (`List`), and reports one `edrawings/model.shell-invalid` loss.

### 3.7 Shell instances

An `&` record has the opcode, a `u64` source id, a `u64` own id, one byte, and a matrix. The source is a shell. The instance uses the strips of the source and applies the matrix to its points. The matrix is local to the body. The matrices can have a negative determinant, and then a change of the winding makes the body inconsistent. The decoder never changes the winding of an instance. The decoder resolves one level. An instance of an instance is invalid. The decoder holds object ids in 32 bits. A larger own id stops the walk with the loss `record.undecoded` (§4.1).

### 3.8 Matrices

A matrix `%` or `&` is applied to a row vector: `p' = p * R + t`, where R is the 3x3 block and t is the translation. The rows of R are the images of the basis vectors. When both a node segment and its `part` child carry a matrix `%`, the decoder composes them in row-vector order: `p' = (p * M_part) * M_node`. When one node or `part` segment holds more than one matrix `%`, the decoder keeps the first matrix and reports any later non-identity matrix as `edrawings/structure.placement-ignored`. A `part` matrix whose product with the node matrix exceeds the `f32` range is not applied and is reported with the same code. A non-identity matrix on a library body segment, inside a library body, or on an intermediate segment between a node and its include (outside `part`, excluding drawing `view*/2dmodel` subtrees and `view*/3dmodel` segments consumed by §3.12) is not applied and is reported as `edrawings/structure.placement-ignored`. The decoder replaces a rotation that the `f32` values round by the nearest exact rotation in the placement of an occurrence, a text, or a picture. An occurrence matrix that mirrors, scales, or shears stays as stored. Sub-assembly nodes carry no matrix in standard streams; if one does, the decoder keeps it as the transform of the sub-assembly occurrence and charges `edrawings/structure.subassembly-placement-assumed` (open item EDR-30).

Streams store lengths in metres by default (`1000.0` millimetres per unit). An exchange-based writer stores lengths in the authored unit and declares the factor in `model_units=` (millimetres per unit) on the root segment or on `includes`. The decoder multiplies vertices and translations by `model_units=` when a valid positive finite value is present, and otherwise by `1000.0`. If an exchange-based writer (build string starting with `HoopsExchange`, or a stream carrying `hefiletype=`) omits or writes an invalid `model_units=`, the decoder charges `edrawings/structure.units-assumed`. The `length=` option (`3` for `mm`, `8` for `in`, `10` for `ft`) sets only the declared document unit symbol; coordinates remain in metres unless `model_units=` is present.

### 3.9 Reopened segments, colours, names, and display states

A reopened segment is `s` and a `u32` id; it opens a scope that the next `)` closes. Inside it, text records (`x` with encoding `5` UTF-16LE, `10` UTF-8, or `T`) supply the stored text for `id`. Image records (`i`) and geometry primitives (`X`, `l`, `L`, `G`, `C`, `c`, `E`, `e`, `0x10`, `M`) inside a reopened segment count as annotation objects (at most one per reopened segment).

The display name of an instance uses the first non-empty value from:

1. `refname` text slot inside `reference`;
2. `name` text slot inside the node;
3. UTF-8 `name` entry inside a `UserIndexData` (`m`) record on the node or its `part` child (`count: u32` LE, then `count` entries of `(key: [u8; 4], len: u32 LE, value: [u8; len])`, key `name`, optional trailing NUL byte);
4. `name=` user option on the node (preserving commas inside backticks);
5. `refname=` user option on `reference`;
6. last `/`-separated component before `@` of `mbd_comp_name=` on the node;
7. `display name=` user option on the node;
8. the node segment name.

The document name is the text of the `refname` slot of the top-level `reference` segment, else the UTF-8 `name` entry of `UserIndexData` (`m`) on the root or `model_root` segment. The decoder does not read the `path` slots, because they hold file paths of the author.

The segment `displaystates` holds a `U` record naming the active state with `current=`, else `current_linked=`, else `default=`, else `default_linked=`, and one child segment per display state. Each state segment may carry a display name in its `name=` option or a child `name` text slot. A display state holds one component segment per node with a `U` record of `path=` and `vis=on` or `vis=off`. The decoder normalizes `path=` to the suffix after `/includes/`, matches it against the node hierarchy from `includes` using parent links (falling back to the bare segment name only when that segment name is unique in the active configuration), and reuses that single matcher for visibility, active-state appearances, and non-current display-state arrangements. If a path prefix is ambiguous (more than one node shares that path), matching stops as ambiguous without falling back to a shorter suffix. Unmatched component entries, ambiguous component entries, and entries targeting nodes without an emitted occurrence are counted under `edrawings/structure.display-states-dropped`.

### 3.9.1 Text options

A user option is a list of `key=value` fields separated by commas. A value that starts with a backtick ends at the next backtick and may hold commas. The `name` field gives the name of a node, whatever other fields the option holds (for example `mbd_comp_name`, `showbits0`, and `componentdescription`). `U` and `0x16` options have the same fields.

### 3.9.2 Annotations, hole markers, mass properties, properties, and picture carriers

Display units sit in the root user option (`length=3` for millimetres, `length=8` for inches, `angle=0` for degrees).

- **3D annotations.** `dim_annot` holds `dim*` and `annot*` segments under `/configN/sheetM/viewK/2dmodel/dim_annot`. Each segment carries metadata options (`annot_view_id`, `annotdimcategory`, `entitytype`, `faceids`, `edgeendpts`, `annottextscalefactor`, `3dviewname`, `mbvname`, `n`), stored in `native_options` and `source_settings` under the `edrawings:` prefix. An optional `flip*/r/t` chain (`r` carries `n=` and `u=` plane vectors) and `textseg*` matrices compose in row-vector order onto each reopened `x` text anchor (position in metres). When an annotation segment carries more than one `%` matrix, only the first applies and each additional non-identity matrix charges `edrawings/structure.placement-ignored`. A matrix whose product with the outer matrices exceeds the `f32` range is not applied and charges the same code. Non-unit scale or reflection on a text matrix charges `edrawings/annotation.not-transferred`. Font records `F` (`size_units=6` gives object-space height in metres) set style. A single-line text takes a typed `PmiDimension` (`Linear`, `Radius`, `Diameter`, or `Angular`) only when its segment name is `dim<N>`, `entitytype` is `0:`, `annotdimcategory` is `1:` or `2:`, and its unit is known; every other text (including `annot*` notes, labels, multi-line text, or numbers without that metadata or unit) stays a `Presentation` note. Undecodable `Text` records do not stop lookup of later records in the same reopened scope and are counted in `edrawings/annotation.text-dropped`. Annotations with neither text nor position are counted in `edrawings/annotation.not-transferred`.
- **Hole markers.** `hole markers` holds `axis<N>` segments in the active configuration carrying `diameter=` in metres (either before or after the child `star` segment), a line side object giving the position and axis, and a `star` marker side object giving a fallback position. An instance option `axislineseg=<N>` links the marker to that instance occurrence when only one active-configuration node states `<N>`; shared axis numbers fall back to the root definition and charge `edrawings/annotation.not-transferred`. Hole markers in non-active configurations and empty `axis<N>` markers are counted once in `edrawings/annotation.not-transferred` without counting their side objects a second time.
- **Mass properties.** `/configN/massprops` stores SI values covering the visible components of the configuration only (hidden components with `visible: false` are excluded from the stated volume, area, mass, and centre of mass): `mass` (kg), `volume` (m^3), `area` (m^2), `grav_center_{x,y,z}` (m), principal moments `px`, `py`, `pz` (kg*m^2), principal axis unit vectors `lx_{x,y,z}`, `ly_{x,y,z}`, `lz_{x,y,z}` (rows of the rotation from target axes to principal axes), centre-of-mass inertia tensor `lxx..lzz` (not transferred), origin inertia tensor `ixx..izz` (not transferred), and an optional `material` string. The decoder keeps stated values without replacing them with computed ones, maps `mass`, `center_of_mass`, `inertia`, and `material` to `MassProperties` and `PhysicalMaterial` (leaving unstated density unset), and maps `volume`, `area`, and `grav_center` to cached `DeclaredMeasure` records. Only the first `massprops` segment in the active configuration (or root when no configuration exists) is emitted and targets the root definition; additional non-active or duplicate `massprops` segments report `edrawings/property.mass-properties-config-dropped`.
- **Stream properties.** `documentproperties` holds document-level key-value options when populated. Instance and sub-assembly nodes carry metadata options (`componentdescription`, `componentreference`, `refconfigname`, `mbd_comp_name`, `fulldescriptionname`, `display name`, `hx3d_type`, `__step/productname`, `__step/productid`, `defaultdisplaymode`) and child text slots (`reference/configname` mapped to `refconfigname`, `fulldescriptionname`, `componentdescription`, and a `name` slot whose trimmed text differs from `refname` mapped to `display name`), mapped to `SourceAttribute` records on the occurrence (or root definition in single-part mode). A `name` text slot identical to the already-emitted `refname` text slot is deduplicated without loss. Narrow `U` options carry no code page; non-ASCII bytes assume Latin-1 and report one aggregated `edrawings/property.encoding-assumed` loss for the model stream when the decoded option string is used.
- **Attachments.** `attachments.xml` is parsed with XML element rules (ignoring XML comments and decoding non-UTF-8 manifests as Latin-1 with `edrawings/property.encoding-assumed`) and lists `<Attachment>` entries (`Type`, `File_Archive_Path`, `Configuration_Name`, `Preview_Image`) stored inside `Attachments.zip` (plain or preceded by the 92-byte archive prefix) and `AttachmentPreviews`. Embedded files and preview images become document `Asset` records with `SourceAttribute` records for type, configuration name, and uncompressed byte count (reporting sizes above `i64::MAX` as dropped). Legacy non-UTF-8 entry names in `Attachments.zip` match against the manifest after mapping CP437 characters back to Latin-1; ambiguous normalized matches are not guessed. A missing, unreadable, malformed, or empty manifest beside an existing `Attachments.zip`, and missing preview images, charge `edrawings/attachment.not-transferred`. Each attachment loss message lists at most the first five dropped items and the remaining count. Retained byte charges precede payload copies.
- **Sketch picture carriers.** `sketchbitmaps/sketchbitmap*` in the active configuration holds a placement matrix, a rectangular grid mesh, and a texture reference naming an embedded `i` image side object. These carriers never become geometry bodies; recognized JPEG and PNG images become embedded `Asset` records referenced by `PresentationForm::Image` annotations. Non-unit scale or reflection on the placement matrix leaves only its origin and charges `edrawings/annotation.not-transferred`. Sketch picture carriers in non-active configurations and carriers naming an ambiguous duplicate image payload charge `edrawings/annotation.sketch-bitmap-dropped`; duplicate image names with differing payloads also charge `edrawings/annotation.not-transferred`.
- **Unsupported constructs.** The neutral model has no record type for saved views (`namedviews/nmvw_*`, `annotviews/anvw_*`, `pzmatrix`), cameras (`}` and `>`), section planes (`sectionplanedata`), populated markups and reviews (`reviews`, `sheetreviews` holding child segments or content records, `comment*`, `*.markup`), exploded states (`explviewname`), or animation timelines (`animations/animation*`). Empty `reviews` and `sheetreviews` placeholder segments containing only HSF display-state boilerplate (`H`, `V`, `R`, colours) carry no review data and report no loss. Each non-empty kind reports its own loss note with counts.

### 3.10 Limits

The reader refuses or stops on streams that exceed these limits: at most 128 consecutive compressed `Z` blocks; segment depth 256; 1000000 segments; 8000000 object slots; 8000000 objects (and separately 8000000 reopened scopes and 8000000 text objects); 2^24 vertices in a shell, grid, curve, primitive, or poly-polyline batch; 65536 colour map entries; 16777216 image pixels; 1000000 user-index or poly-polyline items; 64 terminal trailer bitmaps (each at most 4096 pixels per side); 4090 bytes declared in the leading application block. Duplicate object records past the first 1000 are counted in one aggregate loss note instead of emitting individual give-up parts. The B-rep builder limits the mesh of one body to 5000000 triangles, 15000000 points, and coordinates within 1000000000 mm, and caps nesting ray tests at 2^27 before falling back to bounding-box plus larger-volume containment. The segment tree drops unread record kinds without storing them and charges kept records, segments, objects, reopened scopes, and texts to the session retained-bytes and entity limits. Structural extraction charges configurations, display states, display components, tree nodes, library bodies, and interned path-table entries to the session retained-bytes limit. The decoder charges the entities and the retained mesh bytes to the session.

### 3.11 Appearance, materials, textures, and `materials.xml`

Record framing follows the general version-driven rules of §3.1–§3.9 for every stream version. Structural extraction applies one rule set to every stream version and writer without version switches, reading `model_units=`, `UserIndexData` names, `defaultvisibility=off`, and `current=` / `current_linked=` / `default=` / `default_linked=` display-state selection whenever present. Appearance extraction reads materials, colours, `defaultcolor=`, `defaulttransmission=`, textures, and `materials.xml` once using a single precedence rule shared by single-instance parts and assemblies: the colour, material, and texture nearest to the geometry win (`bodyNsubM`, then `bodyN`, then active display state, then node) unless the node sets the face colour lock (`R`, `locks & locked & 0x04` and `cm & cv & 0x01`). When the node locks the face colour, the active display state (`color` and `transmission` on components of the active `displaystates` entry; `current=` or `current_linked=`, else `default=` or `default_linked=`) and the node appearance (`~`, `"`, `defaultcolor`, `defaulttransmission`, indexed colour, texture, or `materials.xml` node entry) take precedence over `bodyNsubM` and `bodyN`. Textures (`t` and `i` records, with `$` texture matrices and shell vertex UV coordinates from attribute opcode `3`, `27`, or `28`) apply over the diffuse colour, which remains as `base_color`. A node that overrides only texture (without colour or transmission) binds to its occurrence. On assemblies, occurrence bindings and non-current display-state arrangement appearances take `Outer` precedence when the node locks face colour (and, for occurrence bindings, states a colour) and `Nearest` otherwise. A sub-segment forms a distinct face group whenever its resolved appearance differs from the body in base colour, material name, properties, or textures (including when the body itself carries a texture).

In `"` material records, channel bits `0..=6` select diffuse, specular, mirror, transmission, emission, gloss, and index of refraction. Transmission and `materials.xml` `Transparency` use `0` for opaque and `1` for transparent; CADIR `Color.a` stores opacity (`1 - transmission`). When an occurrence overrides only transparency without stating a colour, it inherits the diffuse colour of the body below it. Text or texture values in the specular, mirror, transmission, and emission channels are not transferred and charge `edrawings/appearance.texture-reduced`.

`materials.xml` holds `<Materials>` with `<Entity name="...">/<Material>` entries containing `<MaterialProps>`, `<RVAppearanceProps>`, and optional `<TextureProps>`. `<MaterialColor1>` and `<MaterialColor2>` store RGB floats on `0..=255`; the reader normalizes them to `0..=1` and prefers `<MaterialColor2>` over `<MaterialColor1>`. Duplicate `<Entity>` elements whose contents differ from the first keep the first and charge `edrawings/appearance.override-dropped`. Directory prefixes of texture file names are stripped to their basename.

Image records (`i`) use a 1-byte format word before version `19.00` (including `18.00`) and a 4-byte format word from `19.00` onward. JPEG payloads and PNG payloads are stored as embedded image assets cached by stream record offset; image bytes are charged to the decode budget before copying. Image lookup checks the owning segment and any uniquely resolved style target before global fallback. Style references resolve through one parent/child index by exact path (matching a literal slash-containing segment name under the owning segment directly when present, otherwise walking `/`-separated components from the root or owner), caching results per `(owner, reference)` and rejecting ambiguous matches without suffix fallback. Empty image payloads, conflicting duplicate image names on global fallback, ambiguous style references that match more than one segment, and textured bodies with missing or partial shell UVs charge `edrawings/appearance.texture-reduced`. Inactive `config<N>` subtrees are skipped for node and display-state appearances (their display-state appearance overrides are counted in `edrawings/appearance.override-dropped`), while library body definitions nested inside them remain indexed for body and sub-segment appearance resolution; `0x0c` colour maps are validated (`format == 0` and payload length) and scoped to their segment subtree so they do not leak to sibling segments.

Shell vertex texture coordinates come from attribute opcode `3` (quantized parameters within minimum/maximum float bounds; sequential bytes for 8-bit width-3 entries, MSB-first 32-bit packed words otherwise) or opcodes `27` and `28` (raw `f32` values). Attributes `3` and `27` take precedence over opaque attribute `28` when both appear on a shell. Entity metadata skipping for attribute `99` accepts extended `0xffff` 32-bit lengths on `U` and `0x16` options.

### 3.12 Drawing sheets

A root child named `sheet<N>` (where `<N>` is a canonical non-negative decimal integer without leading zeros) is a drawing sheet when it carries a `fit width` or `fit height` user option or owns a `view<M>` or `borderview<M>` child (also canonical non-negative decimal integers) that contains a `2dmodel` segment. Sheets are emitted in ascending `<N>` order, and views and border views in ascending `<M>` order. A `sheet<N>` segment without `fit width`/`fit height` and without any `2dmodel` child is not treated as a drawing sheet.

- **Sheet size and name.** The sheet name comes from the `name=` user option or from the text slot attached to a closed `name` child; `SetSheet.number` is left unset because the stream stores no separate sheet number. `fit width` and `fit height` are metres; the axes swap so that sheet width is `fit height * 1000` mm and sheet height is `fit width * 1000` mm. Because the option names state the opposite axes and no stream field confirms the order, the decoder charges `edrawings/drawings.sheet-size-assumed` (EDR-22). When those options are absent, the sheet size is omitted.
- **Border template.** All `borderview<M>` children with a `2dmodel` segment combine their geometry into one `Template` holding the border curves in sheet millimetres. Its size is left unset so it never conflicts with `Sheet.size`. Their text records are emitted as `PmiAnnotation` notes placed on the owning sheet.
- **Views, matrices, clips, and links.** A `view<M>/2dmodel` segment's first `%` matrix uses the row-vector convention of §3.8. When its linear part is a positive uniform similarity, it gives the view scale `hypot(r0, r1)`, rotation `atan2(r1, r0)`, and position `(tx, ty) * 1000` mm on the sheet, leaving view curves in the unscaled view frame (mm). When its linear part is mirrored, sheared, or non-uniform, the decoder bakes the linear part into the view geometry, leaves `View.scale` and `Placed.rotation` unset, keeps the translation on `Placed.position`, and charges `edrawings/drawings.view-transform-baked`. A non-finite root matrix drops the view placement and charges `edrawings/drawings.item-dropped`; any additional non-identity `%` matrix on the `2dmodel` root charges `edrawings/structure.placement-ignored`. Nested `%` matrices below `2dmodel` compose onto curves and texts inside those sub-segments. Where the product exceeds the `f64` range, these items are omitted and charge `edrawings/drawings.item-dropped`. Columns 0 and 2 of a `view<M>/3dmodel` `%` matrix give `x_direction` and `direction`; where the two are parallel, the view keeps `direction` alone and charges `edrawings/drawings.item-dropped`. An `O` clip region on `view<M>/3dmodel` wraps the view in a `Clip` centred on the clip bounds; non-rectangular clips use the axis-aligned bounding box and charge `edrawings/drawings.clip-approximated`. `viewlink=sheet<S>/view<V>` user options on segments link derived views to their parent view when doing so creates no cycle; label capture reads text only from `hyperlink*` segments. Inferring `Detail` or `Section` from label text charges `edrawings/drawings.derivation-assumed` (EDR-27); valid links whose target is missing, cyclic, or whose label matches neither kind charge `edrawings/drawings.item-dropped`. When `3dmodel` contains emitted structure nodes, `view.shows` references those occurrences (or the sole product definition when no occurrences exist).
- **Curves.** Reopened side objects bound by `q` immediately after `)` inherit the style state of the closed segment. `l` becomes `Line`; `L` becomes `Polyline` (or `Line` for two points); `G` becomes a closed `Polyline`; `0x10` poly-polylines (raw and quantized 32-bit LE MSB-first packed coordinates with restricted-axis modes) split into `Line` (length 2) and `Polyline` (length 3 or more); `C` and `c` compute exact 2D `f64` circumcircles as `Circle` and `Arc`; `E` and `e` map orthogonal axes and `[0..1]` turn limits to `Ellipse`; `N` builds polynomial or rational `PcurveNurbs` curves. Sub-ranges on `N` and non-orthogonal conjugate axes on `E`/`e` are dropped with `edrawings/drawings.item-dropped`. Patterns named `edw-dashed` set `CurveVisibility::Hidden`; segments under `hole markers` and patterns named `edw-center` set `CurveSource::CenterLine`. Markers (`X`) and non-uniform or non-orthogonal conic transforms (unequal scale or shear; reflections are preserved) are dropped with `edrawings/drawings.item-dropped`. Curve colour (from `~` or `0x08` indexed into a `0x0c` RGB colour map), line weight, line pattern, and layer are grouped into `edrawings.curve_style` `SourceAttribute` records on the owning `View` or `Template` (plus `edrawings.line_style` on the document for `J` definitions), and `edrawings/drawings.style-dropped` is charged because `DrawingCurve` has no typed style fields. Drawing curve, text, clip, and image allocations and emitted entities are charged to the decode context incrementally.
- **Texts and layers.** Text payloads are decoded strictly (`None` ASCII, `0` Latin-1, `5`/`8` UTF-16LE, `6` UTF-32LE, `10` UTF-8) without inserting replacement characters; invalid payloads charge `edrawings/drawings.item-dropped`. `reference/path`, `refname`, and `name` slots are excluded from drawing text emission. Font family, rotation (degrees, overridden by text-region baseline direction when two or more region points exist), and height (when `size_units` is `0` or `6`, metres to mm) come from `F`; alignment byte `0xa5` maps to left-baseline (EDR-23) and standard low-nibble alignment codes `0..=8` with high nibble `0..=3` map to their corresponding anchors. Texts emit as `PmiAnnotation` notes placed on the owning `View` or `Sheet` in that drawing's sheet-scale frame, with text colour in `edrawings.text_colour`. Segments named `layer*` emit deduplicated `PresentationLayer` records containing text PMI items and curve `PresentationItem::Source` ids; conflicting visibility values across sheets keep the first value and charge `edrawings/drawings.style-dropped`.
- **Bitmaps.** Compressed JPEG or PNG `i` image records inside drawing segments emit embedded `Asset` records attached to the owning `View` or `Template`. Raw/unsupported `i` records, `Grid` (`M`) records inside reopened drawing segments, and placeholder segments under `textures/perview/` (2x2 `Grid` and `Texture` records with no pixel payload in the model stream) charge `edrawings/drawings.bitmap-missing` with the count (EDR-25).

## 4. Mapping to CADIR

The stream holds display meshes and no exact surfaces. The decoder builds a faceted B-rep for each library body that an instance uses.

1. All shells of the body are decoded once and joined. Their points are multiplied by `model_units=` (or `1000.0` when absent) into millimetres in the frame of the body, and the strips give counter-clockwise triangles. A trailing `/sub<N>` segment after a `body*` segment is removed when naming the body. Each built body emits one display `Tessellation` containing its positions and triangles (compacting unreferenced non-finite vertices when present), stored vertex normals (`ShadedList`) when every referenced vertex supplies usable normals (and no shading normals, `List`, otherwise), per-triangle colours when sub-segment colours differ from the body colour and every triangle in the body has a colour, and vertex UV coordinates with triangle texture assignments when textures and UVs are present. When a textured body has some shells without readable UVs, those vertices receive `(0, 0)` and `edrawings/appearance.texture-reduced` is charged; when no shell has readable UVs, mesh UVs and texture assignments are omitted and `edrawings/appearance.texture-reduced` is charged. When a tessellation colour, UV, or texture-assignment attachment fails validation, only that attachment is dropped and charged with its loss code.
2. The B-rep builder welds points that are closer than 1 micrometre (or 8 single-precision steps of the largest coordinate when that is larger), drops degenerate triangles (repeated corners or area below 1e-10 square millimetres), splits every degree-1 open edge at the open-edge vertices that lie on it (within 10 micrometres) so that T-junctions close, merges degree-1 open-edge end points that are closer than 25 micrometres so that cracks close, pairs the triangles around an edge that more than two triangles share when they alternate in direction (allowing a coincident opposite-direction pair when the pairing introduces no zero-volume closed component), joins the triangles into components through paired edges, reduces exact opposite-winding triangle pairs in zero-volume closed components to a single side so double-sided surfaces remain once as open sheets, keeps every remaining zero-volume closed component and every open component without dropping slivers, reverses a closed component whose signed volume has the wrong sign for its nesting (except voids thinner than two plane tolerances, which keep their winding and geometry), merges coplanar triangles into planar faces with straight edges (a planar patch that covers part of its plane twice becomes one face per triangle), removes faces whose only loop collapses to two coedges by joining their neighbours, and groups the faces of each component into one shell. A closed component that lies inside no other closed component is an outer shell with a positive signed volume and its own region. A closed component that lies inside one other closed component is a void shell with a negative signed volume; it is a further shell of the region of the component that holds it. Containment counts the closed components that enclose a point of the component, so a solid inside a void is an outer shell of a further region. A body whose edges are all shared by two triangles of opposite direction, with usable volume and at least four faces in each closed shell, is a solid. Any other body is a sheet. Features smaller than 50 micrometres need the finer weld, because a coarser weld collapses them into degenerate triangles. A body that is a sheet after this build and welded at least one point tries a second weld distance of 1 nanometre (raised to 8 single-precision steps of the largest coordinate when that is larger) only when that distance is strictly smaller than the first; the second build replaces the first only when it is a solid. A plate as thin as 1 micrometre welds flat at the first build, and the second build keeps it. The decoder does not join sheet bodies and does not add the missing faces (open item EDR-19).
3. A file with one instance and no sub-assembly is a plain part. It has one part definition that holds the body, and no occurrence. The matrix of the instance moves the points of the body. A matrix with a negative determinant reverses the triangles.
4. Any other file is an assembly. Each distinct list of bodies (body set) of an instance has one part definition that holds one CADIR body for each body of the list, and all instances with that list use the definition. A body that more than one body set lists has one CADIR body for each such set, built from the same shells, with the same name and colour, so that each CADIR body has one owning definition. The assembly has one group definition, and each sub-assembly has one group definition. A sub-assembly occurrence has the transform of its matrix when it holds one (§3.8), and the identity transform otherwise. An instance occurrence has its matrix with the translation in millimetres. The CADIR transform has the column-vector form, so row i of its linear part holds the i-th element of each row of R.
5. Geometry, definitions, and occurrences come only from the active configuration. Every saved `config<N>` segment is listed in `design.configurations` with its name and stream position, and the active configuration is stored in the design scope's `active_configuration`. Bodies owned by definitions spanned by the scope are listed in `unproduced` because the stream has no feature history. When more than one configuration exists, the decoder charges `edrawings/structure.configurations-reduced`.
6. The names of the occurrences follow the precedence of §3.9. In the base model, an occurrence's `visible` value comes from its own listing in the active display state (charging `edrawings/structure.visibility-inferred` if a listed ancestor states the opposite value), else for a leaf from `defaultvisibility=off` (inferred), else from a node-level visibility record hiding all geometry, else for a leaf from the nearest listed ancestor (inferred). For assemblies, each saved display state of the active configuration becomes a `display` arrangement in `design.arrangements` with per-occurrence `visible` overrides, and the active display state is added to the active configuration's `active_arrangements` (or to the scope's `active_arrangements` when no configuration is defined). Non-visibility fields other than display-state colour and transparency overrides (§3.11), or display states belonging to inactive configurations, are charged with `edrawings/structure.display-states-dropped`.
7. Appearance resolution follows §3.11 for every stream version. Each input triangle carries its sub-segment group id into the B-rep builder so planar region merging never crosses a group border when a sub-segment differs in base colour, material name, properties, or textures; groups survive edge splits and component rewrites, and each emitted face receives its colour and face appearance binding directly from its group id. Body colours and material channels map to CADIR `Appearance` records bound to each body. Occurrence colour, transparency, or texture overrides that differ from any body of the occurrence bind to `Occurrence` without copying body geometry (taking `Outer` precedence when the node locks face colour and states a colour, and `Nearest` otherwise). Embedded textures attach as `Asset` records with UV coordinates and texture assignments on the body's single display mesh when present; unmapped texture metadata, empty image payloads, conflicting duplicate image names, ambiguous style references, non-diffuse channel text or texture values, missing or partial shell UVs, non-embedded external images, separate alpha planes, raw pixel buffers, or non-planar texture matrices charge `edrawings/appearance.texture-reduced`. An unreadable `materials.xml` charges `edrawings/appearance.materials-unreadable`. Non-current display-state colour and transparency overrides attach to the existing `Arrangement` of kind `Display` under the active configuration scope (taking `Outer` precedence when the node locks face colour, and `Nearest` otherwise); overrides that cannot be mapped (including inactive-configuration entries, duplicate differing `materials.xml` entities, ambiguous display-state paths, and `texscaleu`/`texscalev` overrides) charge `edrawings/appearance.override-dropped`. If a body fails to build, assets newly interned for that body are rolled back so no orphaned asset remains.
8. When the model-stream walk or a resource cap stops after at least one complete body was built, the decoder keeps all complete bodies read so far and gives up the unread remainder (`model-stream-tail`) with the byte offset, opcode, and reason. If no body was built before the stop, the decoder gives up the `eModel` archive entry.

Body ids come from the scope `body<k>`, with k the order of first use. An occurrence id comes from the index of its tree node in stream order, so an instance that has no occurrence keeps the id that it would have.

### 4.1 Parts

The decoder gives up these units of the package as parts. The part kind names the unit in a `record.unreadable` or `record.undecoded` loss. The offset of a part in the model stream is an offset in the inflated stream, which the loss names `eModel`.

| Part kind | Unit | Framing |
| --- | --- | --- |
| `archive-entry` | The `eModel` member, when its zlib stream does not open or the walk of its model stream stops | The ZIP entry (§1.2) |
| `model-object` | One shell, shell instance, or text object record that the decoder does not transfer | The record (§3.6, §3.7, §3.9) |
| `tree-node` | One instance node whose includes name no library body | The node segment, from its open record to its close record (§3.5) |
| `model-stream-tail` | The unread bytes after a mid-stream walk stop or resource cap when at least one complete body was built before the stop | From the failing record offset to the end of the inflated stream (§4) |

The decoder gives up a `model-object` part for a shell or shell instance that does not decode, for the object of a shell slot outside every library body, and for each later object whose id an earlier object has. The object of a shell slot outside every library body is not given up when a shell instance names it as its source.

A record that the decoder drops only because it needs a given-up record is not given up by itself. The loss of the given-up record lists it as dropped. A body whose shells all fail to decode is dropped with the first of those shells. A body that does not build for another reason is given up as a record. An instance whose bodies were all not built is dropped with the first body of its body set.

The cause of a give-up sets its code. The charge is the one loss of the given-up unit, and only `record.unreadable` refuses a pinned decode.

| Cause | Code |
| --- | --- |
| The walk of the model stream stops at a form that the decoder has no reading for: an unknown opcode, flag, attribute opcode, or stream-version rule. | `record.undecoded` |
| A value is above a decoder bound: segment nesting above 256, a shell, grid, curve, or primitive count above 16777216, a colour map above 65536 entries, an image above 16777216 pixels, a user-index or poly-polyline count above 1000000, a terminal bitmap count above 64, an object slot, object, or text object count above its cap, or a shell instance id above 32 bits. | `record.undecoded` |
| A shell mesh uses an unsupported encoding (quantized points or a connectivity stream), is above the mesh size caps, or a body has a coordinate too large for the weld grid or fails in the B-rep builder for a reason other than its triangles and points. | `record.undecoded` |
| The zlib stream does not open, or a record of the model stream breaks its length rule or its fixed bytes. | `record.unreadable` |
| A shell refers to an object that the store does not hold or that is not a shell, or its point array, face list, or strip indices are invalid. | `record.unreadable` |
| A body mesh has a triangle that names a point that does not exist, or a point that is not finite. Every triangle of a body mesh repeats a point index or has three collinear stored points. A body has no triangle because a shell slot of the body names an object that the store does not hold. | `record.unreadable` |
| A body has no shell slot, or its shells hold no triangle. The weld and the repairs of the B-rep builder (§4) leave no triangle of a body mesh. | `record.undecoded` |
| An object repeats an earlier id. | `record.unreadable` |
| A shell slot lies outside every library body, or an instance node names no library body. | `record.undecoded` |

## 5. Detection

Detection reads the byte prefix only. A bare stream that opens with a valid `;; HSF V<major>.<minor>` comment line ended by `\n` has high confidence. A prefix that starts with the 92-byte archive prefix (§1.1) skips those 92 bytes and applies the ZIP rule to the remainder; a truncated prefix shorter than 92 bytes has no confidence. A ZIP prefix whose first local member is named `eModel`, and whose first bytes open with `;; HSF V`, has high confidence. For a DEFLATE member the probe inflates the first 1024 compressed bytes. A ZIP package that names an `eModel` member any other way has medium confidence. Any other input has no confidence, including a ZIP (plain or prefixed) without an `eModel` member such as `Attachments.zip`. The file extension takes no part.

## 6. Losses

| Code | Meaning |
| ---- | ------- |
| `edrawings/source.dialect-unverified` | The stream version is none of `18.00`, `19.00`, `19.10`, and `20.90`. |
| `edrawings/container.directory-recovered` | The ZIP central directory of the package or of `Attachments.zip` was unreadable. The members come from their local headers. |
| `edrawings/container.duplicate-member` | Repeated ZIP central entry names carry differing metadata or payloads; the first declaration was kept. |
| `edrawings/stream.trailing-bytes` | Bytes other than one zero byte follow the zlib stream, a trailing `[` user-data block failed framing checks and ended the walk, or a revision 44 or later header block fell back after tail framing failed (§3.4). |
| `edrawings/model.no-geometry` | The model stream has no instance with a body that the decoder could build. |
| `edrawings/model.object-invalid` | Shell slots outside every library body whose object is absent or is the source of a shell instance, body references of instances that name no library body, disambiguated repeated configuration or display-state segment names, or repeated object spans past the storage cap (§3.5, §3.10). The message counts them. The text of a given-up repeated object, object of a slot outside every library body, or instance node without a library body (§4.1) starts with this code. |
| `edrawings/model.shell-invalid` | Body slots name objects that the store does not hold and their shells were left out of their body, or shells had unusable vertex normals that were discarded while keeping their points and triangles (§3.6). The text of a given-up shell that does not decode (§4.1) starts with this code. |
| `edrawings/geometry.reconstructed-from-mesh` | Bodies were rebuilt from display meshes as planar faces. It is present whenever a body is built. |
| `edrawings/geometry.open-body` | Bodies are not watertight and became sheets. |
| `edrawings/geometry.body-reversed` | Closed components whose signed volume had the wrong sign for their nesting had their triangles reversed. |
| `edrawings/geometry.degenerate-triangles` | Degenerate triangles (repeated corners or area below the area limit) were dropped, duplicate back-side triangles were removed from double-sided zero-volume surfaces so each surface remains once as an open sheet, or faces whose only loop shrank to two coedges were removed with their neighbours joined. The message counts each kind. |
| `edrawings/structure.placement-invalid` | An instance matrix has a value that is not finite. The identity replaced it. |
| `edrawings/appearance.face-colour-reduced` | Sub-segment appearances differ from the body appearance and the corresponding shell failed to decode, differing colours were kept on B-rep faces without per-triangle display-mesh colours because uncoloured triangles were present, or display-mesh colours failed length validation. |
| `edrawings/appearance.override-dropped` | Display-state colour, transparency, or texture-scale overrides, or duplicate differing `materials.xml` entities, could not be transferred. |
| `edrawings/appearance.texture-reduced` | Texture, bump, matrix, image, style, non-diffuse channel text, or shell UV metadata could not be represented completely in the neutral model. |
| `edrawings/appearance.materials-unreadable` | `materials.xml` could not be parsed and was ignored. |
| `edrawings/structure.visibility-inferred` | Occurrences take their visibility from `defaultvisibility=off` or from a listed ancestor, or keep their own listing against a listed ancestor with the other value (EDR-14). |
| `edrawings/annotation.not-transferred` | Geometry and image records inside reopened segments (§3.9) not claimed by drawings, hole markers, sketch pictures, or textures, non-active configuration hole markers, empty annotations, ambiguous `axislineseg` links, duplicate image names with differing payloads, or non-rigid annotation text or sketch picture matrices. The message counts them. |
| `edrawings/property.encoding-assumed` | Narrow `U` user options, non-UTF-8 `attachments.xml`, or application header text contain non-ASCII or non-UTF-8 bytes without a stated code page (Latin-1 decoding was assumed), or application header text had control characters stripped (§3.4). |
| `edrawings/property.not-transferred` | Node metadata options had no emitted occurrence and were not attached to the root product. |
| `edrawings/attachment.not-transferred` | Declared attachments or their previews could not be embedded from `Attachments.zip` or the package, or `Attachments.zip` accompanied a missing, unreadable, malformed, or empty manifest. |
| `edrawings/annotation.sketch-bitmap-dropped` | Sketch picture carriers lacked a unique supported embedded JPEG or PNG image payload, or belonged to a non-active configuration. |
| `edrawings/annotation.saved-views-dropped` | Named views, annotation views, or zoom matrices were not transferred. The message counts each kind. |
| `edrawings/annotation.cameras-dropped` | Global or segment cameras were not transferred. The message counts them. |
| `edrawings/annotation.section-planes-dropped` | Section plane segments were not transferred. The message counts them. |
| `edrawings/annotation.markups-dropped` | Populated review segments, comments, or `*.markup` archive members were not transferred. The message counts each kind. |
| `edrawings/annotation.exploded-states-dropped` | Exploded view references were not transferred. The message counts them. |
| `edrawings/annotation.animations-dropped` | Animation segments were not transferred. The message counts them. |
| `edrawings/property.mass-properties-config-dropped` | Mass property segments for non-active configurations or duplicate `massprops` segments in the active scope were not transferred. |
| `edrawings/annotation.text-dropped` | Text side objects were not transferred as names, node properties, drawing texts, or PMI annotations (source paths omitted, configuration names, animation texts, non-active configuration annotations and texts, undecodable texts, and unlinked texts). The message counts each kind. |
| `edrawings/structure.subassembly-placement-assumed` | A sub-assembly holds a matrix, and the decoder took it as the transform of the sub-assembly occurrence (§3.8). |
| `edrawings/structure.display-states-dropped` | Display states carry untransferred non-visibility fields (other than colour and transparency overrides), belong to an inactive configuration, sit in a single-part model without occurrences, or list component entries that match no node, match more than one node, or have no emitted occurrence (§3.9). |
| `edrawings/structure.occurrence-dropped` | An instance has no occurrence because none of its bodies was built. Its placement was not transferred. |
| `edrawings/drawings.sheet-size-assumed` | Sheet width and height came from swapped `fit height` and `fit width` user options (§3.12, EDR-22). |
| `edrawings/drawings.style-dropped` | Curve colour, line weight, line pattern, and layer were recorded as source attributes because `DrawingCurve` has no typed style fields, or layer visibility conflicted across sheets (§3.12). |
| `edrawings/drawings.clip-approximated` | A non-rectangular clip region was approximated by its axis-aligned bounding rectangle (§3.12). |
| `edrawings/drawings.bitmap-missing` | Drawing bitmap records, reopened drawing `Grid` records, or `textures/perview` texture placeholders hold no supported embedded image bytes (§3.12, EDR-25). |
| `edrawings/drawings.item-dropped` | Drawing markers, degenerate or unsupported curves, non-uniform conic transforms, non-finite root matrices, unclassified view links, or malformed Unicode texts were dropped (§3.12). |
| `edrawings/drawings.derivation-assumed` | A derived view kind (`Section` or `Detail`) was inferred from hyperlink label text while the view link itself is stated by the stream (§3.12, EDR-27). |
| `edrawings/drawings.view-transform-baked` | A mirrored, sheared, or non-uniform drawing view matrix was baked into view geometry instead of splitting into view scale and rotation (§3.12). |
| `edrawings/structure.units-assumed` | An exchange-writer stream omitted or wrote an invalid `model_units=` option; metres were assumed (§3.8). |
| `edrawings/structure.configurations-reduced` | Inactive saved configurations were named in `design.configurations` without duplicating their geometry (§4). |
| `edrawings/structure.configuration-ambiguous` | Multiple configurations carried no unique visibility marker selecting the active configuration (§3.5). |
| `edrawings/structure.placement-ignored` | A non-identity modelling matrix on a library body, inside a library body, on a non-`part` segment below a node not consumed by §3.12, or repeated within one segment was not applied, or a placed instance held child nodes that kept their own placement (§3.8). |

All codes are Warning except `edrawings/stream.trailing-bytes` (Info). `edrawings/container.directory-recovered` carries strict floor Warning (CADIR §3.2): the decoder reads the members from their local headers. No other eDrawings code carries a strict floor.
