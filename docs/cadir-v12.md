<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CADIR v12

Version 12 uses the types and rules of [CADIR v11](cadir-v11.md) with these changes:

- Readers accept exactly `ir_version: "12"`. Earlier versions are refused. There is no migration.
- A `Split` feature can split bodies along Sketch curves: `SplitTool::Geometry.tools` picks `PickTarget::Sketch` or `PickTarget::SketchEntity`. A Sketch pick names an existing Sketch. Each selected Sketch curve exists and belongs to that Sketch. The Sketch owner precedes the split and is a dependency (CADIR v11 §5.3).

The sidecar and CLI report use version 12. Decode the source CAD file again to obtain a version-12 document.
