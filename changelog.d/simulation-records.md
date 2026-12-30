### Highlights

- **CAD assemblies for robot simulation.** `cadmpeg convert robot.f3d --simulation -o robot.usda` adds what a rigid-body simulator needs and the CAD file does not state: a rigid body with its mass, center of mass, and inertia for each part, a convex collider for each body, a joint to the world for each grounded part, an articulation for the parts that joints connect, and a physics scene. `--density=VALUE` sets the density of a body without a material.

### Added

- CADIR: `Articulation.joint` is the joint that holds the root of an articulation to the world. `Joint.outside_articulation` states whether a joint is kept out of an articulation.

### Fixed

- Fusion: a joint to the root component, or to the origin of the component that owns it, states its frame there. Before, no writer could place that side, and the USD writer dropped the joint.
- USD: an articulation whose root is on a joint is read. Before, it was dropped without a report.
- USD: in an articulation, a joint names the body nearer to the root first, and a joint that closes a loop is outside the articulation. Newton refused such a file before.
- USD: a rigid body inside another keeps its place in a simulation. Its prim now leaves the transforms above it, as `UsdPhysics` requires.
- USD: a joint on a prim inside a rigid body names that body.
- USD: with `--up-axis`, the side of a joint that is on the world turns with the model.
- USD: a prim whose occurrence and definition both state mass properties has them once.
- USD: a joint that the CAD file saves away from its zero states its coordinate (`PhysicsJointStateAPI`), so that a simulation starts at the saved pose.
- USD: a joint about or along x or y of a prim `PhysicsJoint` keeps its limits, its drives, and its coordinate where the writer names its bodies in the other order.
