<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CATIA V4 open items

### CV-5381. Sequential `.exp` export container framing

**Question.** How does a CATIA V4 `.exp` sequential export container wrap one or more `.model` payloads, and what fixed header records distinguish `.exp` streams from standalone `.model` files?

**Known.** Standalone `.model` files open with an 80-byte EBCDIC `CP037` model-name record, an ASCII `CATIA   ` signature at offset `0x50`, an EBCDIC model-ID/charset record, and 80-byte-framed chunks terminated by `0xFFFF_FFFF` sentinel records.

**Need.** Export a single-part model and a two-part assembly to `.exp` sequential containers, then compare the outer record framing and embedded model headers against the standalone `.model` layout.

### CV-5381A. Exact B-rep, surface, and curve record layouts inside Chunk 1

**Question.** Which attribute-tag tuples and floating-point encodings govern `*PLN`, `*SUR`, `*CRV`, `*FAC`, and `*VOL` records in Chunk 1, and how do topology pointers bind faces, surfaces, trim curves, and solid bodies?

**Known.** Chunk 1 contains self-delimiting `(element_id: u32 BE, word_len: u32 BE)` records spanning `word_len * 8` bytes. Records carrying `00 01 00 01 00 00 00 02` at offset `0x10` store an 8-byte ASCII name at offset `0x18`. Summary counts in Chunk 0 (`0x98..0xA8`) match `*PLN`, `*SUR`, `*FAC`, and `*VOL` counts in Chunk 1.

**Need.** Author minimal `.model` files containing a single point, line, plane, cylindrical surface, and unit box solid, then compare the sub-block tags and big-endian IEEE 754 or IBM floating-point coordinates inside each element record.

### CV-5381B. Chunk 2 directory index table and trailer tag checksum

**Question.** What record framing and entry schema map element identifiers in Chunk 2 to byte or word offsets in Chunk 1, and what algorithm produces the 8-byte `TCX-` ASCII trailer tag at the end of Chunks 1 and 2?

**Known.** Chunk 2 length in bytes equals `index_words * 8` from Chunk 0 offset `0x2C`. Both Chunk 1 and Chunk 2 end with an 8-byte ASCII tag beginning with `TCX-` followed by four digits.

**Need.** Save two `.model` files differing only by a single renamed element and by one added plane, then compare Chunk 2 records and the `TCX-` trailer digits in both chunks.
