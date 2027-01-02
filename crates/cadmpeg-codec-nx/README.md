# cadmpeg-codec-nx

`cadmpeg-codec-nx` decodes Siemens NX `.prt` files stored in `SPLMSSTR` containers into [`cadmpeg-ir`][ir] (read-only).

Detects the `SPLMSSTR` signature to distinguish NX `.prt` files from PTC Creo `.prt` files, extracts compressed Parasolid neutral-binary streams, and decodes supported B-rep geometry, display tessellation, object-model records, and part metadata.

<!-- generated: capability nx -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#siemens-nx-prt)).

<!-- /generated: capability nx -->

## Install

```sh
cargo add cadmpeg-codec-nx cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_nx::NxCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.prt")?;
    let result = NxCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} surfaces, {} losses",
        result.ir().geometry.bodies.len(),
        result.ir().geometry.surfaces.len(),
        result.report().losses.len(),
    );
    Ok(())
}
```

Inspect [`DecodeReport::losses`][report] before consuming geometry. Use `NxCodec::inspect` to list `SPLMSSTR` directory entries and classify embedded streams (partition, deltas, cached body, preview) without entity decoding. Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` for metadata IR only.

Profile a directory of `.prt` files into a deterministic JSON census:

```sh
cargo run -p cadmpeg-codec-nx --example nx_profile -- FIXTURES OUTPUT.json
```

## Format and transfer

NX stores part geometry in zlib-compressed Parasolid streams inside an `SPLMSSTR` container. Parasolid lengths convert from metres to millimetres in `CadIr`; each inflated Parasolid stream stays attached as an unknown record for provenance.

Transferred content:

- **Geometry and topology:** analytic curves and surfaces, NURBS, selected trimmed curves, and connected B-rep topology where record references resolve (preserving unattached geometry as derived free topology). `RMFastLoad` selects bodies whose complete nonempty topology node-ID set lies in the active object-ID set, falling back to terminal partition images from complete primary-writer lineage when none qualifies. Deltas streams retain physical events without altering aggregate semantic bytes.
- **Shared XT decode:** the `cadmpeg-parasolid` XT layer decodes each Parasolid stream, including swept and spun surfaces, rolling-ball blends, `MESH` records with `MESH FILE` facets, and `POLYLINE` records. Assumed carrier or intersection readings record named losses (`carrier.*-assumed`, `intersection.*-assumed`).
- **Tessellation and assets:** embedded JT shape-LOD segments transfer as display meshes; validated JPEG previews, TIFF textures, and the PNG and JPEG pictures that were put into a part transfer as document assets. The place of such a picture in the model records `image.placement-not-transferred`.
- **Object model and metadata:** ordered feature-operation records, body dependencies, Boolean operations, sketch record lanes, named arrangements and configurations, part attributes, external dependency inspection, and numeric expressions.
- **Saved views:** the named model views of the part with a camera each. The view that the display showed at the last save is the home view. Cutting planes of section views and views of another kind, such as those of drawing sheets, stay behind and record `view.*` losses. Two more record that the camera is parallel, and that a model view is not cut, by assumption.
- **Part information:** the description and the status of the part, the part family that it was made from, and the material of each body with its name and library. The values of a material, such as the density, stay behind and record `material.values-not-transferred`.
- **Suppressed components:** whether each placed component is suppressed, and which components of a sub-assembly the assembly suppresses.
- **Assembly placements:** complete placement frames transfer to `native.nx.assembly_placements` with exact bytes, row-major matrices, labels, UUIDs, and offsets (translation units and external child-occurrence binding remain unresolved). Assembly files that reference external child parts only produce no inline geometry.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Siemens NX, Parasolid, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/siemens_nx-coverage.md
[docs]: https://docs.rs/cadmpeg-codec-nx
[ir]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/siemens_nx-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[report]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.DecodeReport.html
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/siemens_nx.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#siemens-nx-prt
