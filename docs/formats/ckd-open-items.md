<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# KeyCreator / CADKEY open items

### CKD-01. Exact CFB stream directory and native binary framing across KeyCreator and CADKEY releases

**Question.** What exact OLE2 storage/stream names, root CLSIDs, and binary file header record layouts appear in real `.ckd` files across CADKEY 99 / 19 / 21 and Kubotek KeyCreator 4 through KeyCreator 2024+?

**Known.** Public KeyCreator documentation describes `.ckd` as a single-file container combining native wireframe/drafting entities, levels, layouts, notes, and Spatial ACIS solid bodies, with OLE2 compound storage and `SummaryInformation` properties on Windows releases.

**Need.** Author minimal controlled `.ckd` files (an empty part, a single wireframe line, and a single unit cube) in KeyCreator / CADKEY and inventory the exact CFB directory tree, root CLSID, and header byte offsets.

### CKD-02. Embedded ACIS B-rep framing, body transforms, and `cadmpeg-asm` lowering

**Question.** How are embedded ACIS SAT/SAB streams framed (compression, chunking, length prefixes, per-body headers) and linked to KeyCreator part-level coordinate transforms, level assignments, and colors?

**Known.** KeyCreator embeds Spatial ACIS solid/sheet bodies inside `.ckd` containers. Linear header probing locates uncompressed `ACIS BinaryFile` / `ASM BinaryFile` and text SAT payloads, but compressed or split ACIS chunks and per-body placement transforms are unverified.

**Need.** Author a two-cube `.ckd` part (one cube at the origin, one translated by a known offset in millimeters and inches) and diff the bytes surrounding the embedded ACIS body records to determine framing, compression, and transform bindings for L1–L3 lowering via `cadmpeg-asm`.

### CKD-03. Native KeyCreator / CADKEY entity tables and wireframe geometry

**Question.** What binary record tags, entity IDs, and floating-point coordinate encodings store native CADKEY / KeyCreator wireframe entities (points, lines, arcs, splines, polylines, construction geometry) outside ACIS bodies?

**Known.** `.ckd` files support pure wireframe and hybrid wireframe+solid models in addition to ACIS B-rep solids.

**Need.** Author single-entity `.ckd` fixtures (point, line, circular arc, NURBS curve) with known coordinates and map the entity-table header, record framing, and coordinate encoding.

### CKD-04. Levels/layers, 2D layouts, detail views, and drafting notes

**Question.** How are CADKEY / KeyCreator level numbers and names, level visibility masks, 2D layout sheets, projected/section detail views, dimensions, and text notes serialized and linked to 3D model entities?

**Known.** KeyCreator stores numbered/named levels (layers), multi-sheet 2D layouts derived from the 3D model, and 2D/3D notes and dimensions within the same `.ckd` file.

**Need.** Author controlled `.ckd` files varying one level name/visibility flag, one 2D layout sheet with a projected view, and one note/dimension at a time, then map the level, layout, and annotation table records.
