// SPDX-License-Identifier: Apache-2.0
//! Records of a real save whose own references are spelled or repeated in
//! another way: a point-direction carrier and an occurrence paste.

use super::super::{occurrence_transfer, silhouette_split};
use crate::design::decode::meta::stream_types_by_entity;
use crate::design::test_support::indexed_record_offsets_for_test;
use crate::test_support::native_fixture::{decode_full, f3d_native};
use crate::test_support::{push_reference_u64, typed_local_reference, with_decode_context};
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::scope::DesignParameterScope;
use cadmpeg_f3d_native::records::feature::silhouette_split::DesignSilhouetteDirection;

const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";

fn save(archive: &[u8]) -> (Vec<u8>, F3dNative) {
    let bulk = std::cell::RefCell::new(Vec::new());
    crate::test_support::zip_fixture::with_member(archive, DESIGN, |payload| {
        *bulk.borrow_mut() = payload.to_vec();
        payload.to_vec()
    });
    (bulk.into_inner(), f3d_native(decode_full(archive).ir()))
}

fn scope_of_kind(native: &F3dNative, kind: &str) -> DesignParameterScope {
    let mut scopes = native
        .design_parameter_scopes
        .iter()
        .filter(|scope| scope.kind_name() == kind);
    let scope = scopes.next().expect("a scope of the kind").clone();
    assert!(scopes.next().is_none());
    scope
}

/// Moves the positions of `scope` that are after `from` by `by`.
fn moved(scope: &DesignParameterScope, from: usize, by: i64) -> DesignParameterScope {
    let mut scope = scope.clone();
    let place = |at: u64| {
        if at > u64_from_index(from) {
            at.checked_add_signed(by).unwrap()
        } else {
            at
        }
    };
    scope
        .try_edit(|draft| {
            let start = place(draft.byte_offset);
            draft.paired_byte_offset = place(draft.paired_byte_offset);
            draft.frame_length = draft.paired_byte_offset - start;
            draft.byte_offset = start;
            draft.reference_count_offset = place(draft.reference_count_offset);
            draft.kind_offset = place(draft.kind_offset);
            draft.feature_ordinal_offset = place(draft.feature_ordinal_offset);
            draft.previous_history_state_id_offset =
                draft.previous_history_state_id_offset.map(place);
            if let Some(label) = &mut draft.label {
                label.offset = place(label.offset);
            }
            draft.reference_members = cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                draft
                    .reference_members
                    .values()
                    .zip(draft.reference_members.offsets())
                    .map(
                        |(&value, &offset)| cadmpeg_f3d_native::records::identity::Located {
                            value,
                            offset: place(offset),
                        },
                    )
                    .collect(),
            );
        })
        .unwrap();
    scope
}

fn carrier_of(
    bytes: &[u8],
    scope: &DesignParameterScope,
    types: &crate::design::decode::meta::StreamTypes<'_>,
) -> Option<DesignSilhouetteDirection> {
    let records = indexed_record_offsets_for_test(bytes);
    with_decode_context(|ctx| {
        silhouette_split::decode(ctx, bytes, &records, scope, types, &mut Vec::new())
    })
    .unwrap()
    .expect("a silhouette split")
    .carrier
}

#[test]
fn a_silhouette_carrier_reads_a_typed_selector() {
    let (bytes, native) = save(include_bytes!(
        "../../../../../../../corpus/f3d/silhouette_split_solid.f3d"
    ));
    let scope = scope_of_kind(&native, "SilhouetteSplit");
    let types = stream_types_by_entity(&native.design_types, DESIGN);
    let mut members = scope.reference_members().values().copied();
    let (carrier, selector) = (members.next().unwrap(), members.next().unwrap());
    let read = |bytes: &[u8], scope: &DesignParameterScope| carrier_of(bytes, scope, &types);
    let stored = read(&bytes, &scope).expect("the stored carrier");
    assert!(stored.selection.is_some());

    let records = indexed_record_offsets_for_test(&bytes);
    let (start, end) = records.frames(carrier).next().unwrap();
    let mut plain = Vec::new();
    push_reference_u64(&mut plain, u64::from(selector));
    let mut inputs = bytes[start..end]
        .windows(plain.len())
        .enumerate()
        .filter(|(_, window)| *window == plain);
    let input = start + inputs.next().expect("the input reference").0;
    assert!(inputs.next().is_none());
    let mut reference = Vec::new();
    typed_local_reference(
        &mut reference,
        u64::from(selector),
        "11111111-2222-3333-4444-555555555555",
    );
    let grown = i64::try_from(reference.len() - plain.len()).unwrap();
    let mut typed = bytes.clone();
    typed.splice(input..input + plain.len(), reference);
    let carrier_read = read(&typed, &moved(&scope, input, grown)).expect("a typed input");
    assert_eq!(carrier_read.direction, stored.direction);
    let mut selection = stored.selection.unwrap();
    assert!(selection.primary_identity_offset > u64::try_from(input).unwrap());
    selection.primary_identity_offset = selection
        .primary_identity_offset
        .checked_add_signed(grown)
        .unwrap();
    assert_eq!(carrier_read.selection, Some(selection));
}

#[test]
fn a_silhouette_carrier_takes_no_selection_from_a_repeated_selector() {
    let (bytes, native) = save(include_bytes!(
        "../../../../../../../corpus/f3d/silhouette_split_solid.f3d"
    ));
    let scope = scope_of_kind(&native, "SilhouetteSplit");
    let types = stream_types_by_entity(&native.design_types, DESIGN);
    let stored = carrier_of(&bytes, &scope, &types).expect("the stored carrier");
    let selector = *scope.reference_members().values().nth(1).unwrap();
    let records = indexed_record_offsets_for_test(&bytes);
    let (start, end) = records.frames(selector).next().unwrap();
    let mut repeated = bytes.clone();
    repeated.extend_from_slice(&bytes[start..end + 11]);
    let carrier_read = carrier_of(&repeated, &scope, &types).expect("the carrier");
    assert_eq!(carrier_read.direction, stored.direction);
    assert_eq!(carrier_read.selection, None);
}

#[test]
fn a_paste_from_the_identity_placement_keeps_its_whole_transfer() {
    use cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferSource;
    use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

    let (bytes, native) = save(include_bytes!(
        "../../../../../../../corpus/f3d/occurrence_moved_second_instance.f3d"
    ));
    let scope = scope_of_kind(&native, "CopyPaste");
    let types = stream_types_by_entity(&native.design_types, DESIGN);
    let read = |bytes: &[u8], scope: &DesignParameterScope| {
        let records = indexed_record_offsets_for_test(bytes);
        occurrence_transfer::exact_occurrence_transfer(bytes, &records, scope, &types)
    };
    let stored = read(&bytes, &scope).expect("the stored transfer");
    let DesignOccurrenceTransferSource::Copy {
        source_transform_offset: Some(at),
        ..
    } = stored.source
    else {
        panic!("a copy with a source matrix: {:?}", stored.source)
    };
    let at = usize::try_from(at).unwrap();
    let mut identity = bytes.clone();
    identity.splice(at - 1..at + 128, [1]);
    let transfer = read(&identity, &moved(&scope, at, -128)).expect("the identity form");
    assert_eq!(
        transfer.source,
        DesignOccurrenceTransferSource::Copy {
            source_transform: SketchPlacementMatrix::IDENTITY,
            source_transform_offset: None,
        }
    );
    assert_eq!(transfer.target_transform, stored.target_transform);
    assert_eq!(transfer.target_owner, stored.target_owner);
}

#[test]
fn a_paste_whose_relation_is_stored_twice_is_refused() {
    let (bytes, native) = save(include_bytes!(
        "../../../../../../../corpus/f3d/occurrence_moved_second_instance.f3d"
    ));
    let scope = scope_of_kind(&native, "CopyPaste");
    let types = stream_types_by_entity(&native.design_types, DESIGN);
    let read = |bytes: &[u8], scope: &DesignParameterScope| {
        let records = indexed_record_offsets_for_test(bytes);
        occurrence_transfer::exact_occurrence_transfer(bytes, &records, scope, &types)
    };
    let relation = read(&bytes, &scope)
        .expect("the stored transfer")
        .relation_record_index;
    let records = indexed_record_offsets_for_test(&bytes);
    let (start, end) = records.frames(relation).next().unwrap();
    let after = records.next_offset(end + 1).unwrap();
    let copy = bytes[start..after].to_vec();
    let mut repeated = bytes.clone();
    repeated.splice(after..after, copy.iter().copied());
    let grown = i64::try_from(copy.len()).unwrap();
    assert_eq!(read(&repeated, &moved(&scope, after - 1, grown)), None);
}

#[test]
fn a_cut_paste_reads_a_removal_under_its_other_kind_name() {
    let (bytes, native) = save(include_bytes!(
        "../../../../../../../corpus/f3d/occurrence_moved_into_component.f3d"
    ));
    let scope = scope_of_kind(&native, "CutPaste");
    let types = stream_types_by_entity(&native.design_types, DESIGN);
    let records = indexed_record_offsets_for_test(&bytes);
    let read = |bytes: &[u8]| {
        occurrence_transfer::exact_occurrence_transfer(bytes, &records, &scope, &types)
    };
    let stored = read(&bytes).expect("the stored transfer");

    let utf16 =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    let (remove, delete) = (utf16("RemoveInstance"), utf16("DeleteInstance"));
    let mut names = memchr::memmem::find_iter(&bytes, &remove);
    let name = names.next().expect("the removal");
    assert!(names.next().is_none());
    let mut renamed = bytes.clone();
    renamed[name..name + delete.len()].copy_from_slice(&delete);
    assert_eq!(read(&renamed), Some(stored));
}

#[test]
fn a_cut_paste_reads_a_removal_that_its_item_tail_ends() {
    use cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferSource;

    let (bytes, native) = save(include_bytes!(
        "../../../../../../../corpus/f3d/occurrence_moved_into_component.f3d"
    ));
    let scope = scope_of_kind(&native, "CutPaste");
    let types = stream_types_by_entity(&native.design_types, DESIGN);
    let read = |bytes: &[u8], scope: &DesignParameterScope| {
        let records = indexed_record_offsets_for_test(bytes);
        let intent =
            occurrence_transfer::occurrence_transfer_intent(bytes, &records, scope, &types)
                .expect("a cut paste");
        (
            occurrence_transfer::exact_occurrence_transfer(bytes, &records, scope, &types)
                .map(|transfer| transfer.source),
            intent.source_owner_component_record_index,
        )
    };
    let (source, intended) = read(&bytes, &scope);
    let Some(DesignOccurrenceTransferSource::Cut {
        removal_record_index,
        source_owner,
        ..
    }) = source
    else {
        panic!("a cut source: {source:?}")
    };

    let records = indexed_record_offsets_for_test(&bytes);
    let (_, paired) = records.frames(removal_record_index).next().unwrap();
    let mut trailed = bytes.clone();
    trailed.splice(paired..paired, [0xaa; 3]);
    assert_eq!(
        (intended, read(&trailed, &moved(&scope, paired, 3))),
        (Some(source_owner.component), (None, None))
    );
}

#[test]
fn a_component_paste_reads_the_identity_placement_and_one_relation() {
    let (bytes, native) = save(include_bytes!(
        "../../../../../../../corpus/f3d/occurrence_moved_second_instance.f3d"
    ));
    let scope = scope_of_kind(&native, "CopyPaste");
    let read = |bytes: &[u8], scope: &DesignParameterScope| {
        super::super::component_constructions::exact_copy_paste_component_operation(
            bytes,
            &indexed_record_offsets_for_test(bytes),
            scope,
            &native.design_component_occurrences,
        )
        .unwrap()
    };
    let stored = read(&bytes, &scope).expect("the stored paste");

    let records = indexed_record_offsets_for_test(&bytes);
    let (start, end) = records
        .frames(stored.relation_record_index)
        .next()
        .expect("the relation");
    let copy = bytes[start..end + 11].to_vec();
    let mut repeated = bytes.clone();
    repeated.splice(end + 11..end + 11, copy.iter().copied());
    let grown = i64::try_from(copy.len()).unwrap();
    assert_eq!(read(&repeated, &moved(&scope, end + 10, grown)), None);

    let types = stream_types_by_entity(&native.design_types, DESIGN);
    let transfer = occurrence_transfer::exact_occurrence_transfer(&bytes, &records, &scope, &types)
        .expect("the stored transfer");
    let cadmpeg_f3d_native::records::feature::occurrence_transfer::DesignOccurrenceTransferSource::Copy {
        source_transform_offset: Some(at),
        ..
    } = transfer.source
    else {
        panic!("a copy with a source matrix: {:?}", transfer.source)
    };
    let at = usize::try_from(at).unwrap();
    let mut identity = bytes.clone();
    identity.splice(at - 1..at + 128, [1]);
    let paste = read(&identity, &moved(&scope, at, -128)).expect("the identity form");
    assert_eq!(
        paste.source_transform,
        cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix::IDENTITY
    );
    assert_eq!(paste.copied_transform, stored.copied_transform);
}
