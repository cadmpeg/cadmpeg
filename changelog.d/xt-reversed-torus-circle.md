### Fixed

- Parasolid data (SolidWorks, NX, IronCAD and XT files): a circular edge on a torus with a reversed parameter frame gets a parameter curve that lies on the edge. It was half a turn and a mirrored latitude off, and the design checks refused the whole part.
