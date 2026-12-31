# cadmpeg-codec-xt

`cadmpeg-codec-xt` decodes and writes standalone Parasolid transmit files through [`cadmpeg-ir`][ir].

A transmit file begins with a text preamble whose `FORMAT` key identifies the stream form. Neutral-binary files (`.x_b`, `.xmt_bin`) decode through the shared Parasolid driver in [`cadmpeg-parasolid`][parasolid] into boundary topology, carriers, attributes, and groups; text files (`.x_t`, `.xmt_txt`) convert into neutral-binary streams and decode through the same driver. Encoding synthesizes `xt:transmit-binary` files (`.x_b`, `.xmt_bin`) containing a `FORMAT=binary` preamble, one neutral-binary transmit stream holding all bodies in a single partition, and `ASSEMBLY`, `INSTANCE`, and `TRANSFORM` records for the occurrence tree.

<!-- generated: capability xt -->

Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#parasolid-transmit-files)).

<!-- /generated: capability xt -->

## Install

```sh
cargo add cadmpeg-codec-xt cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_xt::XtCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.x_b")?;
    let decoded = XtCodec.decode(&mut input, &DecodeOptions::default())?;

    for loss in &decoded.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", decoded.ir().geometry.bodies.len());
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming geometry. `XtCodec::inspect` summarizes preamble metadata and stream framing without decoding geometry.

## Format and transfer

Transmit preambles store banner lines and `**PART<n>;` entries as source attributes (`preamble.<n>.<KEY>`). Parasolid lengths convert from metres to millimetres in `CadIr`, while directions, angles, knots, weights, and UV parameters keep their native scale.

`ASSEMBLY`, `INSTANCE`, and `TRANSFORM` records map to product definitions and occurrences. Assumed assembly groupings, schema-field fallbacks, edge re-anchoring, and unframed or truncated streams report explicit `xt:*` losses in `DecodeReport`.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_xt::XtCodec;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::CadIr;

fn write_xb(ir: &CadIr, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut output = File::create(path)?;
    XtCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("xt:transmit-binary")))?
        .write_to(&mut output)?;
    Ok(())
}
```

CLI equivalents:

```sh
cadmpeg inspect part.x_b
cadmpeg dump part.x_b -o part.cadir.json
cadmpeg convert part.prt -o part.x_b --to xt
```

Writing synthesizes `xt:transmit-binary` (`FORMAT=binary`) using metre coordinates and a base-13006 transmit stream. Constructs or metadata that the transmit stream cannot represent (such as omitted tessellations, fitted polar pcurves, dropped names, or unreferenced carriers) report `xt:writer.*` losses in `ExportReport`.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Parasolid transmit-stream specification][spec]
- [Open items][open-items]
- [Architecture and crate map][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Parasolid and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-codec-xt
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/parasolid-open-items.md
[parasolid]: https://docs.rs/cadmpeg-parasolid
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/parasolid.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#parasolid-transmit-files
