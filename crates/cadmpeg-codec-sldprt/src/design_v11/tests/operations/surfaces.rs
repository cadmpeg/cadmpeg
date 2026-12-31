// SPDX-License-Identifier: Apache-2.0
//! The surface features whose objects list their operands.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::body::{Heal, Kept, SplitMode, SplitTool, TransformStep};
use cadmpeg_ir::design::ops::dressup::OffsetResult;
use cadmpeg_ir::design::ops::surface::Knit;
use cadmpeg_ir::design::ops::swept::SectionForm;
use cadmpeg_ir::design::options::{Solidify, Thickness, WallSide};
use cadmpeg_ir::design::selection::{Members, PickDomain, Picks};
use cadmpeg_ir::scalar::UnitVector3;

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::carchive::face_moves::{FaceMotion, FaceMove};
use crate::carchive::reader::WalkedEntity;
use crate::carchive::references::ReferenceList;
use crate::carchive::surface_words::{PieceBox, SurfaceWords, WalkedSurfaces};
use crate::loss::SldprtLossCode;
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;

fn body(source: u32) -> WalkedEntity {
    WalkedEntity::Body(Some(vec![0, source, 1, 1]))
}

/// The operation of a feature of `class` whose object holds `lists`, `words`
/// and `boxes`, and the codes of its losses.
fn surface(
    class: &str,
    lists: Vec<Vec<WalkedEntity>>,
    words: Option<SurfaceWords>,
    boxes: &[([f64; 3], u32)],
    check: impl FnOnce(&Operation, &dyn Fn(SldprtLossCode) -> bool, &str),
) {
    let pieces = u16::try_from(boxes.len()).unwrap();
    surface_of(class, lists, words, (boxes, pieces), check);
}

/// [`surface`], with a list that counts `pieces` pieces.
fn surface_of(
    class: &str,
    lists: Vec<Vec<WalkedEntity>>,
    words: Option<SurfaceWords>,
    pieces: (&[([f64; 3], u32)], u16),
    check: impl FnOnce(&Operation, &dyn Fn(SldprtLossCode) -> bool, &str),
) {
    surface_after("moExtruRefSurface_c", class, lists, words, pieces, check);
}

/// [`surface_of`], after a feature of the class `before`.
fn surface_after(
    before: &str,
    class: &str,
    lists: Vec<Vec<WalkedEntity>>,
    words: Option<SurfaceWords>,
    (boxes, pieces): (&[([f64; 3], u32)], u16),
    check: impl FnOnce(&Operation, &dyn Fn(SldprtLossCode) -> bool, &str),
) {
    surface_with(
        [before, class],
        lists,
        words,
        (boxes, pieces),
        (None, None),
        check,
    );
}

/// [`surface_after`] for an object that also moves faces by `motion`, and whose line blocks state the
/// direction `along`.
fn surface_with(
    [before, class]: [&str; 2],
    lists: Vec<Vec<WalkedEntity>>,
    words: Option<SurfaceWords>,
    (boxes, pieces): (&[([f64; 3], u32)], u16),
    (motion, along): (Option<FaceMotion>, Option<UnitVector3>),
    check: impl FnOnce(&Operation, &dyn Fn(SldprtLossCode) -> bool, &str),
) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="3"/><Feature Name="Sheet1" id="5"/><Feature Name="Sheet2" id="7"/><Feature Name="Last" id="9"><Dimension Name="D1">4mm</Dimension></Feature></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 3),
            ("moExtruRefSurface_c", "Sheet1", 5),
            (before, "Sheet2", 7),
            (class, "Last", 9),
        ],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Last");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    // The object ends the lane.
    let end = lane.native_payload.len();
    let mut exact = ExactProfiles::default();
    let after = at + lists.len();
    let lists = lists.into_iter().enumerate();
    let lists = lists.map(|(index, items)| ReferenceList {
        at: at + index,
        items: Some(items.into_iter().map(Some).collect()),
    });
    walk_of(&mut exact, &lane.id).reference_lists = lists.collect();
    let boxes = boxes.iter().enumerate();
    let boxes = boxes.map(|(index, (center_m, body))| PieceBox {
        at: after + index,
        center_m: *center_m,
        faces: Vec::new(),
        identities: Vec::new(),
        number: *body,
        count: (index == 0).then_some(pieces),
    });
    let moves = motion.into_iter().map(|motion| FaceMove {
        end,
        motion: Some(motion),
        faces: vec![Some(body(5))],
    });
    let surfaces = WalkedSurfaces {
        words: words.into_iter().map(|words| (end, words)).collect(),
        boxes: boxes.collect(),
        moves: moves.collect(),
        cuts: Vec::new(),
        sections: Vec::new(),
    };
    walk_of(&mut exact, &lane.id).surfaces = surfaces;
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let mut records = native.feature_histories[0].features.iter();
    let record = records.find(|record| record.name == "Last").unwrap();
    let along = along.map(|along| (record.id.clone(), along));
    objects.face_moves.extend(along);
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Last");
    let unread = typed.operations.iter();
    let unread = unread.filter(|note| note.code == SldprtLossCode::DesignOperandUnread.kind());
    let unread: String = unread.map(|note| note.message.as_str()).collect();
    check(
        &feature.definition.operation,
        &|code| typed.operations.iter().any(|note| note.code == code.kind()),
        &unread,
    );
}

fn count<O: cadmpeg_ir::design::selection::MemberOrder>(picks: &Picks<O>) -> usize {
    match picks {
        Picks::Named(members) => Members::as_slice(members).len(),
        _ => 0,
    }
}

/// A list that counts more pieces than the walk read keeps those that it read,
/// and the loss names the others.
#[test]
fn a_trim_whose_list_counts_more_pieces_reports_them() {
    let boxes = [([0.001, 0.0, 0.0], 1)];
    for (pieces, missing) in [(1, false), (3, true)] {
        surface_of(
            "moTrimRefSurface_c",
            vec![vec![body(5)], vec![body(7)]],
            None,
            (&boxes, pieces),
            |operation, _, unread| {
                let Operation::Split(split) = operation else {
                    panic!("expected split")
                };
                let SplitMode::ByTools {
                    kept:
                        Some(Kept::Pieces {
                            keep: Some(keep), ..
                        }),
                    ..
                } = &split.mode
                else {
                    panic!("expected kept pieces")
                };
                assert_eq!(count(&keep.picks), 1);
                let clause = "some of the pieces that a trim keeps";
                assert_eq!(unread.contains(clause), missing);
            },
        );
    }
}

#[test]
fn a_trim_names_its_tools_its_surfaces_and_the_kept_pieces() {
    let lists = || vec![vec![body(5)], vec![body(7), body(5)]];
    for (number, kept) in [(2, true), (3, false)] {
        let boxes = [([0.001, 0.0, 0.0], 1), ([0.002, 0.0, 0.0], number)];
        surface(
            "moTrimRefSurface_c",
            lists(),
            None,
            &boxes,
            |operation, noted, unread| {
                let Operation::Split(split) = operation else {
                    panic!("expected split")
                };
                let SplitMode::ByTools {
                    targets: Some(targets),
                    tools: SplitTool::Geometry { tools, .. },
                    kept: pieces,
                    ..
                } = &split.mode
                else {
                    panic!("expected a split by tools")
                };
                assert_eq!((count(&tools.picks), count(&targets.picks)), (1, 2));
                assert_eq!(noted(SldprtLossCode::DesignSurfaceWordsAssumed), kept);
                assert_eq!(unread.contains("the kept side of a trim"), !kept);
                let Some(Kept::Pieces {
                    keep: Some(keep), ..
                }) = pieces
                else {
                    assert!(!kept);
                    return;
                };
                let Picks::Named(keep) = &keep.picks else {
                    panic!("expected named pieces")
                };
                let centers = keep.as_slice().iter().map(|piece| match &piece.domain {
                    Some(PickDomain::Containing(point)) => point.x,
                    _ => panic!("expected a point"),
                });
                let mut centers: Vec<_> = centers.collect();
                centers.sort_by(f64::total_cmp);
                assert_eq!(centers, [1.0, 2.0]);
            },
        );
    }
}

#[test]
fn a_trim_by_one_reference_plane_has_a_plane_as_its_tool() {
    let lists = vec![vec![WalkedEntity::Datum(3)], vec![body(7)]];
    surface("moTrimRefSurface_c", lists, None, &[], |operation, _, _| {
        assert!(matches!(operation, Operation::Split(split) if matches!(
            &split.mode,
            SplitMode::ByTools { tools: SplitTool::Plane(_), .. }
        )));
    });
}

#[test]
fn a_trim_with_one_list_trims_its_members_with_each_other() {
    let lists = vec![vec![body(5), body(7)]];
    surface(
        "moTrimRefSurface_c",
        lists,
        None,
        &[],
        |operation, _, unread| {
            assert!(matches!(operation, Operation::Split(split) if matches!(
                &split.mode,
                SplitMode::Mutual { elements, kept: None } if count(&elements.picks) == 2
            )));
            assert!(unread.contains("the kept side of a trim"));
        },
    );
}

#[test]
fn a_knit_states_its_elements_and_its_closing_words() {
    let words = SurfaceWords::Knit {
        solid: true,
        merge: false,
        tolerance_m: 2.5e-6,
    };
    for words in [Some(words), None] {
        let lists = vec![vec![body(5), body(7)]];
        surface(
            "moSewRefSurface_c",
            lists,
            words,
            &[],
            |operation, noted, unread| {
                let Operation::Knit(knit) = operation else {
                    panic!("expected knit")
                };
                let Knit {
                    elements,
                    tolerance,
                    simplify,
                    output,
                    ..
                } = &**knit;
                assert_eq!(count(&elements.picks), 2);
                let read = words.is_some();
                assert_eq!(noted(SldprtLossCode::DesignSurfaceWordsAssumed), read);
                assert_eq!(unread.contains("the merge, the solid"), !read);
                assert_eq!(output.solid, words.map(|_| Solidify::IfClosed));
                assert_eq!(*simplify, words.map(|_| Dimension::Literal(false)));
                let gap = tolerance.as_ref().map(|tolerance| match tolerance {
                    Dimension::Literal(gap) => (gap.get() - 0.0025).abs() < 1.0e-12,
                    _ => false,
                });
                assert_eq!(gap, words.map(|_| true));
            },
        );
    }
}

/// A knit joins two bodies or more. One body, also one that its list names twice, is the operand
/// only of a knit that closes it into a solid.
#[test]
fn a_knit_of_one_body_that_makes_no_solid_has_unread_elements() {
    for (solid, items) in [
        (false, vec![body(5)]),
        (false, vec![body(5), body(5)]),
        (true, vec![body(5)]),
    ] {
        let words = SurfaceWords::Knit {
            solid,
            merge: false,
            tolerance_m: 2.5e-6,
        };
        surface(
            "moSewRefSurface_c",
            vec![items],
            Some(words),
            &[],
            |operation, _, unread| {
                let Operation::Knit(knit) = operation else {
                    panic!("expected knit")
                };
                let named = matches!(knit.elements.picks, Picks::Named(_));
                assert_eq!(named, solid);
                assert_eq!(unread.contains("the elements of a knit"), !solid);
            },
        );
    }
}

#[test]
fn a_reversed_surface_offset_negates_its_distance() {
    for reversed in [true, false] {
        let words = Some(SurfaceWords::Offset { reversed });
        surface(
            "moOffsetRefSurface_c",
            Vec::new(),
            words,
            &[],
            |operation, noted, unread| {
                let Operation::Offset(offset) = operation else {
                    panic!("expected offset")
                };
                let distance = offset.sets[0].distance.as_ref();
                assert_eq!(matches!(distance, Some(Dimension::Negated(_))), reversed);
                assert_eq!(matches!(distance, Some(Dimension::Parameter(_))), !reversed);
                assert!(noted(SldprtLossCode::DesignOffsetSideAssumed));
                assert!(!unread.contains("the side of a surface offset"));
            },
        );
    }
}

#[test]
fn a_face_deletion_closes_or_leaves_its_gap() {
    for (closes, heal) in [(true, Heal::Extend), (false, Heal::Open)] {
        let words = Some(SurfaceWords::Deletion { closes });
        surface(
            "moDelFace_c",
            Vec::new(),
            words,
            &[],
            |operation, noted, unread| {
                assert!(matches!(
                    operation,
                    Operation::DeleteFaces(deletion) if deletion.heal.as_ref() == Some(&heal)
                ));
                assert!(noted(SldprtLossCode::DesignSurfaceWordsAssumed));
                assert!(!unread.contains("closes the gap"));
            },
        );
    }
}

#[test]
fn a_thicken_states_the_side_and_the_merge_of_its_words() {
    use cadmpeg_ir::design::options::{Boolean, Thickness, WallSide};

    let words = |side, merge| Some(SurfaceWords::Thicken { side, merge });
    let (sheet, solid) = ("moExtruRefSurface_c", "moExtrusion_c");
    for (before, words, side, merges) in [
        (solid, words(0, 1), Some(WallSide::Outside), Some(true)),
        (solid, words(1, 0), Some(WallSide::Inside), Some(false)),
        (solid, words(2, 1), None, Some(true)),
        // No solid stands before the thicken.
        (sheet, words(0, 1), Some(WallSide::Outside), Some(false)),
        (solid, None, None, None),
    ] {
        let lists = vec![vec![body(5)]];
        surface_after(
            before,
            "moThicken_c",
            lists,
            words,
            (&[], 0),
            |operation, noted, unread| {
                let Operation::Thicken(thicken) = operation else {
                    panic!("expected a thicken")
                };
                let Some(Thickness::OneSide { side: read, .. }) = &thicken.thickness else {
                    panic!("expected one side")
                };
                assert_eq!(*read, side);
                assert_eq!(count(&thicken.faces.picks), 1);
                assert!(!unread.contains("the thickened faces"));
                let boolean = thicken.boolean.as_ref();
                let joins = boolean.map(|boolean| matches!(boolean, Boolean::Apply { .. }));
                assert_eq!(joins, merges);
                let assumed = noted(SldprtLossCode::DesignThickenWordsAssumed);
                assert_eq!(assumed, words.is_some());
                assert_eq!(unread.contains("the side of a thicken"), side.is_none());
                assert_eq!(
                    unread.contains("the boolean of a thicken"),
                    merges.is_none()
                );
            },
        );
    }
}

#[test]
fn a_thicken_keeps_its_stored_faces_beside_a_list_of_surfaces() {
    use cadmpeg_ir::design::names::NativeNameValue;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="5"/><Feature Name="Last" id="9"/></Keywords>"#,
        &[("moExtruRefSurface_c", "Sheet1", 5), ("moThicken_c", "Last", 9)],
    );
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let sheet = crate::test_support::history::record_id(&native, "Sheet1");
    let thicken = crate::test_support::history::record_id(&native, "Last");
    let face = crate::test_support::history::component_face(&thicken, sheet, 0, vec![0, 7]);
    let lane = &mut native.feature_input_lanes[0];
    lane.surface_selections.push(face);
    let name = lane.names.iter().find(|name| name.value == "Last");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).reference_lists = vec![ReferenceList {
        at,
        items: Some(vec![Some(body(5))]),
    }];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let operation = &timeline_feature(&timeline, "Last").definition.operation;
    let Operation::Thicken(thicken) = operation else {
        panic!("expected a thicken")
    };
    let Picks::Named(picks) = &thicken.faces.picks else {
        panic!("named faces")
    };
    let [pick] = picks.as_slice() else {
        panic!("one face")
    };
    assert!(matches!(
        &pick.native.as_ref().unwrap().value,
        NativeNameValue::Text(path) if path.as_str().ends_with(":0,7")
    ));
}

#[test]
fn first_solid_boss_after_surface_extrusion_creates_new_body() {
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="5"/><Feature Name="Boss1" id="9"><Dimension Name="D1">4mm</Dimension></Feature></Keywords>"#,
        &[("moExtruRefSurface_c", "Sheet1", 5), ("moExtrusion_c", "Boss1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let boss = native.feature_histories[0]
        .features
        .iter()
        .find(|f| f.name == "Boss1")
        .unwrap();
    objects.operations.insert(boss.id.clone(), BooleanOp::Join);
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let Operation::Extrude(extrude) = &timeline_feature(&timeline, "Boss1").definition.operation
    else {
        panic!("expected an extrude")
    };
    assert_eq!(extrude.output.boolean, Some(Boolean::NewBody));
}

/// Without a body before it a thicken makes one, and the design marks its own field as inferred. A
/// knit before it can close into a solid, which the thicken then joins.
#[test]
fn a_thicken_that_merges_makes_a_body_or_joins_the_solid_before_it() {
    use cadmpeg_ir::design::options::Boolean;

    for (before, suppressed, closes, joins) in [
        ("moRefPlane_c", false, None, false),
        ("moExtrusion_c", true, None, false),
        ("moSewRefSurface_c", false, Some(true), true),
        ("moSewRefSurface_c", false, Some(false), false),
        ("moSewRefSurface_c", false, None, true),
    ] {
        let suppressed = u8::from(suppressed);
        let keywords = format!(
            r#"<Keywords Name="Part"><Feature Name="Before" id="5" Suppressed="{suppressed}"/><Feature Name="Last" id="9"><Dimension Name="D1">4mm</Dimension></Feature></Keywords>"#
        );
        let objects_named = [(before, "Before", 5), ("moThicken_c", "Last", 9)];
        let ir = part_with_history(keywords.as_bytes(), &objects_named);
        let native = crate::test_support::native::sldprt_native(&ir);
        let lane = &native.feature_input_lanes[0];
        let ends = lane.native_payload.len();
        let name = lane.names.iter().find(|name| name.value == "Last");
        let last = usize::try_from(name.unwrap().offset).unwrap();
        let mut exact = ExactProfiles::default();
        let knit = closes.map(|solid| SurfaceWords::Knit {
            solid,
            merge: false,
            tolerance_m: 2.5e-6,
        });
        let knit = knit.map(|knit| (last - 1, knit));
        let thicken = SurfaceWords::Thicken { side: 0, merge: 1 };
        walk_of(&mut exact, &lane.id).surfaces = WalkedSurfaces {
            words: knit.into_iter().chain([(ends, thicken)]).collect(),
            ..WalkedSurfaces::default()
        };
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Last");
        let Operation::Thicken(thicken) = &feature.definition.operation else {
            panic!("expected a thicken")
        };
        let read = matches!(thicken.boolean, Some(Boolean::Apply { .. }));
        assert_eq!(read, joins, "{before} {closes:?}");
        let inferred = typed.inferred.iter();
        let inferred = inferred.filter(|(id, _)| *id == feature.id);
        let inferred = inferred.map(|(_, path)| *path).collect::<Vec<_>>();
        let field = "definition.operation.value.boolean";
        assert_eq!(inferred, if joins { vec![] } else { vec![field] });
    }
}

#[test]
fn a_face_move_offsets_or_translates_its_faces() {
    for reversed in [false, true] {
        let motion = Some(FaceMotion::Offset { reversed });
        surface_with(
            ["moExtruRefSurface_c", "moMoveFace_c"],
            Vec::new(),
            None,
            (&[], 0),
            (motion, None),
            |operation, noted, unread| {
                let Operation::Offset(offset) = operation else {
                    panic!("expected offset")
                };
                assert!(matches!(offset.result, OffsetResult::Move {}));
                assert_eq!(count(&offset.sets[0].faces.picks), 1);
                let distance = offset.sets[0].distance.as_ref();
                assert_eq!(matches!(distance, Some(Dimension::Negated(_))), reversed);
                assert_eq!(matches!(distance, Some(Dimension::Parameter(_))), !reversed);
                assert!(noted(SldprtLossCode::DesignOffsetSideAssumed));
                assert!(!unread.contains("a face move") && !unread.contains("the moved faces"));
            },
        );
    }
    for (x, bound) in [(-0.004, true), (0.003, false)] {
        let motion = Some(FaceMotion::Translation {
            delta_m: [x, 0.0, 0.0],
        });
        surface_with(
            ["moExtruRefSurface_c", "moMoveFace_c"],
            Vec::new(),
            None,
            (&[], 0),
            (motion, None),
            |operation, _, unread| {
                let Operation::MoveFaces(moved) = operation else {
                    panic!("expected a face move")
                };
                let [TransformStep::Components {
                    frame: None,
                    delta: [along, ..],
                }] = moved.transformation.steps.as_slice()
                else {
                    panic!("expected components")
                };
                assert_eq!(matches!(along, Some(Dimension::Negated(_))), bound);
                assert_eq!(matches!(along, Some(Dimension::Literal(_))), !bound);
                assert_eq!(unread.contains("a dimension that no operand holds"), !bound);
            },
        );
    }
}

#[test]
fn the_line_blocks_of_a_face_move_state_its_motion_before_the_motion_word() {
    for reversed in [false, true] {
        let motion = Some(FaceMotion::Offset { reversed });
        surface_with(
            ["moExtruRefSurface_c", "moMoveFace_c"],
            Vec::new(),
            None,
            (&[], 0),
            (motion, Some(UnitVector3::X_AXIS)),
            |operation, noted, _| {
                let Operation::MoveFaces(moved) = operation else {
                    panic!("expected a face move")
                };
                let [TransformStep::Translate {
                    direction,
                    distance: Some(Dimension::Parameter(_)),
                }] = moved.transformation.steps.as_slice()
                else {
                    panic!("expected a translation by the dimension")
                };
                assert_eq!(direction.resolved, Some(UnitVector3::X_AXIS));
                assert!(!noted(SldprtLossCode::DesignOffsetSideAssumed));
            },
        );
    }
}

#[test]
fn a_loft_takes_the_sections_that_its_object_lists() {
    let group = WalkedEntity::Group(vec![body(5), body(7)]);
    for (sections, read) in [
        (vec![group.clone(), body(7)], true),
        (vec![group], false),
        (vec![body(7), body(8)], false),
    ] {
        surface(
            "moBlend_c",
            vec![sections],
            None,
            &[],
            |operation, _, unread| {
                let Operation::Loft(loft) = operation else {
                    panic!("expected loft")
                };
                let picks = loft.sections.iter().map(|section| match &section.form {
                    SectionForm::Profile(profile) => count(&profile.picks),
                    SectionForm::Placed { .. } => panic!("expected a profile"),
                });
                let picks: Vec<_> = picks.collect();
                assert_eq!(picks, if read { [2, 1] } else { [0, 0] });
                assert_eq!(unread.contains("the sections of a loft"), !read);
            },
        );
    }
}

#[test]
fn the_order_of_more_than_two_listed_sections_is_assumed() {
    let group = || WalkedEntity::Group(vec![body(5), body(7)]);
    for (sections, assumed) in [
        (vec![body(5), body(7), group()], true),
        (vec![body(5), body(7)], false),
    ] {
        surface(
            "moBlend_c",
            vec![sections],
            None,
            &[],
            |operation, noted, _| {
                assert!(matches!(operation, Operation::Loft(_)));
                let order = SldprtLossCode::FeatureLoftSectionOrderAssumed;
                assert_eq!(noted(order), assumed);
            },
        );
    }
}

#[test]
fn a_shell_with_zero_closing_bytes_has_its_wall_inside() {
    for words in [Some(SurfaceWords::Shell), None] {
        surface(
            "moShell_c",
            Vec::new(),
            words,
            &[],
            |operation, noted, unread| {
                let Operation::Shell(shell) = operation else {
                    panic!("expected shell")
                };
                let Some(Thickness::OneSide {
                    value: Some(_),
                    side,
                }) = &shell.thickness
                else {
                    panic!("expected a wall on one side")
                };
                assert_eq!(*side, words.map(|_| WallSide::Inside));
                assert_eq!(
                    noted(SldprtLossCode::DesignShellSideAssumed),
                    words.is_some()
                );
                assert_eq!(unread.contains("the side of a shell"), words.is_none());
            },
        );
    }
}

#[test]
fn a_mutual_trim_needs_two_bodies() {
    let boxes = [([0.0; 3], 1)];
    for (items, elements) in [
        (vec![body(5)], 0),
        (vec![body(5), body(5)], 0),
        (vec![body(5), body(7), body(5)], 2),
    ] {
        surface(
            "moTrimRefSurface_c",
            vec![items],
            None,
            &boxes,
            |operation, _, unread| {
                let Operation::Split(split) = operation else {
                    panic!("expected a split")
                };
                let SplitMode::Mutual {
                    elements: read,
                    kept: None,
                } = &split.mode
                else {
                    panic!("expected a mutual trim without its pieces")
                };
                assert_eq!(count(&read.picks), elements);
                assert!(unread.contains("the kept side of a trim"));
                let named = !unread.contains("the elements of a mutual trim");
                assert_eq!(named, elements > 0);
            },
        );
    }
}
