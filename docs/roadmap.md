# cadmpeg roadmap

The goal of cadmpeg is standalone cross-CAD parametric design-history compilation. cadmpeg reads proprietary native CAD files into neutral CADIR v11. It extracts feature trees, sketches, constraints, expressions, configurations, persistent topological references, and stored historical states, then compiles them into editable native target files with live parametric behavior. [Format support](format-support.md) lists current capabilities and proof criteria. The [dialect support registry](../crates/cadmpeg-registry/docs/dialect-support.toml) declares each format's read and write envelope.

## Sequencing

Cross-format parametric compilation follows an asymmetric sequence instead of building every source and target pair at once.

1. **One target first.** The immediate milestone is a one-way path from proprietary native CAD files through CADIR v11 into native SolidCraft (`.sc` and `.solidcraft`) files that reopen and rebuild cleanly without cached geometry.
2. **Depth on Fusion `.f3d` before breadth.** Autodesk Fusion `.f3d` is the lead source format for end-to-end parametric compilation into SolidCraft. This path drives coverage of feature trees, sketch constraints, expressions, persistent topological references, and dependency-aware fallback.
3. **Additional source formats on the same IR.** After the CADIR v11 design model and the SolidCraft compiler handle Fusion parts under edits and rebuilds, other source formats in the registry lower through the same neutral IR into SolidCraft and later parametric targets.

cadmpeg runs standalone with no embedded solid-modeling kernel and no runtime dependency on SolidCraft or any other CAD application. During development and testing, `solidcraft-cli` is an external verification oracle for rebuilds, edits, and cache-free reopens ([architecture.md](architecture.md#parametric-compilation-model)).

## Current foundation

- CADIR v11 ships with a committed [JSON Schema](../crates/cadmpeg-ir/schema/cadir.schema.json).
- `cadmpeg-codec-solidcraft` decodes `.sc` and `.solidcraft` designs and writes verbatim, patched, and synthesized SolidCraft files from neutral IR.
- `cadmpeg check` includes bounded geometric orientation and order findings ([measurement.md](measurement.md)).
- The public [corpus manifest](../corpus/manifest.toml) tracks CC0 test fixtures verified by `corpus_manifest` integration tests.

## Priorities

- Deepen Fusion `.f3d` design-history decoding and SolidCraft parametric synthesis so converted parts survive parameter edits, feature suppressions, pattern-count changes, cache-free reopen, and expected failures.
- Add explicit, dependency-aware partial fallback for source features and topological references that cannot lower natively. Freeze only the required boundary and report every severed upstream link.
- Expand geometry, topology, design, product, and presentation coverage within each declared format envelope. Track open format questions in companion `*-open-items.md` files.
- Strengthen persistent semantic identity across round trips and file revisions, and verify geometry within declared tolerances.
- Harden parsers, validators, and writers against malformed inputs and resource exhaustion while keeping output deterministic.
- Grow independent interoperability checks and public test fixtures across read and write paths.

## Formats

The registry covers Alibre, ASM/ACIS, CATIA V5, Creo Parametric, Creo View, eDrawings, FreeCAD, Fusion, IGES, Inventor, IronCAD, NX, Onshape, OpenUSD, Parasolid, Rhino, SolidCraft, Solid Edge, SolidWorks, and STEP. Scope and open gaps for each format live in [format-support.md](format-support.md).

## Contributor entry points

- Donate focused CC0 CAD files through the [corpus process](../corpus/README.md).
- Settle a bounded item in a format's `*-open-items.md` document.
- Extend validation, measurement, semantic writing, parametric lowering, or interoperability checks for a declared format envelope.
- Improve IR schema tooling, exporters, corpus tooling, raw-byte inspection, CLI ergonomics, or documentation.

See [CONTRIBUTING.md](../CONTRIBUTING.md) for DCO and clean-room provenance requirements.
