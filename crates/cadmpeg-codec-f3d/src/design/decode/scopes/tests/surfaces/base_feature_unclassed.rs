// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::base_feature::exact_base_feature_construction;
use crate::records::feature::base_feature::DesignBaseFeatureConstruction;
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_core::decode::u64_from_index;

/// Count field written after the two parallel 15-byte runs.
#[derive(Clone, Copy)]
enum Count {
    /// `u8 1`, six zero bytes, u32 count.
    Passive,
    /// `u8 1`, five zero bytes, `u8 1`, u32 count.
    BodySuffix,
    /// `u8 1`, ten zero bytes, u32 count.
    Ordinary,
}

/// A result-body frame with bodies `101..`, passive references `201..`,
/// metadata record 301, and results `401..`, under the given class pair.
fn frame(
    count: Count,
    metadata_width: usize,
    body_count: usize,
    classes: (&str, &str),
) -> (Vec<u8>, DesignParameterScope) {
    let count_width = match count {
        Count::Passive | Count::BodySuffix => 11,
        Count::Ordinary => 15,
    };
    let kind_offset = 24 + 52 * body_count + count_width + 1 + 9 + metadata_width + 4 + 110;
    let frame_length = kind_offset + 101;
    let mut bytes = vec![0u8; frame_length];
    bytes[19] = 1;
    bytes[20..24].copy_from_slice(&(2 * u32::try_from(body_count).unwrap()).to_le_bytes());
    let mut cursor = 24;
    for base in [101u64, 201] {
        for ordinal in 0..body_count {
            bytes[cursor] = 1;
            bytes[cursor + 1..cursor + 9]
                .copy_from_slice(&(base + u64_from_index(ordinal)).to_le_bytes());
            cursor += 15;
        }
    }
    bytes[cursor] = 1;
    let count_at = match count {
        Count::Passive => cursor + 7,
        Count::BodySuffix => {
            bytes[cursor + 6] = 1;
            cursor + 7
        }
        Count::Ordinary => cursor + 11,
    };
    bytes[count_at..count_at + 4]
        .copy_from_slice(&u32::try_from(body_count).unwrap().to_le_bytes());
    cursor += count_width;
    let repeated = match count {
        Count::BodySuffix => 101,
        Count::Passive | Count::Ordinary => 201,
    };
    for ordinal in 0..body_count {
        bytes[cursor] = 1;
        bytes[cursor + 1..cursor + 5]
            .copy_from_slice(&(repeated + u32::try_from(ordinal).unwrap()).to_le_bytes());
        cursor += 11;
    }
    cursor += 1;
    bytes[cursor] = 1;
    bytes[cursor + 1..cursor + 9].copy_from_slice(&301u64.to_le_bytes());
    cursor += 9 + metadata_width;
    bytes[cursor..cursor + 4].copy_from_slice(&u32::try_from(body_count).unwrap().to_le_bytes());
    cursor += 4;
    for ordinal in 0..body_count {
        bytes[cursor] = 1;
        bytes[cursor + 1..cursor + 5]
            .copy_from_slice(&(401 + u32::try_from(ordinal).unwrap()).to_le_bytes());
        cursor += 11;
    }
    assert!(cursor <= kind_offset - 102);
    let mut scope = DesignParameterScope::empty(
        "f3d:scope#base-feature-unclassed",
        crate::records::feature::scope::DesignFeatureKind::BaseFeature,
        70,
    );
    scope.class_tag =
        crate::records::references::DesignClassTag::try_from(classes.0.to_owned()).unwrap();
    scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from(classes.1.to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(frame_length);
            draft.kind_offset = u64_from_index(kind_offset);
            draft.paired_byte_offset = u64_from_index(frame_length);
            draft.reference_members = crate::records::identity::ReferenceRun::unlocated(vec![301]);
            draft.reference_count_offset =
                draft.kind_offset - 12 - 11 * u64_from_index(draft.reference_members.len());
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    (bytes, scope)
}

fn decoded(bytes: &[u8], scope: &DesignParameterScope) -> Option<(Vec<[u64; 3]>, u32, usize)> {
    let DesignBaseFeatureConstruction::ResultBodies {
        bodies,
        metadata_record,
        metadata_field,
        ..
    } = exact_base_feature_construction(bytes, scope).unwrap()?
    else {
        panic!("a result-body frame selected another form");
    };
    let rows = bodies
        .iter()
        .map(|body| {
            [
                body.entity.value,
                u64::from(body.reference.value),
                u64::from(body.result.value),
            ]
        })
        .collect();
    Some((rows, metadata_record, metadata_field.len()))
}

#[test]
fn base_feature_result_bodies_under_an_unlisted_class_pair_follow_their_count_field() {
    for body_count in [1, 2] {
        let expected = (0..u64_from_index(body_count))
            .map(|ordinal| [101 + ordinal, 201 + ordinal, 401 + ordinal])
            .collect::<Vec<_>>();
        for (count, metadata_width, classes) in [
            (Count::Passive, 2, ("325", "258")),
            (Count::BodySuffix, 2, ("325", "258")),
            (Count::Ordinary, 2, ("404", "262")),
            (Count::Ordinary, 6, ("404", "262")),
        ] {
            let (bytes, scope) = frame(count, metadata_width, body_count, classes);
            assert_eq!(
                decoded(&bytes, &scope),
                Some((expected.clone(), 301, metadata_width)),
                "{} bodies, {metadata_width}-byte metadata",
                body_count
            );
        }
    }
}

#[test]
fn an_unlisted_class_pair_needs_a_count_field_and_size_that_agree() {
    let (bytes, scope) = frame(Count::Passive, 2, 1, ("325", "258"));
    let mut wrong_count = bytes.clone();
    wrong_count[24 + 30 + 7] = 2;
    assert_eq!(decoded(&wrong_count, &scope), None);
    let mut wrong_repeat_marker = bytes.clone();
    wrong_repeat_marker[24 + 30 + 6] = 2;
    assert_eq!(decoded(&wrong_repeat_marker, &scope), None);

    let (bytes, scope) = frame(Count::Ordinary, 4, 1, ("404", "262"));
    assert_eq!(decoded(&bytes, &scope), None);
}

#[test]
fn a_listed_class_pair_keeps_its_own_count_field() {
    let (bytes, scope) = frame(Count::BodySuffix, 2, 1, ("409", "262"));
    assert_eq!(decoded(&bytes, &scope), None);
    let (mut bytes, scope) = frame(Count::Passive, 2, 1, ("420", "258"));
    assert_eq!(decoded(&bytes, &scope), None);
    // A body suffix equal to its passive reference satisfies both repeat runs.
    bytes[25..33].copy_from_slice(&201u64.to_le_bytes());
    assert_eq!(decoded(&bytes, &scope), None);
}

#[test]
fn ordinary_base_feature_envelopes_select_their_layout_before_stream_local_classes() {
    for classes in [("452", "266"), ("409", "262"), ("384", "264")] {
        for metadata_width in [2, 6] {
            for body_count in [1, 2] {
                let (bytes, scope) = frame(Count::Ordinary, metadata_width, body_count, classes);
                let expected = (0..u64_from_index(body_count))
                    .map(|ordinal| [101 + ordinal, 201 + ordinal, 401 + ordinal])
                    .collect();
                assert_eq!(
                    decoded(&bytes, &scope),
                    Some((expected, 301, metadata_width))
                );
            }
        }
    }
}

/// Shortens the frame to the 76-byte scope tail, with the identity of the
/// `previous` history state 30 bytes after the kind payload.
fn shorten_tail(bytes: &mut Vec<u8>, scope: &mut DesignParameterScope, previous: Option<i64>) {
    let frame_length = bytes.len() - 1;
    bytes.truncate(frame_length);
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(frame_length);
            draft.paired_byte_offset = u64_from_index(frame_length);
            draft.feature_ordinal_offset = draft.kind_offset + 24;
            draft.history_state_id = Some(5);
            draft.previous_history_state_id = previous;
            draft.previous_history_state_id_offset =
                previous.map(|_| draft.feature_ordinal_offset + 30);
        })
        .unwrap();
}

#[test]
fn a_262_byte_envelope_reads_with_a_76_byte_scope_tail() {
    for (count, classes) in [
        (Count::Passive, ("325", "258")),
        (Count::BodySuffix, ("325", "258")),
        (Count::Passive, ("360", "258")),
        (Count::Passive, ("384", "264")),
        (Count::Passive, ("409", "262")),
        (Count::Passive, ("444", "263")),
        (Count::BodySuffix, ("420", "258")),
        (Count::BodySuffix, ("452", "266")),
    ] {
        let expected = Some((vec![[101, 201, 401]], 301, 2));
        let (bytes, scope) = frame(count, 2, 1, classes);
        assert_eq!(decoded(&bytes, &scope), expected, "{classes:?}");
        let (mut short, mut short_scope) = (bytes.clone(), scope.clone());
        shorten_tail(&mut short, &mut short_scope, Some(4));
        assert_eq!(decoded(&short, &short_scope), expected, "{classes:?}");
        let (mut other, mut other_scope) = (bytes, scope);
        shorten_tail(&mut other, &mut other_scope, None);
        assert_eq!(decoded(&other, &other_scope), None, "{classes:?}");
    }
}

#[test]
fn the_261_byte_envelope_has_one_length() {
    let (mut bytes, mut scope) = frame(Count::Passive, 2, 1, ("290", "261"));
    shorten_tail(&mut bytes, &mut scope, Some(4));
    assert_eq!(
        decoded(&bytes, &scope),
        Some((vec![[101, 201, 401]], 301, 2))
    );
    // One padding byte less before the scope tail.
    let kind_offset = usize::try_from(scope.kind_offset()).unwrap();
    bytes.remove(kind_offset - 103);
    scope
        .try_edit(|draft| {
            draft.frame_length -= 1;
            draft.paired_byte_offset -= 1;
            draft.reference_count_offset -= 1;
            draft.kind_offset -= 1;
            draft.feature_ordinal_offset -= 1;
            draft.previous_history_state_id_offset =
                draft.previous_history_state_id_offset.map(|at| at - 1);
            draft.layout_fixture_references();
        })
        .unwrap();
    assert_eq!(decoded(&bytes, &scope), None);
}

#[test]
fn a_class_pair_envelope_length_follows_the_length_of_its_kind_name() {
    // A kind name of seven code units shortens the frame by ten bytes.
    let (mut bytes, mut scope) = frame(Count::Passive, 2, 1, ("325", "258"));
    let frame_length = bytes.len() - 10;
    bytes.truncate(frame_length);
    scope
        .try_edit(|draft| {
            draft.frame_length = u64_from_index(frame_length);
            draft.paired_byte_offset = u64_from_index(frame_length);
            draft.feature_ordinal_offset = draft.kind_offset + 14;
        })
        .unwrap();
    assert_eq!(decoded(&bytes, &scope), None);
    let kind_offset = usize::try_from(scope.kind_offset()).unwrap();
    bytes[kind_offset - 4..kind_offset].copy_from_slice(&7u32.to_le_bytes());
    assert_eq!(
        decoded(&bytes, &scope),
        Some((vec![[101, 201, 401]], 301, 2))
    );
}
