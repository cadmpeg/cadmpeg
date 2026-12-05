<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CADIR v12

Version 12 uses the types and rules of [CADIR v11](cadir-v11.md) with these changes:

- Readers accept exactly `ir_version: "12"`. Earlier versions are refused. There is no migration.
- `SplitBodyTool` adds `Path(PathRef)`, serialized with kind `path`. The path names the splitting curves.
- A split-body path uses the split-face path rules. A Sketch path names an existing Sketch. Each selected Sketch curve exists and belongs to that Sketch. The Sketch owner precedes the split and is a dependency.

The sidecar and CLI report use version 12. Decode the source CAD file again to obtain a version-12 document.
