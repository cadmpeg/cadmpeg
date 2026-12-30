<!-- SPDX-License-Identifier: Apache-2.0 -->

# cadmpeg-codec-scdoc

Read-only decoder for Ansys SpaceClaim and Discovery OPC/ZIP packages (`.scdoc`, `.scdocx`, `.dsco`).

<!-- generated: capability scdoc -->

Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#ansys-spaceclaim-and-discovery)).

<!-- /generated: capability scdoc -->

Detects SpaceClaim and Discovery OPC packages by `SpaceClaim/document.xml` signature, classifies archive members (including ACIS `.sab`, Parasolid `.x_b`, tessellation `facets.bin`, Discovery simulation streams, previews, and metadata), extracts bounded XML metadata and geometry/graphics stream inventories into `SourceMeta` attributes, and reports explicit pending losses for undecoded geometry, tessellation, assemblies, named selections, and Discovery simulation data.
