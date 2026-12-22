# cadmpeg-measure

`cadmpeg-measure` provides geometric measurement and model-space comparison for decoded [`cadmpeg-ir`][ir] models.

It computes carrier parameters, trimmed surface areas, boundary and seam lengths, bounding boxes, closed-body volumes, centroids, second moments of volume, mass properties, and orientation checks across bodies, faces, edges, surfaces, and assembly occurrences.

Every reported quantity includes a unit, evaluation method, numeric error bound, and model uncertainty, or an unavailable status with a pinned reason code and category. The full contract is defined in [docs/measurement.md][measurement].

## Install

```sh
cargo add cadmpeg-measure cadmpeg-ir cadmpeg-core
```

## Measure a model

```rust
use cadmpeg_measure::{MeasureInput, MeasureOptions, Measurer, Selection};

let cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
let arena = cadmpeg_core::decode::DecodeArena::new();
let policy = cadmpeg_core::decode::DecodePolicy::service();
let ctx = cadmpeg_core::decode::DecodeContext::for_loaded_input(&arena, &policy, 0)
    .expect("context");

let input = MeasureInput {
    ir: &cube,
    fidelity: None,
    geometry_transferred: true,
};
let report = Measurer::new(input, MeasureOptions::default())
    .measure(&ctx, &Selection::default())
    .expect("measured");
ctx.finish_session().expect("session");

let volume = report.bodies()[0]
    .volume()
    .as_ref()
    .and_then(|v| v.measured());
assert!((volume.expect("volume").value().value.get() - 1000.0).abs() < 1.0e-9);
```

## Measure a design state

- **`body_boxes`:** gives the box of each body of the current model.
- **`state_body_boxes`:** gives the box of each body of a resolved design state, from the records of `CadIr::evaluation_resolver` or `CadIr::resolved_evaluation_state`. Occurrence placements and the state's `poses()` are not applied.
- **`state_document`:** gives the document that `Measurer` reads for the other quantities of such a state, such as volumes.

## Compare models and check invariants

- **`cadmpeg_measure::compare::compare`:** compares two measured models in model space without relying on entity IDs (exposed in the CLI as `cadmpeg diff A B --geometry`).
- **`check_findings` / `findings`:** runs a bounded geometric check for coedge ring order, pcurve order, face orientation, and closed-body volume consistency (used by `cadmpeg check`).
- **`declared_findings`:** compares stored geometric validation properties against measured values.

Measurement acts as an independent oracle on decoded output. Decoders and encoders select layouts, carriers, and orientations from format semantics; the sole codec call permitted by source policy is `body_boxes` during Fusion `.f3d` export.

## Documentation

- [API documentation][docs]
- [Measurement contract][measurement]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-measure
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[measurement]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/measurement.md
[repo]: https://github.com/cadmpeg/cadmpeg
