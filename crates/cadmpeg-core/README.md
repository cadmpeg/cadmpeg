# cadmpeg-core

`cadmpeg-core` supplies bounded byte decoding primitives and resource
policy shared by cadmpeg format codecs. Format crates depend on it for
bounded address-space views, little- and big-endian readers, decode arenas,
container entries, and `CodecError`.

Application code usually depends on a format crate such as
`cadmpeg-codec-f3d` or `cadmpeg-ir`. This crate is for codec authors.

## Install

```sh
cargo add cadmpeg-core
```

## Versions

The wire version (`ir_version`) and the crate version move independently. A
crate release that adds to the wire inside one `ir_version` raises the crate's
minor version. The report types `ContainerEntry`, `EntryStorage`, `VerbatimSize`,
`Admission`, `DialectMatch`, `DialectLayers`, `FormatIdentity`, `DecodeDepth`,
`ContentScope`, `ArenaClass`, and `DefaultSource` follow this wire rule. Match
exhaustive wire types with a wildcard arm and build them with a constructor where
one exists, or expect to update on such a release. Items hidden from the API
documentation are not covered by a version. Use all `cadmpeg-*` crates of one
release together. An upgrade to `roxmltree` is a breaking crate release.

Build `ResourceLimits` and `DecodePolicy` from `desktop()`, `service()`, or
`default()`, and `InspectOptions` from `default()`; assign fields afterwards.
For `ResourceLimits`, a literal with `..ResourceLimits::default()` also works.
A minor release may add a limit.

## Documentation

- [API documentation][docs]
- [Architecture and crate map][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-core
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
