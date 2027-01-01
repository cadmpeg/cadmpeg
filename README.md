# cadmpeg

cadmpeg is a compiler for CAD designs. It decodes and lowers SolidWorks, Fusion, CATIA, NX, Inventor, FreeCAD, and dozens of other formats through CADIR, an intermediate representation for geometry, sketches, parameters, feature trees, and assemblies.

Built clean-room in Rust ([LEGAL.md](LEGAL.md)), cadmpeg runs as a CLI or a library to convert designs across formats, inspect containers and feature timelines, measure parts, diff models, and edit parameters.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/inspect-dark.svg">
  <img alt="The bytes of an Inventor file, the features cadmpeg reads from them, and the part" src="docs/images/inspect-light.svg">
</picture>

## Install

```sh
# macOS
brew install cadmpeg/tap/cadmpeg

# macOS and Linux
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/cadmpeg/cadmpeg/releases/latest/download/cadmpeg-installer.sh | sh

# Windows
powershell -ExecutionPolicy Bypass -c "irm https://github.com/cadmpeg/cadmpeg/releases/latest/download/cadmpeg-installer.ps1 | iex"

# Rust 1.89 or later
cargo install cadmpeg
```

## Usage

```sh
# Convert
cadmpeg convert part.f3d -o part.solidcraft
cadmpeg convert part.sldprt -o part.step

# Inspect and query
cadmpeg inspect part.sldprt         # container structure and format dialect
cadmpeg query features part.sldprt  # feature timeline
cadmpeg query params part.sldprt    # parameters and expressions
cadmpeg measure part.sldprt         # volume, area, centroid, bounding box

# Validate, compare, and edit
cadmpeg check part.sldprt
cadmpeg diff a.f3d b.step --geometry
cadmpeg edit part.f3d --set width=30mm -o part.solidcraft
```

See the [CLI guide](crates/cadmpeg/README.md) for all subcommands and options.

## Format support

<!-- generated: capability-lines -->

| Design formats                                                                                 | Level | Read geometry | Read design | Write geometry | Write design |
| ---------------------------------------------------------------------------------------------- | :---: | :-----------: | :---------: | :------------: | :----------: |
| [SolidCraft](docs/format-support.md#solidcraft-sc-and-solidcraft) `.sc` `.solidcraft`          |   L5  |       ●       |      ●      |       ●        |      ◐       |
| [FreeCAD](docs/format-support.md#freecad-fcstd) `.FCStd`                                       |   L5  |       ●       |      ●      |       ◐        |      ◐       |
| [Fusion](docs/format-support.md#fusion-360-f3d) `.f3d` `.f3z`                                  |   L5  |       ●       |      ●      |       ◐        |      ◐       |
| [SolidWorks](docs/format-support.md#solidworks-sldprt) `.sldprt` `.sldasm` `.slddrw`           |   L4  |       ●       |      ●      |       ◐        |      ◐       |
| [Alibre](docs/format-support.md#alibre-design-ad_prt-and-ad_asm) `.AD_PRT` `.AD_ASM` `.ad_drw` |   L4  |       ●       |      ●      |                |              |
| [Onshape](docs/format-support.md#onshape-bundle) `.onshape-bundle`                             |   L4  |       ●       |      ●      |                |              |
| [Shapr3D](docs/format-support.md#shapr3d-shapr) `.shapr`                                       |   L4  |       ●       |      ●      |                |              |
| [Rhino](docs/format-support.md#rhino-3dm) `.3dm`                                               |   L3  |       ●       |      ◐      |       ◐        |              |
| [CATIA](docs/format-support.md#catia-v5-catpart) `.CATPart` `.catproduct` `.catdrawing`        |   L3  |       ●       |      ◐      |                |              |
| [Inventor](docs/format-support.md#autodesk-inventor-ipt-and-iam) `.ipt` `.iam` `.idw` `.ipn`   |   L3  |       ●       |      ◐      |                |              |
| [IronCAD](docs/format-support.md#ironcad-ics) `.ics` `.icd`                                    |   L3  |       ●       |      ◐      |                |              |
| [NX](docs/format-support.md#siemens-nx-prt) `.prt`                                             |   L3  |       ●       |      ◐      |                |              |
| [Revit](docs/format-support.md#autodesk-revit-rvt-and-rfa) `.rvt` `.rfa`                       |   L3  |       ●       |      ◐      |                |              |
| [AutoCAD DWG](docs/format-support.md#autocad-dwg) `.dwg`                                       |   L3  |       ●       |             |                |              |
| [PRC](docs/format-support.md#prc-and-3d-pdf-prc-and-pdf) `.prc` `.pdf`                         |   L3  |       ●       |             |                |              |
| [SketchUp](docs/format-support.md#sketchup-skp) `.skp` `.skb`                                  |   L3  |       ●       |             |                |              |
| [Vectorworks](docs/format-support.md#vectorworks-vwx) `.vwx`                                   |   L2  |       ◐       |      ◐      |                |              |
| [Solid Edge](docs/format-support.md#solid-edge-par-psm-and-asm) `.par` `.psm` `.asm` `.dft`    |   L2  |       ◐       |             |                |              |
| [Creo](docs/format-support.md#creo-parametric-prt) `.prt` `.asm` `.drw`                        |   L1  |       ◐       |      ◐      |                |              |
| [3MF](docs/format-support.md#3mf-3mf) `.3mf`                                                   |   L0  |               |             |       ◐        |              |
| [MJCF](docs/format-support.md#mujoco-mjcf-xml-and-mjcf) `.mjcf` `.xml`                         |   L0  |               |             |       ◐        |              |
| [OFF](docs/format-support.md#off-off) `.off`                                                   |   L0  |               |             |       ◐        |              |
| [QIF](docs/format-support.md#quality-information-framework-qif) `.qif`                         |   L0  |               |             |       ◐        |              |
| [Stanford PLY](docs/format-support.md#stanford-ply-ply) `.ply`                                 |   L0  |               |             |       ◐        |              |
| [STL](docs/format-support.md#stl-stl) `.stl`                                                   |   L0  |               |             |       ◐        |              |
| [URDF](docs/format-support.md#urdf-urdf) `.urdf`                                               |   L0  |               |             |       ◐        |              |
| [Wavefront OBJ](docs/format-support.md#wavefront-obj-obj) `.obj`                               |   L0  |               |             |       ◐        |              |
| [IDF](docs/format-support.md#intermediate-data-format-emn-and-emp) `.emn` `.emp`               |   L0  |               |      ◐      |                |              |

| Geometry formats                                                                                    | Level | Read geometry | Write geometry |
| --------------------------------------------------------------------------------------------------- | :---: | :-----------: | :------------: |
| [IGES](docs/format-support.md#iges) `.iges` `.igs`                                                  |   L9  |       ●       |       ●        |
| [STEP](docs/format-support.md#step-part-21) `.step` `.stp` `.stpz` `.stpa` `.stpx` `.stpxz`         |   L8  |       ●       |       ●        |
| [Open CASCADE BRep](docs/format-support.md#open-cascade-brep-brep-and-brp) `.brep` `.brp`           |   L3  |       ●       |       ◐        |
| [ACIS](docs/format-support.md#asmacis-bare-satsmtsmbsab-streams) `.sat` `.sab` `.smt` `.smb`        |   L3  |       ●       |                |
| [Creo View](docs/format-support.md#creo-view-pvz) `.pvz`                                            |   L3  |       ●       |                |
| [USD](docs/format-support.md#openusd-layers) `.usd` `.usda` `.usdc` `.usdz`                         |   L2  |       ◐       |       ◐        |
| [eDrawings](docs/format-support.md#solidworks-edrawings-eprt-easm-and-edrw) `.easm` `.edrw` `.eprt` |   L2  |       ◐       |                |
| [SVG](docs/format-support.md#scalable-vector-graphics-svg) `.svg`                                   |   L2  |       ◐       |                |
| [JT](docs/format-support.md#siemens-jt-jt) `.jt`                                                    |   L1  |       ◐       |                |
| [Parasolid](docs/format-support.md#parasolid-transmit-files) `.x_b` `.x_t` `.xmt_bin` `.xmt_txt`    |   L0  |       ◐       |       ◐        |

Container parsed (L0): [3DXML](docs/format-support.md#3dxml-3dxml), [ArchiCAD](docs/format-support.md#graphisoft-archicad-pln-and-pla), [ASCON KOMPAS-3D](docs/format-support.md#ascon-kompas-3d-m3d-a3d-and-cdw), [AutoCAD DXF](docs/format-support.md#autocad-dxf), [Autodesk Alias WIRE](docs/format-support.md#autodesk-alias-wire), [Autodesk DWF](docs/format-support.md#autodesk-dwf-dwf-and-dwfx), [Autodesk Navisworks](docs/format-support.md#autodesk-navisworks-nwd-and-nwc), [BRL-CAD](docs/format-support.md#brl-cad-g), [C3D Labs Geometric Kernel](docs/format-support.md#c3d-labs-geometric-kernel-c3d), [CATIA CGR](docs/format-support.md#catia-graphical-representation-cgr), [CATIA V4](docs/format-support.md#catia-v4-model-and-exp), [COLLADA](docs/format-support.md#collada-dae), [FBX](docs/format-support.md#fbx-fbx), [glTF 2.0](docs/format-support.md#gltf-20-gltf-and-glb), [IDX](docs/format-support.md#prostep-ivip-edmd--idx-idx), [IFC](docs/format-support.md#industry-foundation-classes-ifc-and-ifczip), [Kubotek KeyCreator / CADKEY](docs/format-support.md#kubotek-keycreator--cadkey-ckd), [MicroStation DGN](docs/format-support.md#bentley-microstation-dgn), [OpenSCAD](docs/format-support.md#openscad-csg-and-scad), [Plasticity](docs/format-support.md#plasticity-plasticity), [PTC Creo Elements/Direct](docs/format-support.md#ptc-creo-elementsdirect-pkg-bdl-sdpc-and-sdac), [SolveSpace](docs/format-support.md#solvespace-slvs), [SpaceClaim / Discovery](docs/format-support.md#ansys-spaceclaim-and-discovery), [TopSolid](docs/format-support.md#topsolid-topprt-topasm-and-top), [U3D](docs/format-support.md#universal-3d-and-3d-pdf-u3d-and-pdf), [VDA-FS](docs/format-support.md#vda-fs-vda), [ZW3D](docs/format-support.md#zw3d-z3-z3prt-and-z3asm).

<!-- /generated: capability-lines -->

[Support levels](docs/format-support.md#levels) are cumulative across each format's declared dialects, from L0 to L9. Capabilities above a format's cumulative score appear as extras in the tables above. Byte-level format specifications and open items are in [`docs/formats/`](docs/formats/).

## Architecture

```text
 .f3d     ─┐                            ┌─  .solidcraft
 .sldprt  ─┼─ decode ─▶ CADIR ─▶ lower ─┼─  .FCStd
 .CATPart ─┘                            └─  .step
```

Every decoder emits CADIR v11 as flat, typed entity arenas linked by persistent IDs, paired with a source-fidelity sidecar for provenance and retained native records. Each writer lowers that model into its target format, so codecs compose through one IR instead of pairwise converters.

cadmpeg embeds no solid-modeling kernel. Native CAD files store evaluated B-rep geometry alongside their design history, which `measure`, `diff --geometry`, and geometry writers read directly. Parametric writers lower construction steps and symbolic topological references into the target format so the target CAD engine rebuilds the solid on open. When a feature has no native equivalent, lowering freezes only the required dependency boundary and records the cut in the export report.

Run `cadmpeg dump` to emit canonical CADIR JSON. See [docs/architecture.md](docs/architecture.md) and the [CADIR v11 specification](docs/cadir-v11.md).

## Library

Depend on `cadmpeg-registry` for format detection across all codecs (disable default features to pick specific formats), or use individual `cadmpeg-codec-*` crates directly.

```sh
cargo add cadmpeg-registry cadmpeg-core cadmpeg-ir
```

```rust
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

- [`cadmpeg-registry`](crates/cadmpeg-registry/README.md): format detection, container inspection, encoder construction, and validation.
- [`cadmpeg-ir`](crates/cadmpeg-ir/README.md): `CadIr` v11 document model, codec traits, structural diff, and JSON schema.
- [`cadmpeg-core`](crates/cadmpeg-core/README.md): decode budgets, container views, and options shared across codecs.

## Contributing

Public CAD test files under CC0 are welcome through the [corpus donation guide](corpus/README.md). For codec, specification, CLI, or IR work, see [CONTRIBUTING.md](CONTRIBUTING.md) and the [roadmap](docs/roadmap.md).

All decoder and format specification work follows the clean-room rules in [LEGAL.md](LEGAL.md).

## License

Code is licensed under [Apache-2.0](LICENSE). Documentation and format specifications are licensed under [CC BY 4.0](LICENSE-docs). Product names are trademarks of their respective owners. cadmpeg is unaffiliated with any CAD vendor.
