<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# SketchUp `.skp` open items

### SK-01. VFF 4-byte header word variation and GUID byte order

**Question.** What rule produces the 4-byte `header_field` word in the VFF header (`skp.md` §3.1 "Immediately after the version string") when `meta/meta.dat` is not at archive index 2 or when watermark entries are present, and how does GUID byte order vary across platforms?

**Known.** Byte 8 of the 16-byte model GUID in VFF `meta/meta.dat` tag `0x0066` carries the RFC 4122 variant bits (`10xxxxxx`). However, the UUID v4 version nibble (`0x4`) appears in byte 7 (Windows mixed-endian `GUID` layout: `Data1` `u32` LE, `Data2` `u16` LE, `Data3` `u16` LE, `Data4` 8 bytes BE) on Windows saves, and in byte 6 (RFC 4122 big-endian byte order) on macOS and Web saves. When `meta/meta.dat` sits at ZIP archive index 2 without watermark entries, the VFF `header_field` equals the IEEE CRC-32 of `meta/meta.dat` (minus its final 4 bytes) concatenated with an evens-then-odds table of archive entry CRC-32 words (odd-indexed entries decremented by 42, and the `meta/meta.dat` slot replaced by a reflected CRC-32 state derived from `ceil(entry_count / 2)` and the final 4 bytes of `meta/meta.dat`). Files where `meta/meta.dat` sits at index 0 or 1, or that include a style logo and watermark pair, produce a different `header_field`.

**Need.** Save the same minimal model on Windows and macOS and compare tag `0x0066` byte-for-byte before and after re-saving across platforms; also save a minimal model through SketchUp with thumbnails disabled so `meta/meta.dat` sits at index 0, and save the same model with a watermark added, then compare `header_field` against the archive entry CRCs and `meta/meta.dat` tail bytes.

### SK-02. Pre-v6 ASCII preamble variant

**Question.** Do pre-version-6 SketchUp files store the preamble with single-byte length prefixes and ASCII text instead of the `FF FE FF` UTF-16LE framing (`skp.md` §1 "A SketchUp")?

**Known.** Version 6 and later files use `FF FE FF 0E` followed by UTF-16LE `SketchUp Model` and a UTF-16LE `{major.minor.build}` version string.

**Need.** Author a minimal model saved in SketchUp 3, 4, and 5 format and compare bytes `0..64` against the UTF-16LE preamble layout.

### SK-03. Classic post-`CVersionMap` header words and version-18 `u64` prefix

**Question.** What do the first three `u32` words after `End-Of-Version-Map` (`skp.md` §2.2 "Immediately after the") and the 8-byte `u64` value preceding `CDib` in versions 18 through 20 represent?

**Known.** The first `u32` takes values `1` or `2`, the second `u32` is `1200` (`0x04B0`), and the third `u32` is `0` when no `CDib` follows and takes nonzero values (`1`, `2`, `6`) when a `CDib` follows. Versions 18 through 20 insert an 8-byte `u64` between that third `u32` and the 10-byte `CDib` marker.

**Need.** Save a minimal box in SketchUp 17, 18, and 20 with thumbnail generation enabled and disabled, and compare the bytes between `End-Of-Version-Map` and `CDib` or the first model-options block.

### SK-05. Classic MFC object stream layout

**Question.** What class sequence and field framing does the classic MFC object stream after `CDib` (`skp.md` §2.2 "The remainder of") use for `UnitsOptions`, `CVertex`, `CEdge`, `CLoop`, `CFace`, `CArcCurve`, `CComponentDefinition`, `CComponentInstance`, `CGroup`, `CLayer`, and `CMaterial`?

**Known.** After the optional `CDib` image, the stream stores option dictionaries (`PrintOptions`, `PageOptions`, `UnitsOptions`, `NamedOptions`) and MFC `CArchive` serialized objects whose schema versions are listed in `CVersionMap`.

**Need.** Save controlled single-entity models (empty, one edge, one face, one arc, one group, one component instance, one colored material, millimeter versus inch units) in classic format and compare the object stream bytes after `CDib`.

### SK-06. Optional newer VFF top-level tags

**Question.** What fields do the optional top-level `model.dat` tags `0x0211`, `0x0213`, `0x0214`, `0x0215`, and `0x0218` carry?

**Known.** Top-level tags `0x0211` (12 bytes), `0x0213` (12 bytes), `0x0214` (1 byte), `0x0215` (6 bytes), and `0x0218` (6 bytes) appear only in newer VFF saves and are framed cleanly as standard TLV records under `0x01F4`.

**Need.** Compare newer SketchUp VFF saves before and after toggling each document-level feature introduced in recent versions to isolate `0x0211`, `0x0213`, `0x0214`, `0x0215`, and `0x0218`.
