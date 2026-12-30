<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Ansys SpaceClaim and Discovery open items

### SC-5376. Embedded ACIS `.sab` and Parasolid `.x_b` body-to-`NominalBodyDef` mapping

**Question.** How do persistent entity IDs inside `SpaceClaim/document.xml` (`NominalBodyDef`, `NominalFaceDef`, `NominalEdgeDef`) bind to solid, face, and edge records in `SpaceClaim/Geometry/part<N>bodies.sab` and `part<N>bodies.x_b`, and how does `document.xml.rels` (`partBodyGeometry#<guid>:<id>`) map multi-part assemblies to stream files?

**Known.** Each `part<N>bodies.sab` begins with `ACIS BinaryFile`, and each `part<N>bodies.x_b` begins with the 5-byte prefix `B3 00 00 00` followed by a standard Parasolid binary transmit stream carrying a `SCH_*` token. `SpaceClaim/_rels/document.xml.rels` associates each stream with a relationship type containing `partBodyGeometry#<guid>:<part_local_id>`.

**Need.** Save a two-part assembly containing one box and one cylinder in both `.scdoc` (ACIS) and `.scdocx`/`.dsco` (Parasolid), rename one face via a named selection, and compare `partBodyGeometry` relationships, `NominalBodyDef`/`NominalFaceDef` IDs, and decoded kernel entity attributes.

### SC-5376A. `SpaceClaim/Graphics/facets.bin` binary tessellation layout

**Question.** What exact record layout, index encoding, and part/body table govern `SpaceClaim/Graphics/facets.bin` across SpaceClaim and Discovery versions?

**Known.** `SpaceClaim/Graphics/facets.bin` starts with the 8-byte ASCII signature `facets  ` followed by little-endian 32-bit integer header words and counts prior to floating-point vertex/normal buffers.

**Need.** Save a minimal single-triangle sheet body and a single axis-aligned unit box in `.scdoc` and `.dsco`, then compare `facets.bin` header words and vertex/index blocks against known corner coordinates.

### SC-5376B. `ComponentDef` placement transform convention and unit scaling

**Question.** Does `<trans>` inside `ComponentDef` store a row-major or column-major 4x4 affine matrix, and are translation entries stored in meters regardless of `DocumentUnitsDef` length units (`uM`, `MM`, `M`, `KM`)?

**Known.** `ComponentDef` carries a `<trans>` element with sixteen whitespace-separated floating-point scalars (identity `1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1`) and `<source>` moniker reference to a nested `PartDef`.

**Need.** Save an assembly with one child component translated along X by 100 mm and rotated 90 degrees about Z under `MM` and `M` document units, then compare `<trans>` scalars and `renderlist.xml` `Transform` attributes.

### SC-5376C. `SpaceClaim/Discovery/` simulation and physics schema

**Question.** Which XML and binary members under `SpaceClaim/Discovery/` store material assignments, boundary conditions, and physics definitions across Ansys Discovery releases?

**Known.** Discovery `.dsco` packages add `discoverycore.xml`, `discoveryphysicsdata.xml`, `discoveryexplore.xml`, `rhdatabase.rh`, `table__<uuid>__dt1.xml`, and result JSON files linked from `SpaceClaim/_rels/document.xml.rels`.

**Need.** Save a single-body `.dsco` file before and after adding a fixed support and a force load, then diff the `SpaceClaim/Discovery/` XML/JSON members to identify the boundary-condition records.
