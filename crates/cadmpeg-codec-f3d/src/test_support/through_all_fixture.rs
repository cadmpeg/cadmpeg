// SPDX-License-Identifier: Apache-2.0
//! A generated design with one cut `Extrude` whose seventh reference slot
//! names the group of its participant body.

use super::streams_fixture::{
    append_body_group, design_metastream_with_records, generated_design_bulkstream,
    generated_design_types, GeneratedDesignMetastreamVariant,
};
use super::timeline_fixture::{append_timeline, TIMELINE_TYPE};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{lp_utf16, push_reference_u64};

const SCOPE: u32 = 1400;
const PROFILE_GROUP: u64 = 1410;
const PROFILE_MEMBER: u64 = 1411;
const START: u64 = 1420;
const TAPER: u64 = 1430;
const BODY_GROUP: u64 = 1450;
const PARTICIPANT_GROUP: u64 = 1500;
const BODY: u64 = 1600;
const PARTICIPANT_ROLE: u64 = 0x0000_0005_0000_0000;

/// The travel fields of the scope.
#[derive(Clone, Copy)]
pub(crate) struct Travel {
    /// `1` for one side, `2` for two sides.
    pub(crate) direction: u32,
    /// The extent value and the control word of each side.
    pub(crate) sides: [(u32, u32); 2],
    /// The target option, `0` or `1` in a two-sided cut.
    pub(crate) target_option: u32,
    /// The value between the extent and the control word of the second side.
    pub(crate) second_prefix: u16,
    /// Whether slot five names a taper owner, which moves the participant
    /// group from scope reference 4 to scope reference 5.
    pub(crate) taper: bool,
}

/// The scope frame of `docs/formats/f3d.md`, "Join or cut scope frame", with
/// the slots and the extent fields of `travel`.
fn scope(travel: Travel) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(b"268");
    out.extend_from_slice(&SCOPE.to_le_bytes());
    out.extend_from_slice(&[0; 9]);
    out.push(1);
    out.extend_from_slice(&[0; 7]);
    for word in [2, travel.direction, 2] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
    for component in [0.0_f64, 0.0, 1.0] {
        out.extend_from_slice(&component.to_le_bytes());
    }
    assert_eq!(out.len(), 70);

    out.extend_from_slice(&[0; 3]);
    push_reference_u64(&mut out, START);
    out.push(0);
    if travel.taper {
        push_reference_u64(&mut out, TAPER);
    } else {
        out.push(0);
    }
    push_reference_u64(&mut out, PARTICIPANT_GROUP);

    let [first, second] = travel.sides;
    out.extend_from_slice(&first.0.to_le_bytes());
    out.push(0);
    out.extend_from_slice(&first.1.to_le_bytes());
    out.extend_from_slice(&travel.target_option.to_le_bytes());
    out.extend_from_slice(&second.0.to_le_bytes());
    out.extend_from_slice(&travel.second_prefix.to_le_bytes());
    out.extend_from_slice(&second.1.to_le_bytes());
    // The side-two taper slot, its separator, the measurement word, and the
    // wall block of a solid result.
    out.extend_from_slice(&[0; 17]);

    out.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut out, PROFILE_GROUP);
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut out, BODY_GROUP);
    lp_utf16(&mut out, "00000000-0000-0000-0000-000000000000");
    out.extend_from_slice(&[0; 3]);

    let mut references = vec![PROFILE_GROUP, PROFILE_MEMBER, START];
    references.extend(travel.taper.then_some(TAPER));
    references.extend([BODY_GROUP, PARTICIPANT_GROUP, BODY]);
    let count = u32::try_from(references.len()).expect("reference count");
    out.extend_from_slice(&count.to_le_bytes());
    for reference in references {
        push_reference_u64(&mut out, reference);
    }
    out.extend_from_slice(&0_u32.to_le_bytes());
    lp_utf16(&mut out, "Extrude");
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&[0; 74]);
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(b"261");
    out.extend_from_slice(&SCOPE.to_le_bytes());
    out
}

/// An archive whose one timeline item is an `Extrude` that cuts with `travel`.
pub(crate) fn f3d_with_cut(smbh: &[u8], travel: Travel) -> Vec<u8> {
    let (mut bulk, mut records) = generated_design_bulkstream();
    let offset = u64::try_from(bulk.len()).expect("scope offset");
    bulk.extend_from_slice(&scope(travel));
    records.push((u64::from(SCOPE), offset));
    append_body_group(&mut bulk, &mut records, SCOPE, PARTICIPANT_ROLE);
    let mut types = generated_design_types(GeneratedDesignMetastreamVariant::RemoveBody);
    append_timeline(&mut bulk, &mut records, types.len(), u64::from(SCOPE));
    types.push(TIMELINE_TYPE);
    let metastream = design_metastream_with_records(&types, &records);
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(smbh, &[], &bulk, &metastream)
}
