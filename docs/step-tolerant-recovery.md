# STEP pcurve recovery

STEP export recovers a missing edge carrier from retained pcurves. An unknown carrier is also eligible when the edge has a tolerance. Recovery keeps the source document unchanged. A failed recovery keeps the source edge carrier.

Exact compositions use analytic curves or exact NURBS curves. Other line, circle, ellipse, parabola, hyperbola and B-spline pcurves on planes, cylinders, cones, spheres and NURBS surfaces use adaptive degree-one B-splines. Each span has a continuous chord error bound. Recovery refuses a fit that requires more than 4096 spans.

The bound for a span of length `h` is `h² / 8` times the largest second derivative of the composition. The second derivative follows from the pcurve derivative bounds on the span and the surface partial bounds on the parameter box that the span covers. B-spline pcurve bounds come from the Bezier control polygon of the span, and spans end at pcurve knots. NURBS surface partial bounds come from the control nets of the patches, restricted to the parameter box. Where a surface knot lets a first partial jump, the bound is `h / 2` times the largest first derivative. A line on a NURBS surface uses the positive-weight rational Bernstein residual hull after restriction to the parameter line and subdivision at surface knots.

STEP can replace a procedural carrier with an approximate solved cache when its cache-fit contract exceeds the edge tolerance. Replacement requires an exact or bounded composition and a parameter where the old cache differs from the replacement by more than twice the tolerance. A failed comparison retains the source carrier.

Compositions without a continuous bound use the shared sampled spline fitter. These are the other pcurve forms, the other surface types, a B-spline pcurve with a non-positive weight, a B-spline pcurve range outside its knot domain, and a pcurve span on a NURBS surface without a finite bound, such as a line that crosses the seam of a periodic surface. An edge tolerance selects the fit limit in model length units. An edge without a tolerance uses the document fit limit. STEP writes retained pcurves through PCURVE and SURFACE_CURVE.
