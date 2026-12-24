# Projection and planar offset evaluation

Owned by [`crates/cadmpeg-ir/src/eval/projected_curve.rs`](../../crates/cadmpeg-ir/src/eval/projected_curve.rs), [`crates/cadmpeg-ir/src/codec/write/approximation.rs`](../../crates/cadmpeg-ir/src/codec/write/approximation.rs), and [`crates/cadmpeg-ir/src/codec/write/approximation/certified.rs`](../../crates/cadmpeg-ir/src/codec/write/approximation/certified.rs). See also [STEP procedural curve export](../step-procedural-export.md) and [STEP Part 21 format](../formats/step.md).

## Point evaluation

`projection_point` computes closest points on planes, cylinders, spheres, and the positive radial sheet of circular cones when the projection context provides exactly one support surface. It returns `EvaluationFailure::NoValue` for elliptical cones, points on a cylinder axis, sphere centers, cone points outside the positive radial sheet, or contexts with zero or multiple support surfaces.

`offset_point` evaluates the constant offsets that `ProceduralCurveDefinition::plane_offset` returns: `Offset` with a `PlaneNormal` side and `SpatialOffset`, whose normal is its reference direction. It uses the unit vector in the direction of `plane_normal × source_tangent`. Variable distance laws, non-planar offset sides, zero tangents, and tangents parallel to the plane normal return `EvaluationFailure::NoValue`. `PlaneOffset::solve` gives the exact line or circle where the offset has one.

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
| `Projection` / `Offset` | Curved support or non-exact planar offset | Continuous polynomial or positive-weight rational spline | Certified degree-1 `Nurbs` fit, split at source knots |
| `Projection` / `Offset` | Curved support or non-exact planar offset | Discontinuous spline, nonpositive weights, or an offset source with a tangent discontinuity | Omitted (unapproximated) |

Each span of a certified degree-1 B-spline fit satisfies a second-derivative chord bound of `|f''| · h² / 8 <= 0.25 * linear_tolerance` (`TOLERANCE_FRACTION = 0.25`). Fits that reach `MAX_PATCHES` (`1024`) are omitted. Spline sources are certified as described under [Spline source bounds](#spline-source-bounds).

The rows for a constant `Offset` with a `PlaneNormal` side also hold for `SpatialOffset`. An offset curve that states no range and bounds no edge is fitted over the domain of its spline source.

On STEP export, an omitted procedural curve is not written, charging `geometry.carrier-not-written` (or `geometry.construction-carrier-not-written` when construction-only), `geometry.procedural-definition-not-written`, and `topology.edge-curve-unsupported` (with `geometry.curveless-edge-omitted`) on affected edges.

## Spline source bounds

Polynomial and positive-weight rational spline sources use homogeneous derivative
control nets to bound speed, acceleration, and the third derivative. The
homogeneous numerator is measured from the first pole. A common weight scale
sets the largest weight to one. For numerator bounds A[j], weight derivative
bounds W[j], and minimum weight w, the quotient bounds are
B[0] = A[0]/w, B[1] = (A[1] + W[1]B[0])/w,
B[2] = (A[2] + 2W[1]B[1] + W[2]B[0])/w, and
B[3] = (A[3] + 3W[1]B[2] + 3W[2]B[1] + W[3]B[0])/w. Fits split
at source knots. Each span uses the control values whose basis supports overlap
that span. Constant offsets bound the normal-cross-tangent magnitude from
each span secant and the acceleration bound. The normalized direction bound uses
the third derivative and this positive lower bound.

Discontinuous spline sources, nonpositive rational weights, and offset sources
with a tangent discontinuity remain refused. The discontinuity can lie inside the
range or at its end, when the source continues past that end: the source
tangent at the end is then the tangent of the next span. A span whose offset direction or
support projection cannot be bounded within the patch cap remains refused.
