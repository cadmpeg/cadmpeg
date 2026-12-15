# cadmpeg-codec-rhino

`cadmpeg-codec-rhino` reads and writes Rhino `.3dm` archives through [`cadmpeg-ir`][ir].

The codec decodes `.3dm` chunk and table streams across archive versions 1 through 90, and performs explicitly versioned source-less writing to archive versions 50, 60, 70, and 80.

<!-- generated: capability rhino -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#rhino-3dm)).

<!-- /generated: capability rhino -->

## Install

```sh
cargo add cadmpeg-codec-rhino cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_rhino::RhinoCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("model.3dm")?;
    let result = RhinoCodec.decode(&mut input, &DecodeOptions::default())?;

    for loss in &result.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", result.ir().geometry.bodies.len());
    Ok(())
}
```

Inspect `result.report().losses` before consuming geometry. Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` for archive metadata without object decoding. `RhinoCodec::inspect` returns chunk and table structure.

## Format and transfer

A `.3dm` archive is a versioned chunk and table stream. Decode frames the object, layer, material, instance, view, settings, and history tables and transfers built-in geometry (points, curves, surfaces, meshes, extrusions, SubD control cages, valid Breps), presentation, product structure, and history records into `CadIr`.

Lengths and length-valued tolerances convert to millimetres. Angles, unit vectors, knots, UV parameters, relative tolerances, and hatch pattern scales retain their native scale. Unsupported records retain identity and bounded raw bytes (or exact length plus SHA-256) as unknown records.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_rhino::RhinoCodec;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::CadIr;

fn write_3dm(ir: &CadIr, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut output = File::create(path)?;
    RhinoCodec::default()
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("rhino:archive-70")),
        )?
        .write_to(&mut output)?;
    Ok(())
}
```

Writing is source-less semantic regeneration targeting archive versions 50, 60, 70, or 80; `SourceFidelity` resolves to `NotConsumed`. Generated archives declare millimetre units.

Writable families:

- points and grouped point clouds (free-vertex bodies);
- lines, polylines, circles, conics, and NURBS curves;
- planes and NURBS surfaces;
- connected manifold planar and NURBS sheet and solid Breps (analytic edges and faces convert to exact rational NURBS forms where required by 3DM);
- standalone triangle meshes (double precision in archives 60 through 80; quantized float vertices in archive 50).

Omitted model domains (features, parameters, sketches, configurations, attributes, appearances, procedural definitions, SubD) report `export:arena.omitted`; retained non-writer native records report `export:native.records-omitted`; empty output reports `export:output.empty`.

CLI equivalents:

```sh
cadmpeg inspect model.3dm
cadmpeg dump model.3dm -o model.cadir.json
cadmpeg convert model.cadir.json -o model.3dm
cadmpeg convert model.cadir.json -o model-v6.3dm --to rhino:archive-60
cadmpeg convert model.cadir.json -o model-v6.3dm --to 60
```

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [openNURBS comparison][opennurbs]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Rhino, openNURBS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-rhino
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/rhino_3dm-open-items.md
[opennurbs]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/rhino_3dm-opennurbs-comparison.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/rhino_3dm.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#rhino-3dm
