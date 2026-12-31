<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# OpenSCAD `.csg` and `.scad`

## Overview

An OpenSCAD source file is a UTF-8 plain-text constructive solid geometry (CSG) description. Two syntactic forms share the same lexical grammar:

- **Evaluated CSG tree (`.csg`)**: nested built-in geometry, boolean, matrix transform, extrusion, and grouping invocations with evaluated arguments and no procedural declarations or top-level assignments.
- **Parametric script (`.scad`)**: top-level variable and special-variable assignments, `module` and `function` declarations, `include` and `use` directives, control-flow statements (`if`, `for`, `intersection_for`, `let`, `assign`), parametric transform invocations, and user-defined module calls.

OpenSCAD coordinates are dimensionless. Trigonometric built-in functions (`sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`) and `rotate` angles use degrees.

## Lexical grammar

An optional UTF-8 byte-order mark (`0xEF 0xBB 0xBF`) may open the stream. Whitespace separates tokens.

- **Comments**: single-line `//` through newline and delimited `/* ... */`.
- **Identifiers**: ASCII letter, `_`, or `$` followed by ASCII letters, digits, or `_`. Special variables begin with `$` (`$fn`, `$fa`, `$fs`, `$t`, `$vpr`, `$vpt`, `$vpd`, `$vpf`, `$children`, `$preview`).
- **Numbers**: decimal integers, fractional decimals (including leading-dot decimals such as `.5`), and scientific notation (`e`/`E` with optional `+`/`-`).
- **Strings**: double-quoted UTF-8 text with backslash escapes (`\"`, `\\`, `\n`, `\r`, `\t`).
- **Include paths**: angle-bracket delimited paths `<path>` immediately following `include` or `use`.
- **Modifiers**: prefix characters `*` (disable), `!` (show only), `#` (highlight), and `%` (background) preceding a call statement.

## Statements and declarations

| Construct | Syntax | Semantics |
| --- | --- | --- |
| Include / use | `include <path>`, `use <path>` | References an external `.scad` source file. |
| Assignment | `name = expr;` | Binds a parameter in scope; later assignments to the same name override earlier bindings in that scope. |
| Module declaration | `module name(params) stmt` | Defines a reusable CSG subgraph. |
| Function declaration | `function name(params) = expr;` | Defines a pure expression function. |
| Control flow | `if (cond) stmt [else stmt]`, `for (bindings) stmt`, `intersection_for (bindings) stmt`, `let (bindings) stmt` | Conditional and iterative CSG expansion. |
| Call statement | `[mods] name(args) ( ; \| { stmt* } \| stmt )` | Invokes a built-in or user-defined module over zero or more child statements. |

## Built-in geometry and CSG operators

### 3D primitives

- `cube(size = [x, y, z] | s, center = false)`: axis-aligned box spanning `[0, x] × [0, y] × [0, z]`, or `[-x/2, x/2] × [-y/2, y/2] × [-z/2, z/2]` when `center = true`.
- `sphere(r | d, $fn, $fa, $fs)`: sphere centered on the local origin.
- `cylinder(h, r | d | r1, r2 | d1, d2, center = false, $fn, $fa, $fs)`: cylinder or tapered frustum standing on `z = 0` along `+z`, or centered on `z = 0` when `center = true`.
- `polyhedron(points, faces | triangles, convexity)`: indexed polygonal mesh whose `points` are 3D coordinates and whose `faces` (or legacy `triangles`) list zero-based vertex indices per face.

### 2D primitives and extrusions

- `square(size, center)`, `circle(r | d)`, `polygon(points, paths, convexity)`, `text(...)`, `surface(...)`.
- `linear_extrude(height, center, convexity, twist, slices, scale)` sweeps 2D child geometry along `+z`.
- `rotate_extrude(angle, convexity)` revolves 2D child geometry about `+z`.
- `projection(cut)` projects 3D child geometry onto the `xy` plane.

### Transforms, display, and booleans

- `multmatrix(m)` applies a row-major `4×4` affine matrix (or `3×4` with implicit `[0, 0, 0, 1]` fourth row).
- `translate([x, y, z])`, `rotate([rx, ry, rz])` (`Rz(rz) · Ry(ry) · Rx(rx)` in degrees), `rotate(a, [vx, vy, vz])`, `scale([sx, sy, sz] | s)`, `mirror([nx, ny, nz])`, `resize(...)`, `offset(...)`.
- `color([r, g, b[, a]] | "name" | "#rrggbb[aa]", alpha)` sets display color over child geometry.
- `union()`, `difference()`, `intersection()` combine child solids; in `difference()`, the first child is the target and all subsequent children are subtracted.
- `group()` groups child nodes without introducing a boolean operation.
- `hull()`, `minkowski()`, `render()`, and `import(file, convexity)` represent convex hulls, Minkowski sums, cached rendering hints, and external geometry imports.

## Decoder lowering boundaries

- **Procedural evaluation (`OS-001`)**: `cadmpeg-codec-openscad` performs bounded evaluation of `module` and `function` declarations (including recursion, default/named/positional arguments, lexical regular scope, and dynamic `$`-variable scope), `for`, `if`/`else`, `let`, legacy `assign`, list comprehensions (`[for (...) ...]`, `if`, `let`, `each`), `children()` / `$children` forwarding, and built-in math/list functions (`abs`, `sign`, `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `atan2`, `floor`, `ceil`, `round`, `sqrt`, `exp`, `ln`, `log`, `pow`, `norm`, `len`, `min`, `max`, `concat`, `cross`). Unresolved `include`/`use` references, unknown calls, `intersection_for`, anonymous `function(...)` literals, evaluation errors, and resource-cap violations emit `openscad/procedural.unevaluated`.
- **2D sketch lowering (`OS-002`)**: zero-twist, unit-scale `linear_extrude` (one-sided and `center = true`) and positive-X `rotate_extrude` (`0 < angle <= 360`) lower `square`, `circle`, `polygon` (including multi-loop `paths` oriented CCW outer and CW hole), planar XY affine transforms, and disjoint multi-region groups into neutral CADIR `Sketch`, `SketchEntity`, `Extrude`, and `Revolve` records. Nonzero `twist`, non-unit extrude `scale`, 2D booleans (`difference`, `intersection`), `offset`, `text`, `projection`, overlapping 2D siblings, anisotropic/sheared `circle`, non-rigid outer 3D frames, and axis-crossing revolve profiles emit `openscad/operation.decode-pending`.
- **Non-rigid transforms on analytic primitives (`OS-003`)**: orthogonal affine transforms (anisotropic `scale`, negative `scale`, `mirror`, and orthogonal `multmatrix`) absorb into resized `PrimitiveShape::Box` dimensions with a canonical right-handed `FrameValue`. Isotropic-radial/axial `scale` and reflections absorb into `PrimitiveShape::Cylinder` or `Cone`, and uniform `scale` and reflections absorb into `PrimitiveShape::Sphere`. Ellipsoidal `sphere` scaling, elliptical `cylinder` scaling (`sx != sy`), and sheared `multmatrix` transforms emit `openscad/operation.decode-pending`.
