// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn apply_slot_repeats_matches_reference_across_edge_and_error_cases() {
    fn reference_apply(
        membership: &AsmHistoricalEntityDelta,
        rows: &AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
        family: &mut Vec<i64>,
        updated_records: &[i64],
        trusted_sorted: bool,
    ) -> Result<(), AsmTransitionError> {
        if rows.is_empty()
            && membership.inserted.is_empty()
            && membership.deleted.is_empty()
            && membership.updated.is_empty()
        {
            return Ok(());
        }
        if rows.is_empty() && !family.windows(2).any(|pair| pair[0] == pair[1]) {
            let mut paged = crate::history_records::PagedSlots::from(std::mem::take(family));
            let res =
                apply_membership_paged(membership, &mut paged, updated_records, trusted_sorted);
            *family = paged.to_vec();
            return res;
        }
        let mut repeats = {
            let paged = crate::history_records::PagedSlots::from(family.clone());
            slot_repeats(&paged).ok_or(AsmTransitionError::UnsortedFamily)?
        };
        let mut slots = family.clone();
        slots.dedup();
        {
            let mut paged_slots =
                crate::history_records::PagedSlots::from(std::mem::take(&mut slots));
            apply_membership_paged(membership, &mut paged_slots, updated_records, true)?;
            slots = paged_slots.to_vec();
        }
        rows.apply_inner(&mut repeats, true)?;
        if repeats
            .iter()
            .any(|repeat| repeat.count < 2 || slots.binary_search(&repeat.slot).is_err())
        {
            return Err(AsmTransitionError::MembershipCoverage);
        }
        let mut repeats = repeats.iter().peekable();
        family.clear();
        for slot in slots {
            let count = if repeats.peek().is_some_and(|repeat| repeat.slot == slot) {
                repeats.next().map_or(1, |repeat| repeat.count)
            } else {
                1
            };
            let count =
                usize::try_from(count).map_err(|_| AsmTransitionError::MembershipCoverage)?;
            family
                .try_reserve(count)
                .map_err(|_| AsmTransitionError::MembershipCoverage)?;
            for _ in 0..count {
                family.push(slot);
            }
        }
        Ok(())
    }

    type RepeatCase = (
        Vec<i64>,
        AsmHistoricalEntityDelta,
        AsmHistoricalRowDelta<AsmHistoricalSlotRepeat>,
        Vec<i64>,
    );
    let cases: Vec<RepeatCase> = vec![
        // Empty delta on repeated family
        (
            vec![1, 1, 2, 3, 3, 3],
            AsmHistoricalEntityDelta::default(),
            AsmHistoricalRowDelta::default(),
            vec![],
        ),
        // Insert single slot with repeat count 3 at front, middle, end
        (
            vec![2, 2, 5, 8],
            AsmHistoricalEntityDelta {
                inserted: vec![1, 4, 9],
                deleted: vec![],
                updated: vec![2],
            },
            AsmHistoricalRowDelta {
                set: vec![
                    AsmHistoricalSlotRepeat { slot: 1, count: 3 },
                    AsmHistoricalSlotRepeat { slot: 4, count: 2 },
                    AsmHistoricalSlotRepeat { slot: 9, count: 4 },
                ],
                removed: vec![],
            },
            vec![2, 10],
        ),
        // Pure shrink / delete repeated and single slots
        (
            vec![1, 1, 2, 3, 3, 3, 4, 5, 5],
            AsmHistoricalEntityDelta {
                inserted: vec![],
                deleted: vec![1, 4],
                updated: vec![3],
            },
            AsmHistoricalRowDelta {
                set: vec![AsmHistoricalSlotRepeat { slot: 3, count: 2 }],
                removed: vec![1, 5],
            },
            vec![1, 3, 4],
        ),
        // Mixed grow and shrink across multiple runs
        (
            vec![1, 1, 1, 2, 4, 4, 6, 7, 7],
            AsmHistoricalEntityDelta {
                inserted: vec![3, 8],
                deleted: vec![2],
                updated: vec![4],
            },
            AsmHistoricalRowDelta {
                set: vec![
                    AsmHistoricalSlotRepeat { slot: 1, count: 2 },
                    AsmHistoricalSlotRepeat { slot: 3, count: 3 },
                    AsmHistoricalSlotRepeat { slot: 6, count: 2 },
                    AsmHistoricalSlotRepeat { slot: 8, count: 2 },
                ],
                removed: vec![4, 7],
            },
            vec![2, 4],
        ),
        // Delete repeated slot without removing repeat row -> MembershipCoverage
        (
            vec![1, 1, 2],
            AsmHistoricalEntityDelta {
                inserted: vec![],
                deleted: vec![1],
                updated: vec![],
            },
            AsmHistoricalRowDelta::default(),
            vec![],
        ),
        // Remove absent repeat row (slot occurs once) -> RemovedRowAbsent
        (
            vec![1, 2, 2],
            AsmHistoricalEntityDelta::default(),
            AsmHistoricalRowDelta {
                set: vec![],
                removed: vec![1],
            },
            vec![],
        ),
        // Coverage error at slot 1 AND RemovedRowAbsent at slot 5 -> RemovedRowAbsent wins
        (
            vec![1, 5, 9, 9],
            AsmHistoricalEntityDelta::default(),
            AsmHistoricalRowDelta {
                set: vec![AsmHistoricalSlotRepeat { slot: 1, count: 1 }],
                removed: vec![5],
            },
            vec![],
        ),
        // Both set and removed on an existing repeat row
        (
            vec![2, 2, 2, 5],
            AsmHistoricalEntityDelta::default(),
            AsmHistoricalRowDelta {
                set: vec![AsmHistoricalSlotRepeat { slot: 2, count: 4 }],
                removed: vec![2],
            },
            vec![],
        ),
        // Deleted absent before inserted present
        (
            vec![2, 2, 4],
            AsmHistoricalEntityDelta {
                inserted: vec![4],
                deleted: vec![1],
                updated: vec![],
            },
            AsmHistoricalRowDelta::default(),
            vec![],
        ),
        // Invalid update
        (
            vec![2, 2, 5],
            AsmHistoricalEntityDelta {
                inserted: vec![],
                deleted: vec![],
                updated: vec![2, 2],
            },
            AsmHistoricalRowDelta::default(),
            vec![2],
        ),
        // Unsorted family
        (
            vec![3, 1, 1],
            AsmHistoricalEntityDelta {
                inserted: vec![2],
                deleted: vec![],
                updated: vec![],
            },
            AsmHistoricalRowDelta::default(),
            vec![],
        ),
    ];

    for (idx, (initial, membership, rows, updated_records)) in cases.into_iter().enumerate() {
        let mut expected = initial.clone();
        let expected_res =
            reference_apply(&membership, &rows, &mut expected, &updated_records, false);
        let mut actual = initial;
        let actual_res =
            apply_slot_repeats_inner(&membership, &rows, &mut actual, &updated_records, false);
        assert_eq!(actual_res, expected_res, "result mismatch in case {idx}");
        if actual_res.is_ok() {
            assert_eq!(actual, expected, "family mismatch in case {idx}");
        }
    }
}

#[test]
fn a_repeat_count_that_no_memory_holds_is_not_a_contradiction_in_the_file() {
    for slots in [vec![], vec![7, 8], vec![7, 7]] {
        let mut family = crate::history_records::PagedSlots::from(slots);
        let edit = RunEdit {
            key: 7,
            rows: RepeatedSlot {
                slot: 7,
                count: usize::MAX,
            },
            present: false,
        };
        assert_eq!(
            edit_pages(&mut family, &|slot| *slot, &[edit]),
            Err(AsmTransitionError::Allocation)
        );
    }
}
