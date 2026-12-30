### Breaking

- CADIR 11: the joint kind `concentric_locked` is a concentric joint that does not turn. A SolidWorks decode writes it for a concentric mate with a rotation lock. An earlier build does not read a document with this kind. The native option `sldprt:lock_rotation` is gone.

### Added

- `--simulation`: the mates between two components become the joint that they leave, such as a hinge for a pin with a seat. This holds for the assemblies of SolidWorks, Solid Edge, CATIA, Inventor, FreeCAD, and Alibre. Before, their components fell apart in a simulator.

### Changed

- SolidWorks: a plane that another entity touches is a plane connector of the tangent mate. The witness of a mated plane, cylinder, cone, or sphere states its surface, and that of a line or a circle its curve.
- USD: a cylindrical, planar or pin-slot joint of an articulation is a chain of prismatic and revolute joints with a light link between them, because PhysX and Newton held its parts still. A `PhysicsJoint` outside an articulation states its free axes, which Newton locked before.
