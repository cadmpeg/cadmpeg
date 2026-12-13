# cadmpeg-codec-xt

`cadmpeg-codec-xt` decodes and writes standalone Parasolid transmit files. A transmit
file opens with a text preamble whose `FORMAT` key names the stream form. The
neutral-binary form (`.x_b`) decodes through the shared Parasolid driver in
[`cadmpeg-parasolid`][parasolid] into boundary topology, carriers, attributes,
and groups. The text form (`.x_t`) reads into the neutral-binary stream that
its tokens state and decodes through the same driver.

The writer synthesizes `xt:transmit-binary` files (`cadmpeg convert part.prt
-o part.x_b --to xt`). It states the preamble with `FORMAT=binary`, one
neutral-binary transmit stream that holds every body in one partition, and
ASSEMBLY, INSTANCE, and TRANSFORM records for the occurrence tree. Values that
the stream does not carry are charged as `xt:writer.*` export losses.

<!-- generated: capability xt -->

Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#parasolid-transmit-files)).

<!-- /generated: capability xt -->

## Install

```sh
cargo add cadmpeg-codec-xt
```

## Documentation

- [API documentation][docs]
- [Parasolid transmit-stream specification][spec]
- [Architecture and crate map][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.88 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-codec-xt
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[parasolid]: https://docs.rs/cadmpeg-parasolid
[repo]: https://github.com/cadmpeg/cadmpeg
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/parasolid.md
