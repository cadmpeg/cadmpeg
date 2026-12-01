// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::body::{SplitMode, TransformStep};
use cadmpeg_ir::design::ops::dressup::{
    ChamferSize, DraftAngle, FilletSet, FilletSize, OffsetResult,
};
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, Spacing, Span};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, ExtendLimit, PatchBounds};
use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape, HelixStart, SweepSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, Thickness};
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::Exactness;

use super::dressup::{dressed, named_natively, unread};
use super::{
    noted, objects, part_with_history, timeline_feature, typed_timeline, typed_timeline_with,
};
use crate::loss::SldprtLossCode;
use crate::resolved_features::sweeps::SweepOperands;
use crate::resolved_features::terminations::CombineSelection;

/// The operation that a record of `class` alone, with the dimensions
/// `dimensions`, states beside operands that the loss names.
fn bare(
    class: &str,
    dimensions: &[(&str, &str)],
    check: impl FnOnce(&Operation, &dyn Fn(&str) -> ParameterId),
) {
    dressed(
        ("Feature", class),
        dimensions,
        |_| Vec::new(),
        |feature, id, typed| {
            unread(feature, typed);
            check(&feature.definition.operation, id);
        },
    );
}

fn is_unread<O: MemberOrder>(selection: &Selection<O>) -> bool {
    matches!(selection.picks, Picks::Unread)
}

#[test]
fn a_shell_a_thicken_and_a_rib_state_their_one_length_as_thickness() {
    for class in ["moShell_c", "moThicken_c", "moRib_c"] {
        bare(class, &[("D1", "2mm")], |operation, id| {
            let thickness = match operation {
                Operation::Shell(shell) if is_unread(&shell.removed) => &shell.thickness,
                Operation::Thicken(thicken) if is_unread(&thicken.faces) => &thicken.thickness,
                Operation::Rib(rib) if is_unread(&rib.profile) => &rib.thickness,
                other => panic!("{class}: {other:?}"),
            };
            let expected = Thickness::OneSide {
                value: Some(Dimension::Parameter(id("D1"))),
                side: None,
            };
            assert_eq!(thickness, &Some(expected));
        });
    }
}

#[test]
fn a_draft_states_its_angle_and_a_dome_its_height() {
    bare("moDraft_c", &[("D1", "3°")], |operation, id| {
        let Operation::Draft(draft) = operation else {
            panic!("expected draft")
        };
        let angle = DraftAngle::One(Dimension::Parameter(id("D1")));
        assert_eq!(draft.sets[0].angle, Some(angle));
        assert_eq!((&draft.pull, &draft.neutral), (&None, &None));
    });
    bare("moDome_c", &[("D1", "3mm")], |operation, id| {
        let Operation::Dome(dome) = operation else {
            panic!("expected dome")
        };
        assert_eq!(dome.height, Some(Dimension::Parameter(id("D1"))));
        assert!(is_unread(&dome.faces));
    });
}

#[test]
fn the_surface_features_state_their_distances() {
    bare("moOffsetRefSurface_c", &[("D1", "0mm")], |operation, id| {
        let Operation::Offset(offset) = operation else {
            panic!("expected offset")
        };
        assert_eq!(
            offset.sets[0].distance,
            Some(Dimension::Parameter(id("D1")))
        );
        assert!(matches!(offset.result, OffsetResult::Copy(_)));
    });
    bare("moExtendRefSurface_c", &[("D1", "4mm")], |operation, id| {
        let Operation::Extend(extend) = operation else {
            panic!("expected extension")
        };
        let distance = ExtendLimit::Distance(Dimension::Parameter(id("D1")));
        assert_eq!(extend.limit, Some(distance));
    });
    let knit = ("Feature", "moSewRefSurface_c");
    dressed(
        knit,
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let operation = &feature.definition.operation;
            assert!(matches!(operation, Operation::Knit(knit) if is_unread(&knit.elements)));
            assert!(unread(feature, typed).contains("the merge, the solid and the tolerance"));
        },
    );
    bare("moFillRefSurface_c", &[], |operation, _| {
        let Operation::Patch(patch) = operation else {
            panic!("expected patch")
        };
        let PatchBounds::Loops { outer, .. } = &patch.bounds else {
            panic!("expected loops")
        };
        assert!(matches!(outer.as_slice(), [edge] if is_unread(&edge.curve)));
    });
}

#[test]
fn a_helix_states_its_pitch_and_turns_else_its_height() {
    let all = [("D3", "20mm"), ("D4", "2mm"), ("D5", "10"), ("D7", "90°")];
    for (dimensions, pitch) in [(&all[..], true), (&all[2..], false)] {
        bare("moHelix_c", dimensions, |operation, id| {
            let Operation::Curve(curve) = operation else {
                panic!("expected curve")
            };
            let CurveDefinition::Helix(helix) = &curve.definition else {
                panic!("expected helix")
            };
            let turns = Some(Dimension::Parameter(id("D5")));
            let expected = if pitch {
                HelixLaw::PitchTurns {
                    pitch: Some(Dimension::Parameter(id("D4"))),
                    turns,
                }
            } else {
                HelixLaw::HeightTurns {
                    height: None,
                    turns,
                }
            };
            assert_eq!(
                helix.shape,
                HelixShape::Helix {
                    law: Some(expected),
                    taper: None
                }
            );
            let start = HelixStart::Radius {
                radius: None,
                angle: Some(Dimension::Parameter(id("D7"))),
            };
            assert_eq!(helix.start, Some(start));
        });
    }
}

#[test]
fn a_body_feature_whose_lane_stores_nothing_states_unread_bodies() {
    bare("moCombineBodies_c", &[], |operation, _| {
        let Operation::Combine(combine) = operation else {
            panic!("expected combine")
        };
        assert_eq!((&combine.target, &combine.op), (&None, &None));
        assert!(is_unread(&combine.tools));
    });
    dressed(
        ("Feature", "moDeleteBody_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let Operation::DeleteBodies(delete) = &feature.definition.operation else {
                panic!("expected body deletion")
            };
            assert!(is_unread(&delete.bodies));
            assert_eq!(delete.retain, None);
            assert!(unread(feature, typed).contains("which bodies a body deletion keeps"));
        },
    );
    bare("moDelFace_c", &[], |operation, _| {
        assert!(matches!(operation, Operation::DeleteFaces(delete) if is_unread(&delete.faces)));
    });
    for class in ["moTrimRefSurface_c", "moSurfCut_c", "moPLine_c"] {
        bare(class, &[], |operation, _| {
            let Operation::Split(split) = operation else {
                panic!("{class}: expected split")
            };
            assert!(
                matches!(&split.mode, SplitMode::ByTools { method: None, .. }),
                "{class}"
            );
        });
    }
}

#[test]
fn a_face_move_by_an_angle_is_a_rotation_about_an_unread_axis() {
    let step = |dimensions: &[(&str, &str)], check: &dyn Fn(&TransformStep)| {
        bare("moMoveFace_c", dimensions, |operation, _| {
            let Operation::MoveFaces(moved) = operation else {
                panic!("expected face move")
            };
            check(&moved.transformation.steps[0]);
        });
    };
    step(&[("D1", "15°")], &|step| {
        let TransformStep::Rotate { angle, .. } = step else {
            panic!("expected rotation")
        };
        assert!(angle.is_some());
    });
    step(&[("D1", "3mm")], &|step| {
        assert!(matches!(step, TransformStep::Native(_)));
    });
}

#[test]
fn a_class_tells_a_cut_sweep_and_loft_from_a_sheet_and_a_first_body() {
    for (class, form, boolean) in [
        ("moSweepCut_c", BodyForm::Solid, Some(BooleanOp::Cut)),
        ("moBlendCut_c", BodyForm::Solid, Some(BooleanOp::Cut)),
        ("moSweep_c", BodyForm::Solid, None),
        ("moBlend_c", BodyForm::Solid, None),
        ("moSweepRefSurface_c", BodyForm::Sheet, None),
        ("moBlendRefSurface_c", BodyForm::Sheet, None),
        ("moExtruRefSurface_c", BodyForm::Sheet, None),
    ] {
        bare(class, &[], |operation, _| {
            let output = match operation {
                Operation::Sweep(sweep) => &sweep.output,
                Operation::Loft(loft) => &loft.output,
                Operation::Extrude(extrude) => &extrude.output,
                other => panic!("{class}: {other:?}"),
            };
            assert_eq!(output.body, Some(form.clone()), "{class}");
            match (&output.boolean, boolean) {
                (Some(Boolean::Apply { op, .. }), Some(expected)) => assert_eq!(*op, expected),
                (Some(Boolean::NewBody), None) => {}
                other => panic!("{class}: {other:?}"),
            }
        });
    }
}

/// A sweep of a generated circle joins the bodies before it. Where its lanes
/// state no merge, the join is an assumption that the loss names.
#[test]
fn a_sweep_of_a_generated_circle_joins_the_bodies_before_it() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss1" Type="BossExtrude" id="8"/><Feature Name="Sweep1" id="9"/></Keywords>"#,
        &[("moExtrusion_c", "Boss1", 8), ("moSweep_c", "Sweep1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut records = native.feature_histories[0].features.iter();
    let record = records.find(|record| record.name == "Sweep1").unwrap();
    for (radius, joined) in [(Some(4.0), false), (Some(4.0), true), (None, false)] {
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        let operands = SweepOperands {
            path: None,
            radius: radius.and_then(PositiveLength::new),
        };
        objects.sweeps.insert(record.id.clone(), operands);
        if joined {
            objects.joined_sweeps.insert(record.id.clone());
        }
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Sweep1");
        let Operation::Sweep(sweep) = &feature.definition.operation else {
            panic!("expected sweep")
        };
        assert_eq!(
            matches!(&sweep.output.boolean,
                Some(Boolean::Apply { op, .. }) if *op == BooleanOp::Join),
            radius.is_some()
        );
        let note = noted(&typed.operations, SldprtLossCode::FeatureSweepMergeAssumed);
        assert_eq!(note.is_some(), radius.is_some() && !joined);
        assert!(note.is_none_or(|note| note.message.contains(feature.id.as_str())));
        let boolean = "definition.operation.value.output.boolean";
        let inferred = typed.inferred.contains(&(feature.id.clone(), boolean));
        assert_eq!(inferred, note.is_some());
    }
}

#[test]
fn the_new_body_of_a_first_feature_is_inferred() {
    dressed(
        ("Feature", "moSweep_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let boolean = "definition.operation.value.output.boolean";
            assert!(typed.inferred.contains(&(feature.id.clone(), boolean)));
        },
    );
}

/// The decoder does not resolve the body paths of a combine, which the loss
/// names once.
#[test]
fn the_bodies_of_a_combine_are_named_natively() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Combine1" id="9"/></Keywords>"#,
        &[("moCombineBodies_c", "Combine1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let record = native.feature_histories[0].features[0].id.clone();
    let stored = CombineSelection {
        target: "body:1".into(),
        tools: "body:2".into(),
        operation: Some(BooleanOp::Join),
    };
    objects.combines.insert(record, stored);
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Combine1");
    let Operation::Combine(combine) = &feature.definition.operation else {
        panic!("expected combine")
    };
    assert!(matches!(&combine.tools.picks, Picks::Named(_)));
    assert_eq!(feature.unstated, None);
    assert_eq!(named_natively(feature, &typed), 1);
}

#[test]
fn a_thin_class_or_kind_states_no_form_of_its_result() {
    for (tag, kind, class) in [
        ("Extrusion", "BossExtrude", "moBossThin_c"),
        ("Extrusion", "CutExtrude", "moCutThin_c"),
        ("Extrusion", "Cut-Extrude-Thin", "moExtrusion_c"),
        ("Revolve", "Revolve", "moRevolutionThin_c"),
    ] {
        let history = format!(
            r#"<Keywords Name="Part"><{tag} Name="Thin1" Type="{kind}" id="9"/></Keywords>"#
        );
        let ir = part_with_history(history.as_bytes(), &[(class, "Thin1", 9)]);
        let native = crate::test_support::native::load_under(
            ir.native.namespace("sldprt").unwrap(),
            cadmpeg_core::decode::ResourceLimits::default(),
            ir.tolerances.linear,
        )
        .unwrap();
        let (timeline, _, typed) = typed_timeline(&ir, &native);
        let feature = timeline_feature(&timeline, "Thin1");
        let output = match &feature.definition.operation {
            Operation::Extrude(extrude) => &extrude.output,
            Operation::Revolve(revolve) => &revolve.output,
            other => panic!("{class}: {other:?}"),
        };
        assert_eq!(output.body, None, "{class}");
        assert!(unread(feature, &typed).contains("the wall of a thin feature"));
    }
}

#[test]
fn a_side_a_condition_and_a_direction_that_no_record_gives_are_unread() {
    for (class, operand) in [
        ("moOffsetRefSurface_c", "the side of a surface offset"),
        (
            "moFillRefSurface_c",
            "the conditions of a patch at its boundary",
        ),
        ("moPLine_c", "the direction of a split line"),
    ] {
        dressed(
            ("Feature", class),
            &[("D1", "2mm")],
            |_| Vec::new(),
            |feature, _, typed| assert!(unread(feature, typed).contains(operand), "{class}"),
        );
    }
}

/// A dimension whose text is an expression holds what its place says.
#[test]
fn an_expression_is_the_size_that_its_dimension_names() {
    let text = "&quot;D1@Other&quot; / 4";
    bare("Fillet_c", &[("D1", text)], |operation, id| {
        let Operation::Fillet(fillet) = operation else {
            panic!("expected fillet")
        };
        let radius = FilletSize::Radius(Dimension::Parameter(id("D1")));
        assert!(matches!(&fillet.sets[..],
            [FilletSet::Edges { section, .. }] if section.size == Some(radius)));
    });
    bare(
        "Chamfer_c",
        &[("D1", text), ("D2", "45°")],
        |operation, id| {
            let Operation::Chamfer(chamfer) = operation else {
                panic!("expected chamfer")
            };
            let size = ChamferSize::DistanceAngle {
                distance: Some(Dimension::Parameter(id("D1"))),
                angle: Some(Dimension::Parameter(id("D2"))),
            };
            assert_eq!(chamfer.sets[0].size, Some(size));
        },
    );
    bare(
        "moCirPattern_c",
        &[("D1", text), ("D3", "360°")],
        |operation, id| {
            let Operation::Pattern(pattern) = operation else {
                panic!("expected pattern")
            };
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("expected a circular layout")
            };
            let count = Some(Dimension::Parameter(id("D1")));
            assert_eq!(layout.angular.spacing, Spacing::Fit { count });
        },
    );
    bare(
        "moLPattern_c",
        &[("D1", text), ("D3", text)],
        |operation, id| {
            let Operation::Pattern(pattern) = operation else {
                panic!("expected pattern")
            };
            let PatternLayout::Linear(layout) = &pattern.layout else {
                panic!("expected a linear layout")
            };
            let spacing = Spacing::Pitch {
                count: Some(Dimension::Parameter(id("D1"))),
                pitch: Some(Dimension::Parameter(id("D3"))),
            };
            assert_eq!(layout.first.run.spacing, spacing);
        },
    );
    bare("moRevolution_c", &[("D1", text)], |operation, _| {
        let Operation::Revolve(revolve) = operation else {
            panic!("expected revolve")
        };
        assert_eq!(revolve.span, None);
    });
    bare("moExtrusion_c", &[("D1", text)], |operation, id| {
        let Operation::Extrude(extrude) = operation else {
            panic!("expected extrude")
        };
        assert!(matches!(&extrude.span, Some(Span::Between { end, .. })
            if **end == Limit::Amount(Dimension::Parameter(id("D1")))));
    });
}

#[test]
fn a_rib_takes_the_one_sketch_it_owns() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss1" id="5"/><Sketch Name="Sketch2" id="8"/><Feature Name="Rib1" id="9" DissectableChildren="8"><Dimension Name="D1">2mm</Dimension></Feature></Keywords>"#,
        &[
            ("moExtrusion_c", "Boss1", 5),
            ("moProfileFeature_c", "Sketch2", 8),
            ("moRib_c", "Rib1", 9),
        ],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let (timeline, _, _) = typed_timeline(&ir, &native);
    let Operation::Sketch(sketch) = &timeline_feature(&timeline, "Sketch2").definition.operation
    else {
        panic!("expected sketch")
    };
    let Operation::Rib(rib) = &timeline_feature(&timeline, "Rib1").definition.operation else {
        panic!("expected rib")
    };
    let Picks::Named(picks) = &rib.profile.picks else {
        panic!("expected a pick")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Sketch(sketch.clone())
    );
}

#[test]
fn a_sweep_with_no_stored_path_leaves_its_section_and_path_unread() {
    bare("moSweep_c", &[], |operation, _| {
        let Operation::Sweep(sweep) = operation else {
            panic!("expected sweep")
        };
        assert!(is_unread(&sweep.path));
        assert!(matches!(&sweep.section, SweepSection::Profile(profile) if is_unread(profile)));
    });
}

#[test]
fn a_size_of_the_wrong_kind_is_unread_and_binds_nothing() {
    dressed(
        ("Feature", "moShell_c"),
        &[("D1", "3°")],
        |_| Vec::new(),
        |feature, id, typed| {
            assert!(unread(feature, typed).contains("the thickness of a shell"));
            assert_ne!(
                typed.bound.get(&id("D1")),
                Some(&ValueKind::Quantity(Quantity::LENGTH))
            );
        },
    );
}

/// The line along the axis of each `Revolve` of the part, which its record
/// does not name.
#[test]
fn a_line_that_no_record_names_is_inferred() {
    let part = crate::test_support::nist::ftc_06();
    let exactness = part.source_fidelity().annotations.exactness();
    for name in ["Revolve1", "Revolve2"] {
        let feature = super::feature_named(part.ir(), name);
        let Operation::Revolve(revolve) = &feature.definition.operation else {
            panic!("{name} is no revolve");
        };
        assert_eq!(revolve.axis.as_ref().unwrap().inputs.len(), 1);
        assert_eq!(
            exactness[feature.id.as_str()]
                .fields()
                .get("definition.operation.value.axis.inputs"),
            Some(&Exactness::Inferred)
        );
    }
}
