# cadmpeg-parasolid

Shared Parasolid transmit-stream identity, schema-token parsing, and neutral-binary record reading for cadmpeg codecs (SolidWorks, Siemens NX, Solid Edge, IronCAD).

## Install

```sh
cargo add cadmpeg-parasolid cadmpeg-core cadmpeg-ir
```

## Key modules

- **Schema and dialect identity:** `find_schema_token`, `find_u8_length_prefixed_schema_token`, and `registry_ids` classify `SCH_*` schema tokens and own the shared `parasolid:` dialect rows across host codecs.
- **`records`:** reads neutral-binary node sequences using base and embedded schema field definitions.
- **`deltas`:** parses Parasolid Deltas stream headers, events, and trailers.
- **`topology` / `geometry`:** classifies topology node fields and decodes geometry records.
- **`pointer` / `xmt` / `precision` / `native`:** variable-width native node pointers, stream-local node identities, modeller tolerances, and native record structures.

## Documentation

- [API documentation][docs]
- [Parasolid format notes][spec]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

Parasolid and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-parasolid
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/parasolid.md
