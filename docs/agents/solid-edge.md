# Solid Edge issue work

This guide covers issues `#1863` through `#1874` for the Solid Edge `.par`, `.psm`, and `.asm` reader tracked in [#1862](https://github.com/cadmpeg/cadmpeg/issues/1862). Each sub-issue provides `Known`, `Unknown`, and `How to verify` sections plus an attached CC0 repro set consisting of a before/after native pair and STEP exports. Those attached files are sufficient to work the issue; no Solid Edge license is needed. Follow [AGENTS.md](../../AGENTS.md) for code, writing, and test rules and [CONTRIBUTING.md](../../CONTRIBUTING.md) for checks and pull request requirements.

## Starting point

The Solid Edge reader lives in [`crates/cadmpeg-codec-solidedge`](../../crates/cadmpeg-codec-solidedge). Consult the format documentation before deriving offsets or semantics:

- Settled format facts: [`docs/formats/solidedge.md`](../formats/solidedge.md)
- Fixed byte-offset layouts: [`docs/layouts/solidedge.toml`](../layouts/solidedge.toml)
- Open questions: [`docs/formats/solidedge-open-items.md`](../formats/solidedge-open-items.md)

The sub-issue's `Known` section summarizes the facts that bear on that task.

## Inspect the repro files

Download the attachments into a scratch directory outside the repository, then list and extract the streams with the `cadmpeg` CLI (`cargo build -q -p cadmpeg`):

```sh
cadmpeg inspect container before.par
cadmpeg inspect extract before.par "$stream" -o before.stream
cadmpeg inspect extract after.par "$stream" -o after.stream
cadmpeg inspect cmp before.stream after.stream
```

Copy each stream path byte for byte from the container listing because some stream names start with a control character. Inspect changed spans with `cadmpeg inspect hex`, `find`, `strings`, `read`, and `struct`. Formulate a hypothesis with record boundary, tag, width, byte order, count, reference scope, and unit, then check it against every attached file.

`inspect extract` refuses to overwrite an existing output file; choose a new output path or delete the previous file first. Saving in Solid Edge introduces save noise across several streams on every save. Making a second save of the base file without edits reveals which spans are save noise; compare each variant against both baseline saves.

## Verify against STEP

After implementing the decoder changes, decode and check both native files and their STEP exports, and compare their geometry:

```sh
cadmpeg dump after.par -o after.native.json
cadmpeg dump after.step -o after.step.json
cadmpeg check after.par
cadmpeg query counts after.native.json
cadmpeg query counts after.step.json
cadmpeg measure after.native.json
cadmpeg measure after.step.json
cadmpeg diff after.native.json after.step.json --geometry
```

Body and face counts, volume, and bounding box must agree within the tolerances in [docs/measurement.md](../measurement.md), and the issue's `How to verify` procedure must pass. Tests must be synthetic and built from the specification. Because there is no shared builder for a compound file with named streams, extend [`crates/cadmpeg-codec-solidedge/src/test_support.rs`](../../crates/cadmpeg-codec-solidedge/src/test_support.rs) starting from `cadmpeg_test_support::compound`.

The layout generator emits only the constants that the crate reads, and the layout-table test compiles the crate. When adding a new record to [`docs/layouts/solidedge.toml`](../layouts/solidedge.toml), write its module in [`crates/cadmpeg-codec-solidedge/src/layout.rs`](../../crates/cadmpeg-codec-solidedge/src/layout.rs) in the generated form first, then regenerate with `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

Every new production `const MAX_*` requires a `// resource-cap: MAX_NAME = KIND` marker on the line immediately before its declaration, following [Decode resource caps](../decode-resource-caps.md#production-classifications). Run `python3 scripts/check-resource-caps.py` to verify markers and print updated counts.

## When to ask

Ask on the issue if a needed repro variant is missing, two layouts fit the evidence equally well, or the change requires a CADIR wire change. When requesting a new pair, specify the exact before/after edit, units, and STEP exports needed. A donor with a licensed Solid Edge installation (including Community Edition) can build it from a blank default template and attach it under CC0-1.0 following [`corpus/README.md`](../../corpus/README.md).

The standard recipe set comes from the public [Solid Edge Fixture Builder](https://fixtures.dutchmancad.xyz/builders/solidedge/). For issues `#1863` and `#1865` through `#1874`, the [Solid Edge repro generator](https://fixtures.dutchmancad.xyz/builders/solidedge/repro/) builds the before/after pair: `build_repro.ps1 -Issue <n>` writes a new folder per run, strips identity data, scans the output, and reports `PASS` or `FAIL`. Attach only files from a run that reports `PASS`.
