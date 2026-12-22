// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use cadmpeg_core::decode::u64_from_index;
use zip::CompressionMethod;

use crate::records::bodies::DesignBodyBinding;
use crate::records::body_ownership::roster::{OWNER_BASE_GUID, OWNER_GUID, ROSTER_GUID};
use crate::records::body_ownership::{COMPONENT_GUID, CONTAINER_BASE_GUID};
use crate::records::presentation::BODY_PRESENTATION_TYPE_GUID;
use crate::test_support::component_body_fixture::{body_type, container_type};
use crate::test_support::{indexed_header, lp_utf16};

const COMPONENT: u32 = 40;
const OTHER_COMPONENT: u32 = 41;
const ROSTER: u32 = 60;
const OTHER_ROSTER: u32 = 61;
const UNREAD_ROSTER: u32 = 62;
const FIRST_OWNER: u32 = 69;
const OWNER: u32 = 70;
const OTHER_OWNER: u32 = 71;
const LISTED: u32 = 350;
const UNLISTED: u32 = 351;
const CONTAINER: u32 = 501;
const OTHER_CONTAINER: u32 = 502;
const THIRD_CONTAINER: u32 = 503;

#[derive(Clone, Copy)]
enum Form {
    Paired,
    Single,
    SingleZero,
    InlineTyped,
}

/// A Body container that lists one body and names one owner.
#[derive(Clone, Copy)]
struct Container {
    record: u32,
    form: Form,
    body: u32,
    owner: u32,
}

const NAMES_OWNER: Container = Container {
    record: CONTAINER,
    form: Form::Paired,
    body: LISTED,
    owner: OWNER,
};

const fn second_container(record: u32, body: u32, owner: u32) -> Container {
    Container {
        record,
        form: Form::Paired,
        body,
        owner,
    }
}

/// One Body container that names an owner record, and the records that join
/// that owner to a component definition.
#[derive(Clone)]
struct RosterDesign {
    containers: Vec<Container>,
    /// The Body container that the listed body's own record names.
    back_reference: Option<u32>,
    owner_module: &'static str,
    owner_base: &'static str,
    roster_module: &'static str,
    roster_base: &'static str,
    unread_roster: bool,
    owner_container: u32,
    owner_roster: u32,
    owner_padding: usize,
    owner_version: u32,
    roster_version: u32,
    roster_count: u32,
    roster_owners: Vec<u32>,
    roster_target: u32,
    other_roster: Option<(Vec<u32>, u32)>,
    component_links: usize,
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

fn typed(bulk: &mut Vec<u8>, target: u32, guid: &str) {
    bulk.push(1);
    bulk.extend_from_slice(&u64::from(target).to_le_bytes());
    bulk.extend_from_slice(&36_u32.to_le_bytes());
    bulk.extend_from_slice(guid.as_bytes());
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
    if matches!(form, Form::InlineTyped) {
        typed(bulk, body, BODY_PRESENTATION_TYPE_GUID);
        typed(bulk, owner, COMPONENT_GUID);
        return;
    }
    local(bulk, body);
    match form {
        Form::Paired => {
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            local(bulk, body);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
        }
        Form::SingleZero => bulk.extend_from_slice(&0_u32.to_le_bytes()),
        Form::Single | Form::InlineTyped => {}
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

fn component_record(bulk: &mut Vec<u8>, record: u32, roster: u32, links: usize) {
    indexed_header(bulk, *b"259", record);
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
    fn streams(&self, blob: &str) -> (Vec<u8>, Vec<u8>) {
        let mut bulk = Vec::new();
        let mut records = Vec::new();
        let mut start = |bulk: &Vec<u8>, record: u32| {
            records.push((u64::from(record), u64_from_index(bulk.len())));
        };
        start(&bulk, 900);
        indexed_header(&mut bulk, *b"256", 900);
        bulk.extend_from_slice(&[0; 10]);
        bulk.extend_from_slice(&2_u32.to_le_bytes());
        for (selector, entity) in [(0_u64, LISTED), (1, UNLISTED)] {
            bulk.extend_from_slice(&selector.to_le_bytes());
            bulk.extend_from_slice(&u64::from(entity).to_le_bytes());
        }
        bulk.extend_from_slice(&1793_u64.to_le_bytes());
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bulk, blob);
        start(&bulk, 100);
        indexed_header(&mut bulk, *b"257", 100);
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
        component_record(&mut bulk, COMPONENT, ROSTER, self.component_links);
        start(&bulk, OTHER_COMPONENT);
        component_record(&mut bulk, OTHER_COMPONENT, OTHER_ROSTER, 1);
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
        let types = [
            (
                crate::design::body::BODY_MAP_CARRIER_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID,
                crate::design::body::BODY_MAP_CARRIER_TYPE_VERSION,
                "Body",
                &[900][..],
            ),
            (
                crate::records::presentation::BROWSER_NODE_TYPE_GUID,
                crate::records::presentation::BROWSER_NODE_BASE_TYPE_GUID,
                crate::records::presentation::BROWSER_NODE_TYPE_VERSION,
                "Fusion",
                &[100][..],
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
                &[40, 41][..],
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
        ];
        let metadata =
            crate::test_support::streams_fixture::design_metastream_with_records(&types, &records);
        (bulk, metadata)
    }

    fn bindings(&self) -> Vec<DesignBodyBinding> {
        const PREFIX: &str = "FusionAssetName[Active]/Design1/";
        const BLOB: &str = "BREP.synthetic.smbh";
        let (bulk, metadata) = self.streams(BLOB);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = crate::zip_write::file_options(CompressionMethod::Stored);
        crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
        for (name, bytes) in [
            (format!("{PREFIX}BulkStream.dat"), &bulk[..]),
            (format!("{PREFIX}MetaStream.dat"), &metadata[..]),
            (
                format!("FusionAssetName[Active]/Breps.BlobParts/{BLOB}"),
                &[0][..],
            ),
        ] {
            zip.start_file(name, stored).unwrap();
            zip.write_all(bytes).unwrap();
        }
        let archive = zip.finish().unwrap().into_inner();
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            super::super::body::decode_design_body_bindings(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                None,
                &[],
                &std::collections::BTreeSet::new(),
            )
            .unwrap()
        })
    }

    fn listed_owner(&self) -> Option<u64> {
        let bindings = self.bindings();
        assert_eq!(bindings.len(), 2);
        // The hidden pair that no list names stays in the current model.
        assert!(bindings.iter().all(|binding| !binding.history_only));
        let binding = bindings
            .iter()
            .find(|binding| binding.entity_suffix == u64::from(LISTED))
            .unwrap();
        assert_eq!(
            binding.component_owner_unresolved,
            binding.component_owner.is_none()
        );
        binding
            .component_owner
            .as_ref()
            .and_then(|owner| owner.component_for(u64::from(LISTED)))
    }
}

#[test]
fn a_container_owner_takes_the_component_definition_of_its_roster() {
    for form in [Form::Paired, Form::Single, Form::SingleZero] {
        let design = RosterDesign {
            containers: vec![Container {
                form,
                ..NAMES_OWNER
            }],
            ..Default::default()
        };
        assert_eq!(design.listed_owner(), Some(u64::from(COMPONENT)));
        let bindings = design.bindings();
        let owner = bindings
            .iter()
            .find_map(|binding| binding.component_owner.as_ref())
            .unwrap();
        let roster = owner.roster.as_ref().unwrap();
        assert_eq!(roster.record_index, u64::from(ROSTER));
        assert_eq!(roster.owner(), Some(u64::from(OWNER)));
        assert_eq!(owner.container_record_index, u64::from(CONTAINER));
    }
}

#[test]
fn a_container_owner_without_every_link_leaves_its_bodies_unresolved() {
    let valid = RosterDesign::default();
    for (case, design) in [
        (
            "the owner names another container",
            RosterDesign {
                owner_container: OTHER_CONTAINER,
                ..valid.clone()
            },
        ),
        (
            "the owner names another roster",
            RosterDesign {
                owner_roster: OTHER_ROSTER,
                ..valid.clone()
            },
        ),
        (
            "the owner record has another length",
            RosterDesign {
                owner_padding: 1,
                ..valid.clone()
            },
        ),
        (
            "the owner has another version",
            RosterDesign {
                owner_version: 2,
                ..valid.clone()
            },
        ),
        (
            "the owner has another module",
            RosterDesign {
                owner_module: "Body",
                ..valid.clone()
            },
        ),
        (
            "the owner has another base type",
            RosterDesign {
                owner_base: CONTAINER_BASE_GUID,
                ..valid.clone()
            },
        ),
        (
            "the roster has another module",
            RosterDesign {
                roster_module: "Body",
                ..valid.clone()
            },
        ),
        (
            "the roster has another base type",
            RosterDesign {
                roster_base: OWNER_BASE_GUID,
                ..valid.clone()
            },
        ),
        (
            "an inline-typed reference names the owner as a component definition",
            RosterDesign {
                containers: vec![Container {
                    form: Form::InlineTyped,
                    ..NAMES_OWNER
                }],
                ..valid.clone()
            },
        ),
        (
            "the list of a second roster is unread",
            RosterDesign {
                other_roster: Some((vec![OTHER_OWNER, OTHER_OWNER], UNLISTED)),
                ..valid.clone()
            },
        ),
        (
            "a registered roster has no record",
            RosterDesign {
                unread_roster: true,
                ..valid.clone()
            },
        ),
        (
            "the roster has another version",
            RosterDesign {
                roster_version: 1,
                ..valid.clone()
            },
        ),
        (
            "the roster count disagrees with its list",
            RosterDesign {
                roster_count: 1,
                ..valid.clone()
            },
        ),
        (
            "the roster does not list the owner",
            RosterDesign {
                roster_owners: vec![FIRST_OWNER, OTHER_OWNER],
                ..valid.clone()
            },
        ),
        (
            "the roster lists the owner twice",
            RosterDesign {
                roster_owners: vec![OWNER, OWNER],
                ..valid.clone()
            },
        ),
        (
            "the roster names no component definition",
            RosterDesign {
                roster_target: LISTED,
                ..valid.clone()
            },
        ),
        (
            "a second roster lists the owner",
            RosterDesign {
                other_roster: Some((vec![OWNER], UNLISTED)),
                ..valid.clone()
            },
        ),
        (
            "a second roster names the component definition",
            RosterDesign {
                other_roster: Some((vec![OTHER_OWNER], COMPONENT)),
                ..valid.clone()
            },
        ),
        (
            "the component definition does not name the roster",
            RosterDesign {
                component_links: 0,
                ..valid.clone()
            },
        ),
        (
            "the component definition names the roster twice",
            RosterDesign {
                component_links: 2,
                ..valid.clone()
            },
        ),
    ] {
        assert_eq!(design.listed_owner(), None, "{case}");
    }
}

#[test]
fn an_unrelated_roster_does_not_change_the_owner() {
    let design = RosterDesign {
        other_roster: Some((vec![OTHER_OWNER], UNLISTED)),
        ..Default::default()
    };
    assert_eq!(design.listed_owner(), Some(u64::from(COMPONENT)));
}

/// The design of the default roster with a second container before or after
/// the first.
fn beside(second: Container) -> [RosterDesign; 2] {
    [vec![NAMES_OWNER, second], vec![second, NAMES_OWNER]].map(|containers| RosterDesign {
        containers,
        ..Default::default()
    })
}

fn assumed(design: &RosterDesign) -> bool {
    design
        .bindings()
        .iter()
        .filter(|binding| binding.entity_suffix == u64::from(LISTED))
        .filter_map(|binding| binding.component_owner.as_ref())
        .any(|owner| owner.roster.is_some())
}

#[test]
fn a_direct_owner_outranks_a_roster_owner_in_either_record_order() {
    for component in [COMPONENT, OTHER_COMPONENT] {
        for design in beside(second_container(OTHER_CONTAINER, LISTED, component)) {
            assert_eq!(design.listed_owner(), Some(u64::from(component)));
            assert!(!assumed(&design));
        }
    }
}

#[test]
fn a_roster_owner_does_not_settle_two_direct_owners() {
    let design = RosterDesign {
        containers: vec![
            second_container(OTHER_CONTAINER, LISTED, COMPONENT),
            second_container(THIRD_CONTAINER, LISTED, OTHER_COMPONENT),
            NAMES_OWNER,
        ],
        ..Default::default()
    };
    assert_eq!(design.listed_owner(), None);
}

#[test]
fn two_rosters_that_give_a_body_different_components_leave_it_unresolved() {
    for design in beside(second_container(OTHER_CONTAINER, LISTED, OTHER_OWNER)) {
        let design = RosterDesign {
            other_roster: Some((vec![OTHER_OWNER], OTHER_COMPONENT)),
            ..design
        };
        assert_eq!(design.listed_owner(), None);
    }
}

#[test]
fn a_second_membership_without_an_owner_does_not_change_the_roster_owner() {
    for design in beside(second_container(OTHER_CONTAINER, LISTED, OTHER_OWNER)) {
        assert_eq!(design.listed_owner(), Some(u64::from(COMPONENT)));
        assert!(assumed(&design));
    }
}

#[test]
fn a_back_reference_to_another_component_refuses_the_roster_owner() {
    for (component, owner) in [
        (COMPONENT, Some(u64::from(COMPONENT))),
        (OTHER_COMPONENT, None),
    ] {
        for design in beside(second_container(OTHER_CONTAINER, UNLISTED, component)) {
            let design = RosterDesign {
                back_reference: Some(OTHER_CONTAINER),
                ..design
            };
            assert_eq!(design.listed_owner(), owner);
        }
    }
}
