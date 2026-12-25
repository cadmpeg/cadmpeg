# cadmpeg-codec-solidcraft

`cadmpeg-codec-solidcraft` inspects, decodes, and writes SolidCraft `.sc` and `.solidcraft` designs through [`cadmpeg-ir`][ir].

A SolidCraft design is either a plain JSON document or a ZIP container pairing that document with content-addressed payload blobs and disposable caches. [`SolidcraftCodec`][solidcraft-codec] implements both `Codec` and `Encoder`, while [`SolidcraftEncoder`][solidcraft-encoder] adds optional STEP export for imported geometry.

<!-- generated: capability solidcraft -->

Support: L5 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidcraft-sc-and-solidcraft)).

<!-- /generated: capability solidcraft -->

## Install

```sh
cargo add cadmpeg-codec-solidcraft cadmpeg-ir cadmpeg-core
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_solidcraft::SolidcraftCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("bracket.sc")?;
    let decoded = SolidcraftCodec.decode(&mut input, &DecodeOptions::default())?;

    for loss in &decoded.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", decoded.ir().geometry.bodies.len());
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming geometry. Use `SolidcraftCodec.inspect` with `cadmpeg_core::decode::InspectOptions` to list every container member, inspect its role, and verify each blob against the SHA-256 digest in its name without full model decoding.

## Format and transfer

`SolidcraftCodec` detects designs from content rather than file extensions, classifying each input by encoding (plain JSON or version 1 ZIP container), container marker, and document format version.

Decode reads the document header into source metadata, decodes the final cached model state into neutral B-rep geometry, transfers supported design records and product structure, and retains every container member (or plain JSON document) as a named native record in the `solidcraft` namespace. Any retained family without a neutral representation reports a `solidcraft/*` loss.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_solidcraft::SolidcraftCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("bracket.sc")?;
    let decoded = SolidcraftCodec.decode(&mut input, &DecodeOptions::default())?;

    // Modify supported parameter expressions in decoded.ir().

    let mut output = File::create("bracket-edited.sc")?;
    SolidcraftCodec
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())))?
        .write_to(&mut output)?;
    Ok(())
}
```

Three write paths apply depending on input state and target request:

1. **Replay:** An unedited design with its retained source image replays byte for byte.
2. **In-place edit:** Edits of parameter expressions patch the retained document in place.
3. **Synthesis:** Source-less models, explicit target dialects (`solidcraft:container-1-v87` or `solidcraft:json-v87`), and format-87 designs with any other edit generate a format-87 design; unsupported features are refused by name. A design of an earlier format with any other edit keeps its retained document, and `export:edit.dropped` names each edit that the file does not hold. Suppressed occurrences are left out with a loss, with each component that only they reach. The remaining history becomes STEP imports when it cannot be separated from an omitted component.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Architecture and crate map][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

SolidCraft and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/solidcraft-coverage.md
[docs]: https://docs.rs/cadmpeg-codec-solidcraft
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/solidcraft-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[solidcraft-codec]: https://docs.rs/cadmpeg-codec-solidcraft/latest/cadmpeg_codec_solidcraft/struct.SolidcraftCodec.html
[solidcraft-encoder]: https://docs.rs/cadmpeg-codec-solidcraft/latest/cadmpeg_codec_solidcraft/struct.SolidcraftEncoder.html
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/solidcraft.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidcraft-sc-and-solidcraft
