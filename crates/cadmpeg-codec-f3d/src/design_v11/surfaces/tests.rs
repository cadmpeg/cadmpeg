// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::unclosed_groups::with_unclosed;
use crate::design_v11::body::tests::{
    assert_splits_by_the_origin_xz_plane, entity, face_operand, group, names, noted_with, picks,
    reference, referring, scope, work_plane, Document, Stated, SCOPE, STREAM,
};
use crate::loss::F3dLossCode;
use crate::records::feature::direction_frame::DesignDirectionFrame;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopePayload, DesignScopePayloadMut,
};
use crate::records::feature::silhouette_split::DesignSilhouetteDirection;
use crate::records::feature::surface_ops::{
    DesignRuledSurfaceDirection, DesignSurfaceTrimCellEntry, DesignSurfaceTrimChainRecord,
    DesignSurfaceTrimOperation, DesignSurfaceTrimOperationWire, DesignSurfaceTrimPartition,
    DesignSurfaceTrimPiece,
};
use crate::records::identity::{Located, ReferenceRun};
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::test_support::real;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{MemberOrder, Selection};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};

const BODIES: DesignOperandRole = DesignOperandRole::BODIES_A;
const FACES: DesignOperandRole = DesignOperandRole::ROLE_0X10;
const SHEETS: DesignOperandRole = DesignOperandRole::ROLE_0X5;
const FACE: DesignOperandRole = DesignOperandRole::ROLE_0X9;
const EDGES: DesignOperandRole = DesignOperandRole::ROLE_0X21;
const RULED_EDGES: DesignOperandRole = DesignOperandRole::BODIES_B;

fn seeds<O: MemberOrder>(selection: &Selection<O>, rule: &SelectionRule) -> Vec<i64> {
    let Picks::Rule { terms, .. } = &selection.picks else {
        panic!("expected a rule")
    };
    let [term] = terms.as_slice() else {
        panic!("expected one term")
    };
    assert_eq!(term.rule, *rule);
    term.seeds
        .as_slice()
        .iter()
        .map(|pick| match &pick.native.as_ref().unwrap().value {
            NativeNameValue::Integers(values) => values[0],
            NativeNameValue::Text(_) | NativeNameValue::Bytes(_) => panic!("expected a record"),
        })
        .collect()
}

#[test]
fn a_stitch_knits_the_members_of_its_groups_and_closes_a_solid() {
    let stored = DesignSurfaceStitchOperation {
        gap_tolerance: PositiveReal::new(0.01).unwrap(),
        gap_tolerance_offset: 0,
        tolerance_record_index: 120,
        settings_record_index: 121,
    };
    let payload = || scope(DesignScopePayload::SurfaceStitch(stored.clone()));
    let stated = Document::new([payload()])
        .groups([group(0, 100, &[101], SHEETS), group(2, 110, &[111], SHEETS)])
        .stated();
    assert!(stated.complete());
    let FeatureOperation::Knit(knit) = &stated.operation else {
        panic!("expected a knit")
    };
    assert_eq!(names(&knit.elements), [101, 111]);
    assert_eq!(
        knit.tolerance,
        Some(Dimension::Literal(NonNegativeLength::new(0.1).unwrap()))
    );
    assert_eq!(knit.simplify, Some(Dimension::Literal(true)));
    assert_eq!(knit.output.solid, Some(Solidify::IfClosed));

    let stated = Document::new([payload()]).stated();
    assert!(stated.lost("the stitched surfaces"));
}

#[test]
fn an_unstitch_unsews_the_faces_of_its_group() {
    let document = Document::new([scope(DesignFeatureKind::UnStitch)]);
    assert!(document.stated().lost("the separated faces"));
    let stated = document
        .groups([group(0, 100, &[101, 102], FACES)])
        .stated();
    assert!(stated.noted(F3dLossCode::UnstitchFrameAssumed));
    assert!(stated.noted(F3dLossCode::UnstitchPrologueControlsAssumed));
    assert!(stated.complete());
    let FeatureOperation::UnsewFaces(unsew) = &stated.operation else {
        panic!("expected an unsewing of faces")
    };
    assert_eq!(names(&unsew.faces), [101, 102]);
}

fn unstitch_prologue(
    chain: bool,
    separated: &[u32],
    consumed: &[u32],
    face_group: u32,
) -> DesignScopePayload {
    let located = |value| Located { value, offset: 0 };
    DesignScopePayload::UnStitch(Some(DesignUnstitchOperation {
        chain_selection: Located {
            value: chain,
            offset: 0,
        },
        separated_bodies: separated.iter().copied().map(located).collect(),
        consumed_bodies: consumed.iter().copied().map(located).collect(),
        face_group: located(face_group),
    }))
}

/// The projection of `payload` with one face group 100 of `members`, of which
/// the `faces` are face operands.
fn unstitched(payload: DesignScopePayload, members: &[u32], faces: &[u32]) -> Stated {
    unstitched_with(payload, members, faces, &[])
}

/// As `unstitched`, with the `extra` records after the members in the
/// ordered-reference table.
fn unstitched_with(
    payload: DesignScopePayload,
    members: &[u32],
    faces: &[u32],
    extra: &[u32],
) -> Stated {
    let mut scope = scope(payload);
    let table: Vec<u32> = std::iter::once(100)
        .chain(members.iter().copied())
        .chain(extra.iter().copied())
        .collect();
    scope
        .try_edit(|draft| {
            let end = 200;
            let first = end + 5;
            let table_end = first + 11 * u64::try_from(table.len()).unwrap() + 7;
            draft.byte_offset = 0;
            draft.reference_count_offset = end;
            draft.reference_members = ReferenceRun::located(
                (first..)
                    .step_by(11)
                    .zip(table)
                    .map(|(offset, value)| Located { value, offset })
                    .collect(),
            );
            draft.kind_offset = table_end;
            draft.feature_ordinal_offset = end + 300;
            draft.frame_length = end + 400;
            draft.paired_byte_offset = end + 400;
        })
        .unwrap();
    let mut document = Document::new([scope]).groups([group(0, 100, members, FACES)]);
    document.records.design_face_operands.extend(
        faces
            .iter()
            .map(|&face| face_operand(face, i64::from(face))),
    );
    document.stated()
}

fn chain_selection(stated: &Stated) -> Option<&NativeOption> {
    let FeatureOperation::UnsewFaces(unsew) = &stated.operation else {
        panic!("expected an unsewing of faces")
    };
    unsew
        .native_options
        .get(&cadmpeg_ir::codec_name!("f3d:chain_selection"))
}

#[test]
fn an_unstitch_prologue_with_one_body_for_each_member_face_states_its_chain_selection() {
    for (chain, consumed) in [(false, &[][..]), (false, &[300][..]), (true, &[300][..])] {
        let stated = unstitched(
            unstitch_prologue(chain, &[201, 202], consumed, 100),
            &[101, 102],
            &[101, 102],
        );
        assert_eq!(
            stated.noted(F3dLossCode::UnstitchPrologueControlsAssumed),
            !consumed.is_empty()
        );
        assert_eq!(
            chain_selection(&stated),
            Some(&NativeOption::Bool(Dimension::Literal(chain)))
        );
        let FeatureOperation::UnsewFaces(unsew) = &stated.operation else {
            panic!("expected an unsewing of faces")
        };
        assert_eq!(names(&unsew.faces), [101, 102]);
    }
}

#[test]
fn an_unstitch_prologue_that_consumes_its_body_assumes_the_members_are_every_face() {
    for chain in [false, true] {
        let stated = unstitched(
            unstitch_prologue(chain, &[201, 202], &[300], 100),
            &[101, 102],
            &[101, 102],
        );
        let notes: Vec<&str> = stated
            .losses
            .iter()
            .filter(|note| note.code == F3dLossCode::UnstitchPrologueControlsAssumed.kind())
            .map(|note| note.message.as_str())
            .collect();
        assert_eq!(notes.len(), 1, "{chain}");
        assert!(
            notes[0].contains(&format!(
                "one consumed body, chain selection {chain}; the 2 members are assumed to be every face of that body"
            )),
            "{}",
            notes[0]
        );
    }
}

#[test]
fn an_unstitch_prologue_of_a_body_selection_keeps_the_assumption() {
    for separated in [&[201, 202, 203][..], &[201][..]] {
        let stated = unstitched(
            unstitch_prologue(false, separated, &[300], 100),
            &[101],
            &[],
        );
        assert!(stated.noted(F3dLossCode::UnstitchPrologueControlsAssumed));
        assert_eq!(
            chain_selection(&stated),
            Some(&NativeOption::Bool(Dimension::Literal(false)))
        );
    }
}

#[test]
fn an_unstitch_prologue_that_disagrees_with_its_group_keeps_the_assumption() {
    for (case, separated, consumed, face_group) in [
        ("another face count", &[201, 202, 203][..], &[300][..], 100),
        ("another face group", &[201, 202][..], &[300][..], 110),
        (
            "chain selection without a consumed body",
            &[201, 202][..],
            &[][..],
            100,
        ),
        ("a repeated new body", &[201, 201][..], &[300][..], 100),
        (
            "a new body that is a member",
            &[101, 202][..],
            &[300][..],
            100,
        ),
        (
            "a new body that is consumed",
            &[300, 202][..],
            &[300][..],
            100,
        ),
        ("two consumed bodies", &[201, 202][..], &[300, 301][..], 100),
        (
            "a new body that is the group",
            &[100, 202][..],
            &[300][..],
            100,
        ),
        (
            "a consumed body that is a member",
            &[201, 202][..],
            &[101][..],
            100,
        ),
        (
            "a consumed body that is the group",
            &[201, 202][..],
            &[100][..],
            100,
        ),
    ] {
        let stated = unstitched(
            unstitch_prologue(true, separated, consumed, face_group),
            &[101, 102],
            &[101, 102],
        );
        assert!(
            stated.noted(F3dLossCode::UnstitchPrologueControlsAssumed),
            "{case}"
        );
        assert!(chain_selection(&stated).is_some(), "{case}");
    }
}

#[test]
fn an_unstitch_group_with_a_repeated_member_keeps_the_assumption() {
    let stated = unstitched(
        unstitch_prologue(false, &[201, 202], &[], 100),
        &[101, 101],
        &[101],
    );
    assert!(stated.noted(F3dLossCode::UnstitchPrologueControlsAssumed));
}

#[test]
fn an_unstitch_table_with_a_record_outside_the_group_keeps_the_assumption() {
    let stated = unstitched_with(
        unstitch_prologue(false, &[201, 202], &[300], 100),
        &[101, 102],
        &[101, 102, 103],
        &[103],
    );
    assert!(stated.noted(F3dLossCode::UnstitchPrologueControlsAssumed));
}

#[test]
fn an_unstitch_prologue_without_one_face_group_keeps_the_assumption() {
    let stated = Document::new([scope(unstitch_prologue(false, &[201], &[], 100))])
        .groups([group(0, 100, &[101], FACES), group(1, 110, &[111], FACES)])
        .stated();
    assert!(stated.noted(F3dLossCode::UnstitchPrologueControlsAssumed));
    assert!(stated
        .losses
        .iter()
        .any(|note| note.message.contains("no single face group")));
}

fn extension(method_code: Option<u32>, edges: &[u32]) -> Stated {
    extension_at(0.4, method_code, edges)
}

fn extension_at(distance: f64, method_code: Option<u32>, edges: &[u32]) -> Stated {
    Document::new([scope(DesignScopePayload::SurfaceExtend(Some(
        DesignSurfaceExtendOperation {
            distance: real(distance),
            distance_offset: 0,
            distance_record_index: 120,
            boundary_record_index: 100,
            boundary_reference_record_index: 130,
            boundary_reference_offset: 0,
            edge_record_indices: edges.to_vec(),
            tolerance: PositiveReal::new(0.001).unwrap(),
            tolerance_offset: 0,
            method_code,
            method_code_offset: None,
        },
    )))])
    .stated()
}

#[test]
fn an_extension_states_its_edges_distance_and_method() {
    for (code, method) in [
        (0, ExtendMethod::Perpendicular),
        (1, ExtendMethod::Natural),
        (2, ExtendMethod::Tangent),
    ] {
        let stated = extension(Some(code), &[101, 102]);
        assert!(stated.complete());
        let FeatureOperation::Extend(extend) = &stated.operation else {
            panic!("expected an extension")
        };
        assert_eq!(names(&extend.edges), [101, 102]);
        assert_eq!(
            extend.limit,
            Some(ExtendLimit::Distance(Dimension::Literal(
                Length::new(4.0).unwrap()
            )))
        );
        assert_eq!(extend.method, Some(method));
    }
    for code in [None, Some(3)] {
        let stated = extension(code, &[101]);
        assert!(stated.lost("the method") && stated.marked);
    }
    assert!(extension(Some(0), &[]).lost("the extended edges"));
}

#[test]
fn an_extension_with_a_nonpositive_distance_keeps_it_as_a_native_option() {
    for distance in [-0.5, 0.0] {
        for (code, method) in [
            (0, ExtendMethod::Perpendicular),
            (1, ExtendMethod::Natural),
            (2, ExtendMethod::Tangent),
        ] {
            let stated = extension_at(distance, Some(code), &[101]);
            let FeatureOperation::Extend(extend) = &stated.operation else {
                panic!("expected an extension")
            };
            assert_eq!(names(&extend.edges), [101]);
            assert_eq!(extend.method, Some(method));
            assert_eq!(extend.limit, None);
            assert_eq!(extend.native_options.len(), 1);
            assert_eq!(
                extend.native_options[&cadmpeg_ir::codec_name!("f3d:extend_distance")],
                NativeOption::Length(Dimension::Literal(Length::new(distance * 10.0).unwrap()))
            );
            assert!(stated.native("f3d:extend_distance"));
            assert!(stated.marked);
            assert!(stated.lost("the distance"));
        }
    }
}

fn untrimming(loops: DesignSurfaceUntrimLoops) -> DesignSurfaceUntrimOperation {
    DesignSurfaceUntrimOperation {
        extension: Some(real(0.5)),
        ..DesignSurfaceUntrimOperation::new(loops, 0, 120, 100)
    }
}

fn untrimmed(stored: Option<DesignSurfaceUntrimOperation>) -> Stated {
    Document::new([scope(DesignScopePayload::SurfaceUntrim(stored))])
        .groups([group(1, 100, &[101], FACE), group(3, 110, &[111], FACE)])
        .stated()
}

#[test]
fn an_untrim_extends_the_edges_of_its_faces_to_their_natural_boundary() {
    for (loops, stated_loops) in [
        (DesignSurfaceUntrimLoops::All, None),
        (DesignSurfaceUntrimLoops::Internal, Some("internal")),
        (DesignSurfaceUntrimLoops::External, Some("external")),
    ] {
        let stated = untrimmed(Some(untrimming(loops)));
        assert!(stated.complete());
        let FeatureOperation::Extend(extend) = &stated.operation else {
            panic!("expected an extension")
        };
        let rule = SelectionRule::Of {
            kind: NameKind::Edge,
        };
        assert_eq!(seeds(&extend.edges, &rule), [101]);
        assert_eq!(extend.limit, Some(ExtendLimit::Natural));
        assert_eq!(
            extend
                .native_options
                .get(&cadmpeg_ir::codec_name!("f3d:untrim_loops")),
            stated_loops
                .map(|loops| NativeOption::Text(Dimension::Literal(
                    NonBlankString::new(loops).unwrap()
                )))
                .as_ref()
        );
        assert_eq!(
            extend.native_options[&cadmpeg_ir::codec_name!("f3d:untrim_extension")],
            NativeOption::Length(Dimension::Literal(Length::new(5.0).unwrap()))
        );
    }
}

#[test]
fn a_manual_untrim_extends_the_edges_of_its_loops() {
    let stored = DesignSurfaceUntrimOperation {
        loop_group_record_indices: vec![110],
        ..untrimming(DesignSurfaceUntrimLoops::Manual)
    };
    let stated = untrimmed(Some(stored));
    assert!(stated.complete());
    let FeatureOperation::Extend(extend) = &stated.operation else {
        panic!("expected an extension")
    };
    assert_eq!(seeds(&extend.edges, &SelectionRule::LoopEdges), [111]);
    let stated = untrimmed(Some(untrimming(DesignSurfaceUntrimLoops::Manual)));
    assert!(stated.lost("the removed loops"));
}

#[test]
fn an_untrim_names_the_loop_groups_beside_its_choice_of_loops_in_a_loss() {
    for (groups, assumed) in [(Vec::new(), false), (vec![110], true)] {
        let stated = untrimmed(Some(DesignSurfaceUntrimOperation {
            loop_group_record_indices: groups,
            ..untrimming(DesignSurfaceUntrimLoops::Internal)
        }));
        assert_eq!(
            noted_with(
                &stated,
                F3dLossCode::SurfaceUntrimStoredLoopGroupsAssumed,
                "the loop groups "
            ),
            assumed
        );
        let FeatureOperation::Extend(extend) = &stated.operation else {
            panic!("expected an extension")
        };
        let rule = SelectionRule::Of {
            kind: NameKind::Edge,
        };
        assert_eq!(seeds(&extend.edges, &rule), [101]);
    }
}

#[test]
fn an_untrim_by_a_negative_distance_keeps_its_sign_with_a_loss() {
    for (extension, assumed) in [(0.5, false), (-0.5, true)] {
        let stated = untrimmed(Some(DesignSurfaceUntrimOperation {
            extension: Some(real(extension)),
            ..untrimming(DesignSurfaceUntrimLoops::External)
        }));
        assert_eq!(
            stated.noted(F3dLossCode::SurfaceUntrimNegativeExtensionAssumed),
            assumed
        );
        let FeatureOperation::Extend(extend) = &stated.operation else {
            panic!("expected an extension")
        };
        assert_eq!(
            extend.native_options[&cadmpeg_ir::codec_name!("f3d:untrim_extension")],
            NativeOption::Length(Dimension::Literal(
                Length::new(if assumed { -5.0 } else { 5.0 }).unwrap()
            ))
        );
    }
}

#[test]
fn an_untrim_with_an_unread_frame_does_not_state_its_loops() {
    let stated = untrimmed(None);
    assert!(stated.noted(F3dLossCode::SurfaceUntrimFrameAssumed));
    assert!(stated.lost("the loops and the extension") && stated.marked);
}

fn ruling(method: DesignRuledSurfaceMethod, direction: bool) -> DesignRuledSurfaceOperation {
    DesignRuledSurfaceOperation {
        property_flag: 1,
        property_block: true,
        method,
        method_offset: 0,
        corner: DesignRuledSurfaceCorner::Mitered,
        corner_offset: 0,
        alternate_face: true,
        alternate_face_offset: 0,
        angle_owner_record_index: 120,
        distance_owner_record_index: 121,
        edge_group_record_indices: vec![100],
        auxiliary_record_indices: Vec::new(),
        input_record_indices: if method == DesignRuledSurfaceMethod::Direction {
            vec![110, 130]
        } else {
            vec![110]
        },
        entity_guid: None,
        direction: direction.then(|| DesignRuledSurfaceDirection {
            carrier_record_index: 130,
            selector_record_index: 131,
            vector: [0.0, 2.0, 0.0].map(crate::test_support::real),
            frame: DesignDirectionFrame::Owner,
            selection: None,
        }),
    }
}

/// An edge operand whose recipe has `program`.
fn edge(record: u32, program: &[i32]) -> DesignEdgeOperand {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-edge-operand#{record}"),
        "scope_record_index": SCOPE,
        "scope_reference_ordinal": 0,
        "record_index": record,
        "byte_offset": 0,
        "class_tag": "350",
        "paired_byte_offset": 16,
        "paired_class_tag": "260",
        "recipe_record_index": record + 3,
        "recipe_record_byte_offset": 32,
        "recipe_id": format!("{STREAM}:construction-recipe#{record}"),
        "recipe_prefix_offset": 43,
        "recipe_prefix_bytes": "",
        "recipe_references": [],
        "recipe_program_offset": 0,
        "recipe_program": program,
        "changed_boundary_edge_slots": [],
        "deleted_boundary_edge_slots": [],
        "next_record_index": record + 4,
        "next_byte_offset": 160
    }))
    .unwrap()
}

fn ruled_surface(stored: DesignRuledSurfaceOperation, owners: bool) -> Stated {
    let groups = [
        group(2, 100, &[101], RULED_EDGES),
        group(4, 110, &[111], RULED_EDGES),
    ];
    ruled_surface_with(stored, owners, groups, [edge(101, &[7]), edge(111, &[7])])
}

fn ruled_surface_with(
    stored: DesignRuledSurfaceOperation,
    owners: bool,
    groups: impl IntoIterator<Item = DesignConstructionOperandGroup>,
    edges: impl IntoIterator<Item = DesignEdgeOperand>,
) -> Stated {
    let mut document =
        Document::new([scope(DesignScopePayload::SurfaceRuled(stored))]).groups(groups);
    document.records.design_edge_operands.extend(edges);
    if owners {
        document = document.owners([(120, 0.5), (121, 0.3)]);
    }
    document.stated()
}

fn line(stated: &Stated) -> (&LineMode, &[Option<LineLength>; 2]) {
    let FeatureOperation::ImplicitSweep(sweep) = &stated.operation else {
        panic!("expected an implicit sweep")
    };
    assert_eq!(sweep.corner, Some(CornerTransition::Mitre));
    assert_eq!(sweep.output.body, Some(BodyForm::Sheet));
    assert_eq!(sweep.output.boolean, Some(Boolean::NewBody));
    let ImplicitSection::Line { mode, lengths } = &sweep.section else {
        panic!("expected a line section")
    };
    (mode, lengths)
}

#[test]
fn a_ruled_surface_sweeps_a_line_at_an_angle_from_the_adjacent_face() {
    for (method, relation) in [
        (DesignRuledSurfaceMethod::Tangent, SurfaceRelation::Tangent),
        (DesignRuledSurfaceMethod::Normal, SurfaceRelation::Normal),
    ] {
        let stated = ruled_surface(ruling(method, false), true);
        assert!(stated.complete());
        let (mode, lengths) = line(&stated);
        let LineMode::Surface {
            guide,
            reference,
            from,
            angle,
        } = mode
        else {
            panic!("expected a surface reference")
        };
        assert_eq!(names(guide), [101]);
        assert_eq!(
            *reference,
            FaceReference::Adjacent {
                alternate: Some(Dimension::Literal(true))
            }
        );
        assert_eq!(*from, Some(relation));
        assert_eq!(
            *angle,
            Some(Law::Constant(Dimension::Literal(Angle::new(0.5).unwrap())))
        );
        assert_eq!(
            *lengths,
            [
                Some(LineLength::Law(Law::Constant(Dimension::Literal(
                    Length::new(3.0).unwrap()
                )))),
                None
            ]
        );
    }
}

#[test]
fn a_ruled_surface_along_a_direction_names_the_entity_that_gives_it() {
    let stored = ruling(DesignRuledSurfaceMethod::Direction, true);
    let stated = ruled_surface(stored, true);
    assert!(stated.complete());
    let (
        LineMode::Direction {
            guide, direction, ..
        },
        _,
    ) = line(&stated)
    else {
        panic!("expected a direction")
    };
    assert_eq!(names(guide), [101]);
    let [input] = direction.inputs.as_slice() else {
        panic!("expected one input")
    };
    let [pick] = picks(reference(input)) else {
        panic!("expected one pick")
    };
    assert_eq!(
        pick.native.as_ref().unwrap().value,
        NativeNameValue::Integers(vec![131])
    );
    assert_eq!(
        direction.resolved,
        UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0))
    );
    let stored = ruling(DesignRuledSurfaceMethod::Direction, false);
    assert!(ruled_surface(stored, true).lost("the direction"));
}

#[test]
fn a_ruled_surface_turns_its_direction_into_the_frame_of_its_component() {
    use crate::test_support::direction_frame::{
        assumed_direction, located_direction, root_direction,
    };
    let unplaced = DesignDirectionFrame::Unplaced {
        owner: 140,
        source: 141,
    };
    for (frame, expected, assumed) in [
        (DesignDirectionFrame::Owner, [0.0, 0.0, 1.0], false),
        (located_direction(), [1.0, 0.0, 0.0], false),
        (root_direction(), [0.0, 1.0, 0.0], false),
        (assumed_direction(), [1.0, 0.0, 0.0], true),
        (unplaced, [0.0, 0.0, 1.0], true),
        (DesignDirectionFrame::Unstated, [0.0, 0.0, 1.0], false),
        (DesignDirectionFrame::Unread, [0.0, 0.0, 1.0], true),
    ] {
        let mut stored = ruling(DesignRuledSurfaceMethod::Direction, true);
        let direction = stored.direction.as_mut().unwrap();
        direction.vector = [0.0, 0.0, 2.0].map(real);
        direction.frame = frame;
        let stated = ruled_surface(stored, true);
        let (LineMode::Direction { direction, .. }, _) = line(&stated) else {
            panic!("expected a direction")
        };
        let resolved = Vector3::from(direction.resolved.unwrap());
        let turn = resolved - Vector3::from(expected);
        assert!(turn.norm() < 1.0e-12, "{resolved:?}");
        assert_eq!(
            stated.noted(F3dLossCode::FeatureDirectionFrameAssumed),
            assumed
        );
    }
}

#[test]
fn a_ruled_surface_keeps_the_stored_vector_that_no_turn_changes() {
    let vector = [0.3, 0.4, 0.5];
    let mut stored = ruling(DesignRuledSurfaceMethod::Direction, true);
    let direction = stored.direction.as_mut().unwrap();
    direction.vector = vector.map(real);
    direction.frame = crate::test_support::direction_frame::own_direction();
    let stated = ruled_surface(stored, true);
    let (LineMode::Direction { direction, .. }, _) = line(&stated) else {
        panic!("expected a direction")
    };
    let [x, y, z] = vector;
    let expected = UnitVector3::normalized(Vector3::new(x, y, z));
    assert_eq!(direction.resolved, expected);
    assert!(!stated.noted(F3dLossCode::FeatureDirectionFrameAssumed));
}

/// The target of the direction pick of a ruled surface along `vector` whose
/// selector stores the persistent identity `identity`, and the stated sense.
/// The origin has its axes at the identities 40 to 42 and its planes at 43 to
/// 45. The Work Plane of identity 899 has the normal Z, and the Work Axis of
/// identity 949 has the direction Z.
fn direction_target(identity: u64, vector: [f64; 3]) -> (PickTarget, Option<bool>) {
    owned_direction_target(identity, vector, None)
}

/// [`direction_target`] in a design with two components, where `owners` are
/// the owner of the ruled surface and that of the Work Plane and Work Axis.
fn owned_direction_target(
    identity: u64,
    vector: [f64; 3],
    owners: Option<[&str; 2]>,
) -> (PickTarget, Option<bool>) {
    use crate::bytes::reference_fields::ReadField;
    use crate::design_v11::body::tests::{scope_at, work_plane};
    use crate::records::feature::owner::DesignScopeOwner;
    use crate::records::feature::work_axes::{DesignWorkAxisCandidate, DesignWorkAxisConstruction};
    use crate::test_support::origin_types::{
        axis_row, component_row, origin_design_types, plane_row,
    };
    let mut stored = ruling(DesignRuledSurfaceMethod::Direction, true);
    let direction = stored.direction.as_mut().unwrap();
    direction.vector = vector.map(real);
    direction.selection = Some(DesignWorkPlaneInputSelection {
        record_index: 131,
        primary_identity: identity,
        primary_identity_offset: 0,
    });
    let axis = DesignScopePayload::WorkAxis(Some(DesignWorkAxisConstruction {
        candidates: vec![DesignWorkAxisCandidate {
            displacement: [0.0, 0.0, 3.0].map(|value| ReadField::Value(real(value))),
            ..Default::default()
        }],
        ..Default::default()
    }));
    let mut document = Document::new([
        scope(DesignScopePayload::SurfaceRuled(stored)),
        work_plane(900),
        scope_at(axis, 950),
    ]);
    let meta_stream = "f3d:Design/MetaStream.dat";
    document.records.design_types = origin_design_types(meta_stream, 40);
    let mut components = vec![1];
    if let Some([ruled, datum]) = owners {
        for (scope, owner) in document
            .records
            .design_parameter_scopes
            .iter_mut()
            .zip([ruled, datum, datum])
        {
            scope.product_owner = Some(DesignScopeOwner::Component(
                ProductDefinitionId::mint(format!("f3d:model:component#{owner}")).unwrap(),
            ));
        }
        document
            .records
            .design_types
            .extend(origin_design_types(meta_stream, 70));
        components.push(60);
    }
    document.records.design_types.extend([
        component_row(meta_stream, components),
        plane_row(meta_stream, 899),
        axis_row(meta_stream, 949),
    ]);
    let stated = document.stated();
    let (LineMode::Direction { direction, .. }, _) = line(&stated) else {
        panic!("expected a direction")
    };
    let [input] = direction.inputs.as_slice() else {
        panic!("expected one input")
    };
    let [pick] = picks(reference(input)) else {
        panic!("expected one pick")
    };
    (pick.target.clone(), input.reversed)
}

#[test]
fn a_direction_selector_names_an_origin_entity_that_agrees_with_the_vector() {
    use cadmpeg_ir::design::selection::PrincipalEntity;
    let principal = |entity| PickTarget::Principal {
        entity,
        container: None,
    };
    for (y, reversed) in [(2.0, None), (-2.0, Some(true))] {
        let target = |identity| direction_target(identity, [0.0, y, 0.0]);
        assert_eq!(target(41), (principal(PrincipalEntity::YAxis), reversed));
        assert_eq!(target(44), (principal(PrincipalEntity::XzPlane), reversed));
        for across in [40, 43] {
            assert_eq!(target(across), (PickTarget::Native { within: None }, None));
        }
    }
}

#[test]
fn a_direction_selector_names_a_construction_plane_or_axis_that_agrees_with_the_vector() {
    use crate::design_v11::body::tests::scope_at;
    for (identity, kind) in [
        (899, DesignFeatureKind::WorkPlane),
        (949, DesignFeatureKind::WorkAxis),
    ] {
        let record = u32::try_from(identity).unwrap() + 1;
        let datum = PickTarget::Datum {
            feature: crate::record_ids::neutral_feature_id(&scope_at(kind, record)),
            part: None,
        };
        let target = |vector| direction_target(identity, vector);
        assert_eq!(target([0.0, 0.0, 1.0]), (datum.clone(), None));
        assert_eq!(target([0.0, 0.0, -1.0]), (datum.clone(), Some(true)));
        let native = (PickTarget::Native { within: None }, None);
        assert_eq!(target([0.0, 1.0, 0.0]), native);

        // The frame of the vector is that of the component of the feature.
        for (z, reversed) in [(1.0, None), (-1.0, Some(true))] {
            let owned = |owners| owned_direction_target(identity, [0.0, 0.0, z], Some(owners));
            assert_eq!(owned(["a", "a"]), (datum.clone(), reversed));
            assert_eq!(owned(["a", "b"]), native);
        }
    }
}

#[test]
fn selection_inputs_that_do_not_start_with_the_first_ruled_edge_charge_their_assumed_reading() {
    use DesignRuledSurfaceMethod::{Direction, Normal};
    let read = |method, inputs: &[u32], members: &[u32], edges: Vec<DesignEdgeOperand>| {
        let stored = DesignRuledSurfaceOperation {
            input_record_indices: inputs.to_vec(),
            ..ruling(method, method == Direction)
        };
        let groups = [
            group(2, 100, &[101], RULED_EDGES),
            group(4, 110, members, RULED_EDGES),
        ];
        let stated = ruled_surface_with(stored, true, groups, edges);
        let guide = match line(&stated).0 {
            LineMode::Surface { guide, .. } | LineMode::Direction { guide, .. } => names(guide),
            _ => panic!("expected a surface or a direction reference"),
        };
        assert_eq!(guide, [101]);
        stated.noted(F3dLossCode::SurfaceRuledInputAssumed)
    };
    let edges = |input: &[i32]| vec![edge(101, &[7]), edge(111, input), edge(112, &[7])];

    assert!(!read(Normal, &[110], &[111], edges(&[7])));
    assert!(!read(Direction, &[110, 130], &[111], edges(&[7])));

    assert!(read(Normal, &[], &[111], edges(&[7])));
    assert!(read(Direction, &[], &[111], edges(&[7])));
    assert!(read(Direction, &[130], &[111], edges(&[7])));
    assert!(read(Normal, &[110], &[111], edges(&[8])));
    assert!(read(Normal, &[110], &[111, 112], edges(&[7])));
    assert!(read(Normal, &[110], &[111], vec![edge(101, &[7])]));
    assert!(read(Normal, &[110], &[111], vec![edge(111, &[7])]));
    assert!(read(Normal, &[110], &[111], Vec::new()));
    assert!(read(Normal, &[140], &[111], edges(&[7])));
    assert!(read(Normal, &[110, 130], &[111], edges(&[7])));
    assert!(read(Direction, &[110, 130], &[111], edges(&[8])));

    assert!(read(Direction, &[110, 130, 130], &[111], edges(&[7])));
    let mut doubled = edges(&[7]);
    doubled.push(edge(111, &[7]));
    assert!(read(Normal, &[110], &[111], doubled));
}

#[test]
fn a_group_of_a_ruled_surface_that_is_no_edge_group_charges_its_assumed_reading() {
    let read = |boundary, members: &[u32], input| {
        let groups = [
            group(2, 100, members, boundary),
            group(4, 110, &[111], input),
        ];
        let edges = [edge(101, &[7]), edge(111, &[7])];
        let stored = ruling(DesignRuledSurfaceMethod::Normal, false);
        let stated = ruled_surface_with(stored, true, groups, edges);
        let LineMode::Surface { guide, .. } = line(&stated).0 else {
            panic!("expected a surface reference")
        };
        assert_eq!(
            names(guide),
            members.iter().copied().map(i64::from).collect::<Vec<_>>()
        );
        stated.noted(F3dLossCode::SurfaceRuledInputAssumed)
    };
    assert!(!read(RULED_EDGES, &[101], RULED_EDGES));
    assert!(read(FACES, &[101], RULED_EDGES));
    assert!(read(RULED_EDGES, &[101, 102], RULED_EDGES));
    assert!(read(RULED_EDGES, &[101], FACES));
}

#[test]
fn a_ruled_surface_marks_an_angle_and_a_distance_that_are_not_read() {
    let stated = ruled_surface(ruling(DesignRuledSurfaceMethod::Normal, false), false);
    assert!(stated.lost("the angle, the distance") && stated.marked);
}

/// A trim that removes `pieces`, each by its number and the piece count of its
/// face.
fn cells(pieces: &[(u32, Option<u32>)]) -> DesignSurfaceTrimOperation {
    let chain = |record_index, byte_offset| DesignSurfaceTrimChainRecord {
        record_index,
        byte_offset,
        class_tag: "288".to_owned().try_into().unwrap(),
        frame_length: 96,
    };
    DesignSurfaceTrimOperation::try_from(DesignSurfaceTrimOperationWire {
        id: format!("{STREAM}:design-surface-trim-operation#{SCOPE}"),
        scope_record_index: SCOPE,
        chain_records: [chain(2, 0), chain(6, 96)],
        cell_table_record_index: 3,
        cell_table_byte_offset: 0,
        cell_table_class_tag: "350".to_owned().try_into().unwrap(),
        cell_table_frame_length: 0,
        cell_table_paired_class_tag: "266".to_owned().try_into().unwrap(),
        cell_table_paired_byte_offset: 0,
        cell_count_offset: 0,
        cell_entries: vec![DesignSurfaceTrimCellEntry {
            record_index: 4,
            record_reference_offset: 0,
            ordinal: 1,
            ordinal_offset: 0,
        }],
        trailing_value: 3,
        trailing_value_offset: 0,
        trailing_zero_offset: 0,
        removed_pieces: pieces
            .iter()
            .zip(200..)
            .map(
                |(&(number, piece_count), record_index)| DesignSurfaceTrimPiece {
                    region_ordinal: 0,
                    record_index,
                    token: "6".into(),
                    number: number.try_into().unwrap(),
                    design_references: vec![304],
                    partition: piece_count.map(|piece_count| DesignSurfaceTrimPartition {
                        face_slot: 75,
                        piece_count,
                    }),
                },
            )
            .collect(),
    })
    .unwrap()
}

fn trimmed(table: Option<DesignSurfaceTrimOperation>) -> Stated {
    let mut document = Document::new([scope(DesignFeatureKind::SurfaceTrim)])
        .groups([group(0, 100, &[101], BODIES), group(2, 110, &[111], EDGES)]);
    document
        .records
        .design_surface_trim_operations
        .extend(table);
    document.stated()
}

#[test]
fn a_trim_by_an_origin_plane_alone_is_a_split_by_that_plane() {
    use crate::design_v11::body::tests::entity;
    let document = Document::new([scope(DesignFeatureKind::SurfaceTrim)])
        .groups([
            group(0, 100, &[101], BODIES),
            group(2, 110, &[111], DesignOperandRole::ROLE_0X21),
        ])
        .entities([entity(111, 44, None)]);
    assert_splits_by_the_origin_xz_plane(document);
}

/// The index and the count of each fragment that `removed` picks.
fn fragments(removed: &SetSelection) -> Vec<(u32, u32)> {
    picks(removed)
        .iter()
        .map(|pick| match &pick.domain {
            Some(PickDomain::Fragment(fragment)) => (fragment.index, fragment.count),
            _ => panic!("expected a fragment"),
        })
        .collect()
}

#[test]
fn the_tool_of_a_trim_does_not_take_the_place_of_an_unclosed_target_group() {
    for (unclosed, first) in [(100, false), (120, true)] {
        let scope = with_unclosed(
            scope(DesignFeatureKind::SurfaceTrim),
            &[100, 101, 110, 111, 120],
            &[unclosed],
        );
        let stated = Document::new([scope])
            .groups([group(2, 110, &[111], BODIES)])
            .stated();
        let FeatureOperation::Split(split) = &stated.operation else {
            panic!("expected a split")
        };
        let SplitMode::ByTools {
            targets: Some(targets),
            tools: SplitTool::Geometry { tools, .. },
            ..
        } = &split.mode
        else {
            panic!("expected a split by geometry")
        };
        assert_eq!(matches!(targets.picks, Picks::Unread), !first);
        assert_eq!(matches!(tools.picks, Picks::Unread), first);
        assert_eq!(names(if first { targets } else { tools }), [111]);
        assert!(stated.marked);
    }
}

#[test]
fn a_trim_removes_the_numbered_pieces_of_its_target() {
    let stated = trimmed(Some(cells(&[(1, Some(4)), (3, Some(4))])));
    assert!(stated.noted(F3dLossCode::FeatureTrimMemberTypeAssumed));
    assert!(stated.complete());
    let FeatureOperation::Split(split) = &stated.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        targets: Some(targets),
        tools: SplitTool::Geometry { tools, .. },
        kept:
            Some(Kept::Pieces {
                keep: None,
                remove: Some(remove),
            }),
        ..
    } = &split.mode
    else {
        panic!("expected removed pieces")
    };
    assert_eq!(names(targets), [101]);
    assert_eq!(names(tools), [111]);
    assert_eq!(fragments(remove), [(0, 4), (2, 4)]);
}

/// A trim of two faces, of two pieces and of three pieces.
#[test]
fn a_trim_states_each_removed_piece_with_the_piece_count_of_its_face() {
    let mut table = cells(&[(2, Some(2)), (1, Some(3)), (3, Some(3))]);
    for piece in &mut table.removed_pieces[1..] {
        piece.token = "7".into();
        piece.partition.as_mut().unwrap().face_slot = 76;
    }
    let stated = trimmed(Some(table));
    assert!(stated.complete());
    let FeatureOperation::Split(split) = &stated.operation else {
        panic!("expected a split")
    };
    let SplitMode::ByTools {
        kept: Some(Kept::Pieces {
            remove: Some(remove),
            ..
        }),
        ..
    } = &split.mode
    else {
        panic!("expected removed pieces")
    };
    assert_eq!(fragments(remove), [(1, 2), (0, 3), (2, 3)]);
}

#[test]
fn a_trim_marks_pieces_without_a_partition_of_their_face() {
    for table in [
        None,
        Some(cells(&[])),
        Some(cells(&[(1, None)])),
        Some(cells(&[(1, Some(2)), (1, None)])),
    ] {
        let stated = trimmed(table);
        assert!(stated.lost("the removed pieces") && stated.marked);
    }
}

fn outlined(mode_word: u32, planar_cut: bool, body_ordinal: u32) -> Stated {
    let mut split = referring(
        scope(DesignFeatureKind::SilhouetteSplit),
        &[120, 121, 100, 101],
    );
    if let DesignScopePayloadMut::SilhouetteSplit(stored) = split.payload_mut() {
        *stored = Some(DesignSilhouetteSplit {
            mode_word,
            planar_cut,
            carrier: Some(DesignSilhouetteDirection {
                position: [FiniteReal::ZERO; 3],
                direction: [0.0, 0.0, 2.0].map(real),
                reference_type: 7,
                frame: DesignDirectionFrame::Owner,
                selection: None,
            }),
        });
    }
    Document::new([split])
        .groups([group(body_ordinal, 100, &[101], BODIES)])
        .stated()
}

/// §6.5: a Fusion silhouette split is a `ByTools` split of its body group,
/// with a `Silhouette` tool whose one `Whole` `Parallel` input picks the
/// selector and whose `resolved` is the stored vector, and no method.
#[test]
fn a_silhouette_split_is_a_split_along_its_direction() {
    for (word, planar_cut, kept) in [
        (
            0,
            false,
            Kept::All {
                form: Some(PieceForm::Faces),
            },
        ),
        (
            1,
            true,
            Kept::Native(NonBlankString::new("f3d:silhouette_split_shelled_body").unwrap()),
        ),
        (
            2,
            true,
            Kept::All {
                form: Some(PieceForm::Bodies),
            },
        ),
        (
            2,
            false,
            Kept::Native(NonBlankString::new("f3d:silhouette_split_solid_body").unwrap()),
        ),
    ] {
        let stated = outlined(word, planar_cut, 2);
        assert!(stated.complete());
        let FeatureOperation::Split(split) = &stated.operation else {
            panic!("expected a split")
        };
        let SplitMode::ByTools {
            targets: Some(targets),
            tools: SplitTool::Silhouette(direction),
            method: None,
            kept: stated_kept,
        } = &split.mode
        else {
            panic!("expected a silhouette tool")
        };
        assert_eq!(names(targets), [101]);
        assert_eq!(*stated_kept, Some(kept));
        let [input] = direction.inputs.as_slice() else {
            panic!("expected one input")
        };
        let role = input.role.as_ref().unwrap();
        assert_eq!(
            (&role.subject, &role.relation),
            (&Subject::Whole, &Relation::Parallel)
        );
        assert_eq!(names(reference(input)), [121]);
        assert_eq!(
            direction.resolved,
            UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0))
        );
    }
}

#[test]
fn a_silhouette_split_does_not_state_another_mode_or_another_body_group() {
    let stated = outlined(3, false, 2);
    assert!(stated.lost("the result mode") && stated.marked);
    assert!(outlined(0, false, 1).lost("the split body"));
}

#[test]
fn a_read_reverse_normal_reverses_its_bodies_and_an_unread_one_stays_native() {
    let stated = |stored| {
        let stated = Document::new([scope(DesignScopePayload::ReverseNormal(stored))])
            .groups([group(0, 100, &[101], BODIES)])
            .stated();
        assert!(stated.noted(F3dLossCode::FeatureReverseNormalBodyUnverified));
        assert!(stated.complete());
        stated
    };
    let read = stated(Some(stored_reverse_normal()));
    let FeatureOperation::ReverseBodies(reverse) = &read.operation else {
        panic!("expected a reversal of bodies")
    };
    assert_eq!(names(&reverse.bodies), [101]);
    let unread = stated(None);
    assert!(matches!(
        &unread.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "f3d:reverse_shape"
    ));
    assert_eq!(names(native_reversal(&unread)), [101]);
}

fn stored_reverse_normal() -> DesignReverseNormalOperation {
    DesignReverseNormalOperation {
        body_group: Located {
            value: 100,
            offset: 0,
        },
        link: None,
    }
}

/// The members of the native form of a Reverse Normal.
fn native_reversal(stated: &Stated) -> &SetSelection {
    let FeatureOperation::Native { native_options, .. } = &stated.operation else {
        panic!("expected a native operation")
    };
    let Some(NativeOption::Selection(bodies)) =
        native_options.get(&cadmpeg_ir::codec_name!("f3d:bodies"))
    else {
        panic!("expected the members")
    };
    bodies
}

fn read_reversal() -> DesignParameterScope {
    scope(DesignScopePayload::ReverseNormal(Some(
        stored_reverse_normal(),
    )))
}

const META: &str = "f3d:Design/MetaStream.dat";

/// A member that names a work plane or an origin plane is no body, and the
/// other member of its group keeps its note.
#[test]
fn a_reverse_normal_of_a_member_that_names_a_datum_stays_native() {
    use crate::test_support::origin_types::{component_row, origin_design_types};
    for (names, types) in [
        (600, Vec::new()),
        (44, {
            let mut types = origin_design_types(META, 40);
            types.push(component_row(META, [1]));
            types
        }),
    ] {
        let mut document = Document::new([read_reversal(), work_plane(601)])
            .groups([group(0, 100, &[101, 102], BODIES)])
            .entities([entity(101, names, None)]);
        document.records.design_types = types;
        let stated = document.stated();
        let Picks::Named(picks) = &native_reversal(&stated).picks else {
            panic!("expected named members")
        };
        let datums = picks.as_slice().iter().filter(|pick| {
            matches!(
                pick.target,
                PickTarget::Datum { .. } | PickTarget::Principal { .. }
            )
        });
        assert_eq!(datums.count(), 1);
        assert_eq!(picks.as_slice().len(), 2);
        assert!(stated.noted(F3dLossCode::FeatureReverseNormalBodyUnverified));
    }
}

#[test]
fn a_member_of_a_sketch_is_no_body() {
    let pick = |within| super::super::read::named(PickTarget::Native { within }, 101);
    let sketch = cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#one").unwrap();
    assert!(!can_be_body(&pick(Some(NativeOwner::Sketch(sketch)))));
    let spatial =
        cadmpeg_ir::design::ids::SpatialSketchId::mint("synthetic:test:sketch#two").unwrap();
    assert!(!can_be_body(&pick(Some(NativeOwner::SpatialSketch(
        spatial
    )))));
    assert!(can_be_body(&pick(None)));
}

/// The type table registers the member under a type other than the whole-body
/// record.
#[test]
fn a_reverse_normal_of_a_member_of_another_type_stays_native() {
    let referring = referring(read_reversal(), &[100, 101]);
    for mut document in [
        Document::new([read_reversal()]).groups([group(0, 100, &[101], BODIES)]),
        Document::new([referring]),
    ] {
        document.records.design_types =
            vec![crate::test_support::origin_types::other_type_row(META, 101)];
        let stated = document.stated();
        assert_eq!(names(native_reversal(&stated)), [101]);
        assert!(stated.noted(F3dLossCode::FeatureReverseNormalBodyUnverified));
    }
}

#[test]
fn a_body_group_without_a_member_takes_its_members_from_the_scope_references() {
    for groups in [vec![], vec![group(0, 100, &[], BODIES)]] {
        let stated = Document::new([referring(read_reversal(), &[100, 101, 102])])
            .groups(groups)
            .stated();
        let FeatureOperation::ReverseBodies(reverse) = &stated.operation else {
            panic!("expected a reversal of bodies")
        };
        assert_eq!(names(&reverse.bodies), [101, 102]);
        assert!(stated.noted(F3dLossCode::FeatureReverseNormalBodyUnverified));
    }
}

#[test]
fn a_reverse_normal_without_a_member_names_no_body() {
    for groups in [vec![], vec![group(0, 100, &[], BODIES)]] {
        let stated = Document::new([read_reversal()]).groups(groups).stated();
        let FeatureOperation::ReverseBodies(reverse) = &stated.operation else {
            panic!("expected a reversal of bodies")
        };
        assert!(matches!(
            reverse.bodies.picks,
            cadmpeg_ir::design::selection::Picks::Unread
        ));
        assert!(stated.lost("the reversed bodies"));
        assert!(!stated.noted(F3dLossCode::FeatureReverseNormalBodyUnverified));
    }
}

#[test]
fn a_body_copy_extracts_the_bodies_that_its_relation_names() {
    let copies = || {
        serde_json::from_str(
            r#"{"body_group_record_index":100,"body_group_class_tag":"264","body_group_byte_offset":100,"body_operand_record_indices":[101,102],"body_operand_record_offsets":[126,137],"relation_record_index":103,"relation_class_tag":"264","relation_byte_offset":200,"source_body_entity_suffixes":[41,42],"source_body_entity_suffix_offsets":[225,255],"copied_body_entity_suffixes":[51,52],"copied_body_entity_suffix_offsets":[240,270]}"#,
        )
        .unwrap()
    };
    let stated =
        Document::new([scope(DesignScopePayload::CopyPasteBodies(Some(copies())))]).stated();
    assert!(stated.complete());
    let FeatureOperation::Extract(extract) = &stated.operation else {
        panic!("expected an extract")
    };
    assert_eq!(names(&extract.source), [41, 42]);
    let stated = Document::new([scope(DesignFeatureKind::CopyPasteBodies)]).stated();
    assert!(stated.lost("the copied bodies"));
}
