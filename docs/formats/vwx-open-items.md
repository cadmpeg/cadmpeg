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
