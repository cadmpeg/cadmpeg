# cadmpeg-codec-sldprt

`cadmpeg-codec-sldprt` reads SolidWorks part files (`.sldprt`), the component structure of assembly files (`.sldasm`), and sheets, templates, sheet preview images, document metadata, and external model references of drawing files (`.slddrw`) into [`cadmpeg-ir`][ir], and writes supported IR edits back to `.sldprt`.

Transferred domains include B-rep topology, analytic and NURBS geometry, display meshes, appearances, selected document attributes, Keywords XML feature history, and ResolvedFeatures sketch records.

<!-- generated: capability sldprt -->

Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-sldprt)).

<!-- /generated: capability sldprt -->

## Install

```sh
cargo add cadmpeg-codec-sldprt cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_sldprt::SldprtCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.sldprt")?;
    let decoded = SldprtCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} faces, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.ir().geometry.faces.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

Inspect `decoded.report().losses` before consuming geometry. A successful decode can return a partial model alongside warnings. Unsupported curve and surface carriers retain their topology as opaque geometry linked to preserved source bytes. When no Parasolid body stream yields a graph, the result carries container metadata and blocking geometry diagnostics.

Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` to skip geometry decoding. `Codec::inspect` inventories compressed blocks, section directory entries, cache cells, payload families, and embedded Parasolid schemas without building IR.

## Format and transfer

An `.sldprt` container holds an outer header, CRC-32-protected raw-DEFLATE blocks, a cache-cell grid, and a tail section directory. Legacy compound-file documents (OLE2) are also parsed. Blocks carry Parasolid streams, XML, SW Objects records, previews, tessellation, or opaque payloads.

Parasolid `partition` and `deltas` body streams are grouped by site, excluding ghost and ResolvedFeatures sections. When configuration metadata identifies the active partition, that site becomes active and alternate sites merge as configuration-specific bodies. A single non-ghost partition defaults to active. When several partitions remain unselected, each keeps site-qualified identities and active geometry stays unset.

Parasolid lengths are stored in metres and convert to millimetres in `CadIr`. Provenance and exactness metadata record source streams, byte offsets, and derived entities such as reconstructed pcurves and periodic seams.

Typed geometry transfer covers:

- analytic curves and surfaces, and NURBS;
- swept and spun surfaces that resolve to NURBS;
- recursive offset surfaces;
- constant-radius rolling-ball blends, and variable-radius blends with solved NURBS carriers;
- validated surface-intersection curves.

Other carrier families remain opaque with source bytes attached. Procedural constructions retain their support surfaces even when no topological face references them.

### Feature targets

An extrusion, revolution, sweep, loft, rib or hole whose target is unread states every input body as its target where exactly one solid exists before it. The proof uses the order of the features, the effect of each operation on the number of solids, and the number of solids that the file saves for the active configuration. A resolved selection stays as it is.

- The saved count is used only where the decoder reads every body of the active partition and the rollback position. Surface bodies are not solids.
- A cut, a hole or a shell can split a solid. A fillet, a chamfer, a draft or a flange keeps it. A suppressed feature has no effect. A pattern of features has the effect of its seeds.
- A join, a combine or a body deletion can decrease the count, so it hides the count before it. An operation with no established effect does the same.
- The proof does not decode the stored feature-scope or merge-result fields.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_sldprt::SldprtCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.sldprt")?;
    let decoded = SldprtCodec.decode(&mut input, &DecodeOptions::default())?;

    // Modify supported fields in decoded.ir().

    let mut output = File::create("part-edited.sldprt")?;
    SldprtCodec
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())))?
        .write_to(&mut output)?;
    Ok(())
}
```

`SldprtCodec` implements `Encoder` via `plan` and `write_to`. Three write paths apply depending on input state:

1. **Replay.** An unchanged document with an intact `source_fidelity` sidecar replays byte for byte after integrity verification.
2. **In-place patch.** Supported edits to a retained document patch the underlying records in place.
3. **Synthesis.** Source-less IR, or an edited retained document that the patch path declines, synthesizes a native envelope without SolidWorks feature history.

### Patchable edits

Edits are computed by diffing `design` against the decoded retained source:

| Edit | Target record |
| --- | --- |
| Parameter expression (literal, single reference, or SolidWorks text) | Keywords text, feature-input scalar, PMI dimension |
| Feature name | Keywords record, serialized object name, parameter references |
| Feature suppression | Keywords record |
| Cleared extrusion reversal | Reversal flag in each feature-input lane's end-spec record and the history record's `Reverse` property |
| Planar sketch curve | Parasolid stream of the feature-input lane |
| Spatial sketch curve | Feature-input point record |
| Configuration name | Keywords record, document XML |
| Parameter value in a configuration | Scalar in the configuration's lane |
| Active configuration | Document XML |

Each edit either applies atomically or is dropped with `export:edit.dropped`. Dependent parameter values update alongside their upstream edit. Because the writer has no modeling kernel, geometry-affecting edits retain the stored B-rep without regenerating it, mark the affected configuration `swConfigurationNeedsUpdate="YES"`, and report `export:evaluation.stale`.

Before writing, the encoder decodes the candidate output once to confirm every applied edit round-trips cleanly. If both patching and synthesis fail, the encoder emits the original bytes and reports error-level `export:edit.dropped` losses. Pass `--reject-lossy=export` in the CLI to refuse lossy fallbacks.

### Synthesis limits

Semantic regeneration accepts solid bodies with up to 5 regions and 6 shells per region, and sheet regions with 1 shell. It writes analytic and non-periodic NURBS geometry, body and face base colors, selected attributes, triangle strips, feature history, and retained feature-input payloads. Body transforms must be right-handed and rigid.

The native block envelope supports up to 65,535 members and 32-bit offsets; values past those bounds report `export:value.unwritable`. Unsupported IR shapes return `CodecError::NotImplemented`; malformed references or retained data return `CodecError::Malformed`.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

SolidWorks, Parasolid, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-sldprt
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/sldprt-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/sldprt.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-sldprt
