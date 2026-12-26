<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Vectorworks open items

### VW-01. Document header record internal fields

**Question.** What fields occupy the document header record at `[0x94, 0x94 + doc_len)` after its leading `u32` LE length prefix, and where are document units, coordinate origin, and layer scale stored?

**Known.** The document header record spans `doc_len` bytes immediately after the 148-byte (`0x94`) big-endian outer header and starts with a `u32` LE copy of `doc_len`. Typical record sizes range from `0x0858` to `0x09e0` bytes across format versions `195` through `214`.

**Need.** Save minimal empty documents that differ only by document length unit (millimeters, centimeters, meters, inches, feet), layer scale, and user origin, then compare the `[0x94, 0x94 + doc_len)` region byte for byte.

### VW-02. Unpacked body record type tags and object hierarchy

**Question.** What header structure inside each `u64` LE length-prefixed body record identifies record types, object IDs, parent-child ownership, design layers, classes, and symbol definitions?

**Known.** After optional Snappy block decompression, the body stream is a contiguous sequence of `u64` LE length-prefixed records (`record_len >= 8`) running to EOF with zero trailing bytes.

**Need.** Save minimal documents with a single empty design layer, one named design layer, one class, one 2D rectangle, one extruded solid, and one placed symbol instance, then compare the record sequence and leading bytes of each record.

### VW-03. Parasolid body carrier framing and placement transforms

**Question.** How does a Vectorworks body record frame each embedded Parasolid neutral-binary transmit stream, and how are body transforms, units, visibility, and appearance attributes bound to each stream?

**Known.** Unpacked body records embed Parasolid neutral-binary transmit streams beginning with `PS\x00\x00` and carrying `TRANSMIT FILE` and `SCH_*_*_13006` schema tokens in their prologues.

**Need.** Save minimal documents containing one unmoved unit cube, one translated and rotated unit cube, one hidden cube, and one colored cube, then inspect the enclosing record header, Parasolid byte span, and adjacent transform and appearance records.

### VW-04. Legacy 84-byte (`0x54`) outer header layout

**Question.** Which outer header fields shift or are absent in older Vectorworks 12.5 documents declaring an `0x54`-byte outer header at offset `0x08`?

**Known.** Modern documents declare `0x94` at offset `0x08`, `VectorWorks\0` at `0x3a`, declared file length at `0x54`, optional `BUILD: <number>` at `0x62`, and body compression flag at `0x90`. Older Vectorworks 12.5 documents declare `0x54` at offset `0x08`, which terminates before offsets `0x54`, `0x62`, and `0x90`.

**Need.** Compare a minimal Vectorworks 12.5 document (`hdr_len = 0x54`) against a modern uncompressed document (`hdr_len = 0x94`, compression flag `0`) to determine the document header offset and body framing rules for `0x54` headers.
