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

/// A file of an older version writes two i32 `-12345` before the line of a reference.
#[test]
fn a_sketch_line_reference_of_an_older_file_keeps_its_line() {
    let held = [0.005, 0.1, 0.2, 0.3, 0.0, 0.6, 0.8];
    let mut bytes = vec![0x11; 6];
    bytes.extend((-12345_i32).to_le_bytes().repeat(2));
    bytes.extend([0; 4]);
    bytes.extend(11000_u32.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(held.iter().flat_map(|value: &f64| value.to_le_bytes()));
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
    reader.open.push(("moCompSketchEntHandle_c".into(), 70));
    reader.note_sketch_line(8, 2);
    let read = reader.lines.iter().map(|line| (line.at, line.held));
    let line = AxisTail::at(&bytes, bytes.len() - 56).unwrap();
    assert_eq!(read.collect::<Vec<_>>(), [(70, line)]);
}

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

#[test]
fn a_feature_object_in_place_keeps_whether_it_holds_only_a_head() {
    crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
        for (at, number) in [(10, 21), (20, 22), (40, 23)] {
            reader.feature_numbers.insert(at, number);
        }
        reader.open.push(("moExtrusion_c".into(), 10));
        reader.p = 35;
        reader.note_nested("moProfileFeature_c", 20);
        reader.p = 50;
        reader.note_nested("moRefPlane_c", 40);
        // No feature.
        reader.note_nested("moEndSpec_c", 45);
        // A reference that stands between the two objects.
        reader.open.push(("moCompFace_c".into(), 52));
        reader.feature_numbers.insert(54, 24);
        reader.p = 58;
        reader.note_nested("Fillet_c", 54);
        let sketch = NestedFeature {
            parent: 21,
            at: 20,
            end: 35,
            headed: false,
        };
        let plane = NestedFeature {
            parent: 21,
            at: 40,
            end: 50,
            headed: true,
        };
        let fillet = NestedFeature {
            parent: 21,
            at: 54,
            end: 58,
            headed: false,
        };
        assert_eq!(reader.nested_features, [sketch, plane, fillet]);
    });
}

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
    assert_eq!(read(&["moShell_c", "moPMarkRecord_c"]), kept);
    assert_eq!(read(&["Chamfer_c", "moPMarkRecord_c"]), kept);
    assert_eq!(read(&["moDraft_c"]), []);
    assert_eq!(read(&["Fillet_c", "edgeRadiusObject_c"]), []);
}

/// The first list of a variable fillet holds a size object for each edge.
#[test]
fn a_variable_fillet_keeps_the_edge_of_each_edge_size() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[0; 64], 0, HashMap::new(), 0, None);
    let edge = WalkedEntity::Edge(vec![vec![74, 5, 7, 0, 1], vec![40, 5, 7, 0, 1, 0]]);
    let face = WalkedEntity::Face(vec![74, 5, 7, 0, 1]);
    reader.open.push(("VarFillet_c".into(), 2));
    reader.open.push(("suObList".into(), 30));
    assert!(reader.starts_fillet_list());
    reader.entity_reads = vec![(45, Some(edge.clone())), (55, Some(face))];
    let size = Ptr::Obj {
        class: "moEdgeDim_c".into(),
        value: V::None,
    };
    for (at, end) in [(34, 50), (50, 60)] {
        reader.p = end;
        reader.note_fillet_member(at, &size);
    }
    assert_eq!(reader.fillet_lists[0].members, [Some(edge), None]);
}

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
        reader.note_edge_radius(RadiusForm::Edge, 34, &earlier);
        let radius = WalkedRadius {
            at: 10,
            form: RadiusForm::Edge,
            name: "D2".to_owned(),
            edge: Some(edge),
        };
        let kept = (lengths == 1).then_some(radius);
        assert_eq!(reader.edge_radii, Vec::from_iter(kept));
    }
}

/// A reference in the data of a plane that stands in place can hold a feature object.
#[test]
fn a_datum_in_place_holds_its_data_and_the_features_in_it() {
    crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
        for (at, number) in [(10, 21), (20, 22), (32, 23)] {
            reader.feature_numbers.insert(at, number);
        }
        reader.open.push(("moExtrusion_c".into(), 10));
        reader.p = 30;
        assert_eq!(reader.closed_datum(30), None);
        reader.note_nested("moRefPlane_c", 20);
        let datum = reader.closed_datum(30);
        reader.p = 40;
        reader.note_nested("moICE_c", 32);
        assert_eq!(reader.closed_datum(40), None);
        reader.p = 44;
        reader.extend_datum(datum);
        let nested = reader.nested_features.iter();
        let nested = nested.map(|inner| (inner.parent, inner.at, inner.end, inner.headed));
        let expected = [(21, 20, 44, true), (22, 32, 40, false)];
        assert_eq!(nested.collect::<Vec<_>>(), expected);
    });
}

/// The words after the count tell the faces of a macro feature apart.
#[test]
fn a_face_of_a_macro_feature_has_an_identity() {
    use crate::test_support::carchive::{inline_declaration, read_with};

    let words = [33_u32, 7, 3, 14, 16].map(u32::to_le_bytes).concat();
    let hop = [
        &inline_declaration("moMacroFeatSurfIdRep_c")[..],
        &[0, 0],
        &inline_declaration("moFR_c"),
        &[0, 0],
        &words,
        &[0; 24],
    ];
    read_with(&hop.concat(), None, |reader| {
        reader.ptr(None).unwrap();
        let [(_, hop)] = &reader.hop_reads[..] else {
            panic!("one hop")
        };
        assert_eq!((hop.fid, hop.ts), (33, 7));
        assert_eq!(hop.own, [14_u32, 16].map(u32::to_le_bytes).concat());
        assert!(hop.unlisted());
    });
}

/// The objects of the features that hold a plane can end with it. Its data follow them.
#[test]
fn a_datum_that_ends_with_its_holders_takes_the_data_after_them() {
    crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
        for (at, number) in [(2, 20), (10, 21), (20, 22)] {
            reader.feature_numbers.insert(at, number);
        }
        reader.open.push(("moExtrusion_c".into(), 2));
        reader.open.push(("moProfileFeature_c".into(), 10));
        reader.p = 30;
        reader.note_nested("moRefPlane_c", 20);
        reader.open.pop();
        reader.note_nested("moProfileFeature_c", 10);
        let datum = reader.closed_datum(30);
        assert_eq!(reader.closed_datum(29), None);
        reader.p = 44;
        reader.extend_datum(datum);
        let nested = reader.nested_features.iter();
        let nested = nested.map(|inner| (inner.parent, inner.at, inner.end, inner.headed));
        let expected = [(21, 20, 44, true), (20, 10, 30, false)];
        assert_eq!(nested.collect::<Vec<_>>(), expected);
    });
}

/// The feature number of an in-context component counts in another part.
#[test]
fn a_curve_component_in_context_names_no_feature_of_the_part() {
    crate::test_support::carchive::read_with(&[0; 4], None, |reader| {
        let object = |class: &str, at| Trace {
            class: class.into(),
            body: at,
            at,
        };
        let curve = V::map([("fid", V::from(7_u32))]);
        reader.trace.push(object("moContextChainComponent_c", 1));
        reader.trace.push(object("moCompRefCurve_c", 10));
        let own = Some(WalkedEntity::Curve(7));
        assert_eq!(reader.curve_feature(10, &curve), own);
        reader.trace.push(object("moContextChainComponent_c", 12));
        assert_eq!(reader.curve_feature(10, &curve), None);
    });
}

/// A reader whose last edge reference held a face, the edges at its ends and the edge `own`.
fn read_edge(reader: &mut Reader<'_>, ends: [&str; 2], own: &str) -> Option<ContourCurve> {
    let [from, _] = reader.hop_marks();
    reader.note_id_rep("moSimpleSurfIdRep_c", 26, 9, vec![0; 4]);
    for (class, word) in [(ends[0], 40_u8), (ends[1], 41), (own, 42)] {
        reader.note_id_rep(class, 26, 9, vec![word, 0, 0, 0, 0, 0, 0, 0]);
    }
    reader.contour_curve(from)
}

#[test]
fn the_edge_of_a_contour_names_its_curve_and_the_curves_at_its_ends() {
    let [left, right] = ["moSegmLeftTrimEdgeIdRep_c", "moSegmRightTrimEdgeIdRep_c"];
    let face = "moSimpleSurfIdRep_c";
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let curve = |beside| Some(ContourCurve { curve: 42, beside });
    let edge = read_edge(&mut reader, [left, right], left);
    assert_eq!(edge, curve([Some(40), Some(41)]));
    let edge = read_edge(&mut reader, [face, right], right);
    assert_eq!(edge, curve([None, Some(41)]));
    assert_eq!(read_edge(&mut reader, [left, right], face), None);
}

#[test]
fn a_profile_takes_the_parts_of_its_chooser_or_else_those_of_its_sketch() {
    let ctx = service_decode_context();
    let bytes = [0; 128];
    // The stream position up to which the parts stand, the feature being read from 30 on.
    let selected = |chooser: bool, earlier: bool, parts: usize| {
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        reader.p = bytes.len();
        let chains = [(20, 1), (50, 2), (90, 3)].into_iter();
        for (end, curve) in chains.filter(|(end, _)| *end <= parts) {
            reader.sketch_chains.push(SketchChain {
                end,
                contour: 1,
                curves: vec![curve],
            });
        }
        for at in [5, 45, 85].into_iter().filter(|at| *at < parts) {
            let curves = Vec::new();
            reader.region_contours.push(WalkedContour { at, curves });
        }
        let around = ContourBox {
            center: [0.0; 3],
            diagonal: 1.0,
        };
        reader.contour_boxes.push((86, around));
        reader.contour_holders.push((ContourHolder::Region, 46..60));
        if chooser {
            let span = 80..100;
            reader.contour_holders.push((ContourHolder::Chooser, span));
        }
        if earlier {
            reader.shared_sketches.push(("Sketch1".to_owned(), 7));
            reader.positions.insert(7, 2);
            reader.ends.insert(2, 30);
        }
        reader.note_selection(30, &V::map([("name", V::from("Sketch1"))]));
        let selection = reader.selections.first()?;
        assert_eq!(reader.selections.len(), 1);
        let regions = selection.regions.iter();
        let boxed = regions.map(|region| region.around.is_some()).collect();
        Some((selection.chains.clone(), boxed, selection.chosen))
    };
    assert_eq!(
        selected(true, false, 100),
        Some((vec![vec![3]], vec![true], true))
    );
    // The feature does not take the chain in the region, and one box is not that of two contours.
    assert_eq!(
        selected(false, false, 100),
        Some((vec![vec![3]], vec![false, false], false))
    );
    // The feature names a sketch object before it, and takes its own parts where it holds some.
    for chooser in [true, false] {
        let own = selected(chooser, false, 100);
        assert_eq!(selected(chooser, true, 100), own);
    }
    let before = (vec![vec![1]], vec![false], false);
    assert_eq!(selected(false, true, 30), Some(before));
    // A chooser that names nothing gives no parts of another object.
    assert_eq!(selected(true, true, 30), None);
}

/// The references of a weldment object follow it.
#[test]
fn the_references_after_a_weldment_object_are_its_parts() {
    let run = |old: bool, version: u32| {
        let mut bytes = (-12345_i32).to_le_bytes().repeat(if old { 2 } else { 3 });
        bytes.extend([0; 4]);
        bytes.extend(version.to_le_bytes());
        bytes
    };
    let doubles = |values: &[f64]| {
        let values = values.iter().flat_map(|value| value.to_le_bytes());
        values.collect::<Vec<_>>()
    };
    for old in [true, false] {
        let block = run(old, 11000);
        // A line and the words of a segment after it.
        let mut bytes = block.clone();
        bytes.extend(vec![0; if old { 16 } else { 20 }]);
        bytes.extend(doubles(&[0.5, 0.1, 0.2, 0.3, 0.0, 0.6, 0.8]));
        bytes.push(0);
        bytes.extend([1_u32, 5, 6].iter().flat_map(|word| word.to_le_bytes()));
        // The point of a trim, the f64 after it and a zero u32.
        let trim = bytes.len();
        bytes.extend(&block);
        if old {
            bytes.extend([0; 8]);
        } else {
            bytes.extend([0; 12]);
            bytes.extend([0xff; 4]);
        }
        bytes.extend(doubles(&[0.7, 0.8, 0.9, 0.25]));
        bytes.extend([0; 4]);
        let by = bytes.len();
        bytes.extend(&block);
        bytes.extend(vec![0; if old { 16 } else { 20 }]);
        bytes.extend(doubles(&[0.5, 0.1, 0.2, 0.3, 0.0, 0.6, 0.8]));

        let ctx = service_decode_context();
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let line_at = |reader: &mut Reader<'_>, reference: usize, p: usize| {
            reader.p = p;
            reader.open.push(("moLineRef_w".into(), reference));
            reader.open.push(("moCompSketchEntHandle_c".into(), 900));
            reader.note_sketch_line(8, 2);
            reader.open.clear();
        };
        reader.note_member_part("moWeldSegment_c", 300);
        // A reference that does not stand right after the object is not its line.
        line_at(&mut reader, 17, 0);
        assert_eq!(reader.member_parts, [(300, MemberPart::Segment(None))]);
        line_at(&mut reader, 0, 0);
        reader.p = trim;
        reader.note_member_part("moXPointRef_w", 400);
        reader.open.push(("moCompSketchEntHandle_c".into(), trim));
        reader.note_sketch_line(8, 2);
        reader.open.clear();
        line_at(&mut reader, by, by);

        let [first, last] = reader.lines[1..] else {
            panic!("the lines of the segment and of the trim")
        };
        let trim = ([0.7, 0.8, 0.9], 0.25, Some(last));
        let parts = [
            (300, MemberPart::Segment(Some((first, [1, 5, 6])))),
            (400, MemberPart::Trim(Some(trim))),
        ];
        assert_eq!(reader.member_parts, parts);
    }
}

/// The identifiers of a body follow its component. Its own stands first.
#[test]
fn a_body_with_no_face_reference_has_its_identifiers() {
    let ctx = service_decode_context();
    for (words, body) in [
        (
            vec![2, 187, 182, u32::MAX],
            WalkedEntity::BodyIds(vec![187, 182]),
        ),
        (vec![0, u32::MAX], WalkedEntity::BodyIds(Vec::new())),
        (vec![2, 187, 182, 0], WalkedEntity::Body(None)),
        (vec![u32::MAX; 4], WalkedEntity::Body(None)),
    ] {
        let bytes = words.into_iter().flat_map(u32::to_le_bytes);
        let bytes = bytes.collect::<Vec<_>>();
        let reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        assert_eq!(reader.numbered_body(), body);
    }
}

/// A plane at an angle names the plane that the angle is from, and then the line in it.
#[test]
fn an_angled_plane_keeps_its_plane_and_its_line() {
    use crate::carchive::rules::feature::ref_plane::note_angled_plane;

    let line = |at| WalkedLine {
        at,
        sketch: 8,
        slot: 2,
        held: AxisTail::of([0.1, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    };
    for (line_at, axis, known) in [(30, None, true), (12, None, false), (12, Some(9), true)] {
        crate::test_support::carchive::read_with(&[0; 64], None, |reader| {
            reader.trace.push(Trace {
                class: "moRefPlane_c".into(),
                at: 10,
                body: 12,
            });
            reader.names.insert(10, "Plane1".into());
            reader.lines.push(line(line_at));
            reader.p = 50;
            let axis = axis.map(WalkedEntity::Datum);
            reader.entity_reads = vec![(28, Some(WalkedEntity::Datum(4))), (40, axis.clone())];
            note_angled_plane(reader, 20);
            let Some(plane) = reader.plane_references.first() else {
                assert!(!known);
                return;
            };
            assert!(known);
            assert_eq!(plane.name, "Plane1");
            let [from, along] = &plane.references[..] else {
                panic!("two references")
            };
            assert_eq!(from.entity, Some(WalkedEntity::Datum(4)));
            assert_eq!(from.relation, Some(PlaneRelation::DimensionAngle));
            assert_eq!(along.line.is_some(), axis.is_none());
            assert_eq!(along.entity, axis);
        });
    }
}

#[test]
fn an_edge_record_inside_a_bend_child_belongs_to_the_flange() {
    let ctx = service_decode_context();
    let owners = |inner: &'static str| {
        let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
        for (at, class, name) in [(10, "moEdgeFlange_c", "Flange1"), (20, inner, "Child1")] {
            reader.open.push((class.into(), at));
            reader.names.insert(at, name.into());
        }
        reader.note_flange_edge(0..0);
        let edges = reader.flange_edges.into_iter();
        edges.map(|(owner, _)| owner).collect::<Vec<_>>()
    };
    assert_eq!(owners("moOneBend_c"), ["Flange1"]);
    assert_eq!(owners("moEdgeFlange_c"), ["Child1"]);
    assert!(owners("moExtrusion_c").is_empty());
}

/// `docs/formats/sldprt.md` §2.3: two classes whose bodies open with the same back-reference to the
/// object that holds them.
#[test]
fn the_open_object_that_a_body_names_chooses_between_two_classes_of_one_opening() {
    const OWNER: u32 = 20;
    const TAG_INDEX: u32 = 28;
    let class = |name: &str| Arc::<str>::from(name);
    let opening = [21, 0, 5, 0x80, 7, 0];
    let mut bytes = vec![28, 0x80];
    bytes.extend(opening);
    for (owner_at, owner_open, run, chosen) in [
        (OWNER, true, None, Some("moSurfaceIdRep_c")),
        (OWNER - 2, true, None, Some("moFilletSurfIdRep_c")),
        (OWNER - 1, true, None, None),
        (OWNER, false, None, None),
        // Objects that an earlier tag showed, before the open object and between it and the class.
        (OWNER, true, Some(OWNER), Some("moSurfaceIdRep_c")),
        (OWNER, true, Some(OWNER + 1), None),
        (OWNER, true, Some(27), None),
    ] {
        let ctx = service_decode_context();
        let known = HashMap::from([
            (25, class("moFilletSurfIdRep_c")),
            (27, class("moSurfaceIdRep_c")),
        ]);
        let mut reader = Reader::new(&ctx, &bytes, 0, known, 30, None);
        reader.declared_openings.insert(25, opening);
        reader.declared_openings.insert(27, opening);
        reader.positions.insert(owner_at, 100);
        reader.passed_runs.extend(run.map(|start| (start, 1)));
        if owner_open {
            reader.open.push(("VarFillet_c".into(), 100));
        }
        let found = reader.passed_class(TAG_INDEX, 0);
        assert_eq!(found.as_deref(), chosen, "{owner_at} {owner_open} {run:?}");
        if chosen.is_some() {
            assert_eq!(reader.positions.get(&21), Some(&100));
            assert_eq!(reader.known.get(&TAG_INDEX).map(|name| &**name), chosen);
            assert_eq!(reader.counter, 30 + 21 - owner_at);
            assert_eq!(reader.layout_assumptions.len(), 1);
        } else {
            assert_eq!(reader.positions.get(&owner_at), Some(&100));
            assert_eq!(reader.counter, 30);
            assert!(reader.layout_assumptions.is_empty());
        }
    }
}

#[test]
fn a_flat_pattern_fixes_the_first_of_two_faces() {
    let face = |list: &[u32]| WalkedEntity::Face(list.to_vec());
    let fixed = |list: &[u32], differs| {
        Some(FixedFace {
            list: list.to_vec(),
            differs,
        })
    };
    let one = face(&[1, 2]);
    assert_eq!(
        FixedFace::of(Some(one.clone()), Some(&one)),
        fixed(&[1, 2], false)
    );
    assert_eq!(
        FixedFace::of(Some(one.clone()), None),
        fixed(&[1, 2], false)
    );
    assert_eq!(
        FixedFace::of(Some(one.clone()), Some(&face(&[3]))),
        fixed(&[1, 2], true)
    );
    assert_eq!(FixedFace::of(None, Some(&one)), None);
    assert_eq!(FixedFace::of(Some(WalkedEntity::Curve(1)), None), None);
}

#[test]
fn an_edge_with_an_identity_of_its_own_keeps_the_two_faces_that_bound_it() {
    let ctx = service_decode_context();
    let mut reader = Reader::new(&ctx, &[], 0, HashMap::new(), 0, None);
    let hop = |class: &str, id: u8| WalkedFaceHop {
        class: class.to_owned(),
        fid: 42,
        ts: 7,
        own: vec![id, 0, 0, 0],
        wraps: None,
    };
    let [first, second] = [1, 2].map(|id| hop("moFromSktEntSurfIdRep_c", id));
    let edge = hop("moSimpleEdgeIdRep_c", 3);
    let lists = [&first, &second].map(|face| face.list().expect("a listed face"));
    reader.edge_sides = vec![
        (4, vec![first, second, edge.clone()]),
        (14, vec![edge.clone(), edge]),
    ];
    assert_eq!(reader.edge_faces_in(0..10), Some(lists));
    assert_eq!(reader.edge_faces_in(10..20), None);
    assert_eq!(reader.edge_faces_in(20..30), None);
}

/// A reference from byte 0 on to a component of class `component`, with the copy `class` of the
/// `points`, each of three f64, that an entity of another document has. `instance` names the
/// component of the other document; the assembly itself has none.
fn read_copy_of(
    component: &str,
    instance: Option<&str>,
    (class, points): (&str, &[[f64; 3]]),
) -> Option<WalkedProjection> {
    const COPY: usize = 64;
    const POINT: usize = 24;
    let mut bytes = vec![0; COPY];
    bytes.extend(
        points
            .iter()
            .flatten()
            .flat_map(|value| value.to_le_bytes()),
    );
    let end = bytes.len();
    let object = |class: &str, at, body| Trace {
        class: class.into(),
        body,
        at,
    };
    crate::test_support::carchive::read_with(&bytes, None, |reader| {
        reader.open.push(("sgExtEnt_c".into(), 2));
        reader.trace.push(object("moSketchExtRef_w", 4, 6));
        reader.trace.push(object(component, 6, 8));
        reader
            .trace
            .push(object("moContextChainComponent_c", 8, 10));
        reader.trace.push(object(class, 60, COPY));
        if class != POINT_COPY_CLASS {
            let starts = (0..points.len()).map(|index| COPY + index * POINT);
            let starts = starts.map(|at| object(POINT_COPY_CLASS, at - 2, at));
            reader.trace.extend(starts);
        }
        reader.ends.insert(4, end);
        if instance.is_none() {
            reader.open.push(("moContextUnitComponent_c".into(), 8));
            reader.note_unit_context("Default");
            reader.open.pop();
        }
        let target = instance.map(|instance| (8, false, instance));
        for (at, own, instance) in target.into_iter().chain([(20, true, "Plate-1")]) {
            reader.contexts.push(WalkedContext {
                at,
                own,
                path: std::sync::Arc::new(ComponentPath {
                    assembly: "Rig.SLDASM".to_owned(),
                    instances: vec![instance.to_owned()],
                    configuration: None,
                }),
            });
        }
        let curve = WalkedEntity::SketchCurve {
            sketch: 7,
            handle: "sgLineHandle".to_owned(),
            slot: 3,
        };
        reader.sketch_references.insert(6, curve);
        let pointer = Ptr::Obj {
            class: "moSketchExtRef_w".into(),
            value: V::None,
        };
        reader.note_projection(4, &pointer);
        reader.projections.pop()
    })
}

fn read_copy(component: &str, class: &str, points: &[[f64; 3]]) -> Option<WalkedProjection> {
    read_copy_of(component, Some("Frame-1"), (class, points))
}

#[test]
fn a_reference_without_an_instance_names_an_entity_of_the_assembly() {
    let line = ("moLineBackedUpData_c", &[[0.0; 3], [0.01, 0.0, 0.0]][..]);
    let projection = read_copy_of(SKETCH_ENTITY_CLASS, None, line).expect("a projection");
    assert_eq!(projection.entity, None);
    let foreign = projection.foreign.expect("an entity of the assembly");
    assert_eq!(foreign.lists, [[7, 3]]);
    let ForeignEntity { target, own } = &foreign.place;
    assert_eq!(
        target.as_deref(),
        Some(&ComponentPath {
            assembly: "Rig.SLDASM".to_owned(),
            instances: Vec::new(),
            configuration: Some("Default".to_owned()),
        })
    );
    assert_eq!(own.as_ref().unwrap().instances, ["Plate-1"]);
}

#[test]
fn a_reference_to_another_document_keeps_its_path_and_its_copy() {
    let [start, end, center] = [[0.01, 0.0, 0.0], [0.0, 0.01, 0.0], [0.0; 3]];
    for (class, points, held) in [
        (
            "moPointBackedUpData_c",
            &[start][..],
            HeldCopy::Point(start),
        ),
        (
            "moLineBackedUpData_c",
            &[start, end],
            HeldCopy::Line([start, end]),
        ),
        (
            "moArcBackedUpData_c",
            &[start, end, center],
            HeldCopy::Arc {
                ends: [start, end],
                center,
            },
        ),
    ] {
        let projection = read_copy(SKETCH_ENTITY_CLASS, class, points).expect("a projection");
        // The number of the sketch is that of the other document and names no sketch of this one.
        assert_eq!(projection.entity, None, "{class}");
        let foreign = projection.foreign.expect("an entity of another document");
        assert_eq!(projection.held, Some(held), "{class}");
        assert_eq!(foreign.class, SKETCH_ENTITY_CLASS);
        assert_eq!(foreign.lists, [[7, 3]]);
        let instance = |path: &Option<std::sync::Arc<ComponentPath>>| {
            path.as_ref().map(|path| path.instances.concat())
        };
        let ForeignEntity { target, own } = &foreign.place;
        assert_eq!(instance(target).as_deref(), Some("Frame-1"));
        assert_eq!(instance(own).as_deref(), Some("Plate-1"));
    }
    let short = read_copy(SKETCH_ENTITY_CLASS, "moLineBackedUpData_c", &[start]);
    assert_eq!(short.and_then(|read| read.held), None);
}

#[test]
fn a_temporary_axis_of_another_document_keeps_its_point_and_direction() {
    let (point, direction) = ([0.01, 0.02, 0.03], [0.0, 0.0, -1.0]);
    let values = [[0.005; 1].as_slice(), &point, &direction].concat();
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|value: &f64| value.to_le_bytes())
        .collect();
    crate::test_support::carchive::read_with(&bytes, None, |reader| {
        assert_eq!(reader.held_copy(0..bytes.len()), None);
        reader.note_axis();
        let axis = Some(HeldCopy::Axis { point, direction });
        assert_eq!(reader.held_copy(0..bytes.len()), axis);
        // The values belong to the reference that they stand in.
        assert_eq!(reader.held_copy(1..bytes.len()), None);
    });
}

#[test]
fn a_sketch_refers_to_a_silhouette_by_its_face() {
    for class in SILHOUETTE_CLASSES {
        crate::test_support::carchive::read_with(&[0; 4], None, |reader| {
            let silhouette = |reader: &Reader<'_>| reader.sketch_reference(class, 1, &V::None);
            reader.p = 2;
            assert_eq!(silhouette(reader), None);
            // The face, and then the faces at the ends of the silhouette.
            for face in [3_u32, 4, 5] {
                let own = face.to_le_bytes().to_vec();
                reader.note_id_rep("moFromSktEntSurfIdRep_c", 26, 9, own);
            }
            reader.p = 4;
            let Some(WalkedEntity::Silhouette { class: kept, face }) = silhouette(reader) else {
                panic!("a silhouette")
            };
            assert_eq!(kept, class);
            assert_eq!(*face, WalkedEntity::Face(vec![74, 26, 9, 0, 3]));
            reader.trace.push(Trace {
                class: "moContextChainComponent_c".into(),
                body: 3,
                at: 3,
            });
            assert_eq!(silhouette(reader), None);
        });
    }
}

#[test]
fn a_facet_vertex_keeps_the_words_that_name_it() {
    let words = [26_u32, 1_743_153_467, 1, 1, 3, 18_180, u32::MAX, 2];
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    for (len, whole) in [(bytes.len(), true), (bytes.len() - 1, false)] {
        crate::test_support::carchive::read_with(&bytes[..len], None, |reader| {
            reader
                .open
                .push(("moCompMeshFeatureFacetVertex_c".into(), 0));
            reader.note_facet_vertex();
            let vertex = WalkedEntity::FacetVertex {
                feature: words[0],
                words: words[1..].to_vec(),
            };
            let kept = reader.sketch_references.get(&0);
            assert_eq!(kept, whole.then_some(&vertex));
        });
    }
}

#[test]
fn the_place_of_a_silhouette_follows_its_first_word() {
    let mut bytes = 12_u32.to_le_bytes().to_vec();
    bytes.extend(
        [1.5_f64, 0.025]
            .iter()
            .flat_map(|value| value.to_le_bytes()),
    );
    // The word after the values of an edge belongs to its handle block.
    bytes.extend(7_u32.to_le_bytes());
    crate::test_support::carchive::read_with(&bytes, None, |reader| {
        assert_eq!(reader.silhouette_place(&(0..bytes.len())), None);
        for end in [None, Some(2)] {
            reader.note_silhouette(0, end);
            let place = SilhouettePlace {
                parameters: [1.5, 0.025],
                end,
            };
            assert_eq!(reader.silhouette_place(&(0..bytes.len())), Some(place));
        }
        assert_eq!(reader.silhouette_place(&(1..bytes.len())), None);
    });
}

/// A walk that lost its place reads any bytes as a declaration. Its stop names the position only.
#[test]
fn a_declaration_without_a_class_name_stops_the_walk_without_its_bytes() {
    let ctx = service_decode_context();
    let read = |schema: u16, length: u16, name: &[u8]| {
        let mut bytes = u16::MAX.to_le_bytes().to_vec();
        bytes.extend(schema.to_le_bytes());
        bytes.extend(length.to_le_bytes());
        bytes.extend_from_slice(name);
        bytes.extend([0; 16]);
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        reader.declared_class(0).map(|class| (class, reader.p))
    };
    assert_eq!(read(1, 6, b"moPart"), Ok(("moPart".into(), 12)));
    let nameless = || Err(Stop::Bad("no class name at 0".into()));
    assert_eq!(read(1, 6, b"mo\0art"), nameless());
    assert_eq!(read(1, 6, b"3dPart"), nameless());
    assert_eq!(read(1, 0, b""), nameless());
    assert_eq!(read(1, 64, &[b'a'; 64]), nameless());
    assert_eq!(read(u16::MAX, 6, b"moPart"), nameless());
    assert_eq!(read(1, 60, b"moPart"), Err(Stop::End(0)));
}

/// A handle that names an entity of a block instance holds a number of 0 or more after its slot,
/// and the identifier of that entity in the host sketch follows the handle.
#[test]
fn a_sketch_refers_to_an_entity_of_a_block_by_its_identifier() {
    let blocks = |instance: i32| {
        let mut bytes = vec![0; 12];
        bytes.extend(3_u16.to_le_bytes());
        bytes.extend(instance.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(57_u32.to_le_bytes());
        crate::test_support::carchive::read_with(&bytes, None, |reader| {
            let object = |class: &str, at, body| Trace {
                class: class.into(),
                body,
                at,
            };
            reader.trace.push(object("moSketchExtRef_w", 4, 6));
            reader.trace.push(object("moCompSketchEntHandle_c", 6, 8));
            reader.trace.push(object("sgLineHandle", 10, 12));
            for (feature, entity) in [(651, 57), (651, 25), (699, 57), (700, 30)] {
                reader.note_block_entity(feature, entity);
            }
            reader.p = 22;
            reader.open.push(("moCompSketchEntHandle_c".into(), 6));
            let object = |class: &str| Ptr::Obj {
                class: class.into(),
                value: V::None,
            };
            reader.note_block_reference(10, &object("sgLineHandle"));
            reader.note_projection(4, &object("moSketchExtRef_w"));
            reader.projections.pop().expect("a projection").blocks
        })
    };
    assert_eq!(blocks(36), Some(vec![651, 699]));
    assert_eq!(blocks(0), Some(vec![651, 699]));
    assert_eq!(blocks(-1), None);
}

/// `docs/formats/sldprt.md` §2.3: a passed object that a later declaration showed is not counted
/// again where the tag of a class declared before it shows it too.
#[test]
fn a_passed_object_that_two_class_tags_show_counts_once() {
    let moved = |shifts: &[(u32, u32)]| {
        let ctx = service_decode_context();
        let known = [10, 20, 30].map(|index| (index, Arc::<str>::from(format!("moAt{index}_c"))));
        let mut reader = Reader::new(&ctx, &[], 0, HashMap::from(known), 40, None);
        for &(below, shift) in shifts {
            assert!(reader.shift_passed(below, shift));
        }
        let index = |class: &str| {
            (0..60).find(|index| {
                reader
                    .known
                    .get(index)
                    .is_some_and(|known| &**known == class)
            })
        };
        let indices = ["moAt10_c", "moAt20_c", "moAt30_c"].map(|class| index(class).expect(class));
        (indices, reader.counter)
    };
    assert_eq!(moved(&[(20, 1)]), ([10, 21, 31], 41));
    // The class before it: the same object, so nothing behind it moves again.
    assert_eq!(moved(&[(20, 1), (10, 1)]), ([11, 21, 31], 41));
    // Two objects before the first class: one of them is new.
    assert_eq!(moved(&[(20, 1), (10, 2)]), ([12, 22, 32], 42));
    // One of two objects stood before the first class.
    assert_eq!(moved(&[(20, 2), (10, 1)]), ([11, 22, 32], 42));
    assert_eq!(moved(&[(20, 2), (10, 1), (11, 1)]), ([12, 22, 32], 42));
    // A class behind it: a further object.
    assert_eq!(moved(&[(10, 1), (21, 1)]), ([11, 22, 32], 42));
    assert_eq!(moved(&[(30, 1), (20, 1), (10, 2)]), ([12, 22, 32], 42));
}

#[test]
fn a_loop_component_names_its_face_and_the_faces_around_it() {
    let ctx = service_decode_context();
    let bytes = [0; 64];
    for (entries, kept) in [(3, true), (4, false)] {
        let mut reader = Reader::new(&ctx, &bytes, 0, HashMap::new(), 0, None);
        let [from, _] = reader.hop_marks();
        for (at, face) in [(20, 9_u32), (30, 3), (40, 4)] {
            reader.p = at;
            let own = face.to_le_bytes().to_vec();
            reader.note_id_rep("moFromSktEntSurfIdRep_c", 42, 7, own);
        }
        reader.note_loop_ref(12, entries, from);
        let entity = reader.entity("moCompLoop_c", 10, &V::None);
        let faces = entity.map(|entity| match entity {
            WalkedEntity::Loop(hops) => hops.iter().map(|hop| hop.own[0]).collect::<Vec<_>>(),
            _ => panic!("a loop"),
        });
        assert_eq!(faces, kept.then(|| vec![9, 3, 4]));
    }
}

#[test]
fn the_sides_of_a_distance_follow_its_last_handle() {
    const HANDLES: [usize; 2] = [4, 16];
    const END: usize = 28;
    for (words, expected) in [
        ([1_u16, 2, 1], Some([1, 2])),
        ([3, 1, 1], Some([3, 1])),
        ([0, 2, 1], None),
        ([1, 4, 1], None),
    ] {
        let mut bytes = vec![0; END];
        bytes.extend(words.iter().flat_map(|word| word.to_le_bytes()));
        crate::test_support::carchive::read_with(&bytes, None, |reader| {
            assert_eq!(reader.dimension_sides(0), None);
            for at in HANDLES {
                reader.trace.push(Trace {
                    class: "sgArcHandle".into(),
                    body: at + 2,
                    at,
                });
                reader.ends.insert(at, at + 12);
            }
            assert_eq!(reader.dimension_sides(0), expected);
        });
    }
}

#[test]
fn the_direction_of_an_angle_follows_the_words_after_its_last_handle() {
    const END: usize = 16;
    for (zero, expected) in [(0_u32, Some([0.0, -1.0, 0.0])), (1, None)] {
        let mut bytes = vec![0; END];
        bytes.extend([1_u16, 1, 3].iter().flat_map(|word| word.to_le_bytes()));
        bytes.extend(zero.to_le_bytes());
        bytes.extend([0.0_f64, -1.0, 0.0].iter().flat_map(|at| at.to_le_bytes()));
        crate::test_support::carchive::read_with(&bytes, None, |reader| {
            reader.trace.push(Trace {
                class: "sgPointHandle".into(),
                body: 6,
                at: 4,
            });
            reader.ends.insert(4, END);
            assert_eq!(reader.dimension_direction(0), expected);
        });
    }
}
