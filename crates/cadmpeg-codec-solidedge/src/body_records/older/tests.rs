// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use crate::body_records::{records, sole_design_body, DesignBody};
use crate::psm::{Cluster, SpaceMap, TypeTable};
use crate::test_support::{
    cluster_and_map, older_body_record, older_owner_without_records, older_part_owner_bodies,
    type_table, Object,
};

fn design(creator: u32, features: &[u32]) -> DesignBody {
    DesignBody {
        creator,
        features: features.iter().copied().collect(),
    }
}

/// Run `read` on the owner objects of a document whose part class is `part`.
fn with_owners<T>(
    part: &str,
    owners: &[Vec<u8>],
    read: impl Fn(&Cluster<'_>, &TypeTable) -> T,
) -> T {
    let mut objects = vec![Object {
        id: 1,
        form: 0,
        flags: 0,
        body: vec![0; 8],
    }];
    objects.extend((100_u32..).zip(owners).map(|(id, owner)| Object {
        id,
        form: 1,
        flags: 0,
        body: owner[8..].to_vec(),
    }));
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&[part, "JMPartOwner"], &[])).unwrap();
    read(&cluster, &types)
}

#[test]
fn an_older_record_states_the_creator_and_the_listed_features() {
    for entries in [1, 8, 9] {
        let owners = [older_part_owner_bodies(
            entries,
            &[older_body_record(1, 10, &[10, 12, 13])],
        )];
        let body = design(10, &[10, 12, 13]);
        assert_eq!(super::records(&owners[0]), Some(vec![body.clone()]));
        assert_eq!(records(&owners[0]), None);
        assert_eq!(
            with_owners("PartObject", &owners, sole_design_body),
            Some(body)
        );
        assert_eq!(with_owners("CLSID_JMPart", &owners, sole_design_body), None);
    }
}

#[test]
fn an_older_construction_record_adds_no_design_body() {
    let owner = older_part_owner_bodies(
        2,
        &[
            older_body_record(1, 10, &[10, 12]),
            older_body_record(2, 20, &[20]),
        ],
    );
    assert_eq!(super::records(&owner), Some(vec![design(10, &[10, 12])]));
}

#[test]
fn an_older_record_with_another_field_value_does_not_read() {
    let record = older_body_record(1, 10, &[10, 12]);
    // The zero byte, the kind, the marker, the creator, the byte of value 1, the
    // repeated creator and the two words of value 1.
    for at in [1, 2, 3, 4, 12, 13, 17, 21] {
        let mut changed = record.clone();
        changed[at] = 9;
        assert_eq!(
            super::records(&older_part_owner_bodies(1, &[changed])),
            None,
            "{at}"
        );
    }
    assert_eq!(super::records(&older_part_owner_bodies(1, &[])), None);
    let mut owner = older_part_owner_bodies(1, &[record]);
    // The seven bytes of other data, and the last byte of the end value.
    owner.truncate(owner.len() - 8);
    assert_eq!(super::records(&owner), None);
}

#[test]
fn an_older_owner_that_ends_at_its_functions_stores_no_record() {
    let ends = older_owner_without_records();
    let mut longer = ends.clone();
    longer.push(0);
    let recorded = older_part_owner_bodies(1, &[older_body_record(1, 10, &[10])]);
    for (part, owners, expected) in [
        ("PartObject", vec![ends.clone()], true),
        ("PartObject", vec![ends.clone(), ends.clone()], true),
        ("PartObject", vec![], false),
        ("PartObject", vec![longer], false),
        ("PartObject", vec![ends.clone(), recorded], false),
        ("CLSID_JMPart", vec![ends], false),
    ] {
        assert_eq!(
            with_owners(part, &owners, super::stores_no_record),
            expected
        );
    }
}
