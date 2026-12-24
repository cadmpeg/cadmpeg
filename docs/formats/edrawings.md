# SolidWorks eDrawings package (`.eprt`, `.easm`): Format Specification

> **License:** This document is released under [CC-BY-4.0](https://creativecommons.org/licenses/by/4.0/). Attribute to the cadmpeg project.

This specification covers the container of the eDrawings part (`.eprt`) and assembly (`.easm`) package, the wrapper around the model stream in its `eModel` member, and the model stream that the codec decodes. Unknown parts are in [`edrawings-open-items.md`](edrawings-open-items.md).

## 1. Package

### 1.1 Container

A package is a ZIP archive with the framing in [`zip.md`](zip.md). The first local member is `eModel`. Members use the DEFLATE method (8).

### 1.2 Members

| Member name | Present in | Role |
| ----------- | ---------- | ---- |
| `eModel` | part, assembly | The model stream (§2). |
| `preview.jpg` | part, assembly | JPEG preview image. |
| `OLE` | part, assembly | 12 bytes: `38 4a 00 00` and eight zero bytes. |
| `scene.xml` | part, assembly | XML `SceneData` root with environment and lighting. |
| `materials.xml` | assembly | XML material table. |
| `FileProperties.xml` | assembly | XML document properties. |

The codec compares member names byte for byte and requires only `eModel`. The order of the members has no meaning to the codec.

## 2. The `eModel` member

### 2.1 Layout

The member is one byte string in this order:

| Part | Size | Content |
| ---- | ---- | ------- |
| Comment line | 15 bytes | ASCII `;; HSF V<major>.<minor> ` and `0x0a`. |
| `I` record | 5 bytes | Tag `0x49`, then a `u32` little-endian. |
| `B` record | 26 bytes | Tag `0x42`, one flag byte, then six `f32` little-endian. |
| `Z` record | to the end of the member | Tag `0x5a`, one zlib stream (§2.3), and the tail. |

The six `f32` of the `B` record are the minimum corner `x y z` and the maximum corner `x y z` of a bounding box. The unit is not known (open item EDR-02). The flag byte and the `I` value have no known meaning (open item EDR-01).

Records follow in file order. Each starts with a tag byte, then the fields of that record, and the wrapper ends after the `Z` tag. A tag other than `I`, `B`, and `Z` is an error. A record occurs at most once. At most eight records precede the `Z` tag. The codec accepts any order of `I` and `B` and does not search for the `Z` tag. With the comment line, the `I` record, and the `B` record in this order, the zlib stream starts at offset 47 (15 + 5 + 26 + 1); the layout table `docs/layouts/edrawings.toml` gives the offsets.

### 2.2 Stream version

The comment line states the HSF stream version. The codec maps the text `19.10` to the dialect `edrawings:hsf-19-10`, the text `18.00` to the dialect `edrawings:hsf-18-00`, and the text `19.00` to the dialect `edrawings:hsf-19-00`. Every other version text is `edrawings:unknown`, and its stream is read with the rules of `edrawings:hsf-19-10`. 

### 2.3 Zlib stream and tail

The zlib stream starts at the first byte after the `Z` tag. The stream ends with the Adler-32 sum, and its end is found by inflating, not by a stored length. The bytes after the end of the stream are the tail. The decoder transfers no tail byte (open item EDR-05). A tail other than one zero byte is kept out of the model and reported as `edrawings/stream.trailing-bytes`.

The inflated bytes are the HOOPS Stream Format body. Its first byte is `5b`, the ASCII character `[`. Section 3 gives the layout of the body.

The codec inflates under the session decompression caps. An inflated size above the per-expansion cap is a resource refusal, not a malformed file.

## 3. The model stream

The model stream is the inflated body of the `eModel` member. It is a sequence of HOOPS Stream Format records. Each record starts with an opcode byte. Every opcode has its own rule for the length of the record, driven by its flags and by the stream version pair `(major, minor)`, so the reader never searches for the next record. The walk from the first byte to the end record leaves no byte over.

### 3.1 Conventions

- All integers and floats are little-endian.
- A `pstr` is a `u8` length and that many bytes of text.
- A matrix is twelve `f32`: nine values for the three rows of a 3x3 block, then three values for the translation.
- A length is in metres. The codec multiplies by 1000 to give millimetres.
- In streams of version `20.90` and later, one precision byte (`0x00` for single precision) follows the opcode of `B`, `b`, `}`, `>`, `%`, `X`, `l`, `L`, `G`, `C`, `c`, `T`, `x`, `0x10`, `O`, `i`, and `S`. A non-zero precision byte stops the walk.

### 3.2 Stream layout

| Part | Content |
| ---- | ------- |
| Application header | `[`, declared `u32`, marker `0xbe`, structured header fields, `]` (§3.4). |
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

The first `[` block at offset 0 carries a declared `u32` length, marker `0xbe`, four `pstr` values, `flag0` (`0` or `1`), 64 bytes, a `u32` internal revision (`17`, `22`, `26`, `33`, `35`, `39`, `41`, or `43..=51`), `flag1` (`0` or `1`), 16 bytes, `include_path` (`pstr`), two blobs (`16` or `24`, then `16` bytes), configuration (`pstr`), 2 bytes, a semicolon-terminated revision history string whose last entry equals the revision integer, and (for revisions `22` and later) an option byte, a third blob (`16` or `24` bytes), and a revision tail (`4`, `12`, or `48` bytes), closed by `]`. The declared length falls short of the computed payload by `1` (or `0` for revision `17`) when `include_path` is non-empty, by `1` more when `include_path` is empty, and optionally by `3` more when `flag0` is `1` and `include_path` is non-empty (open item EDR-11).

A later `[` block is the terminal envelope: declared length `9`, marker `0xbe`, and the `u32` revision. The plain form holds `8` (revisions `17`, `22`, `26`) or `12` zero bytes followed by `]z`. From revision `45`, a non-plain envelope holds a zero `u32`, a bitmap count, that many `(96-byte DIB carrier, u32 pixel length, BGR24 pixel bytes)` entries, a zero `u32`, and `]`.

### 3.5 Segment tree

A segment has a name and holds records and other segments. The reader keeps the stack of open segments. A close without an open segment is an error, and an end record inside an open segment is an error. The depth limit is 256.

The instance tree is below the segment `includes`. It has these nodes:

- `assempart<N>` and `instance<N>` are placed instances. Each holds a `part` segment or a direct include record `<` of a body path. The `part` segment (or the node itself when no `part` segment is present) holds the matrix `%` and one or more includes `<` of body paths. A node without a matrix is placed at the identity.
- `subassem<N>` is a sub-assembly. It holds nodes. Sub-assemblies carry no matrix in standard model streams; if a sub-assembly carries a matrix, the decoder records it on the sub-assembly occurrence and reports `edrawings/structure.subassembly-placement-assumed`.

A top-level `config<N>` segment (with `N` a canonical non-negative integer) holds one saved configuration. A configuration segment with a direct visibility record whose low 26 mask bits are set and whose value is `0` is inactive. When multiple configurations exist, the single configuration without that marker is active. The leading application block also stores an internal configuration identifier (such as `Config-<k>`), which can differ from both the segment number and the saved configuration name; the decoder uses it only as a fallback when visibility records do not select a unique configuration and it matches exactly one configuration name.

A node may hold a `U` record with `name=`, `mbd_comp_name=`, or `display name=` fields, a `UserIndexData` (`m`) record with key `name`, and a `reference` segment. The `reference` segment holds the segments `refname` and `path`, and may hold a `refname=` option. Each slot segment holds a text slot. A node may hold a segment `name` with a text slot. A `reference` segment outside every node, or a `UserIndexData` (`m`) record on the root or `model_root` segment, names the document.

A library body is a segment whose name holds `/shared/body` (with an optional trailing `/sub<N>` component) and starts with `/include library/` or with `../`. The relative form is a chain of `../` components that ends in `<name>_include/shared/body<N>`. A path whose leading `../` count equals the depth of the enclosing segment plus one resolves under `/include library/`. Otherwise it resolves against the open segment path stack and the header include base. The first instance that uses a body defines it inside its `part` segment (or directly inside the node). The definition holds the colour `~` and sub-segments. Each sub-segment holds shell placeholders. Further instances of a body hold only the include.

In a drawing with more than one `sheet<M>/view<K>` whose `3dmodel/includes` subtree holds assembly or instance nodes, each such view becomes a group node owning the nodes below it. In a single-view drawing, part, or assembly, the nodes below `includes` sit directly below the root definition.

### 3.6 Object slots and shells

Every `q` takes the next object id, from 0. The k-th `q` of the stream refers to object k of the stream. A repeated id is reported, and the first object is kept. The scene builder assigns the slot kind from the preceding record: a null shell marks a shell slot, a visibility record marks a text slot, and a texture record marks a texture slot. A close or another `q` keeps the previous kind.

A shell record (`S`) starts with an optional precision byte (from `20.90`), a `u8` `flags`, and when `flags & 0x80` is set a `u16` `extended_flags`.

- When `extended_flags & 0x02` is set, the record is a null shell (for example `S 90 02 00 00`): only a `u8` `lod` follows.
- Otherwise, `refinement_index` (`u32`, used as the object id) follows when `flags & 0x10` is clear, then a `u8` `lod`.
- When `flags & 0x40` is set, the faces are a connectivity stream (scheme `5`, length-prefixed header layout `2` with opcode, table, and point sections). When `flags & 0x01` is clear, `vertex_count` raw `f32` triples follow the stream.
- Otherwise, the points are either quantized (when `flags & 0x01` is set: scheme `1`, count, 6 `f32` bounds, bit width `2..=31`, packed length and bytes) or raw (non-negative `u32` count and `12 * count` bytes), followed by face encoding `1`, byte length, index width (`8`, `16`, or `32`), and strip index bytes.
- When `flags & 0x08` is set, an attribute list terminated by `0x00` follows (§3.6.1). Each attribute family occurs at most once.

A shell with `255` or `256` vertices may use 8-bit indices; `254` and `256` also occur with 16-bit indices, and shells from `257` vertices use 16-bit or 32-bit indices. A strip of n indices gives n - 2 triangles. Triangle i of a strip s is (s[i], s[i+1], s[i+2]) for even i and (s[i+1], s[i], s[i+2]) for odd i. Every triangle is counter-clockwise seen from outside, and each inner edge of a closed body is used once in each direction. A strip index outside the shell, a strip longer than the list, or another width makes the shell invalid. The decoder leaves an invalid shell out of its body and reports it.

One shell is the display mesh of one surface patch. Shells do not share vertex indices, so the decoder welds points by position to rebuild the adjacency. Shells of neighbouring surface patches tessellate their common curved edge independently: a vertex of one shell can lie on an edge of the other shell instead of at one of its vertices (a T-junction). Copies of one point differ by about one single-precision step of the coordinate.

### 3.6.1 Shell attributes

When `flags & 0x08` is set, attribute entries follow the faces until a `0x00` byte:

| Opcode | Family | Payload |
| ------ | ------ | ------- |
| `1` | Compressed normals | Scheme (`1` trivial XYZ, `7` trivial polar, or `3` table codes at `7.00`), bit width (`2..=31`), packed length, packed bytes. |
| `17` | Raw normals | `vertex_count` `f32` XYZ triples. |
| `3` | Quantized vertex parameters | Scheme `1`, width (`3` before `11.75`, else `u8`), `2 * width` `f32` bounds (minimum vector then maximum vector), bit width (`2..=31`), packed length, packed bytes. |
| `27` | Float vertex parameters | `u8` width, `vertex_count * width` `f32` values. |
| `28` | Opaque float vertex attributes | Same framing as `27` (widths `2` and `5` observed; EDR-03). |
| `5`, `7`, `9` | Vertex colours | Face, edge, or marker colours: scheme `1`, `8` bits, packed length, packed RGB bytes. |
| `99` | Entity metadata | Nested `U` and `0x16` user-option records (such as `swfaceid=<decimal>`) terminated by `0x00`. |

### 3.7 Shell instances

An `&` record has the opcode, a `u64` source id, a `u64` own id, one byte, and a matrix. The source is a shell. The instance uses the strips of the source and applies the matrix to its points. The matrix is local to the body. The matrices can have a negative determinant, and then a change of the winding makes the body inconsistent. The decoder never changes the winding of an instance. The decoder resolves one level. An instance of an instance is invalid. The decoder holds object ids in 32 bits. A larger own id stops the walk with the loss `record.undecoded` (§4.1).

### 3.8 Matrices

A matrix `%` or `&` is applied to a row vector: `p' = p * R + t`, where R is the 3x3 block and t is the translation. The rows of R are the images of the basis vectors. The matrices of `part` segments are absolute in the assembly, so the decoder does not compose them with a parent node. Sub-assembly nodes carry no matrix in standard streams; if one does, the decoder keeps it as the transform of the sub-assembly occurrence and charges `edrawings/structure.subassembly-placement-assumed`.

Streams store lengths in metres by default (`1000.0` millimetres per unit). An exchange-based writer stores lengths in the authored unit and declares the factor in `model_units=` (millimetres per unit) on the root segment or on `includes`. The decoder multiplies vertices and translations by `model_units=` when a valid positive finite value is present, and otherwise by `1000.0`. If an exchange-based writer (build string starting with `HoopsExchange`, or a stream carrying `hefiletype=`) omits or writes an invalid `model_units=`, the decoder charges `edrawings/structure.units-assumed`. The `length=` option (`3` for `mm`, `8` for `in`, `10` for `ft`) sets only the declared document unit symbol; coordinates remain in metres unless `model_units=` is present.

### 3.9 Reopened segments, colours, names, and display states

A reopened segment is `s` and a `u32` id; it opens a scope that the next `)` closes. Inside it, text records (`x` with encoding `5` UTF-16LE, `10` UTF-8, or `T`) supply the stored text for `id`. Image records (`i`) and geometry primitives (`X`, `l`, `L`, `G`, `C`, `c`, `E`, `e`, `0x10`, `M`) inside a reopened segment count as annotation objects (at most one per reopened segment).

The colour of a body is the `~` record directly in its library segment. The display name of an instance uses the first non-empty value from:

1. `refname` text slot inside `reference`;
2. `name` text slot inside the node;
3. UTF-8 `name` entry inside a `UserIndexData` (`m`) record on the node or its `part` child (`count: u32` LE, then `count` entries of `(key: [u8; 4], len: u32 LE, value: [u8; len])`, key `name`, optional trailing NUL byte);
4. `name=` user option on the node (preserving commas inside backticks);
5. `refname=` user option on `reference`;
6. last `/`-separated component before `@` of `mbd_comp_name=` on the node;
7. `display name=` user option on the node;
8. the node segment name.

The document name is the text of the `refname` slot of the top-level `reference` segment, else the UTF-8 `name` entry of `UserIndexData` (`m`) on the root or `model_root` segment. The decoder does not read the `path` slots, because they hold file paths of the author.

The segment `displaystates` holds a `U` record naming the active state with `current=`, else `current_linked=`, else `default=`, else `default_linked=`, and one child segment per display state. Each state segment may carry a display name in its `name=` option or a child `name` text slot. A display state holds one component segment per node with a `U` record of `path=` and `vis=on` or `vis=off`. The decoder normalizes `path=` to the suffix after `/includes/`, matches it against each node's `/`-joined path from `includes`, and falls back to the bare segment name only when that segment name is unique in the active configuration.

### 3.9.1 Text options

A user option is a list of `key=value` fields separated by commas. A value that starts with a backtick ends at the next backtick and may hold commas. The `name` field gives the name of a node, whatever other fields the option holds (for example `mbd_comp_name`, `showbits0`, and `componentdescription`). `U` and `0x16` options have the same fields.

### 3.10 Limits

The reader refuses a stream that exceeds these limits: segment depth 256; 100000 tree nodes; 100000 library bodies; 8000000 object slots; 8000000 objects; 200000 display components; 2^24 vertices in a shell, grid, curve, or primitive; 65536 colour map entries; 16777216 image pixels; 1000000 user-index or poly-polyline items; 64 terminal trailer bitmaps. The B-rep builder limits the mesh of one body to 5000000 triangles and 15000000 points. The decoder charges the entities and the retained mesh bytes to the session.

### 3.11 Uniform scene extraction

Record framing follows the general version-driven rules of §3.1–§3.9 for every stream version. Structure extraction applies one rule set to every stream version and writer without version switches: it reads `"` diffuse material text, `defaultvisibility=off`, `defaultcolor=`, `model_units=`, `UserIndexData` names, and `current=` / `current_linked=` / `default=` / `default_linked=` display-state selection whenever present.

## 4. Mapping to CADIR

The stream holds display meshes and no exact surfaces. The decoder builds a faceted B-rep for each library body that an instance uses.

1. All shells of the body are joined. Their points are multiplied by `model_units=` (or `1000.0` when absent) into millimetres in the frame of the body, and the strips give counter-clockwise triangles. A trailing `/sub<N>` segment after a `body*` segment is removed when naming the body.
2. The B-rep builder welds points that are closer than 1 micrometre (or 8 single-precision steps of the largest coordinate when that is larger), drops degenerate triangles, splits every unpaired edge at the unpaired-edge vertices that lie on it (within 10 micrometres) so that T-junctions close, merges unpaired-edge end points that are closer than 25 micrometres so that cracks close, pairs the triangles around an edge that more than two triangles share when they alternate in direction, joins the triangles into components through paired edges, drops closed components of zero volume, reverses a closed component whose signed volume has the wrong sign for its nesting, merges coplanar triangles into planar faces with straight edges (a planar patch that covers part of its plane twice becomes one face per triangle), and groups the faces of each component into one shell. A closed component that lies inside no other closed component is an outer shell with a positive signed volume and its own region. A closed component that lies inside one other closed component is a void shell with a negative signed volume; it is a further shell of the region of the component that holds it. Containment counts the closed components that enclose a point of the component, so a solid inside a void is an outer shell of a further region. A body whose edges are all shared by two triangles of opposite direction is a solid. Any other body is a sheet. Features smaller than 50 micrometres need the finer weld, because a coarser weld collapses them into degenerate triangles. A body that is a sheet after this build is built a second time with a weld distance of 1 nanometre (raised to 8 single-precision steps of the largest coordinate when that is larger), and the second build replaces the first only when it is a solid. A plate as thin as 1 micrometre welds flat at the first build, and the second build keeps it. The decoder does not join sheet bodies and does not add the missing faces (open item EDR-19).
3. A file with one instance and no sub-assembly is a plain part. It has one part definition that holds the body, and no occurrence. The matrix of the instance moves the points of the body. A matrix with a negative determinant reverses the triangles.
4. Any other file is an assembly. Each distinct list of bodies (body set) of an instance has one part definition that holds one CADIR body for each body of the list, and all instances with that list use the definition. A body that more than one body set lists has one CADIR body for each such set, built from the same shells, with the same name and colour, so that each CADIR body has one owning definition. The assembly has one group definition, and each sub-assembly has one group definition. A sub-assembly occurrence has the transform of its matrix when it holds one (§3.8), and the identity transform otherwise. An instance occurrence has its absolute matrix with the translation in millimetres. The CADIR transform has the column-vector form, so row i of its linear part holds the i-th element of each row of R.
5. Geometry, definitions, and occurrences come only from the active configuration. Every saved `config<N>` segment is listed in `design.configurations` with its name and stream position, and the active configuration is stored in the design scope's `active_configuration`. Bodies owned by definitions spanned by the scope are listed in `unproduced` because the stream has no feature history. When more than one configuration exists, the decoder charges `edrawings/structure.configurations-reduced`.
6. The names of the occurrences follow the precedence of §3.9. In the base model, an occurrence's `visible` value comes from its own listing in the active display state (charging `edrawings/structure.visibility-inferred` if a listed ancestor states the opposite value), else for a leaf from `defaultvisibility=off` (inferred), else from a node-level visibility record hiding all geometry, else for a leaf from the nearest listed ancestor (inferred). For assemblies, each saved display state of the active configuration becomes a `display` arrangement in `design.arrangements` with per-occurrence `visible` overrides, and the active display state is added to the scope's `active_arrangements`. Non-visibility fields in display states or display states belonging to inactive configurations are charged with `edrawings/structure.display-states-dropped`.
7. The colour of a body is its body material. The colours of sub-segments that differ from it, the colour and transparency overrides of parts, and those of display states are reported and not transferred.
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
| A value is above a decoder bound: segment nesting above 256, a shell, grid, curve, or primitive count above 16777216, a colour map above 65536 entries, an image above 16777216 pixels, a user-index or poly-polyline count above 1000000, a terminal bitmap count above 64, a library body, tree node, display component, object slot, object, or text object count above its cap, or a shell instance id above 32 bits. | `record.undecoded` |
| A shell mesh is above the mesh size caps, or a body has a coordinate too large for the weld grid or fails in the B-rep builder for a reason other than its triangles and points. | `record.undecoded` |
| The zlib stream does not open, or a record of the model stream breaks its length rule or its fixed bytes. | `record.unreadable` |
| A shell refers to an object that the store does not hold or that is not a shell, or its face list or strip indices are invalid. | `record.unreadable` |
| A body mesh has a triangle that names a point that does not exist, or a point that is not finite. Every triangle of a body mesh repeats a point index or has three collinear stored points. A body has no triangle because a shell slot of the body names an object that the store does not hold. | `record.unreadable` |
| A body has no shell slot, or its shells hold no triangle. The weld and the repairs of the B-rep builder (§4) leave no triangle of a body mesh. | `record.undecoded` |
| An object repeats an earlier id. | `record.unreadable` |
| A shell slot lies outside every library body, or an instance node names no library body. | `record.undecoded` |

## 5. Detection

Detection reads the byte prefix only. A prefix that starts with the ZIP local header, whose first member is named `eModel`, and whose first bytes open with `;; HSF V`, has high confidence. For a DEFLATE member the probe inflates the first 1024 compressed bytes. A package that names an `eModel` member any other way has medium confidence. Any other input has no confidence, including a ZIP without an `eModel` member. The file extension takes no part.

## 6. Losses

| Code | Meaning |
| ---- | ------- |
| `edrawings/source.dialect-unverified` | The stream version is none of `19.10`, `18.00`, and `19.00`. |
| `edrawings/container.directory-recovered` | The ZIP central directory was unreadable. |
| `edrawings/stream.trailing-bytes` | Bytes other than one zero byte follow the zlib stream. |
| `edrawings/model.no-geometry` | The model stream has no instance with a body that the decoder could build. |
| `edrawings/model.object-invalid` | Shell slots outside every library body whose object is absent or is the source of a shell instance, or body references of instances that name no library body. The message counts them. The text of a given-up repeated object, object of a slot outside every library body, or instance node without a library body (§4.1) starts with this code. |
| `edrawings/model.shell-invalid` | Body slots name objects that the store does not hold, and their shells were left out of their body (§3.6). The text of a given-up shell that does not decode (§4.1) starts with this code. |
| `edrawings/geometry.reconstructed-from-mesh` | Bodies were rebuilt from display meshes as planar faces. It is present whenever a body is built. |
| `edrawings/geometry.open-body` | Bodies are not watertight and became sheets. |
| `edrawings/geometry.body-reversed` | Closed components whose signed volume had the wrong sign for their nesting had their triangles reversed. |
| `edrawings/geometry.degenerate-triangles` | Degenerate triangles were dropped, and closed components without a usable volume (zero-volume pieces and cavities thinner than the plane tolerance) were dropped. Open slivers below the part size and closed shells of fewer than four faces were dropped, and faces without an area were removed with their neighbours joined. The message counts each kind and the triangles of the dropped components. |
| `edrawings/structure.placement-invalid` | An instance matrix has a value that is not finite. The identity replaced it. |
| `edrawings/appearance.face-colour-reduced` | The materials of sub-segments differ from the material of their body. The body colour replaced them. |
| `edrawings/appearance.override-dropped` | Part-level colour overrides and the colour or transparency overrides of display states were not transferred. |
| `edrawings/structure.visibility-inferred` | Occurrences take their visibility from `defaultvisibility=off` or from a listed ancestor, or keep their own listing against a listed ancestor with the other value. |
| `edrawings/annotation.not-transferred` | Geometry and image records inside reopened segments (§3.9) were read and not transferred. The message counts them. |
| `edrawings/structure.subassembly-placement-assumed` | A sub-assembly holds a matrix, and the decoder took it as the transform of the sub-assembly occurrence (§3.8). |
| `edrawings/structure.display-states-dropped` | Display states carry untransferred non-visibility fields, belong to an inactive configuration, or sit in a single-part model without occurrences (§3.9). |
| `edrawings/structure.occurrence-dropped` | An instance has no occurrence because none of its bodies was built. Its placement was not transferred. |
| `edrawings/structure.units-assumed` | An exchange-writer stream omitted or wrote an invalid `model_units=` option; metres were assumed (§3.8). |
| `edrawings/structure.configurations-reduced` | Inactive saved configurations were named in `design.configurations` without duplicating their geometry (§4). |
| `edrawings/structure.configuration-ambiguous` | Multiple configurations carried no unique visibility marker selecting the active configuration (§3.5). |

All codes are Warning except `edrawings/stream.trailing-bytes` (Info). `edrawings/container.directory-recovered` carries strict floor Warning (CADIR §3.2): the decoder reads the members from their local headers. No other eDrawings code carries a strict floor.
