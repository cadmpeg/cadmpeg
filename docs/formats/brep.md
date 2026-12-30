<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Open CASCADE BRep (`.brep`, `.brp`)

## 1. Scope and status

Standalone Open CASCADE Technology (OCCT) boundary-representation files store
exact topology, analytic/NURBS/procedural curves and surfaces, parameter-space
curves, composed locations, polygons, and triangulations. Both ASCII text
(`.brep`/`.brp`) and binary streams are supported through the shared
[`cadmpeg-brep`](../../crates/cadmpeg-brep) crate, which is reused by both
[`cadmpeg-codec-brep`](../../crates/cadmpeg-codec-brep) and
[`cadmpeg-codec-freecad`](../../crates/cadmpeg-codec-freecad).

Status: read-only, **L3** (no evaluation of real files is recorded in
[`docs/evaluations.toml`](../evaluations.toml)).

## 2. Dialects and framing

Detection inspects stream bytes independent of the `.brep` or `.brp` filename
extension:

| Dialect | Form | Header line |
| --- | --- | --- |
| `brep:text-v1` | Text | `CASCADE Topology V1, (c) Matra-Datavision` |
| `brep:text-v2` | Text | `CASCADE Topology V2, (c) Matra-Datavision` |
| `brep:text-v3` | Text | `CASCADE Topology V3, (c) Open Cascade` |
| `brep:binary-v1` | Binary | `Open CASCADE Topology V1` |
| `brep:binary-v2` | Binary | `Open CASCADE Topology V2` |
| `brep:binary-v3` | Binary | `Open CASCADE Topology V3` |
| `brep:binary-v4` | Binary | `Open CASCADE Topology V4` |
| `brep:unknown` | Refused | Any other header |

Text streams may begin with the optional `DBRep_DrawableShape` marker followed
by ASCII whitespace before the topology header. Binary streams may contain
leading blank lines before `Open CASCADE Topology V<1..=4>`.

## 3. Section sequence

Both text and binary streams serialize the same eight sections in fixed order:

1. `Locations`
2. `Curve2ds`
3. `Curves`
4. `Polygon3D`
5. `PolygonOnTriangulations`
6. `Surfaces`
7. `Triangulations`
8. `TShapes`

Followed by root shape uses (orientation, 1-based TShape index, optional
location index).

## 4. Geometry and topology transfer

- **Geometry:** Transfers analytic curves (line, circle, ellipse, parabola,
  hyperbola), analytic surfaces (plane, cylinder, cone, sphere, torus), B-spline
  / NURBS curves and surfaces (including periodic knot normalization), trimmed
  and offset curves/surfaces, extrusion and revolution surfaces, and 2D
  parameter-space curves (`Curve2ds`).
- **Topology:** Transfers solids, shells, faces, loops, coedges, edges,
  vertices, points, pcurves, composed `Location` transforms, and face
  triangulations into neutral `CadIr`.
- **Units:** OCCT BRep streams carry no unit metadata. Lengths are assumed to
  be millimeters and charged with `brep/document.units-assumed`.
- **Empty streams:** Empty streams or streams with zero root shape uses emit
  `brep/document.empty`.

## 5. Out of scope

OCCT BRep streams carry no parametric feature history, constraints, sketches,
materials, colors, assembly names, or PMI. See
[`brep-open-items.md`](brep-open-items.md) for open items.
