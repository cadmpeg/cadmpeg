// SPDX-License-Identifier: Apache-2.0
//! Neutral occurrences and the native carriers that they instantiate.

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;

use cadmpeg_f3d_native::records::feature::assembly_features::DesignComponentOccurrence;
use cadmpeg_f3d_native::records::xref::XrefReference;

/// Native scope of the Design stream that holds the carriers.
pub(crate) const STREAM: &str = "f3d:Design/BulkStream.dat";

pub(crate) fn guid(text: &str) -> cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText {
    text.to_owned().try_into().expect("GUID")
}

pub(crate) fn carrier(record_index: u32) -> DesignComponentOccurrence {
    super::component_occurrence(
        STREAM,
        record_index,
        159,
        "e1ac1a2e-15ee-4bb1-b9ab-1f1b3ec6ad54",
    )
}

/// An external reference whose placement carrier is `carrier_record_index`.
pub(crate) fn xref_reference(carrier_record_index: u64) -> XrefReference {
    super::placed_xref_reference(0, STREAM, carrier_record_index)
}

fn occurrence_id(name: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("f3d:model:occurrence#{name}")).unwrap()
}

/// The occurrence each named nested occurrence sits in.
pub(crate) fn parents(
    pairs: &[(&str, &str)],
) -> std::collections::BTreeMap<OccurrenceId, OccurrenceId> {
    pairs
        .iter()
        .map(|(child, parent)| (occurrence_id(child), occurrence_id(parent)))
        .collect()
}

pub(crate) fn occurrence(name: &str, carrier: &DesignComponentOccurrence) -> Occurrence {
    Occurrence {
        id: occurrence_id(name),
        prototype: cadmpeg_ir::ids::ProductDefinitionId::mint("f3d:model:component#definition")
            .unwrap(),
        transform: Some(cadmpeg_ir::transform::Transform::identity()),
        suppressed: None,
        visible: None,
        excluded_from_bom: None,
        representation: None,
        overrides: Vec::new(),
        name: None,
        native_ref: cadmpeg_ir::native::native_record_id(carrier.id.clone()),
    }
}
