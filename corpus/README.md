# cadmpeg corpus

This directory contains the public CAD test specimens actively read by tests in this repository. Each specimen is a file produced by a CAD application and committed with its provenance and SHA-256 digest so tests can verify codecs against real producer output. Every specimen in [`manifest.toml`](manifest.toml) must pass `cadmpeg check`, enforced by `cargo test -p cadmpeg --test integration corpus_manifest`.

To keep clones fast and offline tests small, `corpus/` is bounded by `scripts/check-corpus-budget.py` (1 MiB per new file and 64 MiB total). Admit a file here only when a test in this repository reads it. Bulk donations, systematic control sets, and designs that `cadmpeg` cannot decode yet belong in the dedicated public [`cadmpeg/corpus`](https://github.com/cadmpeg/corpus) repository; specifications and open items may cite files from a pinned `cadmpeg/corpus` release without promoting them into `corpus/`.

The corpus accepts two acquisition classes:

1. **Contributor-authored CC0 donations.** Files created from a blank or default template and dedicated under CC0-1.0 through the donation process below, following the clean-room policy in [LEGAL.md](../LEGAL.md).
2. **Third-party U.S. government public-domain specimens.** NIST-authored MBE PMI models and similar works not subject to U.S. copyright under 17 U.S.C. §105. These files are not CC0 dedications by cadmpeg, and cadmpeg does not claim authorship. They use `license = "LicenseRef-NIST-PD"`, preserve the publisher disclaimer, and record the official download URL, SHA-256 digest, and acquisition date. Maintainers curate this class from official publisher archives; see [`nist-pmi/README.md`](nist-pmi/README.md).

## Donation requirements (CC0)

A donated file must satisfy all of these requirements:

1. **You authored it.** You created the file yourself in the declared CAD application.
2. **You modeled every included part.** Start from a blank or default template so every part, material, and appearance in the file is your own work.
3. **Your CAD license permits sharing.** Author the file under license terms that allow public distribution of outputs; educational and trial EULAs often restrict sharing outputs.
4. **You dedicate it CC0-1.0.** You release the file into the public domain under [Creative Commons CC0 1.0](https://creativecommons.org/publicdomain/zero/1.0/), allowing unrestricted use as a decoder test fixture.
5. **Notes describe what it exercises.** Specify the surface type, feature, assembly structure, or edge case under test.
6. **It has a manifest entry.** Add a `[[file]]` entry in [`manifest.toml`](manifest.toml) as described below.

## How to donate

1. Author a file you can place in the public domain.
2. Compute its SHA-256 digest:
   ```sh
   shasum -a 256 my_part.f3d      # macOS
   sha256sum my_part.f3d          # Linux
   ```
3. Add a `[[file]]` entry describing the file to [`manifest.toml`](manifest.toml), using [`manifest.example.toml`](manifest.example.toml) as a template (see [Manifest format](#manifest-format)).
4. Open a pull request (or an issue if the file is large and needs attachment guidance) containing the file and its manifest entry. Confirm explicitly in the pull request or issue text that you dedicate the file under CC0-1.0, that every included part is your own work, and that your CAD license permits sharing it.

The `corpus_manifest` integration tests validate every manifest entry and specimen, and maintainers verify donation declarations before merging.

## Manifest format

Valid `format` keys are `f3d`, `fcstd`, `inventor`, `sldprt`, `catia`, `nx`, `creo`, `rhino`, `iges`, `step`, `sat`, `ironcad`, and `alibre`. Non-CAD files without a codec (such as spreadsheets and publisher READMEs) are omitted from `[[file]]`. See [`manifest.example.toml`](manifest.example.toml) for a full annotated template.

| Field | Required | Description |
| --- | --- | --- |
| `filename` | Yes | Path of the specimen relative to `corpus/` |
| `format` | Yes | Codec format key from the supported list above |
| `authoring_app` | Yes | Name of the authoring CAD application |
| `authoring_app_version` | Yes | Exact version string of the authoring application |
| `source_url` | Yes | Pull request, issue, or official download URL |
| `acquisition_date` | Yes | Acquisition date in `YYYY-MM-DD` format |
| `license` | Yes | `"CC0-1.0"` for contributor donations; `"LicenseRef-NIST-PD"` for NIST specimens (see [`nist-pmi/README.md`](nist-pmi/README.md)) |
| `sha256` | Yes | Lowercase hex SHA-256 digest of the committed bytes |
| `notes` | Yes | Purpose of the specimen and the constructs it exercises |
| `dialect` | Derived | Registry dialect ID pinned by `corpus_manifest` (see below) |
| `[file.expected_topology]` | No | Expected `bodies`, `faces`, `edges`, and `vertices` counts reported by the authoring application |

Minimal CC0 entry:

```toml
[[file]]
filename = "bracket_single_body.f3d"
format = "f3d"                       # f3d | fcstd | inventor | sldprt | catia | nx | creo | rhino | iges | step | sat | ironcad | alibre
authoring_app = "Autodesk Fusion 360"
authoring_app_version = "2.0.19426"
source_url = "https://github.com/example/cadmpeg-corpus/pull/1"
acquisition_date = "2026-07-14"
license = "CC0-1.0"
sha256 = "0000000000000000000000000000000000000000000000000000000000000000"
notes = "Minimal single prismatic body; exercises container and planar faces."

# Optional: expected topology, so decoders can assert against it.
[file.expected_topology]
bodies = 1
faces = 6
edges = 12
vertices = 8
```

Include only counts reported by the authoring application in `[file.expected_topology]`.

## The derived `dialect` field

Unlike the donor-supplied fields above, `dialect` is generated automatically. It records the [`crates/cadmpeg-registry/docs/dialects.toml`](../crates/cadmpeg-registry/docs/dialects.toml) identifier that the codec's `inspect()` implementation classifies from the file's bytes, pinned like a golden snapshot.

Do not write `dialect` by hand or copy it from the registry. Instead, run the manifest test in update mode and review the diff:

```sh
UPDATE_CORPUS_DIALECTS=1 cargo test -p cadmpeg --test integration corpus_manifest
```

Running `cargo test -p cadmpeg --test integration corpus_manifest` without the environment variable compares the pinned values against a fresh classification, so any codec change that reclassifies a corpus file fails the test. The test checks each `sha256` digest first because a pin applies only to the exact bytes from which it was derived.

`dialect` and `authoring_app_version` capture independent axes: `dialect` identifies the byte-level format variant, whereas `authoring_app_version` records what the producing application called itself. Because neither can be derived from the other, the manifest includes both.
