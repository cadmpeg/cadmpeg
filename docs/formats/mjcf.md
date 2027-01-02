<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# MuJoCo MJCF `.xml`, `.mjcf` format specification

## 1. Scope

MJCF is the XML model format of the MuJoCo simulator, documented in its [XML reference](https://mujoco.readthedocs.io/en/stable/XMLreference.html). A model is a tree of bodies with joints, masses, and collision geometry. It states no exact geometry and no design history.

cadmpeg writes MJCF (§3) and reads single-file MJCF models into neutral CADIR (§2). The records that the source does not state come from [`simulation.md`](../simulation.md), with or without `--simulation`.

## 2. Reading

The root element of a model is `mujoco`, in no namespace. MJCF states no version. The decode records the attribute `model` of the root and counts the elements `body`, `joint`, `geom`, `mesh`, and `actuator` in `source.attributes`.

The reader converts MJCF metres to canonical CADIR millimetres (lengths × 10³, moments of inertia × 10⁶), preserving kilograms, seconds, and radians, and lowers:

- **`<compiler>` & `<option>`:** `angle` (`degree` default, or `radian`), `eulerseq` (default `xyz`, lowercase intrinsic / uppercase extrinsic), `coordinate` (`local` or `global`), `autolimits` (default `true`), `inertiafromgeom` (`auto` default, `true`, or `false`), `inertiagrouprange` (default `0 5`), and `gravity` (into `PhysicsScene`).
- **`<default>` inheritance:** nested `<default class="...">` hierarchies for `geom`, `joint`, `site`, `camera`, `material`, `mesh`, `tendon`, `equality`, and actuators (`general`, `position`, `velocity`, `motor`), with `childclass` propagation down `<body>` subtrees.
- **`<asset>`:** `<material>` into `Appearance` records (`rgba`, `specular`, `shininess`, `reflectance`, `emission`) and inline `<mesh vertex="..." face="..." scale="..."/>` into `Tessellation` meshes. External `<mesh file="..."/>` references emit `mjcf/mesh.external-not-read`.
- **`<worldbody>`:** nested `<body>` trees (bounded by explicit depth and element caps) into `ProductDefinition` + `Occurrence` placements (world coordinates in mm) resolving `pos`, `quat`, `euler`, `axisangle`, `xyaxes`, and `zaxis`. `<inertial>` (`pos`, orientation, `mass`, `diaginertia`, or `fullinertia` via symmetric eigendecomposition) lowers into `MassProperties`. Under `inertiafromgeom` (`auto` when `<inertial>` is omitted, or `true` always), body mass, center of mass, and principal inertia tensor are derived analytically from `box`, `sphere`, `cylinder`, `capsule` (cylinder plus two hemispherical end-caps via Steiner's theorem), `ellipsoid`, `fromto`, and closed inline `mesh` (signed-tetrahedron volume, center of mass, and covariance inertia tensor) geoms within `inertiagrouprange`, using per-geom `mass` or `density` (default 1000 kg/m³). Uncomputable candidate geoms (such as `plane`-only or unresolved external meshes) emit `mjcf/inertia.not-derived`. Static direct children of `<worldbody>` are grounded; moving bodies carry `RigidBody` records and root chains carry `Articulation` records.
- **`<camera>` & `<site>`:** `<camera>` lowers into CADIR `SavedView` records (`fovy` in degrees or orthographic height, `MuJoCo` local `-Z` look / `+Y` up convention, `targetbody` / `targetbodycom` look-at resolution, at most one `home` view). `<site>` (including `fromto`) lowers into `DatumElement::Frame` features with metadata in `source_settings` and `native_options`.
- **`<geom>`:** `box`, `sphere`, `capsule` (exact `ColliderShape` primitives, including `fromto`), `cylinder`, `ellipsoid`, `plane` (lowered to triangle meshes + colliders), and inline `mesh` (transformed to body frame in mm + convex-hull collider). `contype`/`conaffinity` zero disables the collider; `group="3"` marks hidden geometry; `friction` creates a `PhysicalMaterial`; `material`/`rgba` create deduplicated `AppearanceBinding` records. Unsupported geom types (such as `hfield` or `sdf`) emit `mjcf/geom.unsupported`.
- **`<joint>` & `<freejoint>`:** `hinge`, `slide`, and `ball` joints lower into design `Joint` features (`JointMotion::Revolute`, `Slider`, `Ball`) with `pos`, `axis`, `ref`, and `range` (respecting `autolimits` and `limited`). Passive parameters (`damping`, `stiffness`, `armature`, `frictionloss`, `springref`) are retained in `native_options`. Nested bodies with no joint carry a `JointMotion::Rigid` joint. `<freejoint>` bodies remain ungrounded.
- **`<equality>` & `<actuator>`:** linear `<equality><joint joint1="..." joint2="..." polycoef="..."/></equality>` lowers into `JointKind::Coupling` (`Coupling::Linear`), accounting for `ref` and unit conversions. `<equality><weld>` lowers into a `JointMotion::Rigid` closed-loop constraint using `relpose` (or initial configuration) and optional `anchor`; `<equality><connect>` lowers into a `JointMotion::Ball` closed-loop constraint at `anchor` (`body2` defaults to `world`). `<general>`, `<position>`, `<velocity>`, and `<motor>` actuators (with `<keyframe><key name="initial" ctrl="..."/></keyframe>` targets) lower into `JointDrive` records.
- **`<tendon>`, `<contact>`, & `<sensor>`:** `<tendon><fixed>`, `<contact><exclude>`, `<contact><pair>`, and `<sensor>` elements are recorded as structured `SourceAttribute` entries on `AttributeTarget::Document`.

External `<include file="..."/>` emits `mjcf/include.not-followed`. Unsupported `<equality>` forms (non-linear `polycoef`, `distance`, `flex`, `tendon`, or missing references) emit `mjcf/equality.unsupported`. Non-`fixed` `<tendon>` elements (such as `<spatial>`) and `<contact>` elements other than `<exclude>`/`<pair>` emit `mjcf/element.unsupported`. Invalid numeric, orientation, or reference attributes emit `mjcf/attribute.invalid`. `mjcf/model.decode-pending` is no longer emitted when a model is decoded.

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

**Depth.** The XML reader of MuJoCo takes at most 496 bodies nested in one another. When a model would exceed that depth, the writer cuts deep chains into separate trees under `worldbody` (each starting with a `freejoint` at its composed world pose) and rejoins them with stiff `equality/weld` constraints so every `body` stays within 496 levels. A cut on a moving joint places a second body `LINK:JOINT` on the parent (within the 496-body limit) carrying the original joint freedoms and divides the link's mass and inertia equally across its bodies, just as for a closing loop; a cut on a rigid joint welds the parent and link directly without a second body. Models within 496 nested bodies are unchanged. Because welds are slightly soft, `mjcf/model.too-deep` reports the original depth and number of cuts and notes URDF as an alternative when an uncut tree without welds is preferred.
