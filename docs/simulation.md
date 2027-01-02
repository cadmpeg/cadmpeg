# Simulation records

`cadmpeg convert INPUT --simulation -o OUTPUT` adds to a document the physical records that a rigid-body simulator needs and the source does not state. The writer of the target then writes them as it writes the records of any source. `cadmpeg edit` takes the same flags.

The crate `cadmpeg-mechanism` derives the records. It changes nothing that the document states, and a second run adds nothing.

## Parts

A part is what moves as one rigid body. A joint, a rigid group, or a rigid body of the source names a component, and each named component is a part. A grounded component that holds a named one is a part, too.

- Geometry is in the part of the innermost named component that holds it.
- Geometry that no named component holds is in the outermost component that holds no named one.
- A body that the source states to be rigid by itself is a part of its own.
- The bodies of the root definition are the fixed world of an assembly. They take a collider and no rigid body. In a document without components, they are the one part.

A side of a joint can name the definition that owns the joint. That side is the world where no component places the definition, and is that component where one does.

A component moves with the component that holds it where the source says so. A component with a stated rigid body holds each component inside it that has none. A subassembly that is stated not to be flexible holds each component inside it.

## Records

| Record | For | Content |
| --- | --- | --- |
| Rigid body | Each part | Enabled, not kinematic, awake. |
| Mass properties | Each part whose stated mass, center of mass, or inertia is absent | The absent properties, in the coordinates of the part. A mass record of the document keeps its identity and each property that it states. |
| Collider | Each body without a collider | The convex hull of the body. It has the material of the body where that states a friction or a restitution: USD reads a material that states none as frictionless. A body of the fixed world collides with its own faces. |
| Motion joint | Each pair of parts that mates relate and that can move | The motion that all mates of the pair leave ([Mates](#mates)). |
| Rigid joint | One grounded part of each group that joints connect | From the world to the part, at the place of the part. That part is the base of the group. |
| Rigid joint | Each other grounded part of the group | From the base to the part, at its place. |
| Rigid joint | Each member of a rigid group after the first, each pair of components of a rigid joint without frames, and each pair of parts that mates hold in all directions | From the first member to the member, at its place. |
| Articulation | Each group of parts that joints connect, where the document states no articulation | The base of the group as `root`. The rigid joint that holds the base to the world as `joint`: PhysX fixes the base where another joint is the root. |
| Physics scene | A document without one | Gravity of the simulator's default: standard gravity against the up axis. |

A rigid group that holds its own definition grounds its other members.

A coupling, such as a gear, a screw, or a cam, connects the parts of the two joints that it couples. Grounded parts on its two sides thus have one base, and one articulation holds both joints.

A grounded component of a subassembly is fixed to the world where each component above it is also fixed. A component above it is fixed where it is grounded, or where no joint names it, it is not stated to be free, and nothing beside it is grounded. Otherwise, the grounded component is held to the component above it that moves, or, where that component is no part, to the other grounded components in it.

An assembly without a grounded component falls. Ground a component in the CAD system to hold it.

## Mates

A mate relates a plane, a line, or a point of two components, such as two faces that touch or two axes that coincide. Most CAD systems state assemblies in mates, and no simulator reads them. `--simulation` gives each pair of parts the one joint that all its mates leave. The mates stay in the document.

| Mates | Joint |
| --- | --- |
| Two planes together or at a distance | Planar |
| Two planes, and another pair of faces parallel | Planar, with a turn from 0 to 0 |
| Two pairs of planes | Slider along both |
| Two axes together | Cylindrical |
| Two axes and two planes across them, an insert, or a cone seated in a cone | Revolute |
| Two axes with a locked rotation, two pairs of axes, or two axes and an angle or parallel faces along them | Slider along the axis |
| Two points together, or a sphere in a sphere | Ball |
| A pin between two walls, and a plane across the pin | Pin slot |
| Mates that leave no motion | Rigid |

- The joint has its zero where the document places the parts, and both its frames are at one place there.
- A pair of parts that a motion joint of the source connects keeps that joint alone.
- The first side of the joint is the one nearer to a grounded part.
- Parts that nothing moves apart count as one: grounded parts and the world, rigid groups, and parts that their mates hold in all directions. A part whose mates are on two of them has one joint.
- A mate counts only where it holds in the document, within 0.001 mm and 0.0001 radians. This includes a stated distance, offset, or angle, faces that are tangent on the side that the source states, and a tab in the middle between two walls. A value that a parameter drives is the value of the parameter. A distance to a round face counts from its axis or from either side. It is not compared where the source does not state the radius.
- A joint counts only where finite steps of its motion keep each mate. A roller on another roller, for example, moves as no joint does.
- An angle of 0 or 180 degrees holds two directions parallel.
- A distance or an angle without a value, or with limits, holds no distance and no angle. The planes and lines of such a distance stay parallel.
- These mates are not read: a slot, a path, a symmetry, a relation of a native kind, a tangent face that the source does not state as a plane, a cylinder, or a sphere (CATIA states none), a cone on a face that is no cone, walls of two components with a tab between them, and a mate whose geometry the source file does not state.

## Joint trees

`cadmpeg_ir::queries::joint_trees` puts the joints of a document into trees. Each component has one joint that holds it, and each other joint of the group closes a loop.

- One joint holds a tree to the world, a rigid joint in preference to a joint that moves. Each other joint of the group to the world closes a loop.
- The trees that a joint holds to the world come first.
- A rigid joint is in a tree in preference to a joint that moves.
- Among equal joints, the joint nearer to the base is in the tree.
- A joint that the source keeps out of an articulation closes a loop.
- A joint whose first frame carries a motion of its own, or a limit or a drive off its free axis, holds its second component only. Where its first component is the one that it must hold, the joint closes no loop but stays outside the articulation. PhysX enforces it there. The MuJoCo solver of Newton does not, and that component falls.

`link_trees` gives the trees of a link model (below), in the same order. Its links hold each other by either side of a joint, so that such a joint, or one that the source keeps out of an articulation, holds a component that no other joint holds. A joint whose motion a link model does not state is in no tree.

## Couplings

`cadmpeg_ir::queries::followers` states the couplings of a document as coordinates that follow others: `follower = rate · leader + offset`, in radians and millimetres.

- A leader follows nothing. Joints that couplings connect in a row all follow one joint: the one with a drive, or else the first.
- A coupling keeps the coordinates that its joints have where the document places their components. A linear relation states its own offset.
- A coupling that names no joints acts on the joints that hold its two components to one part, each about or along the axis of its connector. Components that a rigid joint, a rigid group, or their grounding holds together are one part. `FreeCAD` states its gear, belt, rack and pinion, and screw joints this way.
- These couplings give no follower: a cam, a coupling without a ratio, one that closes a loop of couplings, one that names no joints where its components are one part or where joints hold them to no common part or to more than one, and a screw between the two components of one cylindrical joint.

[USD §16.4](formats/usd.md) states what PhysX and Newton read.

## Link models

`cadmpeg_mechanism::robot` states a document as the links and joints that robot formats have. The writers of [MJCF](formats/mjcf.md) and [URDF](formats/urdf.md) use it. It adds the records above by itself, so these formats need `--simulation` only to state a `--density`.

- A link is a part. It is in the coordinates of the part, without their scale. A mirrored part has its x axis turned back, and its geometry is mirrored. A sheared part takes the axes of the document.
- The joint of a tree holds each link to the one before it. A part that no joint holds is free. One that is grounded, kinematic, or not enabled is fixed to the world, and the joints on it start there.
- A joint has one freedom for each axis that its motion leaves, translations first. Three turns without a limit and a drive are one ball, whose zero is where the document has it. Another joint has the coordinate that the document gives it. Where two sets of turns give one place, the joint has the one within its limits.
- On a stretched part, a connector frame takes the stretched origin. Where the joint leaves one free axis, that axis takes its stretched direction at unit length, and the other two axes are at right angles to it and nearest to their stretched directions. The joint coordinate is measured on these frames, so limits and couplings count from that zero. A joint with more than one free axis whose stretched free axes are no longer at right angles, or a rigid joint whose stretched axes are no longer at right angles, is left out and reported (`mechanism/joint.not-in-model`).
- A joint that closes a loop is beside the tree. Each writer states it as its format can.
- A coordinate that a coupling ties to another follows it, also where one of the joints closes a loop. No coordinate follows a ball.
- Gravity acts against z. The world of a document with another up axis is turned to it.
- Values are in metres, kilograms, seconds, and radians.
- A body is one mesh, with the tolerance that the body or the document states for its display. A body whose faces have no surface takes the mesh of the source.
- A link collides with the convex hull of each body that has a collider, and with the primitive shapes of its colliders. A flat body does not collide. A primitive shape takes the scale of its part where it stays primitive.
- A shape is seen where neither its body nor a component that holds it is hidden. A hidden shape still collides.
- A name keeps its letters, digits, and underscores. The component gives the name of the link, or else its definition.

## Mass

The mass properties of a part are the sum over its bodies. The volume, the centroid, and the inertia of a body are measured on its exact geometry, at the scale of its placement. A sheet or a wire body has no mass.

- A stated mass of a component holds for all that is inside it. Where parts inside it move apart, each takes its own mass, and the stated one is not divided. The measured geometry gives the center of mass and the inertia that the source leaves out, scaled to the stated mass.
- A record of a placed component holds before a record of its definition.
- The density of a body is the nearest one stated of it or of a component that holds it. A density is that of a mass record or of its material. A body without one takes `--density`, or 1000 kg/m³.

## Losses

| Code | Meaning |
| --- | --- |
| `mechanism/density.assumed` | A body states no density and `--density` is absent. The body takes 1000 kg/m³. |
| `mechanism/mass.unmeasured` | The volume of a part is not measured, or a part of its geometry is a mesh or is in a file that is not read. The part states no mass. |
| `mechanism/mesh.without-body` | A definition has a mesh that is no body, and the source gives it no collider. The mesh does not collide. |
| `mechanism/component.repeated` | A joint names a component of a subassembly with more than one placement. The joint holds no placement. |
| `mechanism/component.absent` | The current state holds a component out of the product. It is suppressed, inactive, or placed after the rollback. The model states neither it nor what is inside it. |
| `mechanism/placement.assumed` | A component states no placement. It stands at the origin of the component that holds it. |
| `mechanism/state.unresolved` | The document leaves the values of components open: they resolve through a scope, a configuration, or an arrangement that it does not state in full. The model takes the values that `measure --instances` takes (`measurement.md`, Placement space). |
| `mechanism/joint.without-motion` | A joint states no motion with a frame on each side, and it is no mate that is read and holds where the document places the components. It holds neither of them. |
| `mechanism/mate.open` | A mate states limits, or a distance or an angle whose value is not known. The parts move further than the source lets them. |
| `mechanism/mates.without-joint` | The mates between two parts leave a motion that no joint states. No joint holds the parts to each other. |
| `mechanism/joint.outside-tree` | A joint names the component that it must hold first, and its motion does not reverse. No articulation takes it, but a link model does. |
| `mechanism/mass.of-several-parts` | The stated mass of a component covers parts that move apart. |
| `mechanism/placement.not-rigid` | The placement of a component mirrors or shears it, so no joint is added to it. |

A link model adds these:

| Code | Meaning |
| --- | --- |
| `mechanism/joint.not-in-model` | A joint has a motion or a component that a link model does not state. The joint holds nothing. |
| `mechanism/joint.limit-omitted` | A limit other than zero is on an axis that the joint does not leave, or a limit is a parameter. The joint moves further. |
| `mechanism/joint.drive-omitted` | A drive states an acceleration, or is on an axis that the joint does not leave. |
| `mechanism/body.velocity-omitted` | A body states a speed. It starts at rest. |
| `mechanism/face.unmeshed` | A face has no mesh. |
| `mechanism/mass.assumed` | A link has no mass. It takes 1 g. |
| `mechanism/inertia.raised` | The sum of two moments of inertia of a link is less than the third, which no body has. The two are raised. |
| `mechanism/collider.hull` | A body states another collider than its convex hull. It collides as the hull. |
| `mechanism/collider.flat` | A body with a collider encloses no volume. It does not collide. |
| `mechanism/collider.stretched` | The placement of a part stretches a primitive collider to a shape that is none. It does not collide. |
| `mechanism/coupling.not-in-model` | A coupling relates no two free coordinates of the model, or states no ratio. Its joints move apart. |
| `mechanism/material.response-omitted` | A material states a restitution, or two frictions that differ. A link model has one friction, the dynamic one where it is stated. |
| `mechanism/face.color-omitted` | A body has faces with a color of their own. They take that of the body. |
| `mechanism/body.without-surface` | A body has no surface. It is not shown. |
| `mechanism/feature.not-in-model` | The document has a design history. A link model has the joints of it alone. |

The losses are on standard error and in `simulation` of the command report. `--reject-lossy` for the export refuses the write where one of them is at or above its floor.

A target that holds no rigid bodies refuses `--simulation`. USD, MJCF, URDF, and CADIR hold them.

## Check in a simulator

[`scripts/check-simulation.py`](../scripts/check-simulation.py) converts assemblies of the corpus with `--simulation`, runs them in PhysX, in Newton with the MuJoCo solver, or as MJCF and URDF in MuJoCo, and verifies the motion that their joints leave. It also turns the leader of each kind of coupling and verifies the joint that follows.

The script shows the setup that a simulation needs:

- Newton takes `schema_resolvers=[SchemaResolverNewton(), SchemaResolverPhysx()]` and `SolverMuJoCo.register_custom_attributes(builder)`.
- Newton leaves a part outside its articulations where all joints of the part lead to the world. It then computes the joint and not the place of the part, and it counts the start of the joint twice. The function `hold_lone_joints` of the script corrects both. PhysX needs no correction.
- PhysX takes the USD schemas of the package `newton-usd-schemas`.
