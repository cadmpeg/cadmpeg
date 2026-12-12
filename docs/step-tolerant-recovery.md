# STEP pcurve recovery

STEP export recovers a missing edge carrier from retained pcurves. An unknown carrier is also eligible when the edge has a tolerance. Recovery keeps the source document unchanged. A failed recovery keeps the source edge carrier.

Exact compositions use analytic curves or exact NURBS curves. Other compositions use the shared sampled spline fitter. An edge tolerance selects that fit's sampled residual limit in model length units. An edge without a tolerance uses the document fit limit. STEP writes the retained pcurve through PCURVE and SURFACE_CURVE.

The sampled residual is not a continuous error bound. Replacement of approximate carriers and certification between samples remain incomplete.
