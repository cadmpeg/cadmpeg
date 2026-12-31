<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk DWF and DWFx `.dwf` and `.dwfx` format specification

## 1. Container generations

Autodesk Design Web Format uses three container forms across `.dwf` and `.dwfx` files:

1. **Legacy DWF stream (`dwf:legacy`):** a sequential Whip! ASCII and binary opcode stream that opens with a 12-byte ASCII header `(DWF VMM.mm)` where major version `MM < 6` (versions `00.20` through `00.55`).
2. **DWF v6 ZIP package (`dwf:v6`):** a ZIP archive (Stored or Deflate entries) optionally preceded by a 12-byte ASCII header `(DWF V06.xx)`. The archive carries a root-level `manifest.xml` (`<dwf:Manifest>`) and per-section directories (`com.autodesk.dwf.<interface>_<guid>/`) holding `descriptor.xml`, `.w2d`, `.w3d`, object-definition XML, and thumbnail members.
3. **DWFx OPC/XPS ZIP package (`dwf:dwfx`):** an Open Packaging Conventions (OPC) ZIP archive containing `[Content_Types].xml`, `_rels/.rels`, XPS fixed-document parts (`FixedDocumentSequence.fdseq`, `*.fdoc`, `*.fpage`), optional `docProps/core.xml`, and a `dwf/` package subtree (`dwf/documents/<guid>/manifest.xml`, `documentSequence.ds`, section `descriptor.xml`, `.w2d`, and `.w3d` streams).

## 2. 12-byte version header

The leading 12-byte ASCII header has fixed form `(DWF VMM.mm)`:

- Bytes `0..6`: literal `(DWF V`.
- Bytes `6..8`: two ASCII decimal digits `MM` (major version).
- Byte `8`: literal `.`.
- Bytes `9..11`: two ASCII decimal digits `mm` (minor version).
- Byte `11`: literal `)`.

When `MM < 6`, the remainder of the file is a legacy Whip! stream containing ASCII parenthesized opcodes (`(Author '...')`, `(Title '...')`, `(Units ...)`, `(EndOfDWF)`), binary opcodes, and optional `(ZLIB ...)` compressed streams. When `MM >= 6`, a ZIP archive begins immediately at byte offset `12`.

## 3. `manifest.xml`

`manifest.xml` is a UTF-8 XML document rooted at `<dwf:Manifest version="..." objectId="...">`. Top-level child elements include:

- `<dwf:Interfaces>`: lists `<dwf:Interface name="..." href="..." objectId="..."/>` declarations.
- `<dwf:Properties>`: lists `<dwf:Property name="..." value="..." category="..."/>` document metadata.
- `<dwf:Sections>`: lists `<dwf:Section type="..." name="..." title="..." version="..." plotOrder="...">` entries. Standard section types include `com.autodesk.dwf.ePlot` (2D sheets), `com.autodesk.dwf.eModel` (3D models), `com.autodesk.dwf.ePlotGlobal`, `com.autodesk.dwf.eModelGlobal`, `com.autodesk.dwf.Data`, and `com.autodesk.dwf.Signatures`.
- `<dwf:Toc>` inside each `<dwf:Section>`: lists `<dwf:Resource role="..." mime="..." href="..." title="..." objectId="..." size="..."/>` entries referencing the section `descriptor.xml` (`role="descriptor"`), 2D graphics (`role="2d graphics"`, `mime="application/x-w2d"`), 3D graphics (`role="3d graphics"`, `mime="application/x-w3d"`), thumbnails (`role="thumbnail"`), and object-definition XML (`role="object definition"`).

Archive member paths inside `href` attributes may use either `/` or `\` separators and resolve case-insensitively on ASCII names.

## 4. Section `descriptor.xml`

Each section directory contains a UTF-8 XML `descriptor.xml` rooted at `<ePlot:Section>`, `<eModel:Section>`, `<ePlotGlobal:Section>`, `<eModelGlobal:Section>`, or `<dwf:Section>`. Child elements include:

- `<Properties>`: `<Property name="..." value="..."/>` section metadata (`author`, `title`, `creator`, `created`, `modified`, `sourceProductName`, `sourceProductVersion`, `units`).
- `<ePlot:Paper units="..." width="..." height="..."/>`: paper dimensions and coordinate units for 2D ePlot sheets.
- `<eModel:Units>` / `<eModel:Space>`: 3D coordinate unit declarations for eModel sections.
- `<Resources>`: lists `<GraphicResource>`, `<ImageResource>`, and `<Resource>` entries declaring `role`, `mime`, `href`, and `extents`.

## 5. DWFx OPC packaging

A DWFx package conforms to Open Packaging Conventions (OPC) and XPS packaging:

- `[Content_Types].xml`: declares XPS content types (`application/vnd.ms-package.xps-fixeddocumentsequence+xml`, `application/vnd.ms-package.xps-fixeddocument+xml`, `application/vnd.ms-package.xps-fixedpage+xml`) and DWF content types (`application/x-w2d`, `application/x-w3d`, `application/vnd.autodesk.dwf...`).
- `_rels/.rels`: declares package relationships linking XPS (`http://schemas.microsoft.com/xps/2005/06/fixedrepresentation`), DWFx (`http://schemas.autodesk.com/dwfx/2007/relationships/documentsequence`), and OPC core properties (`http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties`).
- `docProps/core.xml`: Dublin Core metadata (`<dc:title>`, `<dc:creator>`, `<dc:subject>`, `<dc:description>`, `<dcterms:created>`, `<dcterms:modified>`).
- `dwf/documents/<guid>/manifest.xml` and `sections/<section>/descriptor.xml`: follow the same XML vocabulary as DWF v6.

## 6. Geometry streams (`.w2d`, `.w3d`, and XPS)

- **W2D (`.w2d`) and legacy DWF (`dwf:legacy`):** 2D vector drawing stream opening with `(W2D VMM.mm)` or `(DWF VMM.mm)` followed by Whip! parenthesized ASCII opcodes (`Units`, `Color`, `LineWeight`, `Layer`, `Node`, `Line`, `Polyline`, `Polygon`, `Circle`, `Ellipse`, `Text`), bounded `(ZLIB ...)` / `(LZ ...)` compressed payloads, single-byte binary opcodes (`0x0B`, `0x0C`, `0x0E`, `0x10`, `0x12`, `0x17`, `0x18`, `0x43`, `0x4C`, `0x4F`, `0x50`, `0x63`, `0x90`, `0xD0` with running relative origin tracking and `u8 == 0 -> u16` extended counts), and extended binary `{size_u32_le opcode_u16_le payload ... '}'` opcodes (`SetColorRGBA`, `SetOrigin`, `SetLayer`, `SetUnits`, `SetObjectNode`, `DrawLine32R`, `DrawPolyline32R`, `DrawPolygon32R`, `DrawCircle32R`, `DrawEllipse32R`, `DrawContourSet32R`, `DrawPolytriangle32R`, `DrawText`). Contour sets with interior holes lower to planar `BodyKind::Sheet` faces with classified outer and inner loops; polytriangles lower to XY `Tessellation` meshes. Unrecognized binary or extended-binary opcodes emit `dwf/w2d.decode-pending`. Decoded integer Whip! angles use `0..65536` mapping to `0..2π`; floating-point angle tokens represent radians directly. When `(Units ...)` is absent in a `.w2d` stream, `<ePlot:Paper units="..."/>` supplies the scale factor into millimeters.
- **W3D (`.w3d`):** 3D scene and tessellation stream encoded in HOOPS Stream Format (HSF), opening with the comment line `;; HSF V<major>.<minor>`. Decoded opcodes include comments (`;`), file info (`I`), segment open/close (`(` / `)`), modelling matrix (`%`), RGB color (`~`), user index/value (`U`), visibility (`V`), segment include (`Y` -> `Occurrence`), camera (`K` -> `SavedView`), shells (`S` with raw `f32` or uniform bbox-quantized `compression == 1` vertices, unit-normalized per-vertex normals, and per-vertex/per-face colors), grid meshes (`m`), wireframe/conic primitives (`L`, `P`, `C`, `A`, `E`), planar polygons (`G` -> `BodyKind::Sheet`), markers (`M` -> `PointCloud`), analytic cylinders (`c` -> exact `CylinderSurface` solid/sheet), analytic spheres (`s` -> exact `SphereSurface` solid), and clean EOF terminator (`Z`). Coordinates and modelling-matrix translations scale by `<eModel:Units>` into millimeters. Edgebreaker-connected shells and unsupported HSF opcodes emit `dwf/w3d.decode-pending`.
- **XPS fixed pages (`*.fdseq`, `*.fdoc`, `*.fpage`):** 2D XAML vector page markup used by DWFx ePlot representations. `FixedDocumentSequence.fdseq` orders `FixedDocument.fdoc` parts, which order `FixedPage` (`*.fpage`) parts. Coordinates convert from 96-DPI device-independent pixels (`25.4 / 96.0` mm/px) into right-handed Y-up millimeters using the page `Height` attribute. Supported elements include `<Canvas>` (with `RenderTransform` / `<Canvas.RenderTransform><MatrixTransform .../></Canvas.RenderTransform>`), `<Path>` (`Data` or `<Path.Data><PathGeometry Figures="..."/></Path.Data>`, `F0`/`F1`, `M`/`m`, `L`/`l`, `H`/`h`, `V`/`v`, `C`/`c`, `S`/`s`, `Q`/`q`, `T`/`t`, `A`/`a`, `Z`/`z`, solid hex/named `Stroke`/`Fill` colors and `<Path.Fill>`/`<Path.Stroke>` `<SolidColorBrush Color="..." Opacity="..."/>`, `<Path.RenderTransform><MatrixTransform .../></Path.RenderTransform>`), and `<Glyphs>` (`UnicodeString`, `OriginX`, `OriginY`, `FontRenderingEmSize`, inline or `<Glyphs.Fill>` `<SolidColorBrush>`). Gradient/image brushes, `<OpacityMask>`, and clipping paths emit `dwf/xps.decode-pending`.

## 7. Object data and thumbnail assets

- **Object data (`objectDefinition.xml`, `content.xml`, `contentdefinition.xml`, `presentation.xml`):** Structured property tables (`<Properties>/<Property>`), `<PropertySets>/<PropertySet>`, `<Objects>/<Object id="..." children="..." properties="...">`, and `<Instances>/<Instance id="..." object="..." node="...">` lower to CADIR `ProductDefinition`, `Occurrence`, and `SourceAttribute` records. Numeric/string node identifiers (`dwf.node`) and object labels bind directly to `.w3d` segments tagged via `U` (`TKE_User_Index` / `TKE_User_Value`) or matching segment names, and to `.w2d` geometry tagged via `(Node <id>)` or extended-binary `SetObjectNode`, attaching geometry and segment transforms directly without creating duplicate unlinked occurrences. Unrecognized roots or child sections emit `dwf/object-data.decode-pending`.
- **Thumbnails (`role="thumbnail"`):** PNG and JPEG archive members validated against `PNG_MAGIC` and `JPEG_MAGIC` within bounded size limits embed directly in `ir.model.assets`. Unsupported formats or corrupt headers emit `dwf/thumbnail.decode-pending`.
