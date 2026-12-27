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

It is followed by `(deg_m + 1) * (deg_n + 1)` `SCtrl` control-point lines with homogeneous `Weight` values and zero or more `TrimBy` loop segment lines.

A `Curve` header carries five whitespace-separated fields:

`Curve <handle:hex> <is_exact:0|1> <degree:u32> <surf_a:hex> <surf_b:hex>`

When `is_exact` is `1`, it is followed by `degree + 1` `CCtrl` control-point lines with homogeneous `Weight` values. Zero or more `CurvePt` polyline sample lines follow.
