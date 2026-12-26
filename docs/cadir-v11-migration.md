<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CADIR 10 to 11: Rust type map

Reference mapping from CADIR 10 (`0.6.12`) Rust types to CADIR 11 ([`cadir-v11.md`](cadir-v11.md)). Where this table and the specification differ, the specification governs. See [`upgrading-to-cadir-11.md`](upgrading-to-cadir-11.md) for stored-file compatibility, canonical JSON wire rules, CLI flags, and write-back behavior.

`D*` markers (such as `D29` and `D37`) refer to the numbered design decisions in [Rule D (`cadir-v11.md` §4)](cadir-v11.md#4-rule-d-one-fact-one-place), which assign each fact a single canonical home in the IR.

## Document, topology, and product types

| CADIR 10 (`0.6.12`) | CADIR 11 | Specification |
| --- | --- | --- |
| `units` with `length` only; optional `fragment` | `CanonicalUnits` (`length`, `angle`, `mass`, `time`); `fragment` always written | [§2](cadir-v11.md#2-document-structure) |
| Top-level geometry arenas on `Model` | `CadIr.geometry: Topology`; remaining model arenas on `model` | [§2](cadir-v11.md#2-document-structure), [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| `Shell` face lists and `Body.regions` alongside parent pointers | Derived from `Face.shell` and `Region.body`; ordered or classified child lists kept (`D29`) | [§5.6](cadir-v11.md#56-topology-and-record-references) |
| `Edge { start: VertexId, end: VertexId }` | `Edge.ends: Option<EdgeEnds>` (`None` for closed vertex-less ring edges) | [§5.6](cadir-v11.md#56-topology-and-record-references) |
| `SubdScheme::CatmullClark`, `SubdFace.edges` | Adds `SubdScheme::TSpline`; `SubdFace.sides: Vec<SubdFaceSide>` | [§5.6](cadir-v11.md#56-topology-and-record-references) |
| `Color` as `f32` channels | `Fraction` (`f64`) | [§2.5](cadir-v11.md#25-wire-form), [§5.6](cadir-v11.md#56-topology-and-record-references) |
| `AppearanceTarget`, `AttributeTarget`, `PmiTarget`, `PresentationItem`, `PhysicsTarget`, `SolverTarget` with `Occurrence(OccurrenceId)` | `InstanceTarget<E> { entity, path, state }` with `StateRef` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| `DeclaredTarget` | Adds `State` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| `Occurrence { parent, ordinal, prototype, linked_prototype }`, `LinkState`, `CopyOnChange`, `ExternalDocument` | Definition-owned occurrences, `Storage` with per-file `source`, optional `ProductDefinition.kind`, `NestedOverride`, `representations`/`default_representation`, `ProductDefinition.active`, `OccurrenceDesign`, `ConfigurationRef`; FreeCAD link state in `native` | [§4](cadir-v11.md#4-rule-d-one-fact-one-place), [§5.1](cadir-v11.md#51-scopes), [§8.1](cadir-v11.md#81-products-occurrences-and-documents) |
| `ProductDefinition.sketches` | Removed; sketches belong to their owner feature's definition | [§6.1](cadir-v11.md#61-sketches), [§8.1](cadir-v11.md#81-products-occurrences-and-documents) |
| `Tessellation.body`, `ProductDefinition.tessellations`, text parameter attributes | `Tessellation.of` (`Meshed`) and `Tessellation.state`; `AttributeValue::Parameter` | [§5.12](cadir-v11.md#512-parameters), [§8](cadir-v11.md#8-the-geometry-and-product-layers), [§8.1](cadir-v11.md#81-products-occurrences-and-documents) |

## Design, evaluations, and parameters

| CADIR 10 (`0.6.12`) | CADIR 11 | Specification |
| --- | --- | --- |
| `Feature.ordinal`, `regeneration_parent`, `FeatureTreeNodeRole`, `FeatureOperation::TreeNode` | Design containers | [§5.2](cadir-v11.md#52-containers) |
| `FeatureInputTopology`, `FeatureResultTopology`, `HistoricalEdgeGeometry` | `design.evaluations` when stored; selection names or native names with edge-sample witnesses otherwise | [§5.4](cadir-v11.md#54-evaluations), [§5.7](cadir-v11.md#57-names) |
| `Feature.needs_recompute` | `EvaluationStatus` and `CurrentState.status` | [§5.4](cadir-v11.md#54-evaluations) |
| Source-attribute or native entity names | Per-state `NameTable` | [§5.7](cadir-v11.md#57-names) |
| `BodySelection`, `FaceSelection`, `EdgeSelection`, `VertexSelection`, `ThreePointSelection` | `Selection` | [§5.8](cadir-v11.md#58-selections) |
| `PatternSeed::Feature`, `PlanarProfileRef::Feature`, `BinderSource.subelements`, `Form` | `PickTarget::FeatureResult`, selections, owned cage `Topology` (or `Unresolved { family: Form }`), feature-owned parameter records | [§5.12](cadir-v11.md#512-parameters) |
| `PlanarProfileRef`, `PathRef`, `GeneratedCurveRef`, `SketchProfiles`, `SketchProfileRegion` | `ProfileRef` and `PathRef` aliases of `OrderedSelection`; `SketchRegion` picks | [§6](cadir-v11.md#6-feature-vocabulary), [§6.1](cadir-v11.md#61-sketches) |
| `Feature.suppressed: Option<bool>` | `Option<Dimension<bool>>` | [§5.10](cadir-v11.md#510-features-and-stored-geometry) |
| `Feature.source_content` | Removed; dimensions link via `owner`, nested features via containers, and child sequences remain in native records (`D4`) | [§5.10](cadir-v11.md#510-features-and-stored-geometry) |
| Tagged enum `FeatureDefinition` | Struct `FeatureDefinition { operation, assembly, refine, fuzzy_tolerance }` (absorbs `RefineShape`) | [§5.10](cadir-v11.md#510-features-and-stored-geometry) |
| `StoredGeometry`, `BaseFeature`, `ImportedGeometry`, `DerivedGeometry`, `Binder`, `MeshImport` | `Stored { bodies, tessellations, origin, native_options, source_settings }` | [§5.10](cadir-v11.md#510-features-and-stored-geometry), [§6](cadir-v11.md#6-feature-vocabulary) |
| `DesignConfiguration.bodies`, `parameter_values`, `material`, `active`, `ConfigurationFeatureState` | `evaluations`, shared `Overrides` (parameter, feature, and occurrence overrides), `MaterialOverride`, `DesignScope.active_configuration` | [§5.11](cadir-v11.md#511-configurations-and-publications) |
| `DesignParameter { product_definition, ordinal, name: String, expression, driving, value }` | `DesignParameter { scope, owner, name, kind, unit, definition, value, comment }`; `ParameterDefinition::{Expression, Driven, Unset}`; untagged `ParameterValue` (`D37`) | [§5.12](cadir-v11.md#512-parameters) |
| `Dimension<Q>` and text tokens | `Dimension<T, P>` with `Negated`; `Expression::{Neutral, Source}` with typed, unit-checked tree | [§5.13](cadir-v11.md#513-expressions), [§5.14](cadir-v11.md#514-dimensions-programs-and-tables) |
| `Spreadsheet.feature` and owning `TreeNode` | `FeatureOperation::Spreadsheet(s)` | [§5.12](cadir-v11.md#512-parameters), [§6](cadir-v11.md#6-feature-vocabulary) |
| `SolverValue.dimension: Dimension { length, mass, angle }` | `Quantity` adding `time`; `Dimension` reserved for v11 bindings | [§5.12](cadir-v11.md#512-parameters), [§5.14](cadir-v11.md#514-dimensions-programs-and-tables) |
| Densities in kg/m³, Newton-based drive units, `rotation_degrees` | Canonical units: kg/mm³, kg/mm/s/rad drive coefficients, `Angle` drawing rotation | [§2.3](cadir-v11.md#23-units-and-tolerances), [§6.7](cadir-v11.md#67-assembly-operations), [§8](cadir-v11.md#8-the-geometry-and-product-layers) |

## Feature operations

| CADIR 10 (`0.6.12`) | CADIR 11 | Specification |
| --- | --- | --- |
| `FeatureOperation::Native { kind, parameters }`, `UnresolvedFamily` | `Native { kind, native_options, source_settings }` (`D2`); `Unresolved { family: OperationFamily }`; `NativeOption` maps `native_options` and `source_settings` | [§3.1](cadir-v11.md#31-decode), [§6](cadir-v11.md#6-feature-vocabulary) |
| Separate planar/spatial sketch types and block operations | Unified sketch vocabulary over `SketchSpace` with `Construction<Frame>`, point entities, `Handle` roles, `DerivationMode::Include`, `AngleSector::Directed`, sketch-level solve status (`D51`, `D52`); `Generator::SketchEntity` | [§6.1](cadir-v11.md#61-sketches) |
| Per-kind datum operations (`DatumPlane`, `DatumAxis`, `DatumPoint`, etc.) | Unified `Datum` feature with optional `link`, inline constructions, and `Unresolved { family: Datum }` | [§5.9](cadir-v11.md#59-constructions), [§6.2](cadir-v11.md#62-datums) |
| `Extrude`, `Revolve` | `SolidOutput`, `Span`, `Limit`/`LimitOffset`, `Thickness`/`WallSide`, `Extrude.outside` | [§6.3](cadir-v11.md#63-swept-solids-and-the-loft) |
| `Sweep`, `HelicalSweep`, `Coil` | `Sweep.transition`, `SectionShape::Triangle`, `SweepOrientation::Guides`/`MinimumTwist`, unified `Helix` | [§6.3](cadir-v11.md#63-swept-solids-and-the-loft) |
| `Rib`, `Primitive` | `Rib.extend_profile`; FreeCAD `PrimitiveShape` arms | [§6.3](cadir-v11.md#63-swept-solids-and-the-loft) |
| `Loft`, `LoftSection`, `LoftGuidance`, `SweepTransformation::MultiSection` | Unified `Loft` with `LoftShape.style`/`relimit` and `Section.spine_point` | [§6.3](cadir-v11.md#63-swept-solids-and-the-loft) |
| `Fillet`, `FullRoundFillet`, `FaceBlend` | `FilletSection.weight`, `ConicShape`, `FilletSize::ByProfile`/`Native`, `OrderedSelection` edge sets, `BlendControls`, `Stations.chain_start`, `fcstd:Mode` | [§6.4](cadir-v11.md#64-dress-up-and-holes) |
| `Chamfer`, `Draft` | Unified `Chamfer` controls; `Draft.steps` | [§6.4](cadir-v11.md#64-dress-up-and-holes) |
| `Shell`, `Thicken`, `OffsetShape`, `OffsetSurface` | `Offset` with `Copy`; unified wall/thickness options | [§6.4](cadir-v11.md#64-dress-up-and-holes) |
| `Hole`, `CosmeticThread` | `HoleBottom::Trimmed`, `HoleHead::Spotface`; `Thread` | [§6.4](cadir-v11.md#64-dress-up-and-holes) |
| `Wrap`, `Dome`, `Decal` (`DecalMapping`) | `Dome`, `Wrap`, and `Decal` with `placement` (`DecalMapping` removed) | [§6.4](cadir-v11.md#64-dress-up-and-holes) |
| `Pattern`, `MirrorShape` | `Pattern` with `CompositeStage`/layouts, `TemplateInstance`, `PatternRun.sides`, `TransformMode::Copy.divisions` | [§6.5](cadir-v11.md#65-patterns-template-instances-and-body-operations) |
| `BooleanOp::Unresolved`, `BooleanKind`, `Combine.keep_tools`, `Compound`, default flags | `Boolean` with `BooleanOp` (`Assemble`, `Sew`), `Targets`, `ToolDisposition`, `Option` fields; `Compound` becomes `Combine` with `BooleanOp::Compound` | [§6](cadir-v11.md#6-feature-vocabulary), [§6.5](cadir-v11.md#65-patterns-template-instances-and-body-operations) |
| `SplitBody`, `SplitFace`, `SilhouetteSplit`, `TrimBodies`, `CutWithSurface`, `TrimSurface` | Unified `Split`, `Kept::All` with `PieceForm` | [§6.5](cadir-v11.md#65-patterns-template-instances-and-body-operations) |
| `DeleteBody`, `ExtractBody`, `ReverseShape`, `InsertBodies`, `MoveBody`, `Scale` | `DeleteBodies`, `Extract` (`ReverseShape` becomes `Extract` with `reversed`, or `ReverseBodies` where it reverses in place), `TransformBodies` | [§6.5](cadir-v11.md#65-patterns-template-instances-and-body-operations) |
| `MoveFace`, `DeleteFace`, `ReplaceFace`, `Flex` | `MoveFaces`, `DeleteFaces`, `ReplaceFaces`, `Flex` (`FlexMode` becomes `FlexKind`) | [§6.5](cadir-v11.md#65-patterns-template-instances-and-body-operations) |
| `RefineShape` | `FeatureDefinition.refine` | [§5.10](cadir-v11.md#510-features-and-stored-geometry) |
| `Patch`, `Knit`, `Extend` | Surfacing operations in §6.6 | [§6.6](cadir-v11.md#66-surfacing-wireframe-forms-sheet-metal-and-meshes) |
| `ImplicitSweep`, `BoundaryFill` | `ImplicitSweep` and `BoundaryFill` | [§6.6](cadir-v11.md#66-surfacing-wireframe-forms-sheet-metal-and-meshes) |
| Wireframe curve operations | `Curve` with `LineMode`, `CircleMode`, `CurveDefinition::Polygon`/`Point`/`Equation` | [§6.6](cadir-v11.md#66-surfacing-wireframe-forms-sheet-metal-and-meshes) |
| Subdivision form and sheet-metal operations | `Form`, `SheetMetal`, `SheetMetalRule`, `ApplyRule` | [§6.6](cadir-v11.md#66-surfacing-wireframe-forms-sheet-metal-and-meshes) |
| `AssemblyJoint` arena, `FeatureOperation::AssemblyJoint`, `InsertComponent`, `JointId` | `Joint` and `Place` features with construction connectors, `JointMotion` axes, `PinSlot`; solver settings reference `FeatureId` (`D30`) | [§6.7](cadir-v11.md#67-assembly-operations) |

## PMI and drawings

| CADIR 10 (`0.6.12`) | CADIR 11 | Specification |
| --- | --- | --- |
| `model.semantic_annotations` (`SemanticAnnotation`) | `model.pmi` (`PmiAnnotation` of `Dimension` and `Presentation`) | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| `ReferenceSelection { target: ReferenceTarget::{Null, Local, External}, subelements }` | `InstanceTarget<PmiTarget>` on annotation `targets` and view `shows`; unresolved source names in `Unresolved` or `ViewElement::Native` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| Duplicate `DimensionKind` types (`pmi` and `semantic_annotations`) | `PmiDimensionKind` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| Drawing/annotation parameters map; `ReferenceImage` | `Drawing.definition`, `Drawing.assets`, `PmiDimension.measured`/`along`/`angle_selection`, `PmiDimensionKind::Area`, `MemberAction::ReplaceBy`/`Detail`/`Native`; `ReferenceImage` becomes a presentation record | [§8](cadir-v11.md#8-the-geometry-and-product-layers), [§8.1](cadir-v11.md#81-products-occurrences-and-documents) |
| `DatumReferences` with `common_group` | `Vec<DatumReference>`; shared `precedence` groups a compartment | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| `PmiDefinition::GeometricTolerance.magnitude: PmiMagnitude` | `Option<PmiMagnitude>` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| String modifier lists and `defined_area_unit` | Typed `Vec<ToleranceModifier>`, `Vec<DatumModifier>`, `Option<DefinedAreaUnit>` with `Native(NativeName)` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| `Other` PMI/tolerance variants | `Native(NativeName)` with codec; `DimensionModifier::TheoreticallyExact` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
| `TemplateText.height: PositiveLength` | `Option<PositiveLength>` | [§8](cadir-v11.md#8-the-geometry-and-product-layers) |
