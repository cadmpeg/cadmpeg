# cadmpeg-mesh

`cadmpeg-mesh` holds what the mesh file codecs of cadmpeg share. It reads and writes no file format of its own.

A decoded mesh is a tessellation of the document's root definition. Coordinates are millimetres; a format that states no unit is read as millimetres.

`collect` places every body of a document through its occurrences, tessellates its exact faces, and joins the face meshes at their shared edges.

`faceted` turns the meshes of a document into boundary representation with one plane face for each connected set of triangles in one plane, so that a mesh can be written to a format that holds exact faces.

Licensed under Apache-2.0.
