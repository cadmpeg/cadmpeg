# cadmpeg-codec-alibre

`cadmpeg-codec-alibre` decodes Alibre Design part (`.AD_PRT`), sheet-metal (`.AD_SMP`), assembly (`.AD_ASM`), and drawing (`.AD_DRW`) files into [`cadmpeg-ir`][ir] (read-only).

An Alibre part file is a Microsoft Compound File. The codec detects parts from the `SAB_DATA` and `STEP_DATA` directory streams, decodes the `SAB_DATA` Spatial ACIS binary stream through `cadmpeg-asm` into neutral B-rep geometry, and decodes the `STEP_DATA` Part 21 feature stream into an ordered design timeline of datums, sketches, features, and parameters. An `.AD_ASM` assembly lists its components in `STEP_DATA`; the codec decodes each component file beside the assembly and places it as an occurrence. An `.AD_DRW` drawing omits `SAB_DATA` and carries Alibre drawing workspace markers; the codec extracts its container summary, document metadata, sheet and template records, and external model references, and emits typed losses for unmodeled 2D drawing sheets, views, dimensions, and annotations.

<!-- generated: capability alibre -->

Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#alibre-design-ad_prt-and-ad_asm)).

<!-- /generated: capability alibre -->

## Install

```sh
cargo add cadmpeg-codec-alibre cadmpeg-ir cadmpeg-core
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_alibre::AlibreCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.AD_PRT")?;
    let decoded = AlibreCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming geometry. Use `AlibreCodec.inspect` with `cadmpeg_core::decode::InspectOptions` to list compound streams and their roles without decoding model geometry.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Alibre Design, Spatial ACIS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-alibre
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/alibre-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/alibre.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#alibre-design-ad_prt-and-ad_asm
