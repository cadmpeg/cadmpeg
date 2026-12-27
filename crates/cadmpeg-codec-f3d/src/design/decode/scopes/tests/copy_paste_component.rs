// SPDX-License-Identifier: Apache-2.0
//! The occurrences that a `CopyPaste` component scope names, and the check of
//! the native validator on them.

use super::super::component_constructions::exact_copy_paste_component_operation;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::test_support::{indexed_header, push_marked_reference, translation};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::bytes::lp_utf16_bytes;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::feature::assembly_features::{
    DesignComponentOccurrence, DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
};
use cadmpeg_f3d_native::records::feature::derived_context::ZERO_GUID;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::identity::ReferenceRun;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const SCOPE: u32 = 90;
const RELATION: u32 = 80;
const COPIED: u32 = 40;
const MOVED_SOURCE: u32 = 30;
const BASE_SOURCE: u32 = 20;

type Rows = [[f64; 4]; 4];

fn occurrence(record_index: u32, placement: Option<Rows>) -> DesignComponentOccurrence {
    DesignComponentOccurrence::try_new(DesignComponentOccurrenceDraft {
        id: format!("{STREAM}:design-component-occurrence#{record_index}"),
        class_tag: "339".to_owned().try_into().unwrap(),
        record_index,
        byte_offset: u64::from(record_index),
        component_record_index: 7,
        component_guid: "2ad641b3-9ea3-4e5f-a4da-926c3faeccae"
            .to_owned()
            .try_into()
            .unwrap(),
        occurrence_guid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
            format!("00000000-0000-4000-8000-{record_index:012}"),
        )
        .unwrap()
        .into(),
        placement: match placement {
            None => DesignComponentOccurrencePlacement::Base,
            Some(rows) => DesignComponentOccurrencePlacement::Explicit {
                ordinal: std::num::NonZeroU32::new(record_index).unwrap(),
                transform: rows.try_into().unwrap(),
            },
        },
        owner_entity: 6,
    })
    .unwrap()
}

fn push_placement(bytes: &mut Vec<u8>, rows: Rows) {
    bytes.push(0);
    for value in rows.iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

/// The source and the copied record that a scope with the two stored
/// placements names. The native validator admits each scope that is read.
fn operands(
    source: Rows,
    copied: Rows,
    occurrences: &[DesignComponentOccurrence],
) -> Option<(u32, u32)> {
    let mut bytes = vec![0; 100];
    indexed_header(&mut bytes, *b"345", RELATION);
    bytes.extend_from_slice(&[0; 10]);
    push_marked_reference(&mut bytes, COPIED);
    bytes.extend_from_slice(&[0, 0]);
    push_marked_reference(&mut bytes, 81);
    bytes.push(0);
    push_marked_reference(&mut bytes, SCOPE);
    indexed_header(&mut bytes, *b"258", RELATION);
    let start = bytes.len();
    indexed_header(&mut bytes, *b"256", SCOPE);
    bytes.extend_from_slice(&[0; 9]);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 5]);
    push_marked_reference(&mut bytes, BASE_SOURCE);
    push_placement(&mut bytes, source);
    push_marked_reference(&mut bytes, BASE_SOURCE);
    bytes.extend_from_slice(&[0; 4]);
    push_marked_reference(&mut bytes, RELATION);
    bytes.push(1);
    push_placement(&mut bytes, copied);
    bytes.extend_from_slice(&lp_utf16_bytes(ZERO_GUID).unwrap());
    bytes.extend_from_slice(&[0; 3]);
    let reference_count_at = bytes.len();
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, RELATION);
    bytes.resize(start + 529, 0);
    indexed_header(&mut bytes, *b"257", SCOPE);
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#90",
        DesignFeatureKind::CopyPaste,
        SCOPE,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.byte_offset = u64_from_index(start);
            draft.frame_length = 529;
            draft.reference_count_offset = u64_from_index(reference_count_at);
            draft.reference_members = ReferenceRun::unlocated(vec![RELATION]);
            draft.layout_fixture_in_frame();
        })
        .unwrap();
    exact_copy_paste_component_operation(
        &bytes,
        &indexed_record_offsets_for_test(&bytes),
        &scope,
        occurrences,
    )
    .unwrap()
    .map(|operation| {
        let named = (
            operation.source_occurrence_record_index,
            operation.copied_occurrence_record_index,
        );
        if let DesignScopePayloadMut::CopyPaste(slot) = scope.payload_mut() {
            *slot = Some(operation);
        }
        assert_eq!(scope_findings(scope, occurrences), [""; 0]);
        named
    })
}

fn scope_findings(
    scope: DesignParameterScope,
    occurrences: &[DesignComponentOccurrence],
) -> Vec<String> {
    let scope_id = scope.id.clone();
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    {
        let mut native = crate::test_support::native_fixture::f3d_native_mut(&mut ir);
        native.design_record_headers.extend(
            [
                (RELATION, "345".to_owned().try_into().unwrap(), 100),
                (SCOPE, scope.class_tag.clone(), scope.byte_offset()),
            ]
            .map(
                |(record_index, class_tag, byte_offset)| DesignRecordHeader {
                    id: format!("{STREAM}:design-record-header#{record_index}"),
                    record_index,
                    class_tag,
                    byte_offset,
                },
            ),
        );
        native
            .design_component_occurrences
            .extend_from_slice(occurrences);
        native.design_parameter_scopes.push(scope);
    }
    crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, &ir).unwrap()
    })
    .into_iter()
    .filter(|finding| finding.entity.as_deref() == Some(scope_id.as_str()))
    .map(|finding| finding.message)
    .collect()
}

#[test]
fn a_copied_placement_that_differs_in_its_last_bit_names_the_copied_occurrence() {
    let copied = translation(1.1, 0.0, 0.0);
    let mut rounded = copied;
    rounded[0][3] = f64::from_bits(rounded[0][3].to_bits() + 1);
    for stored in [copied, rounded] {
        let occurrences = [
            occurrence(BASE_SOURCE, None),
            occurrence(COPIED, Some(stored)),
        ];
        assert_eq!(
            operands(translation(0.0, 0.0, 0.0), copied, &occurrences),
            Some((BASE_SOURCE, COPIED))
        );
    }
}

#[test]
fn the_source_is_the_occurrence_at_the_stored_source_placement() {
    let moved = translation(5.0, 0.0, 0.0);
    let copied = translation(9.0, 0.0, 0.0);
    let base = occurrence(BASE_SOURCE, None);
    let source = occurrence(MOVED_SOURCE, Some(moved));
    let copy = occurrence(COPIED, Some(copied));
    let identity = translation(0.0, 0.0, 0.0);
    for (stored, occurrences, expected) in [
        (moved, vec![source.clone(), copy.clone()], MOVED_SOURCE),
        (
            moved,
            vec![base.clone(), source.clone(), copy.clone()],
            MOVED_SOURCE,
        ),
        (
            identity,
            vec![base.clone(), source.clone(), copy.clone()],
            BASE_SOURCE,
        ),
        (
            translation(0.0, 3.6, 0.0),
            vec![base, source, copy],
            BASE_SOURCE,
        ),
    ] {
        assert_eq!(
            operands(stored, copied, &occurrences),
            Some((expected, COPIED)),
            "{stored:?}"
        );
    }
}

#[test]
fn two_occurrences_at_the_source_placement_name_no_source() {
    let moved = translation(5.0, 0.0, 0.0);
    let copied = translation(9.0, 0.0, 0.0);
    let occurrences = [
        occurrence(BASE_SOURCE, None),
        occurrence(MOVED_SOURCE, Some(moved)),
        occurrence(MOVED_SOURCE + 1, Some(moved)),
        occurrence(COPIED, Some(copied)),
    ];
    assert_eq!(operands(moved, copied, &occurrences), None);
}
