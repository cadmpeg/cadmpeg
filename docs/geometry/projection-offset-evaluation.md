# Projection and planar offset evaluation

The model point evaluator computes closest points on planes, cylinders, spheres,
and the positive radial sheet of circular cones. It refuses the axis of a
cylinder, the center of a sphere, and cone points outside that sheet. Elliptical
cones remain unsupported. One support surface must be present in the projection
context.

A constant planar offset uses the unit vector in the direction of the plane
normal crossed with the source tangent. A zero tangent or a tangent parallel to
the normal has no offset value. Variable distance laws remain unsupported.

The shared writer approximator preserves projected B-spline knots and weights
on a plane. It emits constant line and circle offsets as analytic carriers.
Plane-projected circles and ellipses use ellipse or line carriers.
Line, circle, and ellipse projections on cylinders, spheres, and circular cones
use degree-one B-spline fits. Constant planar ellipse offsets use the same fit.
Each span has a second-derivative chord bound at one quarter of the model linear
tolerance. A fit that reaches the patch cap remains refused.

General spline source curves remain refused for curved support projections and
nonexact planar offsets. These cases require source derivative bounds and span
breaks before the writer can certify their error.
