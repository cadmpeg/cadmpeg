### Highlights

#### URDF robot models

`cadmpeg convert assembly.f3d -o assembly.urdf` writes an assembly as a robot model for ROS. Each part that moves is a link with its joints, limits, mass, and geometry, and gears, belts, and racks follow each other. The meshes are STL files in a folder beside the model. URDF has no closed loops and no motors: the report names those that are left out.
