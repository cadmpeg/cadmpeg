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
fn a_pattern_axis_tail_belongs_to_the_open_pattern() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    reader.open.push(("moCirPattern_c".into(), 100));
    reader.note_pattern_seeds(&Ptr::Obj {
        class: "suObList".into(),
        value: V::List(Vec::new()),
    });
    let axis = [0.0, 1.0, 2.0, 3.0, 0.0, 0.0, 1.0];
    reader.note_pattern_axis(&V::List(axis.into_iter().map(V::F).collect()), 1, true);
    assert_eq!(reader.pattern_seeds[0].axis, Some((axis, 1)));
    assert!(reader.pattern_seeds[0].axis_line);
    reader.note_pattern_axis(&V::List(vec![V::F(0.0); 6]), 0, false);
    assert_eq!(reader.pattern_seeds[0].axis, Some((axis, 1)));
    assert!(reader.pattern_seeds[0].axis_line);
}

/// Gives `reader` a plane object at 20, that index `7` names, and one at 300.
fn hold_two_planes(
    reader: &mut Reader<'_>,
    earlier: Option<u32>,
    in_place: Option<u32>,
) -> [PlaneObject; 2] {
    let planes = [
        PlaneObject {
            start: 20,
            end: 180,
            feature: earlier,
        },
        PlaneObject {
            start: 300,
            end: 420,
            feature: in_place,
        },
    ];
    reader.positions.insert(7, planes[0].start);
    for plane in planes {
        reader.plane_objects.insert(plane.start, plane);
    }
    planes
}

/// An `sgSketch` plane pointer records the `moCompRefPlane_c` object it
/// names: written in place at the pointer, or read earlier for a
/// back-reference (`sldprt.md` §2.3).
#[test]
fn sketch_plane_pointers_name_their_plane_object() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let plane = || -> Arc<str> { PLANE_CLASS.into() };
    let [earlier, in_place] = hold_two_planes(&mut reader, Some(2), None);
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
fn walked_face_references_record_hops_and_pointer_scopes_and_restore() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let snap = reader.snapshot();

    // First id-rep object (index 10 at position 100) and moFR_c (index 9 at 90).
    reader.open.push(("moFR_c".into(), 90));
    reader.positions.insert(9, 90);
    reader.note_fr(42, 0x1234_5678);
    reader.open.pop();

    reader.open.push(("moFromSktEntSurfIdRep_c".into(), 100));
    reader.positions.insert(10, 100);
    reader.note_id_rep("moFromSktEntSurfIdRep_c", 42, 0x1234_5678, vec![3, 0, 0, 0]);
    reader.open.pop();

    // Inside moCompRefPlane_c (200) -> moFaceRef_c (250) reading an inline hop and a Ptr::Ref hop.
    reader.open.push((PLANE_CLASS.into(), 200));
    reader.positions.insert(11, 200);
    reader.open.push(("moFaceRef_c".into(), 250));
    reader.positions.insert(12, 250);
    reader.begin_face_ref(250, 272);
    reader.note_id_rep("moSurfaceIdRep_c", 43, 0x1234_5679, Vec::new());
    reader.note_ref_pointer(10).expect("the pointer is kept");
    reader.p = 320;
    reader.end_face_ref(true);
    reader.open.pop();
    reader.open.pop();

    assert_eq!(reader.face_refs.len(), 1);
    assert_eq!(reader.face_refs[0].start, 250);
    assert_eq!(reader.face_refs[0].end, 320);
    assert_eq!(reader.face_refs[0].marker, 272);
    assert_eq!(reader.face_refs[0].hops.len(), 2);
    assert_eq!(reader.face_refs[0].hops[0].fid, 43);
    assert_eq!(reader.face_refs[0].hops[1].fid, 42);
    assert_eq!(reader.plane_face_refs.get(&200), Some(&vec![0]));

    // A second moCompRefPlane_c (400) referencing the earlier plane (index 11) via Ptr::Ref.
    reader.open.push((PLANE_CLASS.into(), 400));
    reader.note_ref_pointer(11).expect("the pointer is kept");
    reader.open.pop();
    assert_eq!(reader.plane_face_refs.get(&400), Some(&vec![0]));

    reader.restore(snap);
    assert!(reader.face_refs.is_empty());
    assert!(reader.plane_face_refs.is_empty());
}

#[test]
fn pattern_mirror_plane_pointers_resolve_inline_and_back_ref_planes() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let plane = || -> Arc<str> { PLANE_CLASS.into() };
    let [earlier, in_place] = hold_two_planes(&mut reader, Some(4), Some(5));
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

#[test]
fn a_short_fillet_end_names_the_chamfer_open_at_the_stop() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);

    reader.note_refused_class("Chamfer_c", 80);
    assert_eq!(reader.stopped_chamfer_after_short_end(), None);

    reader.note_fillet_end(FilletEnd::Entries);
    reader.note_refused_class("Chamfer_c", 80);
    assert_eq!(reader.stopped_chamfer_after_short_end(), Some(80));

    // A refusal inside the chamfer names the chamfer, not the refused object.
    reader.open.push(("Chamfer_c".into(), 80));
    reader.note_refused_class("moUnknown_c", 120);
    assert_eq!(reader.stopped_chamfer_after_short_end(), Some(80));
    reader.open.clear();
    reader.note_refused_class("Fillet_c", 40);
    assert_eq!(reader.stopped_chamfer_after_short_end(), None);

    // A speculative read that is undone loses the note. One taken after the note keeps it,
    // and undoing the read clears the chamfer named at the stop.
    let mut rolled = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let before = rolled.snapshot();
    rolled.note_fillet_end(FilletEnd::Entries);
    rolled.restore(before);
    rolled.note_refused_class("Chamfer_c", 80);
    assert_eq!(rolled.stopped_chamfer_after_short_end(), None);

    reader.note_fillet_end(FilletEnd::Entries);
    reader.note_refused_class("Chamfer_c", 80);
    reader.stop_site = Some(StopSite {
        class: Some("Chamfer_c".into()),
        at: 80,
        tag: 0,
    });
    let kept = reader.snapshot();
    reader.restore(kept);
    assert!(reader.stop_site.is_none());
    assert_eq!(reader.stopped_chamfer_after_short_end(), None);
    reader.note_refused_class("Chamfer_c", 80);
    assert_eq!(reader.stopped_chamfer_after_short_end(), Some(80));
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

/// An entry of a face or edge vector can refer back to a hop that an earlier object wrote. The
/// list keeps that hop at the place of the entry.
#[test]
fn lists_keep_a_hop_that_an_entry_refers_back_to_in_its_place() {
    let ctx = service_decode_context();
    let bytes = [0; 64];
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    let class = "moFromSktEntSurfIdRep_c";
    let own = || {
        [3_u32, 1, 1, 0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<_>>()
    };
    let own = |words: usize| own()[..words * 4].to_vec();
    let words = crate::resolved_features::hops::own_words(class).expect("a listed class");
    let write = |reader: &mut Reader<'_>, at: usize, index: u32, fid: u32| {
        reader.open.push((class.into(), at));
        reader.positions.insert(index, at);
        reader.p = at + 4;
        reader.note_id_rep(class, fid, 7, own(words));
        reader.open.pop();
    };
    write(&mut reader, 8, 10, 42);
    // The vector starts at 20: entry 1 refers back, and entry 2 stands in place.
    let start = 20;
    let snapshot = reader.snapshot();
    reader.p = 24;
    reader.note_ref_pointer(10).expect("the pointer is kept");
    write(&mut reader, 26, 11, 43);
    let producers = |lists: Option<Vec<Vec<u32>>>| {
        let lists = lists.expect("every hop has a list");
        lists.iter().map(|list| list[1]).collect::<Vec<_>>()
    };
    assert_eq!(producers(reader.lists_from(start)), [42, 43]);
    reader.restore(snapshot);
    assert_eq!(reader.lists_from(start), Some(Vec::new()));
}

/// The bytes of the handle block and the line of a sketch line reference.
fn held_line(values: [f64; 7]) -> Vec<u8> {
    let mut bytes = vec![0x11; 6];
    for _ in 0..3 {
        bytes.extend_from_slice(&(-12345_i32).to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&17000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.extend_from_slice(&[0; 8]);
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn a_sketch_line_reference_keeps_the_line_after_its_handle_block() {
    let read = |bytes: &[u8]| {
        let ctx = service_decode_context();
        let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
        reader.open.push(("moCompSketchEntHandle_c".into(), 70));
        reader.note_sketch_line(8, 2);
        reader.lines
    };
    let held = [0.005, 0.1, 0.2, 0.3, 0.0, 0.6, 0.8];
    assert_eq!(
        read(&held_line(held)),
        [WalkedLine {
            at: 70,
            sketch: 8,
            slot: 2,
            held,
        }]
    );
    let mut short = held_line(held);
    short.splice(26 + 12..50, [0; 8]);
    assert_eq!(read(&short).len(), 1);
    let mut slanted = held;
    slanted[5] = 0.7;
    assert!(read(&held_line(slanted)).is_empty());
    let mut empty = held;
    empty[0] = 0.0;
    assert!(read(&held_line(empty)).is_empty());
    let bytes = held_line(held);
    assert!(read(&bytes[..bytes.len() - 1]).is_empty());
}

/// The identity that an edge component takes from a reference with the hops `entries`, each a
/// class and a feature number, where `None` is a null entry.
fn own_edge(entries: &[Option<(&str, u32)>]) -> Option<WalkedFaceHop> {
    use crate::test_support::carchive::inline_declaration;
    let words = |bytes: &mut Vec<u8>, words: &[u32]| {
        for word in words {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    };
    let mut bytes = inline_declaration("moEdgeRef_c");
    let count = u32::try_from(entries.len()).expect("a count");
    words(&mut bytes, &[1, 0, count, 0x200, 7]);
    let marker = bytes.len();
    bytes.extend_from_slice(&[0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54].repeat(2));
    bytes.extend_from_slice(&[0, 0]);
    for entry in entries {
        if let Some((class, feature)) = entry {
            bytes.extend(inline_declaration(class));
            bytes.extend_from_slice(&[0, 0]);
            bytes.extend(inline_declaration("moFR_c"));
            bytes.extend_from_slice(&[0, 0]);
            words(&mut bytes, &[*feature, 11, 3]);
        } else {
            bytes.extend_from_slice(&[0, 0]);
        }
    }
    bytes.extend_from_slice(&[0; 8]);
    let end = bytes.len();
    // A pointer to the reference, the first object.
    bytes.extend_from_slice(&[1, 0, 0x42, 0x82, 1, 0, 0, 0]);
    crate::test_support::carchive::read_with(&bytes, Some(11000), |reader| {
        reader.ptr(None).expect("the reference reads");
        reader.p = end;
        reader.ptr(None).expect("the pointer reads");
        let own = reader.edge_identity_in(marker..marker + 1).cloned();
        assert_eq!(reader.edge_identity_in(end..end + 2), own.as_ref());
        own
    })
}

/// An edge reference counts the two faces beside the edge, what lies at its two ends and, where
/// the edge has one, the identity of the edge itself. An edge of a sheet has no second face.
#[test]
fn the_fifth_entry_of_an_edge_reference_names_the_edge_itself() {
    let face = Some(("moFromSktEntSurfIdRep_c", 61));
    let [bottom, top] = ["moBottomEdgeIdRep_c", "moTopEdgeIdRep_c"].map(|class| Some((class, 62)));
    let start = Some(("moStartEdgeIdRep_c", 63));
    let own = own_edge(&[face, None, bottom, top, start]).expect("an identity");
    assert_eq!((&own.class[..], own.fid), ("moStartEdgeIdRep_c", 63));
    assert!(own.names_edge());
    assert_eq!(own_edge(&[face, face, bottom, top]), None);
    assert_eq!(own_edge(&[face, None, bottom, top, None]), None);
    // A fifth entry that names a face is no identity of the edge.
    assert_eq!(own_edge(&[face, None, bottom, top, face]), None);
}

/// A fifth entry that reads no hop leaves the edge without an identity, and does not take the
/// hop before it.
#[test]
fn an_entry_without_a_hop_gives_the_edge_no_identity() {
    crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
        reader.p = 40;
        reader.note_id_rep("moTopEdgeIdRep_c", 62, 7, Vec::new());
        let [before, _] = reader.hop_marks();
        reader.note_edge_identity(20, before);
        assert_eq!(reader.edge_identity_in(20..21), None);
        reader.note_id_rep("moStartEdgeIdRep_c", 63, 7, Vec::new());
        reader.note_edge_identity(20, before);
        assert!(reader.edge_identity_in(20..21).is_some());
    });
}

/// The entity beside an extended surface is an edge where it wraps the identity of an edge.
#[test]
fn an_extension_neighbor_names_an_edge_where_it_wraps_one() {
    let neighbor = |class: &str| {
        crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
            let marks = reader.hop_marks();
            reader.note_id_rep(class, 62, 7, Vec::new());
            reader.note_wrapping_id_rep("moSurfExtNeighborIdRep_c", Some((63, 7)), marks, &[]);
            reader.hop_reads.last().expect("the hop").1.names_edge()
        })
    };
    assert!(neighbor("moTopEdgeIdRep_c"));
    assert!(!neighbor("moEndFaceSurfIdRep_c"));
}

/// An edge component takes the identity of its edge where no lists of the faces are read.
#[test]
fn an_edge_component_takes_the_faces_beside_it_before_its_identity() {
    let named = |entries: u32| {
        crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
            reader.p = 40;
            for feature in [61, 62] {
                let own = 2_u32.to_le_bytes().to_vec();
                reader.note_id_rep("moFromSktEntSurfIdRep_c", feature, 7, own);
            }
            reader.note_edge_ref(20, entries, 0);
            let [before, _] = reader.hop_marks();
            reader.note_id_rep("moStartEdgeIdRep_c", 63, 7, Vec::new());
            reader.note_edge_identity(20, before);
            reader.entity("moCompEdge_c", 8, &V::None)
        })
    };
    let faces = named(2);
    assert!(matches!(faces, Some(WalkedEntity::Edge(_))), "{faces:?}");
    let own = named(5);
    assert!(matches!(own, Some(WalkedEntity::Identity(_))), "{own:?}");
}

/// An edge between two faces whose reference has a hop without a list keeps the identities of its
/// hops. A null entry in place of a face leaves no such edge.
#[test]
fn an_edge_component_keeps_its_hops_where_one_has_no_list() {
    let named = |classes: [&str; 4], entries: u32| {
        crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
            reader.p = 40;
            for (feature, class) in (61..).zip(classes) {
                reader.note_id_rep(class, feature, 7, 2_u32.to_le_bytes().to_vec());
            }
            reader.note_edge_ref(20, entries, 0);
            reader.entity("moCompEdge_c", 8, &V::None)
        })
    };
    let (face, edge) = ("moFromSktEntSurfIdRep_c", "moTopEdgeIdRep_c");
    let Some(WalkedEntity::Beside(hops)) = named([face, face, edge, edge], 4) else {
        panic!("an edge between two faces")
    };
    assert_eq!(hops.len(), 4);
    let listed = named([face; 4], 4);
    assert!(matches!(listed, Some(WalkedEntity::Edge(_))), "{listed:?}");
    assert_eq!(named([face, edge, face, face], 4), None);
    assert_eq!(named([face, face, edge, edge], 5), None);
}

/// A face component takes the list of its first hop. A hop of a class without
/// a code has no list, and the component then takes its identity.
#[test]
fn a_face_component_takes_its_identity_where_its_class_has_no_list() {
    let named = |class: &str| {
        crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
            reader.p = 40;
            reader.note_id_rep(class, 61, 7, [2_u32, 0].map(u32::to_le_bytes).concat());
            reader.entity("moCompFace_c", 8, &V::None)
        })
    };
    let listed = named("moEndFaceSurfIdRep_c");
    assert!(matches!(listed, Some(WalkedEntity::Face(_))), "{listed:?}");
    let own = named("moExtensionSurfIdRep_c");
    assert!(matches!(own, Some(WalkedEntity::Identity(_))), "{own:?}");
}

/// A feature's block points back to its child features or holds them. Another object in it is no
/// child.
#[test]
fn a_feature_keeps_the_numbers_of_its_children() {
    crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
        for (index, at, number) in [(3, 10, 21), (5, 20, 22), (7, 30, 23)] {
            reader.positions.insert(index, at);
            reader.feature_numbers.insert(at, number);
        }
        reader.positions.insert(9, 25);
        reader.open.push(("moPlanarSurface_c".into(), 30));
        let pointer = |index| Ptr::Ref { index, class: None };
        let held = Ptr::Obj {
            class: "moProfileFeature_c".into(),
            value: V::map([("oid", V::from(24_u32))]),
        };
        let children = vec![pointer(5), pointer(9), Ptr::Null, held, pointer(3)];
        reader.note_children(&V::from(children));
        reader.note_children(&V::from(vec![Ptr::Null]));
        assert_eq!(reader.feature_children, [(23, vec![22, 24, 21])]);
    });
}

/// The mark record of a fillet or a chamfer writes the first of its object lists. The lists of
/// another class are not kept.
#[test]
fn a_fillet_keeps_what_the_members_of_its_lists_name() {
    let ctx = service_decode_context();
    let bytes = [0; 64];
    let read = |owners: &[&str]| {
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let face = WalkedEntity::Face(vec![74, 5, 7, 0, 1]);
        reader.entities.insert(40, Some(face));
        reader.positions.insert(9, 40);
        for (at, class) in owners.iter().enumerate() {
            reader.open.push(((*class).into(), at));
        }
        reader.open.push(("suObList".into(), 30));
        if reader.starts_fillet_list() {
            let earlier = Ptr::Ref {
                index: 9,
                class: Some("moCompFace_c".into()),
            };
            reader.note_fillet_member(34, &earlier);
            reader.note_fillet_member(36, &Ptr::Null);
        }
        reader.fillet_lists
    };
    let kept = vec![WalkedList {
        at: 30,
        members: vec![Some(WalkedEntity::Face(vec![74, 5, 7, 0, 1])), None],
    }];
    assert_eq!(read(&["Fillet_c"]), kept);
    assert_eq!(read(&["Fillet_c", "moPMarkRecord_c"]), kept);
    assert_eq!(read(&["Chamfer_c", "moPMarkRecord_c"]), kept);
    assert_eq!(read(&["moDraft_c"]), []);
    assert_eq!(read(&["Fillet_c", "edgeRadiusObject_c"]), []);
}

/// An edge radius object names its length parameter and its edge. An object with two length
/// parameters is not kept.
#[test]
fn an_edge_radius_object_names_its_dimension_and_its_edge() {
    let ctx = service_decode_context();
    let bytes = [0; 64];
    for lengths in [1, 2] {
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let edge = WalkedEntity::Edge(vec![vec![74, 5, 7, 0, 1], vec![40, 5, 7, 0, 1, 0]]);
        reader.entities.insert(40, Some(edge.clone()));
        reader.positions.insert(9, 40);
        reader.open.push(("edgeRadiusObject_c".into(), 10));
        for at in 20..20 + lengths {
            reader.trace.push(Trace {
                class: "moLengthParameter_c".into(),
                body: at,
                at,
            });
            reader.names.insert(at, "D2".to_owned());
        }
        let earlier = Ptr::Ref {
            index: 9,
            class: Some("moCompEdge_c".into()),
        };
        reader.note_edge_radius(34, &earlier);
        let radius = WalkedRadius {
            at: 10,
            name: "D2".to_owned(),
            edge: Some(edge),
        };
        let kept = (lengths == 1).then_some(radius);
        assert_eq!(reader.edge_radii, Vec::from_iter(kept));
    }
}
