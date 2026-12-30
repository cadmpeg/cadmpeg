<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# MuJoCo MJCF `.xml`, `.mjcf` format specification

## 1. Scope

MJCF is the XML model format of the MuJoCo simulator, documented in its [XML reference](https://mujoco.readthedocs.io/en/stable/XMLreference.html). A model is a tree of bodies with joints, masses, and collision geometry. It states no exact geometry and no design history.

cadmpeg writes MJCF (§3) and reads the identity of a model (§2). The records that the source does not state come from [`simulation.md`](../simulation.md), with or without `--simulation`.

## 2. Reading

The root element of a model is `mujoco`, in no namespace. MJCF states no version. The decode records the attribute `model` of the root and counts the elements `body`, `joint`, `geom`, `mesh`, and `actuator`. It reports `mjcf/model.decode-pending`: it reads no body, joint, or geometry. It does not follow an `include` or read a mesh file.

## 3. Writing

The writer states a [link model](../simulation.md#link-models) in one file. Lengths are in metres, masses in kilograms, and angles in radians (`compiler angle="radian"`).

| Link model | MJCF |
| --- | --- |
| Link | `body` in the body that holds it. `pos` and `quat` are its place where the document has it. |
| Link that nothing holds | `body` of `worldbody` with a `freejoint` |
| Turn, slide, ball | `joint` of the type `hinge`, `slide`, `ball` |
| Joint with more than one freedom | One `joint` for each freedom in one body, that of the holding side first |
| Joint without a freedom | No `joint` |
| Limits | `range`. A side without a limit is 10⁹. |
| Coordinate where the document places the link | `ref`, so that `range` and the targets count from the zero of the source |
| Mass | `inertial` with `diaginertia`, its `quat` along the principal axes. MuJoCo refuses a mass or a moment of 10⁻¹⁵ or less, so `compiler` raises each to 10⁻¹⁴. |
| Mesh | `mesh` with `vertex` and `face` in the text, and a `geom` for each place of it |
| Ball, box, capsule | `geom` of the type `sphere`, `box`, `capsule` |
| Shape that does not collide | `geom` with `contype` and `conaffinity` 0 |
| Shape that is not shown | `geom` of group 3, which the viewer hides |
| Fixed geometry | `geom` of `worldbody` |
| Coordinate that follows another | `equality/joint` |
| Joint that closes a loop | A second body, and `equality/weld` |
| Drive | `actuator/general` |

**Loops.** The joints of MuJoCo make trees. Where a joint closes a loop, the link has a second body on that joint, with the name `LINK:JOINT`, and a weld holds the two together. The mass of the link is divided equally between its bodies, because MuJoCo refuses a moving body without a mass. A closing joint without a freedom needs no second body: the weld is between the two links.

**Followers.** `polycoef` relates the travels of the two joints from their `ref`, not their coordinates. For a follower y = r·x + b, the first coefficient is b + r·x₀ − y₀, with x₀ and y₀ the two `ref`. MuJoCo gives a relation the stiffness of one with a rate of 1, so a follower with a smaller rate is written the other way around: its leader follows it.

**Stiffness.** MuJoCo holds `weld` and `equality/joint` softly, and sizes each by the masses of the two bodies that it joins, not by the load that they carry. With the defaults, a light link lets go of a heavy load. Each is thus written with `solref="0.004 1"`, two steps of the default simulation and the least that MuJoCo takes, and with a `solimp` of 0.9999, its maximum. Two bodies of a loop are then near each other, not at one place exactly.

**Drives.** An actuator has the force k·(u − q) + d·(v − q̇), with u its control, q the coordinate, k the stiffness, d the damping, and v the target speed. Without a stiffness, the control is the target speed: d·(u − q̇). `forcerange` is the greatest force. The control of an actuator is zero at the start of a simulation. The keyframe `initial` has the targets of the source as controls. Load it to start with them. `option integrator="implicitfast"` keeps a stiff drive stable; the default integrator of MuJoCo does not.

**Contacts.** MuJoCo collides a mesh as its convex hull. The hull of a bearing has no hole for its shaft, so `contact/exclude` leaves out the contacts of each two links that a joint connects. A flat mesh has no hull and does not collide.

**Meshes.** `inertia="shell"` lets the compiler take a mesh without a volume. It has no effect on the mass, which each body states. A mesh of three vertices repeats the last one, because the compiler needs four.

**Depth.** The XML reader of MuJoCo takes 496 bodies in one another. A model with a longer chain of joints is written, and `mjcf/model.too-deep` reports it.
