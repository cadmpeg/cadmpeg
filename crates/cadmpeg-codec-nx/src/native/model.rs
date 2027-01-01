// SPDX-License-Identifier: Apache-2.0
//! Eager, best-effort extraction of the native NX object model.
//!
//! [`NativeModel::extract`] runs the extraction dependency DAG and groups
//! record vectors into domain sub-structs. JT graph admission rejects
//! inconsistent owners before attachment.

use cadmpeg_jt::packets::ArithmeticWorkBound;

use super::parasolid::deltas_instance::{ParasolidDeltasInstance, ParasolidDeltasSchema};
use super::parasolid::deltas_metadata::ParasolidDeltasMetadata;
use super::parasolid::ParasolidDeltasEvents;

use crate::native::features::draft::feature_draft_construction_binary32_lanes;
use crate::native::features::draft::feature_draft_construction_binary64_lanes;
use crate::native::features::draft::feature_draft_construction_graph_payloads;
use crate::native::features::draft::feature_draft_construction_graph_strings;
use crate::native::features::draft::feature_draft_construction_identity_frames;
use crate::native::features::draft::feature_draft_construction_index_lanes;
use crate::native::features::draft::feature_draft_construction_payloads;
use crate::native::features::draft::feature_draft_construction_references;
use crate::native::features::draft::feature_draft_construction_terminal_lanes;
use crate::native::features::draft::FeatureDraftConstructionBinary32Lane;
use crate::native::features::draft::FeatureDraftConstructionBinary64Lane;
use crate::native::features::draft::FeatureDraftConstructionGraphPayload;
use crate::native::features::draft::FeatureDraftConstructionGraphString;
use crate::native::features::draft::FeatureDraftConstructionIdentityFrame;
use crate::native::features::draft::FeatureDraftConstructionIndexLane;
use crate::native::features::draft::FeatureDraftConstructionReference;
use crate::native::features::draft::FeatureDraftConstructionTerminalLane;
use crate::native::features::named_target::{
    feature_construction_named_targets, FeatureConstructionNamedTarget,
};
use crate::native::features::pattern::feature_identical_instance_output_lanes;
use crate::native::features::pattern::feature_multi_instance_output_lanes;
use crate::native::features::pattern::feature_pattern_construction_binary64_lanes;
use crate::native::features::pattern::feature_pattern_construction_payloads;
use crate::native::features::pattern::feature_pattern_construction_strings;
use crate::native::features::pattern::feature_pattern_counted_reference_lanes;
use crate::native::features::pattern::feature_pattern_references;
use crate::native::features::pattern::feature_pattern_transform_lanes;
use crate::native::features::pattern::FeatureIdenticalInstanceOutputLane;
use crate::native::features::pattern::FeatureMultiInstanceOutputLane;
use crate::native::features::pattern::FeaturePatternConstructionBinary64Lane;
use crate::native::features::pattern::FeaturePatternConstructionString;
use crate::native::features::pattern::FeaturePatternCountedReferenceLane;
use crate::native::features::pattern::FeaturePatternReference;
use crate::native::features::pattern::FeaturePatternTransformLane;

use super::assembly_children::{assembly_children, AssemblyChildren};
use super::assembly_placement::{assembly_placements, AssemblyPlacement};
use super::display_jt::admission::{DisplayJtGraph, DisplayJtGraphWire};
use super::display_jt::{
    display_jt_base_node_data, display_jt_compressed_element_sequences, display_jt_documents,
    display_jt_geometric_transform_attributes, display_jt_group_node_data, display_jt_indices,
    display_jt_initial_face_degree_symbols, display_jt_instance_nodes,
    display_jt_material_attributes, display_jt_partition_nodes, display_jt_polygon_meshes,
    display_jt_range_lod_nodes, display_jt_segments, display_jt_shape_lod_bindings,
    display_jt_shape_lod_elements, display_jt_string_property_atoms,
    display_jt_topology_packet_sequences, display_jt_tri_strip_lod_headers,
    display_jt_tri_strip_shape_nodes, display_jt_vertex_colors, display_jt_vertex_coordinates,
    display_jt_vertex_flags, display_jt_vertex_normals, display_jt_vertex_texture_coordinates,
    DisplayJtBaseNodeData, DisplayJtCompressedVertexRecordsHeader,
    DisplayJtGeometricTransformAttribute, DisplayJtGroupNodeData, DisplayJtIndex,
    DisplayJtInitialFaceDegreeSymbols, DisplayJtInstanceNode, DisplayJtMaterialAttribute,
    DisplayJtPartitionNode, DisplayJtPolygonMesh, DisplayJtRangeLodNode, DisplayJtShapeLodBinding,
    DisplayJtStringPropertyAtom, DisplayJtTextureCoordinateInputs, DisplayJtTopologyArrays,
    DisplayJtTopologyPacketSequence, DisplayJtTriStripLodHeader, DisplayJtTriStripShapeNode,
    DisplayJtUnreadReasons, DisplayJtVertexColors, DisplayJtVertexCoordinateArrayHeader,
    DisplayJtVertexCoordinates, DisplayJtVertexFlagInputs, DisplayJtVertexFlags,
    DisplayJtVertexNormals, DisplayJtVertexTextureCoordinates,
};
use super::features::construction_records::{
    data_block_object_frames, feature_block_construction_payloads,
    feature_block_construction_references, feature_block_constructions, feature_block_dimensions,
    feature_block_payload_named_records, feature_block_payload_names,
    feature_block_payload_point_groups, feature_block_payload_points,
    feature_block_payload_scalars, feature_delete_stand_ins, feature_extrude_32_constructions,
    feature_extrude_construction_profiles, feature_extrude_payload_32_branches,
    feature_extrude_payload_headers, feature_extrude_profile_references,
    feature_operation_body_11_continuations, feature_operation_body_members,
    feature_operation_body_operands, feature_operation_body_reference_lanes,
    feature_operation_body_scalar_triples, feature_point_construction_headers,
    feature_point_construction_scalar_lanes, feature_projected_curve_construction_payloads,
    feature_projected_curve_construction_strings, feature_projected_curve_references,
    feature_skin_parameter_classes, feature_studio_post_branch_references,
    feature_surface_construction_references, feature_surface_construction_scalar_pairs,
    feature_surface_construction_strings, feature_swp104_leading_branches,
    feature_swp104_parameter_classes, feature_thru_curve_construction_envelopes,
};
use super::features::enlarge::{
    feature_enlarge_construction_envelopes, FeatureEnlargeConstructionEnvelope,
};
use super::features::extract_face::{
    feature_extract_face_construction_envelopes, FeatureExtractFaceConstructionEnvelope,
};
use super::features::operation_record::FeatureOperationRecord;
use super::features::surface_allocation::{
    feature_surface_construction_payloads, FeatureSurfaceConstructionPayload,
};
use super::features::unlabeled_record::FeatureUnlabeledOperationRecord;
use super::features::{
    feature_body_data_block_uses, feature_body_reference_occurrences, feature_body_references,
    feature_body_segment_uses, feature_body_write_group_partition_uses, feature_boolean_operations,
    feature_datum_csys_block_uses, feature_datum_csys_column_row_uses,
    feature_datum_csys_constructions, feature_datum_csys_descriptors,
    feature_datum_csys_payload_fixed_pairs, feature_datum_csys_payload_scalar_pairs,
    feature_datum_csys_payload_scalars, feature_datum_csys_payloads,
    feature_datum_plane_block_uses, feature_datum_plane_csys_identity_uses,
    feature_datum_plane_descriptors, feature_datum_plane_payload_scalar_pairs,
    feature_datum_plane_payloads, feature_input_block_identity_groups, feature_input_blocks,
    feature_input_column_row_uses, feature_input_column_targets,
    feature_operation_body_identity_segment_uses, feature_operation_body_image_segment_uses,
    feature_operation_body_partition_uses, feature_operation_body_writes,
    feature_operation_common_frames, feature_operation_labels, feature_operation_object_references,
    feature_operation_records, feature_operation_saves, feature_operation_state_journal_uses,
    feature_operation_terminal_frames, feature_parameter_bindings, feature_parameter_uses,
    feature_payload_strings, feature_sketch_construction_inputs,
    feature_sketch_construction_payloads, feature_sketch_datum_csys_dependencies,
    feature_sketch_fixed_points, feature_sketch_named_point_block_uses,
    feature_sketch_payload_coordinate_pairs, feature_sketch_payload_fixed_pairs,
    feature_sketch_payload_mixed_pairs, feature_sketch_payload_named_records,
    feature_sketch_payload_names, feature_sketch_payload_scalar_lanes,
    feature_sketch_payload_scalars, feature_sketch_point_groups, feature_sketch_point_uses,
    feature_sketch_points, feature_sketch_preceding_named_point_uses, feature_sketch_records,
    feature_sketch_references, feature_unlabeled_operation_body_writes,
    feature_unlabeled_operation_records, offset_store_named_points, FeatureBlockConstruction,
    FeatureBlockDimensions, FeatureBlockPayloadNamedRecord, FeatureBlockPayloadPoint,
    FeatureBlockPayloadPointGroup, FeatureBodyDataBlockUse, FeatureBodyReference,
    FeatureBodySegmentUse, FeatureBodyWriteGroupPartitionUse, FeatureBooleanOperation,
    FeatureConstructionPayload, FeatureDatumCsysBlockUse, FeatureDatumCsysColumnRowUse,
    FeatureDatumCsysConstruction, FeatureDatumCsysDescriptor, FeatureDatumCsysPayload,
    FeatureDatumCsysPayloadFixedPair, FeatureDatumPlaneBlockUse, FeatureDatumPlaneCsysIdentityUse,
    FeatureDatumPlaneDescriptor, FeatureDatumPlanePayload, FeatureExtrudeConstructionProfile,
    FeatureExtrudePayloadHeader, FeatureExtrudeProfileReference, FeatureInputBlock,
    FeatureInputBlockIdentityGroup, FeatureInputColumnRowUse, FeatureInputColumnTarget,
    FeatureOperationBody11Continuation, FeatureOperationBodyIdentitySegmentUse,
    FeatureOperationBodyImageSegmentUse, FeatureOperationBodyMember, FeatureOperationBodyOperand,
    FeatureOperationBodyPartitionUse, FeatureOperationBodyReferenceLane, FeatureOperationBodyWrite,
    FeatureOperationCommonFrame, FeatureOperationLabel, FeatureOperationObjectReference,
    FeatureOperationStateJournalUse, FeatureOperationTerminalFrame, FeatureParameterBinding,
    FeatureParameterUse, FeaturePayloadScalar, FeaturePayloadScalarPair, FeaturePayloadString,
    FeaturePointConstructionHeader, FeatureProjectedCurveConstructionString,
    FeatureProjectedCurveReference, FeatureSketchConstructionInputs,
    FeatureSketchDatumCsysDependency, FeatureSketchFixedPoint, FeatureSketchNamedPointBlockUse,
    FeatureSketchPayloadFixedPair, FeatureSketchPayloadMixedPair, FeatureSketchPayloadNamedRecord,
    FeatureSketchPayloadScalarLane, FeatureSketchPoint, FeatureSketchPointGroup,
    FeatureSketchPointUse, FeatureSketchPrecedingNamedPointUse, FeatureSketchRecord,
    FeatureSketchReference, FeatureSurfaceConstructionReference, FeatureSurfaceConstructionString,
    FeatureThruCurveConstructionEnvelope, OffsetStoreNamedPoint, OperationStores,
};
use super::om::{
    audit_trail_rows, class_definitions, configuration_attribute_uses, configurations,
    data_block_column_index_tables, data_block_control_handle_pairs, data_block_controls,
    data_block_references, data_blocks, expression_declarations, expressions,
    external_reference_empty_records, external_reference_indexed_records,
    external_reference_record_children, external_reference_record_string_uses,
    external_reference_records, external_reference_tail_reference_pairs, external_references,
    field_definitions, material_texture_catalog_entries, object_record_handle_pairs,
    object_records, object_references, om_record_areas, operation_state_counters,
    operation_state_groups, operation_state_journal_groups, operation_state_messages,
    operation_state_status_rows, part_attributes, part_color_tables, persistent_handles,
    rmfastload_object_id_table, store_headers, string_values, ClassDefinition, Configuration,
    ConfigurationAttributeUse, DataBlock, DataBlockColumnIndexTable,
    DataBlockControlClassReference, DataBlockControlForm, DataBlockControlHandlePair,
    DataBlockControlIndexValue, DataBlockControlReference, DataBlockControlValue,
    DataBlockReference, ExpressionDeclaration, ExternalReference, ExternalReferenceEmptyRecord,
    ExternalReferenceIndexedRecord, ExternalReferenceRecord, ExternalReferenceRecordChild,
    ExternalReferenceRecordStringUse, ExternalReferenceTailReferencePair, FieldDefinition,
    IdentityBoundedSection, MaterialTextureCatalogEntry, ObjectRecord, ObjectRecordHandlePair,
    ObjectReference, OmAuditTrailRow, OmOperationStateCounter, OmOperationStateMessage,
    OmRecordArea, ParameterFormula, PartAttribute, PartColorDefinition, PartColorTable,
    PersistentHandle, RmFastLoadObjectId, RmFastLoadObjectIdTable, StoreHeader, StringValue,
};
use super::parasolid::{
    parasolid_attribute_class_uses, parasolid_attribute_definitions, parasolid_attribute_facts,
    parasolid_attribute_field_names, parasolid_attribute_field_uses, parasolid_blend_bound_records,
    parasolid_chart_records, parasolid_deltas_events_from_records, parasolid_entity_51_records,
    parasolid_entity_51_value_uses, parasolid_entity_value_records_with_parsed,
    parasolid_field_names_records, parasolid_groups_with_parsed, parasolid_support_uv_records,
    parasolid_term_use_records, parasolid_topology_attribute_class_uses,
    parasolid_topology_attribute_list_references, per_parasolid_stream, resolve_group_members,
    ParasolidAttributeClassUse, ParasolidAttributeDefinition, ParasolidAttributeFieldNames,
    ParasolidAttributeFieldUse, ParasolidBlendBoundRecord, ParasolidBlendSurfaceRecord,
    ParasolidChartRecord, ParasolidDeltasPartitionPrefix, ParasolidDeltasRecord,
    ParasolidDeltasResidualSpan, ParasolidDeltasTransmitHeader, ParasolidEntity51NumericUse,
    ParasolidEntity51Record, ParasolidEntity51StringUse, ParasolidEntity51StructuredUse,
    ParasolidEntity52IntegerRecord, ParasolidEntity53DoubleRecord, ParasolidEntity54StringRecord,
    ParasolidEntity57AxisRecord, ParasolidEntity58TagRecord, ParasolidEntity62UnicodeRecord,
    ParasolidEntityVectorRecord, ParasolidFieldNamesRecord, ParasolidGroupMember,
    ParasolidGroupRecord, ParasolidIntersectionRecord, ParasolidOffsetSurfaceRecord,
    ParasolidSupportUvRecord, ParasolidSurfaceCurveRecord, ParasolidTermUseRecord,
    ParasolidTopologyAttributeClassUse, ParasolidTopologyAttributeListReference,
    ParasolidTrimmedCurveRecord,
};
use super::rmfastload_storage::RmFastLoadStorage;
use super::segments::{
    segment_body_bindings, segment_body_lineage_statuses, segment_index_rows, segment_stream_links,
    SegmentBodyBinding, SegmentBodyLineageStatus, SegmentIndexRow, SegmentOmLink,
    SegmentStreamLink,
};
use super::structure::{
    fast_load_component_object_groups, fast_load_component_roster, FastLoadComponentObjectGroup,
    FastLoadComponentPrototype, FastLoadComponentUuid,
};
use super::toggle::{saved_toggle_records, SavedToggleEntry, SavedToggleStream};
use crate::container::Container;
use crate::native::features::block_reference::FeatureBlockConstructionReference;
use crate::native::features::body_scalar_triple::FeatureOperationBodyScalarTriple;
use crate::native::features::datum_plane_header::{
    feature_datum_plane_headers, FeatureDatumPlaneHeader,
};
use crate::native::features::delete::{
    feature_delete_construction_payloads, feature_delete_reference_fields,
    FeatureDeleteConstructionPayload, FeatureDeleteReferenceField,
};
use crate::native::features::extrude_32::{
    FeatureExtrude32Construction, FeatureExtrudePayload32Branch,
};
use crate::native::features::fset::{
    feature_fset_construction_payloads, feature_fset_reference_graphs, FeatureFsetReferenceGraph,
};
use crate::native::features::fset_indices::{feature_fset_index_lanes, FeatureFsetIndexLane};
use crate::native::features::holes::feature_hole_package_construction_group_lanes;
use crate::native::features::holes::feature_hole_package_construction_group_uses;
use crate::native::features::holes::feature_simple_hole_construction_groups;
use crate::native::features::holes::feature_simple_hole_repeated_scalar_lane_block_references;
use crate::native::features::holes::feature_simple_hole_repeated_scalar_lanes;
use crate::native::features::holes::feature_simple_hole_templates;
use crate::native::features::holes::feature_symbolic_threads;
use crate::native::features::holes::feature_threaded_hole_templates;
use crate::native::features::holes::FeatureHolePackageConstructionGroupLane;
use crate::native::features::holes::FeatureHolePackageConstructionGroupUse;
use crate::native::features::holes::FeatureSimpleHoleConstructionGroup;
use crate::native::features::holes::FeatureSimpleHoleRepeatedScalarLane;
use crate::native::features::holes::FeatureSimpleHoleRepeatedScalarLaneBlockReferences;
use crate::native::features::holes::FeatureSimpleHoleTemplate;
use crate::native::features::holes::FeatureSymbolicThread;
use crate::native::features::holes::FeatureThreadedHoleTemplate;
use crate::native::features::object_frame::DataBlockObjectFrame;
use crate::native::features::payload_name::FeaturePayloadName;
use crate::native::features::point_scalar_lane::FeaturePointConstructionScalarLane;
use crate::native::features::surface_branches::{
    feature_surface_construction_branches, FeatureSurfaceConstructionBranch,
};
use crate::native::features::swp104_branch::FeatureSwp104LeadingBranch;
use crate::native::features::thru_curve_branches::{
    feature_thru_curve_construction_branch_groups, FeatureThruCurveConstructionBranchGroup,
};
use crate::native::om::column_row::{
    data_block_index_rows, data_block_linked_index_rows, data_block_target_index_rows,
    DataBlockIndexRow, DataBlockLinkedIndexRow, DataBlockTargetIndexRow,
};
use crate::native::om::compact_lane::{
    data_block_abr_reference_lanes, data_block_counted_index_lanes, DataBlockAbrReferenceLane,
    DataBlockCountedIndexLane,
};
use crate::native::om::creation_display::{
    rm_creation_display_data_relations, RmCreationDisplayDataRelation,
};
use crate::native::om::display_color::{rm_display_color_assignments, RmDisplayColorAssignment};
use crate::native::om::journal_group::OmOperationStateJournalGroup;
use crate::native::om::material_texture::{material_texture_assets, MaterialTextureAsset};
use crate::native::om::object_uuid::{object_uuid_values, ObjectUuidValue};
use crate::native::om::roll_forward::OmRollForwardStateTable;
use crate::native::om::state_slot_lane::OmOperationStateSlotLane;
use crate::native::om::state_status::OmOperationStateStatus;
use crate::parasolid::Stream;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_parasolid::xt::graph::{pair_stream_indices, ParsedStreams};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::native) struct DisplayJtRecords {
    pub(super) graph: DisplayJtGraph,
    pub(super) indices: Vec<DisplayJtIndex>,
    pub(super) tri_strip_lod_headers: Vec<DisplayJtTriStripLodHeader>,
    pub(super) initial_face_degree_symbols: Vec<DisplayJtInitialFaceDegreeSymbols>,
    pub(super) topology_packet_sequences: Vec<DisplayJtTopologyPacketSequence>,
    pub(super) vertex_records_headers: Vec<DisplayJtCompressedVertexRecordsHeader>,
    pub(super) coordinate_array_headers: Vec<DisplayJtVertexCoordinateArrayHeader>,
    pub(super) vertex_coordinates: Vec<DisplayJtVertexCoordinates>,
    pub(super) vertex_normals: Vec<DisplayJtVertexNormals>,
    pub(super) vertex_colors: Vec<DisplayJtVertexColors>,
    pub(super) vertex_texture_coordinates: Vec<DisplayJtVertexTextureCoordinates>,
    pub(super) vertex_flags: Vec<DisplayJtVertexFlags>,
    pub(super) polygon_meshes: Vec<DisplayJtPolygonMesh>,
    pub(super) string_property_atoms: Vec<DisplayJtStringPropertyAtom>,
    pub(super) shape_lod_bindings: Vec<DisplayJtShapeLodBinding>,
    pub(super) base_node_data: Vec<DisplayJtBaseNodeData>,
    pub(super) group_node_data: Vec<DisplayJtGroupNodeData>,
    pub(super) instance_nodes: Vec<DisplayJtInstanceNode>,
    pub(super) geometric_transform_attributes: Vec<DisplayJtGeometricTransformAttribute>,
    pub(super) material_attributes: Vec<DisplayJtMaterialAttribute>,
    pub(super) partition_nodes: Vec<DisplayJtPartitionNode>,
    pub(super) range_lod_nodes: Vec<DisplayJtRangeLodNode>,
    pub(super) tri_strip_shape_nodes: Vec<DisplayJtTriStripShapeNode>,
    pub(super) arithmetic_lane_work_bounded: bool,
    pub(super) unread_documents: DisplayJtUnreadReasons,
}

pub(in crate::native) struct ParasolidRecords {
    pub(super) group_records: Vec<ParasolidGroupRecord>,
    pub(super) group_members: Vec<ParasolidGroupMember>,
    pub(super) broken_group_chains: Vec<super::parasolid::group_state::BrokenGroupChain>,
    pub(super) deltas_transmit_headers: Vec<ParasolidDeltasTransmitHeader>,
    pub(super) deltas_records: Vec<ParasolidDeltasRecord>,
    pub(super) deltas_instances: Vec<ParasolidDeltasInstance>,
    pub(super) deltas_partition_prefixes: Vec<ParasolidDeltasPartitionPrefix>,
    pub(super) deltas_schemas: Vec<ParasolidDeltasSchema>,
    pub(super) deltas_residual_spans: Vec<ParasolidDeltasResidualSpan>,
    pub(super) deltas_metadata: Vec<ParasolidDeltasMetadata>,
    pub(super) blend_surface_records: Vec<ParasolidBlendSurfaceRecord>,
    pub(super) blend_bound_records: Vec<ParasolidBlendBoundRecord>,
    pub(super) offset_surface_records: Vec<ParasolidOffsetSurfaceRecord>,
    pub(super) trimmed_curve_records: Vec<ParasolidTrimmedCurveRecord>,
    pub(super) surface_curve_records: Vec<ParasolidSurfaceCurveRecord>,
    pub(super) intersection_records: Vec<ParasolidIntersectionRecord>,
    pub(super) term_use_records: Vec<ParasolidTermUseRecord>,
    pub(super) support_uv_records: Vec<ParasolidSupportUvRecord>,
    pub(super) chart_records: Vec<ParasolidChartRecord>,
    pub(super) attribute_definitions: Vec<ParasolidAttributeDefinition>,
    pub(super) field_names_records: Vec<ParasolidFieldNamesRecord>,
    pub(super) attribute_field_names: Vec<ParasolidAttributeFieldNames>,
    pub(super) entity_51_records: Vec<ParasolidEntity51Record>,
    pub(super) entity_52_integer_records: Vec<ParasolidEntity52IntegerRecord>,
    pub(super) entity_53_double_records: Vec<ParasolidEntity53DoubleRecord>,
    pub(super) entity_54_string_records: Vec<ParasolidEntity54StringRecord>,
    pub(super) entity_vector_records: Vec<ParasolidEntityVectorRecord>,
    pub(super) entity_57_axis_records: Vec<ParasolidEntity57AxisRecord>,
    pub(super) entity_58_tag_records: Vec<ParasolidEntity58TagRecord>,
    pub(super) entity_62_unicode_records: Vec<ParasolidEntity62UnicodeRecord>,
    pub(super) entity_51_numeric_uses: Vec<ParasolidEntity51NumericUse>,
    pub(super) entity_51_string_uses: Vec<ParasolidEntity51StringUse>,
    pub(super) entity_51_structured_uses: Vec<ParasolidEntity51StructuredUse>,
    pub(super) attribute_class_uses: Vec<ParasolidAttributeClassUse>,
    pub(super) attribute_field_uses: Vec<ParasolidAttributeFieldUse>,
    pub(super) topology_attribute_list_references: Vec<ParasolidTopologyAttributeListReference>,
    pub(super) topology_attribute_class_uses: Vec<ParasolidTopologyAttributeClassUse>,
    pub(crate) attribute_facts: Vec<(usize, cadmpeg_parasolid::xt::attribute::AttributeFacts)>,
}

pub(crate) struct SegmentRecords {
    pub(super) index_rows: Vec<SegmentIndexRow>,
    pub(super) om_links: Vec<SegmentOmLink>,
    pub(super) stream_links: Vec<SegmentStreamLink>,
    pub(crate) body_bindings: Vec<SegmentBodyBinding>,
    pub(crate) body_lineage_statuses: Vec<SegmentBodyLineageStatus>,
}

pub(in crate::native) struct StructureRecords {
    pub(super) prototypes: Vec<FastLoadComponentPrototype>,
    pub(super) uuids: Vec<FastLoadComponentUuid>,
    pub(super) occurrences: super::structure::occurrences::FastLoadOccurrences,
    pub(super) object_groups: Vec<FastLoadComponentObjectGroup>,
    /// Set when `/Root/FastLoad/Structure` is present and cannot be read as one roster.
    pub(super) roster_loss: Option<(cadmpeg_ir::unknown::part::Cause, &'static str)>,
}

pub(in crate::native) struct ToggleRecords {
    pub(super) streams: Vec<SavedToggleStream>,
    pub(super) entries: Vec<SavedToggleEntry>,
}

pub(in crate::native) struct FeatureRecords {
    pub(super) feature_operation_labels: Vec<FeatureOperationLabel>,
    pub(super) feature_operation_records: Vec<FeatureOperationRecord>,
    pub(super) feature_unlabeled_operation_records: Vec<FeatureUnlabeledOperationRecord>,
    pub(super) feature_unlabeled_operation_body_writes: Vec<FeatureOperationBodyWrite>,
    pub(super) feature_operation_body_writes: Vec<FeatureOperationBodyWrite>,
    pub(super) feature_operation_body_image_segment_uses: Vec<FeatureOperationBodyImageSegmentUse>,
    pub(super) feature_operation_body_identity_segment_uses:
        Vec<FeatureOperationBodyIdentitySegmentUse>,
    pub(super) feature_operation_body_partition_uses: Vec<FeatureOperationBodyPartitionUse>,
    pub(super) feature_body_write_group_partition_uses: Vec<FeatureBodyWriteGroupPartitionUse>,
    pub(super) feature_operation_tagged_references: Vec<FeatureOperationObjectReference>,
    pub(super) feature_operation_data_block_references: Vec<FeatureOperationObjectReference>,
    pub(super) feature_operation_common_frames: Vec<FeatureOperationCommonFrame>,
    pub(super) feature_operation_terminal_frames: Vec<FeatureOperationTerminalFrame>,
    pub(super) feature_operation_state_journal_uses: Vec<FeatureOperationStateJournalUse>,
    pub(super) feature_payload_strings: Vec<FeaturePayloadString>,
    pub(super) feature_symbolic_threads: Vec<FeatureSymbolicThread>,
    pub(super) feature_threaded_hole_templates: Vec<FeatureThreadedHoleTemplate>,
    pub(super) feature_simple_hole_templates: Vec<FeatureSimpleHoleTemplate>,
    pub(super) feature_simple_hole_repeated_scalar_lanes: Vec<FeatureSimpleHoleRepeatedScalarLane>,
    pub(super) feature_simple_hole_repeated_scalar_lane_block_references:
        Vec<FeatureSimpleHoleRepeatedScalarLaneBlockReferences>,
    pub(super) feature_simple_hole_construction_groups: Vec<FeatureSimpleHoleConstructionGroup>,
    pub(super) feature_hole_package_construction_group_lanes:
        Vec<FeatureHolePackageConstructionGroupLane>,
    pub(super) feature_hole_package_construction_group_uses:
        Vec<FeatureHolePackageConstructionGroupUse>,
    pub(super) feature_body_references: Vec<FeatureBodyReference>,
    pub(super) feature_body_segment_uses: Vec<FeatureBodySegmentUse>,
    pub(super) feature_body_data_block_uses: Vec<FeatureBodyDataBlockUse>,
    pub(super) feature_body_reference_occurrences: Vec<FeatureBodyReference>,
    pub(super) feature_input_blocks: Vec<FeatureInputBlock>,
    pub(super) feature_input_block_identity_groups: Vec<FeatureInputBlockIdentityGroup>,
    pub(super) feature_datum_csys_constructions: Vec<FeatureDatumCsysConstruction>,
    pub(super) feature_datum_csys_column_row_uses: Vec<FeatureDatumCsysColumnRowUse>,
    pub(super) feature_datum_csys_payloads: Vec<FeatureDatumCsysPayload>,
    pub(super) feature_datum_csys_payload_scalar_pairs: Vec<FeaturePayloadScalarPair>,
    pub(super) feature_datum_csys_payload_fixed_pairs: Vec<FeatureDatumCsysPayloadFixedPair>,
    pub(super) feature_datum_csys_payload_scalars: Vec<FeaturePayloadScalar>,
    pub(super) feature_datum_csys_descriptors: Vec<FeatureDatumCsysDescriptor>,
    pub(super) feature_datum_plane_headers: Vec<FeatureDatumPlaneHeader>,
    pub(super) feature_datum_plane_block_uses: Vec<FeatureDatumPlaneBlockUse>,
    pub(super) feature_datum_plane_payloads: Vec<FeatureDatumPlanePayload>,
    pub(super) feature_datum_plane_payload_scalar_pairs: Vec<FeaturePayloadScalarPair>,
    pub(super) feature_datum_plane_descriptors: Vec<FeatureDatumPlaneDescriptor>,
    pub(super) feature_datum_plane_csys_identity_uses: Vec<FeatureDatumPlaneCsysIdentityUse>,
    pub(super) feature_datum_csys_block_uses: Vec<FeatureDatumCsysBlockUse>,
    pub(super) feature_sketch_references: Vec<FeatureSketchReference>,
    pub(super) feature_projected_curve_references: Vec<FeatureProjectedCurveReference>,
    pub(super) feature_projected_curve_construction_payloads: Vec<FeatureConstructionPayload>,
    pub(super) feature_projected_curve_construction_strings:
        Vec<FeatureProjectedCurveConstructionString>,
    pub(super) feature_fset_reference_graphs: Vec<FeatureFsetReferenceGraph>,
    pub(super) feature_fset_index_lanes: Vec<FeatureFsetIndexLane>,
    pub(super) feature_fset_construction_payloads: Vec<FeatureConstructionPayload>,
    pub(super) feature_delete_reference_fields: Vec<FeatureDeleteReferenceField>,
    pub(super) feature_delete_construction_payloads: Vec<FeatureDeleteConstructionPayload>,
    pub(super) feature_pattern_references: Vec<FeaturePatternReference>,
    pub(super) feature_pattern_counted_reference_lanes: Vec<FeaturePatternCountedReferenceLane>,
    pub(super) feature_pattern_construction_payloads: Vec<FeatureConstructionPayload>,
    pub(super) feature_pattern_construction_strings: Vec<FeaturePatternConstructionString>,
    pub(super) feature_construction_named_targets: Vec<FeatureConstructionNamedTarget>,
    pub(super) feature_pattern_construction_binary64_lanes:
        Vec<FeaturePatternConstructionBinary64Lane>,
    pub(super) feature_pattern_transform_lanes: Vec<FeaturePatternTransformLane>,
    pub(super) feature_multi_instance_output_lanes: Vec<FeatureMultiInstanceOutputLane>,
    pub(super) feature_identical_instance_output_lanes: Vec<FeatureIdenticalInstanceOutputLane>,
    pub(super) feature_point_construction_headers: Vec<FeaturePointConstructionHeader>,
    pub(super) feature_point_construction_scalar_lanes: Vec<FeaturePointConstructionScalarLane>,
    pub(super) feature_draft_construction_references: Vec<FeatureDraftConstructionReference>,
    pub(super) feature_draft_construction_index_lanes: Vec<FeatureDraftConstructionIndexLane>,
    pub(super) feature_draft_construction_payloads: Vec<FeatureConstructionPayload>,
    pub(super) feature_draft_construction_graph_payloads: Vec<FeatureDraftConstructionGraphPayload>,
    pub(super) feature_draft_construction_binary64_lanes: Vec<FeatureDraftConstructionBinary64Lane>,
    pub(super) feature_draft_construction_binary32_lanes: Vec<FeatureDraftConstructionBinary32Lane>,
    pub(super) feature_draft_construction_graph_strings: Vec<FeatureDraftConstructionGraphString>,
    pub(super) feature_draft_construction_identity_frames:
        Vec<FeatureDraftConstructionIdentityFrame>,
    pub(super) feature_draft_construction_terminal_lanes: Vec<FeatureDraftConstructionTerminalLane>,
    pub(super) feature_enlarge_construction_envelopes: Vec<FeatureEnlargeConstructionEnvelope>,
    pub(super) feature_extract_face_construction_envelopes:
        Vec<FeatureExtractFaceConstructionEnvelope>,
    pub(super) feature_surface_construction_references: Vec<FeatureSurfaceConstructionReference>,
    pub(super) feature_studio_post_branch_references: Vec<FeatureSurfaceConstructionReference>,
    pub(super) feature_surface_construction_payloads: Vec<FeatureSurfaceConstructionPayload>,
    pub(super) feature_surface_conflicting_labels: usize,
    pub(super) feature_surface_construction_scalar_pairs: Vec<FeaturePayloadScalarPair>,
    pub(super) feature_surface_construction_strings: Vec<FeatureSurfaceConstructionString>,
    pub(super) feature_surface_construction_branches: Vec<FeatureSurfaceConstructionBranch>,
    pub(super) feature_delete_stand_ins: BTreeSet<String>,
    pub(super) feature_skin_parameter_classes: BTreeMap<String, String>,
    pub(super) feature_swp104_leading_branches: Vec<FeatureSwp104LeadingBranch>,
    pub(super) feature_swp104_parameter_classes: BTreeMap<String, String>,
    pub(super) feature_thru_curve_construction_branch_groups:
        Vec<FeatureThruCurveConstructionBranchGroup>,
    pub(super) feature_thru_curve_construction_envelopes: Vec<FeatureThruCurveConstructionEnvelope>,
    pub(super) feature_extrude_profile_references: Vec<FeatureExtrudeProfileReference>,
    pub(super) feature_extrude_payload_headers: Vec<FeatureExtrudePayloadHeader>,
    pub(super) feature_operation_body_scalar_triples: Vec<FeatureOperationBodyScalarTriple>,
    pub(super) feature_operation_body_members: Vec<FeatureOperationBodyMember>,
    pub(super) feature_operation_body_operands: Vec<FeatureOperationBodyOperand>,
    pub(super) feature_operation_body_11_continuations: Vec<FeatureOperationBody11Continuation>,
    pub(super) feature_operation_body_reference_lanes: Vec<FeatureOperationBodyReferenceLane>,
    pub(super) feature_extrude_construction_profiles: Vec<FeatureExtrudeConstructionProfile>,
    pub(super) feature_extrude_payload_32_branches: Vec<FeatureExtrudePayload32Branch>,
    pub(super) feature_extrude_32_constructions: Vec<FeatureExtrude32Construction>,
    pub(super) feature_block_construction_references: Vec<FeatureBlockConstructionReference>,
    pub(super) feature_block_constructions: Vec<FeatureBlockConstruction>,
    pub(super) feature_block_construction_payloads: Vec<FeatureConstructionPayload>,
    pub(super) feature_block_payload_scalars: Vec<FeaturePayloadScalar>,
    pub(super) feature_block_payload_names: Vec<FeaturePayloadName>,
    pub(super) feature_block_payload_named_records: Vec<FeatureBlockPayloadNamedRecord>,
    pub(super) feature_block_payload_points: Vec<FeatureBlockPayloadPoint>,
    pub(super) feature_block_payload_point_groups: Vec<FeatureBlockPayloadPointGroup>,
    pub(super) feature_sketch_records: Vec<FeatureSketchRecord>,
    pub(super) feature_sketch_construction_inputs: Vec<FeatureSketchConstructionInputs>,
    pub(super) feature_sketch_construction_payloads: Vec<FeatureConstructionPayload>,
    pub(super) feature_sketch_payload_coordinate_pairs: Vec<FeaturePayloadScalarPair>,
    pub(super) feature_sketch_payload_fixed_pairs: Vec<FeatureSketchPayloadFixedPair>,
    pub(super) feature_sketch_payload_mixed_pairs: Vec<FeatureSketchPayloadMixedPair>,
    pub(super) feature_sketch_payload_scalars: Vec<FeaturePayloadScalar>,
    pub(super) feature_sketch_payload_scalar_lanes: Vec<FeatureSketchPayloadScalarLane>,
    pub(super) feature_sketch_payload_names: Vec<FeaturePayloadName>,
    pub(super) feature_sketch_payload_named_records: Vec<FeatureSketchPayloadNamedRecord>,
    pub(super) feature_sketch_fixed_points: Vec<FeatureSketchFixedPoint>,
    pub(super) feature_sketch_points: Vec<FeatureSketchPoint>,
    pub(super) feature_sketch_point_groups: Vec<FeatureSketchPointGroup>,
    pub(super) offset_store_named_points: Vec<OffsetStoreNamedPoint>,
    pub(super) feature_sketch_named_point_block_uses: Vec<FeatureSketchNamedPointBlockUse>,
    pub(super) feature_sketch_preceding_named_point_uses: Vec<FeatureSketchPrecedingNamedPointUse>,
    pub(super) feature_sketch_point_uses: Vec<FeatureSketchPointUse>,
    pub(super) feature_sketch_datum_csys_dependencies: Vec<FeatureSketchDatumCsysDependency>,
    pub(super) feature_boolean_operations: Vec<FeatureBooleanOperation>,
    pub(super) data_block_object_frames: Vec<DataBlockObjectFrame>,
    pub(super) feature_input_column_row_uses: Vec<FeatureInputColumnRowUse>,
    pub(super) feature_input_column_targets: Vec<FeatureInputColumnTarget>,
    pub(super) feature_parameter_bindings: Vec<FeatureParameterBinding>,
    pub(super) feature_parameter_uses: Vec<FeatureParameterUse>,
    pub(super) feature_block_dimensions: Vec<FeatureBlockDimensions>,
}

impl FeatureRecords {
    pub(super) fn visit_operation_records<'a>(
        &'a self,
        mut visit: impl FnMut(&'a str, &'static str, &'a str),
    ) {
        macro_rules! named_by {
            ($($field:ident)*) => {
                $(for record in &self.$field {
                    visit(record.operation_label.as_str(), stringify!($field), record.id.as_str());
                })*
            };
        }
        named_by!(
        feature_datum_csys_constructions
        feature_datum_csys_column_row_uses
        feature_datum_csys_payloads
        feature_datum_csys_payload_scalar_pairs
        feature_datum_csys_payload_fixed_pairs
        feature_datum_csys_payload_scalars
        feature_datum_csys_descriptors
        feature_datum_plane_headers
        feature_datum_plane_payloads
        feature_datum_plane_payload_scalar_pairs
        feature_datum_plane_descriptors
        feature_body_references
        feature_input_blocks
        feature_input_column_row_uses
        feature_input_column_targets
        feature_sketch_references
        feature_projected_curve_references
        feature_projected_curve_construction_payloads
        feature_projected_curve_construction_strings
        feature_fset_reference_graphs
        feature_fset_construction_payloads
        feature_delete_reference_fields
        feature_delete_construction_payloads
        feature_pattern_references
        feature_pattern_construction_payloads
        feature_pattern_counted_reference_lanes
        feature_pattern_construction_strings
        feature_pattern_construction_binary64_lanes
        feature_pattern_transform_lanes
        feature_multi_instance_output_lanes
        feature_identical_instance_output_lanes
        feature_point_construction_headers
        feature_point_construction_scalar_lanes
        feature_draft_construction_references
        feature_draft_construction_index_lanes
        feature_draft_construction_payloads
        feature_draft_construction_graph_payloads
        feature_draft_construction_binary64_lanes
        feature_draft_construction_binary32_lanes
        feature_draft_construction_graph_strings
        feature_draft_construction_identity_frames
        feature_draft_construction_terminal_lanes
        feature_surface_construction_references
        feature_surface_construction_payloads
        feature_surface_construction_scalar_pairs
        feature_surface_construction_strings
        feature_surface_construction_branches
        feature_sketch_named_point_block_uses
        feature_sketch_preceding_named_point_uses
        feature_sketch_point_uses
        feature_sketch_point_groups
        feature_sketch_construction_inputs
        feature_sketch_records
        feature_sketch_construction_payloads
        feature_sketch_payload_coordinate_pairs
        feature_sketch_payload_fixed_pairs
        feature_sketch_payload_mixed_pairs
        feature_sketch_payload_scalar_lanes
        feature_sketch_fixed_points
        feature_block_constructions
        feature_block_construction_payloads
        feature_block_dimensions
        feature_block_payload_points
        feature_block_payload_point_groups
        feature_extrude_profile_references
        feature_extrude_construction_profiles
        feature_extrude_32_constructions
        feature_extrude_payload_headers
        feature_extrude_payload_32_branches
        feature_operation_body_scalar_triples
        feature_operation_body_members
        feature_operation_body_11_continuations
        feature_operation_body_reference_lanes
        feature_simple_hole_templates
        feature_simple_hole_repeated_scalar_lanes
        feature_simple_hole_repeated_scalar_lane_block_references
        feature_hole_package_construction_group_lanes
        feature_hole_package_construction_group_uses
        feature_parameter_bindings
        feature_parameter_uses
        );
    }
}

pub(in crate::native) struct OmRecords {
    pub(super) assembly_placements: Vec<AssemblyPlacement>,
    pub(super) refused_assembly_placements: Vec<u64>,
    pub(super) assembly_children: AssemblyChildren,
    pub(super) om_record_areas: Vec<OmRecordArea>,
    pub(super) audit_trail_rows: Vec<OmAuditTrailRow>,
    pub(super) operation_state_journal_groups: Vec<OmOperationStateJournalGroup>,
    pub(super) operation_state_counters: Vec<OmOperationStateCounter>,
    pub(super) operation_state_groups: Vec<OmRollForwardStateTable>,
    pub(super) operation_state_messages: Vec<OmOperationStateMessage>,
    pub(super) operation_state_statuses: Vec<OmOperationStateStatus>,
    pub(super) operation_state_slot_lanes: Vec<OmOperationStateSlotLane>,
    pub(super) expression_declarations: Vec<ExpressionDeclaration>,
    pub(super) expressions: Vec<ParameterFormula>,
    pub(super) classes: Vec<ClassDefinition>,
    pub(super) fields: Vec<FieldDefinition>,
    pub(super) object_records: Vec<ObjectRecord>,
    pub(super) object_record_identity_bounded_sections: Vec<IdentityBoundedSection>,
    pub(super) rmfastload_object_id_tables: Vec<RmFastLoadObjectIdTable>,
    pub(super) rmfastload_object_ids: Vec<RmFastLoadObjectId>,
    pub(super) rmfastload_physical_storages: Vec<RmFastLoadStorage>,
    pub(super) data_blocks: Vec<DataBlock>,
    pub(super) data_block_control_forms: Vec<DataBlockControlForm>,
    pub(super) data_block_control_values: Vec<DataBlockControlValue>,
    pub(super) data_block_control_class_references: Vec<DataBlockControlClassReference>,
    pub(super) data_block_control_unproved_class_references: usize,
    pub(super) data_block_control_bounded_class_references: usize,
    pub(super) data_block_control_index_values: Vec<DataBlockControlIndexValue>,
    pub(super) data_block_control_references: Vec<DataBlockControlReference>,
    pub(super) data_block_control_handle_pairs: Vec<DataBlockControlHandlePair>,
    pub(super) data_block_references: Vec<DataBlockReference>,
    pub(super) data_block_counted_index_lanes: Vec<DataBlockCountedIndexLane>,
    pub(super) data_block_abr_reference_lanes: Vec<DataBlockAbrReferenceLane>,
    pub(super) data_block_index_rows: Vec<DataBlockIndexRow>,
    pub(super) data_block_linked_index_rows: Vec<DataBlockLinkedIndexRow>,
    pub(super) data_block_target_index_rows: Vec<DataBlockTargetIndexRow>,
    pub(super) rm_creation_display_data_relations: Vec<RmCreationDisplayDataRelation>,
    pub(super) part_color_tables: Vec<PartColorTable>,
    pub(super) part_color_definitions: Vec<PartColorDefinition>,
    pub(super) rm_display_color_assignments: Vec<RmDisplayColorAssignment>,
    pub(super) data_block_column_index_tables: Vec<DataBlockColumnIndexTable>,
    pub(super) store_headers: Vec<StoreHeader>,
    pub(super) string_values: Vec<StringValue>,
    pub(super) object_uuid_values: Vec<ObjectUuidValue>,
    pub(super) object_references: Vec<ObjectReference>,
    pub(super) object_record_handle_pairs: Vec<ObjectRecordHandlePair>,
    pub(super) configurations: Vec<Configuration>,
    pub(super) arrangements_refusal: Option<&'static str>,
    pub(super) part_attributes: Vec<PartAttribute>,
    pub(super) part_attributes_refusal: Option<&'static str>,
    pub(super) part_attributes_assumptions: Vec<&'static str>,
    pub(super) part_attributes_skipped: Vec<String>,
    pub(super) configuration_attribute_uses: Vec<ConfigurationAttributeUse>,
    pub(super) external_references: Vec<ExternalReference>,
    pub(super) external_reference_records: Vec<ExternalReferenceRecord>,
    pub(super) external_reference_indexed_records: Vec<ExternalReferenceIndexedRecord>,
    pub(super) external_reference_empty_records: Vec<ExternalReferenceEmptyRecord>,
    pub(super) external_reference_tail_reference_pairs: Vec<ExternalReferenceTailReferencePair>,
    pub(super) external_reference_record_string_uses: Vec<ExternalReferenceRecordStringUse>,
    pub(super) external_reference_record_children: Vec<ExternalReferenceRecordChild>,
    pub(super) material_texture_assets: Vec<MaterialTextureAsset>,
    pub(super) material_texture_catalog_entries: Vec<MaterialTextureCatalogEntry>,
    pub(super) material_texture_catalog_refusal: Option<&'static str>,
    pub(super) persistent_handles: Vec<PersistentHandle>,
    pub(super) unresolved_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

pub(crate) struct NativeModel {
    pub(super) display_jt: DisplayJtRecords,
    pub(super) parasolid: ParasolidRecords,
    pub(crate) main_lines: super::main_line::MainLines,
    pub(crate) segments: SegmentRecords,
    pub(super) structure: StructureRecords,
    pub(super) toggle: ToggleRecords,
    pub(super) features: FeatureRecords,
    pub(super) om: OmRecords,
}

pub(crate) struct SegmentLineage {
    pub(crate) bindings: Vec<SegmentBodyBinding>,
    labels: Vec<FeatureOperationLabel>,
    references: Vec<FeatureBodyReference>,
    data_blocks: Vec<DataBlock>,
    inputs: Vec<FeatureInputBlock>,
    body_data_block_uses: Vec<FeatureBodyDataBlockUse>,
    data_block_object_frames: Vec<DataBlockObjectFrame>,
    body_segment_uses: Vec<FeatureBodySegmentUse>,
    body_reference_occurrences: Vec<FeatureBodyReference>,
    members: Vec<FeatureOperationBodyMember>,
    operands: Vec<FeatureOperationBodyOperand>,
    booleans: Vec<FeatureBooleanOperation>,
    pub(crate) statuses: Vec<SegmentBodyLineageStatus>,
}

pub(crate) fn extract_segment_lineage(
    ctx: &DecodeContext<'_>,
    container: &Container,
    streams: &[Stream],
) -> Result<SegmentLineage, CodecError> {
    let bindings = segment_body_bindings(ctx, container, streams)?;
    let labels = feature_operation_labels(container)?;
    let references = feature_body_references(container)?;
    let blocks = data_blocks(container)?;
    let inputs = feature_input_blocks(container)?;
    let body_data_block_uses = feature_body_data_block_uses(&references, &inputs, &blocks);
    let data_block_object_frames = data_block_object_frames(ctx, container)?;
    let body_segment_uses = feature_body_segment_uses(
        &references,
        &body_data_block_uses,
        &inputs,
        &blocks,
        &bindings,
        &data_block_object_frames,
    );
    let body_reference_occurrences = feature_body_reference_occurrences(container)?;
    let members = feature_operation_body_members(container)?;
    let operands = feature_operation_body_operands(
        &members,
        &body_reference_occurrences,
        &OperationStores::new(&inputs, &blocks),
        &blocks,
        &bindings,
    );
    let booleans = feature_boolean_operations(container)?;
    let statuses = segment_body_lineage_statuses(&crate::native::segments::BodyLineageInputs {
        labels: &labels,
        references: &references,
        data_block_uses: &body_data_block_uses,
        segment_uses: &body_segment_uses,
        data_blocks: &blocks,
        booleans: &booleans,
        operands: &operands,
        bindings: &bindings,
        inputs: &inputs,
    })
    .unwrap_or_default();
    Ok(SegmentLineage {
        bindings,
        labels,
        references,
        data_blocks: blocks,
        inputs,
        body_data_block_uses,
        data_block_object_frames,
        body_segment_uses,
        body_reference_occurrences,
        members,
        operands,
        booleans,
        statuses,
    })
}

pub(crate) fn terminal_feature_body_ids(
    emitted: &BTreeSet<BodyId>,
    bindings: &[SegmentBodyBinding],
    statuses: &[SegmentBodyLineageStatus],
) -> Option<BTreeSet<BodyId>> {
    let mut statuses_by_binding = BTreeMap::new();
    for status in statuses {
        if statuses_by_binding
            .insert(status.segment_body_binding.as_str(), status)
            .is_some()
        {
            return None;
        }
    }
    let mut mapped = BTreeSet::new();
    let mut selected = BTreeSet::new();
    for binding in bindings {
        let status = statuses_by_binding.remove(binding.id.as_str())?;
        for body in emitted.iter().filter(|body| {
            crate::parasolid::body_stream_index(body)
                == Some(cadmpeg_core::decode::index_from_u32(binding.stream_ordinal))
        }) {
            mapped.insert(body);
            if status.terminal && !selected.contains(body) {
                let body_id = body.clone();
                selected.insert(body_id);
            }
        }
    }
    (statuses_by_binding.is_empty() && mapped.len() == emitted.len() && !selected.is_empty())
        .then_some(selected)
}

impl NativeModel {
    pub(crate) fn extract(
        ctx: &DecodeContext<'_>,
        container: &Container,
        streams: &[Stream],
        parsed: &mut ParsedStreams,
        precomputed_lineage: Option<SegmentLineage>,
    ) -> Result<Self, cadmpeg_core::CodecError> {
        let SegmentLineage {
            bindings: segment_body_bindings,
            labels: feature_operation_labels,
            references: feature_body_references,
            data_blocks,
            inputs: feature_input_blocks,
            body_data_block_uses: feature_body_data_block_uses,
            data_block_object_frames,
            body_segment_uses: feature_body_segment_uses,
            body_reference_occurrences: feature_body_reference_occurrences,
            members: feature_operation_body_members,
            operands: feature_operation_body_operands,
            booleans: feature_boolean_operations,
            statuses: segment_body_lineage_statuses,
        } = match precomputed_lineage {
            Some(lineage) => lineage,
            None => extract_segment_lineage(ctx, container, streams)?,
        };
        let operation_stores = OperationStores::new(&feature_input_blocks, &data_blocks);
        let segment_index_rows = segment_index_rows(ctx, container)?;
        let om_index = super::om::OmLinkIndex::new(container)?;
        let segment_stream_links = segment_stream_links(ctx, container, streams)?;
        let mut linked_deltas = BTreeSet::new();
        for link in segment_stream_links
            .iter()
            .filter(|link| link.stream_kind == crate::parasolid::StreamKind::Deltas)
        {
            let ordinal = usize::try_from(link.stream_ordinal).map_err(|_| {
                CodecError::malformed("NX linked delta stream ordinal exceeds usize")
            })?;
            linked_deltas.insert(ordinal);
        }
        let pairing_streams = crate::parasolid::xt_streams(streams);
        let delta_pairs = pair_stream_indices(
            &pairing_streams,
            (container.segment_stream_wrappers().next().is_some()).then_some(&linked_deltas),
        );
        let main_lines = super::main_line::MainLines::read(streams, parsed, &delta_pairs)?;
        let deltas_events = parasolid_deltas_events_from_records(streams, parsed.take_deltas())?;
        let (parasolid_group_records, mut parasolid_group_members, broken_group_chains) =
            parasolid_groups_with_parsed(streams, Some(parsed), &delta_pairs, &deltas_events)?;
        resolve_group_members(&mut parasolid_group_members, parsed);
        let parasolid_blend_surface_records =
            per_parasolid_stream::<ParasolidBlendSurfaceRecord>(parsed)?;
        let parasolid_blend_bound_records = parasolid_blend_bound_records(streams)?;
        let parasolid_offset_surface_records =
            per_parasolid_stream::<ParasolidOffsetSurfaceRecord>(parsed)?;
        let parasolid_trimmed_curve_records =
            per_parasolid_stream::<ParasolidTrimmedCurveRecord>(parsed)?;
        let parasolid_surface_curve_records =
            per_parasolid_stream::<ParasolidSurfaceCurveRecord>(parsed)?;
        let parasolid_intersection_records =
            per_parasolid_stream::<ParasolidIntersectionRecord>(parsed)?;
        let parasolid_term_use_records = parasolid_term_use_records(streams, parsed)?;
        let parasolid_support_uv_records = parasolid_support_uv_records(streams)?;
        let parasolid_chart_records = parasolid_chart_records(streams)?;
        let attribute_facts = parasolid_attribute_facts(streams, parsed)?;
        let parasolid_attribute_definitions = parasolid_attribute_definitions(&attribute_facts)?;
        let parasolid_entity_51_records = parasolid_entity_51_records(streams, parsed)?;
        let value_records = parasolid_entity_value_records_with_parsed(streams, Some(parsed))?;
        let parasolid_field_names_records = parasolid_field_names_records(streams, parsed)?;
        let parasolid_attribute_field_names = parasolid_attribute_field_names(
            &attribute_facts,
            &parasolid_attribute_definitions,
            &parasolid_field_names_records,
            &value_records.strings,
            &value_records.unicode,
        )?;
        let (
            parasolid_entity_51_numeric_uses,
            parasolid_entity_51_string_uses,
            parasolid_entity_51_structured_uses,
        ) = parasolid_entity_51_value_uses(&parasolid_entity_51_records, &value_records);
        let parasolid_entity_52_integer_records = value_records.integers;
        let parasolid_entity_53_double_records = value_records.doubles;
        let parasolid_entity_54_string_records = value_records.strings;
        let parasolid_entity_vector_records = value_records.vectors;
        let parasolid_entity_57_axis_records = value_records.axes;
        let parasolid_entity_58_tag_records = value_records.tags;
        let parasolid_entity_62_unicode_records = value_records.unicode;
        let parasolid_attribute_class_uses = parasolid_attribute_class_uses(
            &parasolid_entity_51_records,
            &parasolid_attribute_definitions,
        );
        let parasolid_attribute_field_uses = parasolid_attribute_field_uses(
            &parasolid_attribute_class_uses,
            &parasolid_attribute_definitions,
            &parasolid_entity_51_numeric_uses,
            &parasolid_entity_51_string_uses,
            &parasolid_entity_51_structured_uses,
        );
        let parasolid_topology_attribute_list_references =
            parasolid_topology_attribute_list_references(parsed, &parasolid_entity_51_records)?;
        let parasolid_topology_attribute_class_uses = parasolid_topology_attribute_class_uses(
            &parasolid_topology_attribute_list_references,
            &parasolid_entity_51_records,
            &parasolid_attribute_class_uses,
        );
        let om_record_areas = om_record_areas(&om_index)?;
        let audit_trail_rows = audit_trail_rows(&om_index);
        let operation_state_journal_groups = operation_state_journal_groups(&om_index);
        let operation_state_counters = operation_state_counters(&om_index);
        let operation_state_groups = operation_state_groups(ctx, &om_index)?;
        let operation_state_messages = operation_state_messages(ctx, &om_index)?;
        let (operation_state_statuses, operation_state_slot_lanes) =
            operation_state_status_rows(ctx, &om_index)?;
        let segment_om_links = om_index.into_links();

        let feature_operation_records = feature_operation_records(container)?;
        let feature_unlabeled_operation_records =
            feature_unlabeled_operation_records(ctx, container)?;
        let feature_unlabeled_operation_body_writes =
            feature_unlabeled_operation_body_writes(ctx, container)?;
        let feature_operation_body_writes = feature_operation_body_writes(ctx, container)?;
        let feature_operation_body_image_segment_uses = feature_operation_body_image_segment_uses(
            &feature_operation_body_writes,
            &segment_body_bindings,
        );
        let feature_operation_body_identity_segment_uses =
            feature_operation_body_identity_segment_uses(
                &feature_operation_body_writes,
                &segment_body_bindings,
            );
        let feature_operation_body_partition_uses = feature_operation_body_partition_uses(
            &feature_operation_body_writes,
            &feature_operation_body_image_segment_uses,
            &segment_body_bindings,
            streams,
            &parasolid_group_records,
            &parasolid_group_members,
        );
        let feature_body_write_group_partition_uses = feature_body_write_group_partition_uses(
            &feature_operation_body_writes,
            &feature_unlabeled_operation_body_writes,
            &parasolid_group_records,
            &parasolid_group_members,
        );
        let feature_operation_tagged_references = feature_operation_object_references(
            container,
            crate::om::direct_reference::ReferenceFieldKind::Tagged17,
        )?;
        let feature_operation_data_block_references = feature_operation_object_references(
            container,
            crate::om::direct_reference::ReferenceFieldKind::DataBlock03,
        )?;
        let feature_operation_common_frames = feature_operation_common_frames(container)?;
        let feature_operation_terminal_frames =
            feature_operation_terminal_frames(container, &feature_operation_common_frames)?;
        let feature_operation_state_journal_uses = feature_operation_state_journal_uses(
            &feature_operation_labels,
            &feature_operation_records,
            &feature_operation_saves(container)?,
            &operation_state_journal_groups,
        );
        let feature_payload_strings = feature_payload_strings(container)?;
        let feature_symbolic_threads = feature_symbolic_threads(container)?;
        let feature_threaded_hole_templates = feature_threaded_hole_templates(
            &feature_operation_labels,
            &feature_operation_records,
            &feature_payload_strings,
        );
        let feature_simple_hole_templates = feature_simple_hole_templates(
            &feature_operation_labels,
            &feature_operation_records,
            &feature_payload_strings,
        );
        let feature_simple_hole_repeated_scalar_lanes =
            feature_simple_hole_repeated_scalar_lanes(container)?;
        let feature_simple_hole_repeated_scalar_lane_block_references =
            feature_simple_hole_repeated_scalar_lane_block_references(
                container,
                &operation_stores,
                &data_blocks,
            )?;
        let feature_simple_hole_construction_groups = feature_simple_hole_construction_groups(
            &feature_operation_labels,
            &feature_simple_hole_repeated_scalar_lanes,
            &feature_simple_hole_repeated_scalar_lane_block_references,
        )?;
        let feature_hole_package_construction_group_lanes =
            feature_hole_package_construction_group_lanes(container)?;
        let feature_hole_package_construction_group_uses =
            feature_hole_package_construction_group_uses(
                &feature_hole_package_construction_group_lanes,
                &feature_simple_hole_construction_groups,
            );
        let feature_input_block_identity_groups =
            feature_input_block_identity_groups(&feature_input_blocks);
        let mut display_jt_unread = DisplayJtUnreadReasons::default();
        let display_jt_indices = display_jt_indices(ctx, container, &mut display_jt_unread)?;
        let display_jt_documents =
            display_jt_documents(ctx, container, &display_jt_indices, &mut display_jt_unread)?;
        let mut jt_inflations = super::display_jt::DisplayJtInflations::default();
        let display_jt_segments = display_jt_segments(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_shape_lod_elements = display_jt_shape_lod_elements(
            ctx,
            container,
            &display_jt_segments,
            &mut display_jt_unread,
        )?;
        let display_jt_tri_strip_lod_headers = display_jt_tri_strip_lod_headers(
            ctx,
            container,
            &display_jt_shape_lod_elements,
            &mut display_jt_unread,
        )?;
        let jt_work_bound = ArithmeticWorkBound::default();
        let display_jt_initial_face_degree_symbols = display_jt_initial_face_degree_symbols(
            ctx,
            &jt_work_bound,
            container,
            &display_jt_shape_lod_elements,
            &mut display_jt_unread,
        )?;
        let DisplayJtTopologyArrays {
            sequences: display_jt_topology_packet_sequences,
            vertex_headers: display_jt_vertex_records_headers,
            coordinate_headers: display_jt_coordinate_array_headers,
        } = display_jt_topology_packet_sequences(
            ctx,
            &jt_work_bound,
            container,
            &display_jt_shape_lod_elements,
            &display_jt_initial_face_degree_symbols,
            &mut display_jt_unread,
        )?;
        let display_jt_vertex_coordinates = display_jt_vertex_coordinates(
            ctx,
            &jt_work_bound,
            container,
            &display_jt_coordinate_array_headers,
            &mut display_jt_unread,
        )?;
        let display_jt_vertex_normals = display_jt_vertex_normals(
            ctx,
            &jt_work_bound,
            container,
            &display_jt_vertex_records_headers,
            &display_jt_coordinate_array_headers,
            &display_jt_vertex_coordinates,
            &mut display_jt_unread,
        )?;
        let display_jt_vertex_colors = display_jt_vertex_colors(
            ctx,
            &jt_work_bound,
            container,
            &display_jt_vertex_records_headers,
            &display_jt_coordinate_array_headers,
            &display_jt_vertex_coordinates,
            (&display_jt_vertex_normals, &mut display_jt_unread),
        )?;
        let display_jt_vertex_texture_coordinates = display_jt_vertex_texture_coordinates(
            ctx,
            &jt_work_bound,
            DisplayJtTextureCoordinateInputs {
                container,
                vertex_headers: &display_jt_vertex_records_headers,
                coordinate_headers: &display_jt_coordinate_array_headers,
                coordinates: &display_jt_vertex_coordinates,
                normals: &display_jt_vertex_normals,
                colors: &display_jt_vertex_colors,
            },
            &mut display_jt_unread,
        )?;
        let display_jt_vertex_flags = display_jt_vertex_flags(
            ctx,
            &jt_work_bound,
            DisplayJtVertexFlagInputs {
                container,
                vertex_headers: &display_jt_vertex_records_headers,
                coordinate_headers: &display_jt_coordinate_array_headers,
                coordinates: &display_jt_vertex_coordinates,
                normals: &display_jt_vertex_normals,
                colors: &display_jt_vertex_colors,
                texture_coordinates: &display_jt_vertex_texture_coordinates,
            },
            &mut display_jt_unread,
        )?;
        let display_jt_polygon_meshes = display_jt_polygon_meshes(
            ctx,
            &display_jt_topology_packet_sequences,
            &display_jt_coordinate_array_headers,
            &mut display_jt_unread,
        )?;
        let (display_jt_compressed_elements, display_jt_compressed_element_sequences) =
            display_jt_compressed_element_sequences(
                &mut jt_inflations,
                ctx,
                container,
                &display_jt_segments,
                &mut display_jt_unread,
            )?;
        let display_jt_string_property_atoms = display_jt_string_property_atoms(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &mut display_jt_unread,
        )?;
        let display_jt_shape_lod_bindings = display_jt_shape_lod_bindings(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &mut display_jt_unread,
        )?;
        let display_jt_base_node_data = display_jt_base_node_data(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_group_node_data = display_jt_group_node_data(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_instance_nodes = display_jt_instance_nodes(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_geometric_transform_attributes = display_jt_geometric_transform_attributes(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_material_attributes = display_jt_material_attributes(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_partition_nodes = display_jt_partition_nodes(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_range_lod_nodes = display_jt_range_lod_nodes(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        let display_jt_tri_strip_shape_nodes = display_jt_tri_strip_shape_nodes(
            &mut jt_inflations,
            ctx,
            container,
            &display_jt_segments,
            &display_jt_documents,
            &mut display_jt_unread,
        )?;
        drop(jt_inflations);
        let feature_datum_csys_constructions =
            feature_datum_csys_constructions(container, &operation_stores)?;
        let feature_datum_csys_payloads =
            feature_datum_csys_payloads(container, &feature_datum_csys_constructions)?;
        let feature_datum_csys_payload_scalar_pairs =
            feature_datum_csys_payload_scalar_pairs(container, &feature_datum_csys_payloads)?;
        let feature_datum_csys_payload_fixed_pairs =
            feature_datum_csys_payload_fixed_pairs(container, &feature_datum_csys_payloads)?;
        let feature_datum_csys_payload_scalars =
            feature_datum_csys_payload_scalars(container, &feature_datum_csys_payloads)?;
        let feature_datum_csys_descriptors =
            feature_datum_csys_descriptors(container, &feature_datum_csys_constructions)?;
        let feature_datum_plane_headers =
            feature_datum_plane_headers(ctx, container, &operation_stores)?;
        let feature_datum_plane_block_uses =
            feature_datum_plane_block_uses(&feature_datum_plane_headers, &feature_input_blocks)?;
        let feature_datum_plane_payloads =
            feature_datum_plane_payloads(container, &feature_datum_plane_headers)?;
        let feature_datum_plane_payload_scalar_pairs =
            feature_datum_plane_payload_scalar_pairs(container, &feature_datum_plane_payloads)?;
        let feature_datum_plane_descriptors =
            feature_datum_plane_descriptors(container, &feature_datum_plane_headers)?;
        let feature_datum_plane_csys_identity_uses = feature_datum_plane_csys_identity_uses(
            &feature_datum_plane_descriptors,
            &feature_datum_csys_descriptors,
        )?;
        let feature_datum_csys_block_uses =
            feature_datum_csys_block_uses(&feature_datum_csys_constructions, &feature_input_blocks);
        let feature_sketch_references = feature_sketch_references(container)?;
        let feature_projected_curve_references = feature_projected_curve_references(container)?;
        let feature_projected_curve_construction_payloads =
            feature_projected_curve_construction_payloads(
                container,
                &feature_operation_labels,
                &feature_projected_curve_references,
            )?;
        let feature_projected_curve_construction_strings =
            feature_projected_curve_construction_strings(
                container,
                &feature_projected_curve_construction_payloads,
            )?;
        let feature_fset_reference_graphs = feature_fset_reference_graphs(container)?;
        let feature_fset_index_lanes = feature_fset_index_lanes(container)?;
        let feature_fset_construction_payloads =
            feature_fset_construction_payloads(container, &feature_fset_reference_graphs)?;
        let feature_delete_reference_fields = feature_delete_reference_fields(container)?;
        let feature_delete_construction_payloads =
            feature_delete_construction_payloads(container, &feature_delete_reference_fields)?;
        let feature_pattern_references = feature_pattern_references(container)?;
        let feature_pattern_counted_reference_lanes =
            feature_pattern_counted_reference_lanes(container)?;
        let feature_pattern_construction_payloads = feature_pattern_construction_payloads(
            container,
            &feature_operation_labels,
            &feature_pattern_references,
        )?;
        let feature_pattern_construction_strings = feature_pattern_construction_strings(
            container,
            &feature_pattern_construction_payloads,
        )?;
        let feature_pattern_construction_binary64_lanes =
            feature_pattern_construction_binary64_lanes(
                container,
                &feature_pattern_construction_payloads,
            )?;
        let feature_pattern_transform_lanes = feature_pattern_transform_lanes(container)?;
        let feature_multi_instance_output_lanes = feature_multi_instance_output_lanes(container)?;
        let feature_identical_instance_output_lanes =
            feature_identical_instance_output_lanes(container)?;
        let feature_point_construction_headers = feature_point_construction_headers(container)?;
        let feature_point_construction_scalar_lanes =
            feature_point_construction_scalar_lanes(container, &feature_point_construction_headers);
        let feature_draft_construction_references =
            feature_draft_construction_references(container)?;
        let feature_draft_construction_index_lanes =
            feature_draft_construction_index_lanes(container)?;
        let feature_draft_construction_payloads = feature_draft_construction_payloads(
            container,
            &feature_draft_construction_index_lanes,
        )?;
        let feature_draft_construction_graph_payloads = feature_draft_construction_graph_payloads(
            container,
            &feature_draft_construction_index_lanes,
            &feature_draft_construction_references,
        )?;
        let feature_draft_construction_binary64_lanes = feature_draft_construction_binary64_lanes(
            container,
            &feature_draft_construction_graph_payloads,
        )?;
        let feature_draft_construction_binary32_lanes = feature_draft_construction_binary32_lanes(
            container,
            &feature_draft_construction_graph_payloads,
        )?;
        let feature_draft_construction_graph_strings = feature_draft_construction_graph_strings(
            container,
            &feature_draft_construction_graph_payloads,
        )?;
        let feature_draft_construction_identity_frames =
            feature_draft_construction_identity_frames(
                container,
                &feature_draft_construction_payloads,
            )?;
        let feature_draft_construction_terminal_lanes =
            feature_draft_construction_terminal_lanes(container)?;
        let feature_enlarge_construction_envelopes =
            feature_enlarge_construction_envelopes(container)?;
        let feature_extract_face_construction_envelopes =
            feature_extract_face_construction_envelopes(container)?;
        let feature_surface_construction_references =
            feature_surface_construction_references(container)?;
        let feature_studio_post_branch_references =
            feature_studio_post_branch_references(ctx, container)?;
        let feature_surface_construction_branches =
            feature_surface_construction_branches(ctx, container)?;
        let (feature_surface_construction_payloads, feature_surface_conflicting_labels) =
            feature_surface_construction_payloads(
                ctx,
                container,
                &feature_surface_construction_references,
                &feature_operation_labels,
                &feature_surface_construction_branches,
                &feature_studio_post_branch_references,
            )?;
        let feature_surface_construction_scalar_pairs = feature_surface_construction_scalar_pairs(
            container,
            &feature_surface_construction_payloads,
        )?;
        let feature_surface_construction_strings = feature_surface_construction_strings(
            container,
            &feature_surface_construction_payloads,
        )?;
        let feature_delete_stand_ins = feature_delete_stand_ins(container)?;
        let feature_skin_parameter_classes = feature_skin_parameter_classes(container)?;
        let feature_swp104_leading_branches = feature_swp104_leading_branches(container)?;
        let feature_swp104_parameter_classes = feature_swp104_parameter_classes(container)?;
        let feature_thru_curve_construction_branch_groups =
            feature_thru_curve_construction_branch_groups(container)?;
        let feature_thru_curve_construction_envelopes =
            feature_thru_curve_construction_envelopes(container)?;
        let feature_extrude_profile_references = feature_extrude_profile_references(container)?;
        let feature_extrude_payload_headers = feature_extrude_payload_headers(container)?;
        let feature_operation_body_scalar_triples =
            feature_operation_body_scalar_triples(container)?;
        let feature_operation_body_11_continuations =
            feature_operation_body_11_continuations(container)?;
        let feature_operation_body_reference_lanes =
            feature_operation_body_reference_lanes(container)?;
        let feature_extrude_construction_profiles =
            feature_extrude_construction_profiles(&feature_extrude_profile_references);
        let feature_construction_named_targets = feature_construction_named_targets(
            ctx,
            container,
            &feature_pattern_construction_payloads,
            &feature_extrude_construction_profiles,
        )?;
        let feature_extrude_payload_32_branches = feature_extrude_payload_32_branches(container)?;
        let feature_extrude_32_constructions = feature_extrude_32_constructions(
            &feature_extrude_profile_references,
            &feature_extrude_payload_32_branches,
        )?;
        let feature_block_construction_references =
            feature_block_construction_references(container)?;
        let feature_block_constructions =
            feature_block_constructions(&feature_block_construction_references);
        let feature_block_construction_payloads =
            feature_block_construction_payloads(container, &feature_block_constructions)?;
        let feature_block_payload_scalars =
            feature_block_payload_scalars(container, &feature_block_construction_payloads)?;
        let feature_block_payload_names =
            feature_block_payload_names(container, &feature_block_construction_payloads)?;
        let feature_block_payload_named_records = feature_block_payload_named_records(
            &feature_block_construction_payloads,
            &feature_block_payload_names,
            &feature_block_payload_scalars,
        );
        let feature_block_payload_points = feature_block_payload_points(
            &feature_block_payload_named_records,
            &feature_block_payload_names,
            &feature_block_payload_scalars,
        );
        let feature_block_payload_point_groups =
            feature_block_payload_point_groups(&feature_block_payload_points);
        let feature_sketch_records = feature_sketch_records(
            &feature_operation_labels,
            &feature_operation_records,
            &feature_input_blocks,
            &feature_sketch_references,
        );
        let feature_sketch_construction_inputs =
            feature_sketch_construction_inputs(&feature_sketch_records, &feature_sketch_references);
        let feature_sketch_construction_payloads =
            feature_sketch_construction_payloads(container, &feature_sketch_construction_inputs)?;
        let feature_sketch_payload_coordinate_pairs = feature_sketch_payload_coordinate_pairs(
            container,
            &feature_sketch_construction_payloads,
        )?;
        let feature_sketch_payload_fixed_pairs =
            feature_sketch_payload_fixed_pairs(container, &feature_sketch_construction_payloads)?;
        let feature_sketch_payload_mixed_pairs =
            feature_sketch_payload_mixed_pairs(container, &feature_sketch_construction_payloads)?;
        let feature_sketch_payload_scalars =
            feature_sketch_payload_scalars(container, &feature_sketch_construction_inputs)?;
        let feature_sketch_payload_scalar_lanes =
            feature_sketch_payload_scalar_lanes(container, &feature_sketch_construction_payloads)?;
        let feature_sketch_payload_names =
            feature_sketch_payload_names(container, &feature_sketch_construction_inputs)?;
        let feature_sketch_payload_named_records = feature_sketch_payload_named_records(
            &feature_sketch_construction_payloads,
            &feature_sketch_payload_names,
            &feature_sketch_payload_scalars,
            &feature_sketch_payload_fixed_pairs,
            &feature_sketch_payload_mixed_pairs,
        );
        let feature_sketch_fixed_points = feature_sketch_fixed_points(
            &feature_sketch_payload_named_records,
            &feature_sketch_payload_names,
            &feature_sketch_payload_fixed_pairs,
        );
        let feature_sketch_points = feature_sketch_points(
            &feature_sketch_payload_named_records,
            &feature_sketch_payload_names,
            &feature_sketch_payload_scalars,
        );
        let feature_sketch_point_groups = feature_sketch_point_groups(&feature_sketch_points);
        let offset_store_named_points = offset_store_named_points(container)?;
        let feature_sketch_named_point_block_uses = feature_sketch_named_point_block_uses(
            &feature_sketch_references,
            &offset_store_named_points,
        )?;
        let feature_sketch_preceding_named_point_uses = feature_sketch_preceding_named_point_uses(
            &feature_sketch_references,
            &offset_store_named_points,
        );
        let feature_sketch_point_uses = feature_sketch_point_uses(
            &feature_sketch_point_groups,
            &offset_store_named_points,
            &feature_sketch_named_point_block_uses,
        );
        let feature_sketch_datum_csys_dependencies = feature_sketch_datum_csys_dependencies(
            &feature_operation_labels,
            &offset_store_named_points,
            &feature_sketch_point_uses,
            &feature_datum_csys_constructions,
            &feature_datum_csys_payload_scalars,
        )?;
        let mut unresolved_losses = Vec::new();
        let expression_declarations = expression_declarations(container)?;
        let expressions = expressions(container, &expression_declarations, &mut unresolved_losses)?;
        let classes = class_definitions(container)?;
        let rmfastload_physical_storages =
            super::rmfastload_storage::collect(ctx, container, &classes)?;
        let fields = field_definitions(container)?;
        let (object_records, object_record_identity_bounded_sections) =
            object_records(container, super::om::MAX_STABLE_GRAPH_WORK)?;
        let (rmfastload_object_id_tables, rmfastload_object_ids) =
            match rmfastload_object_id_table(ctx, container)? {
                Some((table, object_ids)) => (vec![table], object_ids),
                None => (Vec::new(), Vec::new()),
            };
        let super::om::DataBlockControls {
            forms: data_block_control_forms,
            values: data_block_control_values,
            class_references: data_block_control_class_references,
            unproved_class_references: data_block_control_unproved_class_references,
            bounded_class_references: data_block_control_bounded_class_references,
            index_values: data_block_control_index_values,
            references: data_block_control_references,
        } = data_block_controls(ctx, container)?;
        let data_block_control_handle_pairs =
            data_block_control_handle_pairs(ctx, &data_block_control_references)?;
        let data_block_references =
            data_block_references(container, &object_records, &expression_declarations)?;
        let data_block_counted_index_lanes = data_block_counted_index_lanes(container)?;
        let data_block_abr_reference_lanes = data_block_abr_reference_lanes(container)?;
        let data_block_index_rows = data_block_index_rows(container)?;
        let data_block_linked_index_rows = data_block_linked_index_rows(container)?;
        let data_block_target_index_rows = data_block_target_index_rows(container)?;
        let rm_creation_display_data_relations =
            rm_creation_display_data_relations(container, &rmfastload_object_ids)?;
        let (part_color_tables, part_color_definitions) = part_color_tables(container)?;
        let rm_display_color_assignments = rm_display_color_assignments(
            container,
            &part_color_definitions,
            &rmfastload_object_ids,
            &mut unresolved_losses,
        )?;
        let data_block_column_index_tables = data_block_column_index_tables(
            &data_block_linked_index_rows,
            &data_block_target_index_rows,
        );
        let feature_datum_csys_column_row_uses = feature_datum_csys_column_row_uses(
            &feature_datum_csys_constructions,
            &data_block_index_rows,
            &data_block_linked_index_rows,
            &data_block_target_index_rows,
            &data_block_column_index_tables,
        );
        let feature_input_column_row_uses = feature_input_column_row_uses(
            &feature_input_blocks,
            &data_block_index_rows,
            &data_block_linked_index_rows,
            &data_block_target_index_rows,
            &data_block_column_index_tables,
        );
        let feature_input_column_targets = feature_input_column_targets(
            &feature_input_blocks,
            &feature_input_column_row_uses,
            &data_block_linked_index_rows,
            &data_block_target_index_rows,
        );
        let feature_parameter_bindings =
            feature_parameter_bindings(&feature_input_blocks, &data_block_references, &expressions);
        let feature_parameter_uses = feature_parameter_uses(&feature_parameter_bindings);
        let feature_block_dimensions = feature_block_dimensions(
            &feature_block_constructions,
            &feature_parameter_bindings,
            &expression_declarations,
            &expressions,
        );
        let store_headers = store_headers(container)?;
        let string_values = string_values(container)?;
        let object_uuid_values = object_uuid_values(container)?;
        let object_references = object_references(container)?;
        let object_record_handle_pairs = object_record_handle_pairs(&object_references);
        let (configurations, arrangements_refusal) = match configurations(ctx, container)? {
            Ok(configurations) => (configurations, None),
            Err(refusal) => (Vec::new(), Some(refusal)),
        };
        let (
            part_attributes,
            part_attributes_refusal,
            part_attributes_assumptions,
            part_attributes_skipped,
        ) = match part_attributes(ctx, container)? {
            Ok(parsed) => (parsed.attributes, None, parsed.assumptions, parsed.skipped),
            Err(refusal) => (Vec::new(), Some(refusal), Vec::new(), Vec::new()),
        };
        let configuration_attribute_uses =
            configuration_attribute_uses(&configurations, &part_attributes);
        let external_references = external_references(container)?;
        let external_reference_records = external_reference_records(container)?;
        let external_reference_indexed_records = external_reference_indexed_records(
            container,
            &external_reference_records,
            &mut unresolved_losses,
        );
        let external_reference_empty_records = external_reference_empty_records(
            container,
            &external_reference_indexed_records,
            &mut unresolved_losses,
        );
        let external_reference_tail_reference_pairs = external_reference_tail_reference_pairs(
            container,
            &external_reference_records,
            &mut unresolved_losses,
        )?;
        let external_reference_record_string_uses = external_reference_record_string_uses(
            &external_reference_records,
            &external_references,
        )?;
        let external_reference_record_children = external_reference_record_children(
            &external_reference_records,
            &external_references,
            &external_reference_record_string_uses,
        );
        let material_texture_assets = material_texture_assets(container)?;
        let (material_texture_catalog_entries, material_texture_catalog_refusal) =
            match material_texture_catalog_entries(ctx, container, &material_texture_assets)? {
                Ok(entries) => (entries, None),
                Err(refusal) => (Vec::new(), Some(refusal)),
            };
        let persistent_handles = persistent_handles(
            &object_references,
            &data_block_control_references,
            &external_reference_records,
            &external_reference_tail_reference_pairs,
        )?;
        let (
            fast_load_component_prototypes,
            fast_load_component_uuids,
            fast_load_component_occurrences,
            fast_load_roster_loss,
        ) = fast_load_component_roster(container)?;
        let fast_load_component_object_groups = fast_load_component_object_groups(
            &fast_load_component_uuids,
            fast_load_component_occurrences.as_slice(),
            &object_uuid_values,
        )?;
        let (saved_toggle_streams, saved_toggle_entries) = saved_toggle_records(container);
        let (mut assembly_placements, refused_assembly_placements) =
            assembly_placements(container)?;
        super::assembly_placement::bind_object_records(&mut assembly_placements, &object_records);
        let assembly_children = if assembly_placements.is_empty() {
            AssemblyChildren::default()
        } else {
            assembly_children(container)
        };
        let ParasolidDeltasEvents {
            transmit_headers: deltas_transmit_headers,
            records: deltas_records,
            instances: deltas_instances,
            partition_prefixes: deltas_partition_prefixes,
            schemas: deltas_schemas,
            residual_spans: deltas_residual_spans,
            metadata: deltas_metadata,
        } = deltas_events;
        Ok(NativeModel {
            display_jt: DisplayJtRecords {
                graph: DisplayJtGraph::from_wire(DisplayJtGraphWire {
                    documents: display_jt_documents,
                    segments: display_jt_segments,
                    shape_lod_elements: display_jt_shape_lod_elements,
                    compressed_elements: display_jt_compressed_elements,
                    compressed_element_sequences: display_jt_compressed_element_sequences,
                })?,
                indices: display_jt_indices,
                tri_strip_lod_headers: display_jt_tri_strip_lod_headers,
                initial_face_degree_symbols: display_jt_initial_face_degree_symbols,
                topology_packet_sequences: display_jt_topology_packet_sequences,
                vertex_records_headers: display_jt_vertex_records_headers,
                coordinate_array_headers: display_jt_coordinate_array_headers,
                vertex_coordinates: display_jt_vertex_coordinates,
                vertex_normals: display_jt_vertex_normals,
                vertex_colors: display_jt_vertex_colors,
                vertex_texture_coordinates: display_jt_vertex_texture_coordinates,
                vertex_flags: display_jt_vertex_flags,
                polygon_meshes: display_jt_polygon_meshes,
                string_property_atoms: display_jt_string_property_atoms,
                shape_lod_bindings: display_jt_shape_lod_bindings,
                base_node_data: display_jt_base_node_data,
                group_node_data: display_jt_group_node_data,
                instance_nodes: display_jt_instance_nodes,
                geometric_transform_attributes: display_jt_geometric_transform_attributes,
                material_attributes: display_jt_material_attributes,
                partition_nodes: display_jt_partition_nodes,
                range_lod_nodes: display_jt_range_lod_nodes,
                tri_strip_shape_nodes: display_jt_tri_strip_shape_nodes,
                arithmetic_lane_work_bounded: jt_work_bound.reached(),
                unread_documents: display_jt_unread,
            },
            main_lines,
            parasolid: ParasolidRecords {
                group_records: parasolid_group_records,
                group_members: parasolid_group_members,
                broken_group_chains,
                deltas_transmit_headers,
                deltas_records,
                deltas_instances,
                deltas_partition_prefixes,
                deltas_schemas,
                deltas_residual_spans,
                deltas_metadata,
                blend_surface_records: parasolid_blend_surface_records,
                blend_bound_records: parasolid_blend_bound_records,
                offset_surface_records: parasolid_offset_surface_records,
                trimmed_curve_records: parasolid_trimmed_curve_records,
                surface_curve_records: parasolid_surface_curve_records,
                intersection_records: parasolid_intersection_records,
                term_use_records: parasolid_term_use_records,
                support_uv_records: parasolid_support_uv_records,
                chart_records: parasolid_chart_records,
                attribute_definitions: parasolid_attribute_definitions,
                field_names_records: parasolid_field_names_records,
                attribute_field_names: parasolid_attribute_field_names,
                entity_51_records: parasolid_entity_51_records,
                entity_52_integer_records: parasolid_entity_52_integer_records,
                entity_53_double_records: parasolid_entity_53_double_records,
                entity_54_string_records: parasolid_entity_54_string_records,
                entity_vector_records: parasolid_entity_vector_records,
                entity_57_axis_records: parasolid_entity_57_axis_records,
                entity_58_tag_records: parasolid_entity_58_tag_records,
                entity_62_unicode_records: parasolid_entity_62_unicode_records,
                entity_51_numeric_uses: parasolid_entity_51_numeric_uses,
                entity_51_string_uses: parasolid_entity_51_string_uses,
                entity_51_structured_uses: parasolid_entity_51_structured_uses,
                attribute_class_uses: parasolid_attribute_class_uses,
                attribute_field_uses: parasolid_attribute_field_uses,
                topology_attribute_list_references: parasolid_topology_attribute_list_references,
                topology_attribute_class_uses: parasolid_topology_attribute_class_uses,
                attribute_facts,
            },
            segments: SegmentRecords {
                index_rows: segment_index_rows,
                om_links: segment_om_links,
                stream_links: segment_stream_links,
                body_bindings: segment_body_bindings,
                body_lineage_statuses: segment_body_lineage_statuses,
            },
            structure: StructureRecords {
                prototypes: fast_load_component_prototypes,
                uuids: fast_load_component_uuids,
                occurrences: fast_load_component_occurrences,
                object_groups: fast_load_component_object_groups,
                roster_loss: fast_load_roster_loss,
            },
            toggle: ToggleRecords {
                streams: saved_toggle_streams,
                entries: saved_toggle_entries,
            },
            features: FeatureRecords {
                feature_operation_labels,
                feature_operation_records,
                feature_unlabeled_operation_records,
                feature_unlabeled_operation_body_writes,
                feature_operation_body_writes,
                feature_operation_body_image_segment_uses,
                feature_operation_body_identity_segment_uses,
                feature_operation_body_partition_uses,
                feature_body_write_group_partition_uses,
                feature_operation_tagged_references,
                feature_operation_data_block_references,
                feature_operation_common_frames,
                feature_operation_terminal_frames,
                feature_operation_state_journal_uses,
                feature_payload_strings,
                feature_symbolic_threads,
                feature_threaded_hole_templates,
                feature_simple_hole_templates,
                feature_simple_hole_repeated_scalar_lanes,
                feature_simple_hole_repeated_scalar_lane_block_references,
                feature_simple_hole_construction_groups,
                feature_hole_package_construction_group_lanes,
                feature_hole_package_construction_group_uses,
                feature_body_references,
                feature_body_segment_uses,
                feature_body_data_block_uses,
                feature_body_reference_occurrences,
                feature_input_blocks,
                feature_input_block_identity_groups,
                feature_datum_csys_constructions,
                feature_datum_csys_column_row_uses,
                feature_datum_csys_payloads,
                feature_datum_csys_payload_scalar_pairs,
                feature_datum_csys_payload_fixed_pairs,
                feature_datum_csys_payload_scalars,
                feature_datum_csys_descriptors,
                feature_datum_plane_headers,
                feature_datum_plane_block_uses,
                feature_datum_plane_payloads,
                feature_datum_plane_payload_scalar_pairs,
                feature_datum_plane_descriptors,
                feature_datum_plane_csys_identity_uses,
                feature_datum_csys_block_uses,
                feature_sketch_references,
                feature_projected_curve_references,
                feature_projected_curve_construction_payloads,
                feature_projected_curve_construction_strings,
                feature_fset_reference_graphs,
                feature_fset_index_lanes,
                feature_fset_construction_payloads,
                feature_delete_reference_fields,
                feature_delete_construction_payloads,
                feature_pattern_references,
                feature_pattern_counted_reference_lanes,
                feature_pattern_construction_payloads,
                feature_pattern_construction_strings,
                feature_construction_named_targets,
                feature_pattern_construction_binary64_lanes,
                feature_pattern_transform_lanes,
                feature_multi_instance_output_lanes,
                feature_identical_instance_output_lanes,
                feature_point_construction_headers,
                feature_point_construction_scalar_lanes,
                feature_draft_construction_references,
                feature_draft_construction_index_lanes,
                feature_draft_construction_payloads,
                feature_draft_construction_graph_payloads,
                feature_draft_construction_binary64_lanes,
                feature_draft_construction_binary32_lanes,
                feature_draft_construction_graph_strings,
                feature_draft_construction_identity_frames,
                feature_draft_construction_terminal_lanes,
                feature_enlarge_construction_envelopes,
                feature_extract_face_construction_envelopes,
                feature_surface_construction_references,
                feature_studio_post_branch_references,
                feature_surface_construction_payloads,
                feature_surface_conflicting_labels,
                feature_surface_construction_scalar_pairs,
                feature_surface_construction_strings,
                feature_surface_construction_branches,
                feature_delete_stand_ins,
                feature_skin_parameter_classes,
                feature_swp104_leading_branches,
                feature_swp104_parameter_classes,
                feature_thru_curve_construction_branch_groups,
                feature_thru_curve_construction_envelopes,
                feature_extrude_profile_references,
                feature_extrude_payload_headers,
                feature_operation_body_scalar_triples,
                feature_operation_body_members,
                feature_operation_body_operands,
                feature_operation_body_11_continuations,
                feature_operation_body_reference_lanes,
                feature_extrude_construction_profiles,
                feature_extrude_payload_32_branches,
                feature_extrude_32_constructions,
                feature_block_construction_references,
                feature_block_constructions,
                feature_block_construction_payloads,
                feature_block_payload_scalars,
                feature_block_payload_names,
                feature_block_payload_named_records,
                feature_block_payload_points,
                feature_block_payload_point_groups,
                feature_sketch_records,
                feature_sketch_construction_inputs,
                feature_sketch_construction_payloads,
                feature_sketch_payload_coordinate_pairs,
                feature_sketch_payload_fixed_pairs,
                feature_sketch_payload_mixed_pairs,
                feature_sketch_payload_scalars,
                feature_sketch_payload_scalar_lanes,
                feature_sketch_payload_names,
                feature_sketch_payload_named_records,
                feature_sketch_fixed_points,
                feature_sketch_points,
                feature_sketch_point_groups,
                offset_store_named_points,
                feature_sketch_named_point_block_uses,
                feature_sketch_preceding_named_point_uses,
                feature_sketch_point_uses,
                feature_sketch_datum_csys_dependencies,
                feature_boolean_operations,
                data_block_object_frames,
                feature_input_column_row_uses,
                feature_input_column_targets,
                feature_parameter_bindings,
                feature_parameter_uses,
                feature_block_dimensions,
            },
            om: OmRecords {
                assembly_placements,
                refused_assembly_placements,
                assembly_children,
                om_record_areas,
                audit_trail_rows,
                operation_state_journal_groups,
                operation_state_counters,
                operation_state_groups,
                operation_state_messages,
                operation_state_statuses,
                operation_state_slot_lanes,
                expression_declarations,
                expressions,
                classes,
                fields,
                object_records,
                object_record_identity_bounded_sections,
                rmfastload_object_id_tables,
                rmfastload_object_ids,
                rmfastload_physical_storages,
                data_blocks,
                data_block_control_forms,
                data_block_control_values,
                data_block_control_class_references,
                data_block_control_unproved_class_references,
                data_block_control_bounded_class_references,
                data_block_control_index_values,
                data_block_control_references,
                data_block_control_handle_pairs,
                data_block_references,
                data_block_counted_index_lanes,
                data_block_abr_reference_lanes,
                data_block_index_rows,
                data_block_linked_index_rows,
                data_block_target_index_rows,
                rm_creation_display_data_relations,
                part_color_tables,
                part_color_definitions,
                rm_display_color_assignments,
                data_block_column_index_tables,
                store_headers,
                string_values,
                object_uuid_values,
                object_references,
                object_record_handle_pairs,
                configurations,
                arrangements_refusal,
                part_attributes,
                part_attributes_refusal,
                part_attributes_assumptions,
                part_attributes_skipped,
                configuration_attribute_uses,
                external_references,
                external_reference_records,
                external_reference_indexed_records,
                external_reference_empty_records,
                external_reference_tail_reference_pairs,
                external_reference_record_string_uses,
                external_reference_record_children,
                material_texture_assets,
                material_texture_catalog_entries,
                material_texture_catalog_refusal,
                persistent_handles,
                unresolved_losses,
            },
        })
    }

    pub(crate) fn take_attribute_facts(
        &mut self,
    ) -> Vec<(usize, cadmpeg_parasolid::xt::attribute::AttributeFacts)> {
        std::mem::take(&mut self.parasolid.attribute_facts)
    }

    pub(super) fn is_empty(&self) -> bool {
        super::catalogue::NATIVE_CATALOGUE.is_empty(self)
    }
}

#[cfg(test)]
mod tests;
