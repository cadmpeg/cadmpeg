# Projection and planar offset evaluation

Owned by [`crates/cadmpeg-ir/src/eval/projected_curve.rs`](../../crates/cadmpeg-ir/src/eval/projected_curve.rs), [`crates/cadmpeg-ir/src/eval/offset_nurbs.rs`](../../crates/cadmpeg-ir/src/eval/offset_nurbs.rs), [`crates/cadmpeg-ir/src/codec/write/approximation.rs`](../../crates/cadmpeg-ir/src/codec/write/approximation.rs), and [`crates/cadmpeg-ir/src/codec/write/approximation/certified.rs`](../../crates/cadmpeg-ir/src/codec/write/approximation/certified.rs). See also [STEP procedural curve export](../step-procedural-export.md) and [STEP Part 21 format](../formats/step.md).

## Point evaluation

`projection_point` computes closest points on planes, cylinders, spheres, and the positive radial sheet of circular cones when the projection context provides exactly one support surface. It returns `EvaluationFailure::NoValue` for elliptical cones, points on a cylinder axis, sphere centers, cone points outside the positive radial sheet, or contexts with zero or multiple support surfaces.

`offset_point` evaluates the constant offsets that `ProceduralCurveDefinition::plane_offset` returns: `Offset` with a `PlaneNormal` side and `SpatialOffset`, whose normal is its reference direction. It uses the unit vector in the direction of `plane_normal × source_tangent`. Variable distance laws, non-planar offset sides, zero tangents, and tangents parallel to the plane normal return `EvaluationFailure::NoValue`. `offset_differential` adds the tangent. The acceleration has no value, because it reads the third derivative of the source.

`PlaneOffset::solve` gives the exact form where the offset has one: the source for a distance of zero, a line for a line, and a circle for a circle whose axis lies within `1e-9` radians of the plane normal.

## Fitted offsets

`offset_nurbs` gives a decoder a solved carrier for an offset without an exact form. It fits a cubic B-spline over the domain of the source (one turn of an ellipse, or the knot domain of a spline) with the parameter of the source, and returns the largest distance that it measured between the two. The carrier is periodic where the source is periodic and the ends of the offset meet. A source without a bounded domain and an offset that jumps at a corner of its source have no fit.

The fit follows cubic patches through samples of the offset. It measures each patch at its ends, its middle, and an eighth from each end, and halves a patch that misses `0.25 * linear_tolerance` (`TOLERANCE_FRACTION = 0.25`). The patches start at the distinct knots of the source. Each span between two knots may take `MAX_PATCHES` (`1024`), and the number of spans has no limit.

## Shared writer approximation

When lowering projection and planar offset curves for export, the shared writer approximator (`exact_projection_or_offset` and `certified::fit`) selects an exact carrier, a certified degree-1 B-spline fit, or a sampled cubic fit:

| Procedural form | Support surface | Source curve | Emitted carrier |
| --- | --- | --- | --- |
| `Projection` | `Plane` | `Nurbs` | Exact `Nurbs` (preserves knots and weights; control points projected) |
| `Projection` | `Plane` | `Circle`, `Ellipse` | Exact `Ellipse` or `Line` |
| `Projection` | `Plane` | `Line` | Exact `Line`, or degree-1 `Nurbs` if the projected line degenerates |
| `Projection` | `Cylinder`, `Sphere`, circular `Cone` | `Line`, `Circle`, `Ellipse` | Certified degree-1 `Nurbs` fit |
| `Offset` (constant, `PlaneNormal`) | — | `Line` | Exact `Line` |
| `Offset` (constant, `PlaneNormal`) | — | `Circle` (axis parallel to plane normal) | Exact `Circle` |
| `Offset` (constant, `PlaneNormal`) | — | Any other solved carrier without a corner | Cubic `Nurbs` fit, as under [Fitted offsets](#fitted-offsets) |
| `Offset` (constant, `PlaneNormal`) | — | A carrier with a tangent discontinuity | Omitted (unapproximated) |
| `Projection` | Curved support | Continuous polynomial or positive-weight rational spline | Certified degree-1 `Nurbs` fit, split at source knots |
| `Projection` | Curved support | Discontinuous spline or nonpositive weights | Omitted (unapproximated) |

Each span of a certified degree-1 B-spline fit satisfies a second-derivative chord bound of `|f''| · h² / 8 <= 0.25 * linear_tolerance`. Fits that reach `MAX_PATCHES` (`1024`) are omitted. Spline sources are certified as described under [Spline source bounds](#spline-source-bounds).

The rows for a constant `Offset` with a `PlaneNormal` side also hold for `SpatialOffset`. An offset curve that states no range and bounds no edge with a range is fitted over the domain of its source.

The tangent discontinuity can lie inside the range or at its end, when the source continues past that end: the source tangent at the end is then the tangent of the next span.

On STEP export, an omitted procedural curve is not written, charging `geometry.carrier-not-written` (or `geometry.construction-carrier-not-written` when construction-only), `geometry.procedural-definition-not-written`, and `topology.edge-curve-unsupported` (with `geometry.curveless-edge-omitted`) on affected edges.

## Spline source bounds

The certified fit of a projection of a polynomial or positive-weight rational
spline uses homogeneous derivative control nets to bound speed and acceleration.
The homogeneous numerator is measured from the first pole. A common weight scale
sets the largest weight to one. For numerator bounds A[j], weight derivative
bounds W[j], and minimum weight w, the quotient bounds are
B[0] = A[0]/w, B[1] = (A[1] + W[1]B[0])/w, and
B[2] = (A[2] + 2W[1]B[1] + W[2]B[0])/w. Fits split at source knots. Each span uses
the control values whose basis supports overlap that span.

Discontinuous spline sources and nonpositive rational weights remain refused. A
span whose support projection cannot be bounded within the patch cap remains
refused.
