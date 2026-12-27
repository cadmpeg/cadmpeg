// SPDX-License-Identifier: Apache-2.0
//! Counted fixed-width lists and the IGES 5.3 §2.2.3 defaulted final item.

use super::tests::integer_parameter_record;
use super::{CountedList, DefaultTailCount, ParameterRecord};

fn counted_record_with_suffix(
    declared: usize,
    item_tokens: usize,
    suffix_tokens: usize,
) -> (ParameterRecord, usize) {
    let mut values = vec![
        0,
        i64::try_from(declared).expect("test declared count fits i64"),
    ];
    values.extend(std::iter::repeat_n(0, item_tokens));
    let list_end = values.len();
    values.extend(std::iter::repeat_n(0, suffix_tokens));
    (integer_parameter_record(1, &values), list_end)
}

#[test]
fn a_complete_item_before_a_partial_item_admits_both() {
    let stride = 20;
    let record = integer_parameter_record(1, &{
        let mut values = vec![0, 2];
        values.extend(std::iter::repeat_n(0, stride + 9));
        values
    });

    assert_eq!(
        record.counted(CountedList::after(1, stride), record.parameter_end()),
        DefaultTailCount::Held(2)
    );
}

#[test]
fn a_list_that_a_suffix_follows_holds_only_its_complete_items() {
    let stride = 20;
    let declared = 2;
    let (record, list_end) = counted_record_with_suffix(declared, stride + 9, 2);
    let complete = (stride + 9) / stride;

    assert_eq!(
        record.counted(CountedList::after(1, stride), list_end),
        DefaultTailCount::Overdeclared(super::OverdeclaredCount {
            declared,
            present: complete
        })
    );

    let (exact, exact_end) = counted_record_with_suffix(1, stride, 2);
    assert_eq!(
        exact.counted(CountedList::after(1, stride), exact_end),
        DefaultTailCount::Held(1)
    );
}

#[test]
fn a_bounded_count_rejects_a_product_that_overflows_without_panicking() {
    let record = integer_parameter_record(1, &[0, i64::MAX, 0, 0]);

    assert_eq!(record.count_with_stride_before(1, 7, 4), None);
    assert_eq!(record.count_with_stride_before(1, 1, 4), None);
}

#[test]
fn a_list_that_starts_past_the_end_of_its_record_holds_no_item() {
    let declared = |count| integer_parameter_record(1, &[0, count, 0]);
    let list = CountedList::after(1, 1).at(6);

    for list in [list, list.whole()] {
        assert_eq!(
            declared(2).counted(list, 3),
            DefaultTailCount::Overdeclared(super::OverdeclaredCount {
                declared: 2,
                present: 0
            })
        );
        assert_eq!(declared(0).counted(list, 3), DefaultTailCount::Held(0));
        assert_eq!(declared(2).counted(list, 1), DefaultTailCount::Unreadable);
    }
}
