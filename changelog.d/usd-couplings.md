### Added

- USD: a belt, a screw, or a linear relation that names its joints, such as a motion link of Fusion, couples them in PhysX and in Newton. Before, only a gear and a rack and pinion were written, and only for PhysX.
- CADIR: `queries::followers` states the couplings of a document as joint coordinates that follow others.

### Fixed

- USD: a coupled joint that the CAD file saves away from its zero keeps its place in PhysX. Before, it jumped at the first step.
- USD: a rack and pinion that states its pitch radius writes its ratio.
- USD: the locked offset of a joint on a scaled component is written at the scale of the component.
- `--simulation`: grounded mechanisms that a coupling connects have one base, so that one articulation holds both.
- `--simulation`: a mechanism that a hinge or a slide holds to the world moves in PhysX. Before, PhysX fixed its first part.
