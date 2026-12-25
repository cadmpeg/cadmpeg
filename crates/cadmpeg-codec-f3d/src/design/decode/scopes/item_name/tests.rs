// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::decode::joint_motion::JOINT_TYPE_GUID;
use crate::test_support::{indexed_header, lp_utf16, push_marked_reference};

const JOINT: u32 = 29;
const SCOPE: u32 = 30;
/// The end of the scope frame of [`DesignParameterScope::empty`].
const SCOPE_END: usize = 128;

/// The header, the zero run, two parents, and an empty property block.
fn head(record: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"331", record);
    bytes.extend([0; 8]);
    bytes.push(1);
    bytes.extend(2_u32.to_le_bytes());
    for parent in [40, 41] {
        push_marked_reference(&mut bytes, parent);
        bytes.extend(2_u32.to_le_bytes());
    }
    bytes.push(0);
    bytes
}

/// The name, a zero byte, and the reference to a joint list or a null one.
fn tail(bytes: &mut Vec<u8>, name: &str, listed: bool) {
    lp_utf16(bytes, name);
    bytes.push(0);
    if listed {
        push_marked_reference(bytes, 70);
    } else {
        bytes.push(0);
    }
}

#[derive(Clone, Copy)]
struct Joint<'a> {
    version: u32,
    /// The slots that hold a freedom.
    slots: &'a [u32],
    code: u32,
    ordinal: u32,
    name: &'a str,
    listed: bool,
}

const SECOND_REVOLUTE: Joint<'_> = Joint {
    version: 6,
    slots: &[2],
    code: 1,
    ordinal: 2,
    name: "",
    listed: true,
};

/// A joint record with two identity connectors, and the header after it.
fn joint_record(joint: Joint<'_>) -> Vec<u8> {
    let mut bytes = head(JOINT);
    if joint.version < 5 {
        bytes.extend(joint.ordinal.to_le_bytes());
    }
    if joint.version == 4 {
        bytes.push(0);
    }
    for slot in 0..6 {
        let filled = joint.slots.contains(&slot);
        bytes.extend(u32::from(filled).to_le_bytes());
        if filled {
            push_marked_reference(&mut bytes, JOINT);
            bytes.extend([0; 40]);
        }
    }
    if joint.version > 4 {
        bytes.extend(joint.code.to_le_bytes());
        if joint.version == 6 {
            bytes.push(0);
        }
        bytes.extend(joint.ordinal.to_le_bytes());
        bytes.push(0);
    }
    bytes.extend(2_u32.to_le_bytes());
    for _ in 0..2 {
        bytes.push(1);
        bytes.extend(1_u32.to_le_bytes());
        push_marked_reference(&mut bytes, 50);
        push_marked_reference(&mut bytes, 60);
    }
    if joint.version < 5 {
        bytes.extend(joint.code.to_le_bytes());
    }
    tail(&mut bytes, joint.name, joint.listed);
    indexed_header(&mut bytes, *b"332", SCOPE);
    bytes
}

fn joint_name(joint: Joint<'_>, kind: DesignFeatureKind) -> Option<DesignItemName> {
    let bytes = joint_record(joint);
    let scope = DesignParameterScope::empty("f3d:scope#30", kind, SCOPE);
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        u64::from(JOINT),
        (JOINT_TYPE_GUID, joint.version),
    )]);
    read(&bytes, &IndexedRecordOffsets::build(&bytes), &scope, &types)
}

/// The relation and the ordinal of a name that is not stored.
fn number(name: Option<DesignItemName>) -> Option<(DesignRelationKind, u32)> {
    match name? {
        DesignItemName::Numbered { relation, ordinal } => Some((relation, ordinal.value)),
        DesignItemName::Stored(name) => panic!("a stored name: {name:?}"),
    }
}

/// f3d.md "Assembly operands": the kind codes and the place of the ordinal.
#[test]
fn a_joint_without_a_name_has_the_kind_and_the_ordinal_of_its_record() {
    use DesignRelationKind as Kind;
    for version in 3..=6 {
        for (slots, code, expected) in [
            (&[][..], 0, Kind::Rigid),
            (&[2], 1, Kind::Revolute),
            (&[5], 2, Kind::Slider),
            (&[2, 5], 4, Kind::Cylindrical),
            (&[2, 3], 6, Kind::PinSlot),
            (&[2, 3, 4], 7, Kind::Planar),
            (&[0, 1, 2], 8, Kind::Ball),
            (&[], 11, Kind::RigidGroup),
        ] {
            for kind in [DesignFeatureKind::Assemble, DesignFeatureKind::AsBuilt] {
                for listed in [true, false] {
                    let joint = Joint {
                        version,
                        slots,
                        code,
                        ordinal: 37,
                        name: "",
                        listed,
                    };
                    assert_eq!(
                        number(joint_name(joint, kind.clone())),
                        Some((expected, 37)),
                        "version {version}, code {code}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_joint_takes_the_name_that_its_record_stores() {
    for version in 3..=6 {
        for listed in [true, false] {
            for text in ["pcb", "Scharnier größer", "1"] {
                let joint = Joint {
                    version,
                    name: text,
                    listed,
                    ..SECOND_REVOLUTE
                };
                let Some(DesignItemName::Stored(name)) =
                    joint_name(joint, DesignFeatureKind::Assemble)
                else {
                    panic!("a stored name in version {version}")
                };
                assert_eq!(name.value, text);
                let at = usize::try_from(name.offset).unwrap();
                let units = text.encode_utf16().flat_map(u16::to_le_bytes);
                assert!(joint_record(joint)[at..]
                    .iter()
                    .copied()
                    .zip(units)
                    .all(|(a, b)| a == b));
            }
        }
    }
}

#[test]
fn an_unknown_code_an_unset_ordinal_and_another_version_name_nothing() {
    let named = |joint| joint_name(joint, DesignFeatureKind::Assemble);
    assert!(named(SECOND_REVOLUTE).is_some());
    for code in [3, 5, 9, 12] {
        assert_eq!(
            named(Joint {
                code,
                ..SECOND_REVOLUTE
            }),
            None
        );
    }
    for ordinal in [0, u32::MAX] {
        assert_eq!(
            named(Joint {
                ordinal,
                ..SECOND_REVOLUTE
            }),
            None
        );
    }
    assert_eq!(
        named(Joint {
            version: 7,
            ..SECOND_REVOLUTE
        }),
        None
    );
    // Another family reads no joint record.
    assert_eq!(
        joint_name(SECOND_REVOLUTE, DesignFeatureKind::Extrude),
        None
    );
}

/// A scope frame that ends at [`SCOPE_END`], with these references at their
/// offsets and `count` relations, then `relation` as record 29.
fn scope_then(count: Option<u32>, references: &[(usize, u32)], relation: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"256", SCOPE);
    bytes.resize(SCOPE_END, 0);
    if let Some(count) = count {
        let count_at = constraint_scope::RELATION_COUNT;
        bytes[count_at..count_at + 4].copy_from_slice(&count.to_le_bytes());
        let operands = constraint_scope::LEN + 11 * usize::try_from(count).unwrap();
        bytes[operands..operands + 4].copy_from_slice(&2_u32.to_le_bytes());
    }
    for &(at, target) in references {
        let mut reference = Vec::new();
        push_marked_reference(&mut reference, target);
        bytes[at..at + reference.len()].copy_from_slice(&reference);
    }
    indexed_header(&mut bytes, *b"257", SCOPE);
    bytes.extend_from_slice(relation);
    indexed_header(&mut bytes, *b"332", 31);
    bytes
}

fn relation_name(
    kind: DesignFeatureKind,
    bytes: &[u8],
    (guid, version): (&str, u32),
) -> Option<DesignItemName> {
    let scope = DesignParameterScope::empty("f3d:scope#30", kind, SCOPE);
    let types =
        crate::design::decode::meta::StreamTypes::from_iter([(u64::from(JOINT), (guid, version))]);
    read(bytes, &IndexedRecordOffsets::build(bytes), &scope, &types)
}

#[test]
fn a_motion_link_has_the_ordinal_of_its_relation_record() {
    const LINK: (&str, u32) = (super::super::motion_link::RELATION_TYPE, 2);
    let mut relation = head(JOINT);
    relation.extend(3_u32.to_le_bytes());
    relation.extend([0; 20]);
    let bytes = scope_then(None, &[(motion_link::RELATION, JOINT)], &relation);
    let named = |kind| relation_name(DesignFeatureKind::MotionLink, &bytes, kind);
    assert_eq!(
        number(named(LINK)),
        Some((DesignRelationKind::MotionLink, 3))
    );
    assert_eq!(named((LINK.0, 3)), None);
    assert_eq!(named((JOINT_TYPE_GUID, 2)), None);
}

#[test]
fn a_constraint_set_has_the_name_of_its_one_constraint_or_its_own_ordinal() {
    const SET: (&str, u32) = (CONSTRAINT_SET_TYPE, 1);
    let set = |constraints: u32, ordinal: u32, name: &str| {
        let mut record = head(JOINT);
        record.extend(constraints.to_le_bytes());
        for constraint in 0..constraints {
            push_marked_reference(&mut record, 80 + constraint);
        }
        push_marked_reference(&mut record, SCOPE);
        record.extend(ordinal.to_le_bytes());
        record.extend([0; 12]);
        tail(&mut record, name, true);
        let named_at = constraint_scope::LEN + 11 * (usize::try_from(constraints).unwrap() + 2) + 4;
        scope_then(Some(constraints), &[(named_at, JOINT)], &record)
    };
    let named =
        |bytes: &[u8], kind| relation_name(DesignFeatureKind::GeometricRelationship, bytes, kind);
    let Some(DesignItemName::Stored(name)) = named(&set(1, u32::MAX, "Constraint 1"), SET) else {
        panic!("a stored name")
    };
    assert_eq!(name.value, "Constraint 1");
    let three = set(3, 4, "");
    assert_eq!(
        number(named(&three, SET)),
        Some((DesignRelationKind::ConstraintSet, 4))
    );
    assert_eq!(named(&three, (CONSTRAINT_SET_TYPE, 2)), None);
    assert_eq!(named(&set(1, u32::MAX, ""), SET), None);
}
