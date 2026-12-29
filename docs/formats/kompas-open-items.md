<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# ASCON KOMPAS-3D open items

### KOMPAS-01. C3D geometric kernel binary B-rep serialization inside `Model` / `*.c3d` streams

**Question.** What exact binary framing, header magic, version tags, compression wrappers, and topological/geometric record layouts serialize C3D B-rep solids (`MbSolid`, faces, loops, edges, analytic and NURBS surfaces/curves) inside `.m3d` and `.a3d` `Model` streams across KOMPAS-3D v16 (OLE2) and v17–v23 (ZIP)?

**Known.** KOMPAS-3D stores 3D solid geometry using the ASCON C3D kernel inside binary `Model` (and optional `*.c3d`) streams; modern v17+ containers wrap these streams inside a ZIP archive alongside XML `MetaInfo` and `MetaProductInfo` manifests.

**Need.** Author minimal single-primitive `.m3d` parts (unit box, cylinder, sphere, and extruded profile) in KOMPAS-3D across both legacy OLE2 and modern ZIP generations, then diff the `Model` binary payloads to document exact framing, compression, and B-rep record layouts.

### KOMPAS-02. Parametric feature tree, variables, and sketch records

**Question.** How are parametric modeling operations (extrusion, revolution, loft, fillet, chamfer, shell, Boolean operations), dimensional variables, and 2D/3D sketch entities and geometric constraints encoded and linked to B-rep topological faces/edges?

**Known.** KOMPAS-3D parts retain a full parametric history tree, expression variables, and constraint-based sketches inside binary model streams.

**Need.** Author controlled `.m3d` parts varying one feature operation, one sketch constraint, and one variable expression at a time, and map the binary operation records and topological naming references.

### KOMPAS-03. Assembly component placements, mates, and configurations (`.a3d`)

**Question.** How are 3D rigid-body component transforms (`4x4` placement matrices), instance identifiers, assembly mates/constraints, sub-assembly overrides, and model configurations stored inside `.a3d` binary streams and linked to `MetaProductInfo` component references?

**Known.** Modern `.a3d` containers declare external component file paths and part designations in `MetaProductInfo`, while instance transforms and mates reside in binary assembly streams.

**Need.** Author a two-part `.a3d` assembly with a known translation and rotation on the second component and one coincident mate, then isolate the transform matrix encoding and component link table.

### KOMPAS-04. 2D drawing sheets, projected views, GOST title blocks, and annotations (`.cdw`)

**Question.** How are 2D drawing sheets, view projections and scales, 2D vector curves/hatches, dimensions, GD&T frames, and GOST 2.104 title blocks (stamps) serialized inside `.cdw` `Graphic`, `Drawing`, and `Stamp` streams?

**Known.** Modern `.cdw` ZIP containers and legacy `.cdw` OLE2 containers separate XML/OLE2 document metadata from opaque binary `Graphic`/`Drawing`/`Stamp` payloads.

**Need.** Author minimal single-sheet and two-sheet `.cdw` drawings containing one projected view of a unit cube, one linear dimension, and a populated title block, then map the sheet, view, vector curve, and annotation records.
