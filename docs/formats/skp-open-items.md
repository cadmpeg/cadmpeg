<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# SketchUp `.skp` open items

### SK-01. VFF 4-byte header word and GUID byte order

**Question.** What value does the 4-byte `header_field` word in the VFF header (`skp.md` §3.1 "Immediately after the version string") store, and what canonical byte order governs the 16-byte model GUID across classic and VFF saves?

**Known.** The VFF header stores `u16` `header_len` (`8`), `u16` `vff_major`, `u16` `vff_minor`, and a 4-byte `u32` word before `PK\x03\x04`; that word differs from the IEEE CRC-32 of the embedded ZIP slice and from the IEEE CRC-32 of the preceding header bytes. The 16-byte GUID appears both directly after the preamble in classic files and in `meta/meta.dat` tag `0x0066` in VFF files.

**Need.** Save the same minimal model twice in SketchUp without changing geometry, then change one attribute and save again, and compare the 4-byte VFF header word and the 16-byte GUID across the three saves.

### SK-02. Pre-v6 ASCII preamble variant

**Question.** Do pre-version-6 SketchUp files store the preamble with single-byte length prefixes and ASCII text instead of the `FF FE FF` UTF-16LE framing (`skp.md` §1 "A SketchUp")?

**Known.** Version 6 and later files use `FF FE FF 0E` followed by UTF-16LE `SketchUp Model` and a UTF-16LE `{major.minor.build}` version string.

**Need.** Author a minimal model saved in SketchUp 3, 4, and 5 format and compare bytes `0..64` against the UTF-16LE preamble layout.

### SK-03. Classic post-`CVersionMap` header words and version-18 `u64` prefix

**Question.** What do the first three `u32` words after `End-Of-Version-Map` (`skp.md` §2.2 "Immediately after the") and the 8-byte `u64` value preceding `CDib` in versions 18 through 20 represent?

**Known.** The first `u32` takes values `1` or `2`, the second `u32` is `1200` (`0x04B0`), and the third `u32` is `0` when no `CDib` follows and takes nonzero values (`1`, `2`, `6`) when a `CDib` follows. Versions 18 through 20 insert an 8-byte `u64` between that third `u32` and the 10-byte `CDib` marker.

**Need.** Save a minimal box in SketchUp 17, 18, and 20 with thumbnail generation enabled and disabled, and compare the bytes between `End-Of-Version-Map` and `CDib` or the first model-options block.

### SK-04. VFF `model.dat` child TLV tags and geometry encoding

**Question.** Which child TLV tags under `model.dat` root `0x01F4` (`skp.md` §3.3 "Both") store vertices, edges, curves, loops, faces, groups, component definitions, component instances, transforms, layers, and units?

**Known.** Root tag `0x01F4` contains child TLV records whose tags include `99` and `501..527`, with tag `505` carrying the largest payload in models with geometry.

**Need.** Save an empty model, a single edge, a single triangle face, an extruded box, a group, and a transformed component instance in VFF format, then diff the child TLV tags under `0x01F4` across each step.

### SK-05. Classic MFC object stream layout

**Question.** What class sequence and field framing does the classic MFC object stream after `CDib` (`skp.md` §2.2 "The remainder of") use for `UnitsOptions`, `CVertex`, `CEdge`, `CLoop`, `CFace`, `CArcCurve`, `CComponentDefinition`, `CComponentInstance`, `CGroup`, `CLayer`, and `CMaterial`?

**Known.** After the optional `CDib` image, the stream stores option dictionaries (`PrintOptions`, `PageOptions`, `UnitsOptions`, `NamedOptions`) and MFC `CArchive` serialized objects whose schema versions are listed in `CVersionMap`.

**Need.** Save controlled single-entity models (empty, one edge, one face, one arc, one group, one component instance, one colored material, millimeter versus inch units) in classic format and compare the object stream bytes after `CDib`.
