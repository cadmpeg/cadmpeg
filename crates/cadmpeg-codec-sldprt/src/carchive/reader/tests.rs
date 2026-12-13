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

/// An `sgSketch` plane pointer records the `moCompRefPlane_c` object it
/// names: written in place at the pointer, or read earlier for a
/// back-reference (`sldprt.md` §2.3).
#[test]
fn sketch_plane_pointers_name_their_plane_object() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let plane = || -> Arc<str> { PLANE_CLASS.into() };
    let earlier = PlaneObject {
        start: 20,
        end: 180,
        feature: Some(2),
    };
    let in_place = PlaneObject {
        start: 300,
        end: 420,
        feature: None,
    };
    reader.positions.insert(7, 20);
    reader.plane_objects.insert(20, earlier);
    reader.plane_objects.insert(300, in_place);
    reader.positions.insert(8, 40);
    let snapshot = reader.snapshot();
    for (site, pointer, named) in [
        (
            300,
            Ptr::Obj {
                class: plane(),
                value: V::None,
            },
            Some(in_place),
        ),
        (
            500,
            Ptr::Ref {
                index: 7,
                class: Some(plane()),
            },
            Some(earlier),
        ),
        // An object of another class.
        (
            510,
            Ptr::Ref {
                index: 7,
                class: Some("moCompFace_c".into()),
            },
            None,
        ),
        // An index this stream did not read, or read without its end.
        (
            520,
            Ptr::Ref {
                index: 9,
                class: Some(plane()),
            },
            None,
        ),
        (
            530,
            Ptr::Ref {
                index: 8,
                class: Some(plane()),
            },
            None,
        ),
        (540, Ptr::Null, None),
    ] {
        reader.note_sketch_plane(site, &pointer);
        assert_eq!(
            reader.sketch_planes.last(),
            Some(&SketchPlanePointer { site, plane: named }),
            "{pointer:?}"
        );
    }
    reader.restore(snapshot);
    assert!(reader.sketch_planes.is_empty());
}

#[test]
fn pattern_mirror_plane_pointers_resolve_inline_and_back_ref_planes() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let plane = || -> Arc<str> { PLANE_CLASS.into() };
    let earlier = PlaneObject {
        start: 20,
        end: 180,
        feature: Some(4),
    };
    let in_place = PlaneObject {
        start: 300,
        end: 420,
        feature: Some(5),
    };
    reader.positions.insert(7, 20);
    reader.plane_objects.insert(20, earlier);
    reader.plane_objects.insert(300, in_place);
    reader.open.push(("moMirrorPattern_c".into(), 100));
    reader.note_pattern_seeds(&Ptr::Obj {
        class: "suObList".into(),
        value: V::List(Vec::new()),
    });
    let snapshot = reader.snapshot();
    for (site, pointer, expected) in [
        (
            300,
            Ptr::Obj {
                class: plane(),
                value: V::None,
            },
            Some(in_place),
        ),
        (
            500,
            Ptr::Ref {
                index: 7,
                class: Some(plane()),
            },
            Some(earlier),
        ),
        (
            510,
            Ptr::Ref {
                index: 7,
                class: Some("moCompFace_c".into()),
            },
            None,
        ),
        (520, Ptr::Null, None),
    ] {
        reader.pattern_seeds[0].mirror_plane = None;
        reader.note_pattern_mirror_plane(site, &pointer);
        assert_eq!(
            reader.pattern_seeds[0].mirror_plane, expected,
            "{pointer:?}"
        );
    }
    reader.restore(snapshot);
    assert_eq!(reader.pattern_seeds[0].mirror_plane, None);
}
