<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# OpenUSD layers: Open Items

This document lists the parts of the OpenUSD layer encodings and schemas that we do not know. The specification `usd.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

This document uses ASD-STE100 Simplified Technical English. Attribute names and token values are technical names.

## 1. Schemas

### USD-01. Trim-loop region rule

**Question.** Which part of the `(u, v)` domain of a `NurbsPatch` do the trim loops keep: the inside of the loops or the outside, and, for loops whose orientation disagrees with their nesting depth, the region inside an odd number of loops or the region to the left of the curves?

**Known.** `usd.md` §14.1 gives the trim-curve encoding and the `RiTrimCurve` definition of the inside: the region that an odd winding rule and a curve orientation rule select together, which the curves "must" specify "consistently". The RenderMan attribute `trimcurve:sense` selects the region that a renderer draws, with this description (<https://web.archive.org/web/20210620060800/https://renderman.pixar.com/resources/RenderMan_20/attributes.html>):

> The sense of Trim Curves can now be reversed using an attribute. The sense can be set to either inside or outside. The default is inside. When the sense is set to outside, all portions of the surface inside the Trim Curve, those drawn in the default case, will not be drawn, and those portions outside the Trim Curve, those not drawn in the default case, will be drawn.

The UsdGeom `NurbsPatch` schema carries the trim loops in the attributes of §14.1. The decoder keeps the region inside an odd number of loops: a loop at an even nesting depth is the outer loop of a face, and a loop at an odd depth is an inner loop of the face of the loop that holds it. It charges `nurbs.trim-region-assumed` when an outer loop runs clockwise or an inner loop counterclockwise in `(u, v)`, where the two rules disagree. The encoder writes each outer loop counterclockwise and each inner loop clockwise in `(u, v)`, where the two rules agree.

**Need.** We must know the region that other applications keep for a `NurbsPatch` with the default sense, and for loops that disobey the curve orientation rule, to read those loops as the faces that the author drew and to write face loops that other applications read with the same region.

**Conflict.** The attribute table of the same RenderMan page gives `trimcurve` `sense` the default `"inside"` and this description:

> If "inside", trim the interior of Trim Curve regions. If "outside", trim the exterior of the trim region.

With the default sense, the Trim Curve Sense section draws the inside of the trim loops, and the table removes it.

## 2. BrepArray

### USD-02. Trim curve of an edgeuse

**Question.** How does a curve of `BrepCurveUvNurbAPI` name the edgeuse that it trims?

**Known.** `usd.md` §17.1 states that curve `i` is the trim curve of edgeuse `i` when the API holds one curve for each edgeuse. The schema gives the number of curves and no edgeuse index. The proposal text states that an edgeuse stores the index of its trim curve. When the API is absent, the decoder projects each edge curve onto the surface of each face that uses it; when its count differs from the edgeuse count, the decoder refuses the `BrepArray` as unreadable per §18.

**Need.** We must read a prim whose trim curves cover some edgeuses only.

### USD-03. Radial entry type

**Question.** Which side of its face does `edgeuse:thisRadialEntryType` give, relative to the right-hand traversal about the edge?

**Known.** `usd.md` §17.2 states that `topEntry` is entry from the `same` side. The decoder builds the radial order from the edges and does not read the token. The encoder writes `topEntry` for an `opposite` edgeuse and `bottomEntry` for a `same` edgeuse, which is the side that a right-hand traversal about the edge direction enters when the face is to the left of its loop seen from `N`.

**Conflict.** In the proposal's cube example, the faces have outward surface normals and the same loop rule, but edgeuses 0 and 6 (`same`) are `topEntry` and edgeuse 5 (`same`) is `bottomEntry`. No one rule about the edge direction gives these three tokens.

**Need.** We must write the token that other readers expect, and read non-manifold edges whose radial order the token sets.

### USD-04. Loop direction

**Question.** Does a loop go counterclockwise about the surface normal `N`, or about the normal of one faceuse?

**Known.** `usd.md` §17.2 states that the outer loop goes counterclockwise seen from the side toward `N`. The proposal text gives no loop direction. Each loop of the proposal examples goes counterclockwise about `N`.

**Need.** We must read faces whose surface normal points into the solid region.

### USD-05. Outer shell of the outside region

**Question.** Which shell is the outer shell of a void region that no shell encloses, such as the region outside a B-rep with two solid lumps?

**Known.** `usd.md` §17.1 states that the first shell of a region is its outer shell. Each proposal example has one shell in that region. The encoder writes the shell of each solid lump first, then the sheet shells.

**Need.** We must read B-reps with more than one lump in one region.

### USD-06. Front side of a sheet face

**Question.** Which faceuse of a sheet face gives the side that the face's source model calls its front?

**Known.** `usd.md` §17.2 defines a sheet face. The encoder writes the faceuse of the front side first. The decoder reads the first faceuse of a sheet face as its front side.

**Need.** We must keep the face sense of a closed sheet, which other formats state.

### USD-07. Counts of faces, edges, and vertices of a B-rep

**Question.** Does a B-rep state the counts of its faces, edges, and vertices?

**Known.** `usd.md` §17.1 partitions regions, shells, faceuses, loops, and edgeuses by count arrays. The `BrepArray` documentation names `brep:edgeCount` and a start shell index, and the schema has no such attribute. The decoder finds the faces of a B-rep from its faceuses, and the edges and vertices from the faces.

**Need.** We must read a B-rep that has wire edges or point shells and no faces.

### USD-08. Subset element types

**Question.** Are `face` and `brep` element types of `GeomSubset` on a `BrepArray` prim, and which family names go with them?

**Known.** `usd.md` §17.4 gives the proposal examples, which bind materials through subsets with `elementType = "face"` and `elementType = "brep"`. `UsdGeomSubset` registers neither token for a `BrepArray`. The decoder binds the material of such a subset to the faces or bodies it selects, and the encoder writes a `face` subset for each material bound to faces of a body.

**Need.** We must read face and B-rep appearances.

### USD-4065. Layer-local `over` specifications with no defining prim

**Question.** How should a standalone layer reader classify `over` prim specifications whose target path has no `def` or composition arc in that layer?

**Known.** `crates/cadmpeg-codec-usd/src/model.rs:1896` skips `over`-only prims and charges `usd/composition.over-undefined`. In self-contained packages without an external sublayer, such specs can hold unused prototype overrides or opinions targeting omitted layer entries.

**Need.** Layers containing `over`-only prim specs opened with full USD composition, identifying whether those specs represent uncomposed external targets, dead export remnants, or opinions that expect implicit creation.

### USD-4065A. `BrepArray` edge-loop poles without a trim curve

**Question.** How does a `BrepArray` prim encode a singular pole vertex inside an edge loop when the loop has no UV trim curve for that pole?

**Known.** `crates/cadmpeg-codec-usd/src/writer.rs:2755-2762` omits poles of edge loops that lack a trim curve and charges `usd/export.brep-pole-not-written`. `usd.md` §17 defines the loop and edgeuse arrays without specifying a zero-curve representation for singular poles.

**Need.** A `BrepArray` example containing a spherical or conical pole vertex loop, showing the `loop:vertexIndex`, `loop:edgeuseCount`, and `BrepCurveUvNurbAPI` entries expected by conforming readers.
