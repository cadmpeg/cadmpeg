// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use zip::CompressionMethod;

use crate::records::bodies::DesignBodyBinding;
use crate::records::body_ownership::roster::OWNER_BASE_GUID;
use crate::records::body_ownership::CONTAINER_BASE_GUID;
use crate::test_support::roster_design::{
    second_container, Container, Form, RosterDesign, COMPONENT, CONTAINER, FIRST_OWNER, LISTED,
    NAMES_OWNER, OTHER_COMPONENT, OTHER_CONTAINER, OTHER_OWNER, OTHER_ROSTER, OWNER, ROSTER,
    THIRD_CONTAINER, UNLISTED,
};

impl RosterDesign {
    fn bindings(&self) -> Vec<DesignBodyBinding> {
        const PREFIX: &str = "FusionAssetName[Active]/Design1/";
        const BLOB: &str = "BREP.synthetic.smbh";
        let (bulk, metadata) = self.streams(BLOB);
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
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
