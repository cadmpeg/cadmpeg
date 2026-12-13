// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::decode::test_support::service_decode_context;

#[test]
fn pattern_seed_entries_keep_references_resolve_objects_and_keep_empty_slots() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    reader.open.push(("moCirPattern_c".into(), 100));
    reader.positions.insert(7, 20);
    reader.names.insert(20, "Seed".into());
    let list = Ptr::Obj {
        class: "suObList".into(),
        value: V::List(vec![
            V::from(Ptr::Ref {
                index: 9,
                class: None,
            }),
            V::from(Ptr::Obj {
                class: "moFeature_c".into(),
                value: V::map([("n", V::map([("name", V::from("Seed"))]))]),
            }),
            V::from(Ptr::Null),
        ]),
    };
    reader.note_pattern_seeds(&list);
    assert_eq!(reader.pattern_seeds.len(), 1);
    assert_eq!(reader.pattern_seeds[0].at, 100);
    assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(9), Some(7), None]);
    reader.positions.insert(8, 30);
    reader.names.insert(30, "Seed".into());
    reader.note_pattern_seeds(&list);
    assert_eq!(reader.pattern_seeds.len(), 1);
    assert_eq!(reader.pattern_seeds[0].seeds, vec![Some(9), None, None]);
}

#[test]
fn a_pattern_axis_tail_belongs_to_the_open_pattern() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    reader.open.push(("moCirPattern_c".into(), 100));
    reader.note_pattern_seeds(&Ptr::Obj {
        class: "suObList".into(),
        value: V::List(Vec::new()),
    });
    let axis = [0.0, 1.0, 2.0, 3.0, 0.0, 0.0, 1.0];
    reader.note_pattern_axis(&V::List(axis.into_iter().map(V::F).collect()), 1);
    assert_eq!(reader.pattern_seeds[0].axis, Some((axis, 1)));
    reader.note_pattern_axis(&V::List(vec![V::F(0.0); 6]), 0);
    assert_eq!(reader.pattern_seeds[0].axis, Some((axis, 1)));
}
