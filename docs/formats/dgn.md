<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Bentley MicroStation DGN (`.dgn`)

Bentley MicroStation DGN files occur in two distinct binary container formats: V7 (Intergraph Standard File Format, ISFF) and V8 (Microsoft Compound File Binary, CFB).

## V7 (ISFF)

A V7 DGN file is a flat sequence of little-endian 16-bit-word-framed elements.

### Element Header

Every element begins with a 4-byte header:

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `u16` LE | Bit 15: deleted flag. Bits 14..8: element type (`0..127`). Bit 7: complex flag. Bits 5..0: level (`0..63`). |
| `0x02` | `u16` LE | `words_to_follow` (`wtf`). Total element size is `(wtf + 2) * 2` bytes. |

The word value `0xFFFF` terminates the element stream as the EOF sentinel.

### Terminal Control Block (Element Type 9)

The file starts with an element of type `9` (Terminal Control Block, TCB), with the deleted and complex flags cleared. Standard files store a `wtf` of `766` (1536 bytes).

Fixed offsets relative to the start of the TCB element:

| Offset | Encoding | Field |
| --- | --- | --- |
| `1112` | Middle-endian `u32` (`hi` word at `+0`, `lo` word at `+2`) | `sub_per_master` |
| `1116` | Middle-endian `u32` (`hi` word at `+0`, `lo` word at `+2`) | `uor_per_sub` |
| `1120` | 2-byte ASCII | `master_unit_label` |
| `1122` | 2-byte ASCII | `sub_unit_label` |
| `1214` | `u8` bitfield | Bit `0x40` set marks a 3D file; clear marks a 2D file. |
| `1240` | VAX D-float (`8` bytes) | Global origin `X` in UORs |
| `1248` | VAX D-float (`8` bytes) | Global origin `Y` in UORs |
| `1256` | VAX D-float (`8` bytes) | Global origin `Z` in UORs |

When both `sub_per_master` and `uor_per_sub` are non-zero, dividing the global origin UORs by `sub_per_master * uor_per_sub` yields master units. Standard master-unit labels (`MM`, `CM`, `M`, `KM`, `UM`, `IN`, `FT`, `YD`, `MI`, case-insensitive) convert master units to millimeters; unrecognized labels or zero working-unit products fall back to `1.0` with a diagnostic loss. Point coordinates convert from UORs via `(uor - global_origin_uor) * mm_per_uor`; distances and radii scale by `mm_per_uor`.

### Common Graphic Display Header

Every graphic element and color table begins with a 36-byte (18-word) display header:

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `u16` LE | `w0` (deleted bit 15, element type bits 14..8, complex bit 7, level bits 5..0) |
| `0x02` | `u16` LE | `words_to_follow` (`wtf`) |
| `0x04` | `6 ×` middle-endian `i32` | Range box (`xlow`, `ylow`, `zlow`, `xhigh`, `yhigh`, `zhigh`) |
| `0x1C` | `u16` LE | `graphic_group` |
| `0x1E` | `u16` LE | `index_to_attrib` |
| `0x20` | `u16` LE | `properties` |
| `0x22` | `u16` LE | `symbology` (`style` bits 2..0, `weight` bits 7..3, `color` bits 15..8) |

### Decoded V7 Graphic Elements & Color Table

- **Type `5` Color Table:** `screen_flag` (`u16` at `0x24`), background RGB triple (`0x26..0x29`), and RGB triples for palette indices (standard 806-byte form stores index `255` as background at `0x26` and indices `0..=254` at `0x29..0x326`; extended 809-byte form stores a separate background triple followed by indices `0..=255`).
- **Type `3` Line:** 2 endpoints (2D or 3D middle-endian `i32` UORs) lowered to exact `LineCurve` wire bodies.
- **Type `4` Line String & Type `6` Shape:** `u16` vertex count at `0x24` followed by 2D or 3D middle-endian `i32` UOR vertices. Line strings lower to `PolylineCurve` wire bodies; planar non-self-intersecting shapes lower to `BodyKind::Sheet` faces on `PlaneSurface`, falling back to closed wire rings otherwise.
- **Type `15` Ellipse & Type `16` Arc:** VAX D-float `primary_axis`, `secondary_axis`, 2D rotation angle (middle-endian `i32` in `1/360000` deg) or 3D quaternion (`4 ×` middle-endian `i32` scaled by `2^31 - 1`), and VAX D-float origin. Arcs prepend `start_angle` and signed `sweep_angle` (middle-endian `i32` in `1/360000` deg, supporting two's-complement and sign-bit `0x80000000` magnitudes). Equal axes lower to `CircleCurve`; distinct axes lower to `EllipseCurve`.
- **Type `17` Text & Type `7` Text Node:** Font, justification, length/height multipliers, 2D angle or 3D quaternion, middle-endian `i32` origin, and ASCII text bytes lowered to `PmiAnnotation` (`PmiDefinition::Note`). Text nodes group child Type `17` strings separated by LF.
- **Type `12` Complex Chain & Type `14` Complex Shape:** `totlength` (`u16`) and `numelems` (`u16`) followed by complex-flagged child elements lowered into compound wire bodies.
- **Type `2` Cell Header:** `totlength` (`u16`), two RAD50 `u16` name words (up to 6 ASCII characters), class, level mask, range box, 2D `2×2` or 3D `3×3` middle-endian `i32` transformation matrix (scaled by `2^31`), and UOR origin, followed by complex-flagged child elements grouped into a named `ProductDefinition` + `Occurrence`.
- **Type `27` B-Spline Curve Header + Type `21` Poles + Type `26` Knots + Type `28` Weights:** `desc_words`, `flags` (order offset `flags & 0x0F` giving `order = (flags & 0x0F) + 2`, rational `0x40`, closed `0x80`), pole/knot counts, poles (middle-endian `i32` UORs), optional normalized knots (or uniform clamped default when absent), and optional positive weights (scaled by `2^31 - 1`) lowered to exact `NurbsCurve` wire bodies.
- **Type `11` Parametric Curve (Overhauser / Catmull-Rom):** `u16` vertex count `n` (`n >= 4`) at `0x24` followed by 2D or 3D middle-endian `i32` UOR vertices. First and last vertices act as tangent guides; the `n - 3` spans interpolating `P[1]..P[n-2]` convert identically to a connected chain of degree-3 clamped Bézier `NurbsCurve` wire edges.
- **Type `22` Point String:** `u16` point count `n` at `0x24` followed by 2D or 3D middle-endian `i32` UOR points (optionally followed by per-point 2D rotation angles or 3D quaternions bounded by element size), lowered to `PointCloud` records with layer and color appearance bindings.
- **Type `23` Truncated Cone:** `u16` cone type/flags at `0x24` (bit `0x8000` selects open `BodyKind::Sheet`; otherwise closed `BodyKind::Solid`), 3D quaternion (`4 ×` middle-endian `i32` scaled by `2^31 - 1` at `0x26..0x36`), VAX D-float `radius1` (`0x36`) and `radius2` (`0x3E`), and VAX D-float centers `center1` (`0x46..0x5E`) and `center2` (`0x5E..0x76`). Equal radii lower to exact analytic `CylinderSurface` faces; distinct radii (including pointed cones with one radius equal to `0`) lower to exact analytic `ConeSurface` faces with planar circular end caps when closed.
- **Type `24` B-Spline Surface Header + Type `21` Poles + Type `26` Knots + Type `28` Weights (+ optional Type `25` Boundary):** `desc_words` (`0x24`), `flags_u` / `flags_v` (orders `(flags & 0x0F) + 2`, rational `0x40`, closed `0x80`), pole/knot/boundary counts (`0x2A..0x34`), pole grid (`u` varying fastest in ISFF, transposed to `rows[u][v]`), optional U/V knot vectors (split across two Type `26` records or one combined record, defaulting to uniform clamped knots when omitted), and optional positive weights lowered to exact `NurbsSurface` `BodyKind::Sheet` faces with boundary iso-curves and UV pcurves. When Type `25` trim boundaries are declared or attached, the untrimmed surface is lowered and `dgn/elements.decode-pending` records the unapplied trim.
- **Type `18` 3D Surface Header & Type `19` 3D Solid Header:** `totlength` (`0x24`), `numelems` (`0x26`), `subtype` (`0x28`), `bound_elems` (`0x29`), and complex-flagged child profile elements. Projection (`subtype == 0`) lowers matching planar polygons to exact `PlaneSurface` prisms, matching circular ellipses to exact `CylinderSurface` bodies, and general profiles to shaded `Tessellation` meshes. Revolution (`subtype == 8`, optional sweep angle at `0x2A`) and ruled/cross-section lofts (`subtype` `1`, `2`, `4`, `9`) lower to shaded `Tessellation` meshes; unsupported subtypes or unlowerable child profiles emit `dgn/elements.decode-pending`.

Used element levels (`0..=63`) map to `PresentationLayer` records; resolved RGB colors deduplicate into `Appearance` records bound to lowered bodies, point clouds, and tessellations.

### VAX D-float Conversion

Each VAX D-float occupies four little-endian 16-bit words `(w0, w1, w2, w3)`:

- Sign bit: bit 15 of `w0`.
- Biased exponent: `(w0 >> 7) & 0xFF`. When zero and sign is zero, the value is `0.0`. When zero and sign is one, the value is a reserved operand.
- Value for non-zero exponent: `(-1)^sign * 0.1f * 2^(exp - 128)`, equal to `(-1)^sign * 1.f * 2^(exp - 129)` where `f` is the 55-bit fraction formed by `((w0 & 0x7F) << 48) | (w1 << 32) | (w2 << 16) | w3`.

### Common Element Types

Element type `5` carries the color table. Element types `2, 3, 4, 6, 7, 11, 12, 14–19, 21–28, 33–37, 87, 88, 94–97, 106, 107` carry graphic or cell geometry. Element types `8`, `9`, `10`, and `66` carry control and application records.

`dgn/container.noncanonical` carries strict floor Warning (CADIR §3.2) in both
forms: the reader recovers from a container deviation or a damaged element
stream.

## V8 (OLE2/CFB)

A V8 DGN file is a Microsoft Compound File Binary (CFB v3/v4) container with signature `D0 CF 11 E0 A1 B1 1A E1`.

### Detection Signature

To distinguish DGN V8 from other CFB-based CAD formats, the root directory carries DGN-specific entries:

- `Dgn~H` or `Dgn^H` paired with at least one of `Dgn~Mf`, `Dgn-Md`, `Dgn-Mh`, `Dgn~S`, `Dgn^Nm`, or `Dgn^Ix`; or
- `Dgn~Mf` paired with `Dgn-Md` or `Dgn-Mh`.

### Streams and Storages

| Path | Role | Encoding |
| --- | --- | --- |
| `Dgn~H` | File header | 20-byte prefix followed by a zlib (RFC 1950) stream (or direct zlib stream starting at offset `0`). |
| `Dgn~Mf` | Manifest | zlib (RFC 1950) stream. |
| `Dgn~S` | Session / settings | Binary stream. |
| `Dgn-Md/#<hex>/Dgn~Mh` | Model header | zlib (RFC 1950) stream containing fixed numeric fields followed by tagged UTF-16LE records. |
| `Dgn-Md/#<hex>/Dgn^G/*` | Model graphic elements | Storage holding chunked element streams (commonly 16-byte header + zlib payload). |
| `Dgn-Md/#<hex>/Dgn^C/*` | Model control elements | Storage holding chunked control element streams. |
| `Dgn^Ix/Dgn~Mix` | Model index | zlib (RFC 1950) stream. |
| `Dgn^Nm/*` | Non-model tables | Storage holding chunked table streams (commonly 16-byte header + zlib payload). |
| `\x05SummaryInformation` | OLE summary properties | `[MS-OLEPS]` property set (`FMTID F29F85E0-4FF9-1068-AB91-08002B27B3D9`), optionally carrying a `VT_CF` `CF_DIB` thumbnail at PID `17`. |
| `\x05DocumentSummaryInformation` | OLE document summary | `[MS-OLEPS]` property set (`FMTID D5CDD502-2E9C-101B-9397-08002B2CF9AE`). |

### Model Header Tagged Text Records

Inside an inflated `Dgn~Mh` stream, UTF-16LE string fields follow a 12-byte record prefix:

| Offset | Type | Field |
| --- | --- | --- |
| `0x00` | `u16` LE | Record flag/length word (`0x10xx`). |
| `0x02` | `u16` LE | Marker `0x56D2` (bytes `D2 56`). |
| `0x04` | `u32` LE | Field ID (`1` = model name, `2` = description, `19` = master unit label, `20` = sub unit label). |
| `0x08` | `u32` LE | Byte length of the following string value, including its 2-byte prefix. |
| `0x0C` | 2 bytes | String prefix `FF FD` followed by UTF-16LE code units. |

### OLE Thumbnail Extraction

When `\x05SummaryInformation` contains property ID `17` (`VT_CF`, type `71`) with built-in clipboard format `-1` (`0xFFFFFFFF`) and a leading `u32` LE tag equal to `8` (`CF_DIB`), the remaining bytes hold a Windows `BITMAPINFOHEADER` DIB. Prepending a 14-byte `BITMAPFILEHEADER` (`"BM"`, total file size, reserved zero, pixel-data offset derived from header size and color-table length) produces a standalone `image/bmp` asset.
