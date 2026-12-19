# IronCAD scene files

These files are CC0-1.0 donations authored in IronCAD 2025 (27.0 Product Update 1 Service Pack 2, 64-bit build 19811). Each scene starts from a new, empty template, following the donation rules in [`../README.md`](../README.md).

Unless noted otherwise, scene units are millimetres, degrees, and kilograms; parts have no assigned material, a density of 7800 kg/m³, the default colour, and an anchor at the scene origin with no rotation. Volume, area, and mass values below are the quantities reported by IronCAD.

## Baseline parts

| File | Part | Kernel | Volume (mm³) | Area (mm²) | Mass (kg) |
| --- | --- | --- | ---: | ---: | ---: |
| `Box_50x40x25.ics` | 50 × 40 × 25 mm block | Parasolid | 50000 | 8500 | 0.390 |
| `Cylinder_50x50.ics` | Cylinder, diameter 50 mm, height 50 mm | Parasolid | 98174.770 | 11780.972 | 0.766 |
| `Block_ACIS_100x50x20.ics` | 100 × 50 × 20 mm block | ACIS | 100000 | 16000 | 0.780 |
| `Block_Parasolid_100x50x20.ics` | 100 × 50 × 20 mm block | Parasolid | 100000 | 16000 | 0.780 |

The blocks are catalog shapes sized by their handles. IronCAD displays 2 edges and no vertices on the cylinder, whereas its stored B-rep body adds a seam edge with 2 vertices.

## Placement and units

| File | Description |
| --- | --- |
| `Block_moved.ics` | 100 × 50 × 20 mm Parasolid block translated by the TriBall to (30, −20, 10) mm |
| `Block_rotated.ics` | 100 × 50 × 20 mm Parasolid block rotated by the TriBall 30° about Z at the scene origin |
| `Assembly_moved.ics` | Two 50 × 40 × 25 mm Parasolid blocks in one assembly, the second 25 mm above the first; the assembly (not its parts) is translated to (30, −20, 10) mm |
| `Block_inch.ics` | 4 × 2 × 1 in Parasolid block in a scene set to inches, degrees, and kilograms |
| `Assembly_nested.ics` | Assembly `Outer` containing the 20 × 10 × 5 mm Parasolid block `PartC` and nested assembly `Inner`; `Inner` contains blocks `PartA` and `PartB` with `PartB` 25 mm above `PartA`; `Inner` is positioned 10 mm above `Outer`'s origin, and `Outer` is translated to (30, −20, 10) mm |
| `Assembly_nested_moved.ics` | Same hierarchy as `Assembly_nested.ics`, with only `Outer` moved to (100, 50, 10) mm and rotated 90° about Z |

## Mixed scene

`Ironcad_2025_simple_test_parts.ics` combines scene-level parts and an assembly built from IntelliShapes sized by their handles:

- **Scene parts:** `Box_Parasolid`, `Cylinder_ACIS` (ACIS kernel), and `Compound_part` (a block combined with a cylinder containing a through hole and a blend).
- **`Assembly`:** contains `Part4` and `Part6`.

## Exports

### STEP exports

`Ironcad_2025_simple_test_parts.stp`, `Assembly_moved.stp`, `Assembly_nested.stp`, and `Assembly_nested_moved.stp` are AP214 STEP exports written by IronCAD from the scenes of the same name. They preserve the product tree, part placements, and body geometry of each scene. In `Assembly_moved.stp`, the assembly is the root product and its offset is folded into each part placement. In the nested exports, `Outer` is the root product.

### Parasolid transmit export

`Cylinder_50x50.x_t` is a Parasolid 34.0 text transmit export of the cylinder in `Cylinder_50x50.ics`. Its body has 3 faces, 3 edges, and 2 vertices: two rim circles and a straight seam edge connecting the vertices at (0.025, 0, 0) m and (0.025, 0, 0.05) m. The header values `USER`, `KEY`, and `FILE` are replaced with `unknown`. The [`cadmpeg-codec-xt`](../../crates/cadmpeg-codec-xt/README.md) codec reads `.x_t` text transmit files; this export does not have an entry in [`manifest.toml`](../manifest.toml).

## Requested fixtures

Export each requested assembly scene to STEP as well as `.ics`.

| Category | File | Description |
| --- | --- | --- |
| Assembly structure | `assembly_between_parts.ics` | One part, followed by an assembly of two parts, followed by a second part added after the assembly |
| Assembly structure | `assembly_only_assemblies.ics` | Nested assembly placed inside an outer assembly that contains no direct parts |
| History | `block_then_block.ics` | Single part with one block feature followed by a second block feature |
| History | `extrude_sketch.ics` | Single extrude feature driven by a 2D sketch profile |
| Geometry carriers | `block_fillet.ics` | Block with one edge filleted at radius 5 mm |
| Geometry carriers | `sphere.ics` | Single sphere shape, diameter 50 mm |
