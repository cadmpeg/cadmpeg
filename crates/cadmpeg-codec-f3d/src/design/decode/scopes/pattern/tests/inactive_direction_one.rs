// SPDX-License-Identifier: Apache-2.0
//! A pattern payload whose direction one is not active.

fn owner(
    record_index: u32,
    local_ordinal: u32,
    evaluated_value: f64,
) -> crate::records::parameters::DesignParameterOwner {
    let evaluated_value_offset = 500 + u64::from(local_ordinal);
    crate::records::parameters::DesignParameterOwner::try_from(
        crate::records::parameters::DesignParameterOwnerWire {
            id: format!("f3d:Design/BulkStream.dat:design-parameter-owner#{record_index}"),
            byte_offset: evaluated_value_offset - 40,
            frame_length: 104,
            class_tag: crate::records::references::DesignClassTag::try_from("457".to_owned())
                .unwrap(),
            record_index,
            scope_record_index: 10,
            local_ordinal,
            evaluated_value,
            evaluated_value_offset,
            parameter_record_index: record_index + 1,
            owned_ordinal: local_ordinal,
            variant: Some(0),
            companion_record_index: record_index + 2,
        },
    )
    .unwrap()
}

#[test]
fn a_payload_v_direction_binds_when_only_direction_two_is_active() {
    let (scope, _, _) = super::distribution_inputs();
    let mut bytes = super::spacing_direction_frame();
    bytes[89..93].copy_from_slice(&10u32.to_le_bytes());
    let payload_start = bytes.len();
    bytes.extend(super::distribution_payload(1, None, 0));
    let owners = [
        owner(50, 0, 5.0),
        owner(51, 1, 3.0),
        owner(52, 2, 0.0),
        owner(53, 3, -0.9),
    ];
    let construction = super::tested_rectangular_pattern_construction(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        &owners,
    )
    .expect("rectangular-pattern construction");
    assert_eq!(construction.active_direction_count(), 1);
    let [direction] = construction.directions() else {
        panic!("one U-direction record");
    };
    assert_eq!(direction.record_index, 20);
    let secondary = construction
        .secondary_direction()
        .expect("payload V direction");
    assert_eq!(
        secondary.value,
        crate::test_support::reals([0.0, 0.0, -3.0])
    );
    assert_eq!(secondary.offset, u64::try_from(payload_start + 63).unwrap());
    let distribution = construction.distribution().expect("distribution block");
    assert!(distribution.symmetric.value);
    assert!(!distribution.total_extent.value);
}

#[test]
fn a_block_without_a_direction_two_record_reads_when_direction_one_has_count_one() {
    let (scope, _, _) = super::distribution_inputs();
    let owners = [
        owner(50, 0, 1.0),
        owner(51, 1, 3.0),
        owner(52, 2, 0.0),
        owner(53, 3, 10.9),
    ];
    let construction = |payload: &[u8]| {
        let mut bytes = super::spacing_direction_frame();
        bytes.extend_from_slice(payload);
        super::tested_rectangular_pattern_construction(
            &bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
            &scope,
            &owners,
        )
        .expect("rectangular-pattern construction")
    };
    for (distance_type, total_extent) in [(0, false), (1, true)] {
        let payload = super::instance_references::payload_with_references(3, distance_type);
        let pattern = construction(&payload);
        assert_eq!(
            pattern
                .secondary_direction()
                .expect("payload V direction")
                .value,
            crate::test_support::reals([0.0, 0.0, -3.0])
        );
        let distribution = pattern.distribution().expect("distribution block");
        assert_eq!(distribution.total_extent.value, total_extent);
    }

    let payload = super::instance_references::payload_with_references(3, 1);
    // The payload names another direction-one record.
    let mut other_record = payload.clone();
    other_record[123] = 21;
    assert!(construction(&other_record).distribution().is_none());
    // The payload states no V displacement.
    let mut no_displacement = payload;
    no_displacement[63..87].fill(0);
    assert!(construction(&no_displacement).distribution().is_none());
}

/// The spacing direction record `20` renumbered to `30`, with selection `33`.
fn second_direction_frame() -> Vec<u8> {
    let mut bytes = super::spacing_direction_frame();
    for offset in [7, 123, 185, 199, 228] {
        bytes[offset] += 10;
    }
    bytes
}

#[test]
fn an_unassigned_only_record_is_charged_as_the_record_of_direction_two() {
    use crate::design::test_support::indexed_record_offsets_for_test;
    let (mut scope, _, _) = super::distribution_inputs();
    scope
        .try_edit(|draft| {
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(vec![100, 20, 23, 30, 33]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    // The direction records of the pattern, and whether the last one is charged.
    let stated = |bytes: &[u8], first_count: f64| {
        let records = indexed_record_offsets_for_test(bytes);
        let owners = [
            owner(50, 0, first_count),
            owner(51, 1, 3.0),
            owner(52, 2, 0.0),
            owner(53, 3, 10.9),
        ];
        let construction =
            super::tested_rectangular_pattern_construction(bytes, &records, &scope, &owners)
                .expect("rectangular-pattern construction");
        let loss = super::super::lone_direction_two_record_loss(
            bytes,
            &records,
            &scope,
            &construction,
            &std::collections::HashMap::new(),
        );
        if let Some(loss) = &loss {
            assert_eq!(
                loss.code,
                crate::loss::F3dLossCode::FeatureRectangularPatternDirectionTwoRecordAssumed.kind()
            );
        }
        let directions = construction
            .directions()
            .iter()
            .map(|direction| direction.record_index)
            .collect::<Vec<_>>();
        (directions, loss.is_some())
    };
    let with_payload = |payload: &[u8]| {
        let mut bytes = super::spacing_direction_frame();
        bytes.extend_from_slice(payload);
        bytes
    };

    // No payload, with direction one at count one and at zero distance.
    let alone = super::spacing_direction_frame();
    assert_eq!(stated(&alone, 1.0), (vec![20], true));
    assert_eq!(stated(&alone, 5.0), (vec![20], true));
    // Two direction records: the second one is that of direction two.
    let mut two = alone;
    two.extend(second_direction_frame());
    assert_eq!(stated(&two, 1.0), (vec![30], false));

    // The payload names the record as that of direction one and carries V.
    let payload = super::instance_references::payload_with_references(3, 1);
    assert_eq!(stated(&with_payload(&payload), 1.0), (vec![20], false));
    // The payload carries no V displacement.
    let mut no_displacement = payload.clone();
    no_displacement[63..87].fill(0);
    assert_eq!(
        stated(&with_payload(&no_displacement), 1.0),
        (vec![20], true)
    );
    let mut zero_distance = super::distribution_payload(0, None, 1);
    zero_distance[63..87].fill(0);
    assert_eq!(stated(&with_payload(&zero_distance), 5.0), (vec![20], true));
    // The block names the record as that of direction two.
    let mut named = payload;
    named[123] = 21;
    let mut reference = Vec::new();
    crate::test_support::push_marked_reference(&mut reference, 20);
    named.splice(133..134, reference);
    assert_eq!(stated(&with_payload(&named), 1.0), (vec![20], false));
}
