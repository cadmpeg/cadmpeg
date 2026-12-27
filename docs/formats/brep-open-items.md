<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Open CASCADE BRep open items

### BR-5429. Standalone corpus fixtures and evaluation records

**Question.** Which minimal text V1–V3 and binary V1–V4 `.brep` and `.brp` fixtures should be committed or evaluated to promote dialect rows above `detected`?

**Known.** `cadmpeg-codec-brep` detects text V1–V3 (with or without `DBRep_DrawableShape`) and binary V1–V4 headers and transfers full exact B-rep topology, geometry, pcurves, locations, and triangulations through `cadmpeg-brep`. Synthetic unit and integration tests cover text V1/V3 and binary V3 streams, while no standalone fixtures are committed and no evaluation is recorded in `docs/evaluations.toml`.

**Need.** Record an evaluation of real standalone `.brep` and `.brp` files across text V1–V3 and binary V1–V4 or commit minimal fixtures under `corpus/` and update `crates/cadmpeg-registry/docs/dialect-support.toml`.

### BR-5429A. Binary V4 triangulation and edge representation verification

**Question.** Which exact binary V4 (`Open CASCADE Topology V4`) triangulation and edge flag encodings differ from binary V3 in real-world standalone exports?

**Known.** `cadmpeg-brep` parses `Open CASCADE Topology V1..V4` headers using the shared binary layout table in `topology_records.rs`. Binary V3 streams with curve, surface, and triangulation tables are exercised by tests; binary V4 has not yet been verified against real committed corpus files.

**Need.** Compare a minimal triangulated face exported as binary V3 and binary V4 and verify node, UV, normal, deflection, and flag decoding byte for byte.

### BR-5429B. Native BRep writer

**Question.** Should cadmpeg expose a read-only BRep codec permanently or emit OCCT text/binary `.brep` streams from neutral `CadIr`?

**Known.** `cadmpeg-codec-brep` is currently read-only with no encoder; `docs/codec-facade.toml` registers only `BrepCodec`.

**Need.** Decide whether a standalone `.brep` encoder belongs on the roadmap and, if so, define round-trip acceptance criteria across text V1–V3 and binary V3–V4.
