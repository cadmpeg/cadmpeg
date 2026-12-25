// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

mod derived_instance;
mod flange;
mod history_admission;
mod labeled_tail;
mod marked_symmetric_revolve;
mod surfaces;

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
