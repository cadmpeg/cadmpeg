# cadmpeg-codec-inventor

`cadmpeg-codec-inventor` decodes Autodesk Inventor part (`.ipt`), assembly (`.iam`), drawing (`.idw`), and presentation (`.ipn`) documents into [`cadmpeg-ir`][ir] (read-only).

Decodes the Compound File Binary container, RSe segment databases, OLE property sets, Protein appearance assets, `UFRxDoc` external references, assembly occurrences, supported design records, and embedded ASM/ACIS B-rep carriers (through [`cadmpeg-asm`][asm]).

<!-- generated: capability inventor -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-inventor-ipt-and-iam)).

<!-- /generated: capability inventor -->

## Install

```sh
cargo add cadmpeg-codec-inventor cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_inventor::InventorCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("part.ipt")?;
    let decoded = InventorCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} faces, {} losses",
        decoded.ir().geometry.bodies.len(),
        decoded.ir().geometry.faces.len(),
        decoded.report().losses.len(),
    );
    for loss in &decoded.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    Ok(())
}
```

Inspect [`DecodeReport::losses`][decode-report] before consuming geometry. Set `DecodeOptions::demand` to `DecodeDemand::at(DecodeDepth::Container)` to extract hierarchy, metadata, and native records without inflating bulk geometry streams.

`InventorCodec::inspect` returns the compound directory tree and bounded container metadata without geometry decoding. [`Codec::validate_native`][validate-native] validates the `inventor` native namespace.

## Format and transfer

Inventor documents use Compound File Binary (CFB) storage. Detection inspects the CFB directory for Inventor-specific structure so unrelated CFB files are skipped.

The primary envelope covers CFB v3 (512-byte sectors), RSe database schema 31 (`V<n>/RSeDb`), Meta Stream v8, paired zlib `M<token>`/`B<token>` segments, and versioned B-record trailers. Documents declaring another schema or metadata version still parse with these grammars as `inventor:unknown` (charging `source.dialect-unverified`); streams that fail framing record per-stream issues. Segment selection uses registry and metadata identity.

| Layer | Transferred content |
| --- | --- |
| Container | CFB directory hierarchy, stream sizes, allocation modes, segment pairs, physical ranges. |
| RSe | Database metadata, registry and revision tables, Meta Stream tables, B-record frames, bounded unknown records. |
| Properties | OLE property sets, FMTIDs, supported code pages, typed scalars, thumbnails, unmapped native properties. |
| Protein | Packaged ZIP inventory and schema-driven asset records via `cadmpeg-protein`. |
| References | `UFRxDoc` external document IDs, persisted paths (never opened on disk), model states, occurrence IDs, external prototypes (`Storage::External`). |
| Presentation | Document default appearance and resolved body/face style joins. |
| Design | Scalar parameter graphs, planar sketch graphs, work planes, stored-body Base features, derived-part features (segment majors 19 and 23), solid/face splits, resolved extrude, hole, constant-radius fillet, and chamfer features, and partial solid Loft and Sweep definitions (ordered section selections resolved to sketch profiles and curves where the profile joins hold, part operation, and parameter bindings, with `feature.loft-definition-partial` and `feature.sweep-definition-partial` when selection members, construction controls, or result-body joins remain native). |

### Part geometry

The active part path selects one typed kernel-carrier record in the `PmBRep` segment, validates its footer and kernel header, and decodes through `cadmpeg-asm`.

- **ShapeManager (ASM):** transfers where the admitted kernel and validation envelope allow.
- **Spatial ACIS:** uses the 32-bit ACIS header and SAB grammar. Majors 217 and 218 are verified; carriers outside those bands decode using the nearer verified band's grammar, report `Admission::Unverified`, and record `source.kernel-dialect-unverified`. Carriers that yield no geometry remain retained with blocking `geometry_not_transferred`.

### Assemblies

Occurrences join their external prototype via the persisted file-reference ID and resolve placement through active finite `AmGraphics` transforms. Translations convert from centimetres to millimetres. Suppressed occurrences transfer with hidden visibility and fall back to an identity transform when graphics placement is absent. External prototypes remain unresolved `Storage::External` definitions; the codec performs no filesystem access.

### Drawings and presentations (`.idw`, `.ipn`)

Drawing (`.idw`, dialect `inventor:idw`) and presentation (`.ipn`, dialect `inventor:ipn`) CFB containers are detected and classified from RSe segment families, root CLSIDs, OLE2 `Design Tracking Properties` subtype/type metadata, and companion stream markers. The codec extracts container summaries, RSe segment inventories, OLE2 summary/design-tracking metadata, creation/save versions, and referenced model filenames (as external `ProductDefinition` records), and emits typed losses (`drawing.views-not-transferred`, `drawing.models-external`, `presentation.tweaks-not-transferred`, `presentation.models-external`) for unmodeled 2D sheets/views/annotations and exploded-view tweaks/trails/storyboards.

Open branches (multiple coherent RSe databases, multiple active/historical carriers, local prototypes, nested parent links, additional OLE code pages, CFB v4, 2D drawing geometry, and IPN tweak/storyboard records) are tracked in [Inventor open items][open-items].

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [Format specification][spec]
- [Open items][open-items]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Autodesk, Inventor, ShapeManager, Spatial ACIS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[asm]: https://docs.rs/cadmpeg-asm
[decode-report]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.DecodeReport.html
[docs]: https://docs.rs/cadmpeg-codec-inventor
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/inventor.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#autodesk-inventor-ipt-and-iam
[validate-native]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/codec/trait.Codec.html#tymethod.validate_native
