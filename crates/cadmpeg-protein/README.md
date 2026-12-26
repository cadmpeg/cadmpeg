# cadmpeg-protein

`cadmpeg-protein` provides a read-only, schema-driven decoder for Autodesk Protein appearance and material asset packages.

The crate reads the ZIP-packaged XML schema definitions and paged `InstanceProperties` binary stream used inside Autodesk Fusion (`.f3d`) and Autodesk Inventor (`.ipt`/`.iam`) files, returning typed asset records (`DecodedRecord`) with preserved connection identifiers. Higher-level container opening, image decoding, and body/face appearance joins are handled by the calling format codec (`cadmpeg-codec-f3d`, `cadmpeg-codec-inventor`).

## Install

```sh
cargo add cadmpeg-protein cadmpeg-core
```

## Decode an instance stream

Use [`decode_detailed`][decode-detailed] to preserve zero-based record ordinals and collect record-level rejections ([`RejectedRecord`][rejected-record]) without aborting later framed records:

```rust,no_run
use std::fs;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_protein::decode_detailed;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let protein = fs::read("appearance.protein")?;
    let instance_properties = fs::read("InstanceProperties.bin")?;
    let protein_len = protein.len();
    let mut input = protein;
    input.extend_from_slice(&instance_properties);

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&input, &arena, &policy)?;
    let protein_view = root
        .child(0, protein_len)
        .ok_or_else(|| std::io::Error::other("Protein range is outside input"))?;
    let instance_view = root
        .child(protein_len, input.len())
        .ok_or_else(|| std::io::Error::other("instance range is outside input"))?;

    let outcome = decode_detailed(&ctx, protein_view, instance_view)?;
    for record in &outcome.records {
        println!(
            "{}: {} properties ({})",
            record.guid,
            record.properties.len(),
            record.schema,
        );
    }
    for rejected in &outcome.rejected {
        eprintln!("record {} rejected: {}", rejected.ordinal, rejected.detail);
    }
    Ok(())
}
```

[`SchemaCatalog::load`][schema-catalog] parses the schemas alone and returns `None` for an archive without `Schemas/*Schema.xml` entries. To decode records that are framed already, call `decode_frames` with that catalog.

## Framing and property mapping

- **Schema archive:** ZIP entries matching `Schemas/*Schema.xml` or `*/Schemas/*Schema.xml` (capped at 128 MiB per schema XML). Each schema declares a unique root `UID` and resolves `Base` inheritance chains; cycles, missing bases, and duplicate IDs fail.
- **Paged instance stream:** 16-byte header (`0x88` page size) followed by 136-byte pages (`80 00 01 00` record start, `80 00 00 00` continuation, `ff ff ff ff` terminal with `u16` used length). Fixed offsets live in [`docs/layouts/protein.md`][protein-layout].
- **Header fields:** each logical record begins with four length-prefixed UTF-8 strings (`schema`, `guid`, base asset ID, and `AssetLibID`, exposed on [`DecodedRecord`][decoded-record]).

| Schema carrier | Serialized form | [`PropertyValue`][property-value] |
| --- | --- | --- |
| `Boolean` | 1 byte | `Boolean(bool)` |
| `Integer`, `Choice` | LE `u32` | `Integer(u32)` |
| `Float` | LE `f64` | `Float(f64)` |
| Unit-bearing `Float` | `u32` unit + `f64` | `UnitFloat { unit, value }` |
| `Distance` | `u32` unit + `f64` | `Distance { unit, value }` |
| `String`, `Uuid`, `URL` | length-prefixed UTF-8 | `String(String)` |
| `Color` | 4x LE `f64` | `Color([r, g, b, a])` |
| `Reference` | empty value bytes | `Reference` |
| `TextureURI` | kind `0` list or kind `1` path | `TextureUri(Vec<String>)` |

Multi-value properties (`allowmultiplevalues="true"`, excluding `TextureURI`) decode as `Multiple(Vec<PropertyValue>)`. Connectable properties and `Reference` values include trailing connection IDs preserved in `DecodedProperty::connections`. Floating-point values must be finite; malformed framing or XML returns `CodecError::Malformed`, and cap violations return `CodecError::ResourceLimit`.

## Documentation

- [API documentation][docs]
- [Protein format specification][protein-spec]
- [Protein layout table][protein-layout]
- [Format support][support]
- [Architecture][architecture]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

Autodesk, Autodesk Fusion, Inventor, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See the [clean-room and legal policy][legal].

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[decode-detailed]: https://docs.rs/cadmpeg-protein/latest/cadmpeg_protein/fn.decode_detailed.html
[decoded-record]: https://docs.rs/cadmpeg-protein/latest/cadmpeg_protein/struct.DecodedRecord.html
[docs]: https://docs.rs/cadmpeg-protein
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[protein-layout]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/layouts/protein.md
[protein-spec]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/protein.md
[property-value]: https://docs.rs/cadmpeg-protein/latest/cadmpeg_protein/enum.PropertyValue.html
[rejected-record]: https://docs.rs/cadmpeg-protein/latest/cadmpeg_protein/struct.RejectedRecord.html
[repo]: https://github.com/cadmpeg/cadmpeg
[schema-catalog]: https://docs.rs/cadmpeg-protein/latest/cadmpeg_protein/struct.SchemaCatalog.html
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md
