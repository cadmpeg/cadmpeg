<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Kubotek KeyCreator / CADKEY `.ckd` format specification

## 1. Scope and clean-room posture

Kubotek KeyCreator (and its CADKEY predecessor) native `.ckd` files are proprietary direct-modeling CAD documents without a Kubotek-published byte-level specification. This document records only container framing, OLE2 Compound File Binary (CFBF) storage conventions, standard OLE2 property-set metadata, and embedded Spatial ACIS SAT/SAB header signatures established from publicly available format descriptions and synthetic test fixtures. Unresolved internal entity-table, level, layout, and drafting schemas are tracked in [`ckd-open-items.md`](ckd-open-items.md).

`ckd/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Container framing

### 2.1 OLE2 Compound File Binary container (`ckd:cfb`, `ContainerKind::Cfb`)

KeyCreator / CADKEY `.ckd` files commonly use Microsoft OLE2 Compound File Binary Format (CFBF, leading 8-byte magic `D0 CF 11 E0 A1 B1 1A E1`) to organize model streams alongside standard OLE2 property sets:

- **Tier-1 exclusive directory markers:** Storage or stream names (or storage prefixes) explicitly identifying KeyCreator / CADKEY (`CADKEY`, `KeyCreator`, `Kubotek`, `CKD`, `CKDHeader`, `CKDData`, `CKDModel`, `CKDPart`, `CADKEYData`, `CADKEYPart`, `KeyCreatorData`, `KeyCreatorPart`, `KubotekData`).
- **Tier-2 companion CAD streams:** Streams such as `PartData`, `ModelData`, `ACIS`, `ACISData`, `AcisBodies`, `EntityTable`, `LevelTable`, `LayoutData`, and `NotesData`, accepted only when corroborated by a Tier-1 directory marker or by `\x05SummaryInformation` / `\x05DocumentSummaryInformation` `CreatingApplication` / `Company` metadata naming `KeyCreator`, `CADKEY`, or `Kubotek`.
- **Strict disambiguation:** Any CFB container carrying foreign CAD or Microsoft Office directory signatures or root CLSIDs (`SolidWorks`, `Inventor`, `Alibre`, `IronCAD`, `Solid Edge`, `Revit`, `Navisworks`, `MicroStation DGN v8`, legacy `NX`, `Word`, `Excel`, `PowerPoint`, `Visio`, or generic uncorroborated OLE2 containers) is rejected with `Confidence::No` and `CodecError::WrongFormat`.

### 2.2 Explicit native binary `.ckd` header (`ckd:binary`, `ContainerKind::Stream`)

Non-CFB binary `.ckd` streams opening at byte offset `0` with an explicit, structured KeyCreator / CADKEY framing header are classified under `ckd:binary`:

- `KeyCreator` / `KEYCREATOR` or `CADKEY` followed by a structured separator (` `, `-`, `_`, `:`, `/`, or `\0`), an explicit `CKD` / `PART` / `PRT` tag or leading version token (`V<major>.<minor>`, `<major>.<minor>`, or 4-digit year), and an explicit `\n`, `\r\n`, or `\0` header terminator.
- `Kubotek` / `KUBOTEK` followed by `KeyCreator` / `CADKEY` / `CKD` and an explicit `CKD` tag or version token and terminator.
- `CKD\0` followed within the first 64 bytes by an explicit `KeyCreator`, `KEYCREATOR`, `Kubotek`, or `CADKEY` vendor marker.

Plain English prose starting with `CADKEY`, `KeyCreator`, or `Kubotek` without structured framing tokens and terminators, as well as ZIP archives, bare ACIS SAT/SAB streams, DWG, STEP, and unrelated binary inputs, are rejected (`ckd:unknown` is `detect-unreachable` / refused).

## 3. Metadata and units extraction

- **OLE2 property sets:** `\x05SummaryInformation` (`F29F85E0-4FF9-1068-AB91-08002B27B3D9`) and `\x05DocumentSummaryInformation` (`D5CDD502-2E9C-101B-9397-08002B2CF9AE` + user-defined section `D5CDD505-2E9C-101B-9397-08002B2CF9AE`) are read through `cadmpeg-container::property_set` to extract `title`, `subject`, `author`, `last_author`, `keywords`, `comments`, `revision`, `application`, `application_version`, `company`, and `units` (when declared in user properties). Corrupt property sets emit `ckd/metadata.unreadable`.
- **Header/stream key-value records:** Bounded ASCII/UTF-8 and UTF-16LE key-value metadata pairs (`Title`, `Author`, `Application`, `Version`, `Units`, `Revision`, etc.) are extracted from non-property streams and binary `.ckd` bodies.
- **Units normalization:** Explicit linear unit names normalize to canonical tokens (`mm`, `cm`, `m`, `in`, `ft`, `um`). When document metadata omits units but a probed text ACIS SAT header declares a standard units-per-mm scale (`1`, `10`, `25.4`, `1000`), that canonical unit is recorded on `SourceMeta`.

## 4. Embedded ACIS SAT / SAB segment probing

KeyCreator historically uses Spatial ACIS as its solid-modeling kernel. `cadmpeg-codec-ckd` linearly scans bounded CFB stream payloads and binary `.ckd` bodies under `WorkBudget` for:

- **Binary SAB segments:** `ACIS BinaryFile` and `ASM BinaryFile` magic followed by the four little-endian `u32` header words (`save_format_version`, record count, entity count, flags) up to `End-of-ACIS-data` / `End-of-ASM-data` or stream end.
- **Text SAT segments:** Valid four-integer ACIS header line 1 (`100 <= version <= 100000`), length-prefixed line 2 product header, and three-float line 3 (`units_per_mm`, `resabs`, `resnor`) up to `End-of-ACIS-data` / `End-of-ASM-data` or boundary.

Each probed segment is reported in `ContainerSummary` (`acis/NNN-sab`, `acis/NNN-asm-sab`, `acis/NNN-sat`) and `SourceMeta` (`ckd.acis_segment_count`, `ckd.acis_segments`, and indexed `ckd.acis.<n>.{stream,offset,size,kind,version}` attributes). Full ACIS B-rep body lowering is not yet performed at L0 and is reported explicitly via `ckd/acis-brep.decode-pending`.

## 5. Typed L0 transfer losses

At L0 (`DecodeDepth::Design` / `Geometry`), `cadmpeg-codec-ckd` emits explicit `ckd/*` loss notes for untransferred content:

- `ckd/entity-tables.decode-pending` — opaque KeyCreator / CADKEY entity tables and wireframe records.
- `ckd/acis-brep.decode-pending` — embedded ACIS SAT/SAB B-rep solid bodies not lowered into neutral geometry.
- `ckd/layers.decode-pending` — CADKEY / KeyCreator level and layer tables and visibility state.
- `ckd/layouts.decode-pending` — 2D drawing layouts, detail views, and paper-space sheets.
- `ckd/notes.decode-pending` — 2D/3D notes, dimensions, and drafting annotations.
- `ckd/container.noncanonical`, `ckd/header.unreadable`, `ckd/metadata.unreadable`, and `ckd/scan.capped` for container/stream/budget faults. A stream that the decoder reads and that does not give its bytes is a given-up part: `source.record-unreadable` states its cause and digest, and its damaged chain is not reported a second time.
