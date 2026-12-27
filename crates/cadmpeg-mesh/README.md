# cadmpeg-mesh

`cadmpeg-mesh` holds what the mesh file codecs of cadmpeg share. It reads and writes no file format of its own.

A decoded mesh is a tessellation of the document's root definition. Coordinates are millimetres; a format that states no unit is read as millimetres.

`collect` places every body of a document through its occurrences, tessellates its exact faces, and joins the face meshes at their shared edges.

`faceted` turns the meshes of a document into boundary representation, so that a mesh can be written to a format that holds exact faces:

- Each connected set of triangles in one plane becomes one plane face.
- A patch of triangles becomes one cylinder, cone, sphere or torus face, if all its vertices are on that surface within 0.002 mm and its triangles turn as the surface does. An edge without an exact curve on both faces states its distance from them, up to 0.01 mm, as its tolerance.
- A mesh with more than 200000 triangles keeps plane faces.
- On request, a document gets a design history of one extrusion and its cuts for each body, if the walls of all bodies run along one direction. The features rebuild the bodies exactly. A document with other shapes gets no history.

A mesh does not state surfaces or features. The report tells how many were recognized.

Licensed under Apache-2.0.
