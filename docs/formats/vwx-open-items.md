<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Vectorworks open items

### VW-03. Parasolid body carrier framing and placement transforms

**Question.** How does a Vectorworks body record frame each embedded Parasolid neutral-binary transmit stream, and how are body transforms, units, visibility, and appearance attributes bound to each stream?

**Known.** Unpacked body records embed Parasolid neutral-binary transmit streams beginning with `PS\x00\x00` and carrying `TRANSMIT FILE` and `SCH_*_*_13006` schema tokens in their prologues.

**Need.** Save minimal documents containing one unmoved unit cube, one translated and rotated unit cube, one hidden cube, and one colored cube, then inspect the enclosing record header, Parasolid byte span, and adjacent transform and appearance records.

### VW-04. Legacy 84-byte (`0x54`) outer header and non-little-endian body framing

**Question.** How are compression, declared length, document header internal offsets, and body record framing encoded in documents declaring an `0x54`-byte outer header at offset `0x08` or non-`0x0100` body flags at offset `0x38`?

**Known.** Modern documents declare `0x94` at offset `0x08`, body endianness/flags `0x0100` at `0x38`, `VectorWorks\0` at `0x3a`, declared file length at `0x54`, optional `BUILD: <number>` at `0x62`, and body compression flag at `0x90`. Older documents declaring `0x54` at offset `0x08` share offsets `0x00..0x46` and end before `0x54`, `0x62`, and `0x90`. The decoder detects both outer headers and reports `vwx:layout.unsupported` for `0x54` headers, non-`0x0100` body flags, and unverified format versions or document header lengths.

**Need.** Compare a minimal document declaring `hdr_len = 0x54` and an uncompressed document declaring non-`0x0100` body flags against a modern uncompressed little-endian document (`hdr_len = 0x94`, `body_flags = 0x0100`, compression flag `0`) to determine document-header offsets, compression rules, and body byte order.

## Pending slice items

### VW-sheets-1. Viewport crop separation and legacy curve layouts

**Question.** How should viewport crop boundaries (`porc`) be separated from cached hidden-line geometry (`hcac`) and section-cut geometry (`hcsc`) in CADIR, and how are 2D shape records inside viewport groups encoded before format version `195`?

**Known.** Child groups carry their tags in grandchild type `76` raw 4-byte reversed records. For format versions `195` through `232`, supported 2D shape records inside `porc`, `hcac`, and `hcsc` decode into `Drawing::curves` via the shared 2D curve reader, while per-group child and curve counts are stored in viewport `source_settings`. Unsupported or unreadable records report `vwx:viewport.curves-pending`.

**Need.** Decide whether CADIR `View` should carry a dedicated crop outline separate from `View::curves`, and inspect minimal pre-`195` documents containing viewport crops and cached line work.

### VW-sheets-2. Dimension tolerances, overrides, and associativity

**Question.** Where do type `63` dimensions store tolerance text, leader overrides, and associative geometry references?

**Known.** Kind codes `0`, `1`, `3`, `4`, and `5`, six `f64` measurement coordinates, and child type `10` text labels decode cleanly.

**Need.** Inspect minimal documents with bilateral/limit tolerances, overridden dimension strings, and associative wall/edge dimensions to map the remaining fields.

### VW-sheets-3. Multi-run text styles and bottom-baseline vertical anchor

**Question.** How should multi-run text formatting spans and the bottom-baseline vertical alignment code (`v_align == 4`) be represented without loss?

**Known.** Text style runs and span tables parse cleanly, and CADIR `TextStyle` carries one height and font family per presentation.

**Need.** Decide whether to extend CADIR with styled text runs or retain per-run metadata natively.

### VW-sheets-4. Legacy text coordinate discrepancy and complex line types

**Question.** Why do occasional unrotated type `10` records store transform origins (`t6`) outside their own plan bounding box, and how are complex line types (type `96`, `pl[7] == 2`) encoded?

**Known.** Text records whose `t6` falls outside their bbox are rare and retain no child user-data transform; complex line types store repeated geometry outside the dashed segment array.

**Need.** Compare minimal documents with moved/flipped text blocks and custom complex line types to confirm the exact origin transform and geometry block layout.
