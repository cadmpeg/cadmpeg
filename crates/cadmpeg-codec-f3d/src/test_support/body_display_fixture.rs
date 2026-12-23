// SPDX-License-Identifier: Apache-2.0
//! A generated design whose body-presentation record stores display members.

use super::lp_utf16;
use super::protein_fixture::generated_instance_properties_for;
use super::streams_fixture::{
    design_metastream_with_records, generated_design_bulkstream, generated_design_types,
    GeneratedDesignMetastreamVariant,
};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use crate::records::presentation::BODY_PRESENTATION_TYPE_GUID;

/// The display members and the registration of the body-presentation record.
#[derive(Clone, Copy)]
pub(crate) struct Display {
    pub(crate) version: u32,
    /// The display flag byte.
    pub(crate) flag: u8,
    pub(crate) opacity: f32,
    /// Whether the archive holds the appearance of the body.
    pub(crate) appearance: bool,
}

/// The byte `1`, the display flag, the run of four f64 `-1`, and the opacity.
pub(crate) fn display_members(flag: u8, opacity: f32) -> Vec<u8> {
    let mut members = vec![1, flag];
    for _ in 0..4 {
        members.extend_from_slice(&(-1.0_f64).to_le_bytes());
    }
    members.extend_from_slice(&opacity.to_le_bytes());
    members
}

/// An archive with one body whose body-presentation record stores `display`
/// after its entity header.
pub(crate) fn f3d_with_body_display(smbh: &[u8], display: Display) -> Vec<u8> {
    let (mut bulk, mut records) = generated_design_bulkstream();
    let mut entity_id = Vec::new();
    lp_utf16(&mut entity_id, "0_985");
    let at = bulk
        .windows(entity_id.len())
        .position(|window| window == entity_id)
        .expect("the entity id of the body record")
        + entity_id.len();
    let members = display_members(display.flag, display.opacity);
    bulk.splice(at..at, members.iter().copied());
    for (_, offset) in &mut records {
        if usize::try_from(*offset).expect("record offset") >= at {
            *offset += u64::try_from(members.len()).expect("member length");
        }
    }
    let mut types = generated_design_types(GeneratedDesignMetastreamVariant::Base);
    for row in &mut types {
        if row.0 == BODY_PRESENTATION_TYPE_GUID {
            row.2 = display.version;
        }
    }
    let properties = display
        .appearance
        .then(|| generated_instance_properties_for("11111111-2222-3333-4444-555555555555"));
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        smbh,
        properties.as_slice(),
        &bulk,
        &design_metastream_with_records(&types, &records),
    )
}
