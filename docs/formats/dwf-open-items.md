<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# DWF open items

### DWF-01. W3D HOOPS Stream Format opcode subset and scene-graph transforms

**Question.** Which compressed/quantized HSF opcode subset, vertex quantization modes, and attribute conventions appear inside DWF v6 and DWFx `.w3d` streams, and how do `<eModel:Section>` unit declarations scale W3D world coordinates into meters?

**Known.** Embedded `.w3d` members open with `;; HSF V<major>.<minor>` and store a 3D scene graph and tessellated/analytic geometry alongside `<eModel:Section>` unit metadata in `descriptor.xml`. Uncompressed comments (`;`), file info (`I`), segment open/close (`(` / `)`), modelling matrices (`%`), RGB colors (`~`), user index/value (`U`), visibility (`V`), segment includes (`Y`), cameras (`K` -> `SavedView`), face-list shells (`S` with raw or uniform bbox-quantized `compression == 1` vertices, vertex normals, and per-vertex/per-face colors), grid meshes (`m`), wireframe/conic curves (`L`, `P`, `C`, `A`, `E`), planar polygons (`G`), markers (`M` -> `PointCloud`), analytic cylinders (`c`), analytic spheres (`s`), and EOF termination (`Z`) now decode into neutral CADIR records scaled by `<eModel:Units>`. Edgebreaker-connected shells and unsupported HSF tags still trigger `dwf/w3d.decode-pending`.

**Need.** Export a unit cube and a two-part translated assembly in millimeter and inch sessions as both DWF v6 and DWFx, then compare quantized point modes, Edgebreaker connectivity, normal/attribute payloads, and `<eModel:Section>` unit fields against the known corner coordinates.

### DWF-02. W2D Whip! binary opcode decoding

**Question.** What exact binary opcode tags, coordinate delta encodings, and multi-stream `(ZLIB ...)` framing boundaries govern binary 2D `.w2d` streams and legacy `(DWF V00.xx)` files?

**Known.** Parenthesized ASCII opcodes (`Units`, `Color`, `LineWeight`, `Layer`, `Node`, `Line`, `Polyline`, `Polygon`, `Circle`, `Ellipse`, `Text`), bounded `(ZLIB ...)` / `(LZ ...)` streams, standard single-byte binary opcodes (`0x0B`, `0x0C`, `0x0E`, `0x10`, `0x12`, `0x17`, `0x18`, `0x43`, `0x4C`, `0x4F`, `0x50`, `0x63`, `0x90`, `0xD0` with running relative origin tracking), and extended binary `{size_u32_le opcode_u16_le ... '}'` opcodes (`SetColorRGBA`, `SetOrigin`, `SetLayer`, `SetUnits`, `SetObjectNode`, `DrawLine32R`, `DrawPolyline32R`, `DrawPolygon32R`, `DrawCircle32R`, `DrawEllipse32R`, `DrawContourSet32R`, `DrawPolytriangle32R`, `DrawText`) now decode into neutral planar `Sketch`, wire/sheet `Body`, XY `Tessellation`, `PresentationLayer`, and `Appearance` records scaled by `(Units ...)` or `<ePlot:Paper>`. Unrecognized binary or extended-binary opcodes still trigger `dwf/w2d.decode-pending`.

**Need.** Publish a 2D drawing containing one line segment, one circle, one polyline, and one text annotation using binary Whip! encoding in legacy DWF and DWF v6 ePlot modes, then map the binary primitive tags and delta coordinate encodings.

### DWF-03. DWFx XPS FixedPage brush and overlay alignment

**Question.** How do non-solid XPS brushes, `<OpacityMask>`, clipping paths, and `<FixedPage>` layouts correlate with `dwf/documents/<guid>/sections/*/descriptor.xml`?

**Known.** DWFx packages order `*.fpage` parts from `FixedDocumentSequence.fdseq` and `FixedDocument.fdoc`, and `<Canvas>`, `<Path>` (inline `Data` or `<Path.Data><PathGeometry Figures="..."/></Path.Data>`, full Path Mini-Language, solid hex/named colors, `<Path.Fill>`/`<Path.Stroke>` `<SolidColorBrush Color="..." Opacity="..."/>`, and `<Path.RenderTransform>`/`<Canvas.RenderTransform>` `<MatrixTransform>`), and `<Glyphs>` now decode from 96-DPI top-down coordinates into right-handed Y-up millimeters. Gradient/image brushes, `<OpacityMask>`, clipping paths, and unknown visual elements still trigger `dwf/xps.decode-pending`.

**Need.** Publish a single dimensioned 2D sheet with gradient/image brushes and clipping regions as DWFx and verify alignment against the `<ePlot:Paper>` declaration in `descriptor.xml`.

### DWF-04. Object-definition and content-presentation node bindings

**Question.** How do `objectDefinition.xml`, `content.xml`, and `presentation.xml` node identifiers bind directly to `.w3d` HSF segment user-data opcodes and `.w2d` graphics nodes?

**Known.** `objectDefinition.xml` and `content.xml` property tables, `<PropertySets>`, `<Objects>` hierarchies, and `<Instances>` now lower into CADIR `ProductDefinition`, `Occurrence`, and `SourceAttribute` records (with `dwf.node` recorded on instances). Numeric/string `dwf.node` IDs and object labels bind directly to `.w3d` segments tagged via `U` (`TKE_User_Index` / `TKE_User_Value`) or matching segment names, and to `.w2d` geometry tagged via `(Node <id>)` or extended-binary `SetObjectNode`. Other vendor-specific presentation mappings remain unmapped.

**Need.** Export a two-part assembly with distinct part names and custom properties as DWF v6 and DWFx, then match the `dwf.node` identifiers against the segment user-data opcodes in `.w3d`.
