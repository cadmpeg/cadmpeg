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
with a tangent discontinuity remain refused. A span whose offset direction or
support projection cannot be bounded within the patch cap remains refused.
