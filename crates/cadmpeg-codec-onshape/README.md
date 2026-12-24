# cadmpeg-codec-onshape

`cadmpeg-codec-onshape` decodes offline Onshape bundles (`.onshape-bundle`, version 1) into [`cadmpeg-ir`][ir] (read-only).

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

Manifest layout, canonical member paths, consistency rules, units, and resource caps are defined in the [Onshape bundle contract][spec]. Nonempty admitted members embed as document assets; empty members report `container.empty-member`, and non-UTF-8 STEP exports retain final geometry while reporting `onshape/step.source-text-unavailable`.

The codec refuses inputs as unsupported dialects or malformed bundles when:

- the bundle violates ZIP/manifest structure (refused as malformed);
- the schema version is unsupported or `"consistent": false`;
- the archive or manifest exceeds directory or admission bounds; or
- a Part Studio has neither feature history nor a STEP export.

### Part Studios

Each Part Studio defines one root product definition and one ordered design timeline following `features.json` order, including the stored rollback bar (missing or invalid `rollbackIndex` places the bar after the last feature with `onshape/history.rollback-unread`). Suppressed features retain their definitions alongside suppressed state.

Transferred design records:

- **Typed operations:** sketches, extrudes (whole sketch, regions, entities; blind, through all, symmetric, up to next, up to face), thin extrudes, revolves, sweeps, fillets, chamfers, shells, holes, derived Booleans, and offset datum planes.
- **Selections and propagation:** face, edge, and Boolean body picks carry deterministic native IDs; edge picks retain stored sample witnesses; tangent propagation maps to an explicit G1 propagation term. Two-setback chamfers assign the first setback along the loop-aligned face and report `onshape/history.chamfer-side-assumed`.
- **Parameters and constraints:** variables and feature/sketch dimensions project as design parameters with unit declarations and numeric caches where compatible. Unsupported expressions retain source text with `onshape/parameter.expression-text`. Sketch constraints project as design relations on endpoint and center point entities.
- **Derived Part Studios:** record linked stored operations pinning source document, version, and element.
- **Fallbacks:** unprojected features preserve their operation family or type with native parameter options; unprojected parameters mark the feature with `Unstated::Members` and report `onshape/history.parameter-not-projected`.

### Assemblies

A root Assembly defines its scope with a `Joint` feature per mate and a grounded entry per fixed occurrence.

### Error and cap handling

- **Member and table limits:** unreadable, duplicate, encrypted, or stale-microversion members report `onshape/member.unreadable` (first valid member wins). Exceeding member-size, bundle-capacity, expansion, or rollback-table row limits drops the affected member or table with `record.undecoded` while preserving readable geometry or history.
- **STEP and session caps:** unreadable STEP exports retain readable history with `onshape/step.unreadable`, whereas bundles lacking both history and readable geometry fail decode. Session-level expansion, retained-byte, and entity caps fail decode.
- **Geometry and sketch fallbacks:** rollback edges with curves other than line, circle and ellipse, or with incomplete curve fields, keep their IDs with `onshape/topology.edge-geometry-unsampled`, unsupported construction planes report `onshape/plane.not-supported`, and sketches on created planes with unresolved attachment matrices fall back to the support frame with `onshape/sketch.plane-assumed`, and a sketch entity without a usable solved row keeps the geometry of the last edit with `onshape/sketch.solution-unread`.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Onshape and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-onshape
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/onshape-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/onshape.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#onshape-bundle
