# cadmpeg-codec-f3d

`cadmpeg-codec-f3d` reads Autodesk Fusion single-document (`.f3d`) and multi-document (`.f3z`) archives into [`cadmpeg-ir`][ir], and writes supported `CadIr` documents back to `.f3d`.

Transferred domains include ZIP container metadata, ASM B-rep topology, analytic and cached NURBS geometry, body transforms, assembly joints, design and sketch records, construction history, and Protein appearances.

<!-- generated: capability f3d -->

Support: L5 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#fusion-360-f3d)).

<!-- /generated: capability f3d -->

## Install

```sh
cargo add cadmpeg-codec-f3d cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_f3d::F3dCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.f3d")?;
    let result = F3dCodec.decode(&mut input, &DecodeOptions::default())?;

    for loss in &result.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", result.ir().geometry.bodies.len());
    Ok(())
}
```

Inspect `result.report().losses` before consuming geometry. A loss that names the design records it counts states the count and then the first eight records after `Records:`, in the order in which the reader meets them; the text states how many more there are. Losses about geometry carriers state the count alone. The ids are those of the native and neutral arenas where the record has one, and otherwise the stream or entry with the stored record number. Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` for archive metadata without B-rep decoding, or `DecodeDemand::at(DecodeDepth::Geometry)` for geometry and products without design intent. `F3dCodec::inspect` returns classified ZIP entries and B-rep header facts.

### Parallel `.f3z` decoding

Multi-document `.f3z` archives merge into a single `CadIr` document through `Codec::decode`, or across caller-owned threads through `F3dCodec::open_archive`:

1. Call `F3dCodec::open_archive` with a `DecodeContext` and root `View` from `cadmpeg-core`. This scans the directory, manifest, and references into an `F3zSession` without decoding member models. Keep the input and expansion arena alive while the session is active.
2. Inspect `session.members()` for stable archive paths, roles, uncompressed sizes, and outgoing references (model root first; drawing and skipped entries have no model).
3. Decode members in parallel with `session.decode_member(id)`. Each call uses private decode counters and scan caches.
4. Pass one result per listed member to `session.compose` in any order. Composition replays speculative resource charges in root occurrence order against one cumulative budget, re-decoding a member if budget changes affect optional history enrichment or trigger a cap, so output and refusal sites stay deterministic regardless of thread completion order.

Call `observe_f3z_members` to install a thread-local `F3zMemberObserver` for timing `F3zPhase::Scan`, `Classify`, `SessionOpen`, and member decodes. Use `F3zSession::largest_member_working_bytes_estimate()` and `F3zDecodedMember::retained_bytes_estimate()` to bound concurrent work.

## Format and transfer

The Design body map selects every ASM B-rep blob that contributes bodies; `.smb` and `.smbh` extensions do not control role. History streams are selected by the ASM header flag and decoded independently. When body-map bindings are absent, a single history-bearing stream or sole B-rep stream acts as fallback.

ASM model-space lengths convert to millimetres in `CadIr`. Directions, ratios, angles, knots, weights, and UV parameters keep their native scale. Failed SAB framing or geometry decode still returns container metadata and retained source data alongside blocking losses.

Domain details:

- **Appearances:** generic appearance transparency maps to the base-colour opacity channel with RGB unchanged. Absent transparency preserves the colour carrier's alpha. Prism transmission colour, attenuation distance, and IOR carry no scalar opacity.
- **Assembly joints and rigid groups:** joint connectors hold solved frames in target coordinates. Rigid groups record locator ordinals in source order via `f3d:locator.<ordinal>` (path plus row-major 4x3 affine coefficients in millimetres) and `f3d:unresolved_member.<ordinal>` for unmatched locators. A member inside a linked design is a path from the group's definition through each placement to the part, and the locator text joins the same occurrence ids with `/`. The path is empty for the root of the group's own definition.
- **Pipe features:** project as `Sweep` with generated circular, square, or triangular sections in millimetres (other shapes use native `f3d:pipe-section` with `f3d:section_size`). Hollow pipes include an inner thin wall; path fractions use `PathExtent` and report `feature.pipe-path-parameterization-assumed`.
- **Saved display poses:** root-design scene override rows land in `native.f3d.display_poses` with `stream`, `byte_offset`, alternating component/carrier `path`, row-major 4x4 `transform` (millimetres), and `binding` (`bound`, `ambiguous`, or `unbound`). Neutral occurrence transforms retain stored-pose projection so consumers can choose either pose source.
- **Manufacture definitions:** `Iron.Document` XML under plain and bracketed Toolpath workspace paths decodes into `native.f3d.cam_setups`, `cam_operations`, and `cam_tools` (using separate namespaces per `.f3z` member), preserving Fusion CAM parameter expressions alongside normalized feed/spindle quantities and raw tool/holder/selection records. Computed motions, NC code, machine definitions, slice data, and simulation results stay in the retained archive; see [the F3D specification][spec] for unit-suffix conversion and `cam.*` loss rules.
- **CAM tool document:** `native.f3d.cam_tool_documents` retains each `<asset-folder>/Iron.Document/theIronDoc.irondoc` member as hex-encoded bytes alongside its `id` and archive `stream` path, with distinct identities per inserted occurrence; source-less generation omits these documents and adds no neutral process entities.
- **Source body counts:** report coverage keys `f3d/source.mesh-bodies` and `f3d/source.brep-bodies` count active source mesh and selected B-rep bodies without requiring geometry payloads or projected history (an absent key indicates an unknown count, while `0` indicates an empty collection or binding set).

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_f3d::F3dCodec;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.f3d")?;
    let result = F3dCodec.decode(&mut input, &DecodeOptions::default())?;

    // Modify supported fields in result.ir().

    let mut output = File::create("part-edited.f3d")?;
    F3dCodec
        .plan(EncodeInput::new(result.ir(), Some(result.source_fidelity())))?
        .write_to(&mut output)?;
    Ok(())
}
```

Encoding with the retained `source_fidelity` sidecar replays unchanged archives byte for byte and patches supported edits in place. Encoding without a sidecar generates a canonical `.f3d` archive for the supported source-less profile.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Autodesk, Autodesk Fusion, ShapeManager, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-f3d
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#fusion-360-f3d
