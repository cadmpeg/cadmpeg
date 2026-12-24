# cadmpeg-codec-edrawings

`cadmpeg-codec-edrawings` decodes SolidWorks eDrawings part (`.eprt`), assembly (`.easm`), and drawing (`.edrw`) packages and bare HSF streams into [`cadmpeg-ir`][ir] (read-only).

An eDrawings package is a ZIP archive whose `eModel` member contains a HOOPS Stream Format (HSF) model. Because HSF streams store display meshes only, each decoded body becomes a faceted B-rep (planar faces, straight edges) and reports `edrawings/geometry.reconstructed-from-mesh`.

<!-- generated: capability edrawings -->

Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-edrawings-eprt-easm-and-edrw)).

<!-- /generated: capability edrawings -->

## Install

```sh
cargo add cadmpeg-codec-edrawings cadmpeg-ir cadmpeg-core
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_edrawings::EdrawingsCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.eprt")?;
    let decoded = EdrawingsCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

Use `EdrawingsCodec.inspect` with `cadmpeg_core::decode::InspectOptions` to list archive members and their roles without inflating the `eModel` stream.

## Format and transfer

The codec detects packages by the presence of `eModel` (plain ZIP or preceded by the 92-byte archive prefix) and bare HSF streams by the header comment line, and classifies the dialect from the stream version in the header comment. Decode inflates consecutive zlib model blocks under decode caps and parses HSF records using exact length rules.

- **Parts (`.eprt`):** produce one part definition with faceted B-rep bodies, display tessellations, appearances, materials, textures, and `materials.xml` fields.
- **Assemblies (`.easm`):** produce shared part definitions, group definitions for assemblies and sub-assemblies, an occurrence tree with placements in millimetres, names, visibility, saved configurations, display-state arrangements, occurrence and display-state color/transparency overrides, and embedded attachments from `attachments.xml`, `Attachments.zip`, and `AttachmentPreviews`.
- **Drawings (`.edrw`):** produce drawing sheets, border templates, views, curves, clips, view links, layers, texts, and embedded JPEG/PNG drawing images, plus per-view 3D groups when multiple views hold 3D model nodes.
- **Annotations and properties:** transfer 3D `dim_annot` notes and qualified dimensions, hole markers, active-configuration `massprops` (SI values and material name), stream and node metadata properties, and sketch picture carriers.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

SolidWorks, eDrawings, HOOPS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-edrawings
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/edrawings-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/edrawings.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-edrawings-eprt-easm-and-edrw
