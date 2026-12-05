# cadmpeg-ir

`cadmpeg-ir` defines the format-neutral document exchanged by cadmpeg codecs.
It provides the `CadIr` data model, codec interfaces, validation, structural
diffing, JSON serialization, and explicit representations of source fidelity
and decode loss.

Schema detail lives in [CAD IR version 11][ir-spec].

## Install

```sh
cargo add cadmpeg-ir
```

## Model

The topology graph follows
`body → region → shell → face → loop → coedge → edge → vertex`. Faces reference
surface carriers, edges reference curve carriers, coedges may reference
parameter-space curves, and vertices reference points. IDs are unique within
each resolved state and among records outside topology. Arena order is canonical
after `CadIr::finalize`; every
arena is sorted lexicographically by entity ID.

Coordinates and linear quantities use millimeters. Angular quantities use
radians. Call `validate_neutral` after construction or transformation.
Constructors leave document invariants unchecked.

## Construct and consume a document

Create and validate an empty current-version document:

```rust
use cadmpeg_ir::{validate_neutral, CadIr};

let mut ir = CadIr::empty();
// Populate ir.geometry and ir.model arenas and use typed IDs to connect entities.
ir.finalize();
let report = validate_neutral(&ir).expect("validation runs");
assert!(report.is_ok());
assert_eq!(ir.ir_version(), cadmpeg_ir::IR_VERSION);
```

`CadIr::to_canonical_json` emits canonical JSON. Read every CADIR document with
`CadIr::read`: it accepts exactly `ir_version: "11"`, repairs what it can, and
reports each repair and loss. `diff` compares fragment, tolerances, up axis, scope, source
metadata, and arenas, and matches records by ID.

Format crates implement `CodecBackend`. Callers use the sealed, object-safe
`Codec` trait that every backend gets. A consumer can select a
codec by detection confidence, inspect a container without decoding geometry,
then decode the selected source:

```rust
use cadmpeg_ir::{Codec, Confidence};

use cadmpeg_core::{CodecError, decode::{DecodeContext, View}};

fn accepts(codec: &dyn Codec, ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<bool, CodecError> {
    Ok(codec.detect(ctx, prefix)? >= Confidence::Medium)
}
```

`DecodeResult` contains the finalized document, a `DecodeReport`, and a
`SourceFidelity` sidecar for provenance, conversion exactness, and retained
native records. `CodecError` covers wrong format, malformed container,
unsupported capability, and I/O failure. `LossNote` records transferred
information that was approximated or omitted. Source fidelity retains
uninterpreted source records.

Entity and field fidelity belongs in sidecar `Annotations`. Missing exactness
entries mean byte-exact. Other entries distinguish deterministic derivation,
inference, and unknown origin. Provenance entries identify source streams and
byte offsets.

## Versions

The wire version (`ir_version`) and the crate version move independently. A
crate release that adds to the wire inside one `ir_version` raises the crate's
minor version. The wire types are exhaustive: match them with a wildcard arm and
build them with a constructor where one exists, or expect to update on such a
release. Report types and arena-listing types, including `EntityKind`, `ArenaName::ALL`, `ArenaDispositions`, `DesignArenaDispositions`, and `ProcessArenaDispositions`, follow the same rule as the wire types. Items hidden from the API documentation are not covered by a version.
Use all `cadmpeg-*` crates of one release together.

## Documentation

- [API documentation][docs]
- [CAD IR version 11][ir-spec]
- [Architecture and crate map][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-ir
[ir-spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/cad-ir.md
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
