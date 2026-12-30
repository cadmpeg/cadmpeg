<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# OpenSCAD `.csg` and `.scad` open items

### OS-001. Procedural module expansion and list comprehension evaluation

**Question.** Which bounded evaluation rules allow user-defined `module` / `function` calls, `for` loops, `if` branches, and list comprehensions (`[for (...) ...]`, `each`) to lower deterministically into neutral CADIR features without embedding an unbounded script runtime?

**Known.** OpenSCAD `.scad` scripts combine declarative top-level parameters with Turing-complete functional expressions, recursive modules, and lexical `$`-scoped dynamic variables. Evaluated `.csg` exports flatten those constructs into static call trees, while raw `.scad` files retain the unexpanded syntax.

**Need.** Author minimal `.scad` parts using recursive modules, dynamic `$` variable shadowing, and nested list comprehensions alongside their exported `.csg` trees, then define deterministic expansion ceilings and loss-boundary rules.

### OS-002. Exact 2D sketch lowering for `linear_extrude` and `rotate_extrude`

**Question.** How should 2D CSG chains (`square`, `circle`, `polygon`, 2D `difference`/`union`/`offset`) inside `linear_extrude` and `rotate_extrude` lower into neutral CADIR `Sketch` profiles and `Extrude`/`Revolve` operations?

**Known.** OpenSCAD allows arbitrary nested 2D boolean trees, `offset(r | delta)`, and non-planar `twist` / anisotropic `scale` modifiers on `linear_extrude`.

**Need.** Author minimal `.scad` and `.csg` files pairing single-contour and multi-contour 2D profiles with `linear_extrude` (zero twist vs nonzero twist) and `rotate_extrude`, then verify mapping to CADIR `Sketch` loops and `Extrude`/`Revolve` options.

### OS-003. Non-rigid transform representation on analytic primitives

**Question.** How should anisotropic `scale`, shear `multmatrix`, and `mirror` transforms applied to analytic primitives (`cube`, `sphere`, `cylinder`) lower into neutral CADIR geometry when a rigid `FrameValue` cannot represent the linear part?

**Known.** Rigid transforms (`det = +1`, orthonormal 3×3 linear part) map directly to `FrameValue`, and `polyhedron` meshes accept arbitrary `4×4` affine matrices with winding reversal when `det < 0`. Non-uniform scaling on a sphere yields an ellipsoid, and mirroring reverses coordinate handedness.

**Need.** Author minimal `.csg` parts combining `cube`, `sphere`, and `cylinder` with anisotropic `scale`, `mirror`, and sheared `multmatrix`, then compare exact B-rep/primitive mappings against CADIR `PrimitiveShape` and `TransformBodies`.
