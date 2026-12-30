### Highlights

- **CAD assemblies for robot simulation.** `cadmpeg convert robot.f3d --simulation -o robot.usda` adds what a rigid-body simulator needs and the CAD file does not state: a rigid body with its mass, center of mass, and inertia for each part, a convex collider for each body, a joint to the world for each grounded part, an articulation for the parts that joints connect, and a physics scene. `--density=VALUE` sets the density of a body without a material.

### Added

- CADIR: `Articulation.joint` is the joint that holds the root of an articulation to the world.

### Fixed

- USD: an articulation whose root is on a joint is read. Before, it was dropped without a report.
- USD: in an articulation, a joint names the body nearer to the root first, and a joint that closes a loop is outside the articulation. Newton refused such a file before.
