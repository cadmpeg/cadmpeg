### Fixed

- Parasolid data (SolidWorks, NX, IronCAD and XT files): the parameter curve of an intersection edge that ends on a sphere pole, such as the edge of a ball-nose cut, has no control point far outside the surface parameters. A writer could refuse the whole part because of that point.
