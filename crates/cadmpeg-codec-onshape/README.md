# cadmpeg-codec-onshape

Read-only decoder for offline Onshape bundles (`.onshape-bundle`, version 1) into [`cadmpeg-ir`][ir].

An Onshape bundle is a ZIP archive pairing a manifest, Part Studio or Assembly JSON snapshots (feature list, sketches, rollback topology, mates), and an exported STEP model. `OnshapeCodec` takes a STEP decoder callback (supplied by `cadmpeg-registry`) so both decoders share one resource budget and `DecodeContext`.

<!-- generated: capability onshape -->

Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#onshape-bundle)).

<!-- /generated: capability onshape -->

## Install

```sh
cargo add cadmpeg-codec-onshape cadmpeg-ir cadmpeg-core
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_onshape::OnshapeCodec;
use cadmpeg_codec_step::StepCodec;
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let codec = OnshapeCodec::new(|ctx, view| StepCodec::default().decode_impl(ctx, view));
    let mut input = File::open("studio.onshape-bundle")?;
    let decoded = codec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} features, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.ir().design.features.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming model data. In typical applications, obtain a pre-wired codec through `cadmpeg-registry`.

## Format and transfer

Manifest layout, canonical member paths, consistency rules, units, and resource caps are specified in the [Onshape bundle contract][spec]. Nonempty admitted members embed as document assets; empty members report `container.empty-member`. A STEP export that is not UTF-8 text keeps its final geometry and reports `onshape/step.source-text-unavailable`. An unsupported schema, a manifest with `"consistent": false`, an archive over its directory bound, a manifest over its admission bound, and a Part Studio with no history and no STEP export are refused as an unsupported dialect. Bytes that break the bundle form are refused as malformed.

### Part Studios

Each Part Studio defines one root product definition and one ordered design timeline following `features.json` order, including the stored rollback bar (missing or invalid `rollbackIndex` places the bar after the last feature with `onshape/history.rollback-unread`). Suppressed features retain their definitions alongside suppressed state.

Transferred design records:

- **Typed operations:** sketches, extrudes (whole sketch, regions, entities; blind, through all, symmetric, up to next, up to face), thin extrudes, revolves, sweeps, fillets, chamfers, shells, holes, derived Booleans, and offset datum planes.
- **Selections and propagation:** face, edge, and Boolean body picks carry deterministic native IDs; edge picks retain stored sample witnesses; tangent propagation maps to an explicit G1 propagation term. Two-setback chamfers assign the first setback along the loop-aligned face and report `onshape/history.chamfer-side-assumed`.
- **Parameters and constraints:** variables and feature/sketch dimensions project as design parameters with unit declarations and numeric caches where compatible. Unsupported expressions retain source text with `onshape/parameter.expression-text`. Sketch constraints project as design relations on endpoint and center point entities.
- **Derived Part Studios:** record linked stored operations pinning source document, version, and element.
- **Fallbacks:** unprojected features keep their operation family (or type) with native parameter options; unprojected parameters mark the feature `unstated` with `onshape/history.parameter-not-projected`.

### Assemblies

A root Assembly defines its scope with a `Joint` feature per mate and a grounded entry per fixed occurrence.

### Error and cap handling

- Unreadable, duplicated, encrypted, or stale-microversion members report `onshape/member.unreadable` (first valid member wins).
- Member size, bundle capacity, expansion, and rollback-table row limits drop the affected member or table with `record.undecoded` while keeping readable geometry or history.
- Unreadable STEP exports retain readable history with `onshape/step.unreadable`; bundles with empty history and unreadable final geometry fail decode. Session-level expansion, retained-byte, and entity caps fail decode.
- Rollback edges with unsupported curves retain their IDs with `onshape/topology.edge-geometry-unsampled`. Unsupported construction planes report `onshape/plane.not-supported`; sketches on created planes with unresolved attachment matrices fall back to the support frame with `onshape/sketch.plane-assumed`.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Onshape and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-onshape
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/onshape-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/onshape.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#onshape-bundle
