# cadmpeg-codec-freecad

`cadmpeg-codec-freecad` reads and writes FreeCAD `.FCStd` archives through [`cadmpeg-ir`][ir].

An `.FCStd` file is a ZIP archive whose `Document.xml` stores an application object and property graph, accompanied by text and binary B-rep side entries, GUI state, meshes, drawings, and extension data.

<!-- generated: capability fcstd -->

Support: L5 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#freecad-fcstd)).

<!-- /generated: capability fcstd -->

## Install

```sh
cargo add cadmpeg-codec-freecad cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_freecad::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.FCStd")?;
    let result = FcstdCodec.decode(&mut input, &DecodeOptions::default())?;

    for loss in &result.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", result.ir().geometry.bodies.len());
    Ok(())
}
```

Inspect `result.report().losses` before consuming geometry. Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` for archive metadata without shape decoding. `FcstdCodec::inspect` returns ZIP entries and document version metadata.

Semantic decode accepts `SchemaVersion` 2 (`Features`/`FeatureData`), 3, and 4 (`Objects`/`ObjectData`). An absent `FileVersion` defaults to `0`.

## Format and transfer

The primary envelope is `SchemaVersion=4`, `FileVersion=1`. Transferred content includes text and binary Open CASCADE B-rep side entries, connected topology, sketches, constraints, core PartDesign operations, product links, TechDraw sheets, PMI annotations, meshes, point clouds, embedded assets, and inert extension data. Schema 2 and schema 3 documents decode as preservation inputs.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_freecad::FcstdCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.FCStd")?;
    let result = FcstdCodec.decode(&mut input, &DecodeOptions::default())?;

    // Modify supported fields in the FCStd native graph on result.ir().

    let mut output = File::create("part-edited.FCStd")?;
    FcstdCodec
        .plan(EncodeInput::new(result.ir(), None))?
        .write_to(&mut output)?;
    Ok(())
}
```

Writing operates on the `fcstd` native document graph (`ir.native["fcstd"]`) and patches the retained `Document.xml` in place while repacking retained side entries deterministically with `Document.xml` first. Unedited XML records and named side entries remain intact; checked leaf property edits and side-entry replacements update in place.

`Encoder::plan` reads the codec digest and untyped retained records from `SourceFidelity` when supplied (reporting `NotConsumed`, and recording carried records with `export:source.carried` or `export:source.unchecked`). Output target selection follows the retained FCStd native graph:

| Input state | Write behavior |
| --- | --- |
| Retained `Document.xml` in `ir.native["fcstd"]` | Patches `Document.xml` in place and preserves the declared schema (including schemas 2 and 3). |
| No retained archive entry, with neutral model bodies | Synthesizes `fcstd:schema-4` from neutral topology. |
| No retained archive entry and no neutral model bodies | Fails with `UnsupportedTarget`. |

Optional FreeCAD interop checks run through [`tools/validate_fcstd_interop.py`][interop].

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

FreeCAD and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/freecad_fcstd-coverage.md
[docs]: https://docs.rs/cadmpeg-codec-freecad
[interop]: https://github.com/cadmpeg/cadmpeg/blob/main/tools/validate_fcstd_interop.py
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/freecad_fcstd-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/freecad_fcstd.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#freecad-fcstd
