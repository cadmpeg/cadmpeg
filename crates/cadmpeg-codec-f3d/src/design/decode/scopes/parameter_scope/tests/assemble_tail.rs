// SPDX-License-Identifier: Apache-2.0
//! Unlabeled `Assemble` tails that store two associated references and a
//! closing reference without the marker byte of the long form.

use cadmpeg_core::serde_erase::json;

use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};

const SCOPE: u32 = 100;
const CONSTRUCTION: u32 = 121;
/// The tail offset of the feature ordinal in `scope_bytes`.
const KIND_END: usize = 172;

struct Tail<'a> {
    kind: &'a str,
    associated: &'a [u32],
    middle: Option<u32>,
    long_marker: bool,
    flags: [u8; 2],
    closing: Option<u32>,
}

const SHORT_CLOSING: Tail<'static> = Tail {
    kind: "Assemble",
    associated: &[SCOPE, CONSTRUCTION],
    middle: None,
    long_marker: false,
    flags: [0, 0],
    closing: Some(SCOPE),
};

fn scope_bytes(tail: &Tail<'_>) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", SCOPE);
    bytes.resize(100, 0);
    bytes.extend_from_slice(&4u32.to_le_bytes());
    for member in [110, 111, 120, CONSTRUCTION] {
        push_reference_u64(&mut bytes, u64::from(member));
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, tail.kind);
    if tail.kind == "Assemble" {
        assert_eq!(bytes.len(), KIND_END);
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(&mut bytes, "");
    bytes.extend_from_slice(&u32::try_from(tail.associated.len()).unwrap().to_le_bytes());
    for &member in tail.associated {
        push_reference_u64(&mut bytes, u64::from(member));
    }
    bytes.extend_from_slice(&[0; 3]);
    push_reference_u64(&mut bytes, 602);
    match tail.middle {
        Some(member) => push_reference_u64(&mut bytes, u64::from(member)),
        None => bytes.push(0),
    }
    bytes.extend_from_slice(&4u32.to_le_bytes());
    bytes.extend_from_slice(&100u32.to_le_bytes());
    bytes.extend_from_slice(&6.4e-4f64.to_le_bytes());
    bytes.extend_from_slice(&100u32.to_le_bytes());
    push_reference_u64(&mut bytes, 601);
    if tail.long_marker {
        bytes.push(1);
    }
    bytes.extend_from_slice(&tail.flags);
    push_reference_u64(&mut bytes, 600);
    match tail.closing {
        Some(member) => push_reference_u64(&mut bytes, u64::from(member)),
        None => bytes.push(0),
    }
    bytes.push(0);
    indexed_header(&mut bytes, *b"264", SCOPE);
    bytes
}

fn parse(bytes: &[u8]) -> Option<super::super::DesignParameterScope> {
    parse_with_type(bytes, Some(super::super::super::assembly_v3::TYPE_GUID))
}

fn parse_with_type(
    bytes: &[u8],
    type_guid: Option<&str>,
) -> Option<super::super::DesignParameterScope> {
    super::super::parse_parameter_scope_with_type_guid(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        SCOPE,
        &"300".to_owned().try_into().unwrap(),
        0,
        type_guid,
    )
    .unwrap()
}

fn paired_at(bytes: &[u8]) -> usize {
    bytes.len() - 11
}

#[test]
fn an_unlabeled_assemble_short_tail_admits_associated_and_closing_self_references() {
    let bytes = scope_bytes(&SHORT_CLOSING);
    let scope = parse(&bytes).expect("the Assemble scope");
    assert_eq!(
        scope.kind(),
        crate::records::feature::scope::DesignFeatureKind::Assemble
    );
    assert_eq!(
        scope.paired_byte_offset(),
        u64::try_from(paired_at(&bytes)).unwrap()
    );
    assert_eq!(scope.previous_history_state_id(), Some(4));
    let wire = json::to_value(&scope).unwrap();
    let roundtrip: crate::records::feature::scope::DesignParameterScope =
        json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(roundtrip).unwrap(), wire);

    let tail =
        super::super::plain_scope_tail(&bytes, KIND_END, paired_at(&bytes), Some(SCOPE)).unwrap();
    assert_eq!(
        tail.references
            .associated
            .iter()
            .map(|member| member.value)
            .collect::<Vec<_>>(),
        [SCOPE, CONSTRUCTION]
    );
    assert_eq!(tail.references.middle, None);
    assert_eq!(tail.references.closing.as_ref().unwrap().value, SCOPE);
    assert_eq!(
        tail.references.closing.as_ref().unwrap().offset,
        u64::try_from(paired_at(&bytes) - 11).unwrap()
    );
}

#[test]
fn the_short_closing_form_admits_each_flag_value() {
    for flags in [[0, 0], [1, 0], [0, 1], [1, 1]] {
        let scope = parse(&scope_bytes(&Tail {
            flags,
            ..SHORT_CLOSING
        }));
        assert!(scope.is_some(), "{flags:?}");
    }
}

#[test]
fn the_short_closing_form_needs_the_registered_assembly_type() {
    let bytes = scope_bytes(&SHORT_CLOSING);
    assert!(parse_with_type(&bytes, None).is_none());
    assert!(parse_with_type(
        &bytes,
        Some(crate::design::decode::joint_motion::JOINT_TYPE_GUID)
    )
    .is_none());
    assert!(parse_with_type(
        &bytes,
        Some(&super::super::super::assembly_v3::TYPE_GUID.to_ascii_lowercase())
    )
    .is_some());
}

#[test]
fn the_short_closing_form_is_refused_for_unregistered_scope_kinds() {
    let bytes = scope_bytes(&SHORT_CLOSING);
    assert!(super::super::plain_scope_tail(&bytes, KIND_END, paired_at(&bytes), None).is_none());
    for kind in ["Assemble", "Combine", "Extrude", "Revolve", "Fillet"] {
        let bytes = scope_bytes(&Tail {
            kind,
            ..SHORT_CLOSING
        });
        assert!(parse_with_type(&bytes, None).is_none(), "{kind}");
    }
}

#[test]
fn the_short_closing_form_checks_each_stored_reference() {
    for (what, tail) in [
        (
            "first associated names another record",
            Tail {
                associated: &[CONSTRUCTION, SCOPE],
                ..SHORT_CLOSING
            },
        ),
        (
            "one associated reference",
            Tail {
                associated: &[SCOPE],
                ..SHORT_CLOSING
            },
        ),
        (
            "three associated references",
            Tail {
                associated: &[SCOPE, CONSTRUCTION, 130],
                ..SHORT_CLOSING
            },
        ),
        (
            "closing names another record",
            Tail {
                closing: Some(CONSTRUCTION),
                ..SHORT_CLOSING
            },
        ),
        (
            "no closing reference",
            Tail {
                closing: None,
                ..SHORT_CLOSING
            },
        ),
        (
            "no-result flag",
            Tail {
                flags: [2, 0],
                ..SHORT_CLOSING
            },
        ),
        (
            "rolled-back flag",
            Tail {
                flags: [0, 2],
                ..SHORT_CLOSING
            },
        ),
    ] {
        let bytes = scope_bytes(&tail);
        assert!(
            super::super::plain_scope_tail(&bytes, KIND_END, paired_at(&bytes), Some(SCOPE))
                .is_none(),
            "{what}"
        );
        assert!(parse(&bytes).is_none(), "{what}");
    }
    let bytes = scope_bytes(&SHORT_CLOSING);
    for (what, marker_at) in [
        ("first associated marker", KIND_END + 16),
        ("second associated marker", KIND_END + 27),
        ("closing marker", paired_at(&bytes) - 12),
    ] {
        let mut broken = bytes.clone();
        broken[marker_at] = 2;
        assert!(
            super::super::plain_scope_tail(&broken, KIND_END, paired_at(&broken), Some(SCOPE))
                .is_none(),
            "{what}"
        );
        assert!(parse(&broken).is_none(), "{what}");
    }
}

#[test]
fn the_plain_short_form_reads_the_same_with_or_without_the_assemble_scope() {
    let bytes = scope_bytes(&Tail {
        associated: &[],
        closing: None,
        flags: [0, 1],
        ..SHORT_CLOSING
    });
    let plain = super::super::plain_scope_tail(&bytes, KIND_END, paired_at(&bytes), None).unwrap();
    let assemble =
        super::super::plain_scope_tail(&bytes, KIND_END, paired_at(&bytes), Some(SCOPE)).unwrap();
    assert_eq!(plain.references, assemble.references);
    assert_eq!(
        plain.previous_history_state_id,
        assemble.previous_history_state_id
    );
    assert_eq!(plain.state.state, assemble.state.state);
    assert_eq!(plain.state.flags, assemble.state.flags);
}

#[test]
fn a_short_closing_tail_is_not_read_as_the_extended_form_of_its_length() {
    let bytes = scope_bytes(&SHORT_CLOSING);
    let scope = parse(&bytes).unwrap();
    assert_eq!(
        scope.previous_history_state_id_offset(),
        Some(u64::try_from(KIND_END + 53).unwrap())
    );
}

#[test]
fn the_extended_form_of_the_same_length_keeps_its_reading() {
    // One associated reference, a middle reference, byte `01` before the
    // flags and a closing reference: also a 109-byte tail.
    let extended = scope_bytes(&Tail {
        associated: &[SCOPE],
        middle: Some(900),
        long_marker: true,
        ..SHORT_CLOSING
    });
    assert_eq!(extended.len(), scope_bytes(&SHORT_CLOSING).len());
    let scope = parse(&extended).unwrap();
    assert_eq!(
        scope.previous_history_state_id_offset(),
        Some(u64::try_from(KIND_END + 52).unwrap())
    );
    let tail =
        super::super::plain_scope_tail(&extended, KIND_END, paired_at(&extended), Some(SCOPE))
            .unwrap();
    assert_eq!(
        tail.references
            .associated
            .iter()
            .map(|member| member.value)
            .collect::<Vec<_>>(),
        [SCOPE]
    );
    assert_eq!(tail.references.middle.as_ref().unwrap().value, 900);
}

#[test]
fn the_short_closing_form_reads_a_slot_reference_only_for_the_assemble_scope() {
    let bytes = scope_bytes(&Tail {
        middle: Some(900),
        ..SHORT_CLOSING
    });
    let tail =
        super::super::plain_scope_tail(&bytes, KIND_END, paired_at(&bytes), Some(SCOPE)).unwrap();
    assert_eq!(tail.references.middle.as_ref().unwrap().value, 900);
    assert_eq!(
        tail.references.middle.as_ref().unwrap().offset,
        u64::try_from(KIND_END + 53).unwrap()
    );
    assert_eq!(tail.previous_history_state_id, 63);
    assert!(super::super::plain_scope_tail(&bytes, KIND_END, paired_at(&bytes), None).is_none());
    assert!(parse_with_type(&bytes, None).is_none());

    let plain = scope_bytes(&Tail {
        associated: &[],
        middle: Some(900),
        closing: None,
        ..SHORT_CLOSING
    });
    assert!(
        super::super::plain_scope_tail(&plain, KIND_END, paired_at(&plain), Some(SCOPE)).is_none()
    );
}
