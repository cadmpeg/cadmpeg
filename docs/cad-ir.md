<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# cadmpeg IR (`.cadir.json`)

`CadIr` is the versioned product representation shared across decoders, validators, diffing, measurement, and encoders. The wire version is `"12"` and moves independently of the crate version ([version policy](cadir-v11.md#36-version-policy)).

- [CADIR v12 specification](cadir-v12.md) defines the wire contract with the types and rules of [CADIR v11](cadir-v11.md).
- [Annex A](cadir-v11-annex-a.md) and [Annex B](cadir-v11-annex-b.md) define record and sidecar schemas.
- [Upgrading from CADIR 10](upgrading-to-cadir-11.md) summarizes breaking changes for saved documents and callers.

## Document layers

- `geometry`: current B-rep topology and geometric carriers.
- `model`: product definitions, occurrences, tessellations, presentation, appearances, physics, assets, drawings, and PMI.
- `design`: scopes, containers, features, sketches, parameters, programs, publications, configurations, and stored evaluations.
- `process`: manufacturing setups, operations, tooling, programs, toolpaths, and process states.
- `native`: format-specific records in namespaces keyed by codec ID.

The required `scope` object carries `model`, `design`, and `process` booleans. A held class has meaningful arenas (which may be empty); an unheld class has empty arenas. `process` requires `design`, and `design` requires `model`. Container depth holds no class; geometry depth holds `model`; design depth holds `model`, `design`, and `process` when manufacturing data is decoded. Validation reports scope violations.

Source fidelity (annotations and retained records) lives in a separate decode sidecar (`<stem>.fidelity.json`). [Reproduction bundles](repro-bundles.md) wrap a fragment document with reproduction metadata.

## Identity and order

Entity IDs use the form `<format>:<scope>:<kind>#<key>`. Every arena is sorted lexicographically by ID. Construction order lives in design containers (ordered containers list members in sequence; unordered containers hold sets); parameter and configuration positions state display order. Distinct stored states may share topology IDs for corresponding entities, while every resolved state has unique topology IDs ([section 2.2](cadir-v11.md#22-identity-and-order)).

## Geometry, design, and units

Topology hierarchy runs body, region, shell, face, loop, coedge, edge, vertex, and point; topology records reference geometric carriers by ID. Current geometry sits in `geometry`, while stored historical states live in `design.evaluations` as base-plus-delta records. Design record invariants live in [part 5](cadir-v11.md#5-the-design-layer) and the feature vocabulary in [part 6](cadir-v11.md#6-feature-vocabulary).

Canonical units are millimetres, radians, kilograms, and seconds. Document tolerances and per-entity overrides state geometric deviation ([section 2.3](cadir-v11.md#23-units-and-tolerances); validation rules in [part 10](cadir-v11.md#10-validation)).

## JSON Schema

`cadmpeg_ir::cadir_json_schema()` emits the JSON Schema behind the `schema` feature. The committed schema lives at [`cadir.schema.json`](../crates/cadmpeg-ir/schema/cadir.schema.json) (embedded as `cadmpeg_ir::CADIR_JSON_SCHEMA`). The decode sidecar schema lives at [`decode-sidecar.schema.json`](../crates/cadmpeg-ir/schema/decode-sidecar.schema.json).
