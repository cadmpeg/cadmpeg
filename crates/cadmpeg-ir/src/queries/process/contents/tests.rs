// SPDX-License-Identifier: Apache-2.0

use super::{contents, enclosing, At};
use crate::design::dimension::ParamRef;
use crate::test_support::process::document;

#[test]
fn the_walk_finds_the_values_a_record_holds() {
    let ir = document();
    let mill = &ir.process.operations[2];
    let found = contents(mill);
    let at: Vec<String> = found
        .choices
        .iter()
        .map(|choice| choice.at.to_string())
        .collect();
    assert_eq!(at, ["/heights/bottom/from"]);
    assert!(matches!(
        found.references.as_slice(),
        [(at, ParamRef::Process(id))]
            if at.to_string() == "/heights/bottom/offset/value"
                && id.as_str() == "test:process:parameter#depth"
    ));
    assert_eq!(
        found.workpieces,
        [(
            At(vec![
                "geometry".to_owned(),
                "0".to_owned(),
                "source".to_owned(),
                "value".to_owned(),
                "0".to_owned(),
            ]),
            Some(0)
        )]
    );
    assert_eq!(found.anchors.len(), 1);
}

#[test]
fn enclosing_compares_whole_segments() {
    let at = |segments: &[&str]| At(segments.iter().map(|&segment| segment.to_owned()).collect());
    let rows = [(at(&["a"]), 1)];
    let enclosing = enclosing(&rows);
    assert_eq!(enclosing(&at(&["a", "pick"])), Some(&1));
    assert_eq!(enclosing(&at(&["a/b", "pick"])), None);
}
