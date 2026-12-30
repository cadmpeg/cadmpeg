### Breaking

- CADIR 11: a concentric joint can hold `lock_rotation`, which a SolidWorks decode writes. An earlier build does not know the key. The native option `sldprt:lock_rotation` is gone.

### Added

- `--simulation`: the mates between two components become the joint that they leave, such as a hinge for a pin with a seat. This holds for the assemblies of SolidWorks, Solid Edge, CATIA, Inventor, FreeCAD, and Alibre. Before, their components fell apart in a simulator.

### Changed

- SolidWorks: a line, and a plane that a curved face touches, are constructions in the connectors of a tangent mate. The witness of a mated plane, cylinder, or sphere states its surface.
- USD: a cylindrical, planar or pin-slot joint of an articulation is a chain of prismatic and revolute joints with a light link between them, because PhysX and Newton held its parts still. A `PhysicsJoint` outside an articulation states its free axes, which Newton locked before.
