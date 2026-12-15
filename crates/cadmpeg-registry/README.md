# cadmpeg-registry

`cadmpeg-registry` provides the format catalog, content-based detection, container inspection, encoder construction, dialect support tables, composed validation, and reproduction bundle helpers for cadmpeg library consumers.

## Install

```sh
cargo add cadmpeg-registry cadmpeg-ir cadmpeg-core
```

## Detect and inspect a file

```rust,no_run
use std::fs::File;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_registry::{headline_level, resolve_and_inspect_with, InputCatalog};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let catalog = InputCatalog::with_builtins();
    let mut input = File::open("part.f3d")?;
    let inspected =
        resolve_and_inspect_with(&catalog, &mut input, None, &InspectOptions::default())?;

    println!("format: {}", inspected.format);
    if let Some(level) = headline_level(inspected.format.as_str()) {
        println!("support level: L{level}");
    }
    Ok(())
}
```

## Capabilities

- **Input resolution:** `InputCatalog`, `resolve_and_inspect_with`, and `forced_input` detect native CAD formats by content prefix and refuse ambiguous equal-confidence candidates.
- **Dialect metadata:** `headline_level`, `format_rows`, `dialect_table`, `dialect_provenance`, and `support` expose the compiled dialect and support-level registries.
- **Encoders and validation:** `build_encoder` constructs enabled format writers; `check_with_context` and `validate_native` run composed neutral and native validation.
- **Repro bundles:** `repro` builds privacy-redacted reproduction bundles.

## Versioning

`cadmpeg-registry` follows the same wire and crate versioning contract as `cadmpeg-core` and `cadmpeg-ir`. Build `ResourceLimits`, `DecodePolicy`, and `InspectOptions` through their constructors (`desktop()`, `service()`, `default()`) and pin all `cadmpeg-*` crates to the same release.

## Documentation

- [API documentation][docs]
- [Format support][support]
- [Architecture][architecture]
- [Repro bundles][repro]
- [Clean-room and legal policy][legal]
- [Repository][repo]

Requires Rust 1.89 or later. Licensed under Apache-2.0.

[architecture]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/architecture.md
[docs]: https://docs.rs/cadmpeg-registry
[legal]: https://github.com/cadmpeg/cadmpeg/blob/main/LEGAL.md
[repo]: https://github.com/cadmpeg/cadmpeg
[repro]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/repro-bundles.md
[support]: https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md
