<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# DWF open items

### DWF-01. W3D HOOPS Stream Format opcode subset and scene-graph transforms

**Question.** Which compressed/quantized HSF opcode subset, vertex quantization modes, and attribute conventions appear inside DWF v6 and DWFx `.w3d` streams, and how do `<eModel:Section>` unit declarations scale W3D world coordinates into meters?

**Known.** Embedded `.w3d` members open with `;; HSF V<major>.<minor>` and store a 3D scene graph and tessellated shell geometry alongside `<eModel:Section>` unit metadata in `descriptor.xml`. Uncompressed comments (`;`), file info (`I`), segment open/close (`(` / `)`), modelling matrices (`%`), RGB colors (`~`), face-list shells (`S`), and EOF termination (`Z`) now decode into neutral `Tessellation`, `Occurrence`, and `Appearance` records scaled by `<eModel:Units>`.

**Need.** Export a unit cube and a two-part translated assembly in millimeter and inch sessions as both DWF v6 and DWFx, then compare quantized point modes, Edgebreaker connectivity, normal/attribute payloads, and `<eModel:Section>` unit fields against the known corner coordinates.

### DWF-02. W2D Whip! binary opcode decoding

**Question.** What exact binary opcode tags, coordinate delta encodings, and multi-stream `(ZLIB ...)` framing boundaries govern binary 2D `.w2d` streams and legacy `(DWF V00.xx)` files?

**Known.** Parenthesized ASCII opcodes (`Units`, `Color`, `LineWeight`, `Layer`, `Line`, `Polyline`, `Polygon`, `Circle`, `Ellipse`, `Text`) and bounded `(ZLIB ...)` / `(LZ ...)` streams now decode into neutral planar `Sketch`, wire `Body`, `PresentationLayer`, and `Appearance` records scaled by `(Units ...)` or `<ePlot:Paper>`. Extended binary `{...}` and single-byte binary opcodes still trigger `dwf/w2d.decode-pending`.

**Need.** Publish a 2D drawing containing one line segment, one circle, one polyline, and one text annotation using binary Whip! encoding in legacy DWF and DWF v6 ePlot modes, then map the binary primitive tags and delta coordinate encodings.

### DWF-03. DWFx XPS FixedPage brush and overlay alignment

**Question.** How do non-solid XPS brushes, `<OpacityMask>`, clipping paths, and `<FixedPage>` layouts correlate with `dwf/documents/<guid>/sections/*/descriptor.xml`?

**Known.** DWFx packages order `*.fpage` parts from `FixedDocumentSequence.fdseq` and `FixedDocument.fdoc`, and `<Canvas>`, `<Path>` (full Path Mini-Language with solid hex/named colors), and `<Glyphs>` now decode from 96-DPI top-down coordinates into right-handed Y-up millimeters. Unsupported brushes, `<OpacityMask>`, and unknown visual elements still trigger `dwf/xps.decode-pending`.

**Need.** Publish a single dimensioned 2D sheet with gradient/image brushes and clipping regions as DWFx and verify alignment against the `<ePlot:Paper>` declaration in `descriptor.xml`.

### DWF-04. Object-definition and content-presentation node bindings

**Question.** How do `objectDefinition.xml`, `content.xml`, and `presentation.xml` node identifiers bind directly to `.w3d` HSF segment user-data opcodes and `.w2d` graphics nodes?

**Known.** `objectDefinition.xml` and `content.xml` property tables, `<PropertySets>`, `<Objects>` hierarchies, and `<Instances>` now lower into CADIR `ProductDefinition`, `Occurrence`, and `SourceAttribute` records (with `dwf.node` recorded on instances). Direct binding to `.w3d` user-index/user-data opcodes and `.w2d` node IDs remains unmapped.

**Need.** Export a two-part assembly with distinct part names and custom properties as DWF v6 and DWFx, then match the `dwf.node` identifiers against the segment user-data opcodes in `.w3d`.
