# cadmpeg roadmap

cadmpeg reads native CAD files into typed IR, validates and measures geometry, writes native formats, and converts across formats with explicit loss reporting. [Format support](format-support.md) lists current capabilities and proof criteria. The [dialect support registry](../crates/cadmpeg-registry/docs/dialect-support.toml) declares each format's read and write envelope.

## Current foundation

- CADIR v11 ships with a committed [JSON Schema](../crates/cadmpeg-ir/schema/cadir.schema.json).
- `cadmpeg check` includes bounded geometric orientation and order findings ([measurement.md](measurement.md)).
- The public [corpus manifest](../corpus/manifest.toml) tracks CC0 test fixtures verified by `corpus_manifest` integration tests.

## Priorities

- Expand geometry, topology, design, product, and presentation coverage within each declared format envelope; track open format questions in companion `*-open-items.md` files.
- Extend semantic writing and translation while preserving source fidelity and naming every loss.
- Strengthen persistent semantic identity across round trips and file revisions, and verify geometry within declared tolerances.
- Harden parsers, validators, and writers against malformed inputs and resource exhaustion while keeping output deterministic.
- Grow independent interoperability checks and public test fixtures across read and write paths.

## Formats

The registry covers Alibre, ASM/ACIS, CATIA V5, Creo Parametric, Creo View, eDrawings, FreeCAD, Fusion, IGES, Inventor, IronCAD, NX, Onshape, OpenUSD, Rhino, Solid Edge, SolidWorks, and STEP. Scope and open gaps for each format live in [format-support.md](format-support.md).

## Contributor entry points

- Donate focused CC0 CAD files through the [corpus process](../corpus/README.md).
- Settle a bounded item in a format's `*-open-items.md` document.
- Extend validation, measurement, semantic writing, or interoperability checks for a declared format envelope.
- Improve IR schema tooling, exporters, corpus tooling, raw-byte inspection, CLI ergonomics, or documentation.

See [CONTRIBUTING.md](../CONTRIBUTING.md) for DCO and clean-room provenance requirements.
