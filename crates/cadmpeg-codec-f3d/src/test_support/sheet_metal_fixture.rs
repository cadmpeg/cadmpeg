// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a sheet-metal scope under a
//! sheet-metal rule.

use super::push_reference_u64;
use super::record_archive::RecordArchive;
use super::sheet_metal_rule::{Rule, ALLOWANCE_GUID, RULE_GUID};
use cadmpeg_f3d_native::records::sheet_metal_settings::{PRESENTATION_GUID, SETTINGS_GUID};

const OPERATION_GUID: &str = "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C";
const UNFOLD_GUID: &str = "EC187027-FF97-48A3-8031-F923807E630B";
const GROUP_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const WRAPPER_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";
const OWNER_GUID: &str = "D91D429C-1BB5-4640-B49F-69AF14F463E9";
const CARRIER_GUID: &str = "CAA55628-037B-4D01-9C74-26118F70B63E";
const OVERRIDE_GUID: &str = "9C4242C5-68AE-4C93-B839-AA1989258D06";
const ENTITY_SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";
const CURVE_IDENTITY_GUID: &str = "E2CEFD18-D755-4E09-8E7F-953A2F6D43F8";

pub(crate) const SCOPE: u32 = 1500;
pub(crate) const SETTINGS: u32 = 1510;
const PRESENTATION: u32 = 1511;
const BEND_GROUP: u32 = 1520;
const STATIONARY_GROUP: u32 = 1521;
const WRAPPER: u32 = 1522;
const NO_OVERRIDE: [u8; 13] = [0; 13];
pub(crate) const ALONG_OWNER: u32 = 1530;
pub(crate) const AGAINST_OWNER: u32 = 1531;
pub(crate) const PROFILE_GROUP: u32 = 1532;
const CARRIER: u32 = 1533;
const SECOND_GROUP: u32 = 1534;
const OVERRIDE: u32 = 1535;
const PICK: u32 = 1540;
/// The entity container that the picks of a contour flange name.
pub(crate) const PICKED_SKETCH: u64 = 1550;

pub(crate) fn append_settings(records: &mut RecordArchive, rule: Rule) {
    append_controlled_settings(records, rule, NO_OVERRIDE);
}

fn append_controlled_settings(records: &mut RecordArchive, rule: Rule, controls: [u8; 13]) {
    let mut settings = vec![0; 10];
    settings.extend_from_slice(&controls);
    push_reference_u64(&mut settings, u64::from(rule.index));
    settings.extend_from_slice(&[0; 2]);
    push_reference_u64(&mut settings, u64::from(PRESENTATION));
    settings.push(0);
    push_reference_u64(&mut settings, u64::from(SCOPE));
    let mut tail = vec![0; 8];
    push_reference_u64(&mut tail, u64::from(SCOPE));
    records.append((SETTINGS_GUID, 3), SETTINGS, &settings, &tail);
    records.append((PRESENTATION_GUID, 1), PRESENTATION, &[0; 10], &[]);
    records.append((RULE_GUID, rule.version), rule.index, &rule.body(), &[]);
    let allowance = rule.allowance_body();
    records.append_unpaired((ALLOWANCE_GUID, 0), rule.allowance_index, &allowance);
}

pub(crate) fn f3d_with_edge_flange(smbh: &[u8], rule: Rule) -> Vec<u8> {
    f3d_with_controlled_edge_flange(smbh, rule, NO_OVERRIDE)
}

pub(crate) fn f3d_with_controlled_edge_flange(
    smbh: &[u8],
    rule: Rule,
    controls: [u8; 13],
) -> Vec<u8> {
    let mut records = RecordArchive::new();
    let mut body = vec![0; 9];
    body.push(1);
    body.extend_from_slice(&[0; 64]);
    body.extend_from_slice(&3_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    push_reference_u64(&mut body, u64::from(SETTINGS));
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&[0; 2]);
    body.extend_from_slice(&4_u32.to_le_bytes());
    body.extend_from_slice(&[0; 11]);
    body.extend_from_slice(&rule.thickness.to_le_bytes());
    body.extend_from_slice(&2_u32.to_le_bytes());
    body.extend_from_slice(&[0; 6]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    body.extend_from_slice(&[0; 12]);
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    records.append_scope((OPERATION_GUID, 7), SCOPE, &body, &[SETTINGS], "EdgeFlange");
    append_controlled_settings(&mut records, rule, controls);
    records.finish(smbh, SCOPE)
}

pub(crate) fn f3d_with_unfold(smbh: &[u8], rule: Rule) -> Vec<u8> {
    let mut records = RecordArchive::new();
    records.class(GROUP_GUID, 1, &[BEND_GROUP, STATIONARY_GROUP]);
    records.class(WRAPPER_GUID, 0, &[WRAPPER]);
    let mut body = vec![0; 11];
    for reference in [BEND_GROUP, SETTINGS, WRAPPER, STATIONARY_GROUP] {
        push_reference_u64(&mut body, u64::from(reference));
    }
    let references = [BEND_GROUP, STATIONARY_GROUP, SETTINGS];
    records.append_scope((UNFOLD_GUID, 0), SCOPE, &body, &references, "Unfold");
    append_settings(&mut records, rule);
    records.finish(smbh, SCOPE)
}

#[derive(Clone, Copy)]
pub(crate) struct ContourFlange {
    pub(crate) symmetric: u8,
    pub(crate) two_sides: u8,
    pub(crate) second_side: u8,
    pub(crate) centered: u8,
    pub(crate) direction: [f64; 3],
    pub(crate) against_owner: bool,
    pub(crate) bend_radius_override: bool,
    pub(crate) control: u32,
    pub(crate) flip: u8,
    /// The curves that the profile group names, each by a selection of its own.
    pub(crate) picks: &'static [u64],
}

impl ContourFlange {
    pub(crate) const PLAIN: Self = Self {
        symmetric: 0,
        two_sides: 0,
        second_side: 0,
        centered: 0,
        direction: [0.0; 3],
        against_owner: false,
        bend_radius_override: false,
        control: 1,
        flip: 0,
        picks: &[],
    };

    fn body(self, thickness: f64) -> Vec<u8> {
        let word = |body: &mut Vec<u8>, value: u32| body.extend_from_slice(&value.to_le_bytes());
        let mut body = vec![0; 9];
        body.push(1);
        word(&mut body, 0);
        body.push(1);
        word(&mut body, 4);
        word(&mut body, self.control);
        body.extend_from_slice(&[0; 9]);
        body.extend([
            self.symmetric,
            self.two_sides,
            self.second_side,
            self.centered,
        ]);
        for component in self.direction {
            body.extend_from_slice(&component.to_le_bytes());
        }
        if self.against_owner {
            push_reference_u64(&mut body, u64::from(AGAINST_OWNER));
        } else {
            body.push(0);
        }
        push_reference_u64(&mut body, u64::from(ALONG_OWNER));
        word(&mut body, 1);
        body.extend_from_slice(&[0; 4]);
        push_reference_u64(&mut body, u64::from(SETTINGS));
        word(&mut body, 1);
        body.extend_from_slice(&[0; 2]);
        word(&mut body, 2);
        body.push(self.flip);
        body.extend_from_slice(&[0; 9]);
        push_reference_u64(&mut body, u64::from(CARRIER));
        body.extend_from_slice(&thickness.to_le_bytes());
        word(&mut body, 2);
        body.extend_from_slice(&[0; 10]);
        word(&mut body, 1);
        push_reference_u64(&mut body, u64::from(PROFILE_GROUP));
        word(&mut body, 0);
        word(&mut body, 1);
        push_reference_u64(&mut body, u64::from(SECOND_GROUP));
        body.extend_from_slice(&[0; 8]);
        body
    }
}

fn append_picks(records: &mut RecordArchive, picks: &[u64]) {
    let members = (PICK..).step_by(4).zip(picks).collect::<Vec<_>>();
    let mut group = vec![0; 10];
    let count = u32::try_from(members.len()).expect("the pick count");
    group.extend_from_slice(&count.to_le_bytes());
    for (member, _) in &members {
        push_reference_u64(&mut group, u64::from(*member));
    }
    records.append_unpaired((GROUP_GUID, 1), PROFILE_GROUP, &group);
    for (member, curve) in members {
        let identity = member + 3;
        let mut selection = vec![0; 10];
        push_reference_u64(&mut selection, u64::from(identity));
        records.append_unpaired((ENTITY_SELECTION_GUID, 1), member, &selection);
        let mut body = vec![0; 18];
        body.extend_from_slice(&PICKED_SKETCH.to_le_bytes());
        body.extend_from_slice(&curve.to_le_bytes());
        records.append_unpaired((CURVE_IDENTITY_GUID, 0), identity, &body);
    }
}

pub(crate) fn f3d_with_contour_flange(
    smbh: &[u8],
    version: u32,
    flange: ContourFlange,
    rule: Rule,
) -> Vec<u8> {
    let mut records = RecordArchive::new();
    if flange.picks.is_empty() {
        records.class(GROUP_GUID, 1, &[PROFILE_GROUP]);
    } else {
        append_picks(&mut records, flange.picks);
    }
    records.class(GROUP_GUID, 1, &[SECOND_GROUP]);
    records.class(CARRIER_GUID, 0, &[CARRIER]);
    records.class(OWNER_GUID, 0, &[ALONG_OWNER]);
    let mut references = vec![PROFILE_GROUP, ALONG_OWNER, CARRIER, SETTINGS];
    if flange.against_owner {
        records.class(OWNER_GUID, 0, &[AGAINST_OWNER]);
        references.push(AGAINST_OWNER);
    }
    if flange.bend_radius_override {
        records.class(OVERRIDE_GUID, 0, &[OVERRIDE]);
        references.push(OVERRIDE);
    }
    let body = flange.body(rule.thickness);
    records.append_scope(
        (OPERATION_GUID, version),
        SCOPE,
        &body,
        &references,
        "ContourFlange",
    );
    append_settings(&mut records, rule);
    records.finish(smbh, SCOPE)
}
