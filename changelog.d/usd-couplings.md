### Added

- USD: belts, screws, and the motion links of Fusion couple their joints in PhysX and in Newton. Before, only a gear and a rack and pinion were written, and only for PhysX.
- CADIR: `queries::followers` states the couplings of a document as joint coordinates that follow others.

### Fixed

- USD: a coupled joint that the CAD file saves away from its zero keeps its place in PhysX. Before, it jumped at the first step.
- USD: a rack and pinion that states its pitch radius writes its ratio.
- `--simulation`: two mechanisms that a coupling connects have one base, so that a simulator couples them.
