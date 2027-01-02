# cadmpeg-codec-catia

`cadmpeg-codec-catia` decodes CATIA V5 `.CATPart` files into [`cadmpeg-ir`][ir]. A design-depth decode retains the original CATPart for byte-for-byte replay. The writer can also patch selected dimensions in retained parts. It cannot create a part from another format.

Recognizes the `V5_CFV2` container layouts used by `.CATPart` documents and decodes supported analytic and NURBS geometry, B-rep topology, scalar formula parameters, design records, and presentation attributes.

<!-- generated: capability catia -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#catia-v5-catpart)).

<!-- /generated: capability catia -->

## Install

```sh
cargo add cadmpeg-codec-catia cadmpeg-ir
```

## Replay an unchanged part

```sh
cadmpeg convert part.CATPart -o copy.CATPart
```

For a round trip through CADIR, keep the `.cadir.fidelity.json` sidecar beside the unchanged `.cadir` file. The sidecar contains the complete original file. Geometry-only decodes do not retain the replay image.

## Edit a dimension

Use `cadmpeg query params part.CATPart` to find the parameter. For a pad with a driving parameter named `Length`, run

```sh
cadmpeg edit part.CATPart --set Length=35mm -o edited.CATPart
```

Open the output in CATIA and run **Update** before measuring or exporting it. The saved body can still show the old geometry until CATIA rebuilds it.

The writer accepts positive millimetre literals in supported pad and pocket limits and circle radius constraints. It refuses other edits, including changes to the feature tree or suppression state.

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

When shared edges, vertices, or procedural sheet surfaces require alignment or spline approximation to produce valid neutral topology, the decoder applies bounded tolerances and records each decision (`source.*`, `topology.*`, `geometry.*`) in `DecodeReport::losses`. This covers pcurve and affine vertex reconciliation across neighboring faces, inferred trim intervals and endpoint station readings, bounded extensions and sample-checked B-spline fits for ruled, rolling-ball, and offset sheet surfaces, and inferred edge accuracy on planar boundaries. Because STEP export uses the tighter document linear tolerance as global uncertainty, STEP readback can reject boundaries that rely on wider per-edge tolerances; see [the CATIA V5 specification][spec] for exact bounds and loss codes.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

CATIA V5 and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia-coverage.md
[docs]: https://docs.rs/cadmpeg-codec-catia
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#catia-v5-catpart
