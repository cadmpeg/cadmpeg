# cadmpeg-codec-catia

Read-only decoder for CATIA V5 `.CATPart` files into [`cadmpeg-ir`][ir].

Recognizes the `V5_CFV2` container layouts used by `.CATPart` documents and decodes supported analytic and NURBS geometry, B-rep topology, scalar formula parameters, design records, and presentation attributes.

<!-- generated: capability catia -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#catia-v5-catpart)).

<!-- /generated: capability catia -->

## Install

```sh
cargo add cadmpeg-codec-catia cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_catia::CatiaCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.CATPart")?;
    let decoded = CatiaCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} surfaces, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.ir().geometry.surfaces.len(),
        decoded.report().losses.len(),
    );
    for loss in &decoded.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming geometry. Use `CatiaCodec::inspect` to identify the storage layout and list catalogued logical streams without entity decoding. Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` for container metadata and diagnostics only.

## Format and transfer

A `.CATPart` file starts with an outer `V5_CFV2` container; most files contain a nested `V5_CFV2` directory whose physical extents reconstruct logical streams such as `MainDataStream` and `SurfacicReps`. The decoder identifies the storage variant first and dispatches to the matching record decoder.

Transferred content by layout:

- **Standard nested layout:** analytic and NURBS carrier surfaces, vertices, faces with resolved senses, connected B-rep topology (including reference-closed E5 and float-packed B5 graphs), face-local zero-entity constructions, scalar formula parameters, and supported design and presentation records.
- **Inner-without-directory layout:** A8/B2 carrier records.
- **Unresolved records:** retained in the IR as unknown records with source provenance.

### Boundary reconciliation and sheet fitting

When shared edges, vertices, or procedural sheet surfaces require alignment or spline approximation to produce valid neutral topology, the decoder applies bounded tolerances and records each decision in `DecodeReport::losses`:

- `source.allocation-reference-reading-inferred`: reports allocation-end preference or slot-start fallback when governing sheet geometry has only one valid allocation reading.
- `topology.shared-boundary-reconciled`: aligned pcurves, vertex repair, or shared-edge retry across neighboring faces (0.005 mm seed bound, 0.001 mm lift check).
- `topology.affine-vertex-reconciled`: corroborated affine-mapped edge stations (0.0005 mm station shift, 0.01 mm coincidence bound).
- `topology.trim-interval-from-carrier-bounds`: inferred a scalar trim's varying interval from its plane or cylinder carrier limits.
- `topology.endpoint-station-reading-inferred`: disambiguated compact tag placement on three-lane endpoint stations.
- `geometry.ruled-sheet-extended`: widened an emitted ruled sheet's V window by at most 0.005 mm; names the stored and recovered windows and largest extension.
- `geometry.sheet-surface-fitted`: sample-checked B-spline fits for rolling-ball, ruled, offset, and offset-extrusion sheet surfaces.
- `geometry.rolling-sheet-extended` and `geometry.rolling-ball-rails-adjusted`: bounded rolling-ball section extensions or rail corrections.
- `geometry.parameter-map-accuracy-inferred`: inferred model-space edge accuracy on corroborated planar boundaries. STEP export uses the tighter document linear tolerance as its global uncertainty, so STEP readback may reject boundaries that rely on wider per-edge tolerances.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

CATIA V5 and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia-coverage.md
[docs]: https://docs.rs/cadmpeg-codec-catia
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#catia-v5-catpart
