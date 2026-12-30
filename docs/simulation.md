# Simulation records

`cadmpeg convert INPUT --simulation -o OUTPUT` adds to a document the physical records that a rigid-body simulator needs and the source does not state. The writer of the target then writes them as it writes the records of any source. `cadmpeg edit` takes the same flags.

The crate `cadmpeg-mechanism` derives the records. It changes no record that the document holds: a stated mass, collider, joint, or articulation stays as it is, and a second run adds nothing.

## Parts

A part is a component that moves as one rigid body. A joint, a rigid group, or a grounded state names components. A rigid group that also holds the definition itself grounds its other members.

- The outermost named component that holds a body is the part of the body.
- A body that no named component holds is in the outermost component that holds no named one.
- The bodies of the root definition are the fixed world of an assembly. They take a collider and no rigid body. In a document without components, they are the one part.

## Records

| Record | For | Content |
| --- | --- | --- |
| Rigid body | Each part | Enabled, not kinematic, awake. |
| Mass properties | Each part that states no mass and no density | Mass, center of mass, principal moments, and principal axes in the coordinates of the part, from the measured volume of each body and its density. |
| Collider | Each body without a collider | The convex hull of the body, with the material of the body. |
| Rigid joint | Each grounded part | From the world to the part, at the place of the part. |
| Rigid joint | Each member of a rigid group after the first | From the first member to the member, at its place. |
| Articulation | Each group of parts that joints connect, where the document states no articulation | The base of the group as `root`. The joint that holds the base to the world as `joint`. |
| Physics scene | A document without one | Gravity of the simulator's default: standard gravity against the up axis. |

A grounded component of a subassembly is fixed to the world where each component above it is also fixed. A component above it is fixed where it is grounded, or where no joint names it, it is not stated to be free, and nothing beside it is grounded. Otherwise, the grounded components of the subassembly are held to each other.

An assembly without a grounded component falls. Ground a component in the CAD system to hold it.

## Joint trees

`cadmpeg_ir::queries::joint_trees` puts the joints of a document into trees. Each component has one joint that holds it, and each joint that closes a loop is apart from the tree.

- The trees that a joint holds to the world come first.
- A rigid joint is in a tree in preference to a joint that moves.
- Among equal joints, the joint nearer to the base is in the tree.

## Density

The density of a body is, in this order: the density of its mass record, the density of its material, `--density`, or 1000 kg/m³.

## Losses

| Code | Meaning |
| --- | --- |
| `mechanism/density.assumed` | A body states no density and `--density` is absent. The body takes 1000 kg/m³. |
| `mechanism/mass.unmeasured` | The volume of a body is not measured, so its part states no mass. |
| `mechanism/component.nested` | A joint names a component inside a component that a joint also names. The outer one moves as one body. |
| `mechanism/component.repeated` | A joint names a component of a subassembly with more than one placement. The joint holds no placement. |
| `mechanism/placement.not-rigid` | The placement of a component mirrors or shears it, so no rigid joint holds it. |

The losses are on standard error and in `simulation` of the command report.

## Check in a simulator

[`scripts/check-usd-simulation.py`](../scripts/check-usd-simulation.py) converts assemblies of the corpus with `--simulation`, runs them in Newton with the MuJoCo solver, and verifies the motion that their joints leave.
