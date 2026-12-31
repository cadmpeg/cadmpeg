<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# IDF open items

### IDF-1. Solid B-rep extrusion synthesis for boards, cutouts, holes, and library footprints

**Question.** How should `.BOARD_OUTLINE`, `.OTHER_OUTLINE`, `.DRILLED_HOLES`, and `.ELECTRICAL`/`.MECHANICAL` outlines with non-zero thickness or height be lowered into closed CADIR B-rep solid bodies alongside their 2D sketches?

**Known.** Resolved for well-formed positive-thickness outlines and qualifying board drilled holes: `cadmpeg-codec-idf` synthesizes closed, orientable, 2-manifold exact analytic CADIR B-rep solids (`PlaneSurface` top/bottom/straight-side faces, `CylinderSurface` arc/circle/bore side faces, involutive `radial_next` twins, classified outer/inner loops, and exact 2D `Pcurve`s) attached to the owning `ProductDefinition::bodies` and registered in `DesignScope::unproduced` alongside the 2D sketches. Outlines with zero/non-positive thickness, open/degenerate/self-intersecting/overlapping loops, or out-of-bounds/overlapping drilled holes fall back honestly to `idf/body.extrusion-pending`. `idf/holes.ecad-attributes-unmodeled` continues to record ECAD plating/type/associated-part metadata kept as source attributes.

**Need.** Extend real-file evaluation coverage across diverse IDF 2.0/3.0 boards with complex multi-island/concave-arc outlines and verify downstream exporters against the synthesized solids.

### IDF-2. Multi-file `.emn` and `.emp` companion library binding

**Question.** How should `cadmpeg` locate, admit, and bind a companion `.emp` library file to `.PLACEMENT` component prototypes declared in a `.emn` board file?

**Known.** A single-file `.emn` decode emits each distinct `(package_name, part_number)` as an external `ProductDefinition` (`Storage::External`) referenced by root `Occurrence` placements with exact 3D transforms (`TOP`/`BOTTOM`, Z offset, rotation) and reports `idf/library.external-unresolved`.

**Need.** Define sibling-file discovery or explicit decode-set assembly rules for `.emn` + `.emp` pairs so component occurrences resolve against embedded `.ELECTRICAL`/`.MECHANICAL` definitions without breaking single-file isolation.

### IDF-3. IDF 4.0 extended entity sections and ECAD constraint semantics

**Question.** Which IDF 4.0 object-oriented extensions (layer stackups, traces, pads, vias, shapes, and ownership rules) occur in real-world IDF 4.0 exports and warrant dedicated typed CADIR lowering beyond the IDF 2.0/3.0 section vocabulary?

**Known.** IDF 4.0 shares `.HEADER` framing (`BOARD_FILE 4.0` / `LIBRARY_FILE 4.0`) and core outline/hole/placement concepts, while introducing extended ECAD sections that currently emit `idf/section.unknown` or `idf/ecad.constraints-unmodeled`.

**Need.** Collect clean-room IDF 4.0 exports containing stackup, pad/via, and multi-height component definitions to document exact section grammars and real-file evaluation fixtures.
