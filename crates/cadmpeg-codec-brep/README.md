<!-- SPDX-License-Identifier: Apache-2.0 -->

# cadmpeg-codec-brep

Inspector, decoder, and text writer for standalone Open CASCADE BRep (`.brep`,
`.brp`) files using the shared `cadmpeg-brep` parser and topology transfer
crate.

Supports text (`CASCADE Topology V1..V3`, with or without the
`DBRep_DrawableShape` marker) and binary (`Open CASCADE Topology V1..V4`)
streams, decoding exact B-rep topology, analytic/NURBS/procedural curves and
surfaces, parameter-space curves, locations, and triangulations into `CadIr`.
Because BRep files carry no unit metadata, lengths are assumed to be
millimeters (`brep/document.units-assumed`). `BrepEncoder` writes
`CASCADE Topology V3` text files with every shown placed body via a
caller-supplied planner; `cadmpeg-registry` supplies the planner of
`cadmpeg-codec-freecad`.

<!-- generated: capability brep -->

Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#open-cascade-brep-brep-and-brp)).

<!-- /generated: capability brep -->
