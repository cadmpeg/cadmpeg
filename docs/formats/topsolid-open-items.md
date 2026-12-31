<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# TopSolid open items

### TS-01. TopSolid 7 internal binary record framing and ZIP member layout

**Question.** What exact binary framing headers, compression flags, and directory/manifest member names appear across real-world TopSolid 7 (`.TopPrt`, `.TopAsm`) and TopSolid 6 (`.top`) releases?

**Known.** TopSolid 7 stores parametric design and assembly documents using TopSolid/Missler metadata headers with optional ZIP packaging and Parasolid kernel payloads, while legacy TopSolid 6 uses OLE2 CFB and Missler binary stream framing.

**Need.** Author a minimal single-box `.TopPrt`, a two-part `.TopAsm`, and a legacy TopSolid 6 `.top` file in licensed TopSolid installations, inspect their container directories and stream headers, and record the exact byte layouts and member paths.

### TS-02. Embedded Parasolid transmit framing and body-to-document binding

**Question.** How are embedded Parasolid transmit records (`**ABCDEFGHIJKLMNOPQRSTUVWXYZ**`, `PS\0\0`, or compressed/native binary XT chunks) framed inside TopSolid 7 and TopSolid 6 containers, and how do TopSolid entity IDs map onto Parasolid body/face tags?

**Known.** TopSolid 7 uses the Parasolid geometric modeling kernel for exact B-rep topology. Current L0 decoding locates embedded Parasolid payload offsets, byte sizes, and `SCH_` schema tags under `WorkBudget` and emits `topsolid/parasolid.decode-pending`.

**Need.** Isolate the embedded Parasolid payload bytes from controlled single-body and multi-body `.TopPrt` and `.top` fixtures, verify whether payloads are raw, zlib-compressed, or chunk-framed, and validate feeding them through `cadmpeg-parasolid`.

### TS-03. TopSolid 7 parametric feature tree and sketch serialization

**Question.** How are TopSolid 7 design operations, sketch constraints, parameters, and parent-child topological naming references encoded in the feature tree?

**Known.** TopSolid 7 preserves full parametric history alongside evaluated Parasolid B-rep bodies. Current L0 decoding reports `topsolid/feature-tree.decode-pending`.

**Need.** Author controlled `.TopPrt` fixtures adding one sketch, one extrude, one fillet, and one hole feature at a time, then diff the feature-tree records to map operation types, parameter expressions, and face/edge references.

### TS-04. TopSolid 7 assembly occurrences, mating constraints, and PDM vault references

**Question.** How are `.TopAsm` child document references, 3D occurrence transforms, assembly mating constraints, and TopSolid PDM vault GUIDs/revisions serialized?

**Known.** TopSolid 7 assemblies link parts and subassemblies through PDM document identifiers and store positioning constraints and PDM metadata alongside assembly geometry (`topsolid.md` §3 `topsolid:v7-asm`). Current L0 decoding reports `topsolid/assembly-constraints.decode-pending` and `topsolid/pdm-properties.decode-pending`.

**Need.** Author a minimal two-part `.TopAsm` with one fixed part, one translated/rotated occurrence, one coaxial mate, and custom PDM attributes, then extract the transform matrix convention, constraint records, and PDM link table.
