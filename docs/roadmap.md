# cadmpeg roadmap

The goal of cadmpeg is standalone cross-format parametric CAD conversion. cadmpeg reads proprietary native CAD files into neutral CADIR v11—extracting feature trees, sketches, constraints, expressions, configurations, persistent topological references, and stored historical states—and compiles them into editable native target files with live parametric behavior. [Format support](format-support.md) lists current capabilities and proof criteria, and the [dialect support registry](../crates/cadmpeg-registry/docs/dialect-support.toml) declares each format's read and write envelope.

Cross-format parametric compilation runs standalone with no embedded solid-modeling kernel and no runtime dependency on any CAD application ([architecture.md](architecture.md#parametric-compilation-model)). Current work deepens end-to-end parametric lowering, persistent reference preservation, and behavioral edit verification through neutral CADIR v11 before scaling across every format pair.

## Current foundation

- CADIR v11 ships with a committed [JSON Schema](../crates/cadmpeg-ir/schema/cadir.schema.json).
- `cadmpeg check` includes bounded geometric orientation and order findings ([measurement.md](measurement.md)).
- The public [corpus manifest](../corpus/manifest.toml) tracks CC0 test fixtures verified by `corpus_manifest` integration tests.

## Priorities

- Deepen parametric design-history decoding and native target synthesis through CADIR v11 so converted files survive parameter edits, feature suppressions, pattern-count changes, cache-free reopen, and expected failures.
- Add explicit, dependency-aware partial fallback for source features and topological references that cannot lower natively. Freeze only the required boundary and report every severed upstream link.
- Expand geometry, topology, design, product, and presentation coverage within each declared format envelope, tracking open format questions in companion `*-open-items.md` files.
- Strengthen persistent semantic identity across round trips and file revisions, and verify geometry within declared tolerances.
- Harden parsers, validators, and writers against malformed inputs and resource exhaustion while keeping output deterministic.
- Grow independent interoperability checks and public test fixtures across read and write paths.

## Formats

The registry covers Alibre, ASM/ACIS, CATIA V5, Creo Parametric, Creo View, eDrawings, FreeCAD, Fusion, IGES, Inventor, IronCAD, NX, Onshape, OpenUSD, Parasolid, Rhino, SolidCraft, Solid Edge, SolidWorks, and STEP. Scope and open gaps for each format are documented in [format-support.md](format-support.md).

Formats without design history (such as exchange, geometry, and visualization formats, including JT, AP242 Domain Model XML, QIF, 3DXML, PRC, and U3D) are in scope in this repository up to the level each format supports, with inapplicable history levels marked inapplicable as defined in [format-support.md](format-support.md). Dedicated maintainer effort prioritizes existing formats first, and contributions for additional formats are welcome under [LEGAL.md](../LEGAL.md).

## Contributor entry points

- Donate focused CC0 CAD files through the [corpus process](../corpus/README.md).
- Settle a bounded item in a format's `*-open-items.md` document.
- Extend validation, measurement, semantic writing, parametric lowering, or interoperability checks for a declared format envelope.
- Improve IR schema tooling, exporters, corpus tooling, raw-byte inspection, CLI ergonomics, or documentation.

See [CONTRIBUTING.md](../CONTRIBUTING.md) for DCO and clean-room provenance requirements.
