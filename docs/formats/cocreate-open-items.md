<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Creo Elements/Direct (CoCreate) open items

### COCREATE-01. Binary SolidDesigner B-rep topology and surface/curve encoding

**Question.** What exact binary record framing, entity tag tables, and analytic/NURBS surface encodings store SolidDesigner B-rep shells, faces, loops, edges, and vertices inside `.pkg` and `.sdpc` payloads?

**Known.** Package and part-content containers wrap opaque binary B-rep sections behind ASCII/Lisp package headers (plain, GZIP, Unix `compress` LZW, or ZIP-wrapped).

**Need.** Author a unit cube and a cylindrical boss part in Creo Elements/Direct Modeling, save as uncompressed and compressed `.pkg` and `.sdpc`, and diff the binary payload records against the known face, edge, and vertex coordinates.

### COCREATE-02. Assembly positioning relations and rigid/affine transform layout

**Question.** How are shared-part instance transforms, 3D alignment/mate relations, and multi-level subassembly overrides encoded in `.sdac` and `.bdl` binary sections?

**Known.** Assembly content (`.sdac`) and bundle (`.bdl`) files store hierarchy and positioning records alongside part references and optional ASCII/Lisp header directories.

**Need.** Author a two-part assembly with a known millimeter translation and 90-degree rotation plus a coaxial mate relation, export as `.sdac`, `.pkg`, and `.bdl`, and verify the transform matrix row/column order and unit scaling.

### COCREATE-03. Direct-modeling, workplane, and feature record schemas

**Question.** How are Creo Elements/Direct workplanes, 2D profiles, blends/chamfers, sheet-metal attributes, and machining/direct-modeling records framed in `.pkg` and `.sdpc` streams?

**Known.** Direct-modeling metadata and workplane/feature markers appear in package streams and currently emit `cocreate/feature-direct-modeling.decode-pending`.

**Need.** Author a part with one named workplane, one rectangular profile, and one constant-radius blend, then compare `.pkg` and `.sdpc` dumps before and after adding the blend.

### COCREATE-04. Embedded `.mi` 2D drawing/annotation members and preview thumbnails

**Question.** How do `.bdl` bundles bind `.mi` 2D drafting sheets and preview thumbnails to 3D `.sdpc`/`.sdac` model members, and what coordinate/unit framing governs embedded `.mi` sheets?

**Known.** Bundles may carry `.mi` drawing members and raster preview thumbnails alongside 3D package/content members.

**Need.** Save a single part with an associated 2D annotation sheet into a `.bdl` bundle and inspect the member naming, cross-reference keys, and `.mi` header units.
