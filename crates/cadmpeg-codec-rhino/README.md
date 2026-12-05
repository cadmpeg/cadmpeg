# cadmpeg-codec-rhino

`cadmpeg-codec-rhino` decodes Rhino `.3dm` archives into `CadIr` and encodes
supported `CadIr` documents back to `.3dm`.

<!-- generated: capability rhino -->

Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#rhino-3dm)).

<!-- /generated: capability rhino -->

Bounded source-less native writing to archive 50, 60, 70, and 80 is an extra.

## Install

```sh
cargo add cadmpeg-codec-rhino cadmpeg-ir
```

## Decode

```rust,no_run
use cadmpeg_codec_rhino::RhinoCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::fs::File;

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

The result holds the decoded `CadIr` and a `DecodeReport`. Read
`report.losses` before trusting geometry. Set
`DecodeOptions::depth` to `DecodeDepth::Container` for archive metadata
without object decoding.
`RhinoCodec::inspect` returns chunk and table structure.

## Encode

```rust,no_run
use cadmpeg_codec_rhino::RhinoCodec;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::CadIr;
use std::fs::File;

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

`RhinoCodec` selects the target archive version explicitly. Writing is
source-less semantic regeneration from a narrowly writable IR. `fidelity` is
ignored and resolves to `NotConsumed`. Writable families are points and point
clouds, circles, canonical NURBS curves and surfaces, planes, restricted
planar and NURBS sheet and solid Breps, and triangle meshes. Model content
the archive is not written with (features, parameters, sketches,
configurations, attributes, appearances, procedural definitions, SubD) is left
out and reported as `export:arena.omitted`; an archive that holds no object
reports `export:output.empty`. Retained non-writer namespaces are omitted and named in `export:native.records-omitted`.
Generated archives declare millimetre units. The CLI accepts the same archive-version choice:

```sh
cadmpeg inspect model.3dm
cadmpeg dump model.3dm -o model.cadir.json
cadmpeg convert model.cadir.json -o model.3dm
cadmpeg convert model.cadir.json -o model-v6.3dm --to rhino:archive-60
cadmpeg convert model.cadir.json -o model-v6.3dm --to 60
```

## Data model

A `.3dm` archive is a versioned chunk and table stream. The decoder frames
those tables and transfers built-in object, presentation, product, and history
records into `CadIr`. Lengths and length-valued tolerances become millimetres.
Angles, unit vectors, knot values, UV values, relative tolerances, and hatch
pattern scale keep their native scale.

Records that block faithful transfer land in `DecodeReport::losses`. Named
opaque records retain identity and, within bounds, complete bytes or length
plus SHA-256. Coverage for each archive band lives in the
[format-support profile][support].

## Documentation

- [API documentation][docs]
- [Format support][support]
- [Format notes][spec]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Rhino and other product names are trademarks of their respective owners.
cadmpeg uses them only to identify the file formats this codec targets and is
not affiliated with, endorsed by, or sponsored by any CAD vendor. See the
[clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-rhino
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/rhino_3dm.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#rhino-3dm
