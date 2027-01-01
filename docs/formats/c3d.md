<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# C3D Labs Geometric Kernel `.c3d` format specification

## 1. Scope and clean-room posture

C3D Labs (a subsidiary of ASCON, developer of the C3D Toolkit geometric modeling kernel used in KOMPAS-3D and C3D Viewer) serializes native 3D CAD models (`MbModel`) to standalone `.c3d` streams. Because C3D Labs does not publish an open byte-level specification for internal kernel serialization records, this document and `cadmpeg-codec-c3d` record only container framing, header identification, bounded section/zlib inventory, model-level metadata, and high-level kernel object-family markers (`MbModel`, `MbSolid`, `MbFace`, `MbSurface`, `MbCurve*`, `MbMesh`, `MbAssembly`, `MbInstance`, `MbAttribute`) established from public C3D Labs product documentation and synthetic clean-room test streams. Unverified internal binary schemas are tracked transparently in [`c3d-open-items.md`](c3d-open-items.md).

In accordance with `LEGAL.md`, `cadmpeg-codec-c3d` never uses vendor SDK headers or decompiled binaries, and never attempts to circumvent encryption or DRM.

`c3d/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Disambiguation from unrelated formats

The `.c3d` file extension is famously shared with the unrelated public-domain **Biomechanics / Motion Capture C3D** format (`c3d.org`), which opens with a 512-byte binary header whose byte `0` holds the parameter-section start block (`0x01..0x1F`) and whose byte `1` is always `0x50` (`'P'`). `cadmpeg-codec-c3d` strictly rejects biomechanics `.c3d` files in both standalone streams and ZIP wrappers.

It likewise strictly rejects OLE2/Compound File Binary containers (SolidWorks, Inventor, Solid Edge, Revit, Navisworks CFB, Alibre), STEP Part 21 (`ISO-10303-21;`), Parasolid transmit streams (`**PARASOLID` / `**ABCDEFGHIJKLMNOPQRSTUVWXYZ...`), ACIS SAT/SAB, OpenCASCADE BRep (`DBRep_DrawableShape`, `CASCADE Topology`), Navisworks (`#LcUStream`), generic ZIP archives, foreign CAD ZIP packages (`F3D`, `FCStd`, `3DXML`, `DWF`/`DWFx`, `PVZ`, `Shapr3D`, `SCDOC`), and plain prose text mentioning `C3D` or `MbModel`.

## 3. Container framing

### 3.1 Versioned binary C3D stream (`ContainerKind::Stream`, `c3d:binary` or `c3d:ascii`)

Canonical versioned binary headers open at byte offset `0` with a 16-byte fixed header:

| Offset | Size | Field | Meaning |
| --- | --- | --- | --- |
| `0..4` | 4 | `magic` | `C3D\0` or `C3DB` |
| `4` | 1 | `flags` | Bit `0`: endianness (`0` = little-endian, `1` = big-endian); Bit `1`: zlib-compressed payload hint; Bit `2`: coordinate precision (`0` = `double`, `1` = `float`); Bit `3`: extended build-tag header present; Bits `4..7`: reserved (must be `0`) |
| `5` | 1 | `encoding_mode` | `0x01` = binary (`c3d:binary`), `0x02` = ASCII-in-envelope (`c3d:ascii`); any other value is refused under `c3d:unknown` |
| `6..8` | 2 | `major` | Unsigned 16-bit kernel major version (`1..=9999`) in declared endianness |
| `8..10` | 2 | `minor` | Unsigned 16-bit kernel minor version in declared endianness |
| `10..12` | 2 | `patch` | Unsigned 16-bit kernel patch/build revision in declared endianness |
| `12..14` | 2 | `section_count` | Optional unsigned 16-bit section count hint (`0` = streamed/unspecified) |
| `14..16` | 2 | `extra_header_len` | Optional unsigned 16-bit length (capped at `1024` bytes) of a trailing ASCII/UTF-8 kernel build tag immediately following byte `16` |

Note that vendor-native KOMPAS-3D / C3D Toolkit release builds may use internal serialization headers whose exact byte-for-byte layout differs across kernel release generations; see `CD-01` in `c3d-open-items.md`.

### 3.2 Labeled stream header (`ContainerKind::Stream`, `c3d:binary` or `c3d:ascii`)

Structured text-prefixed C3D streams terminated by `\n`, `\r\n`, or `\0` within `1024` bytes are recognized in four unambiguous forms:

- `c3d:<binary|ascii> [version=<V>] [endian=<le|be>] [precision=<double|float>] [build=<tag>] [zlib]`
- `#C3D-V<major>.<minor> <binary|ascii> [le|be] [double|float] [build=<tag>] [zlib]`
- `C3D V<major>.<minor> <binary|ascii> ...` (requiring both an explicit encoding token and a version or C3D framing token so English prose starting with `C3D ` is rejected)
- `MbModel C3D <binary|ascii> ...` (requiring literal `C3D` immediately after `MbModel` plus an explicit encoding mode)

### 3.3 ZIP-wrapped C3D container (`ContainerKind::Zip`, `c3d:zip`)

Where a `.c3d` model stream is packaged inside a ZIP archive alongside auxiliary metadata (such as C3D Web Vision or client-server transport archives), `cadmpeg-codec-c3d` inspects the ZIP via `ArchiveSnapshot`, rejects archives carrying foreign CAD package markers, locates the primary `.c3d` member, and verifies that its leading bytes parse as a canonical C3D binary or ASCII stream. A ZIP archive whose `.c3d` member does not carry a C3D kernel header (for example, a zipped biomechanics `.c3d` or plain text) is strictly rejected.

## 4. Dialect classification (`c3d:binary`, `c3d:ascii`, `c3d:zip`, `c3d:unknown`)

- **`c3d:binary`:** Standalone canonical C3D binary model stream (`VersionedBinary` with mode `0x01`, or `LabeledStream` with `binary` mode).
- **`c3d:ascii`:** Standalone canonical C3D ASCII model stream (`LabeledStream` with `ascii` mode, or `VersionedBinary` with mode `0x02`).
- **`c3d:zip`:** ZIP archive containing a verified canonical `.c3d` stream member.
- **`c3d:unknown` (Refused residual):** Detection always returns `Confidence::No`. When forced via `--format c3d` on an input carrying a recognized C3D framing prefix (`C3D\0`, `C3DB`, `c3d:`, `#C3D-`, or a ZIP wrapping one) with an unrecognized encoding mode, non-zero reserved flag bits, or a truncated header, `inspect` reports `DialectMatch::refused(c3d:unknown)` with `c3d/container.noncanonical` and `c3d/header.unreadable`, and `decode` refuses with `CodecError::UnsupportedDialect`.

## 5. Bounded section, zlib, object-class, and metadata scanning

Under `WorkBudget` and `DecodeContext` decompression limits (`MAX_BODY_SCAN_BYTES`, `MAX_SECTIONS`, `MAX_ZLIB_STREAMS`, `MAX_ZLIB_INSPECT_BYTES`), `cadmpeg-codec-c3d` scans the model body linearly:

- **Framed binary sections (`C3DS`):** Optional 12-byte section header (`C3DS` magic, `u16` kind code, `u16` flags where bit `0` marks an RFC 1950 zlib payload, `u32` payload byte length in declared endianness). Truncated or overflowing section lengths emit `c3d/section.unreadable`.
- **ASCII sections:** `SECTION <name>` / `BEGIN_SECTION <name>` / `BEGIN <name>` ... `END_SECTION` / `END` blocks.
- **Embedded RFC 1950 zlib streams:** Probed linearly via `cadmpeg_container::compression::inflate_zlib_member_probe`, advancing past consumed compressed bytes. Corrupt streams or declared compression with no valid zlib block emit `c3d/compressed-stream.corrupt`.
- **Kernel object-family markers and typed losses:**
  - B-rep topology & surfaces (`MbSolid`, `MbFaceShell`, `MbFace`, `MbSurface`, `MbPlane`, `MbCylinderSurface`, `MbConeSurface`, `MbSphereSurface`, `MbTorusSurface`, `MbSplineSurface`, `MbLoop`, `MbCurveEdge`, `MbOrientedEdge`, `MbVertex`) -> `c3d/brep.decode-pending`.
  - Curves & wireframes (`MbWireFrame`, `MbPointFrame`, `MbCurve3D`, `MbCurve`, `MbLineSegment3D`, `MbArc3D`, `MbNurbs3D`, `MbNurbs`, `MbContour3D`, `MbContour`, `MbPolyCurve3D`) -> `c3d/curves.decode-pending`.
  - Polygonal meshes (`MbMesh`, `MbGrid`, `MbPolygon3D`, `MbApex3D`) -> `c3d/mesh.decode-pending`.
  - Assemblies & instances (`MbAssembly`, `MbInstance`, `MbSpaceInstance`, `MbPlaneInstance`, `MbPlacement3D`, `MbCollection`) -> `c3d/assembly.decode-pending`.
  - Attributes, visual properties, and PMI (`MbAttribute`, `MbColor`, `MbVisual`, `MbNameAttribute`, `MbSimpleName`, `MbProperty`, `MbPmi`, `MbAnnotation`, `MbLayer`, `MbMaterial`) -> `c3d/attributes.decode-pending`.
- **Model metadata:** Bounded ASCII/UTF-8 and UTF-16LE key/value extraction (`Name`/`ModelName`/`Title`, `Author`, `Application`/`Generator`, `Units`/`LengthUnit`, `Schema`, `Created`, `Comments`, `SourceFile`) is surfaced on CADIR `SourceMeta` as `c3d.*` attributes.
