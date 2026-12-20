// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, outer_header};
use crate::test_support::parasolid::sequence::{direct_sequence_of, loopless_nodes};

#[test]
fn a_partition_of_a_direct_schema_without_field_lists_charges_the_assumed_lists() {
    let (stream, _) = direct_sequence_of("SCH_999_16100", &loopless_nodes(50));
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &stream));
    let result = decode(source);
    let losses = &result.report().losses;
    let assumed: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::KernelSchemaFieldsAssumed.kind())
        .collect();
    let [assumed] = assumed.as_slice() else {
        panic!("one loss states the assumed field lists: {losses:?}");
    };
    assert!(assumed.message.contains("16100"), "{}", assumed.message);
    assert!(
        assumed.message.contains("base 13006"),
        "{}",
        assumed.message
    );
}

#[test]
fn a_partition_of_an_established_schema_charges_no_assumed_lists() {
    let (stream, _) = direct_sequence_of("SCH_999_13006", &loopless_nodes(50));
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &stream));
    let result = decode(source);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != SldprtLossCode::KernelSchemaFieldsAssumed.kind()));
}
