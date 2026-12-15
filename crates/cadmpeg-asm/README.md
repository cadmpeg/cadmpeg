# cadmpeg-asm

`cadmpeg-asm` provides shared parser, record framer, B-rep decoder, and writer primitives for Autodesk ShapeManager (ASM) and Spatial ACIS model streams.

The crate reads ASM (`BinaryFile4`/`BinaryFile8`) and ACIS (`ACIS BinaryFile`) headers, frames binary SAB and text SAT/SMT token streams, locates solved-vs-history boundaries, decodes B-rep topology and cached/procedural NURBS into [`cadmpeg-ir`][ir], and supports in-place payload location for patching.

## Install

```sh
cargo add cadmpeg-asm cadmpeg-core
```

## Frame SAB records

```rust,no_run
use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_asm::sab::{frame, Token};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

fn main() {
    let mut bytes = vec![0x0d, 4];
    bytes.extend_from_slice(b"body");
    bytes.push(0x0c);
    bytes.extend_from_slice(&1_i64.to_le_bytes());
    bytes.push(0x11);

    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    let records =
        frame(&ctx, &bytes, 0, bytes.len(), RefWidth::Eight, None).expect("valid SAB record");
    let record = &records[0];

    assert_eq!(record.name, "body");
    assert!(matches!(record.chunk(0), Some(Token::Ref(1))));
    assert_eq!(record.ref_at(0), Some(1));
}
```

## Key modules

- **`asm_header` / `acis_header` / `kernel_header`:** detect magic prefixes, parse [`BinaryHeader`][binary-header] and [`KernelHeader`][header] metadata (save format, entity count, flags including [`HISTORY_PARTITION_FLAG`][history] and [`FORMAT_REVISION_FLAGS`][revision], product strings, scale, tolerances), and locate the solved/history stream boundary. Spatial ACIS majors 217 and 218 are the verified bands; other ACIS save formats frame and decode with the nearer verified band (`dialect`).
- **`sab` / `sat`:** frame binary SAB and text SAT/SMT records into [`Record`][record] and [`Token`][token] streams. `sab::payload_token` and `sab::payload_subtype_range` report exact byte ranges for in-place patching.
- **`brep` / `nurbs` / `history` / `edit`:** decode framed record slices into neutral B-rep topology, NURBS/procedural carriers, and construction history, and patch supported records.

### SAB token mapping

| Tags | `Token` variants |
| --- | --- |
| `0x02`, `0x03`, `0x04`, `0x05`, `0x06` | `Char(u8)`, `Short(i16)`, `Long(i64)`, `Float(f32)`, `Double(f64)` |
| `0x07`, `0x08`, `0x09`, `0x12` | `Str(String)` (1-byte, 2-byte, or `ref_width` length prefix) |
| `0x0a`, `0x0b`, `0x0c` | `True`, `False`, `Ref(i64)` (`-1` maps to `None` in `Record::ref_at`) |
| `0x0f`, `0x10` | `SubtypeOpen`, `SubtypeClose` |
| `0x13`, `0x14`, `0x16` | `Position([f64; 3])`, `Vector3([f64; 3])`, `Vector2([f64; 2])` |
| `0x15`, `0x17` | `Enum(i64)`, `Int64(i64)` |
| payload `0x0d`, `0x0e` | `Ident(String)`, `SubIdent(String)` |

`Long`, `Ref`, and `Enum` use `ref_width` (`RefWidth::Four` or `RefWidth::Eight`); `Int64` is always 8 bytes; `0x11` terminates a record at subtype depth zero. Fixed header offsets live in [`docs/layouts/asm.md`][layout].

## Documentation

- [API documentation][docs]
- [ASM/ACIS format specification][spec]
- [ASM layout table][layout]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Autodesk, ShapeManager, Spatial ACIS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[binary-header]: https://docs.rs/cadmpeg-asm/latest/cadmpeg_asm/kernel_header/struct.BinaryHeader.html
[docs]: https://docs.rs/cadmpeg-asm
[header]: https://docs.rs/cadmpeg-asm/latest/cadmpeg_asm/kernel_header/struct.KernelHeader.html
[history]: https://docs.rs/cadmpeg-asm/latest/cadmpeg_asm/kernel_header/constant.HISTORY_PARTITION_FLAG.html
[ir]: https://docs.rs/cadmpeg-ir
[layout]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/layouts/asm.md
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[record]: https://docs.rs/cadmpeg-asm/latest/cadmpeg_asm/sab/struct.Record.html
[repo]: https://github.com/cadmpeg/cadmpeg
[revision]: https://docs.rs/cadmpeg-asm/latest/cadmpeg_asm/kernel_header/constant.FORMAT_REVISION_FLAGS.html
[spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/asm.md
[token]: https://docs.rs/cadmpeg-asm/latest/cadmpeg_asm/sab/enum.Token.html
