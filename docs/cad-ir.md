<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# cadmpeg IR (`.cadir.json`)

`CadIr` is the versioned product representation shared across decoders, validators, diffing, measurement, and encoders. The wire version is `"12"` and changes independently of crate versions ([version policy](cadir-v11.md#36-version-policy)).

- [CADIR v12 specification](cadir-v11.md) defines the wire contract.
- [Annex A](cadir-v11-annex-a.md) and [Annex B](cadir-v11-annex-b.md) define record and sidecar schemas.
- [Upgrading from CADIR 11](#upgrading-from-cadir-11) and [upgrading from CADIR 10](upgrading-to-cadir-11.md) summarize breaking changes for saved documents and callers.

## Document layers

- `geometry`: current B-rep topology and geometric carriers.
- `model`: product definitions, occurrences, tessellations, presentation, appearances, physics, assets, drawings, and PMI.
- `design`: scopes, containers, features, sketches, parameters, programs, publications, configurations, and stored evaluations.
- `process`: manufacturing setups, operations, tooling, programs, toolpaths, and process states.
- `native`: format-specific records in namespaces keyed by codec ID.

The required `scope` object has three boolean flags: `model`, `design`, and `process`. An enabled (`true`) class contains populated or meaningfully empty arenas, whereas a disabled (`false`) class has empty arenas. Enabling `process` requires `design`, and enabling `design` requires `model`. Validation reports scope violations.

| Decode depth | `scope.model` | `scope.design` | `scope.process` |
| --- | --- | --- | --- |
| `Container` | `false` | `false` | `false` |
| `Geometry` | `true` | `false` | `false` |
| `Design` | `true` | `true` | `true` when manufacturing data is decoded; `false` otherwise |

Source fidelity (annotations and retained records) is stored in a separate decode sidecar (`<stem>.fidelity.json`). [Reproduction bundles](repro-bundles.md) wrap a fragment document together with reproduction metadata.

## Identity and order

Entity IDs use the form `<format>:<scope>:<kind>#<key>`, and every arena is sorted lexicographically by ID. Design containers record construction order (ordered containers list members in sequence, while unordered containers store sets), and parameter and configuration positions define display order. Distinct stored states may share topology IDs for corresponding entities, whereas every resolved state requires unique topology IDs ([section 2.2](cadir-v11.md#22-identity-and-order)).

## Geometry, design, and units

The topology hierarchy descends through body, region, shell, face, loop, coedge, edge, vertex, and point, with topology records referencing geometric carriers by ID. Current geometry is stored in `geometry`, while stored historical states are stored in `design.evaluations` as base-plus-delta records. Design record invariants are specified in [part 5](cadir-v11.md#5-the-design-layer) and the feature vocabulary in [part 6](cadir-v11.md#6-feature-vocabulary).

Canonical units are millimetres, radians, kilograms, and seconds. Document tolerances and per-entity overrides specify geometric deviation ([section 2.3](cadir-v11.md#23-units-and-tolerances); validation rules are in [part 10](cadir-v11.md#10-validation)).

## Upgrading from CADIR 11

CADIR 12 adds seven lists: `design.welds`, `design.cable_routes`, `design.motion_studies`, `design.motion_traces`, `design.contact_sets`, `design.configuration_rules`, and `model.saved_views` ([version policy](cadir-v11.md#36-version-policy)). No other arena path changes.

cadmpeg reads version 12 only. It refuses `.cadir.json` files and command reports of version 11, ignores `<stem>.fidelity.json` sidecars of version 11, and has no migration. Keep the source CAD files and decode them again:

```sh
cadmpeg dump bracket.f3d -o bracket.cadir.json
```

A release that reads version 11 refuses version 12 documents. Use one release to write and to read them.

## JSON Schema

`cadmpeg_ir::cadir_json_schema()` emits the JSON Schema behind the `schema` feature. The committed document schema is at [`cadir.schema.json`](../crates/cadmpeg-ir/schema/cadir.schema.json) (embedded as `cadmpeg_ir::CADIR_JSON_SCHEMA`), and the decode sidecar schema is at [`decode-sidecar.schema.json`](../crates/cadmpeg-ir/schema/decode-sidecar.schema.json).
