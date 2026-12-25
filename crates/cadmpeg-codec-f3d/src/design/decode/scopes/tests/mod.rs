// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

mod assembly;
mod assembly_variable_reference;
mod chamfer_sets;
mod combine;
mod combine_legacy_external;
mod combine_reference_prologues;
mod component_pattern;
mod copy_paste_bodies;
mod derived_instance;
mod draft_flags;
mod extended_thread;
mod fillet_sets;
mod fixed_extrude_lanes;
mod fixed_kind_operations;
mod fixed_kind_tail;
mod fixed_scalar_frames;
mod flange;
mod full_rounds;
mod history_admission;
mod labeled_tail;
mod legacy_class_397;
mod legacy_frames;
mod legacy_work_planes;
mod marked_symmetric_revolve;
mod move_reference_forms;
mod move_transform;
mod named_empty_label;
mod named_variable_tail;
mod offset_faces;
mod point_direction_work_axes;
mod referenced_revolve;
mod remove_body_named_tail;
mod scale;
mod shell_wall_slots;
mod surface_offset_groups;
mod surfaces;
mod symmetric_boolean_revolve;
mod thicken;
mod thread;
mod thread_class;
mod to_object_revolve;
mod typed_references;
mod typed_result_bodies;

fn read_work_axis(
    bytes: &[u8],
    scope: &crate::records::feature::scope::DesignParameterScope,
) -> crate::records::feature::work_axes::DesignWorkAxisConstruction {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, source) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let mut parts = Vec::new();
    let evidence = super::work_axes::decode_work_axis(
        &ctx,
        source,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        scope,
        "test/BulkStream.dat",
        super::work_axes::WorkAxisRegistrations {
            entities: &crate::design::decode::meta::StreamTypes::default(),
            classes: &std::collections::HashMap::new(),
        },
        &mut parts,
    )
    .unwrap();
    assert!(parts.is_empty());
    evidence
}

/// The class-331 Revolve scope `record_index` at offset 0 of `bytes`, owned by
/// `stream`.
fn parse_revolve_scope(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    record_index: u32,
    stream: &str,
) -> crate::records::feature::scope::DesignParameterScope {
    let class_tag = crate::records::references::DesignClassTag::try_from("331".to_owned()).unwrap();
    let mut scope = super::parameter_scope::parse_parameter_scope_with_type_guid(
        bytes,
        records,
        record_index,
        &class_tag,
        0,
        Some("E3849A15-2FC6-42A0-AF3A-2F1D7273B406"),
    )
    .unwrap()
    .expect("Revolve scope");
    scope.id = format!("{stream}:design-parameter-scope#0");
    scope
}

mod fixed_kind_path_operations;
mod fixed_kind_tail_operations;

fn move_transform_types<'a>(
    row: &'a crate::records::entity_header::SegmentType,
    tags: &[u32],
) -> std::collections::HashMap<u32, &'a crate::records::entity_header::SegmentType> {
    tags.iter().map(|&tag| (tag, row)).collect()
}
