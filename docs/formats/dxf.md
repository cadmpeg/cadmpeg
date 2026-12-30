<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# AutoCAD `.dxf` drawing specification

An AutoCAD `.dxf` file is a tagged sequence of `(group_code, value)` pairs organized into top-level sections. Two wire encodings exist:

1. **ASCII DXF:** Line-oriented text pairs (LF, CRLF, or CR line endings), optionally preceded by a UTF-8 byte-order mark (`EF BB BF`) and `999` comment pairs.
2. **Binary DXF:** A fixed 22-byte sentinel followed by packed binary group codes and typed values.

## 1. Opening framing and binary sentinel

### 1.1 ASCII DXF

Each pair occupies two lines: a decimal integer group code line followed by a value line. Valid files open with zero or more `(999, comment)` pairs followed by `(0, "SECTION")` and `(2, section_name)`.

### 1.2 Binary DXF

Every binary DXF file opens with the 22-byte sentinel:

```text
41 75 74 6F 43 41 44 20 42 69 6E 61 72 79 20 44 58 46 0D 0A 1A 00
"AutoCAD Binary DXF\r\n\x1a\x00"
```

Two binary group-code widths occur immediately after offset `0x16`:

- **1-byte group codes (`AC1009` and earlier):** A single byte encodes codes `0..=254`. Byte `0xFF` introduces a 2-byte little-endian `i16` group code.
- **2-byte group codes (`AC1012` and later):** Every group code is a 2-byte little-endian `i16`.

### 1.3 Binary value wire types

Multi-byte numeric values are little-endian. Strings are NUL-terminated byte sequences.

| Group code range | Wire type | Size |
| --- | --- | --- |
| `10..=59`, `110..=149`, `210..=239`, `460..=469`, `1010..=1059` | IEEE 754 `f64` | 8 bytes |
| `60..=79`, `170..=179`, `270..=279`, `370..=389`, `400..=409`, `1060..=1070` | `i16` | 2 bytes |
| `90..=99`, `420..=429`, `440..=459`, `1071` | `i32` | 4 bytes |
| `160..=169` | `i64` | 8 bytes |
| `280..=299` | `u8` / `i8` | 1 byte |
| `310..=319`, `1004` | length-prefixed raw bytes | `1 + len` bytes |
| All other ranges (including `-5..=-1`, `0..=9`, `100..=109`, `300..=309`, `320..=369`, `390..=399`, `410..=419`, `430..=439`, `470..=481`, `999`, `1000..=1003`, `1005..=1009`) | NUL-terminated string | variable |

In ASCII DXF, group codes `310..=319` and `1004` carry uppercase or lowercase hexadecimal text representing raw bytes.

## 2. Version codes (`$ACADVER`)

| `$ACADVER` | Dialect | Release family | Binary group-code width |
| --- | --- | --- | --- |
| `AC1006` | `dxf:ac1006` | AutoCAD R10 | 1-byte (`0xFF` escape) |
| `AC1009` | `dxf:ac1009` | AutoCAD R11/R12 | 1-byte (`0xFF` escape) |
| `AC1012` | `dxf:ac1012` | AutoCAD R13 | 2-byte LE |
| `AC1014` | `dxf:ac1014` | AutoCAD R14 | 2-byte LE |
| `AC1015` | `dxf:ac1015` | AutoCAD 2000–2002 | 2-byte LE |
| `AC1018` | `dxf:ac1018` | AutoCAD 2004–2006 | 2-byte LE |
| `AC1021` | `dxf:ac1021` | AutoCAD 2007–2009 | 2-byte LE |
| `AC1024` | `dxf:ac1024` | AutoCAD 2010–2012 | 2-byte LE |
| `AC1027` | `dxf:ac1027` | AutoCAD 2013–2017 | 2-byte LE |
| `AC1032` | `dxf:ac1032` | AutoCAD 2018+ | 2-byte LE |
| Absent or unrecognized | `dxf:unversioned` | Unversioned / minimal | 1-byte or 2-byte |

## 3. Section structure

Each section opens with `(0, "SECTION")` and `(2, name)` and closes with `(0, "ENDSEC")`. The file closes with `(0, "EOF")`. Standardized section names are:

- `HEADER`: Drawing variables introduced by `(9, "$NAME")`, including `$ACADVER` (`1`), `$ACADMAINTVER` (`70` or `90`), `$DWGCODEPAGE` (`3`), `$INSUNITS` (`70`), `$MEASUREMENT` (`70`), `$LUNITS` (`70`), `$HANDSEED` (`5`), `$EXTMIN` (`10`, `20`, `30`), and `$EXTMAX` (`10`, `20`, `30`).
- `CLASSES`: Application-defined class records introduced by `(0, "CLASS")`.
- `TABLES`: Symbol tables framed by `(0, "TABLE")`, `(2, table_name)`, and `(0, "ENDTAB")`, including `LAYER` records.
- `BLOCKS`: Reusable block definitions framed by `(0, "BLOCK")` and `(0, "ENDBLK")`.
- `ENTITIES`: Model-space and paper-space drawing entities (`LINE`, `ARC`, `CIRCLE`, `LWPOLYLINE`, `SPLINE`, `INSERT`, `3DFACE`, `3DSOLID`, `BODY`, `REGION`, `SURFACE`, and others).
- `OBJECTS`: Non-graphical database objects (`DICTIONARY`, `LAYOUT`, `MATERIAL`, `XRECORD`, and others).
- `THUMBNAILIMAGE`: Preview raster data carried in group code `310` chunks.
- `ACDSDATA`: Data-storage section introduced in `AC1027` holding `ACDSSCHEMA` schema definitions and `ACDSRECORD` entries (including `ASM_Data` binary chunks under group code `310`).

## 4. Embedded ACIS solid payloads

Entities `3DSOLID`, `BODY`, `REGION`, and `SURFACE` carry ACIS/ASM B-rep payloads in two version-dependent encodings:

- **Inline obfuscated SAT (`AC1015` through `AC1024`):** Stored in group codes `1` (line start) and `3` (line continuation) within the entity. Printable ASCII bytes in `0x21..=0x7E` are encoded as `0x9F - b`, and `'A'` (`0x41`) is encoded as the two-byte sequence `"^ "` (`0x5E 0x20`). Decoded lines open with a numeric ACIS header version line and close with `End-of-ACIS-data`.
- **`ACDSDATA` binary SAB (`AC1027` and `AC1032`):** Stored in `ACDSRECORD` properties named `ASM_Data` under schema `AcDb3DSolid_ASM_Data` as raw bytes (`310` in binary DXF) or hex-encoded byte chunks (`310` in ASCII DXF). Concatenated chunks open with `ACIS BinaryFile` or `ASM BinaryFile`.

## 5. Character encoding (`$DWGCODEPAGE`)

- **`AC1021` and later (`AutoCAD` 2007+):** Strings in ASCII and binary DXF are encoded as UTF-8.
- **Pre-`AC1021` (`AC1006` through `AC1018`):** Strings (layer names, block names, text entities, comments) are decoded using the legacy single-byte codepage named by `$DWGCODEPAGE` (defaulting to `ANSI_1252` when absent). Supported single-byte tables include Windows ANSI codepages (`ANSI_1250`–`ANSI_1258`, `ANSI_874`), DOS/OEM codepages (`DOS437`, `DOS850`, `DOS852`, `DOS866`), and `ISO8859-1`–`ISO8859-15`. Unsupported or multi-byte codepages containing non-ASCII bytes emit a structured loss (`dxf/codepage.unsupported`).

## 6. Coordinate systems, units, and entity lowering

- **Drawing units:** `$INSUNITS` (`1..=24`) maps drawing coordinates to canonical millimetres, falling back to `$MEASUREMENT` (`0` = inches, `1` = millimetres) when `$INSUNITS` is `0` or absent.
- **Arbitrary Axis Algorithm (OCS/ECS to WCS):** Planar entities with optional extrusion normal `(210, 220, 230)` (default `(0, 0, 1)`) form an orthonormal `(Ax, Ay, Az)` frame using `|Az.x| < 1/64 && |Az.y| < 1/64 ? Y × Az : Z × Az` for `Ax`, and `Az × Ax` for `Ay`. Degenerate or non-finite normals are skipped with `dxf/entity.degenerate`.
- **Tables and color resolution:** `TABLES` -> `LAYER` records (name `2`, flags `70`, ACI color `62`, true color `420`, linetype `6`, lineweight `370`) map to `PresentationLayer` entries (`visible` false when frozen `70 & 1` or color negative). Entity colors prefer 24-bit true color (`420`) over ACI (`62`, where `0` is `ByBlock` and `256` is `ByLayer`) using the standard 256-entry ACI palette. `LTYPE` records are parsed into structured table records.
- **Lowered entities:** `LINE`, `POINT`, `CIRCLE`, `ARC`, `ELLIPSE`, `LWPOLYLINE` (with bulge arcs), `POLYLINE`/`VERTEX`/`SEQEND` (2D OCS with bulge, 3D WCS, polygon mesh `70 & 16`, polyface mesh `70 & 64`), `SPLINE` (rational/non-rational control-point NURBS and fit-point cubic B-spline interpolation), `3DFACE`, `SOLID`/`TRACE` (bowtie order `0, 1, 3, 2`), `TEXT`, `MTEXT`, and `INSERT` (including base point, scale/reflection, OCS rotation, extrusion, and `rows × cols` grid arrays with cycle and missing-block guards).
- **Pending items:** ACIS/ASM B-rep payloads (`3DSOLID`, `BODY`, `REGION`, `SURFACE`) emit `dxf/acis.decode-pending`. Unlowered entity types (such as `HATCH`, `DIMENSION`, `LEADER`, `VIEWPORT`) emit `dxf/entities.decode-pending`.
