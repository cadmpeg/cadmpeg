<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CAD design intent in OpenUSD

Status: prototype of one vendor. No OpenUSD or AOUSD body has reviewed it.

## 1. Problem

A CAD file holds a shape and the reasons for the shape: the parameters, sketches, operations, mates, configurations, and tolerances that an engineer stated. OpenUSD has forms for the shape, the scene structure, the materials, and the rigid-body motion. It has no form for the reasons.

A pipeline that uses OpenUSD between two CAD applications thus loses the design. Tools that need one part of it, such as the nominal value of a dimension, the diameter of a hole, or the source identity of a face, read the CAD file again or use private `customData`.

This proposal gives typed USD forms for that data. It is for interchange and inspection. It does not make OpenUSD a CAD kernel, and OpenUSD does not evaluate it.

## 2. Principles

1. **Additive.** A stage is complete without this data. The B-rep, mesh, joint, and variant that an application reads today stay correct when it ignores each schema here.
2. **Native.** Each fact is a typed property, a relationship, or an asset. No property holds JSON, XML, or encoded bytes.
3. **Reuse first.** A schema here holds only what an OpenUSD schema cannot state.
4. **Few prims.** The number of prims follows the number of things that a user names. A sketch is one prim, and a face is not a prim.
5. **Honest state.** No property has a fallback value. An unauthored property is not stated by the source. A cached value and its definition are both present.
6. **Replaceable.** Each schema can retire when OpenUSD adopts a form for the same data. The prefix makes the change a rename.

## 3. Relation to OpenUSD work

| Work | Use here |
| --- | --- |
| `UsdSolid`, [proposal 109](https://github.com/PixarAnimationStudios/OpenUSD-proposals/pull/109) (open) | `PrelimBrep` is the only B-rep carrier, with its rules unchanged. The applied schemas add data to it. |
| CAD geometry problem statement, [proposal 108](https://github.com/PixarAnimationStudios/OpenUSD-proposals/pull/108) | Its principles are the base of section 2. CAD authoring is outside its scope, so this work is separate from `UsdSolid`. |
| Identifiers, [proposal 105](https://github.com/PixarAnimationStudios/OpenUSD-proposals/pull/105) (open) | `CadmpegSourceIdAPI` follows the applied-schema approach of that text. It retires when the proposal has a result. |
| `UsdPhysics` | Joints, limits, drives, mass, and materials. `CadmpegMateAPI` adds the intent to a joint. |
| Variant sets | Configurations. `CadmpegConfigurationAPI` adds only parent and build facts. |
| `UsdUI` hints | Display names. A source name goes to `displayName`. |
| Revised use of layer metadata, [proposal 45](https://github.com/PixarAnimationStudios/OpenUSD-proposals/pull/45) | Tolerances are on a prim, not in `customLayerData`. |
| Profiles | A stage can claim `vnd.cadmpeg.designIntent` as a soft capability. A reader does not need it to show the stage. |

The analytic carrier names that `UsdSolid` reserves, and that the [usd-brep](https://github.com/NVIDIA-Omniverse/usd-brep) project uses, stay free. `CadmpegBrepExactCarrierAPI` uses the same parameterizations, so that its data moves to those names with no calculation.

## 4. Structure

```text
Plate                      Xform: component data, source ids, variant set
  Body                     PrelimBrep: names, tolerances, exact carriers
  Mesh                     Mesh
  Design                   CadmpegDesign
    Parameters/Length      CadmpegParameter
    Timeline               CadmpegHistory: ordered members
    Outline                CadmpegSketch: packed entities and constraints
    Extrude                CadmpegFeature and its operand schemas
    Names                  CadmpegTopologyNames
    States/...             CadmpegState, abstract, behind a payload
  Annotations/Flatness     annotation schemas
```

[`plate.usda`](../../crates/cadmpeg-codec-usd/schemas/examples/plate.usda) and [`hinge.usda`](../../crates/cadmpeg-codec-usd/schemas/examples/hinge.usda) are complete examples.

### 4.1 Order

`cadmpeg:history:members` is an ordered relationship. It is the build order. The order of child prims has no meaning. `cadmpeg:history:rollbackBefore` names the first member that is rolled back.

### 4.2 Values and formulas

A driven attribute has a connection to a `CadmpegParameter` value and keeps its own evaluated value:

```usda
double cadmpeg:limit:end:amount = 5
double cadmpeg:limit:end:amount.connect =
    </Plate/Design/Parameters/Thickness.cadmpeg:parameter:value>
```

The same connection can drive `physics:upperLimit` of a joint. OpenUSD does not calculate the connection. An application that changes a parameter writes the values that follow from it, or tells the user that they are out of date.

A formula is text with numbered inputs, and the inputs are relationship targets. A namespace edit thus corrects the formula:

```usda
uniform string cadmpeg:expression:value:text = "$0 / 2"
rel cadmpeg:expression:value:inputs = </Plate/Design/Parameters/Length>
```

An array element cannot have a connection. A sketch dimension names its parameter by an index into `cadmpeg:sketch:parameters`.

### 4.3 Selections

An operand such as the edges of a fillet has up to four forms in `CadmpegSelectionAPI`: the element index in a stored B-rep, the persistent name, the rule that the user gave, and a witness point with a direction. A reader uses the best form that it can resolve.

A pick refers to the state in which it was made, which is usually before the feature. The current B-rep can have no such edge. `anchor` and `anchorState` name the state.

A persistent name is a graph of construction facts, for example "the edge between the end face and the side face of line 1 of this extrusion". `CadmpegTopologyNames` holds the graph as parallel arrays.

### 4.4 Features

`cadmpeg:feature:operation` names the operation. Applied schemas hold the operands that many applications share: extent, result, extrusion, revolution, sweep, loft, fillet, chamfer, hole, thread, shell, draft, pattern, primitive, and datum.

CAD systems have more operations than a schema can list. Section 5 gives the form of the other operands.

### 4.5 Stored states

A `CadmpegState` holds the B-reps at one position of a history. It has the `class` specifier, so that usual traversals do not show it, and a payload keeps it out of memory. `faceIds`, `edgeIds`, and `vertexIds` of `CadmpegBrepElementAPI` relate the elements of two states.

### 4.6 Configurations

Each configuration is a variant. The variant authors the parameter values, the suppressed features, and the geometry of that configuration. `builtVariants` lists the variants that hold geometry. A variant holds the resolved values. `inherited` names the properties that it repeats from its parent, so that a CAD application can restore the override structure.

### 4.7 Mates

A UsdPhysics joint is valid only when one of its bodies is a rigid body. A mate thus has two carriers:

- In a stage with rigid bodies, `CadmpegMateAPI` applies to the UsdPhysics joint that states the motion.
- In other stages, and for a relation that UsdPhysics cannot state, it applies to a `CadmpegFeature`.

A writer does not add rigid bodies to hold a mate.

### 4.8 Annotations

Each annotation schema is an applied API. A part with one annotation can hold it directly. A part with more annotations has one child prim for each of them.

## 5. Record encoding

An operand that has no schema property is a typed property below `cadmpeg:op:`. `CadmpegRecord` uses the same encoding for a full record, for example a rule table or a drawing view. The encoding has an inverse. `P` is a property name.

| Value | USD form |
| --- | --- |
| Boolean, integer, real, text | `P` as `bool`, `int64`, `double`, `string` |
| Structure | `P:field` for each field, in camel case |
| Structure with no field | `P:_empty = true` |
| Null | `P:_null = true` |
| Array of one scalar type | `P` as the array type |
| Other array | `P:_count`, then `P:_0`, `P:_1`, and so on |
| Structure of real coordinates | `P:_xyz`, `P:_xyzw`, `P:_xy`, or `P:_uv`, as a tuple; an array of them, as an array of tuples |
| Map with text keys | `P:_keys` as `string[]`, then the values as `P:_0`, `P:_1`, and so on |
| Map with references as keys | `P:_keyRefs`, `P:_keyElements`, and `P:_keyIndices`, then the values |
| Reference to a prim | `P:_ref`, an index into the `cadmpeg:op:_references` relationship |
| Reference to a part of a prim | also `P:_element` and `P:_index`, for example `"face"` and `4` |
| Value that a parameter drives | `P` as `double`, with a connection |
| Bytes | an asset in `CadmpegSourceAssetAPI`; a short value, such as a digest, as text |

The operands of a feature are below `cadmpeg:op:operation:`. Section 19.2 of [the format specification](../formats/usd.md) gives the full rules.

A fact has one form. An operand that a schema property holds does not occur again below `cadmpeg:op:`.

A generic application can show, search, and edit these properties, and a namespace edit corrects their references. It cannot check them against a schema. An operand that several applications use must move to a schema property.

## 6. Units

Lengths in schema properties are in the linear unit of the layer. Angles are in degrees. The exact carriers of a B-rep use radians, as `UsdSolid` does.

The record encoding does not know which of its numbers are lengths. Numbers below `cadmpeg:op:` are in millimetres and radians. This is one more reason to move a shared operand to a schema property.

`metersPerUnit` does not scale values when a layer refers to another layer. A writer uses one linear unit for all layers of a design.

## 7. Outside the scope

- Evaluation of parameters, sketches, or features by OpenUSD.
- A new B-rep, mesh, joint, material, or variant form.
- Element prims for faces and edges.
- Drawing sheets and manufacturing processes as schemas. `CadmpegRecord` can hold them, and this text proposes no standard for them.

## 8. Open questions

1. **Element addresses.** Element indices change when a B-rep changes. Does `UsdSolid` have a place for element identities?
2. **Mesh to B-rep relation.** Selections address B-rep elements. A viewer that shows a mesh needs a relation from mesh faces to B-rep faces. `UsdSolid` lists this as open.
3. **Annotations.** Is a child prim for each annotation correct, or does a multiple-apply schema on the part agree better with the plans of the Geometry Working Group?
4. **Evaluation.** Can OpenExec computations calculate parameter connections, so that a viewer can show stale values?
5. **Shared operands.** Which operand schemas do two or more vendors need? These are the first candidates for a multi-vendor form.

## 9. Path to a standard

The steps follow the AOUSD sequence from vendor schema to multi-vendor schema to core schema.

1. Vendor prototype: these schemas, two examples, and one reader and writer in cadmpeg.
2. A second implementation, in an application that has its own history model.
3. Separate proposals, each with its own problem statement: source identities to proposal 105, B-rep element data to `UsdSolid`, annotations, parameters and configurations, and design history last.
4. New names without the `Cadmpeg` prefix, which the group that adopts a schema selects.

Each step needs the result of the step before it. The order puts the data that most applications can use first.
