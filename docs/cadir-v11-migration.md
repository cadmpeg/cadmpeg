<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# CADIR 10 to 11: Rust type map

Reference mapping from CADIR 10 (`0.6.12`) Rust types to CADIR 11 (`docs/cadir-v11.md`). Where this table and the specification differ, the specification governs. Section references point to `docs/cadir-v11.md`.

| CADIR 10 (`0.6.12`) | CADIR 11 |
| --- | --- |
| Top-level model arenas on `Model` | `CadIr.geometry: Topology`; remaining model arenas on `model` |
| `Feature.ordinal`, `regeneration_parent`, `FeatureTreeNodeRole` | Design containers (section 5.2) |
| `FeatureInputTopology`, `FeatureResultTopology`, `HistoricalEdgeGeometry` | `design.evaluations` (section 5.4) when stored; selection names/native names with edge-sample witnesses otherwise (section 5.7) |
| `Feature.needs_recompute` | `EvaluationStatus` and `CurrentState.status` |
| `Shell` face lists and `Body.regions` alongside parent pointers | Derived from `Face.shell` and `Region.body`; ordered/classified child lists kept (D29, section 5.6) |
| `Edge { start: VertexId, end: VertexId }` | `Edge.ends: Option<EdgeEnds>` (`None` for closed vertex-less ring edges, section 5.6) |
| `AppearanceTarget`, `AttributeTarget`, `PmiTarget`, `PresentationItem`, `PhysicsTarget`, `SolverTarget` with `Occurrence(OccurrenceId)` | `InstanceTarget<E> { entity, path, state }` with `StateRef` (section 8) |
| `ReferenceSelection { target: ReferenceTarget::{Null, Local, External}, subelements }` | `InstanceTarget<PmiTarget>` on annotation `targets` and view `shows`; unresolved source names in `Unresolved` or `ViewElement::Native` (section 8) |
| `BodySelection`, `FaceSelection`, `EdgeSelection`, `VertexSelection`, `ThreePointSelection` | `Selection` (section 5.8) |
| `PatternSeed::Feature`, `PlanarProfileRef::Feature`, `BinderSource.subelements`, `Form` | `PickTarget::FeatureResult`, selections, owned cage `Topology` (or `Unresolved { family: Form }`), feature-owned parameter records (section 5.12) |
| `FeatureOperation::TreeNode` | Design containers |
| `Dimension<Q>` and text tokens | `Dimension<T, P>` with `Negated`; `Expression::{Neutral, Source}` with typed, unit-checked tree (sections 5.13, 5.14) |
| `DesignParameter { product_definition, ordinal, name: String, expression, driving, value }` | `DesignParameter { scope, owner, name, kind, unit, definition, value, comment }`; `ParameterDefinition::{Expression, Driven, Unset}`; untagged `ParameterValue` (section 5.12, D37) |
| `PlanarProfileRef`, `PathRef`, `GeneratedCurveRef`, `SketchProfiles`, `SketchProfileRegion` | `ProfileRef` and `PathRef` aliases of `OrderedSelection`; `SketchRegion` picks (section 6, section 6.1) |
| `Feature.suppressed: Option<bool>` | `Option<Dimension<bool>>` |
| `Feature.source_content` | Removed; dimensions link via `owner`, nested features via containers, child sequences in native records (D4, section 5.10) |
| `StoredGeometry`, `BaseFeature`, `ImportedGeometry`, `DerivedGeometry`, `Binder`, `MeshImport` | `Stored { bodies, tessellations, origin, native_options, source_settings }` (sections 5.10, 6) |
| `Loft`, `LoftSection`, `LoftGuidance`, `SweepTransformation::MultiSection` | Unified loft operation (section 6.3) |
| `BooleanOp::Unresolved`, `BooleanKind`, `Combine.keep_tools`, default flags | `Boolean` with `BooleanOp` (`Assemble`, `Sew`), `Targets`, `ToolDisposition`, `Option` fields (section 6) |
| `FeatureOperation::Native { kind, parameters }`, `UnresolvedFamily` | `Native { kind, native_options, source_settings }` (D2); `Unresolved { family: OperationFamily }`; `NativeOption` maps `native_options` and `source_settings` (sections 3.1, 6) |
| Separate planar/spatial sketch types and block operations | Unified sketch vocabulary over `SketchSpace` with `Construction<Frame>`, point entities, `Handle` roles, `DerivationMode::Include`, `AngleSector::Directed`, sketch-level solve status (section 6.1, D51, D52); `Generator::SketchEntity` |
| Per-kind datum operations (`DatumPlane`, `DatumAxis`, `DatumPoint`, etc.) | Unified `Datum` feature with optional `link`, inline constructions, and `Unresolved { family: Datum }` (sections 5.9, 6.2) |
| `Extrude`, `Revolve`, `Sweep`, `HelicalSweep`, `Coil`, `Rib`, `Primitive` and related enums | Section 6.3 (`SolidOutput`, `Span`, `Limit`/`LimitOffset`, `Thickness`/`WallSide`, unified `Helix`, `Sweep.transition`, `SectionShape::Triangle`, `SweepOrientation::Guides`/`MinimumTwist`, FreeCAD `PrimitiveShape` arms, `LoftShape.style`/`relimit`, `Section.spine_point`, `Rib.extend_profile`, `Extrude.outside`) |
| `Fillet`, `FullRoundFillet`, `FaceBlend`, `Chamfer`, `Shell`, `Thicken`, `Draft`, `Hole`, `CosmeticThread`, `Wrap`, `Dome`, `OffsetShape`, `OffsetSurface` | Section 6.4 (`Offset` with `Copy`, `FilletSection.weight`, `ConicShape`, `FilletSize::ByProfile`/`Native`, `OrderedSelection` edge sets, `BlendControls`, `Stations.chain_start`, `fcstd:Mode`, `Dome`, `HoleBottom::Trimmed`, `HoleHead::Spotface`, `Draft.steps`) |
| `Pattern`, `MirrorShape`, `Combine`, `SplitBody`, `SplitFace`, `SilhouetteSplit`, `TrimBodies`, `CutWithSurface`, `TrimSurface`, `DeleteBody`, `ExtractBody`, `InsertBodies`, `MoveBody`, `Scale`, `MoveFace`, `DeleteFace`, `ReplaceFace` | Section 6.5 (`Pattern` with `CompositeStage`/layouts, `TemplateInstance`, `Combine`, unified `Split`, `DeleteBodies`, `Extract`, `TransformBodies`, `MoveFaces`, `DeleteFaces`, `ReplaceFaces`, `PatternRun.sides`, `TransformMode::Copy.divisions`, `Kept::All` with `PieceForm`) |
| Surface, curve, form, and sheet-metal operations | Section 6.6 (`Patch`, `Knit`, `Extend`, `ImplicitSweep`, `BoundaryFill`, `Curve`, `Form`, `SheetMetal`, `SheetMetalRule`, `ApplyRule`, `LineMode`, `CircleMode`, `CurveDefinition::Polygon`/`Point`/`Equation`) |
| `AssemblyJoint` arena, `FeatureOperation::AssemblyJoint`, `InsertComponent`, `JointId` | `Joint` and `Place` features (section 6.7) with construction connectors, `JointMotion` axes, `PinSlot`; solver settings reference `FeatureId` (D30) |
| `Occurrence { parent, ordinal, prototype, linked_prototype }`, `LinkState`, `CopyOnChange`, `ExternalDocument` | Definition-owned occurrences (section 4), `Storage` with per-file `source`, optional `ProductDefinition.kind`, `NestedOverride`, `representations`/`default_representation`, `ProductDefinition.active`, `OccurrenceDesign`, `ConfigurationRef` (sections 5.1, 8.1); FreeCAD link state in native |
| `ProductDefinition.sketches` | Removed; sketches belong to their owner feature's definition (sections 6.1, 8.1) |
| `DesignConfiguration.bodies`, `parameter_values`, `material`, `active`, `ConfigurationFeatureState` | `evaluations`, shared `Overrides` (parameter, feature, occurrence overrides), `MaterialOverride`, `DesignScope.active_configuration` (section 5.11) |
| Source-attribute or native entity names | Per-state `NameTable` |
| `DeclaredTarget` | Adds `State` |
| `Color` as `f32` channels | `Fraction` (`f64`, sections 2.5, 5.6) |
| Densities in kg/m^3, Newton-based drive units, `rotation_degrees` | Canonical units: kg/mm^3, kg/mm/s/rad drive coefficients, `Angle` drawing rotation (sections 2.3, 6.7, 8) |
| `SolverValue.dimension: Dimension { length, mass, angle }` | `Quantity` adding `time`; `Dimension` reserved for v11 bindings (sections 5.12, 5.14) |
| Duplicate `DimensionKind` types (`pmi` and `semantic_annotations`) | `PmiDimensionKind` (section 8) |
| Drawing/annotation parameters map | `Drawing.definition`, `Drawing.assets`, `PmiDimension.measured`/`along`/`angle_selection`, `PmiDimensionKind::Area`, `MemberAction::ReplaceBy`/`Detail`/`Native` (sections 8, 8.1) |
| `model.semantic_annotations` (`SemanticAnnotation`) | `model.pmi` (`PmiAnnotation` of `Dimension` and `Presentation`, section 8) |
| `Tessellation.body`, `ProductDefinition.tessellations`, text parameter attributes | `Tessellation.of` (`Meshed`) and `Tessellation.state`; `AttributeValue::Parameter` (sections 5.12, 8, 8.1) |
| `Spreadsheet.feature` and owning `TreeNode` | `FeatureOperation::Spreadsheet(s)` (sections 5.12, 6) |
| `SubdScheme::CatmullClark`, `SubdFace.edges` | Adds `SubdScheme::TSpline`; `SubdFace.sides: Vec<SubdFaceSide>` (section 5.6) |
| Per-type enum tagging | Uniform enum tagging rule (section 2.5): tagged by `kind`, non-record payloads under `value`, unit variants in data enums as `{"kind": name}` |
| Tagged enum `FeatureDefinition` | Struct `FeatureDefinition { operation, assembly, refine, fuzzy_tolerance }` (section 5.10) |
| Nullable `Option` (`null`), skipped empty collections, skipped defaults | `Option::None` omitted; all lists, maps, sets, and scalar fields written (section 2.5) |
| `units` with `length` only; optional `fragment` | `CanonicalUnits` (`length`, `angle`, `mass`, `time`); `fragment` always written (section 2) |
| `DatumReferences` with `common_group` | `Vec<DatumReference>`; shared `precedence` groups a compartment (section 8) |
| `PmiDefinition::GeometricTolerance.magnitude: PmiMagnitude` | `Option<PmiMagnitude>` (section 8) |
| String modifier lists and `defined_area_unit` | Typed `Vec<ToleranceModifier>`, `Vec<DatumModifier>`, `Option<DefinedAreaUnit>` with `Native(NativeName)` (section 8) |
| `Other` PMI/tolerance variants | `Native(NativeName)` with codec; `DimensionModifier::TheoreticallyExact` (section 8) |
| `TemplateText.height: PositiveLength` | `Option<PositiveLength>` (section 8) |

Additional operation renames:

- `Compound` -> `Combine` with `BooleanOp::Compound` (section 6.5).
- `ReverseShape` -> `Extract` with `reversed` (section 6.5).
- `Decal` -> section 6.4 `Decal` with `placement` (`DecalMapping` removed).
- `Flex` -> section 6.5 `Flex` (`FlexMode` -> `FlexKind`).
- `RefineShape` -> `FeatureDefinition.refine` (section 5.10).
- `ReferenceImage` -> presentation record.
