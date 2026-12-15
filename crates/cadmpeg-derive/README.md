# cadmpeg-derive

`cadmpeg-derive` provides proc-macro derives for cadmpeg wire types.

- **`DeserializeName`:** derives `serde::Deserialize` for unit-only enums that accept only the variant name string (matching [CADIR v11 section 2.5][v11] and rejecting serde's `{ "variant": null }` alternate spelling). Preserves `#[serde(...)]` rename attributes.
- **`DeserializeTagged`:** derives `serde::Deserialize` for `#[serde(tag = ...)]` and `#[serde(tag = ..., content = ...)]` enums, decoding payloads through `cadmpeg_core::tagged`.
- **`StructuralOrd`:** derives `cadmpeg_ir::structural_order::StructuralOrd` from the type declaration.

Application code depends on [`cadmpeg-ir`][ir]. This crate is intended for cadmpeg wire crates.

## Documentation

- [API documentation][docs]
- [CADIR v11 specification][v11]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-derive
[ir]: https://docs.rs/cadmpeg-ir
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[v11]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/cadir-v11.md
