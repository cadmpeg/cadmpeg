// SPDX-License-Identifier: Apache-2.0

use std::io::{Cursor, Write};

use zip::CompressionMethod;

use crate::test_support::roster_design::{
    second_container, Container, Form, RosterDesign, COMPONENT, CONTAINER, FIRST_OWNER, LISTED,
    NAMES_OWNER, OTHER_COMPONENT, OTHER_CONTAINER, OTHER_OWNER, OWNER, ROSTER, THIRD_CONTAINER,
    UNLISTED,
};
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;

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

fn outside_the_model(design: &RosterDesign) -> Vec<u64> {
    design
        .bindings()
        .iter()
        .filter(|binding| binding.history_only)
        .map(|binding| binding.entity_suffix)
        .collect()
}

#[test]
fn a_removed_body_that_no_list_names_is_outside_the_model_beside_a_roster_list() {
    for form in [Form::Paired, Form::Single, Form::SingleZero] {
        for removes_unlisted in [true, false] {
            let design = RosterDesign {
                containers: vec![Container {
                    form,
                    ..NAMES_OWNER
                }],
                removes_unlisted,
                ..Default::default()
            };
            let expected = if removes_unlisted {
                vec![u64::from(UNLISTED)]
            } else {
                Vec::new()
            };
            assert_eq!(outside_the_model(&design), expected);
        }
    }
}

#[test]
fn a_removed_body_stays_in_the_model_where_a_list_has_no_roster() {
    let names = |owner| Container {
        owner,
        ..NAMES_OWNER
    };
    for (containers, roster_owners) in [
        (vec![NAMES_OWNER], vec![FIRST_OWNER, OTHER_OWNER]),
        (vec![names(FIRST_OWNER)], vec![FIRST_OWNER, OWNER]),
        (
            vec![
                NAMES_OWNER,
                second_container(OTHER_CONTAINER, LISTED, OTHER_OWNER),
            ],
            vec![FIRST_OWNER, OWNER],
        ),
    ] {
        let design = RosterDesign {
            containers,
            roster_owners,
            removes_unlisted: true,
            ..Default::default()
        };
        assert!(outside_the_model(&design).is_empty());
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
