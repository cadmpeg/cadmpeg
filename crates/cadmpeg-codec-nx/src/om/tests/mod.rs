// SPDX-License-Identifier: Apache-2.0
//! Unit and fixture tests for OM wire parsers owned by `om`.

#[test]
fn unique_candidate_stops_after_second_hit() {
    let mut yielded = 0;
    let result = super::unique_candidate((0..).inspect(|_| {
        yielded += 1;
    }));

    assert_eq!(result, None);
    assert_eq!(yielded, 2);
}

#[test]
fn marker_strings_keep_each_frames_length_and_offset() {
    let printable = [0x66, 0x32, 0x03, 0x04, b'A', b'b', 0];
    let strings = super::string_values(&printable, 10);
    assert_eq!(
        strings
            .iter()
            .map(|value| (value.offset, value.value.as_str()))
            .collect::<Vec<_>>(),
        [(10, "Ab")]
    );
    let mut broken = printable;
    broken[6] = b'x';
    assert!(super::string_values(&broken, 10).is_empty());

    let uuid_text = "01234567-89ab-cdef-0123-456789abcdef";
    let mut uuid = vec![0x00, 0x03, 0x26];
    uuid.extend_from_slice(uuid_text.as_bytes());
    uuid.push(0);
    let values = super::uuid_string_values(&uuid, 4);
    assert_eq!(
        values
            .iter()
            .map(|value| (value.offset, value.value.as_str()))
            .collect::<Vec<_>>(),
        [(5, uuid_text)]
    );
    assert!(super::uuid_string_values(&uuid, usize::MAX).is_empty());
    *uuid.last_mut().unwrap() = b'x';
    assert!(super::uuid_string_values(&uuid, 4).is_empty());

    let surface = [0x66, 0x1b, 0x03, 0x04, b'F', b'a', b'c', b'e', 0];
    let surfaces = super::surface_payload_strings(&surface);
    assert_eq!(
        surfaces
            .iter()
            .map(|value| (value.offset, value.value.as_str()))
            .collect::<Vec<_>>(),
        [(0, "Face")]
    );
    assert!(super::surface_payload_strings(&printable).is_empty());
    assert!(super::string_values(&surface, 0).is_empty());
}

fn operation_labels(bytes: &[u8], base_offset: usize) -> Vec<crate::om::OperationLabel<'_>> {
    {
        crate::om::operation_labels(
            bytes,
            base_offset,
            &crate::om::validated_operation_headers(bytes, base_offset),
        )
    }
}

fn operation_records_with_labels_and_ordinals<'a>(
    bytes: &'a [u8],
    base_offset: usize,
    labels: &[crate::om::OperationLabel<'a>],
) -> Vec<(usize, crate::om::operation_record::OperationRecord<'a>)> {
    {
        crate::om::operation_records_with_labels_and_ordinals(
            bytes,
            base_offset,
            &crate::om::validated_operation_headers(bytes, base_offset),
            labels,
        )
    }
}

#[track_caller]
pub(super) fn assert_classes_required(
    classes: &mut [crate::om::TypeDefinition<'_>],
    required: impl IntoIterator<Item = usize>,
    admits: impl Fn(&[crate::om::TypeDefinition<'_>]) -> bool,
) {
    for index in required {
        let name = classes[index].name;
        classes[index].name = "UGS::OTHER";
        assert!(!admits(classes), "admitted without {name}");
        classes[index].name = name;
    }
}

pub(super) fn section_budget() -> cadmpeg_core::decode::WorkBudget {
    cadmpeg_core::decode::WorkBudget::new(super::MAX_INDEXED_SECTION_REGISTRY_WORK)
}

mod index_and_lanes;
mod instances_and_stores;
mod operation_records;
mod operation_state;
