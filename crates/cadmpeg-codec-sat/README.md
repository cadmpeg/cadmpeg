# cadmpeg-codec-sat

`cadmpeg-codec-sat` decodes standalone Autodesk ShapeManager (ASM) and Spatial ACIS B-rep streams (`.sat`, `.smt`, `.smb`, `.sab`) outside any CAD container into [`cadmpeg-ir`][ir] via [`cadmpeg-asm`][asm] (read-only).

Stream content selects the decoder; file extensions are ignored. For container-embedded streams, use `cadmpeg-codec-f3d`, `cadmpeg-codec-inventor`, or `cadmpeg-codec-alibre`.

<!-- generated: capability sat -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#asmacis-bare-satsmtsmbsab-streams)).

<!-- /generated: capability sat -->

## Install

```sh
cargo add cadmpeg-codec-sat cadmpeg-ir
```

## Decode

```rust,no_run
use std::fs::File;

use cadmpeg_codec_sat::SatCodec;
use cadmpeg_ir::{Codec, DecodeOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = File::open("body.smb")?;
    let decoded = SatCodec.decode(&mut input, &DecodeOptions::default())?;

    println!(
        "{} bodies, {} faces, geometry_transferred={}",
        decoded.ir().geometry.bodies.len(),
        decoded.ir().geometry.faces.len(),
        decoded.report().geometry_transferred(),
    );
    for loss in &decoded.report().losses {
        eprintln!("{:?}: {}", loss.severity, loss.message);
    }
    Ok(())
}
```

Inspect [`DecodeReport::losses`][decode-report] before consuming geometry. Streams that frame cleanly without yielding transferable geometry retain source metadata and unknown records while reporting blocking `geometry_not_transferred`.

`SatCodec::inspect` reports stream kind, kernel header metadata, record count, scale, and terminator without building geometry.

## Input branches

| Stream | Detection | Decode path |
| --- | --- | --- |
| `ASM BinaryFile4` | High | Fixed ASM header, 32-bit SAB framing, solved-record transfer. |
| `ASM BinaryFile8` | High | Fixed ASM header, 64-bit SAB framing, solved-record transfer. |
| `ACIS BinaryFile` | High | 32-bit ACIS header, 32-bit SAB framing, solved-record transfer. |
| Text ASM SAT/SMT | Medium | Four-word ASCII header, counted strings and numeric records, `End-of-ASM-data`. |
| Text ACIS SAT/SMT | Medium | Four-word ASCII header, numeric records, `End-of-ACIS-data`. |

## Format and transfer

Binary headers declare integer/reference width, save format, entity count, flags, product metadata, save date, scale, and tolerances. For history-bearing streams, the solved partition transfers to neutral geometry and remaining records retain identity as native data under the `sat` namespace.

Spatial ACIS save-format majors 217 and 218 are verified. ACIS streams outside those majors still decode using the nearer verified band's grammar, report `Admission::Unverified` naming the substituted band, and report `source.kernel-dialect-unverified`.

Transferred content covers analytic and NURBS geometry, connected B-rep topology, placements, color attributes, and supported procedural carriers documented in [the ASM specification][spec]. Unsupported surfaces stay attached as opaque geometry where topology allows. Unknown SAB records retain source range, SHA-256 digest, and kernel-qualified identity in `SourceFidelity`. Model lengths, placements, and tolerances come directly from the stream header.

## Documentation

- [API documentation][docs]
- [Format support profile][support]
- [ASM/SAT format specification][spec]
- [Open items][open-items]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Autodesk, ShapeManager, Spatial ACIS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[asm]: https://docs.rs/cadmpeg-asm
[decode-report]: https://docs.rs/cadmpeg-ir/latest/cadmpeg_ir/report/struct.DecodeReport.html
[docs]: https://docs.rs/cadmpeg-codec-sat
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[open-items]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm-open-items.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#asmacis-bare-satsmtsmbsab-streams
