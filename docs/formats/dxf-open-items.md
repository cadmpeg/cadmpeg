<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# AutoCAD DXF open items

### DX-5388. Lowering of 2D/3D DXF entities and block transforms into neutral IR

**Question.** Which version-dependent group codes govern `LWPOLYLINE`, `POLYLINE`/`VERTEX`/`SEQEND`, `SPLINE`, `HATCH`, `DIMENSION`, and `INSERT` coordinate systems (OCS/ECS extrusion vectors `210`/`220`/`230`) across `AC1009` through `AC1032`?

**Known.** Standard entities appear in `ENTITIES` and inside `BLOCKS` definitions delimited by `(0, "BLOCK")` and `(0, "ENDBLK")`. Planar entities carry optional extrusion normals in group codes `210`, `220`, and `230`, transforming local OCS coordinates into WCS via the arbitrary-axis algorithm.

**Need.** Author minimal `AC1009`, `AC1015`, and `AC1032` DXF drawings containing one `LINE`, `ARC`, `CIRCLE`, `LWPOLYLINE` with bulge, `SPLINE`, and rotated `INSERT`, and compare decoded neutral geometry against the stored OCS/WCS coordinates.

### DX-5388A. Embedded ACIS/ASM payload binding and `cadmpeg-asm` lowering

**Question.** How do `3DSOLID`, `BODY`, `REGION`, and `SURFACE` entities in `AC1027` and `AC1032` bind by handle (`350` or `AcDbDs::ID` code `320`) to their corresponding `ACDSDATA` `ACDSRECORD` `ASM_Data` streams, and which ACIS/ASM header variants require format-specific handling in `cadmpeg-asm`?

**Known.** Inline SAT payloads in `AC1015` through `AC1024` use `0x9F - b` character mapping with `"^ "` for `'A'` under group codes `1` and `3`. `ACDSDATA` `ASM_Data` records concatenate group code `310` chunks into `ACIS BinaryFile` or `ASM BinaryFile` byte streams.

**Need.** Save minimal multi-solid `AC1015`, `AC1024`, `AC1027`, and `AC1032` DXF drawings containing two distinct solids, then verify handle-to-record binding and decoded solid bounds through `cadmpeg-asm`.

### DX-5388B. Legacy codepage decoding for non-UTF-8 DXF text (`AC1006` through `AC1018`)

**Question.** Which `$DWGCODEPAGE` identifiers (for example `ANSI_1251`, `ANSI_1252`, `DOS932`) map to single-byte or multi-byte character encodings before `AC1021` switched DXF text to UTF-8?

**Known.** Pre-`AC1021` ASCII and binary DXF files store strings in the codepage named by `$DWGCODEPAGE` in `HEADER`, and may contain bytes outside ASCII/UTF-8 in comments, layer names, and text entities.

**Need.** Save minimal `AC1012` and `AC1015` DXF drawings with non-ASCII layer and text strings under distinct `$DWGCODEPAGE` values and compare decoded Unicode strings against expected codepage tables.
