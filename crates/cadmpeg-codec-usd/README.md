# cadmpeg-codec-usd

`cadmpeg-codec-usd` decodes and encodes OpenUSD layers for [`cadmpeg-ir`][ir].

<!-- generated: capability usd -->

Support: L2 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#openusd-layers)).

<!-- /generated: capability usd -->

A layer is a USDA text file or a USDC binary file; the first bytes select the
encoding. The codec classifies the layer from its header version. A USDC layer
is read for versions 0.0.1 through 0.15.0. USDA and USDC layers are parsed and the root layer stack is composed, including sublayers, selected variants, references, payloads, inherits, specializes, and instancing. USDZ packages are also read.

## Decode

| USD | `cadmpeg-ir` |
| --- | --- |
| scene prim (`Xform`, `Scope`, untyped, gprims) | product definition and occurrence |
| transform-op stack | occurrence placement, translation in millimetres |
| instance prims of one prototype | shared definitions |
| reference or payload to another layer | occurrence of an external prototype |
| `Mesh` | general body and tessellation, fan-triangulated |
| face `GeomSubset` | tessellation triangle group |
| `BasisCurves`, `NurbsCurves` | wire body: NURBS curve carriers, edges, vertices |
| `NurbsPatch` | sheet body: faces on a NURBS surface, bounded by the trim loops or by the sides of the parameter range |
| constant `primvars:displayColor` | body color |
| `UsdPreviewSurface` material | appearance bound to the tessellation |
| `metersPerUnit`, `defaultPrim` | source attributes; lengths in millimetres |
| `upAxis` | `CadIr.up_axis` (`Y` where absent) |

Every construct with no neutral form is named by a `usd/*` loss.

## Encode

The writer emits USDA, USDC 0.8.0, or USDZ in metres, or in the units and with the up axis
that the scene options of the write (`EncodeInput::scene`) select, with one
root prim per root occurrence. Each occurrence becomes an `Xform` prim with a `matrix4d` placement, and a
definition placed more than once is written once under the abstract
`Prototypes` prim, as is a definition that no occurrence places, other than
the root. Tessellations become `Mesh` prims, faces on NURBS surfaces
of untessellated bodies become `NurbsPatch` prims (a body with no `BrepArray`
prim writes its trimmed faces with their classified loops as trim curves), wire edges and free curves
become `NurbsCurves` prims, and appearances become `UsdPreviewSurface`
materials. What the layer cannot carry is reported as a `usd/export.*` loss.

## Specification

[`docs/formats/usd.md`](../../docs/formats/usd.md) specifies the encodings and
the schemas. The USDA grammar follows the published OpenUSD text-format
grammar; OpenUSD is open-source software from Pixar under the Tomorrow Open
Source Technology License.

[ir]: https://docs.rs/cadmpeg-ir
