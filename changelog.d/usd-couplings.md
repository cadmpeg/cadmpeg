### Added

- USD: the gear, belt, rack and pinion, and screw joints of a FreeCAD assembly couple the joints of their parts in PhysX and in Newton. A value that a parameter drives counts, too.
- USD: a belt, a screw, or a linear relation that names its joints, such as a motion link of Fusion, couples them in PhysX and in Newton. Before, only a gear and a rack and pinion were written, and only for PhysX.
- CADIR: `queries::followers` states the couplings of a document as joint coordinates that follow others.

### Fixed

- FreeCAD: a joint on an element of a link array holds that element. Before, it held nothing.
- FreeCAD: a joint on one body of a component moves the whole component. Before, `--simulation` let the other bodies of the component fall.
- `--simulation`: a pin in a slot that is not exactly square to it moves in PhysX.
- SolidWorks: a tangent mate of two planes with a third entity is a valid joint.
- USD: a coupled joint that the CAD file saves away from its zero keeps its place in PhysX. Before, it jumped at the first step.
- USD: a rack and pinion that states its pitch radius writes its ratio.
- USD: the locked offset of a joint on a scaled component is written at the scale of the component.
- `--simulation`: grounded mechanisms that a coupling connects have one base, so that one articulation holds both.
- `--simulation`: a mechanism that a hinge or a slide holds to the world moves in PhysX. Before, PhysX fixed its first part.
- USD: PhysX moves a rack or a nut that the CAD file names before the part that turns, and one whose pinion is fixed to the shaft that turns. Before, PhysX ignored the coupling.
- USD: PhysX moves a rack the right way on each side of its pinion, and a rack that is read from USD moves as PhysX moves it. Before, a rack on the far side moved backwards.
