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
- `meta/model_thumbnail.png` and `meta/preview_thumbnail.png`: optional PNG preview images.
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

`model.dat` opens with root container tag `0x01F4` (500) containing child section TLV records (tags in the `0x01F5..0x020F` range and auxiliary section tags).
