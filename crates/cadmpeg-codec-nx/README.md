# cadmpeg-codec-nx

Read-only decoder for Siemens NX `.prt` files stored in `SPLMSSTR` containers into [`cadmpeg-ir`][ir].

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

- **Geometry and topology:** analytic curves and surfaces, NURBS, selected trimmed curves, and connected B-rep topology where record references resolve (with unattached geometry preserved as derived free topology). `RMFastLoad` selects every body whose complete nonempty topology node-ID set lies in the active object-ID set; when none qualifies, complete primary-writer lineage selects terminal partition images. Paired and unpaired Deltas streams retain physical events without contributing aggregate semantic bytes.
- **Shared XT decode:** the `cadmpeg-parasolid` XT layer decodes each Parasolid stream, including swept and spun surfaces, rolling-ball blends, MESH records with their `MESH FILE` facets, and POLYLINE records. Each assumed reading charges a named loss: `carrier.spun-frame-assumed`, `carrier.blend-subtype-assumed`, `carrier.blend-section-order-assumed`, `carrier.mesh-receive-assumed`, `carrier.polyline-parameter-assumed`, `intersection.terminator-chord-assumed`, and `intersection.off-edge-boundary-assumed`.
- **Tessellation and assets:** embedded JT shape-LOD segments transfer as display meshes; validated JPEG previews and TIFF textures transfer as document assets.
- **Object model and metadata:** ordered feature-operation records, body dependencies, Boolean operations, sketch record lanes, named arrangements and configurations, part attributes, external dependency inspection, and numeric expressions.
- **Assembly placements:** complete placement frames transfer to `native.nx.assembly_placements` with exact bytes, row-major matrices, labels, UUIDs, and offsets (translation units and external child-occurrence binding remain unresolved). Assembly files that reference external child parts only produce no inline geometry.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Coverage contract][coverage]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Siemens NX, Parasolid, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[coverage]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/siemens_nx-coverage.md
[docs]: https://docs.rs/cadmpeg-codec-nx
[ir]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/document/struct.CadIr.html
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/siemens_nx-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[report]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.DecodeReport.html
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/siemens_nx.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#siemens-nx-prt
