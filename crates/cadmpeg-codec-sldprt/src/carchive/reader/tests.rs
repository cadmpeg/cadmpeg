// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::recursion_depth_policy;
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
fn a_swallowed_depth_stop_cannot_register_objects_or_resolve_later_tags() {
    use crate::test_support::carchive::inline_declaration;
    use cadmpeg_core::decode::DecodeArena;

    for tag in [vec![1, 0x80], inline_declaration("moNodeName_c")] {
        let mut bytes = tag;
        bytes.extend([2, 0]);
        let policy = recursion_depth_policy(0);
        let arena = DecodeArena::new();
        let (ctx, _root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let known = HashMap::from([(1, Arc::from("moNodeName_c"))]);
        let mut reader = Reader::new(&ctx, &bytes, 0, known.clone(), 2, None);
        let snapshot = reader.snapshot();
        let Ok(_) = reader.ptr(None) else {
            assert_eq!(reader.counter, 2);
            assert!(reader.objs.is_empty());
            assert!(reader.positions.is_empty());
            assert_eq!(reader.known.clone().into_map(), known);
            reader.p = bytes.len() - 2;
            assert_eq!(reader.ptr(None), Err(Stop::DepthLimit));
            reader.restore(snapshot);
            let at = reader.p;
            assert_eq!(reader.u8(), Err(Stop::DepthLimit));
            assert_eq!(reader.u16(), Err(Stop::DepthLimit));
            assert_eq!(reader.u32(), Err(Stop::DepthLimit));
            assert_eq!(reader.u64(), Err(Stop::DepthLimit));
            assert_eq!(reader.f64(), Err(Stop::DepthLimit));
            assert_eq!(reader.cstring(), Err(Stop::DepthLimit));
            assert_eq!(reader.read_bytes(0), Err(Stop::DepthLimit));
            assert_eq!(
                reader.open_object(Arc::from("moNodeName_c"), 0, None),
                Err(Stop::DepthLimit)
            );
            assert_eq!(reader.p, at);
            assert_eq!(reader.counter, 2);
            continue;
        };
        panic!("the object must exceed the depth limit");
    }
}

#[test]
fn an_attempt_that_does_not_fit_leaves_the_reader_where_it_was() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[7, 0, 9, 0], 0, HashMap::new(), 5, None);
    let misfit = reader.attempt(|reader| {
        reader.u16()?;
        reader.bump_counter()?;
        reader.u32()
    });
    assert!(matches!(misfit, Ok(Err(Stop::End(2)))));
    assert_eq!((reader.p, reader.counter), (0, 5));
    assert_eq!(reader.look_ahead(Reader::u16), Ok(7));
    assert_eq!(reader.p, 0);
    assert_eq!(reader.attempt(Reader::u16), Ok(Ok(7)));
    assert_eq!(reader.p, 2);
    let too_deep = reader.attempt(|reader| {
        reader.u16()?;
        Err::<(), _>(Stop::DepthLimit)
    });
    assert_eq!(too_deep, Err(Stop::DepthLimit));
    assert_eq!(reader.p, 2);
}
