<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# OpenSCAD `.csg` and `.scad` open items

### OS-001. Procedural module expansion and list comprehension evaluation

**Question.** Which remaining procedural constructs beyond bounded `module`, `function`, `for`, `if`/`else`, `let`, `assign`, `children()`, dynamic `$`-scoping, and list comprehensions should lower into neutral CADIR features?

**Known.** OpenSCAD `.scad` scripts combine declarative top-level parameters with Turing-complete functional expressions, recursive modules, and lexical `$`-scoped dynamic variables. The decoder evaluates bounded user-defined `function` and `module` declarations (with default/named/positional arguments and `children()`/`$children`), `for`, `if`/`else`, `let`, legacy `assign`, list comprehensions (`[for ...]`, `if`, `let`, `each`), and standard math/list built-ins (`concat`, `cross`, etc.) under explicit recursion, iteration, step, and node caps, emitting `openscad/procedural.unevaluated` for unsupported or capped constructs.

**Need.** Define resolution rules for external `include`/`use` libraries, `intersection_for` expansion, anonymous function literals, and higher-order expression patterns that exceed the current bounded evaluator.

### OS-002. Exact 2D sketch lowering for `linear_extrude` and `rotate_extrude`

**Question.** How should 2D CSG booleans (`difference`/`intersection`), `offset`, overlapping 2D unions, nonzero `twist`, and tapered extrude `scale` inside `linear_extrude` and `rotate_extrude` lower into neutral CADIR `Sketch` profiles and swept operations?

**Known.** Zero-twist, unit-scale `linear_extrude` (including `center = true`) and positive-X `rotate_extrude` (`0 < angle <= 360`) lower `square`, `circle`, `polygon` (with multi-loop `paths` classified by even-odd nesting into CCW outer and CW hole loops), planar XY affine transforms, and disjoint multi-region groups into CADIR `Sketch`, `Extrude`, and `Revolve` records. Nonzero `twist`, non-unit extrude `scale`, 2D booleans, `offset`, `text`, `projection`, overlapping siblings, anisotropic/sheared circles, non-rigid outer frames, and axis-crossing revolve profiles emit `openscad/operation.decode-pending`.

**Need.** Author minimal `.scad` and `.csg` fixtures for nested 2D booleans, `offset(r | delta)`, nonzero `twist`, and tapered `linear_extrude` `scale` to establish exact CADIR `Sweep` / `ExtrudeDraft` / boolean-sketch mappings.

### OS-003. Non-rigid transform representation on analytic primitives

**Question.** How should ellipsoidal `sphere` scaling, elliptical `cylinder` scaling, and shear `multmatrix` transforms applied to analytic primitives lower into neutral CADIR geometry when no rigid `FrameValue` + `PrimitiveShape` can represent them?

**Known.** Orthogonal affine transforms (anisotropic `scale`, negative `scale`, `mirror`, and orthogonal `multmatrix`) on `cube` absorb into canonical positive `PrimitiveShape::Box` dimensions with a right-handed `FrameValue`. Isotropic-radial/axial `scale` and reflections absorb into `PrimitiveShape::Cylinder`/`Cone`, and uniform `scale` and reflections absorb into `PrimitiveShape::Sphere`. `polyhedron` meshes accept arbitrary `4×4` affine matrices with winding reversal when `det < 0`. Non-uniform sphere scale, elliptical cylinder scale (`sx != sy`), and sheared primitives emit `openscad/operation.decode-pending`.

**Need.** Author minimal `.csg` fixtures combining `sphere`, `cylinder`, and `cube` with non-uniform ellipsoidal/elliptical scale and shear `multmatrix` to decide whether exact NURBS/surface conversion or explicit pending losses apply.
