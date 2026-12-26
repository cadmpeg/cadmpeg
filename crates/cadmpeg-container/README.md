# cadmpeg-container

`cadmpeg-container` provides budgeted archive, compound-file, and compression primitives shared by cadmpeg container codecs.

Every decompression and archive expansion charges the caller's [`DecodeContext`][decode-context] from `cadmpeg-core` so codecs enforce uniform memory, expansion, and entry caps before allocating.

## Install

```sh
cargo add cadmpeg-container cadmpeg-core
```

## Key modules

- **`ArchiveSnapshot` / `EntryRecord` / `PhysicalSpan`:** bounded ZIP snapshot reader exposing central-directory metadata, physical spans, CRC-32 validation, and budgeted entry inflation.
- **`compound`:** lazy, budgeted Microsoft Compound File Binary (CFB v3/v4) reader for DIFAT, FAT, mini-FAT, directory trees, regular and mini streams, and prefix detection probes. Its `ledger` states what a decoder made of each stream.
- **`compression`:** budgeted zlib, raw-DEFLATE, GZIP, and Unix-compress (`LZW`) inflation helpers (`inflate_zlib_member`, `inflate_zlib_member_owned`, and related wrappers).
- **`scan`:** bounded byte-scanning utilities for container framing.

## Documentation

- [API documentation][docs]
- [Decode resource caps][caps]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[caps]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/decode-resource-caps.md
[decode-context]: https://docs.rs/cadmpeg-core/latest/cadmpeg_core/decode/struct.DecodeContext.html
[docs]: https://docs.rs/cadmpeg-container
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
