# Projection and planar offset evaluation

Owned by [`crates/cadmpeg-ir/src/eval/projected_curve.rs`](../../crates/cadmpeg-ir/src/eval/projected_curve.rs), [`crates/cadmpeg-ir/src/codec/write/approximation.rs`](../../crates/cadmpeg-ir/src/codec/write/approximation.rs), and [`crates/cadmpeg-ir/src/codec/write/approximation/certified.rs`](../../crates/cadmpeg-ir/src/codec/write/approximation/certified.rs). See also [STEP procedural curve export](../step-procedural-export.md) and [STEP Part 21 format](../formats/step.md).

## Point evaluation

`projection_point` computes closest points on planes, cylinders, spheres, and the positive radial sheet of circular cones when the projection context provides exactly one support surface. It returns `EvaluationFailure::NoValue` for elliptical cones, points on a cylinder axis, sphere centers, cone points outside the positive radial sheet, or contexts with zero or multiple support surfaces.

`offset_point` evaluates constant planar offsets using the unit vector in the direction of `plane_normal × source_tangent`. Variable distance laws, non-planar offset sides, zero tangents, and tangents parallel to the plane normal return `EvaluationFailure::NoValue`.

## Shared writer approximation

When lowering projection and planar offset curves for export, the shared writer approximator (`exact_projection_or_offset` and `certified::fit`) selects either an exact carrier or a certified degree-1 B-spline fit:

| Procedural form | Support surface | Source curve | Emitted carrier |
| --- | --- | --- | --- |
| `Projection` | `Plane` | `Nurbs` | Exact `Nurbs` (preserves knots and weights; control points projected) |
| `Projection` | `Plane` | `Circle`, `Ellipse` | Exact `Ellipse` or `Line` |
| `Projection` | `Plane` | `Line` | Exact `Line`, or degree-1 `Nurbs` if the projected line degenerates |
| `Projection` | `Cylinder`, `Sphere`, circular `Cone` | `Line`, `Circle`, `Ellipse` | Certified degree-1 `Nurbs` fit |
| `Offset` (constant, `PlaneNormal`) | — | `Line` | Exact `Line` |
| `Offset` (constant, `PlaneNormal`) | — | `Circle` (axis parallel to plane normal) | Exact `Circle` |
| `Offset` (constant, `PlaneNormal`) | — | `Ellipse` (axis parallel to plane normal) | Certified degree-1 `Nurbs` fit |
| `Projection` / `Offset` | Curved support or non-exact planar offset | General spline (`Nurbs` or other) | Omitted (unapproximated) |

Each span of a certified degree-1 B-spline fit satisfies a second-derivative chord bound of `|f''| · h² / 8 <= 0.25 * linear_tolerance` (`TOLERANCE_FRACTION = 0.25`). Fits that reach `MAX_PATCHES` (`1024`) are omitted. General spline source curves remain omitted for curved support projections and non-exact planar offsets until source derivative bounds and span breaks are available to certify their error.

On STEP export, an omitted procedural curve is not written, charging `geometry.carrier-not-written` (or `geometry.construction-carrier-not-written` when construction-only), `geometry.procedural-definition-not-written`, and `topology.edge-curve-unsupported` (with `geometry.curveless-edge-omitted`) on affected edges.
