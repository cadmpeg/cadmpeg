# cadmpeg-codec-solidedge

`cadmpeg-codec-solidedge` decodes Solid Edge part (`.par`), sheet-metal (`.psm`), and assembly (`.asm`) compound documents into [`cadmpeg-ir`][ir] (read-only).

Detects Solid Edge compound containers, lists their streams, and decodes primary Parasolid partitions from part and sheet-metal documents into B-rep topology, analytic surfaces and curves, and NURBS.

<!-- generated: capability solidedge -->

Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solid-edge-par-psm-and-asm)).

<!-- /generated: capability solidedge -->

## Install

```sh
cargo add cadmpeg-codec-solidedge cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_solidedge::SolidEdgeCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.par")?;
    let decoded = SolidEdgeCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming geometry.

## Format and transfer

Solid Edge files use Microsoft Compound File Binary storage. The codec identifies part, sheet-metal, and assembly documents from their compound streams and decodes primary Parasolid partitions in `.par` and `.psm` files through the shared `cadmpeg-parasolid` driver, converting Parasolid lengths from metres to millimetres.

Profile curves decode into design sketch entities, while keypoints, constraints, dimensions, and other unread profile items report `sketch.relations-unread` (with keypoints noted in the loss message). Unreadable partitions and unresolved carriers produce machine-readable losses; feature history, display attributes, and assembly placements remain unimplemented.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Solid Edge, Parasolid, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-solidedge
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/solidedge-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/solidedge.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solid-edge-par-psm-and-asm
