# cadmpeg

cadmpeg is a standalone command-line tool and Rust library that compiles parametric CAD design history across native formats, and inspects, measures, and exports native CAD files.

Decoders translate native CAD files into neutral CADIR v11. CADIR represents feature trees, sketches, constraints, expressions, configurations, persistent topological references, and stored geometry. Each writer translates the supported subset of that design into its target format. cadmpeg needs no embedded solid-modeling kernel or CAD application. It also exports geometry and product data to formats such as STEP, IGES, Rhino, OpenUSD, and Parasolid.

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

From source (Rust 1.89 or later):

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

List the design parameters, then change the pad length and save the edited history as CADIR:

```sh
cadmpeg query params corpus/freecad_fcstd/fixtures/design_history.FCStd
cadmpeg edit corpus/freecad_fcstd/fixtures/design_history.FCStd --set Pad.Length=12mm -o history.cadir.json
cadmpeg query history history.cadir.json
```

An edit can leave stored geometry stale. Check the `EDIT` column of `cadmpeg formats` before selecting an output format. `cadmpeg query lowering REPORT` lists editable, frozen, and omitted features when the writer reports them.

[`crates/cadmpeg/README.md`](crates/cadmpeg/README.md) documents every command.

Measurement definitions, tolerances, and unavailable-quantity codes are specified in [`docs/measurement.md`](docs/measurement.md).

## Format support

Each format has an integer level on the support ladder (L0 to L9). Run `cadmpeg inspect <file>` for file-specific capabilities and dialect detection.

<!-- generated: capability-lines -->

| Format                                                                                                               | Level | Stage          | Write |
| -------------------------------------------------------------------------------------------------------------------- | ----- | -------------- | ----- |
| [IGES](docs/format-support.md#iges)                                                                                  | L9    | Writes back    | Yes   |
| [STEP Part 21](docs/format-support.md#step-part-21)                                                                  | L8    | Full document  | Yes   |
| [FreeCAD `.FCStd`](docs/format-support.md#freecad-fcstd)                                                             | L5    | Shape complete | Yes   |
| [Fusion 360 `.f3d`](docs/format-support.md#fusion-360-f3d)                                                           | L5    | Shape complete | Yes   |
| [SolidCraft `.sc` and `.solidcraft`](docs/format-support.md#solidcraft-sc-and-solidcraft)                            | L5    | Shape complete | Yes   |
| [Alibre Design `.AD_PRT` and `.AD_ASM`](docs/format-support.md#alibre-design-ad_prt-and-ad_asm)                      | L4    | Design records | No    |
| [Onshape bundle](docs/format-support.md#onshape-bundle)                                                              | L4    | Design records | No    |
| [Shapr3D `.shapr`](docs/format-support.md#shapr3d-shapr)                                                             | L4    | Design records | No    |
| [SolidWorks `.sldprt`](docs/format-support.md#solidworks-sldprt)                                                     | L4    | Design records | Yes   |
| [ASM/ACIS bare `.sat`/`.smt`/`.smb`/`.sab` streams](docs/format-support.md#asmacis-bare-satsmtsmbsab-streams)        | L3    | Model          | No    |
| [Autodesk Inventor `.ipt` and `.iam`](docs/format-support.md#autodesk-inventor-ipt-and-iam)                          | L3    | Model          | No    |
| [CATIA V5 `.CATPart`](docs/format-support.md#catia-v5-catpart)                                                       | L3    | Model          | No    |
| [Creo View `.pvz`](docs/format-support.md#creo-view-pvz)                                                             | L3    | Model          | No    |
| [IronCAD `.ics`](docs/format-support.md#ironcad-ics)                                                                 | L3    | Model          | No    |
| [Rhino `.3dm`](docs/format-support.md#rhino-3dm)                                                                     | L3    | Model          | Yes   |
| [Siemens NX `.prt`](docs/format-support.md#siemens-nx-prt)                                                           | L3    | Model          | No    |
| [OpenUSD layers](docs/format-support.md#openusd-layers)                                                              | L2    | Geometry       | Yes   |
| [Solid Edge `.par`, `.psm`, and `.asm`](docs/format-support.md#solid-edge-par-psm-and-asm)                           | L2    | Geometry       | No    |
| [SolidWorks eDrawings `.eprt`, `.easm`, and `.edrw`](docs/format-support.md#solidworks-edrawings-eprt-easm-and-edrw) | L2    | Geometry       | No    |
| [Vectorworks `.vwx`](docs/format-support.md#vectorworks-vwx)                                                         | L2    | Geometry       | No    |
| [Creo Parametric `.prt`](docs/format-support.md#creo-parametric-prt)                                                 | L1    | Opened         | No    |
| [Siemens JT `.jt`](docs/format-support.md#siemens-jt-jt)                                                             | L1    | Opened         | No    |
| [3DXML (`.3dxml`)](docs/format-support.md#3dxml-3dxml)                                                               | L0    | Parsed         | No    |
| [3MF `.3mf`](docs/format-support.md#3mf-3mf)                                                                         | L0    | Parsed         | Yes   |
| [Ansys SpaceClaim and Discovery](docs/format-support.md#ansys-spaceclaim-and-discovery)                              | L0    | Parsed         | No    |
| [AutoCAD `.dwg`](docs/format-support.md#autocad-dwg)                                                                 | L0    | Parsed         | No    |
| [AutoCAD `.dxf`](docs/format-support.md#autocad-dxf)                                                                 | L0    | Parsed         | No    |
| [Autodesk Alias `.wire`](docs/format-support.md#autodesk-alias-wire)                                                 | L0    | Parsed         | No    |
| [Autodesk Revit `.rvt` and `.rfa`](docs/format-support.md#autodesk-revit-rvt-and-rfa)                                | L0    | Parsed         | No    |
| [Bentley MicroStation `.dgn`](docs/format-support.md#bentley-microstation-dgn)                                       | L0    | Parsed         | No    |
| [CATIA V4 `.model` and `.exp`](docs/format-support.md#catia-v4-model-and-exp)                                        | L0    | Parsed         | No    |
| [COLLADA `.dae`](docs/format-support.md#collada-dae)                                                                 | L0    | Parsed         | No    |
| [glTF 2.0 `.gltf` and `.glb`](docs/format-support.md#gltf-20-gltf-and-glb)                                           | L0    | Parsed         | No    |
| [Graphisoft ArchiCAD `.pln` and `.pla`](docs/format-support.md#graphisoft-archicad-pln-and-pla)                      | L0    | Parsed         | No    |
| [OFF `.off`](docs/format-support.md#off-off)                                                                         | L0    | Parsed         | Yes   |
| [Parasolid transmit files](docs/format-support.md#parasolid-transmit-files)                                          | L0    | Parsed         | Yes   |
| [Plasticity `.plasticity`](docs/format-support.md#plasticity-plasticity)                                             | L0    | Parsed         | No    |
| [PRC and 3D PDF `.prc` and `.pdf`](docs/format-support.md#prc-and-3d-pdf-prc-and-pdf)                                | L0    | Parsed         | No    |
| [SketchUp `.skp`](docs/format-support.md#sketchup-skp)                                                               | L0    | Parsed         | No    |
| [SolveSpace `.slvs`](docs/format-support.md#solvespace-slvs)                                                         | L0    | Parsed         | No    |
| [Stanford PLY `.ply`](docs/format-support.md#stanford-ply-ply)                                                       | L0    | Parsed         | Yes   |
| [STL `.stl`](docs/format-support.md#stl-stl)                                                                         | L0    | Parsed         | Yes   |
| [Wavefront OBJ `.obj`](docs/format-support.md#wavefront-obj-obj)                                                     | L0    | Parsed         | Yes   |
| [ZW3D `.z3`, `.z3prt`, and `.z3asm`](docs/format-support.md#zw3d-z3-z3prt-and-z3asm)                                 | L0    | Parsed         | No    |

<!-- /generated: capability-lines -->

Profiles and scoring rules are documented in [docs/format-support.md](docs/format-support.md); byte-level format specifications and open items are in [`docs/formats/`](docs/formats/).

## Pipeline

```text
input file -> container decoder -> format decoder -> CADIR -> validator -> exporter -> output + reports
```

- [CADIR version 11](docs/cad-ir.md) and [specification](docs/cadir-v11.md)
- [Upgrading from CADIR 10](docs/upgrading-to-cadir-11.md)
- [Architecture](docs/architecture.md)
- [Roadmap](docs/roadmap.md)

## Development

Build and run the fast test suite from the repository root:

```sh
cargo build --workspace
cargo test-workspace
```

Run an end-to-end smoke test:

```sh
cargo run -p cadmpeg-ir --example emit_cube > cube.cadir.json
cadmpeg convert cube.cadir.json -f step -o cube.step
```

## Contributing

Public test files are the primary need. Files dedicated to the public domain under CC0 can be contributed to the [corpus](corpus/README.md). Maintainer-curated NIST MBE PMI specimens follow a separate track under `LicenseRef-NIST-PD` ([corpus/nist-pmi/README.md](corpus/nist-pmi/README.md)).

Code and specification work:

- Implement or extend a codec from its format specification.
- Settle an open format item with byte-backed evidence.
- Contribute to validators, exporters, IR tooling, corpus tooling, or the CLI.

Pull requests require a DCO sign-off. Decoder and specification changes also require a provenance declaration. AI-assisted contributions are accepted when reviewed and concise, under the same clean-room rules: never pass vendor SDK material through a model. See [CONTRIBUTING.md](CONTRIBUTING.md), [LEGAL.md](LEGAL.md), and the [roadmap](docs/roadmap.md).

## Licensing

Code is licensed under [Apache-2.0](LICENSE). Documentation and format specifications are licensed under [CC BY 4.0](LICENSE-docs).

SolidWorks, Rhino, CATIA, Autodesk Fusion, Autodesk Inventor, Creo, NX, Parasolid, ShapeManager, ACIS, and other product names are trademarks of their respective owners. cadmpeg uses them solely to identify target file formats and is unaffiliated with any CAD vendor. See [LEGAL.md](LEGAL.md).
