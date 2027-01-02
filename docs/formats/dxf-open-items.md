<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# AutoCAD DXF open items

### DX-5388. Remaining DXF entity types and edge cases (`TOLERANCE`, `MULTILEADER`, `VIEWPORT`, `MTEXT`)

**Question.** Which version-dependent group codes govern tolerance-content `MULTILEADER` objects, per-viewport frozen-layer overrides, and embedded `MTEXT` column/table formatting across `AC1009` through `AC1032`?

**Known.** Core 2D/3D entities (`LINE`, `POINT`, `RAY`, `XLINE`, `CIRCLE`, `ARC`, `ELLIPSE`, `LWPOLYLINE`, `POLYLINE`/`VERTEX`/`SEQEND`, `SPLINE`, `HATCH` boundary loops, `DIMENSION` semantic/presentation/`*D` block lowering with `TABLES`/`DIMSTYLE` and `ACAD`/`DSTYLE` XDATA overrides, `TOLERANCE` single-row and composite `{\Fgdt;...}` + `%%v` frames, `LEADER`, `MULTILEADER` `CONTEXT_DATA{`/`LEADER{`/`LEADER_LINE{` strokes plus `MTEXT` and block-handle content, `VIEWPORT` model-view `SavedView` cameras with paper-space overall `id == 1` skipped cleanly, `3DFACE`, `SOLID`, `TRACE`, `TEXT`, `MTEXT` with stacked tolerances/fractions and `\U+XXXX` escapes), `LAYER`/`LTYPE`/`DIMSTYLE`/`BLOCK_RECORD` tables, ACI/true-color resolution, `$INSUNITS` scaling, Arbitrary Axis Algorithm OCS-to-WCS transforms, and `BLOCKS`/`INSERT` hierarchies (including grid arrays and cycle protection) are implemented.

**Need.** Author minimal `AC1009`, `AC1015`, and `AC1032` DXF drawings exercising tolerance-content `MULTILEADER` objects, `MTEXT` multi-column/table layouts, rare GDT symbols, and per-viewport layer freeze visibility semantics.

### DX-5388A. Embedded ACIS/ASM payload binding edge cases (`AC1027`/`AC1032`)

**Question.** Which real-world `AC1027`/`AC1032` multi-solid DXF variants use non-standard `ACDSDATA` schema names, `350` history chains, or version-specific ACIS/ASM headers not yet exercised by `cadmpeg-asm`?

**Known.** Inline obfuscated SAT (`AC1015`–`AC1024`) and `ACDSDATA` binary SAB (`AC1027`–`AC1032`, both ASCII hex and binary raw `310` chunks) are lowered through `cadmpeg-asm` with deterministic handle binding (`5` == `320`, then `350` match, with unambiguous single-payload fallback when handles do not conflict) and unit scaling avoiding double-scaling against `$INSUNITS`. Failures and partial remainders emit `dxf/acis.decode-failed` and `dxf/acis.decode-partial`.

**Need.** Verify multi-solid `AC1015`, `AC1024`, `AC1027`, and `AC1032` DXF drawings saved with solid history, non-`AcDb3DSolid_ASM_Data` schemas, or surface/wire-body ACIS payloads against `cadmpeg-asm`.

### DX-5388B. Multi-byte legacy codepage decoding (`AC1006` through `AC1018`)

**Question.** Which multi-byte legacy `$DWGCODEPAGE` identifiers (for example `DOS932`, `ANSI_932`, `ANSI_936`, `ANSI_949`, `ANSI_950`) require multi-byte decoding tables or clean-room codecs before `AC1021` switched DXF text to UTF-8?

**Known.** Table-driven single-byte decoding is implemented for `ANSI_1250`–`ANSI_1258`, `ANSI_874`, `DOS437`, `DOS850`, `DOS852`, `DOS866`, and `ISO8859-1`–`ISO8859-15` (with UTF-8 preserved for `AC1021+`). Unsupported codepages containing non-ASCII bytes emit `dxf/codepage.unsupported`.

**Need.** Save minimal `AC1012` and `AC1015` DXF drawings with CJK non-ASCII layer and text strings under multi-byte `$DWGCODEPAGE` values and verify decoded Unicode strings against expected codepage tables.

### DX-5389. Empty box between two datums of a `TOLERANCE` frame

**Question.** Does a stored frame with an empty `%%v` box between two datums give the second datum the third precedence, or the second?

**Known.** A row holds the symbol box, then the tolerance boxes, then the datum boxes. The reader takes each box after the symbol that holds a value or no letters, before the first datum, as a tolerance box, at most two. From there each box is a datum box, and an empty box keeps its place. DWG frames are read with the same rule (DW-5276T in dwg-open-items.md).

**Need.** A stored frame string that shows what an empty box between two datums means, with the frame it draws.
