<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# DWF open items

### DWF-01. W3D HOOPS Stream Format opcode subset and scene-graph transforms

**Question.** Which HSF opcode subset, vertex quantization modes, and segment-matrix conventions appear inside DWF v6 and DWFx `.w3d` streams, and how do `<eModel:Section>` unit declarations scale W3D world coordinates into meters?

**Known.** Embedded `.w3d` members open with `;; HSF V<major>.<minor>` and store a 3D scene graph and tessellated shell geometry alongside `<eModel:Section>` unit metadata in `descriptor.xml`.

**Need.** Export a unit cube and a two-part translated assembly in millimeter and inch sessions as both DWF v6 and DWFx, then compare the `.w3d` HSF opcode stream, segment transform matrices, and `<eModel:Section>` unit fields against the known corner coordinates.

### DWF-02. W2D Whip! binary and ZLIB-compressed 2D opcode decoding

**Question.** What exact binary opcode tags, coordinate delta encodings, and `(ZLIB ...)` framing boundaries govern 2D `.w2d` streams and legacy `(DWF V00.xx)` files?

**Known.** Legacy DWF files and embedded `.w2d` members open with `(DWF VMM.mm)` or `(W2D VMM.mm)` followed by parenthesized ASCII opcodes, extended binary `{...}` opcodes, single-byte binary opcodes, and optional `(ZLIB ...)` compressed payload streams.

**Need.** Publish a 2D drawing containing one line segment, one circle, one polyline, and one text annotation in legacy DWF and DWF v6 ePlot modes, then map the coordinate transform (`(Units ...)`, `(Viewport ...)`) and binary primitive encodings.

### DWF-03. DWFx XPS FixedPage coordinate mapping and ePlot overlay alignment

**Question.** How do DWFx `FixedDocumentSequence.fdseq`, `FixedDocument.fdoc`, and `FixedPage` (`*.fpage`) canvas dimensions (`Width`, `Height`, `RenderTransform`) map to physical paper coordinates and correlate with `dwf/documents/<guid>/sections/*/descriptor.xml`?

**Known.** DWFx packages store 2D sheet graphics in XPS `*.fpage` XAML parts referenced from `FixedDocumentSequence.fdseq` alongside DWF section descriptors under `dwf/documents/`.

**Need.** Publish a single dimensioned 2D sheet with known millimeter paper dimensions as DWFx and compare the `<FixedPage Width Height>` and `<Path Data>` coordinates against the `<ePlot:Paper>` declaration in `descriptor.xml`.

### DWF-04. Object-definition and content-presentation XML property bindings

**Question.** How do `objectDefinition.xml`, `content.xml`, and `presentation.xml` node identifiers bind BIM/CAD properties and instance hierarchies to `.w3d` HSF segments and `.w2d` graphics nodes?

**Known.** DWF v6 and DWFx sections declare `role="object definition"`, `role="content definition"`, and `role="content presentation"` XML resources in `manifest.xml` and `descriptor.xml`.

**Need.** Export a two-part assembly with distinct part names and custom properties as DWF v6 and DWFx, then match the object IDs in `objectDefinition.xml` and `content.xml` against the segment user-data opcodes in `.w3d`.
