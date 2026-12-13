# STEP procedural curve export

Edge admission uses the STEP carrier emitter. This includes `OFFSET_CURVE_3D`,
`CURVE_REPLICA`, and `TRIMMED_CURVE`, with recursive source resolution and a
cycle limit. A curve with a solved supported carrier remains admissible.

The shared approximation service fits evaluable procedural curves over their
parameter domain. It checks sample residuals against a fraction of the model
linear tolerance. The existing intersection path evaluates supported surface
intersections against their support surfaces. A failed evaluation or fit keeps
the existing carrier loss. Uncached projection and native offset forms without
an IR evaluator keep that refusal.
