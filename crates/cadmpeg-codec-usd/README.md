# cadmpeg-codec-usd

`cadmpeg-codec-usd` reads and writes OpenUSD layers (`.usda`, `.usdc`) and packages (`.usdz`) through [`cadmpeg-ir`][ir].

Detects USDA text, USDC binary (versions 0.0.1 through 0.15.0), and USDZ packages from their leading bytes, composes the root layer stack (sublayers, selected variants, references, payloads, inherits, specializes, and instancing), and writes USDA, USDC 0.8.0, or USDZ output.

<!-- generated: capability usd -->

Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#openusd-layers)).

<!-- /generated: capability usd -->

## Install

```sh
cargo add cadmpeg-codec-usd cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_usd::UsdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("scene.usda")?;
    let decoded = UsdCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.report().losses.len(),
    );
    Ok(())
}
```

### USD to CADIR mapping

| USD construct | `cadmpeg-ir` representation |
| --- | --- |
| Scene prim (`Xform`, `Scope`, untyped, gprim) | Product definition and occurrence |
| Transform-op stack | Occurrence placement (translations in millimetres) |
| Instance prims sharing a prototype | Shared product definitions |
| Reference or payload to another layer | Occurrence of an external prototype |
| `Mesh` | General body and tessellation, with each face cut into triangles |
| Face `GeomSubset` | Tessellation triangle group |
| `BasisCurves`, `NurbsCurves` | Wire body (NURBS curves, edges, vertices) |
| `NurbsPatch` | Sheet body (NURBS faces with trim loops or domain bounds) |
| `primvars:displayColor`, `primvars:displayOpacity` | Mesh colors per vertex, corner, or triangle; body color and opacity when constant |
| `UsdPreviewSurface` material | Appearance bound to tessellation |
| `metersPerUnit`, `defaultPrim` | Source attributes (lengths scaled to millimetres) |
| `upAxis` | `CadIr.up_axis` (`Y` when absent) |

Constructs without a neutral equivalent report `usd/*` losses.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_usd::UsdCodec;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::CadIr;

fn write_usda(ir: &CadIr, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut output = File::create(path)?;
    UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usd:usda-1.0")))?
        .write_to(&mut output)?;
    Ok(())
}
```

`UsdCodec` writes USDA, USDC 0.8.0, or USDZ in metres (or in the units and up axis configured through `EncodeInput::scene`). Each root occurrence becomes a root prim; occurrences emit `Xform` prims with `matrix4d` transforms, and shared or unplaced non-root definitions emit once under an abstract `Prototypes` prim.

Tessellations emit `Mesh` prims with their colors as `primvars:displayColor` and `primvars:displayOpacity` primvars, or with the effective display color of their body when no per-tessellation colors exist. Untessellated NURBS faces emit `NurbsPatch` prims with trim curves, wire edges and free curves emit `NurbsCurves` prims, and appearances emit `UsdPreviewSurface` materials. Unsupported content reports `usd/export.*` losses.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

The USDA grammar follows the published OpenUSD text-format grammar (OpenUSD is open-source software from Pixar under the Tomorrow Open Source Technology License). OpenUSD and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-usd
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/usd-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/usd.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#openusd-layers
