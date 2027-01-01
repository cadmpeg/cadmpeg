<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# TopSolid (`.TopPrt`, `.TopAsm`, `.top`)

This specification documents the read-only L0 container detection, disambiguation, metadata extraction, and embedded Parasolid boundary scanning implemented by `cadmpeg-codec-topsolid` for TopSolid 7 (`.TopPrt`, `.TopAsm`) and legacy Missler TopSolid 6 (`.top`).

All material in this specification is derived strictly from publicly documented TopSolid container behavior and clean-room analysis.

## 1. Overview and generations

TopSolid (developed by Missler Software / TopSolid SAS) spans two distinct file generations supported as read-only L0 inputs:

1. **TopSolid 7 (`.TopPrt`, `.TopAsm`):** Modern .NET/Parasolid-kernel CAD/PDM generation stored as ZIP packages or structured TopSolid 7 binary streams carrying `TopSolid` / `Missler` / `TopSolid.Cad` / `TopSolid.Kernel` / `TopSolid.Pdm` manifest and document headers, parametric feature trees, PDM properties, and optional embedded Parasolid transmit payloads (`TS-01`, `TS-02`, `TS-03`, `TS-04`).
2. **TopSolid 6 (`.top`):** Legacy Missler TopSolid v6 generation stored as Microsoft Compound File Binary (OLE2 CFBF) containers or legacy Missler TopSolid v6 binary streams carrying `Missler` / `TopSolid` / `Top6` markers and streams (`TS-01`, `TS-02`).

`topsolid/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Physical container envelopes and detection

### 2.1 TopSolid 7 ZIP package (`ContainerKind::Zip`)

A TopSolid 7 ZIP package contains TopSolid-exclusive member paths or manifests:

- Exclusive directory prefixes: `TopSolid/`, `TopSolid.Cad/`, `TopSolid.Kernel/`, `TopSolid.Pdm/`, `Missler/`.
- Exclusive manifest/header filenames: `TopSolid.manifest`, `TopSolid.xml`, `TopSolidManifest.xml`, `Missler.TopSolid.xml`, `TopSolid.header`, `TopSolid.pdm.xml`.
- Exclusive member extensions: `.topprt`, `.topasm`, `.topdoc`, `.toppkg`, `.topmet`.

`TopSolidCodec::is_package`, `TopSolidCodec::is_package_member`, `detect`, and `detect_whole` strictly reject any ZIP containing foreign CAD or office package markers:

- Autodesk DWF / DWFx / XPS (`com.autodesk.dwf.*`, `dwf/*/manifest.xml`, `*.w2d`, `*.w3d`, `*.fdseq`, `*.fdoc`, `*.fpage`)
- Dassault 3DXML (`*.3dxml`, `*.3drep`)
- Autodesk Fusion F3D (`FusionAssetName[*`, `Breps.BlobParts/*`, `*.f3d`, `*.smbh`, `*.smb`)
- FreeCAD FCStd (root `Document.xml`, `GuiDocument.xml`, `*.brp`)
- Ansys SpaceClaim SCDOC (`SpaceClaim/*`)
- Shapr3D (`shapr3d/*`, `shapr3d.*`, `*.shapr`)
- PTC Creo View PVZ (`*.pvs`, `*.ol`, `*.ed`, `*.edz`)
- OOXML / 3MF (`word/*`, `xl/*`, `ppt/*`, `3D/3dmodel.model`)
- IFCZIP / STEP ZIP (`*.ifc`, `*.stp`, `*.step`, `*.stpx`)

Generic markerless ZIP archives yield `Confidence::Low` on prefix detection (matching the registry ZIP ambiguity contract), `Confidence::No` on `detect_whole`, and `CodecError::WrongFormat` on open/inspect/decode.

### 2.2 TopSolid 7 and TopSolid 6 binary streams (`ContainerKind::Stream`)

Native TopSolid binary streams are accepted only when they open with either:

- Explicit binary magic (`TS7\0`, `TOP7` for v7; `TOP6`, `MISSLER\0` for v6) accompanied by a TopSolid/Missler identifier in the bounded 1024-byte header window, or
- A structured newline- or NUL-terminated header opening with `TopSolid` or `Missler` and carrying explicit TopSolid 7 (`7`, `V7`, `7.x`, `TopPrt`, `TopAsm`, `PartDocument`, `AssemblyDocument`, `TopSolid.Cad`, `TopSolid.Kernel`, `TopSolid.Pdm`) or TopSolid 6 (`6`, `V6`, `6.x`, `Top6`, `TopSolid6`) framing tokens.

Plain-text prose starting with `TopSolid` or `Missler` and raw standalone Parasolid `.x_t`/`.x_b` files are strictly rejected.

### 2.3 TopSolid 6 OLE2 Compound File Binary (`ContainerKind::Cfb`)

Legacy `.top` CFBF files open with the 8-byte OLE2 signature (`D0 CF 11 E0 A1 B1 1A E1`) and must carry at least one TopSolid 6 stream or storage marker (`TopSolid`, `TopSolid6`, `TopSolidV6`, `Top6`, `Top6Header`, `Top6Document`, `TopDocument`, `Missler`, `MisslerHeader`, `MisslerTopSolid`, `TopSolidHeader`, `TopSolidModel`, `TopSolidBrep`) while carrying zero foreign CFB markers (SolidWorks, Inventor, Solid Edge, Alibre, IronCAD, Revit, Navisworks, MicroStation DGN, CATIA V5, Microsoft Office).

## 3. Dialect classification

- **`topsolid:v7-part`:** TopSolid 7 ZIP package or binary stream representing a part document (`.TopPrt`, `PartDocument`, `TopSolid.Cad.Design`, or default v7 when no assembly markers are present).
- **`topsolid:v7-asm`:** TopSolid 7 ZIP package or binary stream carrying explicit assembly indicators (`.TopAsm`, `AssemblyDocument`, `TopSolid.Cad.Assembly`, `AssemblyConstraints`, `Occurrences`, or `DocumentType=Assembly`).
- **`topsolid:v6`:** Legacy Missler TopSolid v6 OLE2 CFB container or binary stream (`.top`).
- **`topsolid:unknown`:** Unmatched inputs fail detection with `Confidence::No` (or `Low` for markerless ZIP prefixes, `No` on `detect_whole`) and are refused with `CodecError::WrongFormat` (`unknown_kind = "detect-unreachable"`).

## 4. Metadata and embedded Parasolid boundary scanning

Under `WorkBudget` and bounded per-member/per-stream caps, `cadmpeg-codec-topsolid`:

1. Extracts version, application, author, title, subject, company, comments, keywords, document type, document ID, units, and PDM summary attributes (`part_number`, `revision`, `state`, `project`) from TopSolid XML manifests/property files (`roxmltree` with DTD disabled and node limits), UTF-8 / UTF-16LE key-value records, and OLE2 `\x05SummaryInformation` / `\x05DocumentSummaryInformation` streams.
2. Scans container members, CFB streams, and binary stream bodies linearly under `WorkBudget` for embedded Parasolid transmit boundaries:
   - Text transmit banners (`**ABCDEFGHIJKLMNOPQRSTUVWXYZ**` / `**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz...` through `**END_OF_DATA**`)
   - Binary transmit headers (`PS\0\0` / `\0\0SP` verified by `TRANSMIT FILE` or `SCH_` lookahead)
   - Standalone Parasolid schema tokens (`SCH_<digits>_<digits>`)
3. Reports discovered payload offsets, byte sizes, kinds, and schemas in `ContainerSummary` entries/notes and `SourceMeta` (`topsolid.parasolid_*`), and emits explicit typed `topsolid/*` losses (`topsolid/feature-tree.decode-pending`, `topsolid/brep.decode-pending`, `topsolid/parasolid.decode-pending`, `topsolid/assembly-constraints.decode-pending`, `topsolid/pdm-properties.decode-pending`, `topsolid/preview.decode-pending`, `topsolid/container.noncanonical`, `topsolid/manifest.unreadable`, `topsolid/metadata.unreadable`, `topsolid/scan.capped`).
