<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# ASCON KOMPAS-3D `.m3d`, `.a3d`, and `.cdw` format specification

## 1. Scope and clean-room posture

ASCON KOMPAS-3D native part (`.m3d`), assembly (`.a3d`), and 2D drawing (`.cdw`) files are proprietary CAD containers backed by the C3D geometric modeling kernel. This document records only container generations, XML/OLE2 metadata structures, stream classifications, and cross-format disambiguation rules established from publicly available container descriptions. Unverified internal binary schemas (C3D B-rep serialization, parametric feature trees, sketches, and 2D drawing vector entities) are tracked in [`kompas-open-items.md`](kompas-open-items.md).

`kompas/container.noncanonical` carries strict floor Warning (CADIR §3.2): a recovered container deviation is malformed input.

## 2. Container generations

KOMPAS-3D uses two physical container generations across `.m3d`, `.a3d`, and `.cdw` documents:

### 2.1 Modern KOMPAS-3D v17+ ZIP package (`ContainerKind::Zip`)

Starting with KOMPAS-3D v17, native `.m3d`, `.a3d`, and `.cdw` files are standard ZIP archives (`PK\x03\x04` ... `PK\x05\x06`) containing XML manifests alongside binary geometry, drawing, and preview streams:

- **`MetaInfo` (or `MetaInfo.xml`):** Root-level XML document carrying document-level metadata (KOMPAS version, application string, document kind/type, timestamps, units, title/designation, sheet declarations, and drawing source-model references). May be UTF-8 (with optional BOM) or UTF-16LE/BE with BOM.
- **`MetaProductInfo` (or `MetaProductInfo.xml`):** Root-level XML document exclusive to KOMPAS-3D describing product structure and physical properties (title/name, designation/marking, author, organization, material, mass, density, volume, surface area, and external assembly component references).
- **3D model and C3D streams (`Model`, `C3D`, `*.c3d`, `Part`, `Assembly`):** Opaque binary streams holding C3D geometric kernel B-rep solids (`C3D` / `Math3D` / `MbSolid` / `MbModel`), parametric history, and 3D sketches.
- **2D drawing streams (`Graphic`, `Drawing`, `Sheets`, `Sheet*`, `Stamp`):** Opaque binary streams holding 2D sheet layouts, GOST title blocks (stamps), projected views, dimensions, and annotations.
- **Preview streams (`Preview`, `Preview.png`, `Preview.bmp`, `Preview.jpg`):** Embedded document thumbnail images.

ZIP package disambiguation explicitly rejects DWF/DWFx (`manifest.xml`, `com.autodesk.dwf.*`, `dwf/`, `*.w2d`, `*.w3d`), 3DXML (`Manifest.xml`, `*.3dxml`, `*.3drep`), F3D (`FusionAssetName*`, `Breps.BlobParts*`), FCStd (`Document.xml`, `GuiDocument.xml`), SCDOC (`SpaceClaim/document.xml`), Shapr3D (`*.x_b`), PVZ (`*.pvs`, `*.ol`), OOXML (`[Content_Types].xml`, `_rels/.rels`, `word/`, `xl/`, `ppt/`), 3MF (`3D/3dmodel.model`), STEPZ/IFCZip, and generic ZIP archives.

### 2.2 Legacy KOMPAS-3D OLE2 CFBF container (`ContainerKind::Cfb`)

Pre-v17 KOMPAS-3D `.m3d`, `.a3d`, and `.cdw` files use Microsoft Compound File Binary (OLE2) containers (`\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1`) holding KOMPAS-specific root streams (`FileHeader`, `MetaInfo`, `MetaProductInfo`, `Kompas*`, `Model`, `Part`, `Assembly`, `Drawing`, `Graphic`, `C3D`, `Stamp`, `Sheets`) together with standard OLE2 `\x05SummaryInformation` and `\x05DocumentSummaryInformation` property sets.

OLE2 disambiguation explicitly rejects SolidWorks (`SwXmlContents`, `Contents/SwHeader`, `Header2`, `Config-0`), Inventor (`RSeStorage`, `RSeDb`, `Design Tracking Properties`), Alibre (`SAB_DATA`, `STEP_DATA`, `CONSTITUENTS`), IronCAD (`Brep Data`, `Document Data`, `Shared Objects`, `ICDrawing`, `DrawingDocument`), Solid Edge (`JSitesList`, `PSMroots`), Revit (`BasicFileInfo`, `RevitPreview4.0`, `TransmissionData`), Navisworks (`LcUStream`, `NavisWorks`, `NwdDocument`, `NwcCache`), DGN v8 (`Dgn~H`), Microsoft Office (`WordDocument`, `Workbook`, `PowerPoint Document`, `VisioDocument`), and generic OLE2 containers lacking KOMPAS markers.

## 3. Dialect classification

- **`kompas:m3d-zip`:** Modern KOMPAS-3D v17+ ZIP part container (`.m3d`).
- **`kompas:a3d-zip`:** Modern KOMPAS-3D v17+ ZIP assembly container (`.a3d`).
- **`kompas:cdw-zip`:** Modern KOMPAS-3D v17+ ZIP 2D drawing container (`.cdw`).
- **`kompas:ole2`:** Legacy KOMPAS-3D OLE2 Compound File Binary container (`.m3d`, `.a3d`, or `.cdw`, with inferred document kind recorded in declared dialect metadata and `kompas.document_kind`).
- **`kompas:unknown`:** Refused. Inputs matching neither a KOMPAS-3D v17+ ZIP package nor a KOMPAS-3D OLE2 container yield `Confidence::No` on detection and `CodecError::WrongFormat` on open/decode.

## 4. Extracted metadata, CADIR projection, and typed losses

`cadmpeg-codec-kompas` decodes XML `MetaInfo`/`MetaProductInfo` manifests and OLE2 property/header streams into validated CADIR v11:

- **`SourceMeta` attributes (`kompas.*`):** container kind, document kind, KOMPAS version, application, title/name, designation/marking, author, organization, material, mass, density, volume, area, units, comments, timestamps, stream counts, probed C3D markers, sheet names, and external document reference paths.
- **External assembly and drawing references:** Each referenced `.m3d`, `.a3d`, or `.cdw` file declared in assembly components or drawing source-model links is emitted as an external CADIR `ProductDefinition` (`Storage::External(ExternalDocument::path(...))`) alongside a root `ProductDefinition`.
- **Drawing sheet records:** Named sheets declared in `.cdw` drawings emit stub `Drawing` (`Sheet` + `DrawingSet`) records with `Unstated::Members`.
- **Typed `kompas/*` losses:**
  - `kompas/c3d-geometry.decode-pending`: opaque C3D B-rep solids and surfaces.
  - `kompas/feature-tree.decode-pending`: parametric feature tree, operations, and assembly mates/constraints.
  - `kompas/sketches.decode-pending`: 2D/3D sketches and constraints.
  - `kompas/drawing-views.decode-pending`: 2D drawing sheets, projected views, and vector geometry.
  - `kompas/drawing-annotations.decode-pending`: dimensions, tolerances, GOST title blocks (stamps), and annotations.
  - `kompas/references.external-unresolved`: external referenced `.m3d`/`.a3d`/`.cdw` files not opened in single-file decode.
  - `kompas/preview.decode-pending`: embedded preview images not transferred.
  - `kompas/container.noncanonical`, `kompas/manifest.unreadable`, `kompas/metadata.unreadable`, `kompas/scan.capped`: non-fatal container/metadata/bound diagnostics. A stream that the decoder reads and that does not give its bytes is a given-up part: `source.record-unreadable` states its cause and digest, and its damaged chain is not reported a second time.
