# cadmpeg-codec-mesh

`cadmpeg-codec-mesh` decodes and writes triangle mesh files through `cadmpeg-ir`.

| Format | Extensions | Read | Write |
| --- | --- | --- | --- |
| STL | `.stl` | binary, ASCII | binary, ASCII |
| Wavefront OBJ | `.obj` | yes | yes |
| 3MF | `.3mf` | core and production extension | core |
| PLY | `.ply` | ASCII, binary | binary |
| OFF | `.off` | ASCII | ASCII |
| glTF 2.0 | `.gltf`, `.glb` | yes | no |
| COLLADA | `.dae` | yes | no |

A decoded mesh is a tessellation of the document's root definition. Coordinates are millimetres; a format that states no unit is read as millimetres.

The writers place every body of the document through its occurrences, tessellate exact faces, and join the face meshes at their shared edges, so that a closed solid gives a closed mesh. A body without exact faces is written from its stored tessellation.

`faceted` turns the meshes of a document into boundary representation with one plane face per triangle, so that a mesh can be written to a format that holds exact geometry only.

Licensed under Apache-2.0.
