<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# SketchUp `.skp` format specification

## 1. File preamble

A SketchUp `.skp` or `.skb` file opens with two MFC UTF-16LE length-prefixed strings.

An MFC UTF-16LE string starts with the 3-byte marker `FF FE FF`, followed by a code-unit count and `2 * count` bytes of little-endian UTF-16 data. A count below `0xFF` is stored as one `u8`. A count of `0xFF` introduces a `u16` LE count; a `u16` count of `0xFFFF` introduces a `u32` LE count.

1. **Signature string (32 bytes):** `FF FE FF 0E` followed by UTF-16LE `SketchUp Model` (14 UTF-16 code units).
2. **Version string:** MFC UTF-16LE `{major.minor.build}`, where `major`, `minor`, and `build` are decimal integers (for example `{6.0.1}`, `{16.1.1449}`, `{20.2.160}`, `{21.0.0}`, `{23.2.0}`).

The bytes immediately after the version string select one of two container layouts: the VFF ZIP archive (`skp:vff`) when the next 3 bytes are ASCII `VFF`, or the classic MFC binary stream (`skp:classic`) otherwise.

## 2. Classic binary stream (`skp:classic`)

Classic SketchUp files (major versions through 20) store a flat little-endian MFC `CArchive` stream immediately after the preamble.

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

- `image_format` (`u32` LE): `4` identifies a PNG payload.
- `image_len` (`u32` LE): byte length of the image payload.
- `image_bytes` (`image_len` bytes): raw PNG bytes opening with `89 50 4E 47 0D 0A 1A 0A`.

The remainder of the classic stream stores serialized MFC model objects (options, camera, layers, materials, definitions, groups, faces, edges, curves, and attributes).

## 3. VFF ZIP archive (`skp:vff`)

SketchUp 2021 and later (major versions 21 and above) store a VFF header followed by an embedded ZIP archive.

### 3.1 VFF header

Immediately after the version string:

- `magic` (3 bytes): ASCII `VFF` (`56 46 46`).
- `header_len` (`u16` LE): byte length of the remaining VFF header payload (minimum `8`).
- `vff_major` (`u16` LE): VFF major format version (`1`).
- `vff_minor` (`u16` LE): VFF minor schema version (for example `8`, `13`, `17`, `18`, `1000`).
- `header_field` (`u32` LE): 4-byte header word.
- Any additional `header_len - 8` trailing header bytes.

The embedded ZIP archive begins immediately at `preamble_end + 5 + header_len` with a standard ZIP local file header (`50 4B 03 04`). Central-directory local-header offsets inside the ZIP are relative to the start of the embedded ZIP slice (`0`).

### 3.2 Archive members

Standard members inside the embedded ZIP archive include:

- `meta/meta.dat`: binary TLV document metadata.
- `model.dat`: binary TLV model geometry, entity, layer, and scene data.
- `meta/model_thumbnail.png` and `meta/preview_thumbnail.png`: optional preview images. The format is identified by the leading image signature (PNG, JPEG, BMP, or WebP), not by the member name.
- `materials/<name>/material.xml` and optional texture image files: UTF-8 XML material definitions (`http://sketchup.google.com/schemas/sketchup/1.0/material`).
- `styles/<name>/style.xml`: UTF-8 XML display style definitions (`http://sketchup.google.com/schemas/sketchup/1.0/style`).
- `thumbnails/<name>.png` and `watermarks/<name>.png`: optional component thumbnails and watermark PNG images.

### 3.3 TLV framing (`meta/meta.dat` and `model.dat`)

Both `meta/meta.dat` and `model.dat` use little-endian tag-length-value (TLV) records:

- `tag` (`u16` LE): record identifier.
- `length` (`u32` LE): byte length of `payload`.
- `payload` (`length` bytes): scalar value, UTF-8 string, or nested sequence of child TLV records.

`meta/meta.dat` opens with root container tag `0x0064` (100). Child tags inside `0x0064` include:

- `0x0066` (102): 16-byte model GUID.
- `0x0067` (103): model thumbnail reference (`0x2328` -> `0x2329` `u32` LE image format `4`, `0x232A` UTF-8 archive member path).
- `0x0068` (104): preview thumbnail reference (same nested structure as `0x0067`).
- `0x006D` (109): UTF-8 model length unit name (for example `Inches`, `Meter`).
- `0x006F` (111): UTF-8 saved file path.
- `0x0073` (115): `u16` LE VFF major version.
- `0x0074` (116): `u16` LE VFF minor version.
- `0x0075` (117): UTF-8 application version string (for example `23.2.0`).
- `0x0076` (118): `u16` LE schema major version.
- `0x0077` (119): `u16` LE schema minor version.
- `0x0078` (120): save history (`0x00C8` -> `0x00C9` -> repeated `0x00CA` records containing `0x00CB` UTF-8 client name, `0x00CC` `u32` LE Unix timestamp, and optional `0x00CD` 8-byte value).
- `0x0069`, `0x006C`, `0x0071`, `0x0072`, `0x0079`: technical constant flags and empty field carrying no user-facing model data.

`model.dat` opens with root container tag `0x01F4` (500) containing child section TLV records (tags in the `0x01F5..0x020F` range and auxiliary section tags).

### 3.4 `model.dat` sections and entity encoding

`model.dat` opens with root container `0x01F4` containing document-level sections and the root entity container:

- `0x01F6`: root entity list wrapper containing `0x1388` (per-definition entity container).
- `0x01F7`: materials section (`0x30D4` -> `0x30D5` -> repeated `0x32C8` material records with `0x05DC` base and `0x32CC` sanitized folder name matching `materials/<folder>/material.xml`, plus optional `0x30D6` active material id).
- `0x01F8`: layers section (`0x3A98` -> `0x3A99` list of `0x3C8C` layers, `0x3A9A` active layer id, `0x3A9B` folder tree `0x3E80` with `0x3E84` length-prefixed layer ids). Each `0x3C8C` layer carries `0x3C8D` name, `0x3C8E` hidden byte, `0x3C8F` embedded `0x32C8` material, and optional `0x3C91` line-style entity id.
- `0x01F9`: definitions section (`0x1770` -> `0x1771` -> repeated `0x157C` definition records with `0x1388` entities, `0x157D` GUID, `0x157E` name, `0x157F` description, `0x1580` path, `0x1581` load time, `0x1582` internal flag, `0x1583` kind (`0` component, `1` group, `2` image), `0x1585` thumbnail wrapper, and `0x1B58` behaviour flags).
- `0x01FA`: model camera (`0x34BC`).
- `0x01FB`: rendering options (`0x733C`).
- `0x01FC`: coordinate axes (`0x4650`).
- `0x01FD`: fonts (`0x4E20` -> `0x4E21` -> `0x5014`).
- `0x01FE`: text style defaults (`0x57E4`).
- `0x01FF`: dimension style defaults (`0x5FB4`).
- `0x0200`: options providers (`0x61A8` -> `0x61A9` -> `0x61AA`, pairing `0x61AB` name with `0x61AC` entries of `0x61AD` key and `0x38A4` typed value).
- `0x0204`: shadows and geographic location (`0x6590`).
- `0x0206`: display styles (`0x6978` -> `0x6979` list of `0x6B6C`, `0x697A` selected style id, `0x697B` working style wrapper).
- `0x0207`: scenes (`0x6D60` -> `0x6D61` -> `0x7148` with `0x6F54` base/name/description, `0x7149` flags, `0x714A` camera, `0x714B` length-prefixed hidden entity ids, `0x714C` style id, `0x714D` rendering options, `0x714E` shadows, `0x714F` axes, `0x7150` length-prefixed hidden layer ids, `0x7152` animation flag, `0x7154` transition time, `0x7155` delay time, plus optional `0x6D62` active scene id).
- `0x0208`: dash line styles (`0x4074` -> `0x4075` -> `0x4076`).
- `0x0209`: root model attribute dictionaries (`0x36B1` -> `0x36B2` -> `0x36B3`).

Entity ids are variable-length unsigned little-endian integers stored in `0x05DE` inside `0x05DC` and bare inside reference fields. Optional entity attribute dictionaries sit in `0x05DD` inside `0x05DC` using the `0x36B1` -> `0x36B2` -> `0x36B3` structure (`0x36B4` name, `0x36B5` pairs of `0x36B6` key and `0x38A4` typed value: `0x38A7` `i32`, `0x38A9` `f64`, `0x38AA` bool, `0x38AC` `u32` time, `0x38AD` UTF-8 string, `0x38AE` array of `0x38A4`, `0x38AF` length `f64`, `0x38B4` point3d, `0x38B5` vector3d).

Inside each `0x1388` container:

- `0x1389` / `0x09C4`: vertices with `0x09C5` (`3 × f64` inches).
- `0x138A` / `0x0BB8`: edges with `0x07D0` drawing header, `0x0BB9` start vertex id, `0x0BBA` end vertex id, and optional `0x0BBB` curve id.
- `0x138B` / `0x0DAC`: faces with `0x07D0` drawing header, optional `0x0DAF` back material id, `0x0DAD` plane `(nx, ny, nz, d)` satisfying `n · v + d = 0`, and `0x0DAE` loops (`0x1194` -> `0x1195` -> `0x0FA0`, with `0x0FA1` edge id and `0x0FA2` reversed flag `0` forward or `1` reversed).
- `0x138C` / `0x1964`: component instances with `0x1965` name, `0x1966` transform (`13 × f64`: three basis columns, translation in inches, and homogeneous scale slot), `0x1967` definition id, and `0x1968` GUID.
- `0x138D` / `0x1D4C` and `0x1390` / `0x1F40`: groups and image placements, each wrapping a `0x1964` instance record.
- `0x1396` / `0x4A38` and `0x1397` / `0x4C2C`: curves (`0x4A39` edge count, `0x4A3B` first edge id, `0x4A3C` last edge id) and arc curves (`0x4A38` plus `0x4C2D` `16 × f64` frame: center, normal, plane offset, scaled X semi-axis, scaled Y semi-axis, primary radius, start angle, and end angle).
- `0x1391` / `0x4269` and `0x1392` / `0x426C`: guide lines (`0x426A` `8 × f64`: point, unit direction, start and end parameters; `0x426B` stipple) and guide points (`0x426D` position, `0x426E` anchor, `0x426F` display-as-line byte).
- `0x1393` / `0x445C` and `0x1394`: section planes (`0x445D` plane equation, `0x445E` name, `0x445F` symbol) and active section plane id.
- `0x1398` / `0x55F0`, `0x1399` / `0x5BCC`, and `0x139A` / `0x5DC0`: texts, linear dimensions (using `0x5208` connection records: `0x520A` point, `0x520B` -> `0x53FC` -> `0x53FD` target id and `0x53FE` length-prefixed instance path), and radial or diameter dimensions (`0x59D8` head, `0x5DC1` target edge id, `0x5DC4` offset, `0x5DC5` diameter flag).

Drawing flags in `0x07D3` use bit `0x01` hidden, `0x02` casts shadows, `0x04` receives shadows, `0x08` smooth, and `0x10` soft.

Purely technical records in `model.dat` that carry no user-facing semantics are skipped without loss:

- Root records: `0x0063` (zero word), `0x01F5` (`0x03E8` -> `0x03E9` next-entity-id counter), `0x020A` (metadata member path `meta/meta.dat`), `0x020F` (zero word), empty containers `0x0201`, `0x0203` (header-only watermark list), `0x0210` (empty environment list), `0x0211` (empty hatch pattern list), `0x0213`, `0x0215`, `0x0218`, and zero-valued `0x0214`.
- Definition containers (`0x1388`): `0x138E` (length-prefixed entity draw-order id list), `0x139E` (empty container), and empty `0x139B` (`0x639F` -> `0x63A0` empty).
- Materials, scenes, texts, and connections: `0x32CB` (empty field), `0x32CE` (`0x2134` material thumbnail cache path), `0x7158` (`0x2134` scene thumbnail cache path), empty `0x7159`, `0x715C` (empty container), `0x55FF` (empty field), and `0x520C` when it holds an empty `0x53FC` -> `0x53FE` reference wrapper.
