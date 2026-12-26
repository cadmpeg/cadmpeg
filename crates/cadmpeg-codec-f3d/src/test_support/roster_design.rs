// SPDX-License-Identifier: Apache-2.0
//! Designs whose Body container names an owner record of an owner roster.

use cadmpeg_core::decode::u64_from_index;

use super::component_body_fixture::{body_type, container_type, selection_fields, selection_type};
use super::{indexed_header, lp_utf16};
use cadmpeg_f3d_native::records::body_ownership::roster::{
    OWNER_BASE_GUID, OWNER_GUID, ROSTER_GUID,
};
use cadmpeg_f3d_native::records::body_ownership::{COMPONENT_GUID, CONTAINER_BASE_GUID};

pub(crate) const COMPONENT: u32 = 40;
pub(crate) const OTHER_COMPONENT: u32 = 41;
pub(crate) const COMPONENT_CONTEXT: &str = "00000000-0000-4000-8000-000000000040";
const OTHER_COMPONENT_CONTEXT: &str = "00000000-0000-4000-8000-000000000041";
const ROOT_OF_COMPONENT: u64 = 1000;
pub(crate) const ROSTER: u32 = 60;
pub(crate) const OTHER_ROSTER: u32 = 61;
pub(crate) const UNREAD_ROSTER: u32 = 62;
pub(crate) const FIRST_OWNER: u32 = 69;
pub(crate) const OWNER: u32 = 70;
pub(crate) const OTHER_OWNER: u32 = 71;
pub(crate) const LISTED: u32 = 350;
pub(crate) const UNLISTED: u32 = 351;
pub(crate) const CONTAINER: u32 = 501;
pub(crate) const OTHER_CONTAINER: u32 = 502;
pub(crate) const THIRD_CONTAINER: u32 = 503;
const NODE: u32 = 100;
const REMOVAL: u32 = 710;
const SELECTION: u32 = 720;

#[derive(Clone, Copy)]
pub(crate) enum Form {
    Paired,
    Single,
    SingleZero,
}

#[derive(Clone, Copy)]
pub(crate) struct Container {
    pub(crate) record: u32,
    pub(crate) form: Form,
    pub(crate) body: u32,
    pub(crate) owner: u32,
}

pub(crate) const NAMES_OWNER: Container = Container {
    record: CONTAINER,
    form: Form::Paired,
    body: LISTED,
    owner: OWNER,
};

pub(crate) const fn second_container(record: u32, body: u32, owner: u32) -> Container {
    Container {
        record,
        form: Form::Paired,
        body,
        owner,
    }
}

#[derive(Clone)]
pub(crate) struct RosterDesign {
    pub(crate) containers: Vec<Container>,
    pub(crate) back_reference: Option<u32>,
    pub(crate) owner_module: &'static str,
    pub(crate) owner_base: &'static str,
    pub(crate) roster_module: &'static str,
    pub(crate) roster_base: &'static str,
    pub(crate) unread_roster: bool,
    pub(crate) naming_spaces: bool,
    /// A `RemoveBody` scope selects the browser node of `UNLISTED`.
    pub(crate) removes_unlisted: bool,
    pub(crate) selectors: [u64; 2],
    pub(crate) owner_container: u32,
    pub(crate) owner_roster: u32,
    pub(crate) owner_padding: usize,
    pub(crate) owner_version: u32,
    pub(crate) roster_version: u32,
    pub(crate) roster_count: u32,
    pub(crate) roster_owners: Vec<u32>,
    pub(crate) roster_target: u32,
    pub(crate) other_roster: Option<(Vec<u32>, u32)>,
    pub(crate) component_links: usize,
}

impl Default for RosterDesign {
    fn default() -> Self {
        Self {
            containers: vec![NAMES_OWNER],
            back_reference: None,
            owner_module: "Fusion",
            owner_base: OWNER_BASE_GUID,
            roster_module: "Fusion",
            roster_base: CONTAINER_BASE_GUID,
            unread_roster: false,
            naming_spaces: false,
            removes_unlisted: false,
            selectors: [0, 1],
            owner_container: CONTAINER,
            owner_roster: ROSTER,
            owner_padding: 0,
            owner_version: 1,
            roster_version: 0,
            roster_count: 2,
            roster_owners: vec![FIRST_OWNER, OWNER],
            roster_target: COMPONENT,
            other_roster: None,
            component_links: 1,
        }
    }
}

fn local(bulk: &mut Vec<u8>, target: u32) {
    bulk.push(1);
    bulk.extend_from_slice(&u64::from(target).to_le_bytes());
    bulk.extend_from_slice(&[0, 0]);
}

fn container_record(bulk: &mut Vec<u8>, container: Container) {
    let Container {
        record,
        form,
        body,
        owner,
    } = container;
    indexed_header(bulk, *b"260", record);
    bulk.extend_from_slice(&[7; 9]);
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    local(bulk, body);
    match form {
        Form::Paired => {
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            local(bulk, body);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
        }
        Form::SingleZero => bulk.extend_from_slice(&0_u32.to_le_bytes()),
        Form::Single => {}
    }
    local(bulk, owner);
}

fn owner_record(bulk: &mut Vec<u8>, record: u32, container: u32, roster: u32) {
    indexed_header(bulk, *b"261", record);
    bulk.extend_from_slice(&[0; 8]);
    bulk.extend_from_slice(&[1, 1, 0, 0, 0]);
    local(bulk, 2);
    bulk.extend_from_slice(&[0; 8]);
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    local(bulk, container);
    for target in [3, 4, 5] {
        local(bulk, target);
    }
    bulk.extend_from_slice(&0_u32.to_le_bytes());
    paired_header(bulk, record);
    local(bulk, roster);
}

fn component_record(
    bulk: &mut Vec<u8>,
    record: u32,
    roster: u32,
    links: usize,
    naming_space: Option<&str>,
) {
    indexed_header(bulk, *b"259", record);
    if let Some(context) = naming_space {
        bulk.push(1);
        bulk.extend_from_slice(&(u64::from(record) + ROOT_OF_COMPONENT).to_le_bytes());
        bulk.extend_from_slice(&[0; 2]);
        lp_utf16(bulk, context);
    }
    bulk.extend_from_slice(&[7; 5]);
    for _ in 0..links {
        local(bulk, roster);
    }
    bulk.push(7);
}

fn paired_header(bulk: &mut Vec<u8>, record: u32) {
    indexed_header(bulk, *b"273", record);
    bulk.extend_from_slice(&[0; 9]);
}

fn roster_record(bulk: &mut Vec<u8>, record: u32, count: u32, owners: &[u32], component: u32) {
    indexed_header(bulk, *b"262", record);
    bulk.extend_from_slice(&[0; 10]);
    bulk.push(1);
    bulk.extend_from_slice(&1_u32.to_le_bytes());
    paired_header(bulk, record);
    bulk.extend_from_slice(&count.to_le_bytes());
    for owner in owners {
        local(bulk, *owner);
    }
    local(bulk, component);
}

impl RosterDesign {
    pub(crate) fn streams(&self, blob: &str) -> (Vec<u8>, Vec<u8>) {
        let mut bulk = Vec::new();
        let mut records = Vec::new();
        let mut start = |bulk: &Vec<u8>, record: u32| {
            records.push((u64::from(record), u64_from_index(bulk.len())));
        };
        start(&bulk, 900);
        indexed_header(&mut bulk, *b"256", 900);
        bulk.extend_from_slice(&[0; 10]);
        bulk.extend_from_slice(&2_u32.to_le_bytes());
        for (selector, entity) in self.selectors.into_iter().zip([LISTED, UNLISTED]) {
            bulk.extend_from_slice(&selector.to_le_bytes());
            bulk.extend_from_slice(&u64::from(entity).to_le_bytes());
        }
        bulk.extend_from_slice(&1793_u64.to_le_bytes());
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bulk, blob);
        start(&bulk, NODE);
        indexed_header(&mut bulk, *b"257", NODE);
        bulk.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bulk, "11111111-2222-8333-A444-000000000100");
        bulk.extend_from_slice(&[1, 1]);
        local(&mut bulk, UNLISTED);
        for body in [LISTED, UNLISTED] {
            start(&bulk, body);
            indexed_header(&mut bulk, *b"258", body);
            if let Some(container) = self.back_reference.filter(|_| body == LISTED) {
                local(&mut bulk, container);
            }
        }
        start(&bulk, COMPONENT);
        let naming_space = |context| self.naming_spaces.then_some(context);
        component_record(
            &mut bulk,
            COMPONENT,
            ROSTER,
            self.component_links,
            naming_space(COMPONENT_CONTEXT),
        );
        start(&bulk, OTHER_COMPONENT);
        component_record(
            &mut bulk,
            OTHER_COMPONENT,
            OTHER_ROSTER,
            1,
            naming_space(OTHER_COMPONENT_CONTEXT),
        );
        start(&bulk, ROSTER);
        roster_record(
            &mut bulk,
            ROSTER,
            self.roster_count,
            &self.roster_owners,
            self.roster_target,
        );
        if let Some((owners, component)) = &self.other_roster {
            start(&bulk, OTHER_ROSTER);
            let count = u32::try_from(owners.len()).unwrap();
            roster_record(&mut bulk, OTHER_ROSTER, count, owners, *component);
        }
        start(&bulk, OWNER);
        owner_record(&mut bulk, OWNER, self.owner_container, self.owner_roster);
        bulk.resize(bulk.len() + self.owner_padding, 0);
        start(&bulk, OTHER_OWNER);
        owner_record(&mut bulk, OTHER_OWNER, OTHER_CONTAINER, OTHER_ROSTER);
        for container in &self.containers {
            start(&bulk, container.record);
            container_record(&mut bulk, *container);
        }
        if self.removes_unlisted {
            start(&bulk, REMOVAL);
            indexed_header(&mut bulk, *b"264", REMOVAL);
            bulk.extend_from_slice(&[0; 9]);
            start(&bulk, SELECTION);
            indexed_header(&mut bulk, *b"265", SELECTION);
            selection_fields(&mut bulk, SELECTION, NODE..NODE + 1, |bulk, target, _| {
                local(bulk, u32::try_from(target).unwrap());
            });
            local(&mut bulk, REMOVAL);
        }
        let bodies = [u64::from(LISTED), u64::from(UNLISTED)];
        let owners = [u64::from(OWNER), u64::from(OTHER_OWNER)];
        let containers = self
            .containers
            .iter()
            .map(|container| u64::from(container.record))
            .collect::<Vec<_>>();
        let mut rosters = vec![u64::from(ROSTER)];
        rosters.extend(self.other_roster.iter().map(|_| u64::from(OTHER_ROSTER)));
        rosters.extend(self.unread_roster.then_some(u64::from(UNREAD_ROSTER)));
        let components = [u64::from(COMPONENT), u64::from(OTHER_COMPONENT)];
        let roots = components.map(|record| record + ROOT_OF_COMPONENT);
        let nodes = [u64::from(NODE)];
        let removals = [u64::from(REMOVAL)];
        let selections = [u64::from(SELECTION)];
        let mut types = vec![
            (
                crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
                "Body",
                &[900][..],
            ),
            (
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_GUID,
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_BASE_TYPE_GUID,
                cadmpeg_f3d_native::records::presentation::BROWSER_NODE_TYPE_VERSION,
                "Fusion",
                &nodes[..],
            ),
            (
                body_type().0,
                body_type().1,
                body_type().2,
                body_type().3,
                &bodies[..],
            ),
            (
                COMPONENT_GUID,
                CONTAINER_BASE_GUID,
                16,
                "Component",
                &components[..],
            ),
            container_type(&containers),
            (
                OWNER_GUID,
                self.owner_base,
                self.owner_version,
                self.owner_module,
                &owners[..],
            ),
            (
                ROSTER_GUID,
                self.roster_base,
                self.roster_version,
                self.roster_module,
                &rosters[..],
            ),
            (
                "00000000-0000-4000-8000-000000000011",
                "21F379C8-CAFD-4985-B461-767673A4C502",
                2,
                "Component",
                if self.naming_spaces { &roots[..] } else { &[] },
            ),
        ];
        if self.removes_unlisted {
            types.push((
                crate::design::decode::body_consumers::REMOVE_BODY_TYPE_GUID,
                "2EDC2536-D95B-4469-8ACA-DC07124D9C43",
                1,
                "Fusion",
                &removals[..],
            ));
            types.push(selection_type(&selections));
        }
        let metadata =
            crate::test_support::streams_fixture::design_metastream_with_records(&types, &records);
        (bulk, metadata)
    }
}
