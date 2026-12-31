<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# BRL-CAD `.g` format specification

## 1. Database generations

BRL-CAD geometry databases (`.g`) exist in two binary generations:

1. **BRL-CAD v5 (`brlcad:v5`).** Big-endian, 8-byte-aligned object records framed by `Magic1 = 0x76` (`'v'`) and `Magic2 = 0x35` (`'5'`). The file opens with an 8-byte Database Layer Header Object (`DLI = 1`, `Major_Type = 0`, `Object_Length = 1` chunk) followed by `_GLOBAL` (an attribute-only metadata object) and application data objects.
2. **BRL-CAD v4 (`brlcad:v4`).** Legacy sequence of fixed 128-byte big-endian granules opening with an `ID_IDENT` (`'I'`) header granule carrying unit code `0..=9`, version `"v4\0\0\0\0"`, and a 72-byte NUL-terminated database title.

Internal coordinate values in both v5 and v4 are stored in **millimeters**; declared database units (`_GLOBAL` `units` in v5, `i_units` in v4) record the user's preferred local editing/display unit (`local2base` millimeters per local unit).

## 2. BRL-CAD v5 external object framing

Every v5 object record is a contiguous multiple of 8 bytes (`Object_Length * 8`):

| Offset | Type | Field | Meaning |
| --- | --- | --- | --- |
| 0 | `u8` | `Magic1` | Opening magic byte (`0x76` = `'v'`). |
| 1 | `u8` | `HFlags` | Bits `7..6` = `Object_Wid`, bit `5` = `Name_Present`, bits `4..3` = `Name_Wid`, bit `2` = reserved, bits `1..0` = `DLI` (`0` Application Data, `1` Header Object, `2` Free Storage, `3` Reserved). |
| 2 | `u8` | `AFlags` | Bits `7..6` = `Attr_Wid`, bit `5` = `Attr_Present`, bits `4..3` = reserved, bits `2..0` = `ZZZ` compression (`0` uncompressed, `1` gzip, `2` bzip2). |
| 3 | `u8` | `BFlags` | Bits `7..6` = `Body_Wid`, bit `5` = `Body_Present`, bits `4..3` = reserved, bits `2..0` = `ZZZ` compression (`0` uncompressed, `1` gzip, `2` bzip2). |
| 4 | `u8` | `Major_Type` | `0` Reserved, `1` BRL-CAD (`DB5_MAJORTYPE_BRLCAD`), `2` Attribute-Only (`_GLOBAL`), `8` Binary Experimental, `9` Binary Uniform, `10` Binary MIME. |
| 5 | `u8` | `Minor_Type` | Minor type within `Major_Type`. |
| 6 | var-uint | `Object_Length` | Total record length in 8-byte chunks (`Object_Wid`: `0` = `u8`, `1` = `u16`, `2` = `u32`, `3` = `u64` big-endian). |
| ... | optional | `Name` | If `Name_Present`: `Name_Length` (var-uint per `Name_Wid`) + NUL-terminated object name bytes. |
| ... | optional | `Attributes` | If `Attr_Present`: `Attributes_Length` (var-uint per `Attr_Wid`) + AVS payload. |
| ... | optional | `Body` | If `Body_Present`: `Body_Length` (var-uint per `Body_Wid`) + object body payload. |
| ... | `[u8; 0..7]` | `Padding` | Zero padding to `Object_Length * 8 - 1`. |
| `len - 1` | `u8` | `Magic2` | Closing magic byte (`0x35` = `'5'`). |

### 2.1 Attribute-Value Sets (AVS) and gzip sections

`Attributes` and `Body` sections may set `ZZZ = 1` (RFC 1952 gzip) in `AFlags`/`BFlags`. Gzip sections are validated for header flags/optional fields (`FEXTRA`, `FNAME`, `FCOMMENT`, `FHCRC`), bounded under `DecodeContext::inflate_probe` and `DecodeContext::begin_expand`, and verified against their trailer `CRC32` and `ISIZE` before feeding the normal AVS/body decoders. `ZZZ = 2` (bzip2) and unknown codes emit `brlcad/compression.unsupported`.

Uncompressed (or inflated) `Attributes` payloads store NUL-terminated key/value strings (`key1\0val1\0key2\0val2\0...\0`) terminated by an empty key (`\0`).

The reserved `_GLOBAL` object (`Major_Type = 2`, `Minor_Type = 0`, `Name = "_GLOBAL"`) carries database-wide keys:

- `title` — human-readable database title.
- `units` — positive floating-point `local2base` factor (millimeters per local unit, e.g., `1.0` = mm, `25.4` = in, `1000.0` = m).
- `regionid_colortable` — optional region-ID range color table (`{low high r g b}` entries).

### 2.2 Selected `DB5_MAJORTYPE_BRLCAD` minor types

| Minor | Name | Meaning |
| --- | --- | --- |
| `1` | `ID_TOR` | Torus primitive. |
| `2` | `ID_TGC` | Truncated general cone primitive. |
| `3` | `ID_ELL` | Ellipsoid primitive. |
| `4` | `ID_ARB8` | Arbitrary 8-vertex polyhedron. |
| `6` | `ID_HALF` | Half-space primitive. |
| `7` | `ID_REC` | Right elliptical cylinder primitive. |
| `10` | `ID_SPH` | Sphere primitive. |
| `14` | `ID_ARBN` | Arbitrary N-face convex polyhedron. |
| `15` | `ID_PIPE` | Pipe / bent tube primitive. |
| `17` | `ID_RPC` | Right parabolic cylinder primitive. |
| `18` | `ID_RHC` | Right hyperbolic cylinder primitive. |
| `19` | `ID_EPA` | Elliptical paraboloid primitive. |
| `20` | `ID_EHY` | Elliptical hyperboloid primitive. |
| `21` | `ID_ETO` | Elliptical torus primitive. |
| `26` | `ID_SKETCH` | 2D sketch profile. |
| `27` | `ID_EXTRUDE` | Extrusion of a 2D sketch. |
| `30` | `ID_BOT` | Bag of Triangles mesh primitive. |
| `31` | `ID_COMBINATION` | Combination / region / assembly boolean DAG node. |
| `37` | `ID_BREP` | OpenNURBS B-rep object. |
| `41` | `ID_PNTS` | Point cloud primitive. |

### 2.3 `ID_BOT` (`Minor_Type = 30`) binary body

| Offset | Type | Field | Meaning |
| --- | --- | --- | --- |
| 0 | `u32` BE | `num_vertices` | Number of 3D vertices. |
| 4 | `u32` BE | `num_faces` | Number of triangular faces. |
| 8 | `u8` | `orientation` | `1` unoriented, `2` CCW (right-hand rule), `3` CW (left-hand rule; corners `[1]` and `[2]` swapped on CADIR lowering). |
| 9 | `u8` | `mode` | `1` surface, `2` solid, `3` plate, `4` plate-nocos. |
| 10 | `u16` BE | `bot_flags` | `0x0001` surface normals present, `0x0004` `f32` coordinates instead of `f64`, `0x0008` texture UVs present. |
| 12 | `[f64/f32; num_vertices * 3]` | `vertices` | Vertex positions in millimeters. |
| ... | `[u32; num_faces * 3]` | `faces` | Zero-based vertex index triples. |
| ... | optional | `plate` | When `mode` is `3` or `4`: `num_faces` thicknesses (`f64`/`f32`) + `ceil(num_faces / 8)` face-mode bitvector bytes. |
| ... | optional | `normals` | When `bot_flags & 0x0001 != 0`: `num_normals: u32`, `num_face_normals: u32`, normal vectors, and per-face normal index triples. |

### 2.4 `ID_COMBINATION` (`Minor_Type = 31`) binary body

Non-empty combination bodies encode:

1. `wid: u8` (`0..=3`) specifying the byte width (`1, 2, 4, 8`) of the four following big-endian counts: `nmat`, `nleaf`, `leaf_bytes`, `rpn_len`.
2. `matrices`: `nmat` row-major 4x4 `f64` matrices (`16 * 8 = 128` bytes each) acting on column vectors `v' = M * v`, where `M[15]` is the homogeneous inverse scale factor.
3. `leaves` (`leaf_bytes` bytes): `nleaf` NUL-terminated member names, each followed by a `wid`-sized matrix index when `nmat > 0` (all-ones sentinel denotes the identity matrix).
4. `rpn` (`rpn_len` bytes): Reverse Polish Notation expression tokens (`1` leaf, `2` union, `3` intersect, `4` subtract, `5` xor, `6` not). When `rpn_len == 0`, all leaves are implicitly unioned.

### 2.5 Analytic CSG primitive bodies

All numeric fields in v5 analytic CSG primitive bodies are big-endian IEEE-754 `f64` values (millimeters) except `ID_ARBN`'s leading `u32` equation count:

| Minor | Name | Size (bytes) | Body layout |
| --- | --- | --- | --- |
| `1` | `ID_TOR` | `64` | `V[3], H[3], r_a, r_h` (center, axis normal, major radius, minor radius; `r_a > r_h > 0`). |
| `2` | `ID_TGC` | `144` | `V[3], H[3], A[3], B[3], C[3], D[3]` (base center, height vector, base semi-axes, top semi-axes). |
| `3` | `ID_ELL` | `96` | `V[3], A[3], B[3], C[3]` (center, three semi-axis vectors). |
| `4` | `ID_ARB8` | `192` | `V[3], d1[3]..d7[3]` (anchor vertex `p0 = V` and 7 offsets `pi = V + di`; repeated vertices encode ARB7/ARB6/ARB5/ARB4). |
| `7` | `ID_REC` | `144` | Same `V, H, A, B, C, D` layout as `ID_TGC`. |
| `10` | `ID_SPH` | `96` | Same `V, A, B, C` layout as `ID_ELL`. |
| `14` | `ID_ARBN` | `4 + 32 * neqn` | `neqn: u32 BE` followed by `neqn` outward half-space planes `(nx, ny, nz, d)` with `n . p <= d`. |
| `15` | `ID_PIPE` | `4 + 48 * npts` | `npts: u32 BE` followed by `npts` records `(point[3], id, od, bend_radius)` (`f64 BE`). |
| `17` | `ID_RPC` | `80` | `V[3], H[3], B[3], r` (base center, height, parabolic breadth, half-width). |
| `18` | `ID_RHC` | `88` | `V[3], H[3], B[3], r, c` (adds hyperbolic asymptote distance `c`). |
| `19` | `ID_EPA` | `88` | `V[3], H[3], Au[3], r1, r2` (base center, height to apex, semi-axis dir, radii). |
| `20` | `ID_EHY` | `96` | `V[3], H[3], Au[3], r1, r2, c` (adds hyperbolic asymptote distance `c`). |
| `21` | `ID_ETO` | `88` | `V[3], N[3], C[3], r, rd` (center, axis, ellipse major vec, major/minor radii). |

Supported right-circular/orthogonal/convex forms lower to closed, orientable, 2-manifold exact CADIR `BodyKind::Solid` B-reps (`PlaneSurface`, `CylinderSurface`, `ConeSurface`, `SphereSurface`, `TorusSurface`). General ellipsoids (`ID_ELL`), elliptical/oblique `ID_TGC` solids, extended quadrics (`ID_RPC`, `ID_RHC`, `ID_EPA`, `ID_EHY`, `ID_ETO`), and solid/hollow swept `ID_PIPE` solids lower to watertight closed `CornerShadedList` tessellations with outward unit normals. Unbounded, empty, degenerate, or unsupported primitive records emit `brlcad/csg.primitive-decode-pending`.

### 2.6 `ID_PNTS` (`Minor_Type = 41`) point-cloud body

| Offset | Type | Field | Meaning |
| --- | --- | --- | --- |
| 0 | `u32` BE | `count` | Number of points. |
| 4 | `u32` BE | `point_type` | Attribute bitmask: `0` position only, bit `0x1` RGB color (`3 x f64` in `[0.0, 1.0]`), bit `0x2` scale (`1 x f64`), bit `0x4` normal (`3 x f64`). |
| 8 | `f64` BE | `scale` | Default display scale. |
| 16 | records | `points` | `count` interleaved records carrying `v[3]`, optional `rgb[3]`, optional `scale`, and optional `n[3]`, all big-endian `f64`. |

## 3. BRL-CAD v4 granule layout

A BRL-CAD v4 database consists of 128-byte big-endian granules. Granule 0 is `ID_IDENT`:

| Offset | Length | Field | Meaning |
| --- | --- | --- | --- |
| 0 | 1 | `i_id` | `'I'` (`0x49`, `ID_IDENT`). |
| 1 | 1 | `i_units` | Unit code: `0` none, `1` mm, `2` cm, `3` m, `4` in, `5` ft, `6` um, `7` km, `8` yd, `9` mi. |
| 2 | 6 | `i_version` | NUL-padded ASCII `"v4\0\0\0\0"`. |
| 8 | 72 | `i_title` | NUL-terminated ASCII title string. |
| 80 | 48 | padding | Reserved filler bytes to 128-byte granule boundary. |

Subsequent granules start with a 1-byte record type (`'S'` solid, `'C'` combination, `'M'` member, `'A'`/`'B'` ARS, `'P'`/`'Q'` polysolid, `'b'`/`'D'` B-spline, `'a'` ARBN, `'p'` pipe, `'K'` sketch, `'X'` extrude, `'F'` free).

- **`ID_SOLID` (`'S'`):** `s_type` (`u8` at offset 1), `s_name` (16 bytes at `2..18`), `s_cgtype` (`i16 BE` at `18..20`), `s_values` (`24 x f32 BE` at `20..116`, millimeters). `TOR` (`1`), `GENTGC` (`2`) / `REC` (`7`), `GENELL` (`3`) / `SPH` (`10`), and `GENARB8` (`4`, including `ARB4..ARB8`) convert to the shared CSG primitive representation and reuse exact B-rep / tessellation lowering.
- **`ID_COMB` (`'C'`) + `ID_MEMB` (`'M'`):** `c_flags` (`'R'` region), `c_name` (`2..18`), `c_regionid` (`18..20`), `c_aircode` (`20..22`), `c_length` (`22..24`), `c_material` (`26..28`), `c_los` (`28..30`), `c_override` (`30`), `c_rgb` (`31..34`). Following `c_length` `ID_MEMB` granules carry `m_relation` (`'u'`, `'+'`, `'-'`), `m_instname` (`18..34`), and row-major `4x4` `m_mat` (`16 x f32 BE` at `36..100`). Pure-union combinations lower to CADIR hierarchies; non-union combinations stay guarded with `brlcad/csg.boolean-unlowered`.
- **`ID_P_HEAD` (`'P'`) + `ID_P_DATA` (`'Q'`):** `p_name` (`2..18`) followed by `ID_P_DATA` polygon granules carrying `q_count` (`3..=5` at offset 1) and up to 5 vertex triples (`f32 BE` at `4..64`), fan-triangulated into a CADIR `TessellationMesh::List`.

Unsupported v4 granules (e.g., `ID_ARS_A`/`ID_ARS_B`, `ID_BSOLID`, `ID_ARBN`, `ID_PIPE`, unsupported `s_type`) emit `brlcad/v4.body-decode-pending`.
