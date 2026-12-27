// SPDX-License-Identifier: Apache-2.0

use crate::parse;
use crate::test_support::{p21_exchange, with_service_context};

#[test]
fn counts_each_name_and_keeps_the_first_five_in_source_order() {
    let source = p21_exchange(
        "4;2",
        "ANCHOR;<4f0f2f0e-8a8a-5d1e-9f61-3b8f3c0a0001>=#1;\
         <two>=#1;<three>=#1;<four>=#1;<five>=#1;<six>=#1;\
         ENDSEC;DATA;#1=ADVANCED_FACE('',(),#2,.T.);ENDSEC;",
    );
    let (exchange, _) =
        with_service_context(source.as_bytes(), parse::parse_inner).expect("entity anchors");
    let kinds = super::collect(&exchange);
    assert_eq!(kinds.len(), 1);
    let names = &kinds["ADVANCED_FACE"];
    assert_eq!(names.count, 6);
    assert_eq!(
        names.first_names,
        [
            "4f0f2f0e-8a8a-5d1e-9f61-3b8f3c0a0001",
            "two",
            "three",
            "four",
            "five"
        ]
    );
    assert_eq!(names.first_offset, source.find("#1=ADVANCED_FACE").unwrap());
}
