<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# OpenSCAD `.csg` and `.scad` open items

### OS-001. External library resolution and remaining procedural constructs

**Question.** Which remaining procedural constructs beyond bounded `module`, `function`, anonymous closures, `for`, `intersection_for`, `if`/`else`, `let`, `assign`, `children()`, dynamic `$`-scoping, list comprehensions, `render()`, and standard built-ins should lower into neutral CADIR features?

**Known.** The decoder evaluates bounded user-defined `function` and `module` declarations (with default/named/positional arguments and `children()`/`$children`), anonymous `function(params) expr` closures capturing lexical scope, `for`, `intersection_for`, `if`/`else`, `let`, legacy `assign`, list comprehensions (`[for ...]`, `if`, `let`, `each`), `render()` / `echo()` pass-throughs, and standard math/list/type/string/lookup/search built-ins under explicit recursion, iteration, step, and node caps, emitting `openscad/procedural.unevaluated` for unresolved, unsupported, or capped constructs.

**Need.** Define resolution rules for external `include`/`use` libraries and higher-order expression patterns that exceed the current bounded evaluator.

### OS-002. Analytic B-rep lowering for swept/2D-boolean operations and remaining 2D primitives

**Question.** How should `text(...)`, `surface(...)`, `projection(...)`, axis-crossing `rotate_extrude`, and analytic swept representations of twisted/scaled `linear_extrude` lower into neutral CADIR geometry?

**Known.** Zero-twist, unit-scale `linear_extrude` and positive-X `rotate_extrude` (`0 < angle <= 360`) lower `square`, `circle`, anisotropic/sheared `circle` (`PlanarCurve::Ellipse`), `polygon` (with multi-loop `paths`), `offset(r | delta, chamfer)`, 2D `hull()`, and 2D booleans (`union`, `difference`, `intersection`, preserving exact `Circle`/`Ellipse` loops for strict hole punching and using a bounded planar-arrangement overlay for general polygons) into CADIR `Sketch`, `Extrude`, and `Revolve` records. Twisted and/or scaled `linear_extrude` lowers into a watertight, outward-oriented `TessellationMesh::CornerShadedList` with hole-bridged ear-clipped caps. `text`, `surface`, `projection`, `minkowski`, axis-crossing `rotate_extrude`, and singular/knife-edge scales emit `openscad/operation.decode-pending`.

**Need.** Author minimal `.scad` and `.csg` fixtures for `text`, `surface`, `projection`, and axis-crossing `rotate_extrude` to establish exact CADIR lowering rules, and decide when analytic NURBS/swept surfaces should replace watertight tessellations for twisted/tapered extrusions.

### OS-003. Analytic B-rep representation for non-rigid primitives and 3D `hull()`

**Question.** Should sheared boxes, ellipsoidal spheres, elliptical cylinders/cones, and 3D `hull()` remain watertight `TessellationMesh::CornerShadedList` solids or also emit exact planar/NURBS `Body` records?

**Known.** Orthogonal affine transforms on `cube`, isotropic-radial/axial transforms on `cylinder`/`cone`, and uniform transforms on `sphere` absorb into canonical analytic `PrimitiveShape` records with right-handed `FrameValue`. Non-singular sheared `cube`, ellipsoidal/sheared `sphere`, elliptical/sheared `cylinder`/`cone`, and 3D `hull()` over finite primitives lower into watertight, outward-oriented `TessellationMesh::CornerShadedList` solids with winding reversal when `det < 0`. Singular/degenerate transforms and unsupported/coplanar `hull()` inputs emit `openscad/operation.decode-pending`.

**Need.** Decide whether exact 6-face planar `BodyKind::Solid` / NURBS ellipsoid lowering is desired alongside or in place of watertight tessellations.
