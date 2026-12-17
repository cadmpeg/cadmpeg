# cadmpeg-codec-pvz

`cadmpeg-codec-pvz` decodes PTC Creo View (ProductView) `.pvz` packages into [`cadmpeg-ir`][ir] (read-only).

A `.pvz` package is a ZIP archive containing one `.pvs` assembly/structure member (binary or XML) and `.ol` geometry members.

<!-- generated: capability pvz -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#creo-view-pvz)).

<!-- /generated: capability pvz -->

## Install

```sh
cargo add cadmpeg-codec-pvz cadmpeg-ir cadmpeg-core
```

## Inspect and decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_pvz::PvzCodec;
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::Codec;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("assembly.pvz")?;
    let summary = PvzCodec.inspect(&mut input, &InspectOptions::default())?;
    for entry in &summary.entries {
        println!(
            "{} {} {}",
            entry.role,
            entry.name,
            entry.attributes.get("signature").map_or("-", String::as_str)
        );
    }
    Ok(())
}
```

Call `PvzCodec.decode` with `DecodeOptions` to produce a `CadIr` document and a `DecodeReport`. Inspect `report().losses` before consuming geometry.

## Format and transfer

The codec classifies package dialect from the `.pvs` generation (its binary signature or XML root `version` attribute).

| Detection evidence | Confidence |
| --- | --- |
| First ZIP member is a `.pvs` file with a known binary or XML generation | High |
| A `.pvs` member appears elsewhere in the ZIP | Medium |
| Any other ZIP archive | Low |

Decode reads the `.pvs` structure into product definitions and an expanded occurrence tree, and decodes each referenced `.ol` member into a body containing neutral exact B-rep geometry, display tessellations, and appearances. Lengths convert from metres to millimetres.

When an `.ol` member's exact B-rep stream fails to decode, its tessellation still transfers and the exact stream reports `record.unreadable` or `record.undecoded`. Other unsupported records report `pvz/*` losses.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Format knowledge (no code) draws on `openpvz-rs` by Calum Knott (MIT).

PTC, Creo, Creo View, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-codec-pvz
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_view_pvz-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_view_pvz.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#creo-view-pvz
