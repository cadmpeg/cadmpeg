// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

mod combine_list_prologue;
mod derived_instance;
mod draft_flags;
mod flange;
mod full_rounds;
mod history_admission;
mod labeled_tail;
mod marked_symmetric_revolve;
mod move_scope_matrix;
mod point_direction_work_axes;
mod surfaces;
mod typed_boolean_revolve;

fn parse_revolve_scope(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    record_index: u32,
    stream: &str,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    let class_tag =
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("331".to_owned())
            .unwrap();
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
