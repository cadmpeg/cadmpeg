# cadmpeg-codec-ironcad

`cadmpeg-codec-ironcad` decodes IronCAD scene files (`.ics`) and inspects IronCAD 2D drawing files (`.icd`) into [`cadmpeg-ir`][ir] (read-only).

The codec detects IronCAD `.ics` and `.icd` compound containers, enumerates streams, inflates framed payloads, extracts ACIS and Parasolid kernel records from `Brep Data`, decodes part bodies into neutral B-rep topology and geometry, places parts into the scene as product occurrences, and states the shapes of each part as a feature history. For `.icd` 2D drawings, it extracts container summaries, OLE2 document/summary metadata, previews, and sheet/view/referenced-scene metadata while recording explicit typed losses for unmodeled 2D drawing sheets, views, dimensions, and annotations.

<!-- generated: capability ironcad -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#ironcad-ics)).

<!-- /generated: capability ironcad -->

## Install

```sh
cargo add cadmpeg-codec-ironcad cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_ironcad::IronCadCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("scene.ics")?;
    let decoded = IronCadCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming geometry. Use `IronCadCodec.inspect` to list container streams and framed entries without decoding model geometry.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

IronCAD, Parasolid, Spatial ACIS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-ironcad
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/ironcad-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/ironcad.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#ironcad-ics
