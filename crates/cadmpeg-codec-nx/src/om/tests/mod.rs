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

/// `record` with `payload` in place of its own, at the same offset and label.
pub(super) fn with_payload<'a>(
    record: crate::om::operation_record::OperationPayload<'a>,
    payload: &'a [u8],
) -> crate::om::operation_record::OperationPayload<'a> {
    crate::om::operation_record::OperationPayload::new(
        payload,
        record.payload_offset(),
        record.name(),
    )
    .unwrap()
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

/// `admits` refuses `classes` when any one definition in `required` is renamed.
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

/// The registry budget the container gives one payload's section search.
pub(super) fn section_budget() -> cadmpeg_core::decode::WorkBudget {
    cadmpeg_core::decode::WorkBudget::new(super::MAX_INDEXED_SECTION_REGISTRY_WORK)
}

pub(super) fn message_bytes(text: &[u8], value: &[u8], count_or_severity: [u8; 2]) -> Vec<u8> {
    let declared_length = u8::try_from(text.len() + 2).expect("short synthesized message");
    let mut bytes = vec![0x03, declared_length];
    bytes.extend_from_slice(text);
    bytes.extend([0, 0, 0, 0, 0]);
    bytes.extend_from_slice(value);
    bytes.extend(count_or_severity);
    bytes
}

mod control_lanes;
mod index_and_lanes;
mod instances_and_stores;
mod operation_records;
mod operation_state;
mod pattern_lanes;
mod sketch_payload;
