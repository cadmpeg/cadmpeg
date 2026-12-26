<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# AutoCAD DWG open items

### DW-5276. Bit-level `AcDb:Header` variable layout across R13 through R2018+

**Question.** Which version-gated header variables shift bit offsets in `AcDb:Header` across `AC1012` through `AC1032`, and how do `INSUNITS`, `MEASUREMENT`, `LUNITS`, and drawing extents map to neutral document metadata?

**Known.** `AcDb:Header` begins with the 16-byte sentinel `CF 7B 1F 23 FD DE 38 A9 5F 7C 68 B8 4E 6D 33 5F` and a 4-byte section length, followed by an additional 4-byte field in `AC1024`/`AC1027` (when maintenance version exceeds 3) and `AC1032`. In `AC1021` through `AC1032`, strings and object handles move to separate trailing streams within the section.

**Need.** Save minimal empty drawings in `AC1015`, `AC1018`, `AC1021`, `AC1024`, `AC1027`, and `AC1032` differing only in `INSUNITS` (millimeters vs inches) and `MEASUREMENT` (metric vs imperial), then compare the decoded bit streams and trailing string/handle stream boundaries.

### DW-5276A. Object map (`AcDb:Handles`) and `AcDb:AcDbObjects` entity decoding

**Question.** How are modular-char delta entries in `AcDb:Handles` resolved to byte offsets in `AcDb:AcDbObjects`, and which entity classes (`LINE`, `ARC`, `CIRCLE`, `LWPOLYLINE`, `SPLINE`, `INSERT`, `3DSOLID`) require version-specific bit-stream branches between `AC1015`, `AC1018`, `AC1021`, `AC1024`, `AC1027`, and `AC1032`?

**Known.** `AcDb:Handles` stores chunked CRC-16-protected sequences of `(handle_delta: MC, offset_delta: MC)` pairs. Each record in `AcDb:AcDbObjects` carries a modular-short size, a version-dependent object type (`BS` through `AC1021`, 2-bit-prefixed `OT` in `AC1024` through `AC1032`), a handle, and data/string/handle sub-streams.

**Need.** Save minimal drawings containing one `LINE`, one `CIRCLE`, one `ARC`, one `LWPOLYLINE`, one `SPLINE`, and one `BLOCK`/`INSERT` across `AC1015`, `AC1018`, `AC1021`, `AC1024`, `AC1027`, and `AC1032`, then verify handle resolution and decoded entity coordinates against neutral CADIR geometry.

### DW-5276B. Embedded ACIS/ASM B-rep storage in `AcDb:AcDsPrototype_1b` and `3DSOLID`

**Question.** How does `AcDb:AcDsPrototype_1b` (introduced in `AC1027`) frame SAB/SAT/ASM solid payloads and bind them to `3DSOLID`, `REGION`, and `BODY` entities in `AcDb:AcDbObjects`, compared to inline ACIS payloads in `AC1015` through `AC1024`?

**Known.** In `AC1015` through `AC1024`, `3DSOLID` entities carry inline ACIS Version 1 (bit-inverted text) or Version 2 (binary SAB) payloads. In `AC1027` and `AC1032`, solid streams move to the `AcDb:AcDsPrototype_1b` data storage section referenced by handle/schema records.

**Need.** Save a single unit box solid in `AC1015`, `AC1018`, `AC1024`, `AC1027`, and `AC1032`, then compare the `3DSOLID` entity stream and `AcDb:AcDsPrototype_1b` segment headers to confirm payload extraction into `cadmpeg-asm`.

### DW-5276C. Pre-R13 legacy DWG headers (`AC1002` through `AC1009`)

**Question.** What exact header table structure and table-section locators govern pre-R13 DWG files (`AC1002`, `AC1004`, `AC1006`, `AC1009`) that precede the R13 section-locator table?

**Known.** Pre-R13 files open with `AC1002` through `AC1009` followed by six zero bytes and `0x01`, then fixed-offset header variable tables and entity/block/layer tables without R13 sentinels or paged section maps.

**Need.** Compare minimal empty and single-line `AC1006` and `AC1009` drawings to establish deterministic header detection invariants and table offsets before adding pre-R13 dialect rows.
