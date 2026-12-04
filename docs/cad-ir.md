<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# cadmpeg IR (`.cadir.json`)

`CadIr` is the versioned product representation shared by codecs, validation, diffing, and encoders. The current wire version is `"11"`; the crate version moves independently of it ([version policy](cadir-v11.md#36-version-policy)). [CADIR v11](cadir-v11.md) states the wire contract; its [record](cadir-v11-annex-a.md) and [sidecar](cadir-v11-annex-b.md) annexes give schema definitions. [Upgrading from CADIR 10](upgrading-to-cadir-11.md) describes the changes for consumers of saved documents.

## Document layers

- `geometry` holds the current topology and its geometric carriers.
- `model` holds product structure, presentation, physics, assets, drawings, and PMI.
- `design` holds scopes, containers, features, sketches, parameters, programs, publications, configurations, and stored evaluations.
- `process` holds manufacturing setups, operations, tooling, programs, toolpaths, and process states.
- `native` holds format-specific records in namespaces keyed by codec ID.

The required `scope` has `model`, `design`, and `process` booleans. A held class has meaningful arenas, including empty arenas. A class outside scope has empty arenas; process requires design, and design requires model. Container depth holds no class, geometry depth holds model, and design depth holds model and design, and process where the codec reads manufacturing data. Validation reports scope violations.

A decode sidecar holds source fidelity, including annotations and retained records. It is separate from the product document. [Reproduction bundles](repro-bundles.md) have their own documentation.

## Identity and order

IDs have the form `<format>:<scope>:<kind>#<key>`. Arenas are sorted by ID. Construction order is in design containers: an ordered container lists its members in order, and an unordered container holds a set. Parameter and configuration positions state display order. A state can hold a topology record with the same ID as the corresponding record in another state; each resolved state has unique topology IDs. See [§2.2](cadir-v11.md#22-identity-and-order) for the identity rules.

## Geometry and design

The topology hierarchy is body, region, shell, face, loop, coedge, edge, vertex, and point. Topology records reference their geometric carriers. Current geometry is in `geometry`. A design evaluation can hold a stored state as a base and a delta; the current state is outside the evaluations. Design scopes and containers organize the history, and features state operations. The design record types and their invariants are in [part 5](cadir-v11.md#5-the-design-layer); the feature vocabulary is in [part 6](cadir-v11.md#6-feature-vocabulary).

Lengths are millimetres, angles radians, masses kilograms, and time seconds. Document tolerances and per-entity overrides state geometric deviation. See [§2.3](cadir-v11.md#23-units-and-tolerances) for canonical units and [part 10](cadir-v11.md#10-validation) for validation rules.

## JSON Schema

`cadmpeg_ir::cadir_json_schema()` generates the schema with the `schema` feature. Its committed output is [`cadir.schema.json`](../crates/cadmpeg-ir/schema/cadir.schema.json), embedded as `cadmpeg_ir::CADIR_JSON_SCHEMA`. The decode sidecar has a separate [schema](../crates/cadmpeg-ir/schema/decode-sidecar.schema.json).
