<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# URDF `.urdf` format specification

## 1. Scope

URDF is the XML robot model format of ROS, documented in its [XML specification](https://wiki.ros.org/urdf/XML) and read by the library [urdfdom](https://github.com/ros/urdfdom). A model is a tree of links with joints, masses, and geometry. Meshes are in files of their own. It states no exact geometry, no closed loop, and no design history.

cadmpeg writes URDF (§3) and reads single-file URDF models into neutral CADIR (§2). The records that the source does not state come from [`simulation.md`](../simulation.md), with or without `--simulation`.

## 2. Reading

The root element of a model is `robot`, in no namespace. The decode records the attribute `name` of the root and counts the elements `link`, `joint`, `visual`, `collision`, and `mesh` in `source.attributes`.

The reader converts URDF metres to canonical CADIR millimetres (lengths × 10³, moments of inertia × 10⁶), preserving kilograms, seconds, and radians, and lowers:

- **`<material>`:** top-level `<robot>/<material name="...">` and inline `<visual>/<material>` colors (`<color rgba="r g b a"/>`) into `Appearance` and `AppearanceBinding` records. External `<texture filename="..."/>` references emit `urdf/texture.external-not-read`.
- **`<link>` & `<inertial>`:** bounded link tables into `ProductDefinition` + `Occurrence` placements (world coordinates in mm). `<origin xyz="..." rpy="..."/>` follows fixed-axis extrinsic XYZ roll-pitch-yaw (`R = Rz(yaw) * Ry(pitch) * Rx(roll)`). `<inertial>` (`<origin>`, `<mass value="..."/>`, `<inertia ixx ixy ixz iyy iyz izz/>` via symmetric 3×3 Jacobi eigendecomposition) lowers into `MassProperties`. A root link named `world` is grounded; moving links carry `RigidBody` records and tree roots carry `Articulation` records.
- **`<visual>` & `<collision>`:** primitive `<geometry>` elements (`<box size="..."/>`, `<cylinder radius="..." length="..."/>`, `<sphere radius="..."/>`) with `<origin>` transforms lower into outward-wound `Tessellation` meshes (visual) and `Collider` shapes (collision: exact `Cuboid` and `Sphere`, convex-hull `Collider` with hidden tessellation for `cylinder`). External `<mesh filename="..." scale="..."/>` references (including `package://` and relative paths) emit `urdf/mesh.external-not-read` without fabricating geometry.
- **`<joint>`, `<limit>`, `<dynamics>`, & `<mimic>`:** reconstructs the kinematic tree from `revolute`, `continuous`, `prismatic`, `fixed`, `floating`, and `planar` joints (default `<axis xyz="1 0 0"/>`), rejecting cycles, self-loops, duplicate links/joints, multiple parents, and missing link references with `urdf/graph.invalid`. `<limit lower="..." upper="..."/>` lowers into `AxisLimits`; `effort` and `velocity` are retained in `native_options`. Positive `<dynamics damping="..."/>` lowers into a damping `JointDrive`, and `damping`/`friction` are retained in `native_options`. `<mimic joint="..." multiplier="..." offset="..."/>` lowers into `JointKind::Coupling` (`Coupling::Linear`) with unit conversion. A `floating` joint from `world` leaves the child ungrounded with `Articulation { joint: None }`.

Unsupported elements (such as `<gazebo>`, `<transmission>`, `<calibration>`, `<safety_controller>`, or unknown geometry primitives) emit `urdf/element.unsupported`. Invalid numeric, orientation, or material attributes emit `urdf/attribute.invalid`. `urdf/model.decode-pending` is no longer emitted when a model is decoded. The reader does not read external mesh or texture files, or expand xacro macros.

## 3. Writing

The writer states a [link model](../simulation.md#link-models). Lengths are in metres, masses in kilograms, and angles in radians.

| Link model | URDF |
| --- | --- |
| Link | `link` |
| Turn with a limit, turn without one, slide | `joint` of the type `revolute`, `continuous`, `prismatic` |
| Ball | Three `continuous` joints about x, y, and z |
| Joint with more than one freedom | One `joint` for each freedom, that of the holding side first, with a link between each two |
| Joint without a freedom | `joint` of the type `fixed` |
| Limits | `limit` with `lower` and `upper`. A side without a limit is 10⁶. Two equal limits are 10⁻⁶ apart, because simulators take equal ones for none. |
| Greatest force of the drives | `effort`, or 10⁶ |
| Drive with a damping alone and no greatest force | `dynamics` with `damping` |
| Mass | `inertial`, its `origin` along the principal axes. A mass or a moment below 10⁻¹³ is raised to it, because MuJoCo refuses one below 10⁻¹⁴. |
| Coordinate that follows another | `mimic` |
| Mesh | `mesh` with the path of an STL file |
| Ball, box | `sphere`, `box` |
| Capsule | A `cylinder` and two `sphere`. Few readers have the `capsule` of URDF 1.2. |
| Shape that is shown, that collides | `visual`, `collision` |

**Frames.** The frame of a link is that of the joint that holds it, so that the link and the joint are at one place where the coordinate is zero.

**Root.** URDF has one root link. A model of one tree that nothing holds has the base of the tree for its root, in the coordinates of the world. URDF does not state whether such a root moves: MuJoCo fixes it to the world, and other simulators have an option for it. `urdf/link.free-omitted` reports it. Any other model has a root link `world` with the fixed geometry. A `fixed` joint holds a grounded link on it, and a `floating` joint a free one.

**Links between freedoms.** Simulators move no link without a mass. A link between two freedoms has 1/1000 of the mass of the link that the joint holds, and the same share of its greatest moment on each axis.

**Meshes.** Each mesh is a binary STL file in the folder `NAME_meshes` beside the model, where NAME is the file name of the model without its extension, up to 200 bytes of it. Without a file name, NAME is the name of the robot. The path in the model starts at the folder of the model. MuJoCo leaves out what is only shown, unless its extension `<compiler discardvisual="false"/>` is added; it then refuses a mesh of three vertices. It refuses an STL file with more than 200 000 triangles. A mesh of at most 200 000 triangles is written as a single STL file. When a mesh exceeds 200 000 triangles, its visual geometry is divided evenly into STL files of at most 200 000 triangles each (`_part1`, `_part2`, …), with one `<visual>` element per file, and its collision geometry is written as its 3D convex hull (`_hull`) when that hull fits within 200 000 triangles; when even the convex hull exceeds 200 000 triangles, the full collision mesh is written and `urdf/mesh.too-many-triangles` reports it. A tool that takes only `package://` paths needs the model in a ROS package. The meshes are written before the model. A model with meshes needs a file for its output, not a stream.

**Zero.** The joints of a simulator start at zero. Where the document has a coordinate at another value, `urdf/joint.start-omitted` states it, so that a caller can set it.

**Contacts.** URDF does not state which links collide. A mesh collides as the reader of the model decides, mostly as its convex hull. Two links that a joint with more than one freedom connects are not neighbors in URDF, so a reader that leaves out the contacts of neighbors keeps theirs.

| Code | Meaning |
| --- | --- |
| `urdf/link.free-omitted` | Nothing holds the root link. A simulator can fix it to the world. |
| `urdf/joint.loop-omitted` | A joint closes a loop. It holds nothing. |
| `urdf/joint.drive-omitted` | A joint has a motor or a spring. It moves freely. |
| `urdf/joint.start-omitted` | The document has a joint at another coordinate than zero. |
| `urdf/coupling.omitted` | A coordinate follows another, and one of the two joints closes a loop. It moves freely. |
| `urdf/contact.friction-omitted` | The document states a friction. |
| `urdf/scene.gravity-omitted` | The gravity of the document is not 9.81 m/s². |
| `urdf/mesh.external-not-read` | A `<mesh filename="..."/>` asset is external and was not read. |
| `urdf/texture.external-not-read` | A `<texture filename="..."/>` asset is external and was not read. |
| `urdf/element.unsupported` | An element or geometry primitive is not lowered to CADIR. |
| `urdf/attribute.invalid` | A numeric, orientation, or material attribute is invalid or missing. |
| `urdf/graph.invalid` | The kinematic graph has a cycle, self-loop, duplicate link/joint, multiple parents, or missing link reference. |
| `urdf/mesh.too-many-triangles` | A collision mesh exceeds MuJoCo's 200 000-triangle STL limit even after convex hull reduction. |
