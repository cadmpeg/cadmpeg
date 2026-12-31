<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# USD coverage of CADIR and SolidCraft

This document gives the target OpenUSD form of each CADIR arena and SolidCraft record. The [proposal](design-intent-proposal.md) defines the forms. [The format specification](../formats/usd.md) gives the forms that the codec reads and writes. Section 10 gives the differences between the target and the codec.

Forms:

- **USD**: an OpenUSD schema holds the record.
- **Schema**: a `Cadmpeg` schema holds the record.
- **Record**: the record encoding of the proposal, section 5, holds the record. All of its values are typed properties.
- **Asset**: a file beside the layer holds the bytes.

## 1. CADIR document

| Field | Form | USD |
| --- | --- | --- |
| `units`, `up_axis` | USD | `metersPerUnit`, `kilogramsPerUnit`, `upAxis` |
| `tolerances` | Schema | `CadmpegDesign` linear and angular tolerance |
| `scope`, `omitted`, `fragment` | Schema | `cadmpeg:design:omitted` |
| `source` | Schema | `CadmpegSourceIdAPI`, `CadmpegAttributeAPI` |
| `native` | Asset | `CadmpegSourceAssetAPI` |

## 2. CADIR geometry

| Arena | Form | USD |
| --- | --- | --- |
| `bodies`, `regions`, `shells`, `faces`, `loops`, `coedges`, `edges`, `vertices`, `points` | USD, Schema | One `PrelimBrep` for each body. `CadmpegBrepElementAPI` adds names, identities, and tolerances, and marks the elements that the writer adds. |
| `surfaces`, `curves`, `pcurves` | USD, Schema | NURBS carriers of `PrelimBrep`. `CadmpegBrepExactCarrierAPI` holds the conic and quadric carriers. |
| `procedural_surfaces`, `procedural_curves` | Schema, Record | `CadmpegBrepConstructionAPI`. The NURBS carrier is the solved form. |
| `subds` | USD, Record | `Mesh` with `catmullClark`, creases, and corners. T-spline knot intervals are a record. |

## 3. CADIR model

| Arena | Form | USD |
| --- | --- | --- |
| `product_definitions`, `occurrences` | USD, Schema | `Xform`, references, instances, `kind`, and `active`. `CadmpegComponentAPI` holds the product data. |
| `tessellations`, `point_clouds` | USD | `Mesh`, `GeomSubset`, `Points`, and primvars |
| `appearances`, `appearance_bindings` | USD | `UsdShade`, and `GeomSubset` for faces. A binding to an edge or vertex has no form. |
| `assets` | USD | Package members and asset paths |
| `attributes` | Schema | `CadmpegAttributeAPI` |
| `presentation_layers` | USD | `CollectionAPI` for prims. Layer members that are B-rep elements use `CadmpegSelectionAPI`. |
| `pmi` | Schema | The `cadmpegPmi` library |
| `physical_materials`, `mass_properties`, `rigid_bodies`, `colliders`, `articulations`, `physics_scenes`, `solver_settings` | USD, Schema | `UsdPhysics` and solver schemas. `CadmpegMaterialDataAPI` holds the engineering data of a material. |
| `saved_views` | USD, Record | `Camera` below a `CadmpegRecord` with the domain `presentation`. Section planes are a record. |
| `declared_measures` | Record | `CadmpegRecord` |
| `drawings` | Record | `CadmpegRecord` with the domain `drawing` |

## 4. CADIR design

| Arena | Form | USD |
| --- | --- | --- |
| `scopes` | Schema | `CadmpegDesign`; occurrence state in `CadmpegComponentAPI` |
| `containers` | Schema | `CadmpegHistory` |
| `features` | Schema, Record | `CadmpegFeature`, the operand schemas, and `cadmpeg:op:` properties. Joints are in section 5. |
| `sketches`, `sketch_entities`, `sketch_constraints`, and their spatial forms | Schema, Record | `CadmpegSketch`. Text, block, and pattern operands are records. |
| `parameters` | Schema | `CadmpegParameter`, `CadmpegExpressionAPI` |
| `configurations`, `arrangements` | USD, Schema | Variant sets, `CadmpegConfigurationAPI` |
| `evaluations` | USD, Schema | `PrelimBrep` prims below `CadmpegState`. Each state is complete. The delta chain is not kept. |
| `names` | Schema | `CadmpegTopologyNames` |
| `spreadsheets`, `sheet_metal_rules`, `programs`, `publications` | Record | `CadmpegRecord` with the domain `design` |
| `configuration_rules` | Record | `CadmpegRecord`. OpenUSD does not apply a rule. |
| `welds` | Record | `CadmpegRecord` |
| `cable_routes` | USD, Record | `BasisCurves` with the purpose `guide` below a `CadmpegRecord` |
| `motion_studies` | Record | `CadmpegRecord`. Time samples would animate the stage for each application that opens it. |
| `motion_traces` | USD, Record | `BasisCurves` with the purpose `guide` below a `CadmpegRecord` |
| `contact_sets` | Record | `CadmpegRecord`. `PhysicsCollisionGroup` turns contact off, and a contact set states that parts touch. |

## 5. CADIR joints

| Kind | Form | USD |
| --- | --- | --- |
| Rigid, revolute, slider, ball, distance | USD, Schema | The UsdPhysics joint of the same motion, with `CadmpegMateAPI` |
| Cylindrical, planar, pin slot | USD, Schema | `PhysicsJoint` with `LimitAPI`, with `CadmpegMateAPI`. In an articulation, a chain of prismatic and revolute joints with a link (`CadmpegJointLinkAPI`) between each two ([USD §16.4](../formats/usd.md)) |
| Gear, belt, rack and pinion, screw, linear | USD, Schema | The PhysX joint, with `CadmpegMateAPI`, and the form that Newton reads ([USD §16.4](../formats/usd.md)) |
| Coincident, concentric, insert, angle, parallel, perpendicular, tangent, point on axis, symmetric, width, slot, path, cam, native | Schema | `CadmpegMateAPI` on a `CadmpegFeature`. `--simulation` adds the joint that they leave ([Mates](../simulation.md#mates)) |

In a stage with no rigid body, `CadmpegMateAPI` applies to a `CadmpegFeature` for each kind.

## 6. CADIR process

All arenas of `process` use `CadmpegRecord` with the domain `process`. A toolpath can also have a `BasisCurves` prim for display.

## 7. SolidCraft records that CADIR states

These records reach OpenUSD through the CADIR arenas above.

| SolidCraft record | CADIR |
| --- | --- |
| Features, marker, timeline groups | `design.features`, `design.containers` |
| Parameters, text parameters, expressions | `design.parameters` |
| Sketches, 3D wires, links, patterns, equation curves | `design.sketches`, `design.spatial_sketches` and their entities and constraints |
| Persistent names, face and edge picks | `design.names`, selections |
| Components, occurrences, design links | `model.product_definitions`, `model.occurrences` |
| Joints, motion links, rigid groups | Joint and rigid-group features |
| Configuration rows | `design.configurations` |
| Annotations, drawings | `model.pmi`, `model.drawings` |
| Appearances, meshes, point clouds | `model.appearances`, `model.tessellations`, `model.point_clouds` |
| Sheet rules | `design.sheet_metal_rules` |
| Conditional configuration rules, ranges, and allowed values | `design.configuration_rules` |
| Welds, weld sequence, and weld symbols | `design.welds` |
| Cable routes | `design.cable_routes` |
| Cams and follower profiles | A coupling feature |
| Motion studies and traced points | `design.motion_studies`, `design.motion_traces` |
| Contact sets | `design.contact_sets` |
| Engineering material data | `model.physical_materials` |
| Named views and saved sections | `model.saved_views` |
| Cell fields, living hinges, and plate joints | Features |

A SolidCraft feature kind with no CADIR operation is a `native` operation.

## 8. SolidCraft records that CADIR does not state

A USD schema cannot carry these records from cadmpeg until CADIR has a record for them. The last column gives the USD form that each one can use.

| SolidCraft record | USD form |
| --- | --- |
| Surface texture | Schema, as an annotation |
| Render setup | `UsdRender`, `UsdLux` |
| Plug-in data and features of a later format version | Asset |

The legacy switches of a SolidCraft feature change its geometry on a rebuild. They stay as `cadmpeg:op:` properties of the feature. A writer that drops one reports it.

## 9. Limits

1. A CADIR face belongs to one shell. A `PrelimBrep` face between two solid regions has no CADIR form.
2. A closed edge with no vertex, a pole, and a face with no stated boundary need elements that the source does not have. The writer adds them and lists them in `CadmpegBrepElementAPI`.
3. An override inside an instance removes the instancing of that occurrence.
4. A variant holds the resolved values of a configuration. A rule that depends on a value is a record, and OpenUSD does not apply it.
5. A record keeps each value and reference, and no OpenUSD tool checks its structure.

## 10. Codec status

The codec reads and writes these forms:

- the geometry, scene, material, and physics forms of USD;
- `CadmpegBrepExactCarrierAPI` and `CadmpegBrepMeshAPI`;
- `CadmpegDesign`, `CadmpegParameter`, `CadmpegHistory`, `CadmpegFeature` with its operand schemas, `CadmpegSketch`, `CadmpegTopologyNames`, and `CadmpegRecord` with its view prims;
- `CadmpegMaterialDataAPI` and `CadmpegJointLinkAPI`.

It holds these arenas in a different form from the target:

| Arena | Form of the codec |
| --- | --- |
| `configurations`, `arrangements` | `CadmpegRecord`, and no variant sets |
| `pmi`, `attributes`, `presentation_layers` | `CadmpegRecord` |
| Selections and occurrence state | The record encoding on the prim that has them |
| Joints with no UsdPhysics joint | The record encoding on a `CadmpegFeature` |

It does not read or write `CadmpegSelectionAPI`, `CadmpegBrepElementAPI`, `CadmpegBrepConstructionAPI`, `CadmpegComponentAPI`, `CadmpegConfigurationAPI`, `CadmpegMateAPI`, `CadmpegState`, or the `cadmpegPmi` and `cadmpegSource` libraries. The decoder charges `usd/prim.api-schema-not-transferred` for their API schemas. The encoder charges `usd/export.design-not-written` for stored states and for each record that it does not write whole.
