# STEP procedural curve export

Owned by [`crates/cadmpeg-codec-step/src/export.rs`](../crates/cadmpeg-codec-step/src/export.rs), [`crates/cadmpeg-codec-step/src/loss.rs`](../crates/cadmpeg-codec-step/src/loss.rs), and [`crates/cadmpeg-ir/src/codec/write/approximation.rs`](../crates/cadmpeg-ir/src/codec/write/approximation.rs). See also [Projection and planar offset evaluation](geometry/projection-offset-evaluation.md) and [STEP Part 21 §8 Entity-layer invariants](formats/step.md#8-entity-layer-invariants).

## Procedural curve emission

Edge admission delegates 3D curves to `Builder::emit_curve` and `Builder::emit_procedural_curve`. The writer emits native STEP procedural entities for `Subset` (`TRIMMED_CURVE`), `SpatialOffset` (`OFFSET_CURVE_3D`), and `Replica` under a similarity transform (`CURVE_REPLICA`), recursively resolving source curves up to depth `256` with cycle detection. A procedural curve whose solved carrier is STEP-supported is emitted as that carrier and charges `geometry.procedural-reduced-to-carrier`.

## Approximation and loss reporting

When a curve has neither a STEP procedural entity nor a STEP-supported solved carrier:

- Unsolved `Helix` definitions are fitted as cubic B-splines (`geometry.helix-fitted-to-bspline`) or omitted with `geometry.helix-fit-failed`.
- Evaluable procedural curves and supported surface intersections (`exact_intersection` and `sample_curve` in the shared approximation service) are fitted over their parameter domain and checked against `0.25 * linear_tolerance` (`TOLERANCE_FRACTION = 0.25`), charging `geometry.procedural-sampled-to-bspline`.
- Curves that fail evaluation or fitting—including uncached projection curves and native offset forms without an IR evaluator—are omitted. The writer charges `geometry.carrier-not-written` (or `geometry.construction-carrier-not-written` for construction-only curves) and `geometry.procedural-definition-not-written`, and omits any dependent edges with `topology.edge-curve-unsupported` (along with `geometry.curveless-edge-omitted`).
- If the approximation service hits a session resource ceiling, export fails with `CodecError::ResourceLimit`.
