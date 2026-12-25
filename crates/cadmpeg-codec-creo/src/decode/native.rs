// SPDX-License-Identifier: Apache-2.0
//! Native-arena emission layer for the `creo` namespace.

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_ir::Exactness;
use serde::Serialize;

/// Closed arena domain of the Creo native namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CreoArena {
    ExpandedSections,
    LegacyIntegerValues,
    LegacyObjects,
    LegacyRealValues,
    LegacyStringValues,
    LegacyType3Values,
    LegacyType4Values,
    LegacyType5Values,
    LegacyType6Values,
    LegacyType7Values,
    LegacyType9Values,
    LegacyType11Values,
    DoubleXarTables,
    PrimitiveScalarArrays,
    ReferenceLines,
    ReferenceCircles,
    ReferenceConics,
    ReferenceEllipses,
    SurfaceRows,
    NonvisibleSurfaceRows,
    CrossSectionSurfaceRows,
    SurfaceContours,
    NonvisibleSurfaceContours,
    CrossSectionSurfaceContours,
    SurfacePrototypes,
    NonvisibleSurfacePrototypes,
    TabulatedCylinderCurveReplays,
    CurveParameters,
    NonvisibleCurveParameters,
    FcCurveCoordinates,
    Fc05Circles,
    Fc05CylinderCapPairs,
    PrototypePcurves,
    CurvePrototypeTopology,
    CurvePrototypes,
    NonvisibleCurvePrototypes,
    CrossSectionCurvePrototypes,
    CurveTopologyRows,
    NonvisibleCurveTopologyRows,
    CrossSectionCurveRows,
    LoopArrayFrames,
    LoopArrayRecords,
    HalfEdges,
    Loops,
    TopologicalVertices,
    HalfEdgeVertexIncidence,
    FaceComponents,
    BrepFaceAdmissionRejections,
    SurfaceParameters,
    NonvisibleSurfaceParameters,
    CrossSectionSurfaceParameters,
    PlaneLocalSystems,
    CrossSectionPlaneLocalSystems,
    PlaneEnvelopes,
    CrossSectionPlaneEnvelopes,
    OutlinePlanes,
    PositionalFramePlanes,
    CrossSectionOutlinePlanes,
    DatumPlanes,
    DatumCylinders,
    FeatureSectionTransforms,
    FeaturePlacementInstructions,
    PcurveEndpoints,
    FeatureDefinitions,
    FeatureEntities,
    FeatureEntityReferences,
    FeatureEntityTables,
    FeatureSurfaceReplays,
    FeatureGeometryTables,
    FeatureLoopHistoryEntries,
    FeatureAffectedIds,
    FeatureReplayAffectedIds,
    SurfaceMergeReplayAffectedIds,
    FeatureLoopRestoreDirections,
    FeatureRevolutionExtents,
    FeatureRows,
    DepdbRecipeRows,
    FeatureChoices,
    FeatureChoiceFields,
    Sketches,
    CurveExpressions,
    FeatureOperationStates,
    FeatureReferenceNames,
    Configuration,
    ConfigurationDriverTables,
}

impl CreoArena {
    const fn as_str(self) -> &'static str {
        match self {
            Self::ExpandedSections => "expanded_sections",
            Self::LegacyIntegerValues => "legacy_integer_values",
            Self::LegacyObjects => "legacy_objects",
            Self::LegacyRealValues => "legacy_real_values",
            Self::LegacyStringValues => "legacy_string_values",
            Self::LegacyType3Values => "legacy_type_3_values",
            Self::LegacyType4Values => "legacy_type_4_values",
            Self::LegacyType5Values => "legacy_type_5_values",
            Self::LegacyType6Values => "legacy_type_6_values",
            Self::LegacyType7Values => "legacy_type_7_values",
            Self::LegacyType9Values => "legacy_type_9_values",
            Self::LegacyType11Values => "legacy_type_11_values",
            Self::DoubleXarTables => "double_xar_tables",
            Self::PrimitiveScalarArrays => "primitive_scalar_arrays",
            Self::ReferenceLines => "reference_lines",
            Self::ReferenceCircles => "reference_circles",
            Self::ReferenceConics => "reference_conics",
            Self::ReferenceEllipses => "reference_ellipses",
            Self::SurfaceRows => "surface_rows",
            Self::NonvisibleSurfaceRows => "nonvisible_surface_rows",
            Self::CrossSectionSurfaceRows => "cross_section_surface_rows",
            Self::SurfaceContours => "surface_contours",
            Self::NonvisibleSurfaceContours => "nonvisible_surface_contours",
            Self::CrossSectionSurfaceContours => "cross_section_surface_contours",
            Self::SurfacePrototypes => "surface_prototypes",
            Self::NonvisibleSurfacePrototypes => "nonvisible_surface_prototypes",
            Self::TabulatedCylinderCurveReplays => "tabulated_cylinder_curve_replays",
            Self::CurveParameters => "curve_parameters",
            Self::NonvisibleCurveParameters => "nonvisible_curve_parameters",
            Self::FcCurveCoordinates => "fc_curve_coordinates",
            Self::Fc05Circles => "fc05_circles",
            Self::Fc05CylinderCapPairs => "fc05_cylinder_cap_pairs",
            Self::PrototypePcurves => "prototype_pcurves",
            Self::CurvePrototypeTopology => "curve_prototype_topology",
            Self::CurvePrototypes => "curve_prototypes",
            Self::NonvisibleCurvePrototypes => "nonvisible_curve_prototypes",
            Self::CrossSectionCurvePrototypes => "cross_section_curve_prototypes",
            Self::CurveTopologyRows => "curve_topology_rows",
            Self::NonvisibleCurveTopologyRows => "nonvisible_curve_topology_rows",
            Self::CrossSectionCurveRows => "cross_section_curve_rows",
            Self::LoopArrayFrames => "loop_array_frames",
            Self::LoopArrayRecords => "loop_array_records",
            Self::HalfEdges => "half_edges",
            Self::Loops => "loops",
            Self::TopologicalVertices => "topological_vertices",
            Self::HalfEdgeVertexIncidence => "half_edge_vertex_incidence",
            Self::FaceComponents => "face_components",
            Self::BrepFaceAdmissionRejections => "brep_face_admission_rejections",
            Self::SurfaceParameters => "surface_parameters",
            Self::NonvisibleSurfaceParameters => "nonvisible_surface_parameters",
            Self::CrossSectionSurfaceParameters => "cross_section_surface_parameters",
            Self::PlaneLocalSystems => "plane_local_systems",
            Self::CrossSectionPlaneLocalSystems => "cross_section_plane_local_systems",
            Self::PlaneEnvelopes => "plane_envelopes",
            Self::CrossSectionPlaneEnvelopes => "cross_section_plane_envelopes",
            Self::OutlinePlanes => "outline_planes",
            Self::PositionalFramePlanes => "positional_frame_planes",
            Self::CrossSectionOutlinePlanes => "cross_section_outline_planes",
            Self::DatumPlanes => "datum_planes",
            Self::DatumCylinders => "datum_cylinders",
            Self::FeatureSectionTransforms => "feature_section_transforms",
            Self::FeaturePlacementInstructions => "feature_placement_instructions",
            Self::PcurveEndpoints => "pcurve_endpoints",
            Self::FeatureDefinitions => "feature_definitions",
            Self::FeatureEntities => "feature_entities",
            Self::FeatureEntityReferences => "feature_entity_references",
            Self::FeatureEntityTables => "feature_entity_tables",
            Self::FeatureSurfaceReplays => "feature_surface_replays",
            Self::FeatureGeometryTables => "feature_geometry_tables",
            Self::FeatureLoopHistoryEntries => "feature_loop_history_entries",
            Self::FeatureAffectedIds => "feature_affected_ids",
            Self::FeatureReplayAffectedIds => "feature_replay_affected_ids",
            Self::SurfaceMergeReplayAffectedIds => "surface_merge_replay_affected_ids",
            Self::FeatureLoopRestoreDirections => "feature_loop_restore_directions",
            Self::FeatureRevolutionExtents => "feature_revolution_extents",
            Self::FeatureRows => "feature_rows",
            Self::DepdbRecipeRows => "depdb_recipe_rows",
            Self::FeatureChoices => "feature_choices",
            Self::FeatureChoiceFields => "feature_choice_fields",
            Self::Sketches => "sketches",
            Self::CurveExpressions => "curve_expressions",
            Self::FeatureOperationStates => "feature_operation_states",
            Self::FeatureReferenceNames => "feature_reference_names",
            Self::Configuration => "configuration",
            Self::ConfigurationDriverTables => "configuration_driver_tables",
        }
    }
}

/// The annotation key of the native record `id`.
pub(super) fn native_key(
    id: impl std::fmt::Display,
) -> Result<cadmpeg_ir::annotations::AnnotationKey, CodecError> {
    cadmpeg_ir::ids::Identity::new(id.to_string())
        .map(cadmpeg_ir::annotations::AnnotationKey::from)
        .map_err(CodecError::malformed)
}

/// Record one native-source provenance annotation.
///
/// Names the source stream `creo:{source_stream}`, tags the note at `offset`, and
/// records the transfer exactness. Shared by the model-transfer path and every
/// arena emission.
pub(super) fn annotate(
    annotations: &mut AnnotationBuilder,
    key: impl Into<cadmpeg_ir::annotations::AnnotationKey>,
    source_stream: &str,
    offset: u64,
    tag: &str,
    exactness: Exactness,
) -> Result<(), CodecError> {
    annotations.annotate(
        key,
        format_args!("creo:{source_stream}"),
        offset,
        tag,
        exactness,
    )
}

/// Store `records` as native arena `key`, skipping empty input.
///
/// An empty slice returns without touching the namespace, so an arena that was
/// absent for empty input stays absent — flipping it to present-but-empty would
/// be an observable change. On non-empty input the records are serialized under
/// `key`.
pub(super) fn store_arena<T: Serialize>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    key: CreoArena,
    records: &[T],
) -> Result<(), CodecError> {
    if records.is_empty() {
        return Ok(());
    }
    let namespace = ir.native.own_mut(token);
    namespace.set_arena(ctx, key.as_str(), records)?;
    Ok(())
}

/// Annotate each record with `annotate_each`, then store them as arena `key`.
pub(super) fn emit_arena<T, F>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    key: CreoArena,
    records: &[T],
    mut annotate_each: F,
) -> Result<(), CodecError>
where
    T: Serialize,
    F: FnMut(&mut AnnotationBuilder, &T) -> Result<(), CodecError>,
{
    for record in records {
        annotate_each(annotations, record)?;
    }
    store_arena(ctx, token, ir, key, records)
}

/// Annotate each record with `annotate_each`, then store them as arena `key`
/// from the canonical text `canonical` writes for each record.
///
/// When a record has no such text, the arena is stored through
/// [`store_arena`], so no record is charged twice.
pub(super) fn emit_canonical_arena<T, F>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    (key, records): (CreoArena, &[T]),
    canonical: impl Fn(&T) -> Option<crate::legacy::canonical::CanonicalRecord>,
    mut annotate_each: F,
) -> Result<(), CodecError>
where
    T: Serialize,
    F: FnMut(&mut AnnotationBuilder, &T) -> Result<(), CodecError>,
{
    for record in records {
        annotate_each(annotations, record)?;
    }
    if records.is_empty() {
        return Ok(());
    }
    let Some(texts) = records.iter().map(canonical).collect::<Option<Vec<_>>>() else {
        return store_arena(ctx, token, ir, key, records);
    };
    let mut stored = Vec::with_capacity(texts.len());
    for (ordinal, text) in texts.into_iter().enumerate() {
        let record =
            cadmpeg_ir::NativeRecord::from_canonical_flat(ctx, &text.id, text.text, text.depth)
                .map_err(|source| {
                    if matches!(
                        source,
                        cadmpeg_ir::NativeConvertError::Resource(CodecError::ResourceLimit(_))
                    ) {
                        return source;
                    }
                    cadmpeg_ir::NativeConvertError::Arena {
                        arena: key.as_str().to_owned(),
                        source: Box::new(cadmpeg_ir::NativeConvertError::WriteRecord {
                            ordinal,
                            source: Box::new(source),
                        }),
                    }
                })?;
        stored.push(record);
    }
    ir.native
        .own_mut(token)
        .set_arena_records(key.as_str(), stored)?;
    Ok(())
}

/// Records and provenance fields for one native arena.
pub(super) struct UniformArena<'a, T> {
    pub key: CreoArena,
    pub records: &'a [T],
    pub id: fn(&T) -> &str,
    pub stream: fn(&T) -> &str,
    pub offset: fn(&T) -> u64,
    pub tag: &'a str,
    pub exactness: Exactness,
}

/// Emit an arena whose provenance comes entirely from each record's own fields.
pub(super) fn emit_uniform<T: Serialize>(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    arena: &UniformArena<'_, T>,
) -> Result<(), CodecError> {
    emit_arena(
        ctx,
        token,
        ir,
        annotations,
        arena.key,
        arena.records,
        |annotations, record| {
            annotate(
                annotations,
                native_key((arena.id)(record))?,
                (arena.stream)(record),
                (arena.offset)(record),
                arena.tag,
                arena.exactness,
            )
        },
    )
}
