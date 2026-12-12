# STEP pcurve recovery

STEP export recovers a missing edge carrier from retained pcurves. An unknown carrier is also eligible when the edge has a tolerance. Recovery keeps the source document unchanged. A failed recovery keeps the source edge carrier.

Exact compositions use analytic curves or exact NURBS curves. Linear pcurves on cylinders and NURBS surfaces use adaptive degree-one B-splines. Each span has a continuous chord error bound. Cylinder spans use the second-derivative bound `radius * angular_span² / 8`. NURBS surface spans use the positive-weight rational Bernstein residual hull after restriction to the parameter line and subdivision at surface knots. Recovery refuses a fit that requires more than 4096 spans.

STEP can replace a procedural carrier with an approximate solved cache when its cache-fit contract exceeds the edge tolerance. Replacement requires an exact or bounded composition and a parameter where the old cache differs from the replacement by more than twice the tolerance. A failed comparison retains the source carrier.

Other compositions use the shared sampled spline fitter. An edge tolerance selects the fit limit in model length units. An edge without a tolerance uses the document fit limit. Continuous certification for nonlinear pcurves and other surface types remains incomplete. STEP writes retained pcurves through PCURVE and SURFACE_CURVE.
