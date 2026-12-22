// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use cadmpeg_core::decode::u64_from_index;
use zip::CompressionMethod;

use crate::records::bodies::DesignBodyBinding;
use crate::records::body_ownership::roster::{
    OWNER_BASE_GUID, OWNER_GUID, ROSTER_BASE_GUID, ROSTER_GUID,
};
use crate::test_support::component_body_fixture::{body_type, container_type};
use crate::test_support::{indexed_header, lp_utf16};

const COMPONENT: u32 = 40;
const ROSTER: u32 = 60;
const OTHER_ROSTER: u32 = 61;
const FIRST_OWNER: u32 = 69;
const OWNER: u32 = 70;
const OTHER_OWNER: u32 = 71;
const LISTED: u32 = 350;
const UNLISTED: u32 = 351;
const CONTAINER: u32 = 501;
const OTHER_CONTAINER: u32 = 502;

/// One Body container that names an owner record, and the records that join
/// that owner to a component definition.
#[derive(Clone)]
struct RosterDesign {
    paired: bool,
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
            paired: true,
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
        }
        start(&bulk, COMPONENT);
        indexed_header(&mut bulk, *b"259", COMPONENT);
        bulk.extend_from_slice(&[7; 5]);
        for _ in 0..self.component_links {
            local(&mut bulk, ROSTER);
        }
        bulk.push(7);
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
        indexed_header(&mut bulk, *b"261", OWNER);
        bulk.extend_from_slice(&[0; 8]);
        bulk.extend_from_slice(&[1, 1, 0, 0, 0]);
        local(&mut bulk, 2);
        bulk.extend_from_slice(&[0; 8]);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        local(&mut bulk, self.owner_container);
        for target in [3, 4, 5] {
            local(&mut bulk, target);
        }
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        paired_header(&mut bulk, OWNER);
        local(&mut bulk, self.owner_roster);
        bulk.resize(bulk.len() + self.owner_padding, 0);
        start(&bulk, CONTAINER);
        indexed_header(&mut bulk, *b"260", CONTAINER);
        bulk.extend_from_slice(&[7; 9]);
        bulk.extend_from_slice(&1_u32.to_le_bytes());
        local(&mut bulk, LISTED);
        if self.paired {
            bulk.extend_from_slice(&1_u32.to_le_bytes());
            local(&mut bulk, LISTED);
            bulk.extend_from_slice(&1_u32.to_le_bytes());
        }
        local(&mut bulk, OWNER);
        let bodies = [u64::from(LISTED), u64::from(UNLISTED)];
        let owners = [u64::from(OWNER)];
        let containers = [u64::from(CONTAINER)];
        let rosters = self.other_roster.as_ref().map_or_else(
            || vec![u64::from(ROSTER)],
            |_| vec![u64::from(ROSTER), u64::from(OTHER_ROSTER)],
        );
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
                crate::records::body_ownership::COMPONENT_GUID,
                crate::records::body_ownership::CONTAINER_BASE_GUID,
                16,
                "Component",
                &[40][..],
            ),
            container_type(&containers),
            (
                OWNER_GUID,
                OWNER_BASE_GUID,
                self.owner_version,
                "Fusion",
                &owners[..],
            ),
            (
                ROSTER_GUID,
                ROSTER_BASE_GUID,
                self.roster_version,
                "Fusion",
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
    for paired in [true, false] {
        let design = RosterDesign {
            paired,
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
