<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# AutoCAD DXF open items

### DX-5388. Remaining DXF entity types (`HATCH`, `DIMENSION`, `LEADER`, `VIEWPORT`)

**Question.** Which version-dependent group codes govern `HATCH`, `DIMENSION`, `LEADER`, `MULTILEADER`, `VIEWPORT`, and embedded `MTEXT` column/table formatting across `AC1009` through `AC1032`?

**Known.** Core 2D/3D entities (`LINE`, `POINT`, `CIRCLE`, `ARC`, `ELLIPSE`, `LWPOLYLINE`, `POLYLINE`/`VERTEX`/`SEQEND`, `SPLINE`, `3DFACE`, `SOLID`, `TRACE`, `TEXT`, `MTEXT`), `LAYER`/`LTYPE` tables, ACI/true-color resolution, `$INSUNITS` scaling, Arbitrary Axis Algorithm OCS-to-WCS transforms, and `BLOCKS`/`INSERT` hierarchies (including grid arrays and cycle protection) are implemented.

**Need.** Author minimal `AC1009`, `AC1015`, and `AC1032` DXF drawings containing associative `HATCH` boundaries, linear/radial/angular `DIMENSION` entities, `LEADER` records, and paper-space `VIEWPORT` objects, then lower them into neutral geometry and PMI annotations.

### DX-5388A. Embedded ACIS/ASM payload binding and `cadmpeg-asm` lowering

**Question.** How do `3DSOLID`, `BODY`, `REGION`, and `SURFACE` entities in `AC1027` and `AC1032` bind by handle (`350` or `AcDbDs::ID` code `320`) to their corresponding `ACDSDATA` `ACDSRECORD` `ASM_Data` streams, and which ACIS/ASM header variants require format-specific handling in `cadmpeg-asm`?

**Known.** Inline SAT payloads in `AC1015` through `AC1024` use `0x9F - b` character mapping with `"^ "` for `'A'` under group codes `1` and `3`. `ACDSDATA` `ASM_Data` records concatenate group code `310` chunks into `ACIS BinaryFile` or `ASM BinaryFile` byte streams.

**Need.** Save minimal multi-solid `AC1015`, `AC1024`, `AC1027`, and `AC1032` DXF drawings containing two distinct solids, then verify handle-to-record binding and decoded solid bounds through `cadmpeg-asm`.

### DX-5388B. Multi-byte legacy codepage decoding (`AC1006` through `AC1018`)

**Question.** Which multi-byte legacy `$DWGCODEPAGE` identifiers (for example `DOS932`, `ANSI_932`, `ANSI_936`, `ANSI_949`, `ANSI_950`) require multi-byte decoding tables or clean-room codecs before `AC1021` switched DXF text to UTF-8?

**Known.** Table-driven single-byte decoding is implemented for `ANSI_1250`–`ANSI_1258`, `ANSI_874`, `DOS437`, `DOS850`, `DOS852`, `DOS866`, and `ISO8859-1`–`ISO8859-15` (with UTF-8 preserved for `AC1021+`). Unsupported codepages containing non-ASCII bytes emit `dxf/codepage.unsupported`.

**Need.** Save minimal `AC1012` and `AC1015` DXF drawings with CJK non-ASCII layer and text strings under multi-byte `$DWGCODEPAGE` values and verify decoded Unicode strings against expected codepage tables.
