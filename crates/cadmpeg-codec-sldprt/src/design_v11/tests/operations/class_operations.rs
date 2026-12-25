// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation as Operation, TimelineMarker};
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::ops::surface::{CurveDefinition, ImplicitSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp};
use cadmpeg_ir::design::selection::{Picks, SelectionRule};

use super::super::dressup::{dressed, unread};
use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::resolved_features::profiles::ExactProfiles;

#[test]
fn a_modeled_thread_states_its_helical_form_and_leaves_its_operands_unread() {
    dressed(
        ("Feature", "moSweepThread_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let message = unread(feature, typed);
            assert!(message.contains("the start edge of a modeled thread"));
            let Operation::Thread(thread) = &feature.definition.operation else {
                panic!("expected thread")
            };
            assert!(matches!(thread.face.picks, Picks::Unread));
            assert!(thread
                .start
                .as_ref()
                .is_some_and(|start| matches!(start.picks, Picks::Unread)));
            assert_eq!(thread.spec.modeled, Some(Dimension::Literal(true)));
            assert_eq!(thread.spec.pitch, None);
        },
    );
}

#[test]
fn a_boundary_feature_is_a_loft_whose_sections_are_unread() {
    dressed(
        ("Feature", "moNetBlend_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let message = unread(feature, typed);
            assert!(message.contains("the second-direction curves of a boundary feature"));
            let Operation::Loft(loft) = &feature.definition.operation else {
                panic!("expected loft")
            };
            assert!(loft.cross.is_empty());
        },
    );
}

#[test]
fn a_sketch_picture_keeps_its_native_kind_with_the_reference_image_marker() {
    dressed(
        ("Feature", "moSketchBitmap_c"),
        &[],
        |_| Vec::new(),
        |feature, _, _| {
            let Operation::Native { marker, .. } = &feature.definition.operation else {
                panic!("expected native")
            };
            assert_eq!(*marker, Some(TimelineMarker::ReferenceImage));
        },
    );
}

/// The boolean of a loft that follows a feature of `class` in a part with
/// no other feature.
fn loft_after(class: &str) -> Option<cadmpeg_ir::design::options::Boolean> {
    let ir = super::super::part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Before" id="9"/><Feature Name="Loft" id="10"/></Keywords>"#,
        &[(class, "Before", 9), ("moBlend_c", "Loft", 10)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let (timeline, _, _) = super::super::typed_timeline(&ir, &native);
    let Operation::Loft(loft) = &super::super::timeline_feature(&timeline, "Loft")
        .definition
        .operation
    else {
        panic!("expected loft")
    };
    loft.output.boolean.clone()
}

#[test]
fn a_modeled_thread_changes_the_body_that_the_next_feature_reads() {
    use cadmpeg_ir::design::options::Boolean;

    assert_eq!(loft_after("moCosmeticThread_c"), Some(Boolean::NewBody));
    assert_ne!(loft_after("moSweepThread_c"), Some(Boolean::NewBody));
}

/// States the operation of a feature of `class` with no operand records, and checks that the loss
/// names its unread operands.
fn stated(class: &str) -> Operation {
    stated_with(class, &[])
}

fn stated_with(class: &str, dimensions: &[(&str, &str)]) -> Operation {
    let mut operation = None;
    dressed(
        ("Feature", class),
        dimensions,
        |_| Vec::new(),
        |feature, _, typed| {
            unread(feature, typed);
            operation = Some(feature.definition.operation.clone());
        },
    );
    operation.expect("the feature is checked")
}

#[test]
fn a_surface_revolve_makes_a_sheet_body_of_its_own() {
    let Operation::Revolve(revolve) = stated("moRevolvRefSurf_c") else {
        panic!("expected revolve")
    };
    assert_eq!(revolve.output.body, Some(BodyForm::Sheet));
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
}

#[test]
fn a_fill_pattern_a_face_replacement_and_a_composite_curve_state_their_operation() {
    let Operation::Pattern(pattern) = stated("moAPattern_c") else {
        panic!("expected pattern")
    };
    assert!(matches!(pattern.layout, PatternLayout::Native(_)));
    assert!(matches!(
        stated("moReplaceFace_c"),
        Operation::ReplaceFaces(_)
    ));
    assert!(matches!(stated("moCompositeCurve_c"), Operation::Curve(_)));
}

#[test]
fn a_feature_of_the_sources_own_form_states_its_family_and_kind() {
    let section = |operation: Operation| match operation {
        Operation::ImplicitSweep(sweep) => match &sweep.section {
            ImplicitSection::Native(name) => (name.as_str().to_owned(), sweep.output.clone()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let (bead, output) = section(stated("moWeldBeadFeat_c"));
    assert_eq!(bead, "sldprt:weld_bead");
    assert_eq!(
        (output.body, output.boolean),
        (None, Some(Boolean::NewBody))
    );
    let (parting, output) = section(stated("moMoldPartingGeom_c"));
    assert_eq!(parting, "sldprt:parting_surface");
    assert_eq!(output.body, Some(BodyForm::Sheet));
    for (dimension, kind, expected) in [
        ("LipHeight", "sldprt:lip", BooleanOp::Join),
        ("GrooveHeight", "sldprt:groove", BooleanOp::Cut),
    ] {
        let (name, output) = section(stated_with("moMacroFeature_c", &[(dimension, "2mm")]));
        assert_eq!(name, kind);
        match output.boolean {
            Some(Boolean::Apply { op, .. }) => assert_eq!(op, expected),
            Some(Boolean::NewBody) if expected == BooleanOp::Join => {}
            other => panic!("{kind}: {other:?}"),
        }
    }
    for (class, expected) in [
        ("moMoldPartingLine_c", "sldprt:parting_line"),
        ("moRefCurve_c", "sldprt:reference_curve"),
    ] {
        let Operation::Curve(curve) = stated(class) else {
            panic!("{class}")
        };
        assert!(
            matches!(&curve.definition, CurveDefinition::Native(name) if name.as_str() == expected)
        );
    }
    assert!(matches!(
        stated("moMoldCoreCavitySolids_c"),
        Operation::BoundaryFill(_)
    ));
    assert!(matches!(
        stated("moPPGordonFeature_c"),
        Operation::MoveFaces(_)
    ));
    assert!(matches!(stated("moMoldShutOffSrf_c"), Operation::Patch(_)));
    assert!(matches!(stated("moSketchPattern_c"), Operation::Pattern(_)));
}

/// A combine and a deletion of bodies take the bodies that their objects name.
/// The identifiers and paths of bodies beside them stay as the native text of
/// each selection, and a loss names the feature.
#[test]
fn the_named_bodies_of_a_feature_keep_the_stored_ones_as_native_text() {
    use crate::carchive::reader::WalkedEntity;
    use crate::records::FeatureInputBodySelection;
    use crate::resolved_features::terminations::CombineSelection;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Target" id="42"/><Feature Name="Tool" id="43"/><Feature Name="Combine1" id="44"/><Feature Name="Delete1" id="45"/></Keywords>"#,
        &[
            ("moICE_c", "Target", 42),
            ("moICE_c", "Tool", 43),
            ("moCombineBodies_c", "Combine1", 44),
            ("moDeleteBody_c", "Delete1", 45),
        ],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = |name: &str| {
        let mut records = native.feature_histories[0].features.iter();
        records
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    let (combine, delete) = (record("Combine1"), record("Delete1"));
    let lane = &mut native.feature_input_lanes[0];
    let after = |name: &str| {
        let at = lane.names.iter().find(|held| held.value == name).unwrap();
        usize::try_from(at.offset).unwrap() + 1
    };
    let body = |producer| Some(WalkedEntity::Body(Some(vec![74, producer, 7, 0, 1])));
    let (first, second) = (after("Combine1"), after("Delete1"));
    let mut exact = ExactProfiles::default();
    exact.insert_entities(
        &lane.id,
        vec![(first, body(42)), (first + 1, body(43)), (second, body(43))],
    );
    lane.body_selections.push(FeatureInputBodySelection {
        id: "bodies".into(),
        parent: lane.id.clone(),
        ordinal: 0,
        offset: 0,
        object_name_ref: "name".into(),
        feature_ref: delete,
        local_body_ids: vec![3, 4],
        body_state_ids: Vec::new(),
        mode: None,
    });
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    objects.combines.insert(
        combine,
        CombineSelection {
            target: "body:1".into(),
            tools: "body:2".into(),
        },
    );
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let text = |native: &Option<cadmpeg_ir::design::selection::NativeSelections>| {
        native.as_ref().map(|native| native.to_vec())
    };
    let combine = timeline_feature(&timeline, "Combine1");
    let Operation::Combine(bodies) = &combine.definition.operation else {
        panic!("expected combine")
    };
    let target = bodies.target.as_ref().unwrap();
    assert!(matches!(&target.picks, Picks::Named(picks) if picks.as_slice().len() == 1));
    assert_eq!(text(&target.native), Some(vec!["body:1".to_owned()]));
    assert_eq!(text(&bodies.tools.native), Some(vec!["body:2".to_owned()]));
    let delete = timeline_feature(&timeline, "Delete1");
    let Operation::DeleteBodies(bodies) = &delete.definition.operation else {
        panic!("expected body deletion")
    };
    assert_eq!(
        text(&bodies.bodies.native),
        Some(vec!["sldprt:feature-input:local-body-ids:3,4".to_owned()])
    );
    for feature in [combine, delete] {
        let notes = typed.operations.iter().filter(|note| {
            note.code == crate::loss::SldprtLossCode::DesignBodySelectionAssumed.kind()
                && note.message.contains(feature.id.as_str())
        });
        assert_eq!(notes.count(), 1);
    }
}

/// A combine whose object names its target only leaves its tools unread, and
/// takes the stored path of its tools where the record has one.
#[test]
fn a_combine_that_names_no_tool_does_not_state_an_empty_tool_list() {
    use crate::carchive::reader::WalkedEntity;
    use crate::resolved_features::terminations::CombineSelection;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Target" id="42"/><Feature Name="Combine1" id="44"/></Keywords>"#,
        &[
            ("moICE_c", "Target", 42),
            ("moCombineBodies_c", "Combine1", 44),
        ],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Combine1");
    let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
    let mut exact = ExactProfiles::default();
    let target = WalkedEntity::Body(Some(vec![74, 42, 7, 0, 1]));
    exact.insert_entities(&lane.id, vec![(at, Some(target))]);
    let records = &native.feature_histories[0].features;
    let record = records.iter().find(|record| record.name == "Combine1");
    let record = &record.unwrap().id;
    for stored in [true, false] {
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        if stored {
            let selection = CombineSelection {
                target: "body:1".into(),
                tools: "body:2".into(),
            };
            objects.combines.insert(record.clone(), selection);
        }
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Combine1");
        let Operation::Combine(combine) = &feature.definition.operation else {
            panic!("expected combine")
        };
        let target = combine.target.as_ref().unwrap();
        assert!(matches!(&target.picks, Picks::Named(picks) if matches!(
            &picks.as_slice()[0].target,
            cadmpeg_ir::design::selection::PickTarget::Entity(_)
        )));
        if stored {
            assert!(
                matches!(&combine.tools.picks, Picks::Named(picks) if picks.as_slice().len() == 1)
            );
        } else {
            assert!(matches!(&combine.tools.picks, Picks::Unread));
            assert!(unread(feature, &typed).contains("the tool bodies of a combine"));
        }
    }
}

/// The wall type and the thickness of a thin revolve state its wall. The
/// second wall length stays a native option, which the loss names with or
/// without a wall.
#[test]
fn a_thin_revolve_states_its_wall_and_keeps_its_second_length() {
    use crate::design_v11::native_values;
    use crate::loss::SldprtLossCode;
    use cadmpeg_ir::design::options::{Thickness, WallSide};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Thin1" id="9"><Dimension Name="D1">360deg</Dimension><Dimension Name="D3">2mm</Dimension><Dimension Name="D4">3mm</Dimension></Feature></Keywords>"#,
        &[("moRevolutionThin_c", "Thin1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Thin1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    for wall in [Some(0), Some(1), Some(2), Some(3), None] {
        let mut exact = ExactProfiles::default();
        exact.insert_thin_walls(&lane.id, wall.map(|wall| (at, wall)).into_iter().collect());
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (mut timeline, entries, _) = typed_timeline_with(&ir, &native, None, objects);
        let mut losses = Vec::new();
        native_values::project(
            &mut timeline.features,
            &ir.design.parameters,
            &native.feature_histories,
            &native.feature_histories,
            &entries,
            &native_values::Stated {
                instances: std::collections::HashSet::new(),
                complete_instances: std::collections::HashSet::new(),
                rules: &[],
            },
            &mut losses,
        );
        let feature = timeline_feature(&timeline, "Thin1");
        let Operation::Revolve(revolve) = &feature.definition.operation else {
            panic!("expected revolve")
        };
        let form = match &revolve.output.body {
            Some(BodyForm::Thin(wall)) => Some(&wall.thickness),
            _ => None,
        };
        // The profile is unread, so an open profile gives the side.
        match (wall, form) {
            (
                Some(0 | 1),
                Some(Thickness::OneSide {
                    value: Some(_),
                    side,
                }),
            ) => {
                assert!(matches!(side, Some(WallSide::Native(_))));
            }
            (Some(2), Some(Thickness::Symmetric(_))) | (Some(3) | None, None) => {}
            (wall, form) => panic!("{wall:?}: {form:?}"),
        }
        let retained = SldprtLossCode::FeatureThinRevolveRetained.kind();
        let mut notes = losses.iter().filter(|note| note.code == retained);
        let note = notes.next().expect("the retained values");
        assert_eq!(
            note.message.contains("second wall length D4"),
            form.is_some()
        );
        assert!(notes.next().is_none());
    }
}

/// The end condition `6` of a revolution's object turns the profile to both
/// sides.
#[test]
fn a_revolve_takes_the_mid_plane_end_of_its_object() {
    use cadmpeg_ir::design::ops::shared::Span;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Turn1" id="9"><Dimension Name="D1">40deg</Dimension></Feature></Keywords>"#,
        &[("moRevolvRefSurf_c", "Turn1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Turn1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    for (ends, symmetric) in [
        (vec![(at, 6)], true),
        (vec![(at, 0)], false),
        (vec![(at, 6), (at + 1, 0)], false),
        (vec![], false),
    ] {
        let mut exact = ExactProfiles::default();
        exact.insert_turn_ends(&lane.id, ends);
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Turn1");
        let Operation::Revolve(revolve) = &feature.definition.operation else {
            panic!("expected revolve")
        };
        let turn = matches!(
            revolve.span,
            Some(Span::Symmetric {
                amount: Some(_),
                ..
            })
        );
        assert_eq!(turn, symmetric);
    }
}

/// The object of a body split lists its tools and the bodies that they cut. A
/// list that the walk read in part states neither, nor the pieces.
#[test]
fn a_body_split_names_its_tools_and_its_bodies() {
    use crate::carchive::reader::WalkedEntity;
    use crate::carchive::references::ReferenceList;
    use crate::loss::SldprtLossCode;
    use cadmpeg_ir::design::ops::body::{Kept, PieceForm, SplitMode, SplitTool};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="5"/><Feature Name="Boss1" id="7"/><Feature Name="Split1" id="9"/></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 5),
            ("moExtrusion_c", "Boss1", 7),
            ("moSplit_c", "Split1", 9),
        ],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Split1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let body = || Some(WalkedEntity::Body(Some(vec![0, 7, 1, 1])));
    let plane = || Some(WalkedEntity::Datum(5));
    for (tools, single, read) in [
        (Some(vec![plane()]), true, true),
        (Some(vec![plane(), body()]), false, true),
        (Some(vec![None]), false, false),
        (None, false, false),
    ] {
        let whole = tools.is_some();
        let lists = [tools, Some(vec![body()]), Some(vec![body()])];
        let lists = lists.into_iter().enumerate();
        let lists = lists.map(|(index, items)| ReferenceList {
            at: at + index,
            items,
        });
        let mut exact = ExactProfiles::default();
        exact.insert_reference_lists(&lane.id, lists.collect());
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Split1");
        let Operation::Split(split) = &feature.definition.operation else {
            panic!("expected split")
        };
        let SplitMode::ByTools {
            targets: Some(targets),
            tools,
            kept,
            ..
        } = &split.mode
        else {
            panic!("expected a split by tools")
        };
        assert_eq!(matches!(tools, SplitTool::Plane(_)), single);
        let named = |picks: &Picks<_>| matches!(picks, Picks::Named(_));
        assert_eq!(named(&targets.picks), whole);
        if let SplitTool::Geometry { tools, .. } = tools {
            assert_eq!(named(&tools.picks), read);
        }
        assert_eq!(
            matches!(
                kept,
                Some(Kept::All {
                    form: Some(PieceForm::Bodies)
                })
            ),
            whole
        );
        let code = SldprtLossCode::DesignSplitPiecesAssumed.kind();
        assert_eq!(typed.operations.iter().any(|note| note.code == code), whole);
    }
}

/// A mesh feature takes the mesh of the feature that its object names, as a
/// native pick within that feature, which is no unread operand. One that holds
/// a mesh of its own takes none.
#[test]
fn a_mesh_feature_takes_the_mesh_of_the_feature_that_it_names() {
    use crate::carchive::reader::MeshSource;
    use crate::loss::SldprtLossCode;
    use cadmpeg_ir::design::selection::{NativeOwner, PickTarget};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Mesh1" Type="Mesh" id="25"/><Feature Name="Sub1" Type="Sub-mesh" id="30"/><Feature Name="Sub2" Type="Sub-mesh" id="31"/></Keywords>"#,
        &[
            ("moMacroFeature_c", "Mesh1", 25),
            ("moMacroFeature_c", "Sub1", 30),
            ("moMacroFeature_c", "Sub2", 31),
        ],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut exact = ExactProfiles::default();
    let lane = &native.feature_input_lanes[0].id;
    exact.insert_mesh_sources(
        lane,
        vec![(25, MeshSource::Held), (30, MeshSource::Feature(25))],
    );
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let source = |name: &str| {
        let feature = timeline_feature(&timeline, name);
        let Operation::Mesh(mesh) = &feature.definition.operation else {
            panic!("expected mesh")
        };
        mesh.source.picks.clone()
    };
    let holder = &timeline_feature(&timeline, "Mesh1").id;
    assert!(matches!(source("Mesh1"), Picks::Named(picks) if picks.as_slice().is_empty()));
    assert!(matches!(source("Sub1"), Picks::Named(picks) if matches!(
        picks.as_slice(),
        [pick] if pick.native.is_some() && matches!(
            &pick.target,
            PickTarget::Native { within: Some(NativeOwner::Feature(owner)) } if owner == holder
        )
    )));
    assert!(matches!(source("Sub2"), Picks::Unread));
    let native = SldprtLossCode::DesignOperandNative.kind();
    assert!(typed.operations.iter().all(|note| note.code != native));
}

/// The operation of a combine whose record has the attribute text `stated`
/// and whose object ends with `word`.
fn combine_operation(stated: &str, word: Option<u32>) -> Option<BooleanOp> {
    let history =
        format!(r#"<Keywords Name="Part"><Feature Name="Combine1" id="9"{stated}/></Keywords>"#);
    let ir = part_with_history(history.as_bytes(), &[("moCombineBodies_c", "Combine1", 9)]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Combine1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    exact.insert_combine_words(&lane.id, word.map(|word| (at, word)).into_iter().collect());
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Combine1");
    let Operation::Combine(combine) = &feature.definition.operation else {
        panic!("expected combine")
    };
    combine.op.clone()
}

#[test]
fn the_closing_word_of_a_combine_states_its_operation() {
    assert_eq!(combine_operation("", Some(0)), Some(BooleanOp::Join));
    assert_eq!(combine_operation("", Some(1)), Some(BooleanOp::Cut));
    assert_eq!(combine_operation("", Some(2)), None);
    assert_eq!(combine_operation("", None), None);
}

#[test]
fn an_operation_attribute_goes_before_the_closing_word() {
    let stated = r#" Operation="Intersect""#;
    assert_eq!(
        combine_operation(stated, Some(1)),
        Some(BooleanOp::Intersect)
    );
}

/// The reversal flag of a surface extrude turns its direction, as that of a
/// boss does.
#[test]
fn a_surface_extrude_takes_the_end_and_the_reversal_of_its_end_spec() {
    use crate::resolved_features::extrusion_start::StartCondition;
    use crate::resolved_features::terminations::{EndSpec, Termination};
    use cadmpeg_ir::design::ops::shared::{Limit, Span};
    use cadmpeg_ir::design::ops::swept::ExtrudeDirection;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Surface1" id="9"/></Keywords>"#,
        &[("moExtruRefSurface_c", "Surface1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let spec = EndSpec {
        direction: None,
        outside: false,
        start: Some(StartCondition::ProfilePlane),
        termination: Some(Termination::ThroughAll),
        reversed: Some(true),
        travel: None,
        start_offset: None,
        start_face: None,
        start_entity: None,
        second: None,
    };
    let record = native.feature_histories[0].features[0].id.clone();
    objects.end_specs.insert(record, spec);
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Surface1");
    let Operation::Extrude(extrude) = &feature.definition.operation else {
        panic!("expected extrude")
    };
    assert!(matches!(&extrude.span, Some(Span::Between { end, .. }) if **end == Limit::ThroughAll));
    assert!(matches!(
        &extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true)),
        })
    ));
    assert!(!unread(feature, &typed).contains("the side of a reversed cut"));
}

/// A hole cuts the bodies that its scope names. The identifiers beside them
/// stay as native text, and give the bodies only where the scope names none.
#[test]
fn a_hole_cuts_the_bodies_that_its_scope_names() {
    use cadmpeg_ir::design::options::Targets;
    use cadmpeg_ir::design::selection::PickTarget;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Hole Name="Hole1" id="44"/></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("moHoleWzd_c", "Hole1", 44)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut records = native.feature_histories[0].features.iter();
    let record = &records.find(|record| record.name == "Hole1").unwrap().id;
    for named in [true, false] {
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.hole_bodies.insert(record.clone(), vec![102, 101]);
        if named {
            let bodies = vec![vec![74, 42, 7, 0, 1]];
            objects.hole_targets.insert(record.clone(), bodies);
        }
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let kept = crate::loss::SldprtLossCode::DesignHoleBodyIdentifiersNative.kind();
        let kept = typed.operations.iter().filter(|note| note.code == kept);
        assert_eq!(kept.count(), usize::from(named));
        let feature = timeline_feature(&timeline, "Hole1");
        let Operation::Hole(hole) = &feature.definition.operation else {
            panic!("expected hole")
        };
        let Some(Targets::Selected(bodies)) = &hole.targets else {
            panic!("the hole selects bodies")
        };
        let Picks::Named(picks) = &bodies.picks else {
            panic!("the bodies are named")
        };
        assert_eq!(picks.as_slice().len(), if named { 1 } else { 2 });
        let entity = matches!(picks.as_slice()[0].target, PickTarget::Entity(_));
        assert_eq!(entity, named);
        let ids = bodies.native.as_ref().map(|native| native.to_vec());
        let text = "sldprt:feature-input:local-body-ids:102,101".to_owned();
        assert_eq!(ids, named.then(|| vec![text]));
    }
}

/// A sweep of a circle takes its diameter from the dimension that holds it, and
/// a thin one its wall from its options. A sweep that names no guide curve
/// follows its path, by assumption where its section is a profile.
#[test]
fn the_options_of_a_sweep_state_its_wall_its_circle_and_its_law() {
    use crate::carchive::reader::{WalkedSweep, WalkedSweepCurve as Curve, WalkedSweepOptions};
    use crate::loss::SldprtLossCode;
    use crate::resolved_features::profiles::ExactProfiles;
    use cadmpeg_ir::design::ops::swept::{SectionShape, SweepOrientation, SweepSection};
    use cadmpeg_ir::design::options::{Thickness, WallSide};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Helix1" id="7"/><Feature Name="Sweep1" id="9"><Dimension Name="D1">1mm</Dimension><Dimension Name="D3">7mm</Dimension></Feature></Keywords>"#,
        &[("moHelix_c", "Helix1", 7), ("moSweep_c", "Sweep1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let law = "the orientation and the twist of a sweep";
    let free = "a dimension that no operand holds";
    let helix = || Curve::Class("moHelix_c".to_owned());
    for (options, curve, path, follows, assumed) in [
        (Some((Some(0.007), Some(1))), Curve::None, None, true, false),
        (Some((Some(0.006), None)), Curve::None, None, true, false),
        (Some((None, None)), Curve::None, None, true, true),
        (Some((None, None)), helix(), Some(7), true, true),
        (Some((None, None)), helix(), None, false, false),
        (Some((None, None)), Curve::Unread, None, false, false),
        (None, Curve::Unread, None, false, false),
    ] {
        let (diameter_m, thin) = options.unwrap_or_default();
        let mut exact = ExactProfiles::default();
        let sweep = WalkedSweep {
            chain: None,
            name: "Sweep1".to_owned(),
            section: None,
            path,
            options: options.map(|(diameter_m, thin)| WalkedSweepOptions { thin, diameter_m }),
            curve,
        };
        exact.insert_sweeps(&native.feature_input_lanes[0].id, vec![sweep]);
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Sweep1");
        let Operation::Sweep(sweep) = &feature.definition.operation else {
            panic!("expected sweep")
        };
        let along = matches!(
            sweep.controls.orientation,
            Some(SweepOrientation::FollowPath)
        );
        assert_eq!((along, sweep.controls.twist.is_some()), (follows, follows));
        let noted =
            |code: SldprtLossCode| typed.operations.iter().any(|note| note.code == code.kind());
        assert_eq!(noted(SldprtLossCode::DesignSweepLawAssumed), assumed);
        let unread = |clause: &str| {
            typed
                .operations
                .iter()
                .any(|note| note.message.contains(clause))
        };
        assert_eq!(unread(law), !follows);
        assert_eq!(unread("a thin wall were not read"), options.is_none());
        assert_eq!(unread(free), diameter_m != Some(0.007));
        let bound = matches!(
            &sweep.section,
            SweepSection::Generated {
                shape: SectionShape::Circle {
                    diameter: Some(Dimension::Parameter(_)),
                    ..
                },
                ..
            }
        );
        assert_eq!(bound, diameter_m == Some(0.007));
        let wall = matches!(&sweep.output.body, Some(BodyForm::Thin(wall)) if matches!(
            &wall.thickness,
            Thickness::OneSide { value: Some(Dimension::Parameter(_)), side: Some(WallSide::Inside) }
        ));
        assert_eq!(wall, thin.is_some());
    }
}

/// The object lists of a fillet tell its kind: three lists hold the sides of a
/// face fillet or a full round, and more lists hold edges and the faces whose
/// edges the fillet rounds.
#[test]
fn the_lists_of_a_fillet_state_its_edges_or_its_face_sets() {
    use crate::carchive::reader::{WalkedEntity, WalkedFaceHop, WalkedList};
    use crate::resolved_features::profiles::ExactProfiles;
    use cadmpeg_ir::design::ops::dressup::{FilletSet, RoundSide};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Feature Name="Fillet1" id="44"><Dimension Name="D1">2mm</Dimension></Feature></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("Fillet_c", "Fillet1", 44)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fillet1");
    let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
    let list = |side| vec![74, 42, 7, 0, side];
    let face = |side| Some(WalkedEntity::Face(list(side)));
    let edge = |side| Some(WalkedEntity::Edge(vec![list(side), list(side + 1)]));
    let read = |lists: Vec<Vec<Option<WalkedEntity>>>| {
        let mut exact = ExactProfiles::default();
        let lists = lists
            .into_iter()
            .map(|members| WalkedList { at, members })
            .collect();
        exact.insert_fillet_lists(&lane.id, lists);
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Fillet1");
        let Operation::Fillet(fillet) = &feature.definition.operation else {
            panic!("expected fillet")
        };
        fillet.sets[0].clone()
    };
    let named = |faces: &cadmpeg_ir::design::selection::SetSelection| match &faces.picks {
        Picks::Named(picks) => picks.as_slice().len(),
        _ => 0,
    };
    let FilletSet::Faces { first, second, .. } =
        read(vec![vec![face(1), face(2)], vec![face(3)], vec![]])
    else {
        panic!("a face fillet")
    };
    assert_eq!((named(&first.faces), named(&second.faces)), (2, 1));
    let FilletSet::Faces { first, .. } = read(vec![vec![face(1), None], vec![face(3)], vec![]])
    else {
        panic!("a face fillet")
    };
    assert_eq!(named(&first.faces), 0);
    let FilletSet::FullRound {
        center,
        first: RoundSide::Faces(first),
        second: RoundSide::Faces(second),
    } = read(vec![vec![face(1)], vec![face(2)], vec![face(3), face(4)]])
    else {
        panic!("a full round")
    };
    assert_eq!([&center, &first, &second].map(named), [1, 1, 2]);
    // An edge can stand by the identities of its faces or by one of its own; a face cannot.
    let hop = |class: &str| WalkedFaceHop {
        class: class.to_owned(),
        fid: 42,
        ts: 7,
        own: 1_u32.to_le_bytes().to_vec(),
        wraps: None,
    };
    let sides = ["moExtensionSurfIdRep_c", "moFromSktEntSurfIdRep_c"].map(hop);
    let beside = || Some(WalkedEntity::Beside(sides.to_vec()));
    let identity = |class| Some(WalkedEntity::Identity(Box::new(hop(class))));
    let own = || identity("moStartEdgeIdRep_c");
    let bare_face = || identity("moExtensionSurfIdRep_c");
    // A face stands for its edges, so it is the seed of a rule and no member of the edges.
    for (edges, faces, others, picked) in [
        (vec![edge(1)], vec![], vec![], Some((1, 0))),
        (vec![edge(1)], vec![face(5)], vec![], Some((1, 1))),
        (vec![], vec![face(5), face(6)], vec![], Some((0, 2))),
        (vec![edge(1)], vec![], vec![None], None),
        (vec![edge(1)], vec![None], vec![], None),
        (vec![edge(1), beside(), own()], vec![], vec![], Some((3, 0))),
        (vec![edge(1), bare_face()], vec![], vec![], None),
    ] {
        let lists = vec![edges, faces, others, vec![], vec![None]];
        let FilletSet::Edges { edges, .. } = read(lists) else {
            panic!("a fillet of edges")
        };
        let count = match &edges.picks {
            Picks::Named(picks) => Some((picks.as_slice().len(), 0)),
            Picks::Rule { terms, .. } => {
                let seeds = |rule| {
                    let of = terms.iter().filter(|term| term.rule == rule);
                    of.map(|term| term.seeds.as_slice().len()).sum::<usize>()
                };
                let of = SelectionRule::Of {
                    kind: NameKind::Edge,
                };
                Some((seeds(SelectionRule::Explicit), seeds(of)))
            }
            Picks::Unread => None,
        };
        assert_eq!(count, picked);
    }
}

/// The scan of a lane can read an edge of a fillet a second time without the
/// names of its faces. The list of the object then gives the edges.
#[test]
fn the_edge_list_of_a_fillet_goes_before_a_scan_with_an_unnamed_edge() {
    use crate::carchive::reader::{WalkedEntity, WalkedList};
    use crate::resolved_features::profiles::ExactProfiles;
    use cadmpeg_ir::design::ops::dressup::FilletSet;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Feature Name="Fillet1" id="44"><Dimension Name="D1">2mm</Dimension></Feature></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("Fillet_c", "Fillet1", 44)],
    );
    let list = |producer, side| vec![74, producer, 7, 0, side];
    let edge = |producer| vec![list(producer, 1), list(producer, 2)];
    for (second, listed) in [(99, true), (99, false), (42, true)] {
        let mut native = crate::test_support::native::sldprt_native(&ir);
        let record = native.feature_histories[0].features[1].id.clone();
        let names = native.feature_input_lanes[0].names.clone();
        let scanned = [(edge(42), None), (edge(second), None)];
        let mut lane = super::super::dressup::lane("0", &record, &scanned);
        lane.names = names;
        let name = lane.names.iter().find(|name| name.value == "Fillet1");
        let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
        let mut exact = ExactProfiles::default();
        let edges = vec![Some(WalkedEntity::Edge(edge(42)))];
        let lists = [edges, vec![], vec![], vec![], vec![None]].into_iter();
        let lists = lists.map(|members| WalkedList { at, members });
        exact.insert_fillet_lists(&lane.id, lists.filter(|_| listed).collect());
        native.feature_input_lanes = vec![lane];
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Fillet1");
        let Operation::Fillet(fillet) = &feature.definition.operation else {
            panic!("expected fillet")
        };
        let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
            panic!("a fillet of edges")
        };
        let Picks::Named(picks) = &edges.picks else {
            panic!("named edges")
        };
        let native = picks.as_slice().iter().filter(|pick| {
            matches!(
                pick.target,
                cadmpeg_ir::design::selection::PickTarget::Native { .. }
            )
        });
        assert_eq!(native.count(), usize::from(second == 99 && !listed));
    }
}

/// Each identifier of a hole scope is that of a body at one feature, from the
/// last one that changed it back to the one that made it. The identifiers of
/// one body name that body. A feature that states no Boolean leaves them as
/// they are.
#[test]
fn a_hole_scope_of_identifiers_names_the_body_that_they_run_back_to() {
    use cadmpeg_ir::design::names::TopoName;
    use cadmpeg_ir::design::options::Targets;
    use cadmpeg_ir::design::selection::PickTarget;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Feature Name="Cut" id="43"/><Hole Name="Hole1" id="44"/></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("moICE_c", "Cut", 43), ("moHoleWzd_c", "Hole1", 44)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let id = |name: &str| {
        let mut records = native.feature_histories[0].features.iter();
        records
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    for cuts in [true, false] {
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.hole_bodies.insert(id("Hole1"), vec![102, 101]);
        let makers = vec![id("Cut"), id("Boss")];
        objects.hole_makers.insert(id("Hole1"), makers);
        objects.operations.clear();
        if cuts {
            let cut = cadmpeg_ir::design::options::BooleanOp::Cut;
            objects.operations.insert(id("Cut"), cut);
        }
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let boss = &timeline_feature(&timeline, "Boss").id;
        let Operation::Hole(hole) = &timeline_feature(&timeline, "Hole1").definition.operation
        else {
            panic!("expected hole")
        };
        let Some(Targets::Selected(bodies)) = &hole.targets else {
            panic!("the hole selects bodies")
        };
        let Picks::Named(picks) = &bodies.picks else {
            panic!("the bodies are named")
        };
        assert_eq!(picks.as_slice().len(), if cuts { 1 } else { 2 });
        let named = matches!(&picks.as_slice()[0].target, PickTarget::Entity(
            TopoName::Generated { feature, .. }) if feature == boss);
        assert_eq!(named, cuts);
        assert_eq!(bodies.native.is_some(), cuts);
        let code = crate::loss::SldprtLossCode::DesignHoleBodyChainAssumed.kind();
        let assumed = typed.operations.iter().any(|note| note.code == code);
        assert_eq!(assumed, cuts);
    }
}

/// The last identifier is that of the feature that made the body, which no cut
/// did, whether its record or its object states the cut. Each feature stands once.
#[test]
fn a_hole_scope_that_runs_back_to_no_maker_keeps_its_identifiers() {
    use cadmpeg_ir::design::options::Targets;
    use cadmpeg_ir::design::selection::PickTarget;

    let stated = br#"<Keywords Name="Part"><Extrusion Name="Boss" id="42"/><Extrusion Name="Cut" id="43" Operation="Cut"/><Hole Name="Hole1" id="44"/></Keywords>"#;
    let silent = br#"<Keywords Name="Part"><Extrusion Name="Boss" id="42"/><Extrusion Name="Cut" id="43"/><Hole Name="Hole1" id="44"/></Keywords>"#;
    for (keywords, object) in [
        (&stated[..], None),
        (&silent[..], Some(BooleanOp::Cut)),
        (&silent[..], Some(BooleanOp::Intersect)),
    ] {
        let ir = part_with_history(
            keywords,
            &[
                ("moICE_c", "Boss", 42),
                ("moICE_c", "Cut", 43),
                ("moHoleWzd_c", "Hole1", 44),
            ],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let id = |name: &str| {
            let mut records = native.feature_histories[0].features.iter();
            let record = records.find(|record| record.name == name);
            record.unwrap().id.clone()
        };
        for (makers, named) in [
            (["Cut", "Boss"], true),
            (["Boss", "Cut"], false),
            (["Boss", "Boss"], false),
        ] {
            let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
            objects.operations.clear();
            objects
                .operations
                .extend(object.clone().map(|op| (id("Cut"), op)));
            objects.hole_bodies.insert(id("Hole1"), vec![102, 101]);
            objects
                .hole_makers
                .insert(id("Hole1"), makers.map(id).into());
            let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
            let Operation::Hole(hole) = &timeline_feature(&timeline, "Hole1").definition.operation
            else {
                panic!("expected hole")
            };
            let Some(Targets::Selected(bodies)) = &hole.targets else {
                panic!("the hole selects bodies")
            };
            let Picks::Named(picks) = &bodies.picks else {
                panic!("the bodies are named")
            };
            let entity = matches!(picks.as_slice()[0].target, PickTarget::Entity(_));
            assert_eq!(entity, named, "{makers:?} {object:?}");
        }
    }
}

/// A fillet that gives its edges radius objects of different dimensions has one
/// set for each dimension, and each set has the section of the fillet. An edge
/// without a radius object leaves one set.
#[test]
fn a_fillet_has_one_set_for_each_radius_dimension_of_its_edges() {
    use crate::carchive::reader::{WalkedEntity, WalkedList, WalkedRadius};
    use crate::resolved_features::profiles::ExactProfiles;
    use cadmpeg_ir::design::ops::dressup::{FilletProfile, FilletSet, FilletSize};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Feature Name="Fillet1" id="44"><Dimension Name="D1">2mm</Dimension><Dimension Name="D2">3mm</Dimension><Dimension Name="D3">&lt;MOD-RHO&gt;0.5</Dimension></Feature></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("Fillet_c", "Fillet1", 44)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fillet1");
    let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
    let list = |side| vec![74, 42, 7, 0, side];
    let edge = |side| Some(WalkedEntity::Edge(vec![list(side), list(side + 1)]));
    // A list between the faces and the radii that has a member leaves the edges unread.
    for (names, middle, sizes) in [
        (vec!["D1", "D2", "D1"], vec![], vec![2, 1]),
        (vec!["D1", "D2", "D1"], vec![edge(7)], vec![0]),
        (vec!["D1", "D1", "D1"], vec![], vec![3]),
        (vec!["D1", "D2"], vec![], vec![3]),
    ] {
        let mut exact = ExactProfiles::default();
        let radii = names.iter().zip(1..).map(|(name, side)| WalkedRadius {
            at,
            name: (*name).to_owned(),
            edge: edge(side),
        });
        exact.insert_edge_radii(&lane.id, radii.collect());
        let edges = (1..=3).map(edge).collect();
        let lists = [edges, vec![], middle, vec![], vec![None; names.len()]].into_iter();
        let lists = lists.map(|members| WalkedList { at, members });
        exact.insert_fillet_lists(&lane.id, lists.collect());
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Fillet1");
        let Operation::Fillet(fillet) = &feature.definition.operation else {
            panic!("expected fillet")
        };
        let counts = fillet.sets.iter().map(|set| match set {
            FilletSet::Edges { edges, section, .. } => {
                assert!(matches!(
                    section.size,
                    Some(FilletSize::Radius(Dimension::Parameter(_)))
                ));
                // The one conic ratio is that of each set.
                assert!(matches!(section.profile, Some(FilletProfile::Conic(_))));
                match &edges.picks {
                    Picks::Named(picks) => picks.as_slice().len(),
                    _ => 0,
                }
            }
            _ => panic!("a fillet of edges"),
        });
        assert_eq!(counts.collect::<Vec<_>>(), sizes);
    }
}

/// A solid loft after a body states in one word whether it merges its result.
/// Without a known word the operation is unread.
#[test]
fn the_merge_word_of_a_loft_states_its_operation() {
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss" id="42"/><Feature Name="Loft1" id="44"/></Keywords>"#,
        &[("moExtrusion_c", "Boss", 42), ("moBlend_c", "Loft1", 44)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    for (word, joins) in [
        (Some(0), Some(false)),
        (Some(1), Some(true)),
        (Some(2), Some(true)),
        (Some(3), None),
        (None, None),
    ] {
        let mut exact = ExactProfiles::default();
        let merges = word.map(|word| ("Loft1".to_owned(), word));
        exact.insert_loft_merges(&lane.id, merges.into_iter().collect());
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Loft1");
        let Operation::Loft(loft) = &feature.definition.operation else {
            panic!("expected a loft")
        };
        let stated = loft.output.boolean.as_ref().map(|boolean| match boolean {
            Boolean::NewBody => false,
            Boolean::Apply { op, .. } => {
                assert_eq!(*op, BooleanOp::Join);
                true
            }
        });
        assert_eq!(stated, joins, "{word:?}");
        let code = crate::loss::SldprtLossCode::DesignOperandUnread.kind();
        let notes = typed.operations.iter().filter(|note| note.code == code);
        let mut clauses = notes.flat_map(|note| note.message.split(';'));
        let unread = clauses.any(|clause| {
            clause.contains("how the result combines with the bodies")
                && clause.contains(feature.id.as_str())
        });
        assert_eq!(unread, joins.is_none(), "{word:?}");
    }
}

/// The scan of a lane can read an edge of a chamfer without its faces. The
/// lists of the object then give the edges, and the faces whose edges the
/// chamfer cuts.
#[test]
fn the_lists_of_a_chamfer_go_before_a_scan_with_an_unnamed_edge() {
    use crate::carchive::reader::{WalkedEntity, WalkedList};
    use crate::resolved_features::profiles::ExactProfiles;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Chamfer Name="Chamfer1" id="44"><Dimension Name="D1">2mm</Dimension></Chamfer></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("Chamfer_c", "Chamfer1", 44)],
    );
    let list = |producer, side| vec![74, producer, 7, 0, side];
    let edge = |producer| vec![list(producer, 1), list(producer, 2)];
    let walked = || Some(WalkedEntity::Edge(edge(42)));
    let face = || Some(WalkedEntity::Face(list(42, 5)));
    // The lists, whether the scan names each edge, and the picks by kind: named
    // edges, natives, and whether the selection is a rule.
    for (lists, scanned, picked) in [
        (vec![vec![walked()], vec![], vec![]], 99, (1, 0, false)),
        (vec![vec![], vec![face()], vec![]], 99, (0, 0, true)),
        (vec![vec![walked()], vec![face()], vec![]], 99, (0, 0, true)),
        (
            vec![vec![walked()], vec![], vec![face()]],
            99,
            (1, 1, false),
        ),
        (vec![vec![None], vec![], vec![]], 99, (1, 1, false)),
        (vec![vec![], vec![face()], vec![]], 41, (2, 0, false)),
    ] {
        let mut native = crate::test_support::native::sldprt_native(&ir);
        let record = native.feature_histories[0].features[1].id.clone();
        let names = native.feature_input_lanes[0].names.clone();
        // Feature 99 is not in the part. The other edge has another side.
        let second = match scanned {
            99 => edge(99),
            _ => vec![list(42, 3), list(42, 4)],
        };
        let scan = [(edge(42), None), (second, None)];
        let mut lane = super::super::dressup::lane("0", &record, &scan);
        lane.names = names;
        let name = lane.names.iter().find(|name| name.value == "Chamfer1");
        let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
        let mut exact = ExactProfiles::default();
        let lists = lists.into_iter().map(|members| WalkedList { at, members });
        exact.insert_fillet_lists(&lane.id, lists.collect());
        native.feature_input_lanes = vec![lane];
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Chamfer1");
        let Operation::Chamfer(chamfer) = &feature.definition.operation else {
            panic!("expected chamfer")
        };
        let read = match &chamfer.sets[0].edges.picks {
            Picks::Named(picks) => {
                let natives = picks.as_slice().iter().filter(|pick| {
                    matches!(
                        pick.target,
                        cadmpeg_ir::design::selection::PickTarget::Native { .. }
                    )
                });
                let natives = natives.count();
                (picks.as_slice().len() - natives, natives, false)
            }
            Picks::Rule { .. } => (0, 0, true),
            Picks::Unread => panic!("the edges are read"),
        };
        assert_eq!(read, picked);
    }
}

/// The reference face of a distance is that of an edge that the chamfer states.
/// Where the lists of the object give the edges, they give it too, and an edge
/// of a listed face gives none.
#[test]
fn the_reference_face_of_a_chamfer_comes_from_its_listed_edges() {
    use crate::carchive::reader::{WalkedChamfer, WalkedEntity, WalkedList};
    use crate::loss::SldprtLossCode;
    use crate::resolved_features::profiles::ExactProfiles;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Boss" id="42"/><Chamfer Name="Chamfer1" id="44"><Dimension Name="D1">2mm</Dimension><Dimension Name="D2">30deg</Dimension></Chamfer></Keywords>"#,
        &[("moICE_c", "Boss", 42), ("Chamfer_c", "Chamfer1", 44)],
    );
    let list = |side| vec![74, 42, 7, 0, side];
    let edge = vec![list(1), list(2)];
    let walked = Some(WalkedEntity::Edge(edge.clone()));
    let face = Some(WalkedEntity::Face(list(5)));
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Chamfer1");
    let at = usize::try_from(name.unwrap().offset).unwrap() + 1;
    for (lists, stated) in [
        (vec![vec![walked.clone()], vec![], vec![]], true),
        (vec![vec![walked], vec![face], vec![]], false),
        (vec![], false),
    ] {
        let mut exact = ExactProfiles::default();
        let lists = lists.into_iter().map(|members| WalkedList { at, members });
        exact.insert_fillet_lists(&lane.id, lists.collect());
        let chamfer = WalkedChamfer {
            name: "Chamfer1".to_owned(),
            selected: Vec::new(),
            edge: edge.clone(),
            reference: Some(1),
        };
        exact.insert_chamfers(&lane.id, vec![chamfer]);
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Chamfer1");
        let Operation::Chamfer(chamfer) = &feature.definition.operation else {
            panic!("expected chamfer")
        };
        let reference = chamfer.sets[0].reference.as_ref();
        let faces = reference.map(|reference| match &reference.picks {
            Picks::Named(picks) => picks.as_slice().len(),
            _ => 0,
        });
        assert_eq!(faces, stated.then_some(1));
        let code = SldprtLossCode::DesignOperandUnread.kind();
        let mut unread = typed.operations.iter().filter(|note| note.code == code);
        let clause = "the reference face and the flip of a chamfer";
        assert_eq!(unread.any(|note| note.message.contains(clause)), !stated);
    }
}
