<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# SketchUp `.skp` open items

### SK-01. VFF 4-byte header word variation and GUID byte order

**Question.** What rule produces the 4-byte `header_field` word in the VFF header (`skp.md` §3.1 "Immediately after the version string") when `meta/meta.dat` is not at archive index 2 or when watermark entries are present, and how does GUID byte order vary across platforms?

**Known.** Byte 8 of the 16-byte model GUID in VFF `meta/meta.dat` tag `0x0066` carries the RFC 4122 variant bits (`10xxxxxx`). However, the UUID v4 version nibble (`0x4`) appears in byte 7 (Windows mixed-endian `GUID` layout: `Data1` `u32` LE, `Data2` `u16` LE, `Data3` `u16` LE, `Data4` 8 bytes BE) on Windows saves, and in byte 6 (RFC 4122 big-endian byte order) on macOS and Web saves. When `meta/meta.dat` sits at ZIP archive index 2 without watermark entries, the VFF `header_field` equals the IEEE CRC-32 of `meta/meta.dat` (minus its final 4 bytes) concatenated with an evens-then-odds table of archive entry CRC-32 words (odd-indexed entries decremented by 42, and the `meta/meta.dat` slot replaced by a reflected CRC-32 state derived from `ceil(entry_count / 2)` and the final 4 bytes of `meta/meta.dat`). Files where `meta/meta.dat` sits at index 0 or 1, or that include a style logo and watermark pair, produce a different `header_field`.

**Need.** Save the same minimal model on Windows and macOS and compare tag `0x0066` byte-for-byte before and after re-saving across platforms; also save a minimal model with thumbnails disabled so `meta/meta.dat` sits at index 0, and save the same model with a watermark added, then compare `header_field` against the archive entry CRCs and `meta/meta.dat` tail bytes.

### SK-02. Pre-v6 ASCII preamble variant

**Question.** Do pre-version-6 SketchUp desktop saves store the preamble with single-byte length prefixes and ASCII text instead of the `FF FE FF` UTF-16LE framing (`skp.md` §1 "A SketchUp")?

**Known.** Version 3 through 5 exports written by the library use `FF FE FF 0E` followed by UTF-16LE `SketchUp Model` and a UTF-16LE `{major.minor.build}` version string. The single-byte `0x0E "SketchUp Model"` ANSI form has not been confirmed on native desktop saves; the classic reader keeps a Windows-1252 single-byte `CString` fallback for it.

**Need.** Author a minimal model saved directly in SketchUp 3, 4, and 5 desktop applications and compare bytes `0..64` against the UTF-16LE preamble layout.

### SK-06. Optional newer VFF top-level tags

**Question.** What fields do the optional top-level `model.dat` tags `0x0211`, `0x0213`, `0x0214`, `0x0215`, and `0x0218` carry?

**Known.** Top-level tags `0x0211` (12 bytes), `0x0213` (12 bytes), `0x0214` (1 byte), `0x0215` (6 bytes), and `0x0218` (6 bytes) appear only in newer VFF saves and are framed cleanly as standard TLV records under `0x01F4`.

**Need.** Compare newer VFF saves before and after toggling each document-level feature introduced in recent versions to isolate `0x0211`, `0x0213`, `0x0214`, `0x0215`, and `0x0218`.

### SK-07. `CComponentDefinition` behavior bytes

**Question.** Which byte offsets and bit masks encode `is_2d`, `cuts_opening`, and `snap_to` inside `CComponentDefinition`'s behavior block across classic schema versions (`skp.md` §2.4 "`CComponentDefinition`")?

**Known.** The behavior block after timestamp and before `kind: u32` has length `31` bytes (version 3), `34` bytes (versions 4 through 6), `38` bytes (versions 7 through 16), and `38` or `39` bytes (versions 17 and later). In versions 7 and later, byte `len - 5` stores `always_face_camera` (`0x01`) and `shadows_face_sun` (`0x02`), and bytes `len - 4..len` store `no_scale_mask: u32`. In versions 4 through 6, bytes `len - 4..len` can contain `0x01000000`. Byte `0`, byte `28`, and byte `29` take values `0` or `1`.

**Need.** Save controlled component definitions toggling `is_2d`, `cuts_opening`, and each `snap_to` mode separately in versions 4, 6, 7, and 17, and diff the behavior block bytes.

### SK-08. `CViewPage` axes/trailer blocks and `CSkpStyle` item `1013`

**Question.** What fields occupy the `CViewPage` `flags & 0x08` axes block (`106` bytes in versions 3 through 4, `107` bytes in versions 5 and later), the `CViewPage` trailer (`2` bytes in version 3, `18` bytes in versions 4 through 5, `17` bytes in versions 6 and later), and the numeric header of `CSkpStyle` item `1013` (`skp.md` §2.4 "`CViewPage`")?

**Known.** The `flags & 0x08` block holds `3` or `4` bytes, `01 01`, a `4`- or `5`-byte header, three 4-double basis rows (`96` bytes), and a trailing `u8`. The version 6 and later `17`-byte trailer stores transition and delay `f64` fields at offsets `1` and `9`. `CSkpStyle` item `1013` stores `2 x f64`, `u32`, `u8`, `2 x u32`, a `u32`-counted width table, and a `u32`-counted array of `CDib` stroke images.

**Need.** Save scenes toggling page axes, animation inclusion, transition time, and delay time in versions 3, 4, 5, and 17, and save sketchy-edge styles toggling stroke settings, then diff those byte ranges.

### SK-09. Drawing flag bit `0x40` in `skp:vff`

**Question.** What semantic property does bit `0x40` in `skp:vff` drawing flags (`0x07D3`) represent on faces and edges?

**Known.** Standard face drawing flags carry `0x06` (default visible, casts and receives shadows) or `0x07` (hidden bit `0x01` set). Some VFF faces and edges store `0x46` (`0x06 | 0x40`) with no accompanying extra child tag inside the entity record beyond standard `0x07D0`, `0x0DAD`, `0x0DAE`, and optional `0x0DAF` on faces.

**Need.** Author a minimal single-face model in a current release, toggle one face or edge property at a time (shadow casting, shadow receiving, back-face material, smooth/soft edges, hidden state, and display mode), save as VFF, and compare the `0x07D3` byte.

### SK-10. Standalone `Polyline3d` entity representation

**Question.** Should standalone `Polyline3d` freehand curves be added to `SkpModel` and emitted as CADIR wire bodies?

**Known.** In `skp:vff`, container `0x1395` under `0x1388` holds `0x4844` records with a `0x07D0` drawing header and a `0x4845` payload of packed `3 x f64` vertex coordinates in inches (24 bytes per point). In `skp:classic`, `CPolyline3d` stores the entity preamble, draw base, `u32` point count, and packed `3 x f64` vertex coordinates. The shared `SkpModel` table does not yet include a polyline-3D arena.

**Need.** Author a minimal model containing a single freehand `Polyline3d` curve, save in both classic and VFF formats, verify whether `0x4844` carries any flags beyond `0x07D0` and `0x4845`, and confirm display semantics when exported to neutral wire bodies.

### SK-11. VFF tag folder flag `0x3E85` and multi-layer `0x3E84` framing

**Question.** What setting does the 1-byte child tag `0x3E85` inside `model.dat` tag-folder record `0x3E80` (`skp.md` §3.4 "**Section `0x01F8`") store, and does `0x3E84` concatenate repeated `(len: u8, id_le_bytes)` entries without an outer count prefix when a folder holds multiple tags?

**Known.** Inside section `0x01F8`, child `0x3A98 > 0x3A9B > 0x3E80` holds `0x05DC > 0x05DE` (folder entity ID), `0x3E81` (UTF-8 name), `0x3E82` (`u8` hidden flag: `0x00` visible, `0x01` hidden), `0x3E83` (nested child `0x3E80` records), `0x3E84` (`len: u8` followed by `len` little-endian bytes of the member tag entity ID), and `0x3E85` (`u8`, taking `0x00` or `0x01`).

**Need.** Save one model containing a single folder with two or more tags, toggling its hidden state and expanded or visibility state between saves, then compare `0x3E84` and `0x3E85`.

### SK-12. VFF line style field `0x407B`

**Question.** What setting does the 4-byte child tag `0x407B` inside VFF line style record `0x4076` (`skp.md` §3.4 "**Section `0x0208`") store?

**Known.** Each `0x4076` record holds `0x05DE` (persistent ID), `0x4077` (UTF-8 name), `0x4078` (UTF-8 dash pattern string), `0x4079` (`f64` length scale), `0x407A` (`f64` width scale), `0x407B` (4 bytes, taking `00 00 00 FF` or `00 00 00 00`), and `0x407C` (`u8` user-defined flag).

**Need.** Save one model with built-in dash styles and one with custom dash styles that differ in line-style type, cap, or visibility flags, then compare `0x407B`.

### SK-13. Classic `CAttributeNamed` rare scalar value tags

**Question.** Which byte layouts and RGBA channel order apply to classic `CAttributeNamed` value tags `0x02`, `0x03`, `0x05`, and `0x08` (`skp.md` §2.4 "**Attribute value type codes:**")?

**Known.** Classic `CAttributeNamed` dictionaries use a 1-byte value type tag before each entry payload: `0x00` (nil), `0x04` (`i32`), `0x06` (`f64`), `0x07` (`bool`), `0x09` (Unix time `u32`), `0x0A` (string), `0x0B` (length-prefixed array), `0x0C` (length in inches `f64`), `0x11` (`Point3d`, `3 x f64`), and `0x12` (`Vector3d`, `3 x f64`). Additional type codes `0x02` (`u8`), `0x03` (`i16`), `0x05` (`f32`), and `0x08` (4-byte color) exist in the classic dispatch table.

**Need.** Save a classic model containing entries of each numeric width and a non-gray RGBA color in one attribute dictionary, then inspect the tag byte and raw value bytes for each key.

### SK-14. VFF PBR inverted roughness and shared image paths

**Question.** Which `<mat:pbrMR>` attributes and archive image paths appear when `roughness_texture_invert="1"` or when two PBR materials share one image member (`skp.md` §6.1 "`<mat:texture>`")?

**Known.** `workflow="1"` materials emit `enable_metalness`, `enable_roughness`, `enable_normal`, and `enable_occlusion` flags alongside `<mat:{metallic,roughness,normal,occlusion}_texture id="..." path="./tex*.png" file_name="..."/>`, `metallicFactor`, `roughnessFactor`, `normalMapStyle`, `normalScale`, `occlusionStrength`, `baseColorFactor`, and `roughness_texture_invert="0"`. Disabled channels retain default scalar values (`1`).

**Need.** Author a model with inverted roughness enabled and two materials referencing the same PBR image member, and compare `<mat:pbrMR>` and the archive member layout.

### SK-15. Classic untextured `CMaterial` opacity flag and alpha byte

**Question.** When a classic untextured `CMaterial` stores `rgba[3] < 255` with `use_opacity = 0` (`skp.md` §6.2 "Classic `CMaterial`"), does opacity come solely from `1.0 - transparency` gated by `use_opacity`?

**Known.** Textured classic materials carry `use_opacity` (`u8`) and `f64` transparency (`1.0 - opacity`). Untextured classic materials also store `rgba` (4 bytes), `f64` transparency, and `u8` `use_opacity`.

**Need.** Author two untextured classic materials: one opaque with `rgba[3] < 255` and `use_opacity = 0`, and one translucent with `use_opacity = 1`, and compare both stored records and rendered output.

### SK-16. VFF `0x2716` projection vector gating

**Question.** What condition governs whether the 3-double projection vector (`0x2716` in VFF, slots `9..12` and `21..24` in classic `CFaceTextureCoords`) is active when `flags == 0x1` (`skp.md` §6.4 "Positioned faces")?

**Known.** Nonzero unit-length projection vectors appear with `flags == 0x3` (`0x1 | 0x2`) and also with `flags == 0x1` in both classic `CFaceTextureCoords` and newer VFF `0x2716` records.

**Need.** Author projected textures on orthogonal and sloped neighbor faces in both classic and VFF versions and compare the flags words and projection vectors.

### SK-17. Classic `CWatermark` display flags block

**Question.** What is the field layout of the binary display block between `info_filename` and the `CDib` reference inside classic `CWatermark` (`skp.md` §6.5 "VFF `0x6979`")?

**Known.** Classic `CWatermark` stores watermark name, an `info_found` flag, source `info_filename`, a 29-byte binary display block (`u32` timestamp or `0`, `u32` mode/position, five `u8` flags, and two `f64` values), and a `CDib` image reference.

**Need.** Author a classic style containing watermarks while toggling background/foreground, tiled, stretched, aspect-ratio lock, position, and alpha scale one control at a time, and diff the display block bytes.

### SK-18. Radial and diameter dimension placement scalars

**Question.** Do `0x5DC3` (angle in radians), `0x5DC4` (signed radial offset in inches), and `0x5DC5` (full-circle versus open-arc flag) keep the same convention across independent writers, and what does the classic trailing `f64` store (`skp.md` §7.3 "Linear dimensions")?

**Known.** `0x5DC1` (VFF) and the MFC entity reference (classic) identify an edge referencing a `CArcCurve`. In the arc's orthonormal basis, `center + (radius - 0x5DC4) * (cos(0x5DC3) * x_unit + sin(0x5DC3) * y_unit)` matches observed leader endpoints, and `0x5DC5` takes value `1` on closed-circle dimensions and `0` on open-arc dimensions.

**Need.** Verify `0x5DC3`, `0x5DC4`, `0x5DC5`, and the classic trailing `f64` across additional independent saves, including radius dimensions on full circles and diameter dimensions on arcs if supported.

### SK-19. Text arrow type enum, font flags, and auxiliary leader bytes

**Question.** What exact arrow style corresponds to each integer value of `arrow_type` (`0x55FA` in VFF; bytes `58..62` of the classic `CText` tail), which font style flag (`0x5016`, `0x5017`) encodes bold versus italic, and what do `0x55FE` (classic tail byte `56`), `0x55FB` (classic tail offset `52`), and `0x59DB`/`0x59DC` in `0x59D8` encode?

**Known.** `arrow_type` takes values `0` through `4`. VFF `0x55FE` is a `u32` taking values `0` and `1`, and classic tail byte `56` takes values `0` and `1`. `0x55FB` and classic tail offset `52` store `u32` `1` on leader texts. Font flag `0x5016` has been observed set to `1` while `0x5017` remains `0`. `0x59DB` remains `0` across observed dimension headers with both empty and non-empty `0x59D9` text, and `0x59DC` takes values `0`, `1`, and `3`.

**Need.** Save a model with one text entity for each arrow style, a bold font, and an italic font, and compare `arrow_type`, `0x55FB`, `0x55FE`, `0x5016`, `0x5017`, `0x59DB`, `0x59DC`, and classic tail offsets `52..58` across the records.

### SK-20. Scene capture-flag bits above `0x0100` and auxiliary scene tags

**Question.** What scene properties do capture-flag bits `0x0200`, `0x0400`, and `0x0800`, classic `CViewPage` tail bytes before `transition_time`, and VFF scene tags `0x7159`, `0x715B`, and `0x715C` store?

**Known.** Capture flags `0x0001` through `0x0100` select camera, rendering options, shadow settings, axes, hidden-entity list, hidden layers, section planes, hidden geometry, and hidden objects. Higher masks (`0x03FF`, `0x0C00`, `0x0E6F`, `0x0FEF`, `0x0FFF`) appear in saved scenes.

**Need.** Save one model with multiple scenes toggling environment, fog, and style properties individually across classic and VFF versions, and compare `capture_flags`, the classic tail bytes before `transition_time`, and VFF tags `0x7159`, `0x715B`, and `0x715C`.

### SK-21. Classic internal flag bytes on curves, loops, and line styles

**Question.** What meanings do `CCurve.flag`, `CArcCurve.flag`, `CLoop.flags[1]`, and `CCustomLineStyle.vals[2]` encode in classic streams (`skp.md` §2.4 "`CCurve` / `CArcCurve`")?

**Known.** These fields are read and validated for exact stream alignment in versions 3 through 20 without mapped neutral IR fields. `CLoop.flags[0]` encodes outer (`1`) versus inner (`0`) loop orientation, and `CCustomLineStyle.vals[0..2]` hold `width_scale` and `length_scale`.

**Need.** Save controlled models toggling polygon versus plain curve flags, loop properties, and line-style parameters in versions 6, 17, and 20, then diff those fields.
