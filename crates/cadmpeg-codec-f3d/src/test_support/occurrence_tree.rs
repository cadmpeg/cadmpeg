// SPDX-License-Identifier: Apache-2.0
//! Neutral occurrences and the native carriers that they instantiate.

use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;

use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use crate::records::xref::{XrefPlacementSource, XrefReference};

/// Native scope of the Design stream that holds the carriers.
pub(crate) const STREAM: &str = "f3d:Design/BulkStream.dat";

pub(crate) fn guid(text: &str) -> crate::records::mesh::DesignRelaxedGuidText {
    text.to_owned().try_into().expect("GUID")
}

pub(crate) fn carrier(record_index: u32) -> DesignComponentOccurrence {
    DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: format!("{STREAM}:design-component-occurrence#{record_index}"),
        class_tag: crate::records::references::DesignClassTag::try_from("339".to_owned()).unwrap(),
        record_index,
        byte_offset: u64::from(record_index),
        component_record_index: 159,
        component_guid: guid("2ad641b3-9ea3-4e5f-a4da-926c3faeccae"),
        occurrence_guid: guid("e1ac1a2e-15ee-4bb1-b9ab-1f1b3ec6ad54").into(),
        placement: DesignComponentOccurrencePlacement::Explicit {
            ordinal: std::num::NonZeroU32::new(1).unwrap(),
            transform: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
        },
        owner_entity: 6,
    })
    .unwrap()
}

/// An external reference whose placement carrier is `carrier_record_index`.
pub(crate) fn xref_reference(carrier_record_index: u64) -> XrefReference {
    XrefReference {
        id: "f3d:xref:reference#0-occurrence-0".into(),
        ordinal: 0,
        occurrence_ordinal: 0,
        placement_source: Some(XrefPlacementSource {
            frame_bytes: Vec::new().into(),
            occurrence_guid: None,
            stream: STREAM.into(),
            carrier_record_index,
            owner: None,
        }),
        from: "root.f3d".to_owned().try_into().unwrap(),
        relative_path: "part.f3d".to_owned().try_into().unwrap(),
        neutron_role: "role".to_owned().try_into().unwrap(),
        neutron_data: String::new(),
        transform: None,
        current_pose: None,
        operation_pose: None,
        contained_poses: Vec::new(),
        owned_poses: Vec::new(),
        hidden_contained: Vec::new(),
    }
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
