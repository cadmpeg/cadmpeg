# cadmpeg-codec-creo

`cadmpeg-codec-creo` decodes PTC Creo Parametric and Pro/ENGINEER `.prt` files stored in the PSB container (`#UGC:1` and `#UGC:2`) into [`cadmpeg-ir`][ir] (read-only).

The codec detects the PSB signature to distinguish Creo `.prt` files from Siemens NX `.prt` files, enumerates named sections, reports geometry namespace counts and preview presence, and decodes supported geometry, topology, sketches, and design records.

<!-- generated: capability creo -->

Support: L1 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#creo-parametric-prt)).

<!-- /generated: capability creo -->

## Install

```sh
cargo add cadmpeg-codec-creo cadmpeg-ir cadmpeg-core
```

## Inspect and decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_creo::CreoCodec;
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::Codec;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.prt")?;
    let summary = CreoCodec.inspect(&mut input, &InspectOptions::default())?;

    println!("{} sections", summary.entries.len());
    for note in summary.notes {
        println!("{note}");
    }
    Ok(())
}
```

Call `CreoCodec.decode` with `DecodeOptions` to produce a `CadIr` document and a [`DecodeReport`]. Inspect `report().losses` before consuming geometry.

## Format and transfer

A PSB file begins with an ASCII `#UGC:1` or `#UGC:2` header. Legacy files use a `P_OBJECT` body with optional named sections; newer files use a table of contents followed by named binary sections (ND and DEPDB layout families).

Transferred content:

- **Geometry and topology:** complete model-space planes and selected cylinders with connected topology; cones, tori, and spheres when positional or feature construction establishes placement; interpolation and NURBS carriers with complete control bodies; finite reference lines, circles, and ellipses.
- **Tessellation and product structure:** complete named `SolidPrimdata` triangle-strip position arrays as display meshes, plus a root part product and identity occurrence when a unique model-name header is present.
- **Design intent:** placed section sketches and typed features, parameters, and expressions when construction inputs are complete.
- **Retained data:** recognized PSB geometry sections stay attached as unknown records.

Surface prototype parameters describe family templates until placement resolves an instance. Remaining curve families, face bindings, per-instance placements, and feature evaluations report losses in [`DecodeReport`].

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

PTC Creo Parametric, Pro/ENGINEER, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt-coverage.md
[DecodeReport]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.DecodeReport.html
[docs]: https://docs.rs/cadmpeg-codec-creo
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#creo-parametric-prt
