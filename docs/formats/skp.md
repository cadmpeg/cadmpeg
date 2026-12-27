<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# SketchUp `.skp` format specification

## 1. File preamble

A SketchUp `.skp` or `.skb` file opens with two MFC UTF-16LE length-prefixed strings.

An MFC UTF-16LE string starts with the 3-byte marker `FF FE FF`, followed by a code-unit count and `2 * count` bytes of little-endian UTF-16 data. A count below `0xFF` is stored as one `u8`. A count of `0xFF` introduces a `u16` LE count; a `u16` count of `0xFFFF` introduces a `u32` LE count.

1. **Signature string (32 bytes):** `FF FE FF 0E` followed by UTF-16LE `SketchUp Model` (14 UTF-16 code units).
2. **Version string:** MFC UTF-16LE `{major.minor.build}`, where `major`, `minor`, and `build` are decimal integers (for example `{6.0.1}`, `{16.1.1449}`, `{20.2.160}`, `{21.0.0}`, `{23.2.0}`).

The bytes immediately after the version string select one of two container layouts: the VFF ZIP archive (`skp:vff`) when the next 3 bytes are ASCII `VFF`, or the classic MFC binary stream (`skp:classic`) otherwise. An unconfirmed pre-version-6 ANSI preamble variant is tracked in `SK-02` in `skp-open-items.md`.

Both families store lengths and coordinates in inches in a right-handed Z-up frame. Neutral CADIR output converts every length, position, origin, and translation to millimetres by multiplying by `25.4`.

## 2. Classic binary stream (`skp:classic`)

Classic SketchUp files (major versions through 20) store a flat little-endian MFC `CArchive` stream immediately after the preamble. Backup `.skb` files use the identical layout.

### 2.1 Header and `CVersionMap`

Immediately after the version string:

1. **Model identifier (16 bytes):** a 16-byte GUID value.
2. **Saved path:** an MFC UTF-16LE string holding the last saved file path, or an empty string (`FF FE FF 00`).
3. **Save timestamp (`u32` LE):** seconds since the Unix epoch (`1970-01-01T00:00:00Z`).
4. **`CVersionMap` class header (17 bytes):** MFC new-class marker `FF FF`, schema `00 00`, ASCII length `0B 00`, and ASCII `CVersionMap`.
5. **`CVersionMap` entries:** repeated pairs of `(class_name, class_version)` where `class_name` is an MFC UTF-16LE string and `class_version` is a `u32` LE schema version. The table ends at the sentinel entry `("End-Of-Version-Map", 0)`.

### 2.2 Post-`CVersionMap` header and `CDib` preview

Immediately after the `End-Of-Version-Map` entry follow three `u32` LE words: a format flag (`1` or `2`), a constant word (`1200` / `0x04B0`), and a thumbnail indicator (`0` when no preview image follows, nonzero when a `CDib` preview follows).

When a preview is present, the `CDib` object starts with the 10-byte MFC class marker `FF FF 03 00 04 00` followed by ASCII `CDib`. In major versions 18 through 20, an 8-byte `u64` LE field precedes the `CDib` marker. Immediately after `CDib`:

- `image_format` (`u32` LE): `4` identifies PNG, `1` identifies JPEG, `3` identifies TIFF.
- `image_len` (`u32` LE): byte length of the image payload.
- `image_bytes` (`image_len` bytes): raw encoded image bytes.
- `jpeg_quality` (`u32` LE, major versions 6 and later when `image_format == 1`).

After `preview`: a `u32` LE word, reserved padding (`3` bytes in version 3, `6` bytes in versions 4 through 16, `7` bytes in versions 17 and later), `no_scale_mask` (`u32` LE, major versions 7 and later), and the model description string.

### 2.3 Top-level object stream order

All classes and serialized objects share one 1-based MFC store-map counter. `CVersionMap` occupies class slot `1` and object slot `2`. A `u16` tag `0x0000` encodes null, `0xFFFF` introduces a new class (`schema: u16`, `name_len: u16`, ASCII class name), `0x8000 | slot` instantiates an existing class, `0x7FFF` precedes a `u32` LE extended tag (class reference when bit `31` is set, back-reference otherwise), and `1..=0x7FFE` is a back-reference to an earlier object slot.

When `CEntity` schema version is `5` or higher (major versions 17 and later), an entity preamble stores a `CAttributeContainer` object tag followed by a persistent identifier varint (one bitmask byte `mask`, then one little-endian byte for each set bit `0..=7`). Major versions 4 through 16 store only the `CAttributeContainer` object tag. Major version 3 omits the entity preamble on `CDrawingElement` subclasses, `CRelationship`, and `CViewPage`.

The classic stream contains these sections in fixed order from `CVersionMap` to end of file:

1. Model header and `preview` `CDib` (§2.2).
2. `SUOptionsManager`, model `CAttributeContainer`, and one object reference (major versions 7 and later).
3. Start camera: inline 129 bytes storing eye position, unit look direction (no stored target distance), and up vector (version 3), or `CCamera` object storing eye position, target point, and up vector (versions 4 and later).
4. `CRenderingOptions` body (schema `22` = 125 B without preamble, `25` = 129 B, `28` = 144 B, `32` = 179 B, `35` = 187 B, `36` = 206 B, `37` = 211 B, `38` = 212 B, `39` = 213 B) followed by `post_ro` (`4` bytes before version 6, `8` bytes in version 6 and later).
5. Root `CComponent` base: `CDrawingElement` draw base (`7` bytes in versions 3 and 4, `8` bytes in versions 5 and later) followed by its layer reference (`0x0000`, `u16` back-ref, `0x7FFF` extended ref, or inline `CLayer`).
6. `CMaterialManager`: entity preamble (versions 4 and later), `material_count: u32`, `material_count` `CMaterial` objects, `active_material` reference.
7. `CLayerManager`: entity preamble (versions 4 and later), `layer_count: u32`, `layer_count` `CLayer` objects, `active_layer` reference.
8. `CDefinitionList`: root `CLayerGroup` body when `CLayerManager` schema is `7` or higher, `definition_count: u32`, `definition_count` `CComponentDefinition` objects.
9. Root entities: `root_count: u32`, `root_count` object tags (`CVertex`, `CEdge`, `CFace`, `CComponentInstance`, `CGroup`, `CImage`, `CConstructionLine`, `CConstructionPoint`, `CSectionPlane`, `CDimensionLinear`, `CDimensionRadial`, `CPolyline3d`, `CText`).
10. Root relationships: `rel_count: u32`, `rel_count` `CRelationship` objects, `u16` terminator.
11. `CShadowInfo`: entity preamble (versions 4 and later), timestamp (`u32`), DST flag (`u8`), city and country strings, longitude, latitude, timezone offset (`3 x f64`), north vector (`3 x f64`), 4-byte flags, light (`u32`), dark (`u32`), `use_sun` (`u8`).
12. `CPageList`: entity preamble (versions 4 and later), `page_count: u32`, `page_count` `CViewPage` objects, `selected_page` reference.
13. `CSketchCS` (model axes): `3` bytes (version 3) or entity preamble, optional `u8` (versions 4 through 16), and second entity preamble (versions 4 and later); then `7` bytes and four 3D vectors (`origin`, `x`, `y`, `z`).
14. Zero-filled `post_axes` block: `61` bytes (version 3), `63` bytes (version 4), `64` bytes (versions 5 and 6), `68` bytes (versions 7 and later).
15. Pre-v7 `SUOptionsManager` plus `4` bytes (versions 3 through 6).
16. `CDimensionStyle`: entity preamble (versions 4 and later), `CSkFont` object, `58` bytes.
17. `CTextStyle`: entity preamble (versions 4 and later), `CSkFont` object, `18` bytes (versions 3 through 5) or `22` bytes plus a second `CSkFont` object (versions 6 and later).
18. `CFontManager`: entity preamble (versions 4 and later), `font_count: u32`, `font_count` `CSkFont` objects; in versions 19 and later, inline `CLineStyleManager` (entity preamble, `line_style_count: u32`, `CCustomLineStyle` objects, `u16` terminator); in versions 6 through 18, trailing `u16`.
19. `CSkpStyleManager` (versions 6 and later): entity preamble, `style_count: u32`, `CSkpStyle` objects, `active_style`, `working_style`, `style_changed: u8`.
20. `CWatermarkManager` (versions 7 and later): entity preamble, `watermark_count: u32`, `watermark_count` `CWatermark` objects, `selected: u32`, `display: u8`. Version 6 writes `6` bytes here.
21. Classification schemas (versions 14 and later): `schema_count: u32`, `schema_count` `CSchemaZipFile` objects; optional trailing `u32` at end of file (versions 18 and later).

### 2.4 Core entity and attribute encodings

- `SUOptionsManager`: `version: u32`, `provider_count: u32`, then providers (`name`, repeated `(key, type: u8, typed_value)` terminated by empty key).
- `CAttributeNamed`: entity preamble, `header: u32`, dictionary name, repeated `(key, type: u8, typed_value)` terminated by empty key, trailing `u32` when `CAttributeNamed` schema is `1` or higher (versions 7 and later).
- **Attribute value type codes:** `0x00` nil, `0x04` `i32`, `0x06` `f64`, `0x07` `bool`, `0x09` Unix time (`u32`), `0x0A` string, `0x0B` array (`count: u32`, `count` typed elements), `0x0C` length in inches (`f64`), `0x11` `Point3d` (`3 x f64`), `0x12` `Vector3d` (`3 x f64`). Rare scalar codes `0x02`, `0x03`, `0x05`, and `0x08` are tracked in `SK-10` in `skp-open-items.md`.
- `CAttributeContainer`: entity preamble, `0x0000`-terminated sequence of `CAttributeNamed` or `CFaceTextureCoords` objects.
- `CFaceTextureCoords`: entity preamble, `u32`, `24 x f64` (`uvf[9]`, `pf[3]`, `uvb[9]`, `pb[3]`), two `u32`-counted arrays of `4 x f64` `(sx, sy, px, py)` pins, `front_flags: u32`, `back_flags: u32`.
- `CVertex`: entity preamble, position (`3 x f64`).
- `CEdge`: entity preamble (versions 4 and later), draw base, `v1` (`CVertex`), `v2` (`CVertex`), `curve` (`CCurve`, `CArcCurve`, or null).
- `CCurve` / `CArcCurve`: entity preamble, two `CEdge` objects before version 4, `flag: u8`, `declared_segments: u32`. `CArcCurve` adds `center`, `normal`, `x_axis` (`3 x 3 x f64`), `start_angle`, `end_angle` (`2 x f64`), `y_axis` (`3 x f64`). Internal flag bytes on curves, loops, and line styles are tracked in `SK-18` in `skp-open-items.md`.
- `CEdgeUse`: entity preamble, `edge` (`CEdge`), `reversed: u8`, `parent_loop` (`CLoop`).
- `CLoop`: entity preamble, `2`-byte flags (byte `0` equals `1` for outer loops and `0` for inner loops), `0x0000`-terminated `CEdgeUse` sequence.
- `CFace`: entity preamble (versions 4 and later), draw base, plane equation (`4 x f64`, `(nx, ny, nz, d)`), `loop_count: u32`, `CLoop` objects, `back_material` reference.
- `CComponentDefinition`: entity preamble, base bytes (`13` v3, `19` v4, `20` v5 through v16, `22` v17 and later), layer list, active layer, optional root `CLayerGroup` (`CLayerManager` schema `7` or higher), `u32`, entity list, relationship list, `u16`, 16-byte GUID, `name`, `description`, `path`, `timestamp: u32`, behavior block (`31` B v3, `34` B v4 through v6, `38` B v7 through v16, `39` B v17 and later: `cuts_opening` at byte `25`/`27`/`28`, `is_2d` at byte `26`/`28`/`29`, `always_face_camera` `0x01` and `shadows_face_sun` `0x02` at byte `len - 1` in v4 through v6 or `len - 5` in v7 and later, `no_scale_mask: u32` at `len - 4..len` in v7 and later; remaining bytes such as offset `0` and `snap_to` are tracked in `SK-04` in `skp-open-items.md`), `kind: u32`, `CThumbnail`.
- `CComponentInstance` / `CGroup` / `CImage`: entity preamble (versions 4 and later), draw base, `definition` reference, `13 x f64` transform (same row-major linear block and homogeneous multiplier as §3.4), optional instance name (versions 5 and later), 16-byte GUID (versions 14 and later).
- `CLayer`: entity preamble, `name`, `hidden: u8` (plus `2` reserved bytes in versions 4 through 16, and `2` reserved bytes plus persistent ID varint in versions 17 and later), material name, texture flag (`u8` in versions 6 and later, `u16` earlier), color or texture block, optional `CCustomLineStyle` reference (`CLayer` schema `3` or higher).
- `CMaterial`: entity preamble, `name`, texture flag, color or texture block (`CDib`, width and height in inches, filename, `avg_rgba` at bytes `0..4`, pad byte `4`, `rgba` at bytes `5..9`, extra string, `mat_type: u32`, `colorize_type: u32`, `transparency: f64`, `use_transparency: u8`).
- `CCustomLineStyle`: entity preamble (repeated once when schema is `2`), `name`, dash `pattern`, `3 x f64`.
- `CLayerGroup`: entity preamble, `name`, `subfolder_count: u32`, `CLayerGroup` objects, `layer_count: u32`, non-inline `CLayer` refs, `visible: u8`.
- `CSkpStyle`: entity preamble, 16-byte GUID, source path, `version: u32`, `name`, `description`, `item_count: u32`, keyed items (`oid: u32`, `nvals: u32`, typed values; `oid == 5001` stores `CWatermark` objects; `oid == 1013` stores sketchy-edge parameters, width table, and `CDib` strokes, tracked in `SK-05` in `skp-open-items.md`).
- `CViewPage`: entity preamble (versions 4 and later), `name`, `description`, `flags: u32`; `0x01` gates camera (inline 129 B in version 3 or `CCamera`), `0x02` gates `CRenderingOptions` plus `CSkpStyle` (versions 6 and later), `0x04` gates `CShadowInfo` plus `u8`, `0x08` gates axes block (`SK-05`), `0x10`, `0x20`, and `0x40` gate hidden entity, layer, and section reference lists. Trailer layout is tracked in `SK-05` in `skp-open-items.md`; versions 6 and later include `CBackgroundImage`, and versions 8 and later add an optional PNG thumbnail.
- `CBackgroundImage`: entity preamble, `filename`; versions 7 and later write `4` B, `CDib`, `4 x u32`, `u8`, `f64`, `npts: u32`, `npts x 3 x f64`, and `32` B (version 7) or `36` B (versions 8 and later). Version 6 writes `u8`, `f64`, `npts: u32`, `npts x 3 x f64`, and `CDib`.
- `CDimensionLinear`: entity preamble (versions 4 and later), draw base, `text`, `CSkFont` and `5` B (versions 6 and later), two connection blocks, plane tail (`72` B versions 6 and later, `68` B earlier).
- `CDimensionRadial`: entity preamble (versions 4 and later), draw base, `text`, `CSkFont` and `5` B (versions 6 and later), non-inline curve ref, `2 x f64` leader, `is_diameter: u8`.
- `CPolyline3d`: entity preamble (versions 4 and later), draw base, `point_count: u32`, `point_count x 3 x f64` (`SK-07` in `skp-open-items.md`).
- `CText`: entity preamble (versions 4 and later), draw base, `CSkFont`, `2 x f64` screen coordinates, connection block, `63`-byte tail, `text`, `5` zero bytes.
- `CConstructionLine` / `CConstructionPoint` / `CSectionPlane`: entity preamble (versions 4 and later), draw base, geometry fields (`6 x f64` in version 3 or `8 x f64` plus `4` B in versions 4 and later for construction lines; `2 x 3 x f64` plus `u8` for construction points; `4 x f64` plus optional `name` and `symbol` strings for section planes).
- `CWatermark`: entity preamble, `info_found: u8`, `info_filename`, `29` B display block (`SK-14` in `skp-open-items.md`), `name`, `CDib`.
- `CSchemaZipFile`: `dir_path`, `schema_name`, `zip_len: u32`, ZIP bytes.

## 3. VFF ZIP archive (`skp:vff`)

SketchUp 2021 and later (major versions 21 and above) store a VFF header followed by an embedded ZIP archive.

### 3.1 VFF header

Immediately after the version string:

- `magic` (3 bytes): ASCII `VFF` (`56 46 46`).
- `header_len` (`u16` LE): byte length of the remaining VFF header payload (minimum `8`).
- `vff_major` (`u16` LE): VFF major format version (`1`).
- `vff_minor` (`u16` LE): VFF minor schema version (for example `8`, `13`, `17`, `18`, `1000`).
- `header_field` (`u32` LE): 4-byte header word (`SK-01` in `skp-open-items.md`).
- Any additional `header_len - 8` trailing header bytes.

The embedded ZIP archive begins immediately at `preamble_end + 5 + header_len` with a standard ZIP local file header (`50 4B 03 04`). Central-directory local-header offsets inside the ZIP are relative to the start of the embedded ZIP slice (`0`).

### 3.2 Archive members

Standard members inside the embedded ZIP archive include:

- `meta/meta.dat`: binary TLV document metadata.
- `model.dat`: binary TLV model geometry, entity, layer, and scene data.
- `meta/model_thumbnail.png` and `meta/preview_thumbnail.png`: optional preview images (PNG, or JPEG under a `.png` name in some releases).
- `materials/<name>/material.xml` and optional texture image files: UTF-8 XML material definitions (`http://sketchup.google.com/schemas/sketchup/1.0/material`).
- `styles/<name>/style.xml`: UTF-8 XML display style definitions (`http://sketchup.google.com/schemas/sketchup/1.0/style`).
- `thumbnails/<name>.png` and `watermarks/<name>.png`: optional component thumbnails and watermark images.

### 3.3 TLV framing (`meta/meta.dat` and `model.dat`)

Both `meta/meta.dat` and `model.dat` use little-endian tag-length-value (TLV) records:

- `tag` (`u16` LE): record identifier.
- `length` (`u32` LE): byte length of `payload`.
- `payload` (`length` bytes): scalar value, UTF-8 string, or nested sequence of child TLV records.

`meta/meta.dat` opens with root container tag `0x0064` (100). Child tags inside `0x0064` include `0x0066` (16-byte GUID; byte order tracked in `SK-01` in `skp-open-items.md`), `0x0067` / `0x0068` (model and preview thumbnail wrappers `0x2328` -> `0x2329` format `u32`, `0x232A` archive member path), `0x006A` (title), `0x006B` (description), `0x006D` (unit name), `0x006F` (saved file path), `0x0073` / `0x0074` (VFF major/minor), `0x0075` (application version), `0x0076` / `0x0077` (schema major/minor), and `0x0078` (save history `0x00C8` -> `0x00C9` -> `0x00CA` with `0x00CB` client, `0x00CC` timestamp, optional `0x00CD` 8-byte token).

`model.dat` opens with root container tag `0x01F4` (500). Optional newer top-level tags `0x0211`, `0x0213`, `0x0214`, `0x0215`, and `0x0218` are tracked in `SK-03` in `skp-open-items.md`.

### 3.4 `model.dat` sections and entity encoding

VFF entity and persistent identifiers (`0x05DE`, `0x07D2`, `0x1967`, `0x3C91`) are plain zero-trimmed unsigned little-endian integers (`1..=8` bytes).

- **Section `0x01F6` (root entities):** holds root container `0x1388`.
- **Section `0x01F7` (materials):** `0x30D4` -> `0x30D5` -> `0x32C8` records (`0x05DC` base, `0x32CC` folder/name, `0x32CA` owner flag: `0` model material, `1` entity-owned material such as a tag colour record inside `0x3C8F` or an image entity material inside `0x01F7`, `0x32CB` marker, `0x32CD` optional JPEG quality, `0x32CE` optional thumbnail wrapper), plus optional `0x30D6` active material ID (transient editor selection identifier).
- **Section `0x01F8` (layers and tag folders):** `0x3A98 > 0x3A99 > 0x3C8C` tags (`0x3C8D` name, `0x3C8E` hidden byte, `0x3C8F` inline `0x32C8` tag-owned material with `0x32CA == 1`, `0x3C90` tail, `0x3C91` optional line style ID), `0x3A9A` active layer ID, and `0x3A9B > 0x3E80` recursive tag folders (`0x05DC > 0x05DE` entity ID, `0x3E81` UTF-8 name, `0x3E82` hidden byte, `0x3E83` nested `0x3E80` subfolders, `0x3E84` member tag entity IDs, and `0x3E85` flag tracked in `SK-08` in `skp-open-items.md`).
- **Section `0x01F9` (definitions):** `0x1770 > 0x1771 > 0x157C` records (`0x1388` entities, `0x157D` GUID, `0x157E` name, `0x157F` description, `0x1580` source path, `0x1581` load time, `0x1582` internal flag, `0x1583` kind: `0` component, `1` group, `2` image, `0x1585` thumbnail wrapper, `0x1B58` behaviour with `0x1B59` `snap_to`, `0x1B5A` `no_scale_mask`, `0x1B5B` `cuts_opening`, `0x1B5C` `is_2d`, `0x1B5D` `always_face_camera`, `0x1B5E` `shadows_face_sun`).
- **Section `0x01FA`:** model camera (`0x34BC`).
- **Section `0x01FB`:** rendering options (`0x733C`).
- **Section `0x01FC`:** coordinate axes (`0x4650`).
- **Section `0x01FD`:** fonts (`0x4E20 > 0x4E21 > 0x5014`).
- **Section `0x01FE` / `0x01FF`:** text style (`0x57E4`) and dimension style (`0x5FB4`) defaults.
- **Section `0x0200` (options providers):** `0x61A8 > 0x61A9 > 0x61AA` (`0x61AB` name, `0x61AC` entries of `0x61AD` key and `0x38A4` value), including `UnitsOptions` (`LengthUnit`: `0` in, `1` ft, `2` mm, `3` cm, `4` m, `5` yd).
- **Section `0x0203` (watermarks):** `0x2CEC` containing watermark list `0x2CED` (`0x2EE0` entries) and 4-byte field `0x2CEE` (empty manager holds empty `0x2CED` and zero `0x2CEE`).
- **Section `0x0204` (shadows and location):** `0x6590` (`0x6591` time, `0x6592` DST, `0x6593` city, `0x6594` country, `0x6595` longitude, `0x6596` latitude, `0x6597` timezone offset, `0x6598` north unit vector, `0x6599..0x659D` display flags, `0x659E` light, `0x659F` dark, `0x65A0` sun-shading flag).
- **Section `0x0205` (classifications):** `0x6784` records holding `0x6785` source directory path, `0x6786` schema name, and `0x6787` archive member path.
- **Section `0x0206` (display styles):** `0x6978` (`0x6979` list of `0x6B6C`, `0x697A` selected style ID, `0x697B` working style wrapper, `0x697C` modified/dirty editor flag).
- **Section `0x0207` (scenes):** `0x6D60 > 0x6D61 > 0x7148` (`0x6F54` base/name/description, `0x7149` flags, `0x714A` camera, `0x714B` hidden entity IDs, `0x714C` style ID, `0x714D` rendering options, `0x714E` shadows, `0x714F` axes, `0x7150` hidden layer IDs, `0x7151` active section plane IDs, `0x7152` animation flag, `0x7153` display name, `0x7154` transition time, `0x7155` delay time, `0x7157` thumbnail flag, `0x7158` thumbnail path; optional `0x6D62` active scene ID).
- **Section `0x0208` (line styles):** `0x4074 > 0x4075 > 0x4076` (`0x05DE` persistent ID, `0x4077` name, `0x4078` dash pattern, `0x4079` `f64` length scale, `0x407A` `f64` width scale, `0x407B` 4-byte field tracked in `SK-09` in `skp-open-items.md`, `0x407C` `u8` user-defined flag).
- **Section `0x0209`:** root model attribute dictionaries (`0x36B1 > 0x36B2 > 0x36B3`).

**Instance transform (`0x1966`, 104 bytes = 13 × `f64` LE):** `[m0, m1, m2, m3, m4, m5, m6, m7, m8, m9, m10, m11, m12]`. The linear 3×3 block is **row-major** (`[[m0, m1, m2], [m3, m4, m5], [m6, m7, m8]]`), `(m9, m10, m11)` is the translation in inches, and `m12` (`1/w`) **multiplies** all twelve entries. For a column vector `p`, `p' = m12 * (M * p + t)`.

**Attribute dictionaries (`0x05DC > 0x05DD > 0x36B1 > 0x36B2 > 0x36B3`):** `0x36B4` names the dictionary and `0x36B5` pairs `0x36B6` keys with `0x38A4` values (`0x38A7` `i32`, `0x38A9` `f64`, `0x38AA` `bool`, `0x38AC` `u32` time, `0x38AD` UTF-8 string, `0x38AE` array of `0x38A4`, `0x38AF` length in inches `f64`, `0x38B4` `Point3d`, `0x38B5` `Vector3d`, empty as nil).

Inside each `0x1388` container: `0x1389`/`0x09C4` vertices (`0x09C5`), `0x138A`/`0x0BB8` edges (`0x07D0`, `0x0BB9`, `0x0BBA`, optional `0x0BBB`), `0x138B`/`0x0DAC` faces (`0x07D0`, optional `0x0DAF` back material, `0x0DAD` plane, `0x0DAE` loops `0x1194 > 0x1195 > 0x0FA0` with `0x0FA1` edge ID and `0x0FA2` reversed flag), `0x138C`/`0x1964` instances, `0x138D`/`0x1D4C` groups, `0x1390`/`0x1F40` image placements, `0x1391`/`0x4269` guide lines, `0x1392`/`0x426C` guide points, `0x1393`/`0x445C` section planes (`0x1394` active ID), `0x1395`/`0x4844` `Polyline3d` (`SK-07`), `0x1396`/`0x4A38` curves, `0x1397`/`0x4C2C` arc curves (`0x4C2D` `16 x f64`), `0x1398`/`0x55F0` texts, `0x1399`/`0x5BCC` linear dimensions, and `0x139A`/`0x5DC0` radial or diameter dimensions.

Drawing flags in `0x07D3` use bit `0x01` hidden, `0x02` casts shadows, `0x04` receives shadows, `0x08` smooth, and `0x10` soft. Bit `0x40` is tracked in `SK-06` in `skp-open-items.md`.

## 4. Geometry decoding into CADIR

### 4.1 Face planes and loops

- Both `0x0DAD` (VFF) and `CFace` (classic) store `(nx, ny, nz, d)` in inches satisfying `n · p + d = 0`.
- Loop `0` is the outer boundary (counter-clockwise from `+n`); loops `1..` are holes (clockwise from `+n`). Edge use `0` is `Sense::Forward`; `1` is `Sense::Reversed`. Pinched loops stay intact as `LoopRing` records with distinct coedge IDs.
- Each valid face maps to `SolvedSurfaceGeometry::Plane` with straight `LineCurve` edges bounded to `[0.0, length_mm]`. Stored plane deviation within `0.001 in` (`0.0254 mm`) projects the outer-loop centroid onto the stored plane; a negated offset satisfying `n · p - d = 0` within `0.001 in` places the origin at the centroid without emitting a warning. Larger deviation places the origin at the centroid and emits `skp:geometry.face-off-plane`. Degenerate normals derive a plane via `PointPlane::through` and emit `skp:geometry.plane-derived`.
- Invalid loops or faces emit `skp:geometry.loop-dropped` or `skp:geometry.face-dropped`.

### 4.2 Body partitioning

Geometry emits once per definition; component instances place the definition bodies.

- Faces sharing edges join into one body (`Join::Edge`). Components where every edge has degree `2` with opposite coedge senses, no inner loop was dropped, and `ShellVolume` is finite and nonzero become `BodyKind::Solid` (negative volume flips the shell outward and emits `skp:geometry.solid-inverted`). All other face components become `BodyKind::Sheet` with non-manifold edges linked by `radial_rings::link`.
- Loose edges form `BodyKind::Wire` bodies grouped per curve or ungrouped per definition; isolated vertices form wire bodies of `ShellMember::FreeVertex`.
- Each body's `part_key` is the minimum source `entity_id` among its faces (or loose edges or vertices).

### 4.3 Curves, arcs, and display attributes

- Polyline curves emit a `SolvedCurveGeometry::Composite` support curve (`SourceGeometryRole::Support`).
- Arc curves use `center + cos(t) * x_axis + sin(t) * y_axis`. A zero-sweep closed cycle or `±2π` sweep denotes `[0, 2π]`. Matching vertices (within `1e-4 * max(1, max_axis)`) emit a support `CircleCurve` or `EllipseCurve`; otherwise the decoder emits `skp:geometry.arc-frame-mismatch` and retains a `Composite`.
- Bodies whose entities are all hidden set `Body.visible = Some(false)`. Individually hidden faces and edges join `skp:geom:layer#hidden` (`visible: Some(false)`). Non-default edge flags emit `skp.edge.display` with booleans `[soft, smooth, casts_shadows]`.

## 5. Structure, tags, and attributes

- Each definition maps to one `ProductDefinition` (`root` at key `0`, components as `Part`, groups as `Group`, images as `Object`). Each instance maps to one `Occurrence` with exact inch-to-millimetre affine transform (`w_scale` multiplied across all 12 terms). Placement cycles are broken in O(V+E) DFS and reported.
- Tags map to `PresentationLayer` records (`skp:tag:layer#t{id}`); named tag folders map to parent `PresentationLayer` records (`skp:folder:layer#f{id}`). Unnamed root tag folders are not emitted as empty-named layers.
- Typed attribute dictionaries map to `SourceAttribute` records on their owning document, definition, occurrence, face, edge, curve, material, scene, or annotation record. Stored source paths (`def.path`, classification directory/member paths), style paths, and contributor metadata (`GSU_ContributorsInfo`, `ModelProperties.Contributors`) are retained in both families. The active editor selection is transient UI state and is not transferred. Classification schema names and paths are retained when present.
- `UnitsOptions` and `meta/meta.dat` tag `0x006D` set document length unit metadata in both families.
- Raw 16-byte GUIDs are formatted in mixed-endian field order (`Data1` `u32` LE, `Data2` `u16` LE, `Data3` `u16` LE, `Data4` 8 bytes) across both families.

## 6. Materials, textures, and styles

### 6.1 VFF materials (`0x32C8` and `materials/*/material.xml`)

`<mat:material>` carries `name`, `type` (`0` plain color, `1` textured, `2` colorized texture), `colorRed`/`colorGreen`/`colorBlue` (`0..255`), `colorizeType` (`0` shift, `1` tint), `trans` (`f64` transparency in `0.0..1.0`), `useTrans` (`0` opaque, `1` apply `trans`), `hasTexture`, and optional `workflow` (`0` classic, `1` PBR metallic-roughness). Colorized status is determined by `type == 2`. Effective **opacity** (and colour alpha) is `1.0 - trans` when `useTrans == 1` and `1.0` otherwise.

`<mat:texture>` stores `textureFilename`, `xScale`, `yScale` (inches), and `avgColor` (`0xAABBGGRR`). `<mat:pbrMR>` stores `xScale`, `yScale`, `enable_{metalness,roughness,normal,occlusion}`, scalar factors, `normalMapStyle`, `normalScale`, `baseColorFactor`, optional `roughness_texture_invert`, and optional channel texture elements (`SK-11` in `skp-open-items.md`). Disabled PBR channels retain default factor `1` and are gated strictly on `enable_* == 1`.

### 6.2 Classic `CMaterial` and `CDib`

Classic `CMaterial` carries `mat_type` (`0`, `1`, `2`), `colorize_type`, `transparency: f64`, `use_opacity: u8`, and optional embedded `CDib` image data. For textured materials (`mat_type == 1`), `avg_rgba` supplies the displayed base colour; for plain (`0`) and colorized (`2`) materials, `rgba` supplies the base or target colour. Effective **opacity** (and colour alpha) is `1.0 - transparency` when `use_opacity != 0` and `1.0` otherwise. Untextured `rgba[3] < 255` with `use_opacity == 0` is tracked in `SK-12` in `skp-open-items.md`.

### 6.3 Material inheritance

Appearance resolution follows SketchUp's rule: a face's own front material (`AppearanceTarget::Face`, `precedence: None`) wins over its nearest enclosing instance material (`AppearanceTarget::Occurrence`, `precedence: Some(Nearest)`), which wins over the active style's default front face color (`2002`, fallback `rendering_options.face_front_color`, bound on `AppearanceTarget::Definition(root)` with `precedence: Some(Nearest)` when root has occurrences). Back-face materials are retained natively without a neutral back-face slot.

### 6.4 Positioned faces and face-plane UV basis

Given unit face normal `n = (nx, ny, nz)`: let `cx = -ny`, `cy = nx`, `clen = hypot(cx, cy)`. If `clen < 1e-3`, `xr = (1, 0, 0)` for `nz >= 0` else `(-1, 0, 0)` and `yr = (0, 1, 0)`; otherwise `xr = (cx / clen, cy / clen, 0)` and `yr = n x xr`. Default UVs are `(p · xr / tile_w, p · yr / tile_h)`.

Positioned faces store a 3×3 matrix `M` (`0x2715` in VFF, `CFaceTextureCoords` in classic) in **column-major** layout — equivalently, as a row-vector matrix mapping `[sx, sy, 1] * M = [px * w, py * w, w]` where `(sx, sy) = (u * tile_w, v * tile_h)`. Inverting `M` recovers `(u, v)` for both affine and perspective four-pin placements. Projection-vector gating (`0x2716`) when `flags == 1` is tracked in `SK-13` in `skp-open-items.md`.

### 6.5 Display styles, tag line styles, and watermarks

VFF `0x6979` lists saved styles (`0x6B6C`), `0x697A` names the selected style ID, and `0x697B` carries the working style wrapper matching `styles/<working_name>/style.xml` (which overrides saved toggles such as color-by-tag `7011`). Classic `CSkpStyleManager` stores saved `CSkpStyle` objects, active style, and working style; older versions fall back to `CRenderingOptions`. Watermark blocks in classic styles are tracked in `SK-14` in `skp-open-items.md`. Tag colours bind as `AppearanceBinding` records targeting `presentation_layers`; inline tag-only `0x3C8F` colour materials carry `0x32CA == 1` and are separate from user materials in `0x01F7`. Tag line styles and viewport style settings are retained in native `skp` arenas.

## 7. Camera, scenes, annotations, guides, and section planes

### 7.1 Camera and scenes

Both `0x34BC` (VFF) and `CCamera` (classic) map `origin = target * 25.4`, unit `direction = (eye - target) / |eye - target|`, unit `x_direction = normalize(up × direction)`, and `perspective = |eye - target| * 25.4` (when perspective projection is active). Scene capture flags use bits `0x0001` camera, `0x0002` rendering options, `0x0004` shadows, `0x0008` axes, `0x0010` hidden entities (`0x714B`), `0x0020` hidden layers (`0x7150`), `0x0040` section planes (`0x7151` active section plane IDs), `0x0080` hidden geometry, and `0x0100` hidden objects. Higher flag bits and tags `0x7159`, `0x715B`, `0x715C` are tracked in `SK-17` in `skp-open-items.md`.

### 7.2 Fonts and texts

VFF `0x5014` and classic `CSkFont` populate the font table (`0x5016`/`0x5017` style flags tracked in `SK-16` in `skp-open-items.md`). Texts (`0x55F0` / `CText`) belong to their owning definition. Screen texts (`connection type 0`) store normalized viewport coordinates; pushpin leaders (`leader_type == 2`) store a 3D anchor-to-label offset; view-based leaders (`leader_type == 1`) store `(dx, dy, 0)` in the saved view plane. Arrow types and auxiliary leader bytes are tracked in `SK-16` in `skp-open-items.md`.

### 7.3 Linear, radial, and diameter dimensions

Linear dimensions (`0x5BCC` / `CDimensionLinear`) use `0x59D8` header (`0x59D9` text override, `0x59DC` arrow fallback), `0x5BCD`/`0x5BCE` connections, `0x5BCF` normal, `0x5BD0` X axis, `0x5BD1` constraint/alignment mode (`1` along `x_axis`, `2` along `normal × x_axis`, `0` unconstrained), `0x5BD2` signed offset in inches, and `0x5BD4` arrow type fallback (when `0x59DC` is absent).

#### Radial and diameter dimensions

Radial and diameter dimensions (`0x5DC0` / `CDimensionRadial`) reference an arc edge (`0x5DC1`) whose parent curve is the dimensioned circle or arc, polar angle (`0x5DC3`), radial offset (`0x5DC4`), and closed-circle flag (`0x5DC5`; tracked in `SK-15` in `skp-open-items.md`).

### 7.4 Guides, section planes, and axes

Construction lines (`0x4269` / `CConstructionLine`), construction points (`0x426C` / `CConstructionPoint`), section planes (`0x445C` / `CSectionPlane`, active ID `0x1394`), and model axes (`0x4650` / `CSketchCS`) carry axis, point, plane, and frame geometry in the owning definition's inch coordinates.
