<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# SolveSpace `.slvs`

## Overview

A SolveSpace `.slvs` file is a line-oriented plain-text parametric CAD document with a three-byte binary prefix. All internal lengths, coordinates, and distances are stored in millimeters. Angles and orientations on normal entities are stored as unit quaternions `(w, vx, vy, vz)`.

## File header

The file begins with 17 fixed bytes followed by `LF` (`0x0A`) or `CRLF` (`0x0D 0x0A`):

| Offset | Length | Value                      |
| ------ | ------ | -------------------------- |
| `0x00` | 3      | `0xB1 0xB2 0xB3`           |
| `0x03` | 14     | ASCII `SolveSpaceREVa`     |
| `0x11` | 1 or 2 | `0x0A` or `0x0D 0x0A`      |

## Record framing

Blank lines separate records. Each record accumulates fields and closes on its commit keyword:

| Record family | Field prefix or sub-records                         | Commit keyword  |
| ------------- | --------------------------------------------------- | --------------- |
| Group         | `Group.<key>=<value>`, multiline `Group.remap={…}`  | `AddGroup`      |
| Param         | `Param.h.v.=<hex>`, optional `Param.val=<f64>`      | `AddParam`      |
| Request       | `Request.<key>=<value>`                             | `AddRequest`    |
| Entity        | `Entity.<key>=<value>`                              | `AddEntity`     |
| Constraint    | `Constraint.<key>=<value>`                          | `AddConstraint` |
| Style         | `Style.<key>=<value>`                               | `AddStyle`      |
| Surface       | `Surface …`, `SCtrl …`, `TrimBy …`                  | `AddSurface`    |
| Curve         | `Curve …`, `CCtrl …`, `CurvePt …`                   | `AddCurve`      |

Handles (`h.v`, `h.v.`, `*.v`, surface IDs, face IDs, curve IDs) are hexadecimal 32-bit unsigned integers. Boolean fields encode false as `0` and true as `1`. Zero-valued floating-point components (`actPoint.*`, `actNormal.*`, `disp.offset.*`, `predef.q.*`) may be omitted and default to `0.0`.

## Group records

Observed `Group.type` numeric codes:

- `5000`: references or 3D sketch group.
- `5001`: sketch-in-plane group (with `Group.activeWorkplane.v` and `Group.subtype`).
- `5100`: extrude group (with `Group.opA.v` and `Group.subtype`).
- `5101`: lathe group.
- `5200`: rotate step/repeat group.
- `5201`: translate step/repeat group.
- `5300`: linked external `.slvs` file group (with `Group.impFile`, `Group.impFileRel`, and `Group.meshCombine`).

`Group.remap={` opens a multiline block containing whitespace-separated remap rows until a line containing `}`.

## Entity records

Observed `Entity.type` numeric codes:

- `2000`, `2001`, `2010`–`2013`: point entities carrying optional `actPoint.x`, `actPoint.y`, and `actPoint.z`.
- `3000`, `3001`, `3010`–`3012`: normal entities carrying `point[0].v` and optional quaternion components `actNormal.w`, `actNormal.vx`, `actNormal.vy`, and `actNormal.vz`.
- `4000`, `4001`: distance entities carrying `actDistance`.
- `5000`–`5002`: face entities carrying optional `actPoint.*` and `actNormal.*`.
- `10000`: workplane entity referencing `point[0].v` and `normal.v`.
- `11000`: line segment referencing `point[0].v` and `point[1].v`.
- `13000`: circle referencing `point[0].v` (center), `normal.v`, and `distance.v` (radius).
- `14000`: circular arc referencing `point[0].v` (center), `point[1].v` (start), `point[2].v` (end), and `normal.v`.

For a normal quaternion `q = (w, vx, vy, vz)`, rotating the basis vector `(1, 0, 0)` yields the circle/workplane `u` axis and rotating `(0, 0, 1)` yields the normal axis.

## Cached surfaces and curves

A `Surface` header carries five whitespace-separated fields:

`Surface <handle:hex> <color:hex> <face_id:hex> <deg_m:u32> <deg_n:u32>`

It is followed by `(deg_m + 1) * (deg_n + 1)` `SCtrl` control-point lines with homogeneous `Weight` values:

`SCtrl <i:u32> <j:u32> <x:f64> <y:f64> <z:f64> Weight <w:f64>`

and zero or more `TrimBy` loop segment lines:

`TrimBy <curve_handle:hex> <backwards:0|1> <start.x> <start.y> <start.z> <finish.x> <finish.y> <finish.z>`

The decoder lowers rational Bézier surfaces with `deg_m` and `deg_n` in `{1, 2}` into neutral clamped NURBS surfaces (omitting weights when all weights are unit). Closed `TrimBy` loops are chained in 3D, projected into `(u, v)` parameter space using damped Gauss-Newton refinement, classified into outer CCW and inner CW hole loops by signed UV area and containment, and linked to shared `Edge`/`Vertex` topology via `radial_next` rings across faces sharing a `Curve` handle. Connected faces are consistently oriented across 2-manifold shared edges; closed orientable 2-manifold shells with non-zero enclosed volume are promoted to `BodyKind::Solid` (with positive signed volume), and open shells remain `BodyKind::Sheet`. Unsupported degrees, missing/malformed control rows, or open/discontinuous trim loops emit `slvs/surface.decode-pending`. A loop crosses itself or another where curves pass through each other by more than the chords by which they are tested can differ from them. Only Bezier curves on a flat surface whose parameters are affine are tested. A hole inside another hole is kept and charges `slvs/surface.hole-inside-hole`.

A `Curve` header carries five whitespace-separated fields:

`Curve <handle:hex> <is_exact:0|1> <degree:u32> <surf_a:hex> <surf_b:hex>`

When `is_exact` is `1`, it is followed by `degree + 1` `CCtrl` control-point lines with homogeneous `Weight` values:

`CCtrl <i:u32> <x:f64> <y:f64> <z:f64> Weight <w:f64>`

Exact curves of degree `1` or `2` lower into neutral clamped NURBS curves on `[0, 1]`. When `is_exact` is `0`, `CurvePt` sample lines lower into neutral `PolylineCurve` records when at least two valid sample points are present. Unsupported degrees, malformed rows, duplicate handles, or curves unattached to any trimmed face emit `slvs/curve.decode-pending`.

## Parametric design, constraints, and styles

- `Param` records lower into scope-level `DesignParameter` entries (`Expression::Source` for finite numeric values without an inferred quantity kind, `ParameterDefinition::Unset` when absent).
- `Group` records with verified types lower into timeline features: `5000` to `SpatialSketch`, `5001` to planar `Sketch` with a frame derived from the referenced workplane entity (`10000`) and normal quaternion, `5100` to `Extrude`, and `5101` to `Revolve` referencing `opA.v`. Groups `5200` (rotate) and `5201` (translate) and unverified `Request.type` records remain reported via `slvs/design.decode-pending`. Unverified depth/boolean/axis fields on `5100`/`5101` are left unset and noted via `slvs/design.decode-pending`.
- Verified constraint type `30` (point-to-point distance with `ptA.v`, `ptB.v`, and `valA`) lowers into `SketchConstraint` (`SketchRelation::Distance` in millimeters). All other or unresolvable constraints emit `slvs/constraints.decode-pending`.
- `Style` records lower `name` and `visible` into `PresentationLayer` records and `color` (packed `0x00BBGGRR`), `width`, and `exportable` into `Appearance` records. Unmapped style keys (such as `widthAs` or stipple/text fields) or missing handles emit `slvs/style.decode-pending`.
