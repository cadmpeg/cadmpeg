# cadmpeg

Command-line tool and Rust library for inspecting, measuring, and converting native CAD files.

Native CAD formats are proprietary and sparsely documented. cadmpeg implements standalone decoders and writers in Rust using legally possessed CAD files and public specifications. Vendor SDKs, decompiled binaries, and confidential material are prohibited ([LEGAL.md](LEGAL.md)).

## Install

Homebrew (macOS):

```sh
brew install cadmpeg/tap/cadmpeg
```

Shell installer (macOS, Linux):

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/cadmpeg/cadmpeg/releases/latest/download/cadmpeg-installer.sh | sh
```

PowerShell (Windows):

```powershell
powershell -ExecutionPolicy Bypass -c "irm https://github.com/cadmpeg/cadmpeg/releases/latest/download/cadmpeg-installer.ps1 | iex"
```

From source (Rust 1.88 or later):

```sh
git clone https://github.com/cadmpeg/cadmpeg
cd cadmpeg
cargo install --path crates/cadmpeg
```

## Quick start

Inspect a container and detect its dialect:

```sh
cadmpeg inspect part.sldprt
```

Convert a native file to STEP:

```sh
cadmpeg convert part.f3d -o part.step
```

```text
decode report (f3d): depth=geometry, geometry_transferred=true
...
check: OK (0 error(s), 0 warning(s))
wrote part.step (... entities, sha256 ...)
```

Measure a single face or all cylindrical faces:

```sh
cadmpeg measure part.step --face face#46
cadmpeg measure part.step --faces --kind cylinder --tsv
```

Compare geometry between two files, such as a native part and its STEP export:

```sh
cadmpeg diff part.f3d part.step --geometry
```

Measurement definitions, tolerances, and unavailable-quantity codes are specified in [`docs/measurement.md`](docs/measurement.md).

## Format support

Each format carries an integer level on the support ladder (L0 to L9). Run `cadmpeg inspect <file>` for file-specific capabilities and dialect detection.

<!-- generated: capability-lines -->

- **Autodesk Inventor `.ipt` and `.iam`**: L3 ([profile](docs/format-support.md#autodesk-inventor-ipt-and-iam))
- **ASM/ACIS bare `.sat`/`.smt`/`.smb`/`.sab` streams**: L3 ([profile](docs/format-support.md#asmacis-bare-satsmtsmbsab-streams))
- **FreeCAD `.FCStd`**: L5 ([profile](docs/format-support.md#freecad-fcstd))
- **IGES**: L9 ([profile](docs/format-support.md#iges))
- **Rhino `.3dm`**: L2 ([profile](docs/format-support.md#rhino-3dm))
- **SolidWorks `.sldprt`**: L3 ([profile](docs/format-support.md#solidworks-sldprt))
- **Fusion 360 `.f3d`**: L5 ([profile](docs/format-support.md#fusion-360-f3d))
- **Siemens NX `.prt`**: L1 ([profile](docs/format-support.md#siemens-nx-prt))
- **CATIA V5 `.CATPart`**: L3 ([profile](docs/format-support.md#catia-v5-catpart))
- **Creo Parametric `.prt`**: L1 ([profile](docs/format-support.md#creo-parametric-prt))
- **Creo View `.pvz`**: L3 ([profile](docs/format-support.md#creo-view-pvz))
- **SolidWorks eDrawings `.eprt` and `.easm`**: L2 ([profile](docs/format-support.md#solidworks-edrawings-eprt-and-easm))
- **Alibre Design `.AD_PRT` and `.AD_ASM`**: L3 ([profile](docs/format-support.md#alibre-design-ad_prt-and-ad_asm))
- **OpenUSD layers**: L2 ([profile](docs/format-support.md#openusd-layers))
- **STEP Part 21**: L8 ([profile](docs/format-support.md#step-part-21))
- **Solid Edge `.par`, `.psm`, and `.asm`**: L2 ([profile](docs/format-support.md#solid-edge-par-psm-and-asm))
- **IronCAD `.ics`**: L0 ([profile](docs/format-support.md#ironcad-ics))
- **Onshape bundle**: L4 ([profile](docs/format-support.md#onshape-bundle))

<!-- /generated: capability-lines -->

Profiles and scoring rules live in [docs/format-support.md](docs/format-support.md). Byte-level format specifications and open items live in [`docs/formats/`](docs/formats/).

## Pipeline

```text
input file -> container decoder -> format decoder -> CADIR -> validator -> exporter -> output + reports
```

- [CADIR version 11](docs/cad-ir.md) and [specification](docs/cadir-v11.md)
- [Upgrading from CADIR 10](docs/upgrading-to-cadir-11.md)
- [Architecture](docs/architecture.md)
- [Format support](docs/format-support.md)
- [Roadmap](docs/roadmap.md)

## Development

Build and run the fast test suite from the repository root:

```sh
cargo build --workspace
cargo test-fast
```

Run an end-to-end smoke test:

```sh
cargo run -p cadmpeg-ir --example emit_cube > cube.cadir.json
cadmpeg convert cube.cadir.json -f step -o cube.step
```

## Contributing

Public test files are the primary need. Files dedicated to the public domain under CC0 can be contributed to the [corpus](corpus/README.md). Maintainer-curated NIST MBE PMI specimens sit on a separate track under `LicenseRef-NIST-PD` ([corpus/nist-pmi/README.md](corpus/nist-pmi/README.md)).

Code and specification work:

- Implement or extend a codec from its format specification.
- Settle an open format item with byte-backed evidence.
- Contribute to validators, exporters, IR tooling, corpus tooling, or the CLI.

Pull requests require a DCO sign-off. Decoder and specification changes also require a provenance declaration. AI-assisted contributions are accepted when reviewed and concise, under the same clean-room rules: never pass vendor SDK material through a model. See [CONTRIBUTING.md](CONTRIBUTING.md), [LEGAL.md](LEGAL.md), and the [roadmap](docs/roadmap.md).

## Licensing

Code is licensed under [Apache-2.0](LICENSE). Documentation and format specifications are licensed under [CC BY 4.0](LICENSE-docs).

SolidWorks, Rhino, CATIA, Autodesk Fusion, Autodesk Inventor, Creo, NX, Parasolid, ShapeManager, ACIS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See [LEGAL.md](LEGAL.md).
