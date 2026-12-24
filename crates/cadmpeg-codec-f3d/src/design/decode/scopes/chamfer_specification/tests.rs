// SPDX-License-Identifier: Apache-2.0
use super::chamfer_specification;
use crate::records::feature::chamfer_set::DesignChamferSetSpec;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::parameters::{DesignParameterOwner, DesignParameterOwnerWire};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 282;
const GROUP: u32 = 283;
const FIRST: u32 = 292;
const SECOND: u32 = 295;

fn owner(record_index: u32) -> DesignParameterOwner {
    owner_in(STREAM, SCOPE, record_index)
}

fn owner_in(stream: &str, scope_record_index: u32, record_index: u32) -> DesignParameterOwner {
    let base = u64::from(record_index) * 200;
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{stream}:design-parameter-owner#{record_index}"),
        byte_offset: base + 100,
        frame_length: 99,
        class_tag: "296".to_owned().try_into().unwrap(),
        record_index,
        scope_record_index,
        local_ordinal: 0,
        evaluated_value: 1.0,
        evaluated_value_offset: base + 140,
        parameter_record_index: record_index - 1,
        owned_ordinal: 0,
        variant: None,
        companion_record_index: record_index + 1,
    })
    .unwrap()
}

/// A scope whose prefix stores `kind`, `owners` and `groups`.
fn stream(
    kind: u32,
    owners: [Option<u32>; 3],
    groups: &[u32],
    typed: bool,
) -> (Vec<u8>, DesignParameterScope) {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#0"),
        DesignFeatureKind::Chamfer,
        SCOPE,
    );
    let members = [GROUP, FIRST, SECOND].into_iter().chain(900..910);
    crate::design::test_support::name_scope_references(&mut scope, members);
    let mut bytes = 3_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(b"261");
    bytes.extend_from_slice(&SCOPE.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&kind.to_le_bytes());
    bytes.push(1);
    let push = |bytes: &mut Vec<u8>, target: u32, guid: &str| {
        crate::test_support::optional_reference(bytes, u64::from(target), typed.then_some(guid));
    };
    for owner in owners {
        match owner {
            Some(owner) => push(&mut bytes, owner, "D91D429C-1BB5-4640-B49F-69AF14F463E9"),
            None => bytes.push(0),
        }
    }
    bytes.extend_from_slice(&u32::try_from(groups.len()).unwrap().to_le_bytes());
    for group in groups {
        push(&mut bytes, *group, "2CA5A1CD-C99B-4C9B-91AF-57989148E841");
    }
    bytes.extend_from_slice(&36_u32.to_le_bytes());
    let frame_length = usize::try_from(scope.frame_length()).unwrap();
    assert!(frame_length > bytes.len());
    bytes.resize(frame_length, 0);
    (bytes, scope)
}

#[test]
fn each_kind_names_its_owners_and_its_group() {
    let (first, second) = (Some(FIRST), Some(SECOND));
    let cases = [
        (
            1,
            [first, None, None],
            DesignChamferSetSpec::EqualDistance {
                distance_owner_record_index: FIRST,
            },
        ),
        (
            2,
            [first, second, None],
            DesignChamferSetSpec::TwoDistances {
                first_owner_record_index: FIRST,
                second_owner_record_index: SECOND,
            },
        ),
        (
            3,
            [first, None, second],
            DesignChamferSetSpec::DistanceAngle {
                distance_owner_record_index: FIRST,
                angle_owner_record_index: SECOND,
            },
        ),
    ];
    for (kind, owners, spec) in cases {
        for typed in [false, true] {
            let (bytes, scope) = stream(kind, owners, &[GROUP], typed);
            let named = owners.into_iter().flatten().map(owner).collect::<Vec<_>>();
            let stored = chamfer_specification(&bytes, &scope, &named).unwrap();
            assert_eq!(stored.spec, spec);
            assert_eq!(stored.group_record_index, GROUP);
        }
    }
}

#[test]
fn slots_of_another_kind_and_another_byte_after_the_kind_are_refused() {
    let (first, second) = (Some(FIRST), Some(SECOND));
    for (kind, owners) in [
        (1, [first, second, None]),
        (2, [first, None, second]),
        (3, [first, second, None]),
        (4, [first, None, None]),
    ] {
        let (bytes, scope) = stream(kind, owners, &[GROUP], false);
        assert!(chamfer_specification(&bytes, &scope, &[]).is_none());
    }
    let (mut bytes, scope) = stream(1, [first, None, None], &[GROUP], false);
    assert!(chamfer_specification(&bytes, &scope, &[]).is_some());
    bytes[25] = 0;
    assert!(chamfer_specification(&bytes, &scope, &[]).is_none());
}

#[test]
fn an_owner_that_the_specification_does_not_name_refuses_it() {
    let (bytes, scope) = stream(1, [Some(FIRST), None, None], &[GROUP], false);
    assert!(chamfer_specification(&bytes, &scope, &[owner(FIRST)]).is_some());
    assert!(chamfer_specification(&bytes, &scope, &[owner(FIRST), owner(SECOND)]).is_none());
}

#[test]
fn a_named_record_outside_the_scope_refuses_the_specification() {
    const OUTSIDE: u32 = 700;
    let two = |second| stream(2, [Some(FIRST), Some(second), None], &[GROUP], false);
    let (bytes, scope) = two(SECOND);
    // A member of the reference table without an owner record.
    assert!(chamfer_specification(&bytes, &scope, &[owner(FIRST)]).is_some());
    let foreign = owner_in(STREAM, SCOPE + 1, SECOND);
    assert!(chamfer_specification(&bytes, &scope, &[owner(FIRST), foreign]).is_none());

    let (bytes, scope) = two(OUTSIDE);
    assert!(chamfer_specification(&bytes, &scope, &[]).is_none());
    assert!(chamfer_specification(&bytes, &scope, &[owner(FIRST)]).is_none());
    let other_stream = owner_in("f3d:Other/BulkStream.dat", SCOPE, OUTSIDE);
    assert!(chamfer_specification(&bytes, &scope, &[owner(FIRST), other_stream]).is_none());
    assert!(chamfer_specification(&bytes, &scope, &[owner(FIRST), owner(OUTSIDE)]).is_some());
}

#[test]
fn several_groups_or_a_group_outside_the_scope_refuse_the_specification() {
    for groups in [vec![], vec![GROUP, 900], vec![999]] {
        let (bytes, scope) = stream(1, [Some(FIRST), None, None], &groups, false);
        assert!(chamfer_specification(&bytes, &scope, &[]).is_none());
    }
}
