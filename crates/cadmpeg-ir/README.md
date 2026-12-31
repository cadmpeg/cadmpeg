# cadmpeg-ir

`cadmpeg-ir` defines the format-neutral CAD document model (`CadIr`), codec traits, structural diffing, canonical JSON serialization, and source-fidelity and loss reporting for cadmpeg.

Wire schema details live in [CADIR version 12][ir-spec].

## Install

```sh
cargo add cadmpeg-ir
```

## Document model

`CadIr` stores units, tolerances, and flat entity arenas linked by typed IDs. B-rep topology follows `body -> region -> shell -> face -> loop -> coedge -> edge -> vertex`. Faces reference surface carriers, edges reference curve carriers, coedges reference parameter-space curves, and vertices reference points.

Linear quantities use millimetres; angular quantities use radians. `CadIr::finalize` sorts every arena lexicographically by entity ID into canonical order. Constructors leave invariants unchecked; validate a document with [`cadmpeg-check`](https://docs.rs/cadmpeg-check) after building or mutating it.

```rust
use cadmpeg_check::validate::validate_neutral;
use cadmpeg_ir::CadIr;

let mut ir = CadIr::empty();
// Populate ir.geometry and ir.model arenas using typed IDs.
ir.finalize();
let report = validate_neutral(&ir).expect("validation runs");
assert!(report.is_ok());
assert_eq!(ir.ir_version(), cadmpeg_ir::IR_VERSION);
```

- **JSON I/O:** `CadIr::to_canonical_json` writes deterministic versioned JSON; `CadIr::read` parses `ir_version: "12"` documents, applies defined repairs, and returns a loss report.
- **Structural diff:** `diff` compares units, tolerances, up axis, scope, source metadata, and arena records matched by ID.

## Codec interface and fidelity

Format crates implement `CodecBackend`; library callers consume the sealed, object-safe `Codec` trait for detection, container inspection, and decoding:

```rust
use cadmpeg_core::{
    decode::{DecodeContext, View},
    CodecError,
};
use cadmpeg_ir::{Codec, Confidence};

fn accepts(codec: &dyn Codec, ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<bool, CodecError> {
    Ok(codec.detect(ctx, prefix)? >= Confidence::Medium)
}
```

`DecodeResult` returns three components:

- the finalized `CadIr` document;
- a `DecodeReport` containing `LossNote` entries for approximations, omissions, and diagnostics; and
- a `SourceFidelity` sidecar storing provenance, exactness annotations, and retained native records (omitted exactness entries in `Annotations` imply `ByteExact`, while explicit entries mark `Derived`, `Inferred`, or `Unknown`).

## Versioning

- **Independent wire and crate versions:** `IR_VERSION` and the crate version evolve independently; wire additions (new fields or variants) within one `IR_VERSION` bump the crate minor version.
- **Exhaustive wire and arena types:** wire types, report types, and arena-listing types (`EntityKind`, `ArenaName::ALL`, `ArenaDispositions`, `DesignArenaDispositions`, `ProcessArenaDispositions`) are exhaustive—match with a wildcard arm and construct via builders or helpers.
- **Internal items and lockstep pinning:** items marked `#[doc(hidden)]` carry no stability guarantee, and all `cadmpeg-*` crates should be pinned to the same release version.

## Documentation

- [API documentation][docs]
- [CADIR version 12 overview][ir-spec]
- [CADIR v12 specification][v11-spec]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-ir
[ir-spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/cad-ir.md
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[v11-spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/cadir-v11.md
