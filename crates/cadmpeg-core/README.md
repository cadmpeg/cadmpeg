# cadmpeg-core

`cadmpeg-core` provides bounded byte-decoding primitives, address-space views, resource limits, dialect metadata, and shared error types (`CodecError`) used across cadmpeg codecs.

Application code normally depends on [`cadmpeg-ir`][ir] and specific codec crates; `cadmpeg-core` is the shared foundation for codec authors and resource-policy configuration.

## Install

```sh
cargo add cadmpeg-core
```

## Key modules

- `decode`: `DecodeArena`, `DecodeContext`, `DecodePolicy`, `ResourceLimits`, `DecodeDepth`, `View`, and `InspectOptions`.
- `bytes` / `io` / `text`: bounded little- and big-endian readers, `ReadSeek`, and text helpers.
- `dialect` / `target`: `DialectId`, `DialectLayers`, `Admission`, and encoder `TargetDescriptor` types.
- `container` / `error`: `ContainerEntry`, `EntryStorage`, and `CodecError`.

Construct `ResourceLimits` and `DecodePolicy` via `desktop()`, `service()`, or `default()` (or `..ResourceLimits::default()`), and `InspectOptions` via `default()`, overriding fields afterwards.

## Versioning

- **Independent wire and crate versions:** the wire version (`ir_version`) and crate version evolve independently; wire additions within one `ir_version` bump the crate minor version.
- **Exhaustive report and metadata types:** `ContainerEntry`, `EntryStorage`, `VerbatimSize`, `Admission`, `DialectMatch`, `DialectLayers`, `FormatIdentity`, `DecodeDepth`, `ContentScope`, `ArenaClass`, and `DefaultSource` are exhaustive—match with a wildcard arm and construct via provided helpers.
- **Resource limits and internal items:** minor releases may add `ResourceLimits` fields, and `#[doc(hidden)]` items have no stability guarantee.
- **Dependencies and pinning:** upgrading the re-exported `roxmltree` version is a breaking release; pin all `cadmpeg-*` crates to the same release version.

## Documentation

- [API documentation][docs]
- [Decode resource caps][caps]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[caps]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/decode-resource-caps.md
[docs]: https://docs.rs/cadmpeg-core
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
