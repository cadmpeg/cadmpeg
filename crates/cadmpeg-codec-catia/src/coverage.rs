// SPDX-License-Identifier: Apache-2.0
//! Statically declared decode-coverage measures.

use cadmpeg_ir::report::decode::CoverageKey;

pub(crate) const ATTACHED_STANDARD_TOPOLOGY_COUNT: CoverageKey =
    CoverageKey::new("attached_standard_topology_count");
pub(crate) const ATTEMPTED_STANDARD_TOPOLOGY_COUNT: CoverageKey =
    CoverageKey::new("attempted_standard_topology_count");
pub(crate) const CLASSIFIED_DESIGN_OBJECT_COUNT: CoverageKey =
    CoverageKey::new("classified_design_object_count");
pub(crate) const DECODED_CLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT: CoverageKey =
    CoverageKey::new("decoded_classified_formula_expression_entity_count");
pub(crate) const DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT: CoverageKey =
    CoverageKey::new("decoded_classified_formula_output_entity_count");
pub(crate) const DECODED_CLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT: CoverageKey =
    CoverageKey::new("decoded_classified_formula_parameter_dependency_candidate_count");
pub(crate) const DECODED_CONSOLIDATED_CHAMFER_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_chamfer_count");
pub(crate) const DECODED_CONSOLIDATED_CHAMFER_PARAMETER_POINT_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_chamfer_parameter_point_count");
pub(crate) const DECODED_CONSOLIDATED_EDGE_RUN_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_edge_run_count");
pub(crate) const DECODED_CONSOLIDATED_EDGE_RUN_ENDPOINT_LOCUS_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_edge_run_endpoint_locus_count");
pub(crate) const DECODED_CONSOLIDATED_EDGE_RUN_SHARED_LOCUS_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_edge_run_shared_locus_count");
pub(crate) const DECODED_CONSOLIDATED_EDGE_RUN_SUPPORT_BINDING_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_edge_run_support_binding_count");
pub(crate) const DECODED_CONSOLIDATED_LINE_PROFILE_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_line_profile_count");
pub(crate) const DECODED_CONSOLIDATED_PLANE_CARRIER_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_plane_carrier_count");
pub(crate) const DECODED_DESIGN_FIELD_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_field_count");
pub(crate) const DECODED_DESIGN_OBJECT_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_object_count");
pub(crate) const DECODED_DESIGN_OBJECT_OWNER_LINK_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_object_owner_link_count");
pub(crate) const DECODED_DESIGN_OBJECT_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_object_relation_count");
pub(crate) const DECODED_DESIGN_REFLEXIVE_FIELD_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_reflexive_field_relation_count");
pub(crate) const DECODED_DESIGN_SAME_OBJECT_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_same_object_relation_count");
pub(crate) const DECODED_DESIGN_UNOWNED_FIELD_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_unowned_field_relation_count");
pub(crate) const DECODED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT: CoverageKey =
    CoverageKey::new("decoded_formula_parameter_dependency_candidate_count");
pub(crate) const DECODED_FORMULA_PARAMETER_DEPENDENCY_COUNT: CoverageKey =
    CoverageKey::new("decoded_formula_parameter_dependency_count");
pub(crate) const DECODED_FORMULA_REFERENCED_RELATION_EXPRESSION_COUNT: CoverageKey =
    CoverageKey::new("decoded_formula_referenced_relation_expression_count");
pub(crate) const DECODED_FORMULA_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_formula_relation_count");
pub(crate) const DECODED_LEGACY_ASYNCHRONOUS_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_asynchronous_relation_count");
pub(crate) const DECODED_LEGACY_ENTITY_IDENTITY_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_entity_identity_count");
pub(crate) const DECODED_LEGACY_ENTITY_RUN_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_entity_run_count");
pub(crate) const DECODED_LEGACY_FIELD_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_field_count");
pub(crate) const DECODED_LEGACY_IDENTITY_LEAD_81_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_identity_lead_81_count");
pub(crate) const DECODED_LEGACY_IDENTITY_LEAD_82_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_identity_lead_82_count");
pub(crate) const DECODED_LEGACY_IDENTITY_LEAD_E5_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_identity_lead_e5_count");
pub(crate) const DECODED_LEGACY_IDENTITY_LEAD_FD_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_identity_lead_fd_count");
pub(crate) const DECODED_LEGACY_NAMED_VALUE_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_named_value_count");
pub(crate) const DECODED_LEGACY_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_relation_count");
pub(crate) const DECODED_LEGACY_SYNCHRONOUS_RELATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_synchronous_relation_count");
pub(crate) const DECODED_LEGACY_TEXT_FIELD_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_text_field_count");
pub(crate) const DECODED_LEGACY_TYPED_VALUE_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_typed_value_count");
pub(crate) const DECODED_NULL_FORMULA_OUTPUT_COUNT: CoverageKey =
    CoverageKey::new("decoded_null_formula_output_count");
pub(crate) const DECODED_NULL_OBJECT_RECORD_REFERENCE_COUNT: CoverageKey =
    CoverageKey::new("decoded_null_object_record_reference_count");
pub(crate) const DECODED_NUMERIC_ENTITY_VALUE_PACKET_COUNT: CoverageKey =
    CoverageKey::new("decoded_numeric_entity_value_packet_count");
pub(crate) const DECODED_NUMERIC_ENTITY_VALUE_PAIR_COUNT: CoverageKey =
    CoverageKey::new("decoded_numeric_entity_value_pair_count");
pub(crate) const DECODED_OBJECT_GRAPH_COUNT: CoverageKey =
    CoverageKey::new("decoded_object_graph_count");
pub(crate) const DECODED_OBJECT_RECORD_COUNT: CoverageKey =
    CoverageKey::new("decoded_object_record_count");
pub(crate) const DECODED_REFERENCE_SIGNATURE_COUNT: CoverageKey =
    CoverageKey::new("decoded_reference_signature_count");
pub(crate) const DECODED_REFERENCE_SIGNATURE_INSTRUCTION_COUNT: CoverageKey =
    CoverageKey::new("decoded_reference_signature_instruction_count");
pub(crate) const DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_2_COUNT: CoverageKey =
    CoverageKey::new("decoded_reference_signature_prefix_atom_2_count");
pub(crate) const DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_35_COUNT: CoverageKey =
    CoverageKey::new("decoded_reference_signature_prefix_atom_35_count");
pub(crate) const DECODED_REFERENCE_SIGNATURE_TOKEN_COUNT: CoverageKey =
    CoverageKey::new("decoded_reference_signature_token_count");
pub(crate) const DECODED_REFERENCED_RELATION_EXPRESSION_COUNT: CoverageKey =
    CoverageKey::new("decoded_referenced_relation_expression_count");
pub(crate) const DECODED_RELATION_EXPRESSION_COUNT: CoverageKey =
    CoverageKey::new("decoded_relation_expression_count");
pub(crate) const DECODED_RESOLVED_FORMULA_OUTPUT_COUNT: CoverageKey =
    CoverageKey::new("decoded_resolved_formula_output_count");
pub(crate) const DECODED_RESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT: CoverageKey =
    CoverageKey::new("decoded_resolved_formula_parameter_dependency_count");
pub(crate) const DECODED_TYPED_RELATION_EXPRESSION_COUNT: CoverageKey =
    CoverageKey::new("decoded_typed_relation_expression_count");
pub(crate) const DECODED_ZERO_ENTITY_EDGE_STRIDE_ALLOCATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_edge_stride_allocation_count");
pub(crate) const DECODED_ZERO_ENTITY_EDGE_STRIDE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_edge_stride_count");
pub(crate) const DECODED_ZERO_ENTITY_EDGE_STRIDE_VERTEX_OWNER_DISTANCE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_edge_stride_vertex_owner_distance_count");
pub(crate) const DECODED_ZERO_ENTITY_EDGE_STRIDE_TOPOLOGY_DISTANCE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_edge_stride_topology_distance_count");
pub(crate) const DECODED_ZERO_ENTITY_FACE_BOUND_SUPPORT_RUN_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_face_bound_support_run_count");
pub(crate) const DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_03_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_face_terminal_control_03_count");
pub(crate) const DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_05_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_face_terminal_control_05_count");
pub(crate) const DECODED_ZERO_ENTITY_FORWARD_LOOP_MEMBER_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_forward_loop_member_count");
pub(crate) const DECODED_ZERO_ENTITY_LOOP_CLASS_41_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_loop_class_41_count");
pub(crate) const DECODED_ZERO_ENTITY_LOOP_CLASS_50_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_loop_class_50_count");
pub(crate) const DECODED_ZERO_ENTITY_LOOP_CLASS_C1_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_loop_class_c1_count");
pub(crate) const DECODED_ZERO_ENTITY_LOOP_RECORD_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_loop_record_count");
pub(crate) const DECODED_ZERO_ENTITY_LOOP_TERMINAL_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_loop_terminal_count");
pub(crate) const DECODED_ZERO_ENTITY_MODEL_MIDPOINT_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_model_midpoint_count");
pub(crate) const DECODED_ZERO_ENTITY_ORIENTED_LOOP_MEMBER_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_oriented_loop_member_count");
pub(crate) const DECODED_ZERO_ENTITY_ORIENTED_USE_ALLOCATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_oriented_use_allocation_count");
pub(crate) const DECODED_ZERO_ENTITY_ORIENTED_USE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_oriented_use_count");
pub(crate) const DECODED_ZERO_ENTITY_ORIENTED_USE_PAIR_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_oriented_use_pair_count");
pub(crate) const DECODED_ZERO_ENTITY_RECORD_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_record_count");
pub(crate) const DECODED_ZERO_ENTITY_REVERSED_LOOP_MEMBER_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_reversed_loop_member_count");
pub(crate) const DECODED_ZERO_ENTITY_SUPPORT_MODEL_CONSTRUCTION_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_support_model_construction_count");
pub(crate) const DECODED_ZERO_ENTITY_SUPPORT_MODEL_CURVE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_support_model_curve_count");
pub(crate) const DECODED_ZERO_ENTITY_SUPPORT_OCCURRENCE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_support_occurrence_count");
pub(crate) const DECODED_ZERO_ENTITY_SUPPORT_PCURVE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_support_pcurve_count");
pub(crate) const DECODED_ZERO_ENTITY_SUPPORT_RUN_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_support_run_count");
pub(crate) const DECODED_ZERO_ENTITY_UV_ENDPOINT_PAIR_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_uv_endpoint_pair_count");
pub(crate) const DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_ALLOCATION_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_vertex_incidence_allocation_count");
pub(crate) const DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_vertex_incidence_count");
pub(crate) const DECODED_ZERO_ENTITY_VERTEX_OWNER_BINDING_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_vertex_owner_binding_count");
pub(crate) const FULLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT: CoverageKey =
    CoverageKey::new("fully_resolved_consolidated_edge_run_count");
pub(crate) const MODELING_OBJECT_GRAPH_COUNT: CoverageKey =
    CoverageKey::new("modeling_object_graph_count");
pub(crate) const MODELING_OBJECT_RECORD_COUNT: CoverageKey =
    CoverageKey::new("modeling_object_record_count");
pub(crate) const PARTIALLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT: CoverageKey =
    CoverageKey::new("partially_resolved_consolidated_edge_run_count");
pub(crate) const REFINED_CONSOLIDATED_ANALYTIC_SURFACE_COUNT: CoverageKey =
    CoverageKey::new("refined_consolidated_analytic_surface_count");
pub(crate) const RESOLVED_OBJECT_STREAM_CLASS_21_PCURVE_SUFFIX_SCALAR_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_class_21_pcurve_suffix_scalar_count");
pub(crate) const RESOLVED_OBJECT_STREAM_EXTENDED_LOOP_METADATA_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_extended_loop_metadata_count");
pub(crate) const RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_03_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_face_terminal_control_03_count");
pub(crate) const RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_05_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_face_terminal_control_05_count");
pub(crate) const RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_05_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_loop_framing_controls_05_05_count");
pub(crate) const RESOLVED_OBJECT_STREAM_UNCOUNTED_FACE_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_uncounted_face_count");
pub(crate) const RETAINED_UNSCOPED_OBJECT_GRAPH_COUNT: CoverageKey =
    CoverageKey::new("retained_unscoped_object_graph_count");
pub(crate) const RETAINED_UNSCOPED_OBJECT_RECORD_COUNT: CoverageKey =
    CoverageKey::new("retained_unscoped_object_record_count");
pub(crate) const STANDARD_TOPOLOGY_CURVE_SUPPORT_COUNT: CoverageKey =
    CoverageKey::new("standard_topology_curve_support_count");

pub(crate) const TRANSFERRED_CONSOLIDATED_LINE_PROFILE_COUNT: CoverageKey =
    CoverageKey::new("transferred_consolidated_line_profile_count");
pub(crate) const TRANSFERRED_CONSOLIDATED_REVOLUTION_COUNT: CoverageKey =
    CoverageKey::new("transferred_consolidated_revolution_count");
pub(crate) const TRANSFERRED_FEATURE_COUNT: CoverageKey =
    CoverageKey::new("transferred_feature_count");
pub(crate) const TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT: CoverageKey =
    CoverageKey::new("transferred_formula_design_record_count");
pub(crate) const TRANSFERRED_LEGACY_PARAMETER_COUNT: CoverageKey =
    CoverageKey::new("transferred_legacy_parameter_count");
pub(crate) const TRANSFERRED_OBJECT_STREAM_FACE_COUNT: CoverageKey =
    CoverageKey::new("transferred_object_stream_face_count");
pub(crate) const TRANSFERRED_OBJECT_STREAM_LOOP_COUNT: CoverageKey =
    CoverageKey::new("transferred_object_stream_loop_count");
pub(crate) const TRANSFERRED_PARAMETER_COUNT: CoverageKey =
    CoverageKey::new("transferred_parameter_count");
pub(crate) const TRANSFERRED_PMI_ANNOTATION_COUNT: CoverageKey =
    CoverageKey::new("transferred_pmi_annotation_count");
pub(crate) const TRANSFERRED_PMI_MAIN_TOLERANCE_COUNT: CoverageKey =
    CoverageKey::new("transferred_pmi_main_tolerance_count");
pub(crate) const TRANSFERRED_PMI_SECONDARY_TOLERANCE_COUNT: CoverageKey =
    CoverageKey::new("transferred_pmi_secondary_tolerance_count");
pub(crate) const TRANSFERRED_SKETCH_CONSTRAINT_COUNT: CoverageKey =
    CoverageKey::new("transferred_sketch_constraint_count");
pub(crate) const TRANSFERRED_SKETCH_COUNT: CoverageKey =
    CoverageKey::new("transferred_sketch_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_WIRE_BODY_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_wire_body_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_OWNED_WIRE_BODY_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_owned_wire_body_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_WIRE_EDGE_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_wire_edge_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_WIRE_LOOP_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_wire_loop_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_PARAMETRIC_SURFACE_CURVE_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_parametric_surface_curve_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_WIRE_POINT_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_wire_point_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_SUPPORT_CURVE_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_support_curve_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_WIRE_VERTEX_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_wire_vertex_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_BODY_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_body_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_COEDGE_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_coedge_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_EDGE_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_edge_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_FACE_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_face_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_LOOP_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_loop_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_POINT_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_point_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_PCURVE_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_pcurve_count");
pub(crate) const TRANSFERRED_ZERO_ENTITY_TOPOLOGY_VERTEX_COUNT: CoverageKey =
    CoverageKey::new("transferred_zero_entity_topology_vertex_count");
pub(crate) const TYPED_OBJECT_STREAM_CLASS_21_PCURVE_SUFFIX_SCALAR_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_class_21_pcurve_suffix_scalar_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_21_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_21_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_2A_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_2a_count");
pub(crate) const TYPED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_03_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_face_terminal_control_03_count");
pub(crate) const TYPED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_05_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_face_terminal_control_05_count");
pub(crate) const TYPED_MULTI_SURFACE_OBJECT_STREAM_FACE_COUNT: CoverageKey =
    CoverageKey::new("typed_multi_surface_object_stream_face_count");
pub(crate) const TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_05_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_loop_framing_controls_05_05_count");
pub(crate) const TYPED_OBJECT_STREAM_PARAMETER_INCIDENCE_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_parameter_incidence_count");
pub(crate) const TYPED_OBJECT_STREAM_PARAMETER_INCIDENCE_MEMBER_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_parameter_incidence_member_count");
pub(crate) const TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_ROSTER_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_vertex_incidence_roster_count");
pub(crate) const TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_ROSTER_MEMBER_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_vertex_incidence_roster_member_count");
pub(crate) const TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_TERMINAL_CONTROL_04_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_vertex_incidence_terminal_control_04_count");
pub(crate) const TYPED_UNRESOLVED_OBJECT_STREAM_FACE_COUNT: CoverageKey =
    CoverageKey::new("typed_unresolved_object_stream_face_count");
pub(crate) const TYPED_UNRESOLVED_OBJECT_STREAM_LOOP_COUNT: CoverageKey =
    CoverageKey::new("typed_unresolved_object_stream_loop_count");
pub(crate) const UNCLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT: CoverageKey =
    CoverageKey::new("unclassified_formula_expression_entity_count");
pub(crate) const UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT: CoverageKey =
    CoverageKey::new("unclassified_formula_output_entity_count");
pub(crate) const UNCLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT: CoverageKey =
    CoverageKey::new("unclassified_formula_parameter_dependency_candidate_count");
pub(crate) const UNRESOLVED_CONSOLIDATED_EDGE_RUN_COUNT: CoverageKey =
    CoverageKey::new("unresolved_consolidated_edge_run_count");
pub(crate) const UNRESOLVED_DESIGN_OWNER_COUNT: CoverageKey =
    CoverageKey::new("unresolved_design_owner_count");
pub(crate) const UNRESOLVED_DESIGN_RECORD_COUNT: CoverageKey =
    CoverageKey::new("unresolved_design_record_count");
pub(crate) const UNRESOLVED_FORMULA_OUTPUT_COUNT: CoverageKey =
    CoverageKey::new("unresolved_formula_output_count");
pub(crate) const UNRESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT: CoverageKey =
    CoverageKey::new("unresolved_formula_parameter_dependency_count");
pub(crate) const UNRESOLVED_OBJECT_RECORD_REFERENCE_COUNT: CoverageKey =
    CoverageKey::new("unresolved_object_record_reference_count");
pub(crate) const UNRESOLVED_STORAGE_RECORD_COUNT: CoverageKey =
    CoverageKey::new("unresolved_storage_record_count");
pub(crate) const UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT: CoverageKey =
    CoverageKey::new("unresolved_unreferenced_relation_expression_count");

pub(crate) const ATTACHED_STANDALONE_WIRE_EDGE_COUNT: CoverageKey =
    CoverageKey::new("attached_standalone_wire_edge_count");
pub(crate) const BOUND_CONSOLIDATED_PARTNER_FACE_PCURVE_PAIR_COUNT: CoverageKey =
    CoverageKey::new("bound_consolidated_partner_face_pcurve_pair_count");
pub(crate) const BOUND_CONSOLIDATED_PARTNER_SUPPORT_COUNT: CoverageKey =
    CoverageKey::new("bound_consolidated_partner_support_count");
pub(crate) const BOUND_CONSOLIDATED_REVOLUTION_FACE_SURFACE_COUNT: CoverageKey =
    CoverageKey::new("bound_consolidated_revolution_face_surface_count");
pub(crate) const BOUND_CONSOLIDATED_STANDARD_EDGE_COUNT: CoverageKey =
    CoverageKey::new("bound_consolidated_standard_edge_count");
pub(crate) const BOUND_CONSOLIDATED_STANDARD_FACE_PCURVE_COUNT: CoverageKey =
    CoverageKey::new("bound_consolidated_standard_face_pcurve_count");
pub(crate) const BOUND_CONSOLIDATED_STANDARD_FACE_SURFACE_COUNT: CoverageKey =
    CoverageKey::new("bound_consolidated_standard_face_surface_count");
pub(crate) const BOUND_STANDARD_LIMIT_CURVE_COUNT: CoverageKey =
    CoverageKey::new("bound_standard_limit_curve_count");
pub(crate) const DECODED_A5_NURBS_CURVE_COUNT: CoverageKey =
    CoverageKey::new("decoded_a5_nurbs_curve_count");
pub(crate) const DECODED_B2_NURBS_CURVE_COUNT: CoverageKey =
    CoverageKey::new("decoded_b2_nurbs_curve_count");
pub(crate) const DECODED_B2_SPATIAL_CIRCLE_COUNT: CoverageKey =
    CoverageKey::new("decoded_b2_spatial_circle_count");
pub(crate) const DECODED_OBJECT_STREAM_RUN_COUNT: CoverageKey =
    CoverageKey::new("decoded_object_stream_run_count");
pub(crate) const CLOSED_SURFACE_ROSTER_COUNT: CoverageKey =
    CoverageKey::new("closed_surface_roster_count");
pub(crate) const CLOSED_SURFACE_ROSTER_RECORD_COUNT: CoverageKey =
    CoverageKey::new("closed_surface_roster_record_count");
pub(crate) const SUPPORTED_SURFACE_ROSTER_COUNT: CoverageKey =
    CoverageKey::new("supported_surface_roster_count");
pub(crate) const SUPPORTED_SURFACE_ROSTER_RECORD_COUNT: CoverageKey =
    CoverageKey::new("supported_surface_roster_record_count");
pub(crate) const DECODED_STANDARD_LIMIT_CURVE_COUNT: CoverageKey =
    CoverageKey::new("decoded_standard_limit_curve_count");
pub(crate) const EXHAUSTED_OBJECT_STREAM_SELECTION_COUNT: CoverageKey =
    CoverageKey::new("exhausted_object_stream_selection_count");
pub(crate) const RESOLVED_CONSOLIDATED_REVOLUTION_SEAM_CURVE_COUNT: CoverageKey =
    CoverageKey::new("resolved_consolidated_revolution_seam_curve_count");
pub(crate) const SELECTED_OBJECT_STREAM_RUN_COUNT: CoverageKey =
    CoverageKey::new("selected_object_stream_run_count");
pub(crate) const STANDARD_FBB_ADMITTED_FACE_ROW_COUNT: CoverageKey =
    CoverageKey::new("standard_fbb_admitted_face_row_count");
pub(crate) const STANDARD_FBB_CANDIDATE_FACE_ROW_COUNT: CoverageKey =
    CoverageKey::new("standard_fbb_candidate_face_row_count");
pub(crate) const STANDARD_FBB_RUN_COUNT: CoverageKey = CoverageKey::new("standard_fbb_run_count");
pub(crate) const STANDARD_FBB_WITHHELD_FACE_ROW_COUNT: CoverageKey =
    CoverageKey::new("standard_fbb_withheld_face_row_count");
pub(crate) const TYPED_OBJECT_STREAM_EXTENDED_LOOP_METADATA_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_extended_loop_metadata_count");
pub(crate) const TYPED_OBJECT_STREAM_UNCOUNTED_FACE_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_uncounted_face_count");
pub(crate) const TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_TERMINAL_CONTROL_00_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_vertex_incidence_terminal_control_00_count");
pub(crate) const UNSELECTED_OBJECT_STREAM_RUN_COUNT: CoverageKey =
    CoverageKey::new("unselected_object_stream_run_count");

pub(crate) const DECODED_APPEARANCE_PACKET_COUNT: CoverageKey =
    CoverageKey::new("decoded_appearance_packet_count");
pub(crate) const DECODED_COMPACT_ENTITY_VALUE_PACKET_COUNT: CoverageKey =
    CoverageKey::new("decoded_compact_entity_value_packet_count");
pub(crate) const DECODED_CONSOLIDATED_CIRCLE_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_circle_count");
pub(crate) const DECODED_CONSOLIDATED_CLASS61_RECORD_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_class61_record_count");
pub(crate) const DECODED_CONSOLIDATED_CONE_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_cone_count");
pub(crate) const DECODED_CONSOLIDATED_CYLINDER_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_cylinder_count");
pub(crate) const DECODED_CONSOLIDATED_CLASS60_RECORD_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_class60_record_count");
pub(crate) const DECODED_CONSOLIDATED_PARAMETER_POINT_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_parameter_point_count");
pub(crate) const DECODED_CONSOLIDATED_PCURVE_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_pcurve_count");
pub(crate) const DECODED_CONSOLIDATED_REFERENCE_LIST_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_reference_list_count");
pub(crate) const DECODED_CONSOLIDATED_REVOLUTION_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_revolution_count");
pub(crate) const DECODED_CONSOLIDATED_SPHERE_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_sphere_count");
pub(crate) const DECODED_CONSOLIDATED_TORUS_COUNT: CoverageKey =
    CoverageKey::new("decoded_consolidated_torus_count");
pub(crate) const DECODED_DEFINITION_SCHEMA_SELECTION_COUNT: CoverageKey =
    CoverageKey::new("decoded_definition_schema_selection_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_cell_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_CELL_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_classified_cell_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_COLUMN_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_classified_column_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_column_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_MATCHED_ROW_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_matched_row_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_NULL_CELL_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_null_cell_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_RESOLVED_CELL_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_resolved_cell_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_row_count");
pub(crate) const DECODED_DESIGN_PARALLEL_REFERENCE_TABLE_COUNT: CoverageKey =
    CoverageKey::new("decoded_design_parallel_reference_table_count");
pub(crate) const DECODED_ENTITY_VALUE_FIELD_COUNT: CoverageKey =
    CoverageKey::new("decoded_entity_value_field_count");
pub(crate) const DECODED_ENTITY_VALUE_SCHEMA_SELECTION_COUNT: CoverageKey =
    CoverageKey::new("decoded_entity_value_schema_selection_count");
pub(crate) const DECODED_ESCAPED_WORD_ENTITY_SUFFIX_COUNT: CoverageKey =
    CoverageKey::new("decoded_escaped_word_entity_suffix_count");
pub(crate) const DECODED_FIXED_FE_F6_ENTITY_SUFFIX_COUNT: CoverageKey =
    CoverageKey::new("decoded_fixed_fe_f6_entity_suffix_count");
pub(crate) const DECODED_LAYOUT_ENTITY_VALUE_PACKET_COUNT: CoverageKey =
    CoverageKey::new("decoded_layout_entity_value_packet_count");
pub(crate) const DECODED_LEGACY_DIRECTORY_BOUND_SCHEMA_PROGRAM_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_directory_bound_schema_program_count");
pub(crate) const DECODED_LEGACY_SCHEMA_IDENTIFIER_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_schema_identifier_count");
pub(crate) const DECODED_LEGACY_SCHEMA_PROGRAM_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_schema_program_count");
pub(crate) const DECODED_LEGACY_VENDOR_FOOTER_SCHEMA_PROGRAM_COUNT: CoverageKey =
    CoverageKey::new("decoded_legacy_vendor_footer_schema_program_count");
pub(crate) const DECODED_OBJECT_RECORD_REFERENCE_COUNT: CoverageKey =
    CoverageKey::new("decoded_object_record_reference_count");
pub(crate) const DECODED_PAGED_ATOM_STATE_01_ENTITY_SUFFIX_COUNT: CoverageKey =
    CoverageKey::new("decoded_paged_atom_state_01_entity_suffix_count");
pub(crate) const DECODED_RESOLVED_OBJECT_RECORD_REFERENCE_COUNT: CoverageKey =
    CoverageKey::new("decoded_resolved_object_record_reference_count");
pub(crate) const DECODED_STORAGE_RECORD_LINK_COUNT: CoverageKey =
    CoverageKey::new("decoded_storage_record_link_count");
pub(crate) const DECODED_TOKEN_8149_ENTITY_SUFFIX_COUNT: CoverageKey =
    CoverageKey::new("decoded_token_8149_entity_suffix_count");
pub(crate) const DECODED_UNTYPED_RELATION_EXPRESSION_COUNT: CoverageKey =
    CoverageKey::new("decoded_untyped_relation_expression_count");
pub(crate) const DECODED_VALUE_BLOCK_COUNT: CoverageKey =
    CoverageKey::new("decoded_value_block_count");
pub(crate) const DECODED_VALUE_FIELD_COUNT: CoverageKey =
    CoverageKey::new("decoded_value_field_count");
pub(crate) const DECODED_VALUE_SCHEMA_SELECTION_COUNT: CoverageKey =
    CoverageKey::new("decoded_value_schema_selection_count");
pub(crate) const DECODED_ZERO_ENTITY_ALLOCATION_EDGE_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_allocation_edge_count");
pub(crate) const DECODED_ZERO_ENTITY_BOUND_SUPPORT_MEMBER_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_bound_support_member_count");
pub(crate) const DECODED_ZERO_ENTITY_BOUND_EDGE_STRIDE_RECORD_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_bound_edge_stride_record_count");
pub(crate) const DECODED_ZERO_ENTITY_MODEL_ENDPOINT_PAIR_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_model_endpoint_pair_count");
pub(crate) const DECODED_ZERO_ENTITY_ORIENTED_MODEL_ENDPOINT_PAIR_COUNT: CoverageKey =
    CoverageKey::new("decoded_zero_entity_oriented_model_endpoint_pair_count");
pub(crate) const TRANSFERRED_APPEARANCE_ASSET_COUNT: CoverageKey =
    CoverageKey::new("transferred_appearance_asset_count");
pub(crate) const TRANSFERRED_APPEARANCE_BINDING_COUNT: CoverageKey =
    CoverageKey::new("transferred_appearance_binding_count");
pub(crate) const TRANSFERRED_PRINCIPAL_PLANE_RECORD_COUNT: CoverageKey =
    CoverageKey::new("transferred_principal_plane_record_count");
pub(crate) const UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT: CoverageKey =
    CoverageKey::new("unclassified_design_parallel_reference_cell_count");
pub(crate) const UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT: CoverageKey =
    CoverageKey::new("unclassified_design_parallel_reference_column_count");
pub(crate) const UNMATCHED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT: CoverageKey =
    CoverageKey::new("unmatched_design_parallel_reference_row_count");
pub(crate) const UNRESOLVED_APPEARANCE_PACKET_COUNT: CoverageKey =
    CoverageKey::new("unresolved_appearance_packet_count");
pub(crate) const UNRESOLVED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT: CoverageKey =
    CoverageKey::new("unresolved_design_parallel_reference_cell_count");

pub(crate) const RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_03_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_loop_framing_controls_03_03_count");
pub(crate) const RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_05_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_loop_framing_controls_03_05_count");
pub(crate) const RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_03_COUNT: CoverageKey =
    CoverageKey::new("resolved_object_stream_loop_framing_controls_05_03_count");
pub(crate) const STANDARD_TOPOLOGY_FAILURE_INADMISSIBLE_MODEL_COUNT: CoverageKey =
    CoverageKey::new("standard_topology_failure_inadmissible_model_count");
pub(crate) const STANDARD_TOPOLOGY_FAILURE_INVALID_SOLUTION_COUNT: CoverageKey =
    CoverageKey::new("standard_topology_failure_invalid_solution_count");
pub(crate) const STANDARD_TOPOLOGY_FAILURE_MISSING_FACE_SURFACE_COUNT: CoverageKey =
    CoverageKey::new("standard_topology_failure_missing_face_surface_count");
pub(crate) const STANDARD_TOPOLOGY_FAILURE_NO_CURVE_SUPPORTS_COUNT: CoverageKey =
    CoverageKey::new("standard_topology_failure_no_curve_supports_count");
pub(crate) const STANDARD_TOPOLOGY_FAILURE_NO_SOLUTION_COUNT: CoverageKey =
    CoverageKey::new("standard_topology_failure_no_solution_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_01_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_01_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_02_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_02_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_22_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_22_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_25_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_25_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_26_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_26_count");
pub(crate) const TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_29_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_edge_terminal_control_29_count");
pub(crate) const TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_03_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_loop_framing_controls_03_03_count");
pub(crate) const TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_05_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_loop_framing_controls_03_05_count");
pub(crate) const TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_03_COUNT: CoverageKey =
    CoverageKey::new("typed_object_stream_loop_framing_controls_05_03_count");

#[cfg(test)]
const ALL: &[CoverageKey] = &[
    RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_03_COUNT,
    RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_05_COUNT,
    RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_03_COUNT,
    STANDARD_TOPOLOGY_FAILURE_INADMISSIBLE_MODEL_COUNT,
    STANDARD_TOPOLOGY_FAILURE_INVALID_SOLUTION_COUNT,
    STANDARD_TOPOLOGY_FAILURE_MISSING_FACE_SURFACE_COUNT,
    STANDARD_TOPOLOGY_FAILURE_NO_CURVE_SUPPORTS_COUNT,
    STANDARD_TOPOLOGY_FAILURE_NO_SOLUTION_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_01_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_02_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_22_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_25_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_26_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_29_COUNT,
    TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_03_COUNT,
    TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_03_05_COUNT,
    TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_03_COUNT,
    DECODED_APPEARANCE_PACKET_COUNT,
    DECODED_COMPACT_ENTITY_VALUE_PACKET_COUNT,
    DECODED_CONSOLIDATED_CIRCLE_COUNT,
    DECODED_CONSOLIDATED_CLASS61_RECORD_COUNT,
    DECODED_CONSOLIDATED_CONE_COUNT,
    DECODED_CONSOLIDATED_CYLINDER_COUNT,
    DECODED_CONSOLIDATED_CLASS60_RECORD_COUNT,
    DECODED_CONSOLIDATED_PARAMETER_POINT_COUNT,
    DECODED_CONSOLIDATED_PCURVE_COUNT,
    DECODED_CONSOLIDATED_REFERENCE_LIST_COUNT,
    DECODED_CONSOLIDATED_REVOLUTION_COUNT,
    DECODED_CONSOLIDATED_SPHERE_COUNT,
    DECODED_CONSOLIDATED_TORUS_COUNT,
    DECODED_DEFINITION_SCHEMA_SELECTION_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_CELL_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_CLASSIFIED_COLUMN_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_MATCHED_ROW_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_NULL_CELL_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_RESOLVED_CELL_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT,
    DECODED_DESIGN_PARALLEL_REFERENCE_TABLE_COUNT,
    DECODED_ENTITY_VALUE_FIELD_COUNT,
    DECODED_ENTITY_VALUE_SCHEMA_SELECTION_COUNT,
    DECODED_ESCAPED_WORD_ENTITY_SUFFIX_COUNT,
    DECODED_FIXED_FE_F6_ENTITY_SUFFIX_COUNT,
    DECODED_LAYOUT_ENTITY_VALUE_PACKET_COUNT,
    DECODED_LEGACY_DIRECTORY_BOUND_SCHEMA_PROGRAM_COUNT,
    DECODED_LEGACY_SCHEMA_IDENTIFIER_COUNT,
    DECODED_LEGACY_SCHEMA_PROGRAM_COUNT,
    DECODED_LEGACY_VENDOR_FOOTER_SCHEMA_PROGRAM_COUNT,
    DECODED_OBJECT_RECORD_REFERENCE_COUNT,
    DECODED_PAGED_ATOM_STATE_01_ENTITY_SUFFIX_COUNT,
    DECODED_RESOLVED_OBJECT_RECORD_REFERENCE_COUNT,
    DECODED_STORAGE_RECORD_LINK_COUNT,
    DECODED_TOKEN_8149_ENTITY_SUFFIX_COUNT,
    DECODED_UNTYPED_RELATION_EXPRESSION_COUNT,
    DECODED_VALUE_BLOCK_COUNT,
    DECODED_VALUE_FIELD_COUNT,
    DECODED_VALUE_SCHEMA_SELECTION_COUNT,
    DECODED_ZERO_ENTITY_ALLOCATION_EDGE_COUNT,
    DECODED_ZERO_ENTITY_BOUND_SUPPORT_MEMBER_COUNT,
    DECODED_ZERO_ENTITY_BOUND_EDGE_STRIDE_RECORD_COUNT,
    DECODED_ZERO_ENTITY_MODEL_ENDPOINT_PAIR_COUNT,
    DECODED_ZERO_ENTITY_ORIENTED_MODEL_ENDPOINT_PAIR_COUNT,
    TRANSFERRED_APPEARANCE_ASSET_COUNT,
    TRANSFERRED_APPEARANCE_BINDING_COUNT,
    TRANSFERRED_PRINCIPAL_PLANE_RECORD_COUNT,
    UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
    UNCLASSIFIED_DESIGN_PARALLEL_REFERENCE_COLUMN_COUNT,
    UNMATCHED_DESIGN_PARALLEL_REFERENCE_ROW_COUNT,
    UNRESOLVED_APPEARANCE_PACKET_COUNT,
    UNRESOLVED_DESIGN_PARALLEL_REFERENCE_CELL_COUNT,
    ATTACHED_STANDALONE_WIRE_EDGE_COUNT,
    BOUND_CONSOLIDATED_PARTNER_FACE_PCURVE_PAIR_COUNT,
    BOUND_CONSOLIDATED_PARTNER_SUPPORT_COUNT,
    BOUND_CONSOLIDATED_REVOLUTION_FACE_SURFACE_COUNT,
    BOUND_CONSOLIDATED_STANDARD_EDGE_COUNT,
    BOUND_CONSOLIDATED_STANDARD_FACE_PCURVE_COUNT,
    BOUND_CONSOLIDATED_STANDARD_FACE_SURFACE_COUNT,
    BOUND_STANDARD_LIMIT_CURVE_COUNT,
    DECODED_A5_NURBS_CURVE_COUNT,
    DECODED_B2_NURBS_CURVE_COUNT,
    DECODED_B2_SPATIAL_CIRCLE_COUNT,
    DECODED_OBJECT_STREAM_RUN_COUNT,
    DECODED_STANDARD_LIMIT_CURVE_COUNT,
    EXHAUSTED_OBJECT_STREAM_SELECTION_COUNT,
    RESOLVED_CONSOLIDATED_REVOLUTION_SEAM_CURVE_COUNT,
    SELECTED_OBJECT_STREAM_RUN_COUNT,
    STANDARD_FBB_ADMITTED_FACE_ROW_COUNT,
    STANDARD_FBB_CANDIDATE_FACE_ROW_COUNT,
    STANDARD_FBB_RUN_COUNT,
    STANDARD_FBB_WITHHELD_FACE_ROW_COUNT,
    TYPED_OBJECT_STREAM_EXTENDED_LOOP_METADATA_COUNT,
    TYPED_OBJECT_STREAM_UNCOUNTED_FACE_COUNT,
    TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_TERMINAL_CONTROL_00_COUNT,
    UNSELECTED_OBJECT_STREAM_RUN_COUNT,
    ATTACHED_STANDARD_TOPOLOGY_COUNT,
    ATTEMPTED_STANDARD_TOPOLOGY_COUNT,
    CLASSIFIED_DESIGN_OBJECT_COUNT,
    DECODED_CLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
    DECODED_CLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
    DECODED_CLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
    DECODED_CONSOLIDATED_CHAMFER_COUNT,
    DECODED_CONSOLIDATED_CHAMFER_PARAMETER_POINT_COUNT,
    DECODED_CONSOLIDATED_EDGE_RUN_COUNT,
    DECODED_CONSOLIDATED_EDGE_RUN_ENDPOINT_LOCUS_COUNT,
    DECODED_CONSOLIDATED_EDGE_RUN_SHARED_LOCUS_COUNT,
    DECODED_CONSOLIDATED_EDGE_RUN_SUPPORT_BINDING_COUNT,
    DECODED_CONSOLIDATED_LINE_PROFILE_COUNT,
    DECODED_CONSOLIDATED_PLANE_CARRIER_COUNT,
    DECODED_DESIGN_FIELD_COUNT,
    DECODED_DESIGN_OBJECT_COUNT,
    DECODED_DESIGN_OBJECT_OWNER_LINK_COUNT,
    DECODED_DESIGN_OBJECT_RELATION_COUNT,
    DECODED_DESIGN_REFLEXIVE_FIELD_RELATION_COUNT,
    DECODED_DESIGN_SAME_OBJECT_RELATION_COUNT,
    DECODED_DESIGN_UNOWNED_FIELD_RELATION_COUNT,
    DECODED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
    DECODED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
    DECODED_FORMULA_REFERENCED_RELATION_EXPRESSION_COUNT,
    DECODED_FORMULA_RELATION_COUNT,
    DECODED_LEGACY_ASYNCHRONOUS_RELATION_COUNT,
    DECODED_LEGACY_ENTITY_IDENTITY_COUNT,
    DECODED_LEGACY_ENTITY_RUN_COUNT,
    DECODED_LEGACY_FIELD_COUNT,
    DECODED_LEGACY_IDENTITY_LEAD_81_COUNT,
    DECODED_LEGACY_IDENTITY_LEAD_82_COUNT,
    DECODED_LEGACY_IDENTITY_LEAD_E5_COUNT,
    DECODED_LEGACY_IDENTITY_LEAD_FD_COUNT,
    DECODED_LEGACY_NAMED_VALUE_COUNT,
    DECODED_LEGACY_RELATION_COUNT,
    DECODED_LEGACY_SYNCHRONOUS_RELATION_COUNT,
    DECODED_LEGACY_TEXT_FIELD_COUNT,
    DECODED_LEGACY_TYPED_VALUE_COUNT,
    DECODED_NULL_FORMULA_OUTPUT_COUNT,
    DECODED_NULL_OBJECT_RECORD_REFERENCE_COUNT,
    DECODED_NUMERIC_ENTITY_VALUE_PACKET_COUNT,
    DECODED_NUMERIC_ENTITY_VALUE_PAIR_COUNT,
    DECODED_OBJECT_GRAPH_COUNT,
    DECODED_OBJECT_RECORD_COUNT,
    DECODED_REFERENCE_SIGNATURE_COUNT,
    DECODED_REFERENCE_SIGNATURE_INSTRUCTION_COUNT,
    DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_2_COUNT,
    DECODED_REFERENCE_SIGNATURE_PREFIX_ATOM_35_COUNT,
    DECODED_REFERENCE_SIGNATURE_TOKEN_COUNT,
    DECODED_REFERENCED_RELATION_EXPRESSION_COUNT,
    DECODED_RELATION_EXPRESSION_COUNT,
    DECODED_RESOLVED_FORMULA_OUTPUT_COUNT,
    DECODED_RESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
    DECODED_TYPED_RELATION_EXPRESSION_COUNT,
    DECODED_ZERO_ENTITY_EDGE_STRIDE_ALLOCATION_COUNT,
    DECODED_ZERO_ENTITY_EDGE_STRIDE_COUNT,
    DECODED_ZERO_ENTITY_FACE_BOUND_SUPPORT_RUN_COUNT,
    DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_03_COUNT,
    DECODED_ZERO_ENTITY_FACE_TERMINAL_CONTROL_05_COUNT,
    DECODED_ZERO_ENTITY_FORWARD_LOOP_MEMBER_COUNT,
    DECODED_ZERO_ENTITY_LOOP_CLASS_41_COUNT,
    DECODED_ZERO_ENTITY_LOOP_CLASS_50_COUNT,
    DECODED_ZERO_ENTITY_LOOP_CLASS_C1_COUNT,
    DECODED_ZERO_ENTITY_LOOP_RECORD_COUNT,
    DECODED_ZERO_ENTITY_LOOP_TERMINAL_COUNT,
    DECODED_ZERO_ENTITY_MODEL_MIDPOINT_COUNT,
    DECODED_ZERO_ENTITY_ORIENTED_LOOP_MEMBER_COUNT,
    DECODED_ZERO_ENTITY_ORIENTED_USE_ALLOCATION_COUNT,
    DECODED_ZERO_ENTITY_ORIENTED_USE_COUNT,
    DECODED_ZERO_ENTITY_ORIENTED_USE_PAIR_COUNT,
    DECODED_ZERO_ENTITY_RECORD_COUNT,
    DECODED_ZERO_ENTITY_REVERSED_LOOP_MEMBER_COUNT,
    DECODED_ZERO_ENTITY_SUPPORT_MODEL_CONSTRUCTION_COUNT,
    DECODED_ZERO_ENTITY_SUPPORT_MODEL_CURVE_COUNT,
    DECODED_ZERO_ENTITY_SUPPORT_OCCURRENCE_COUNT,
    DECODED_ZERO_ENTITY_SUPPORT_PCURVE_COUNT,
    DECODED_ZERO_ENTITY_SUPPORT_RUN_COUNT,
    DECODED_ZERO_ENTITY_UV_ENDPOINT_PAIR_COUNT,
    DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_ALLOCATION_COUNT,
    DECODED_ZERO_ENTITY_VERTEX_INCIDENCE_COUNT,
    DECODED_ZERO_ENTITY_VERTEX_OWNER_BINDING_COUNT,
    FULLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT,
    MODELING_OBJECT_GRAPH_COUNT,
    MODELING_OBJECT_RECORD_COUNT,
    PARTIALLY_RESOLVED_CONSOLIDATED_EDGE_RUN_COUNT,
    REFINED_CONSOLIDATED_ANALYTIC_SURFACE_COUNT,
    RESOLVED_OBJECT_STREAM_CLASS_21_PCURVE_SUFFIX_SCALAR_COUNT,
    RESOLVED_OBJECT_STREAM_EXTENDED_LOOP_METADATA_COUNT,
    RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_03_COUNT,
    RESOLVED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_05_COUNT,
    RESOLVED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_05_COUNT,
    RESOLVED_OBJECT_STREAM_UNCOUNTED_FACE_COUNT,
    RETAINED_UNSCOPED_OBJECT_GRAPH_COUNT,
    RETAINED_UNSCOPED_OBJECT_RECORD_COUNT,
    STANDARD_TOPOLOGY_CURVE_SUPPORT_COUNT,
    TRANSFERRED_CONSOLIDATED_LINE_PROFILE_COUNT,
    TRANSFERRED_CONSOLIDATED_REVOLUTION_COUNT,
    TRANSFERRED_FEATURE_COUNT,
    TRANSFERRED_FORMULA_DESIGN_RECORD_COUNT,
    TRANSFERRED_LEGACY_PARAMETER_COUNT,
    TRANSFERRED_OBJECT_STREAM_FACE_COUNT,
    TRANSFERRED_OBJECT_STREAM_LOOP_COUNT,
    TRANSFERRED_PARAMETER_COUNT,
    TRANSFERRED_SKETCH_CONSTRAINT_COUNT,
    TRANSFERRED_SKETCH_COUNT,
    TRANSFERRED_ZERO_ENTITY_WIRE_BODY_COUNT,
    TRANSFERRED_ZERO_ENTITY_OWNED_WIRE_BODY_COUNT,
    TRANSFERRED_ZERO_ENTITY_WIRE_EDGE_COUNT,
    TRANSFERRED_ZERO_ENTITY_WIRE_LOOP_COUNT,
    TRANSFERRED_ZERO_ENTITY_PARAMETRIC_SURFACE_CURVE_COUNT,
    TRANSFERRED_ZERO_ENTITY_WIRE_POINT_COUNT,
    TRANSFERRED_ZERO_ENTITY_SUPPORT_CURVE_COUNT,
    TRANSFERRED_ZERO_ENTITY_WIRE_VERTEX_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_BODY_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_COEDGE_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_EDGE_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_FACE_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_LOOP_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_POINT_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_PCURVE_COUNT,
    TRANSFERRED_ZERO_ENTITY_TOPOLOGY_VERTEX_COUNT,
    TYPED_OBJECT_STREAM_CLASS_21_PCURVE_SUFFIX_SCALAR_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_21_COUNT,
    TYPED_OBJECT_STREAM_EDGE_TERMINAL_CONTROL_2A_COUNT,
    TYPED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_03_COUNT,
    TYPED_OBJECT_STREAM_FACE_TERMINAL_CONTROL_05_COUNT,
    TYPED_OBJECT_STREAM_LOOP_FRAMING_CONTROLS_05_05_COUNT,
    TYPED_OBJECT_STREAM_PARAMETER_INCIDENCE_COUNT,
    TYPED_OBJECT_STREAM_PARAMETER_INCIDENCE_MEMBER_COUNT,
    TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_ROSTER_COUNT,
    TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_ROSTER_MEMBER_COUNT,
    TYPED_OBJECT_STREAM_VERTEX_INCIDENCE_TERMINAL_CONTROL_04_COUNT,
    TYPED_UNRESOLVED_OBJECT_STREAM_FACE_COUNT,
    TYPED_UNRESOLVED_OBJECT_STREAM_LOOP_COUNT,
    UNCLASSIFIED_FORMULA_EXPRESSION_ENTITY_COUNT,
    UNCLASSIFIED_FORMULA_OUTPUT_ENTITY_COUNT,
    UNCLASSIFIED_FORMULA_PARAMETER_DEPENDENCY_CANDIDATE_COUNT,
    UNRESOLVED_CONSOLIDATED_EDGE_RUN_COUNT,
    UNRESOLVED_DESIGN_OWNER_COUNT,
    UNRESOLVED_DESIGN_RECORD_COUNT,
    UNRESOLVED_FORMULA_OUTPUT_COUNT,
    UNRESOLVED_FORMULA_PARAMETER_DEPENDENCY_COUNT,
    UNRESOLVED_OBJECT_RECORD_REFERENCE_COUNT,
    UNRESOLVED_STORAGE_RECORD_COUNT,
    UNRESOLVED_UNREFERENCED_RELATION_EXPRESSION_COUNT,
];

#[cfg(test)]
mod tests {
    use super::ALL;
    use std::collections::BTreeSet;

    #[test]
    fn coverage_keys_are_unique() {
        let unique = ALL
            .iter()
            .map(cadmpeg_ir::report::decode::CoverageKey::as_str)
            .collect::<BTreeSet<_>>();
        assert_eq!(unique.len(), ALL.len());
    }
}
