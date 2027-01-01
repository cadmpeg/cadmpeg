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

`Encoder::plan` selects the write path from the retained archive and the neutral CADIR design:

| Input state | Write behavior |
| --- | --- |
| Unedited FCStd design decode, with its `SourceFidelity`, to the source dialect | Writes the source file, byte for byte (`verbatim_replay`). |
| Other retained FCStd document | Patches supported leaf properties in `Document.xml` and repacks side entries. Preserves the declared schema, including schemas 2 and 3. A schema-4 document with an edit that the patch does not write is synthesized where synthesis holds its complete design history or, without a history, each body; otherwise the edit stays as stored and reports `export:edit.dropped`. |
| No retained archive, with design history | Synthesizes `fcstd:schema-4` from supported history without cached shapes. For unsupported history, writes the stored bodies as `Part::Feature` objects and reports `fcstd/writer.history-omitted`. Writes an empty document with `export:output.empty` when no body can be written. |
| Geometry-only decode with bodies, or neutral bodies without history or a retained archive | Writes supported topology as `Part::Feature` objects with B-rep side entries in `fcstd:schema-4`. |

Parametric synthesis accepts one design scope. It maps supported parameters to spreadsheet cells, planar sketches and constraints to Sketcher, and blind new-body and cut extrusions to PartDesign pads and pockets. It does not require a stored body. Assemblies, configurations, and suppressed features are outside this subset.

Only synthesis from a design history reports feature mappings in `export.lowering`. An `editable` row identifies a native target feature. The CLI edit tier for `fcstd` remains `unverified_history`.

For retained documents, `Encoder::plan` reads the digests, the archive framing, and untyped records from `SourceFidelity` when supplied. A patch reports `NotConsumed` and marks carried records with `export:source.carried` or `export:source.unchecked`.

FreeCAD is a test oracle, not a runtime dependency. [`scripts/verify-freecad-parametric.py`][parametric] checks cache-free recomputation. Edit cases change a spreadsheet cell and check the rebuilt shape and expression after save and reopen. [`tools/validate_fcstd_interop.py`][interop] checks archive interoperability.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

FreeCAD and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/freecad_fcstd-coverage.md
[docs]: https://docs.rs/cadmpeg-codec-freecad
[interop]: https://github.com/cadmpeg/cadmpeg/blob/main/tools/validate_fcstd_interop.py
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/freecad_fcstd-open-items.md
[parametric]: https://github.com/cadmpeg/cadmpeg/blob/main/scripts/verify-freecad-parametric.py
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/freecad_fcstd.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#freecad-fcstd
