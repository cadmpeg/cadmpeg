# cadmpeg-codec-iges

`cadmpeg-codec-iges` reads and writes IGES files (4.0, 5.0, 5.1, 5.2, and 5.3) through [`cadmpeg-ir`][ir].

Decodes Fixed ASCII, Compressed ASCII, and Binary representations into `CadIr`, validates the decoded model, accounts for every non-null Directory Entry in a transfer ledger, and writes verified Fixed ASCII output across versions 4.0 through 5.3.

<!-- generated: capability iges -->

Support: L9 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#iges)).

<!-- /generated: capability iges -->

## Install

```sh
cargo add cadmpeg-codec-iges cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_iges::IgesCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.igs")?;
    let result = IgesCodec.decode(&mut input, &DecodeOptions::default())?;

    for loss in &result.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    println!("{} bodies", result.ir().geometry.bodies.len());
    Ok(())
}
```

Inspect `result.report().losses` before consuming geometry. Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` for card framing, Global metadata, and native retention without semantic geometry projection. `IgesCodec::inspect` returns section counts, Directory census, and reference findings.

## Format and transfer

A Fixed ASCII IGES file is an 80-column card stream with Start, Global, Directory Entry, Parameter Data, and Terminate sections. Compressed ASCII and Binary inputs are validated and normalized into the same entity pipeline. Earlier or unknown ASCII versions decode under the nearest recovery profile with `iges/source.dialect-unverified`.

Lengths convert from the Global unit system to millimetres. Directions, ratios, angles, knots, weights, and UV parameters keep their native scale. Global fields transfer as document attributes (`sender_product`, `native_file_name`, `native_system_id`, `preprocessor_version`, `model_scale`, `units_flag`, `native_units`, `author`, `organization`, `iges_version_flag`, and `drafting_standard`).

`native.iges` retains physical cards and typed or generic entity records. `SourceFidelity` keeps the complete source image with its SHA-256 digest, and `transfer_ledger` accounts for every non-null Directory Entry against the decoded model.

## Encode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_iges::IgesCodec;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::CadIr;

fn write_iges(ir: &CadIr, path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let mut output = File::create(path)?;
    IgesCodec
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("iges:5.3-fixed-ascii")),
        )?
        .write_to(&mut output)?;
    Ok(())
}
```

`IgesCodec` supports two write paths:

1. **Replay.** An unchanged decoded document with an intact source baseline replays byte for byte, including Compressed ASCII and Binary sources.
2. **Semantic synthesis.** Source-less or edited documents emit Fixed ASCII for target versions 4.0, 5.0, 5.1, 5.2, or 5.3 (default 5.3).

Supported output includes standalone points, finite lines, analytic conic arcs, NURBS curves, planes, NURBS surfaces, single-face trimmed sheets (Types 141/144), exact Revolution (Type 120) and Extrusion (Type 122) constructions where bounded, and manifold B-rep solids and multi-face sheet bodies (Types 186/502/504/508/510/514). Other solved procedural carriers regenerate as neutral geometry with `procedural_reduced`.

Topology ownership, edge domains, radial incidence, and card widths are validated before writing. Model arenas outside the current output profile (features, parameters, sketches, attributes, meshes, SubD) are omitted and reported as `export:arena.omitted`. Edited documents whose native direction, display, or occurrence records cannot regenerate report `passthrough_record_omitted`.

### Assembly output

Referenced definitions use one Type 308 Form 0 each. Its name selects the label, then the source name; its depth is zero for a leaf and one more than the greatest written subfigure child depth. Its members are its own body entities and its child Type 408 entities in source order. Children precede parents, and members are physically dependent. A definition with no incoming occurrence writes its content directly. A single definition with no occurrences retains the existing part byte layout.

A proper uniform-similarity occurrence uses Type 408 translation and positive scale, with proper rotation in a Directory Type 124 Form 0. IGES applies scale, then Parameter Data translation, then the Directory matrix; parents apply after children. Thus `s*R*p + v` stores translation `transpose(R)*v`. See [the product structure rules](../../docs/formats/iges.md#semantic-subfigure-output) and IGES 5.3 §3.6.2 and §4.133.

All five targets, 4.0 through 5.3, use definition status `00000200`, independent instance status `00000000`, and contained instance status `00010000`. Hierarchy is `00`; body constituents keep their existing use and hierarchy rules. IGES 4.0 assigns line font `1` to Types 308 and 408; later profiles assign `0`. Hidden and suppressed occurrences use blank status `01`. Suppression also reports the product activation field that blank status cannot state.

Reflections, unequal scales, and shears write bodies in their composed places with `writer.occurrence-flattened`. Unsupported geometry images charge body or face omission losses. Composition overflow omits affected bodies with `writer.occurrence-omitted`; the writer supplies no replacement placement. CADIR excludes non-finite transform coefficients. Graph cycles, missing definitions or occurrences, duplicate identities, and invalid body ownership refuse output. Nesting is bounded to the reader's 64 instances.

Printable ASCII names retain their bytes. Definition names outside ASCII charge `writer.assembly-name-not-represented` and use the definition identity for the required IGES name. An absent definition name also uses that identity. Instance names use the body-name label and Name-property path; non-printable and flattened instance names charge the name loss. Definitions without an instance have no definition entity to carry their product name and report that member. Other unsupported product fields report `writer.product-metadata-not-represented` with each missing target member. No CADIR wire field changes. The reader exposes subfigure definitions, instances, nesting, and expanded world placements in `native.iges`; neutral product structure remains the document root.

| Arena or fact | Output |
| --- | --- |
| Product definitions and occurrences | Reported; subfigures or direct root content |
| Occurrence placement outside Type 408 | Placed geometry with a loss, else omission with a loss |
| Product metadata, representations, overrides, instance-body substitutions | Reported by field |
| Features, parameters, sketches, attributes, meshes, SubD | Existing arena omissions |
| Drawings, dimensions, notes | Existing omissions |

## Verification and stress corpus

Round-trip and FreeCAD interop checks live in the repository scripts:

- [`scripts/verify-iges-bounded.py`][verify-bounded] (`--roundtrip`): converts decoded inputs to IGES 5.3 and re-validates.
- [`scripts/verify-iges-freecad.py`][verify-freecad], [`scripts/prepare-iges-freecad-golden.py`][prepare-golden], and [`scripts/iges-freecad-expectations.json`][expectations]: independent FreeCAD import checks.

Generate the deterministic stress corpus (six files, 3 to 8 MB each; pass `--fast` for a ~0.5 MB smoke set):

```sh
cargo run -p cadmpeg-codec-iges --example iges_stress -- OUTPUT_DIRECTORY
```

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

IGES and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[docs]: https://docs.rs/cadmpeg-codec-iges
[expectations]: https://github.com/cadmpeg/cadmpeg/blob/main/scripts/iges-freecad-expectations.json
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/iges-open-items.md
[prepare-golden]: https://github.com/cadmpeg/cadmpeg/blob/main/scripts/prepare-iges-freecad-golden.py
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/iges.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#iges
[verify-bounded]: https://github.com/cadmpeg/cadmpeg/blob/main/scripts/verify-iges-bounded.py
[verify-freecad]: https://github.com/cadmpeg/cadmpeg/blob/main/scripts/verify-iges-freecad.py
