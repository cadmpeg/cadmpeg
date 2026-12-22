// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::body::{ScaleFactors, SplitMode, SplitTool, TransformStep};
use cadmpeg_ir::design::ops::dressup::{
    ChamferSize, DraftAngle, FilletSet, FilletSize, OffsetResult,
};
use cadmpeg_ir::design::ops::shared::{Limit, Locus, PatternLayout, Spacing, Span};
use cadmpeg_ir::design::ops::surface::{CurveDefinition, ExtendLimit, PatchBounds};
use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape, HelixStart, SweepSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, Solidify, Thickness};
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, PrincipalEntity, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::Exactness;

use super::dressup::{dressed, named_natively, unread};
use super::{
    noted, objects, part_with_history, timeline_feature, typed_timeline, typed_timeline_with,
};
use crate::loss::SldprtLossCode;
use crate::resolved_features::lofts::LoftOperands;
use crate::resolved_features::sweeps::SweepOperands;
use crate::resolved_features::terminations::CombineSelection;

mod class_operations;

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
fn a_planar_surface_is_the_plane_through_its_boundary_as_a_new_sheet() {
    dressed(
        ("Feature", "moPlanarSurface_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let Operation::Patch(patch) = &feature.definition.operation else {
                panic!("expected patch")
            };
            assert_eq!(patch.planar, Some(Dimension::Literal(true)));
            assert_eq!(patch.output.solid, Some(Solidify::Sheet));
            assert_eq!(patch.output.boolean, Some(Boolean::NewBody));
            let PatchBounds::Loops { outer, inner } = &patch.bounds else {
                panic!("expected loops")
            };
            assert!(
                matches!(outer.as_slice(), [edge] if is_unread(&edge.curve) && edge.condition.is_none())
            );
            assert!(inner.is_empty());
            assert!(unread(feature, typed).contains("the boundary of a planar surface"));
        },
    );
}

#[test]
fn a_body_split_cuts_bodies_whose_operands_stay_unread() {
    dressed(
        ("Feature", "moSplit_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let Operation::Split(split) = &feature.definition.operation else {
                panic!("expected split")
            };
            let SplitMode::ByTools {
                targets: Some(targets),
                tools:
                    SplitTool::Geometry {
                        tools,
                        extend: None,
                    },
                method: None,
                kept: None,
            } = &split.mode
            else {
                panic!("expected a split by tools")
            };
            assert!(is_unread(targets) && is_unread(tools));
            let message = unread(feature, typed);
            for operand in [
                "the pieces of a body split",
                "the bodies of a body split",
                "the tools of a body split",
            ] {
                assert!(message.contains(operand), "{operand}");
            }
        },
    );
}

#[test]
fn an_intersect_is_a_boundary_fill_whose_operands_stay_unread() {
    dressed(
        ("Feature", "moSculpt_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let Operation::BoundaryFill(fill) = &feature.definition.operation else {
                panic!("expected a boundary fill")
            };
            assert!(is_unread(&fill.tools));
            assert!(matches!(fill.cells.as_slice(), [cells] if is_unread(cells)));
            assert!(fill.tools_after.is_none() && fill.boolean.is_none());
            let message = unread(feature, typed);
            for operand in [
                "the tools of an intersect",
                "the cells an intersect keeps",
                "the merge and the consumed surfaces of an intersect",
            ] {
                assert!(message.contains(operand), "{operand}");
            }
        },
    );
}

#[test]
fn surface_offset_keeps_its_stored_face_path() {
    use crate::records::{
        FeatureInputComponentPathEntry, FeatureInputSurfaceSelection,
        FeatureInputSurfaceSelectionKind,
    };
    use crate::test_support::hops::EdgeLane;
    use cadmpeg_ir::design::names::NativeNameValue;

    dressed(
        ("Feature", "moOffsetRefSurface_c"),
        &[("D1", "2mm")],
        |record| {
            let mut lane = EdgeLane::new().lane();
            lane.surface_selections.push(FeatureInputSurfaceSelection {
                id: "face".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 12,
                selector: 0,
                kind: FeatureInputSurfaceSelectionKind::Component,
                object_name_ref: "name".into(),
                feature_ref: record.into(),
                producer_feature_refs: Vec::new(),
                terminal_feature_ref: None,
                components: vec![FeatureInputComponentPathEntry {
                    instance: Some(1),
                    type_signature: [0; 12].into(),
                    local_id: Some(7),
                }],
            });
            vec![lane]
        },
        |feature, _, _| {
            let Operation::Offset(offset) = &feature.definition.operation else {
                panic!("offset")
            };
            let Picks::Named(picks) = &offset.sets[0].faces.picks else {
                panic!("face")
            };
            let [pick] = picks.as_slice() else {
                panic!("one face")
            };
            assert!(
                matches!(&pick.native.as_ref().unwrap().value, NativeNameValue::Text(path) if path.as_str().ends_with(":7"))
            );
        },
    );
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
fn a_fitted_helix_states_its_axis_radius_and_advance() {
    use cadmpeg_ir::design::ops::shared::RadialDimension;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, NonZeroLength};

    let ir = part_with_history(
        br#"<Keywords><Feature Name="Coil" id="9"><Dimension Name="D3">20mm</Dimension><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">10</Dimension><Dimension Name="D7">90deg</Dimension></Feature></Keywords>"#,
        &[("moHelix_c", "Coil", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.name == "Coil")
        .unwrap();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.helix_fits.insert(
        record.id.clone(),
        crate::resolved_features::helix::Fit {
            origin: Point3::new(1.0, 2.0, 3.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            first: Point3::new(5.0, 2.0, 3.0),
            radius: PositiveLength::new(4.0).unwrap(),
            pitch: NonZeroLength::new(-2.5).unwrap(),
            start_angle: Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            clockwise: true,
            taper: None,
        },
    );
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Coil");
    let Operation::Curve(curve) = &feature.definition.operation else {
        panic!("curve")
    };
    let CurveDefinition::Helix(helix) = &curve.definition else {
        panic!("helix")
    };
    assert!(matches!(
        &helix.hand,
        Some(Dimension::Literal(cadmpeg_ir::design::options::Hand::Left))
    ));
    let frame = helix.placement.resolved.as_ref().expect("fitted frame");
    assert_eq!(frame.origin.get(), Point3::new(1.0, 2.0, 3.0));
    assert_eq!(Vector3::from(frame.z_axis), Vector3::new(0.0, 0.0, -1.0));
    assert!(
        matches!(&helix.start, Some(HelixStart::Radius { radius: Some(RadialDimension::Radius(Dimension::Literal(radius))), .. }) if radius.get() == 4.0)
    );
    assert!(
        matches!(&helix.shape, HelixShape::Helix { law: Some(HelixLaw::PitchTurns { pitch: Some(Dimension::Parameter(pitch)), .. }), .. } if typed.bound.iter().any(|(id, _)| id == pitch))
    );
    assert!(typed
        .inferred
        .iter()
        .any(|(id, path)| id == &feature.id && path.ends_with("placement.resolved")));
    assert_eq!(record.parameters.get("D4").map(String::as_str), Some("2mm"));
}

#[test]
fn a_fitted_helix_without_d4_keeps_its_height_and_turns() {
    use cadmpeg_ir::design::ops::shared::RadialDimension;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, NonZeroLength};

    let ir = part_with_history(
        br#"<Keywords><Feature Name="Coil" id="9"><Dimension Name="D3">20mm</Dimension><Dimension Name="Lead">2mm</Dimension><Dimension Name="D5">10</Dimension><Dimension Name="D7">90deg</Dimension></Feature></Keywords>"#,
        &[("moHelix_c", "Coil", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.name == "Coil")
        .unwrap();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.helix_fits.insert(
        record.id.clone(),
        crate::resolved_features::helix::Fit {
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            first: Point3::new(4.0, 0.0, 0.0),
            radius: PositiveLength::new(4.0).unwrap(),
            pitch: NonZeroLength::new(2.0).unwrap(),
            start_angle: Angle::new(0.0).unwrap(),
            clockwise: false,
            taper: None,
        },
    );
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Coil");
    let Operation::Curve(curve) = &feature.definition.operation else {
        panic!("curve")
    };
    let CurveDefinition::Helix(helix) = &curve.definition else {
        panic!("helix")
    };
    assert!(
        matches!(&helix.shape, HelixShape::Helix { law: Some(HelixLaw::HeightTurns { height: Some(Dimension::Parameter(height)), turns: Some(Dimension::Parameter(_)) }), .. } if typed.bound.iter().any(|(id, _)| id == height))
    );
    assert!(
        matches!(&helix.start, Some(HelixStart::Radius { radius: Some(RadialDimension::Radius(Dimension::Literal(radius))), .. }) if radius.get() == 4.0)
    );
    assert!(matches!(
        &helix.hand,
        Some(Dimension::Literal(cadmpeg_ir::design::options::Hand::Right))
    ));
    assert!(unread(feature, &typed).contains("a renamed dimension of a helix"));
}

#[test]
fn a_helix_copy_dimension_is_not_a_renamed_pitch() {
    dressed(
        ("Feature", "moHelix_c"),
        &[("D3", "20mm"), ("D5", "10"), ("D7", "90°"), ("D3_1", "2mm")],
        |_| Vec::new(),
        |feature, id, typed| {
            let message = unread(feature, typed);
            assert!(
                !message.contains("a renamed dimension of a helix"),
                "{message}"
            );
            let Operation::Curve(curve) = &feature.definition.operation else {
                panic!("expected curve")
            };
            let CurveDefinition::Helix(helix) = &curve.definition else {
                panic!("expected helix")
            };
            assert!(matches!(
                &helix.shape,
                HelixShape::Helix {
                    law: Some(HelixLaw::HeightTurns {
                        height: Some(Dimension::Parameter(height)),
                        turns: Some(Dimension::Parameter(turns)),
                    }),
                    ..
                } if height == &id("D3") && turns == &id("D5")
            ));
        },
    );
}

#[test]
fn a_fitted_conical_helix_states_its_taper_along_the_advance() {
    use cadmpeg_ir::design::ops::swept::HelixTaper;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, NonZeroLength};

    for taper in [Some(0.25), Some(-0.25), None] {
        let dimension = if taper.is_some() {
            r#"<Dimension Name="D6">14.3239deg</Dimension>"#
        } else {
            ""
        };
        let ir = part_with_history(
            format!(
                r#"<Keywords><Feature Name="Coil" id="9"><Dimension Name="D3">20mm</Dimension><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">10</Dimension>{dimension}<Dimension Name="D7">90deg</Dimension></Feature></Keywords>"#
            )
            .as_bytes(),
            &[("moHelix_c", "Coil", 9)],
        );
        let native = crate::test_support::native::load_under(
            ir.native.namespace("sldprt").unwrap(),
            cadmpeg_core::decode::ResourceLimits::default(),
            ir.tolerances.linear,
        )
        .unwrap();
        let record = native.feature_histories[0]
            .features
            .iter()
            .find(|feature| feature.name == "Coil")
            .unwrap();
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.helix_fits.insert(
            record.id.clone(),
            crate::resolved_features::helix::Fit {
                origin: Point3::new(1.0, 2.0, 3.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
                first: Point3::new(5.0, 2.0, 3.0),
                radius: PositiveLength::new(4.0).unwrap(),
                pitch: NonZeroLength::new(2.0).unwrap(),
                start_angle: Angle::new(0.0).unwrap(),
                clockwise: false,
                taper: taper.map(|value| Angle::new(value).unwrap()),
            },
        );
        let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Coil");
        let Operation::Curve(curve) = &feature.definition.operation else {
            panic!("curve")
        };
        let CurveDefinition::Helix(helix) = &curve.definition else {
            panic!("helix")
        };
        let HelixShape::Helix { taper: stated, .. } = &helix.shape else {
            panic!("helix shape")
        };
        let inferred = typed
            .inferred
            .iter()
            .any(|(id, path)| id == &feature.id && path.ends_with("shape.value.taper"));
        match taper {
            Some(value) if value > 0.0 => assert!(
                matches!(stated, Some(HelixTaper::Angle(Dimension::Parameter(id))) if typed.bound.iter().any(|(bound, _)| bound == id)),
                "{stated:?}"
            ),
            Some(_) => assert!(
                matches!(stated, Some(HelixTaper::Angle(Dimension::Negated(id))) if typed.bound.iter().any(|(bound, _)| bound == id)),
                "{stated:?}"
            ),
            None => assert!(stated.is_none()),
        }
        assert_eq!(inferred, taper.is_some());
    }
}

#[test]
fn a_body_feature_whose_lane_stores_nothing_states_unread_bodies() {
    bare("moCombineBodies_c", &[], |operation, _| {
        let Operation::Combine(combine) = operation else {
            panic!("expected combine")
        };
        assert!(combine.target.as_ref().is_some_and(is_unread));
        assert_eq!(combine.op, None);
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
fn a_body_deletion_states_its_selected_bodies_and_retention() {
    use crate::records::{BodyRetention, FeatureInputBodySelection};
    use crate::test_support::hops::EdgeLane;
    use cadmpeg_ir::design::ops::body::Retention;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    for duplicate in [false, true] {
        dressed(
            ("Feature", "moDeleteBody_c"),
            &[],
            |record| {
                let mut lane = EdgeLane::new().lane();
                lane.body_selections.push(FeatureInputBodySelection {
                    id: "bodies".into(),
                    parent: "lane".into(),
                    ordinal: 0,
                    offset: 0,
                    object_name_ref: "name".into(),
                    feature_ref: record.into(),
                    local_body_ids: if duplicate { vec![3, 3] } else { vec![3, 4] },
                    body_state_ids: Vec::new(),
                    mode: Some(BodyRetention::KeepSelected),
                });
                vec![lane]
            },
            |feature, _, _| {
                let Operation::DeleteBodies(delete) = &feature.definition.operation else {
                    panic!("expected body deletion")
                };
                assert_eq!(delete.retain, Some(Retention::KeepSelected));
                if duplicate {
                    assert!(matches!(&delete.bodies.picks, Picks::Unread));
                } else {
                    let Picks::Named(picks) = &delete.bodies.picks else {
                        panic!("bodies")
                    };
                    assert_eq!(picks.as_slice().len(), 2);
                    assert!(picks
                        .as_slice()
                        .iter()
                        .all(|pick| matches!(&pick.target, PickTarget::Native { .. })
                            && pick.native.is_some()));
                }
            },
        );
    }
}

#[test]
fn draft_faces_keep_their_native_paths_without_duplicate_picks() {
    use crate::records::FeatureInputComponentPathEntry;
    use crate::resolved_features::drafts::{DraftAnchor, DraftOperands};
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::units::UnitVector3;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Draft1" id="9"/></Keywords>"#,
        &[("moDraft_c", "Draft1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = &native.feature_histories[0].features[0];
    let path = |local_id| {
        vec![FeatureInputComponentPathEntry {
            instance: None,
            type_signature: [0; 12].into(),
            local_id: Some(local_id),
        }]
    };
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.drafts.insert(
        record.id.clone(),
        DraftOperands {
            anchor: Some(DraftAnchor::NeutralPlane(path(4))),
            faces: vec![path(7), path(7), path(9)],
            pull_direction: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            roles_assumed: true,
        },
    );
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let note = noted(
        &typed.operations,
        SldprtLossCode::FeatureDraftAddressedRolesAssumed,
    )
    .expect("addressed roles are assumed");
    assert!(note
        .message
        .contains(timeline_feature(&timeline, "Draft1").id.as_str()));
    let Operation::Draft(draft) = &timeline_feature(&timeline, "Draft1").definition.operation
    else {
        panic!("draft")
    };
    let Picks::Named(picks) = &draft.sets[0].faces.as_ref().unwrap().picks else {
        panic!("faces")
    };
    let paths = picks
        .as_slice()
        .iter()
        .map(|pick| match &pick.native.as_ref().unwrap().value {
            NativeNameValue::Text(path) => path.as_str(),
            _ => panic!("native path"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            "sldprt:feature-input:surface-component-ids:7",
            "sldprt:feature-input:surface-component-ids:9"
        ]
    );
}

#[test]
fn surface_cut_uses_the_target_and_tool_in_stored_order() {
    use crate::records::{
        FeatureInputComponentPathEntry, FeatureInputSurfaceSelection,
        FeatureInputSurfaceSelectionKind,
    };
    use crate::test_support::hops::EdgeLane;
    use cadmpeg_ir::design::selection::NativeOwner;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Target" id="10"/><Feature Name="Tool" id="20"/><Feature Name="Cut" id="30"/></Keywords>"#,
        &[("moExtrusion_c", "Target", 10), ("moExtrusion_c", "Tool", 20), ("moSurfCut_c", "Cut", 30)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = |name: &str| {
        native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    let (target, tool, cut) = (record("Target"), record("Tool"), record("Cut"));
    let mut lane = EdgeLane::new().lane();
    lane.surface_selections = [(target, vec![0, 3, 2]), (tool, vec![0, 7])]
        .into_iter()
        .zip(0_u32..)
        .map(|((owner, path), ordinal)| FeatureInputSurfaceSelection {
            id: format!("selection:{ordinal}"),
            parent: "lane".into(),
            ordinal,
            offset: u64::from(ordinal),
            selector: if ordinal == 0 { 7 } else { 1 },
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: cut.clone(),
            producer_feature_refs: vec![owner.clone()],
            terminal_feature_ref: Some(owner),
            components: path
                .into_iter()
                .map(|local| FeatureInputComponentPathEntry {
                    instance: Some(1),
                    type_signature: [0; 12].into(),
                    local_id: Some(local),
                })
                .collect(),
        })
        .collect();
    native.feature_input_lanes = vec![lane];
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let cut = timeline_feature(&timeline, "Cut");
    let Operation::Split(split) = &cut.definition.operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        targets: Some(targets),
        tools: SplitTool::Geometry { tools, .. },
        ..
    } = &split.mode
    else {
        panic!("cut operands")
    };
    for (selection, name, suffix) in [(targets, "Target", ":0,3,2"), (tools, "Tool", ":0,7")] {
        let Picks::Named(picks) = &selection.picks else {
            panic!("named operand")
        };
        let [pick] = picks.as_slice() else {
            panic!("one operand")
        };
        let owner = &timeline_feature(&timeline, name).id;
        assert_eq!(
            pick.target,
            PickTarget::Native {
                within: Some(NativeOwner::Feature(owner.clone()))
            }
        );
        assert!(
            matches!(&pick.native.as_ref().unwrap().value, cadmpeg_ir::design::names::NativeNameValue::Text(path) if path.as_str().ends_with(suffix))
        );
        assert!(typed.named.contains(&(owner.clone(), cut.id.clone())));
    }
}

#[test]
fn split_line_keeps_targets_from_distinct_producers() {
    use crate::records::{
        FeatureInputComponentPathEntry, FeatureInputSurfaceSelection,
        FeatureInputSurfaceSelectionKind,
    };
    use crate::test_support::hops::EdgeLane;
    use cadmpeg_ir::design::selection::NativeOwner;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="First" id="10"/><Feature Name="Second" id="20"/><Feature Name="Split" id="30"/></Keywords>"#,
        &[("moExtrusion_c", "First", 10), ("moExtrusion_c", "Second", 20), ("moPLine_c", "Split", 30)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = |name: &str| {
        native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    let (first, second, split) = (record("First"), record("Second"), record("Split"));
    let mut lane = EdgeLane::new().lane();
    lane.surface_selections = [(first, 7), (second, 9)]
        .into_iter()
        .zip(0_u32..)
        .map(|((owner, local), ordinal)| FeatureInputSurfaceSelection {
            id: format!("face:{ordinal}"),
            parent: "lane".into(),
            ordinal,
            offset: u64::from(ordinal),
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: split.clone(),
            producer_feature_refs: vec![owner.clone()],
            terminal_feature_ref: Some(owner),
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local),
            }],
        })
        .collect();
    native.feature_input_lanes = vec![lane];
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Split");
    let Operation::Split(split) = &feature.definition.operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        targets: Some(targets),
        ..
    } = &split.mode
    else {
        panic!("targets")
    };
    let Picks::Named(picks) = &targets.picks else {
        panic!("named faces")
    };
    assert_eq!(picks.as_slice().len(), 2);
    for (name, suffix) in [("First", ":7"), ("Second", ":9")] {
        let producer = &timeline_feature(&timeline, name).id;
        assert!(picks.as_slice().iter().any(|pick| pick.target == PickTarget::Native { within: Some(NativeOwner::Feature(producer.clone())) }
            && matches!(&pick.native.as_ref().unwrap().value, cadmpeg_ir::design::names::NativeNameValue::Text(path) if path.as_str().ends_with(suffix))));
        assert!(typed
            .named
            .contains(&(producer.clone(), feature.id.clone())));
    }
}

#[test]
fn native_surface_paths_order_their_named_producers_before_the_consumer() {
    use crate::records::{
        FeatureInputComponentPathEntry, FeatureInputSurfaceSelection,
        FeatureInputSurfaceSelectionKind,
    };
    use crate::test_support::hops::EdgeLane;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane" id="30"/><Feature Name="First" id="10"/><Feature Name="Second" id="20"/></Keywords>"#,
        &[("moPlanarSurface_c", "Plane", 30), ("moExtrusion_c", "First", 10), ("moExtrusion_c", "Second", 20)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = |name: &str| {
        native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    let (plane, first, second) = (record("Plane"), record("First"), record("Second"));
    let mut lane = EdgeLane::new().lane();
    lane.surface_selections = [first.clone(), second.clone()]
        .into_iter()
        .zip(0_u32..)
        .map(|(owner, ordinal)| FeatureInputSurfaceSelection {
            id: format!("face:{ordinal}"),
            parent: "lane".into(),
            ordinal,
            offset: u64::from(ordinal),
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: plane.clone(),
            producer_feature_refs: vec![owner.clone()],
            terminal_feature_ref: Some(owner),
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(ordinal + 1),
            }],
        })
        .collect();
    native.feature_input_lanes = vec![lane];
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Plane");
    assert!(matches!(
        &feature.definition.operation,
        Operation::Patch(patch) if patch.planar == Some(Dimension::Literal(true))
    ));
    assert_eq!(
        feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(plane.as_str())
    );
    for name in ["First", "Second"] {
        let producer = &timeline_feature(&timeline, name).id;
        assert!(typed
            .named
            .contains(&(producer.clone(), feature.id.clone())));
    }
    assert_eq!(
        native.feature_input_lanes[0].surface_selections[0].producer_feature_refs,
        [first]
    );
    assert_eq!(
        native.feature_input_lanes[0].surface_selections[1].producer_feature_refs,
        [second]
    );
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
/// names once, and its compact object states no Boolean operation.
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
    };
    objects.combines.insert(record, stored);
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Combine1");
    let Operation::Combine(combine) = &feature.definition.operation else {
        panic!("expected combine")
    };
    assert!(matches!(&combine.tools.picks, Picks::Named(_)));
    assert_eq!(combine.op, None);
    assert_eq!(
        feature.unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(named_natively(feature, &typed), 1);
}

#[test]
fn combine_body_paths_keep_their_producers_and_local_identifiers() {
    use cadmpeg_ir::design::names::{NameKind, NativeNameValue, TopoName};
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Target" id="42"/><Feature Name="Tool" id="43"/><Feature Name="Combine1" id="44"/></Keywords>"#,
        &[("moICE_c", "Target", 42), ("moICE_c", "Tool", 43), ("moCombineBodies_c", "Combine1", 44)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut payload = vec![0; 200];
    for (marker, source, local) in [(12usize, 42u32, 6u32), (112, 43, 7)] {
        payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 3, 0, 0]);
        payload[marker..marker + 16]
            .copy_from_slice(&crate::resolved_features::selections::COMPACT_EDGE_VECTOR_MARKER);
        let entry = marker + 18;
        payload[entry..entry + 4].copy_from_slice(&[0x32, 0x80, 0, 0]);
        payload[entry + 4..entry + 16].fill(1);
        payload[entry + 8..entry + 12].copy_from_slice(&source.to_le_bytes());
        payload[entry + 16..entry + 20].copy_from_slice(&local.to_le_bytes());
    }
    let lane = crate::records::FeatureInputLane {
        id: "lane#7".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    native.feature_input_lanes.push(lane);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let record = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.name == "Combine1")
        .unwrap()
        .id
        .clone();
    objects.combines.insert(
        record,
        CombineSelection {
            target: "sldprt:feature-input:body-path:7:12".into(),
            tools: "sldprt:feature-input:body-path:7:112".into(),
        },
    );
    let (timeline, _, _) = typed_timeline_with(&ir, &native, None, objects);
    let target = timeline_feature(&timeline, "Target");
    let tool = timeline_feature(&timeline, "Tool");
    let Operation::Combine(combine) = &timeline_feature(&timeline, "Combine1").definition.operation
    else {
        panic!("combine")
    };
    let Picks::Named(target_picks) = &combine.target.as_ref().unwrap().picks else {
        panic!("named target")
    };
    let Picks::Named(tool_picks) = &combine.tools.picks else {
        panic!("named tools")
    };
    for (picks, producer, local) in [
        (target_picks.as_slice(), &target.id, "6"),
        (tool_picks.as_slice(), &tool.id, "7"),
    ] {
        let [body] = picks else { panic!("one body") };
        assert!(
            matches!(&body.target, PickTarget::Entity(TopoName::Generated { kind: NameKind::Body, feature, .. }) if feature == producer)
        );
        assert!(
            matches!(&body.native.as_ref().unwrap().value, NativeNameValue::Text(value) if value.as_str() == local)
        );
    }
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
        br#"<Keywords Name="Part"><Extrusion Name="Boss" id="5"/><Sketch Name="Sketch1" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch><Feature Name="Rib1" id="9" DissectableChildren="8"><Dimension Name="D1">2mm</Dimension></Feature></Keywords>"#,
        &[
            ("moExtrusion_c", "Boss", 5),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moRib_c", "Rib1", 9),
        ],
    );
    let (ir, read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (timeline, _, _) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Sketch(sketch) = &timeline_feature(&timeline, "Sketch1").definition.operation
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

/// The line along the axis of each `Revolve` of the part is the line that
/// its axis reference names by its position: no revolve axis loss names it.
#[test]
fn the_line_that_the_axis_reference_names_is_read() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    let part = crate::test_support::nist::ftc_06();
    let exactness = part.source_fidelity().annotations.exactness();
    for name in ["Revolve1", "Revolve2"] {
        let feature = super::feature_named(part.ir(), name);
        let Operation::Revolve(revolve) = &feature.definition.operation else {
            panic!("{name} is no revolve");
        };
        let [input] = revolve.axis.as_ref().unwrap().inputs.as_slice() else {
            panic!("{name} picks one axis input");
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("{name} picks its axis line");
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("{name} names its axis line");
        };
        let [pick] = picks.as_slice() else {
            panic!("{name} picks one line");
        };
        let PickTarget::SketchEntity(line) = &pick.target else {
            panic!("{name} picks a sketch entity: {:?}", pick.target);
        };
        let entity = part
            .ir()
            .design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == line)
            .expect("the picked entity");
        assert!(
            matches!(
                &entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
                    | EntityDefinition::Defined {
                        solved: Some(PlanarCurve::Line { .. }),
                        ..
                    }
            ),
            "{name}: {:?}",
            entity.definition
        );
        assert_ne!(
            exactness
                .get(feature.id.as_str())
                .and_then(|exactness| exactness
                    .fields()
                    .get("definition.operation.value.axis.inputs")),
            Some(&Exactness::Inferred),
            "{name}"
        );
        let charged = [
            SldprtLossCode::DesignRevolveAxisLineInferred,
            SldprtLossCode::DesignRevolveAxisLineIndexDisagrees,
            SldprtLossCode::DesignRevolveAxisDerived,
        ];
        let losses = &part.report().losses;
        assert!(
            !losses
                .iter()
                .any(|loss| charged.iter().any(|code| loss.code == code.kind())
                    && loss.message.contains(feature.id.as_str())),
            "{name}: {losses:?}"
        );
    }
}

#[test]
fn a_lane_sweep_path_does_not_claim_the_entire_sketch() {
    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
            <Feature Name="Sweep1" Type="Sweep" id="9"/>
        </Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8), ("moExtrusion_c", "Boss", 7), ("moSweep_c", "Sweep1", 9)],
    );
    let (ir, read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let history = &native.feature_histories[0];
    let source = history
        .features
        .iter()
        .find(|record| record.name == "Sketch1")
        .unwrap();
    let target = history
        .features
        .iter()
        .find(|record| record.name == "Sweep1")
        .unwrap();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.sweeps.insert(
        target.id.clone(),
        SweepOperands {
            path: Some(source.id.clone()),
            radius: None,
        },
    );
    let (timeline, _, typed) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Sweep1");
    let Operation::Sweep(sweep) = &feature.definition.operation else {
        panic!("sweep")
    };
    assert!(is_unread(&sweep.path));
    assert!(unread(feature, &typed).contains("the path of a sweep"));

    let mut read = read.clone();
    let selected = read.sketch_entities[0].id().clone();
    read.sweep_paths.insert(
        target.id.clone(),
        crate::design_read::SweepPath::Planar(vec![selected.clone()]),
    );
    let mut objects = super::objects(&native.feature_histories, &native.feature_input_lanes);
    objects.sweeps.insert(
        target.id.clone(),
        SweepOperands {
            path: Some(source.id.clone()),
            radius: None,
        },
    );
    let (timeline, _, _) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Sweep1").definition.operation
    else {
        panic!("sweep")
    };
    let Picks::Named(picks) = &sweep.path.picks else {
        panic!("resolved curve")
    };
    assert!(
        matches!(picks.as_slice(), [pick] if pick.target == PickTarget::SketchEntity(selected))
    );
}

#[test]
fn a_configuration_sketch_without_its_lane_link_is_named() {
    let (ir, mut read) = super::state_zero::read_fixture(10.0);
    read.sketches[0].configuration = Some("Config-unknown".into());
    read.sketches[0].native_ref = None;
    let sketch = read.sketches[0].id.clone();
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (_, _, typed) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let notes = typed.sketch_notes.notes();
    let note = noted(
        &notes,
        SldprtLossCode::DesignConfigurationDefinitionUnstated,
    )
    .expect("missing lane link is named");
    assert!(note.message.contains(sketch.as_str()) && note.message.contains("Config-unknown"));
}

/// The loft `Loft1` of a part whose sketch `Sketch1` and extrusion `Boss`
/// precede it, with the operands that `stored` gives from the records of
/// the sketch and the extrusion.
fn loft_of(
    stored: impl FnOnce(&str, &str) -> LoftOperands,
    check: impl FnOnce(
        &cadmpeg_ir::design::ops::swept::Loft,
        &cadmpeg_ir::design::feature::Feature,
        &super::super::typed::Typed<'_>,
    ),
) {
    let ir = part_with_history(
        br#"<Keywords Name="Block">
        <Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/>
        <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension>
        </Sketch>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
        <Feature Name="Loft1" id="9"/>
        </Keywords>"#,
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moExtrusion_c", "Boss", 7),
            ("moBlend_c", "Loft1", 9),
        ],
    );
    let (ir, read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let record = |name: &str| {
        native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let operands = stored(&record("Sketch1"), &record("Boss"));
    objects.lofts.insert(record("Loft1"), operands);
    let (timeline, _, typed) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Loft1");
    let Operation::Loft(loft) = &feature.definition.operation else {
        panic!("loft")
    };
    check(loft, feature, &typed);
}

fn sketch_sections(loft: &cadmpeg_ir::design::ops::swept::Loft) -> usize {
    loft.sections
        .iter()
        .filter(|section| {
            matches!(&section.form,
                cadmpeg_ir::design::ops::swept::SectionForm::Profile(profile)
                    if matches!(&profile.picks, Picks::Named(picks)
                        if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Sketch(_)))))
        })
        .count()
}

#[test]
fn a_profile_guide_names_its_sketch_and_states_the_assumed_form() {
    loft_of(
        |sketch, _| LoftOperands {
            sections: Ok(vec![Ok(sketch.to_owned()), Ok(sketch.to_owned())]),
            guides: Ok(vec![Some(Ok(sketch.to_owned())), None]),
            short_form: false,
        },
        |loft, feature, typed| {
            assert_eq!(loft.guides.len(), 2);
            assert!(matches!(
                &loft.guides[0].path.picks,
                Picks::Named(picks)
                    if matches!(picks.as_slice(), [pick] if matches!(pick.target, PickTarget::Sketch(_)))
            ));
            assert!(is_unread(&loft.guides[1].path));
            let note = noted(
                &typed.operations,
                SldprtLossCode::FeatureLoftGuideProfileAssumed,
            )
            .expect("the profile guide is named");
            assert_eq!(
                note.message,
                format!(
                    "{feature} names a loft guide from a component profile source.",
                    feature = feature.id
                )
            );
            assert!(noted(
                &typed.operations,
                SldprtLossCode::FeatureLoftGuidesUnresolved
            )
            .is_none());
        },
    );
}

#[test]
fn a_loft_picks_the_sketches_its_lanes_name_and_counts_its_guides() {
    loft_of(
        |sketch, _| LoftOperands {
            sections: Ok(vec![Ok(sketch.to_owned()), Ok(sketch.to_owned())]),
            guides: Ok(vec![None, None]),
            short_form: false,
        },
        |loft, feature, typed| {
            assert_eq!(loft.sections.len(), 2);
            assert_eq!(sketch_sections(loft), 2);
            assert_eq!(loft.guides.len(), 2);
            assert!(loft.guides.iter().all(|guide| is_unread(&guide.path)));
            let message = unread(feature, typed);
            assert!(message.contains("the guide curves of a loft"));
            assert!(!message.contains("the sections of a loft"));
            for code in [
                SldprtLossCode::FeatureLoftSectionsUnresolved,
                SldprtLossCode::FeatureLoftSectionOrderAssumed,
                SldprtLossCode::FeatureLoftGuidesUnresolved,
            ] {
                assert!(noted(&typed.operations, code).is_none());
            }
        },
    );
}

#[test]
fn a_loft_read_through_a_short_form_states_the_assumed_form() {
    loft_of(
        |sketch, _| LoftOperands {
            sections: Ok(vec![Ok(sketch.to_owned()), Ok(sketch.to_owned())]),
            guides: Ok(vec![]),
            short_form: true,
        },
        |loft, feature, typed| {
            assert_eq!(sketch_sections(loft), 2);
            let note = noted(
                &typed.operations,
                SldprtLossCode::FeatureComponentSourceFormAssumed,
            )
            .expect("the short form is named");
            assert!(note.message.contains(feature.id.as_str()));
        },
    );
}

#[test]
fn a_loft_of_three_sections_states_their_assumed_order() {
    loft_of(
        |sketch, _| LoftOperands {
            sections: Ok(vec![Ok(sketch.to_owned()); 3]),
            guides: Ok(vec![]),
            short_form: false,
        },
        |loft, feature, typed| {
            assert_eq!(sketch_sections(loft), 3);
            assert!(loft.guides.is_empty());
            let note = noted(
                &typed.operations,
                SldprtLossCode::FeatureLoftSectionOrderAssumed,
            )
            .expect("the order is named");
            assert_eq!(
                note.message,
                format!("{} takes its 3 sections in stored order.", feature.id)
            );
        },
    );
}

#[test]
fn a_loft_whose_section_records_do_not_read_keeps_two_unread_sections_and_no_guides() {
    loft_of(
        |_, _| LoftOperands {
            sections: Err("its section records are unreadable".into()),
            guides: Err("its section records are unreadable"),
            short_form: false,
        },
        |loft, feature, typed| {
            assert_eq!(loft.sections.len(), 2);
            assert_eq!(sketch_sections(loft), 0);
            assert!(loft.guides.is_empty());
            assert!(unread(feature, typed).contains("the sections of a loft"));
            let sections = noted(
                &typed.operations,
                SldprtLossCode::FeatureLoftSectionsUnresolved,
            )
            .expect("the sections are named");
            assert_eq!(
                sections.message,
                format!(
                    "{} keeps no sections: its section records are unreadable.",
                    feature.id
                )
            );
            let guides = noted(
                &typed.operations,
                SldprtLossCode::FeatureLoftGuidesUnresolved,
            )
            .expect("the guides are named");
            assert_eq!(
                guides.message,
                format!(
                    "{} keeps no guide curves: its section records are unreadable.",
                    feature.id
                )
            );
        },
    );
}

/// The stored record of a failing second section, from the record of the
/// extrusion, and the reason the loss states.
type FailedSection = fn(&str) -> (Result<String, String>, String);

#[test]
fn a_section_that_names_no_sketch_stays_unread_beside_the_others() {
    let failed: [FailedSection; 2] = [
        |boss| {
            (
                Ok(boss.to_owned()),
                format!("section 2: section record {boss} names no sketch of the design"),
            )
        },
        |_| {
            (
                Err("section 20 names no sketch".to_owned()),
                "section 2: section 20 names no sketch".to_owned(),
            )
        },
    ];
    for failed in failed {
        let expected = std::cell::RefCell::new(String::new());
        loft_of(
            |sketch, boss| {
                let (record, reason) = failed(boss);
                *expected.borrow_mut() = reason;
                LoftOperands {
                    sections: Ok(vec![Ok(sketch.to_owned()), record]),
                    guides: Ok(vec![None]),
                    short_form: false,
                }
            },
            |loft, feature, typed| {
                assert_eq!(loft.sections.len(), 2);
                assert_eq!(sketch_sections(loft), 1);
                assert_eq!(loft.guides.len(), 1);
                let message = unread(feature, typed);
                assert!(message.contains("the sections of a loft"));
                assert!(message.contains("the guide curves of a loft"));
                let note = noted(
                    &typed.operations,
                    SldprtLossCode::FeatureLoftSectionsUnresolved,
                )
                .expect("the section is named");
                assert_eq!(
                    note.message,
                    format!(
                        "{} keeps 1 of its 2 sections unread: {}.",
                        feature.id,
                        expected.borrow()
                    )
                );
                assert!(noted(
                    &typed.operations,
                    SldprtLossCode::FeatureLoftGuidesUnresolved
                )
                .is_none());
            },
        );
    }
}

#[test]
fn a_loft_with_unreadable_guides_keeps_its_sections() {
    loft_of(
        |sketch, _| LoftOperands {
            sections: Ok(vec![Ok(sketch.to_owned()), Ok(sketch.to_owned())]),
            guides: Err("its guide-curve records are unreadable"),
            short_form: false,
        },
        |loft, feature, typed| {
            assert_eq!(sketch_sections(loft), 2);
            assert!(loft.guides.is_empty());
            let note = noted(
                &typed.operations,
                SldprtLossCode::FeatureLoftGuidesUnresolved,
            )
            .expect("the guides are named");
            assert_eq!(
                note.message,
                format!(
                    "{} keeps no guide curves: its guide-curve records are unreadable.",
                    feature.id
                )
            );
        },
    );
}

/// The scale of a record of class `moScale_c` whose `ScaleFactors` property is `factors`, and the
/// operands that the decoder says it leaves unread.
fn scaled(factors: Option<&str>) -> (cadmpeg_ir::design::ops::body::TransformStep, String) {
    scaled_about(factors, None)
}

/// [`scaled`] for a record whose `ScaleCenter` property is `center`.
fn scaled_about(
    factors: Option<&str>,
    center: Option<&str>,
) -> (cadmpeg_ir::design::ops::body::TransformStep, String) {
    let factors = factors.map_or_else(String::new, |text| format!(r#" ScaleFactors="{text}""#));
    let center = center.map_or_else(String::new, |text| format!(r#" ScaleCenter="{text}""#));
    let history = format!(
        r#"<Keywords Name="Part"><Feature Name="Edge1" id="9"{factors}{center}/></Keywords>"#
    );
    let ir = part_with_history(history.as_bytes(), &[("moScale_c", "Edge1", 9)]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let (timeline, _entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Edge1");
    let Operation::TransformBodies(transform) = &feature.definition.operation else {
        panic!("expected a body transformation")
    };
    let [step] = transform.transformation.steps.as_slice() else {
        panic!("expected one step")
    };
    let unread = noted(&typed.operations, SldprtLossCode::DesignOperandUnread)
        .map(|note| note.message.clone())
        .unwrap_or_default();
    let assumed = noted(&typed.operations, SldprtLossCode::DesignScaleCenterAssumed)
        .map(|note| note.message.clone())
        .unwrap_or_default();
    (step.clone(), format!("{unread}\n{assumed}"))
}

fn literal(value: f64) -> Dimension<cadmpeg_ir::scalar::NonZeroReal> {
    Dimension::Literal(cadmpeg_ir::scalar::NonZeroReal::new(value).unwrap())
}

#[test]
fn three_equal_scale_factors_are_one_uniform_factor_about_an_unread_center() {
    let (step, unread) = scaled(Some("2.5,2.5,2.5"));
    assert_eq!(
        step,
        TransformStep::Scale {
            center: None,
            factors: Some(ScaleFactors::Uniform(literal(2.5))),
        }
    );
    assert!(unread.contains("the center of a scale"), "{unread}");
    assert!(!unread.contains("factors"), "{unread}");
}

#[test]
fn three_different_scale_factors_are_one_factor_per_axis_in_an_unread_frame() {
    let (step, unread) = scaled(Some("2,0.5,4"));
    assert_eq!(
        step,
        TransformStep::Scale {
            center: None,
            factors: Some(ScaleFactors::PerAxis {
                factors: [Some(literal(2.0)), Some(literal(0.5)), Some(literal(4.0))],
                frame: None,
            }),
        }
    );
    assert!(unread.contains("the frame of a per-axis scale"), "{unread}");
}

#[test]
fn a_stored_scale_center_is_read_as_the_centroid_or_the_origin_and_assumed() {
    let (step, unread) = scaled_about(Some("2,2,2"), Some("Centroid"));
    let TransformStep::Scale { center, .. } = step else {
        panic!("expected a scale")
    };
    assert_eq!(center, Some(Locus::Centroid));
    assert!(!unread.contains("the center of a scale"), "{unread}");
    assert!(
        unread.contains("store center word 0, which is read as the centroid of the scaled bodies"),
        "{unread}"
    );
    assert!(!unread.contains("model origin"), "{unread}");
    let (step, unread) = scaled_about(Some("2,2,2"), Some("Origin"));
    let TransformStep::Scale {
        center: Some(Locus::Point(point)),
        ..
    } = step
    else {
        panic!("expected a scale about a point")
    };
    let [input] = point.inputs.as_slice() else {
        panic!("expected one input")
    };
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("expected picks")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named picks")
    };
    assert!(matches!(
        picks.as_slice(),
        [picked] if picked.target == PickTarget::Principal {
            entity: PrincipalEntity::Origin,
            container: None,
        }
    ));
    assert!(!unread.contains("the center of a scale"), "{unread}");
    assert!(
        unread.contains("store center word 1, which is read as the model origin"),
        "{unread}"
    );
    let (step, unread) = scaled_about(Some("2,2,2"), Some("Other"));
    assert!(matches!(step, TransformStep::Scale { center: None, .. }));
    assert!(unread.contains("the center of a scale"), "{unread}");
}

#[test]
fn a_scale_without_a_stated_or_a_usable_factor_list_leaves_its_factors_unread() {
    for factors in [
        None,
        Some("2,2"),
        Some("2,2,2,2"),
        Some("2,0,2"),
        Some("2,x,2"),
    ] {
        let (step, unread) = scaled(factors);
        assert_eq!(
            step,
            TransformStep::Scale {
                center: None,
                factors: None,
            },
            "{factors:?}"
        );
        assert!(unread.contains("the factors of a scale"), "{unread}");
    }
}

#[test]
fn a_revolve_after_a_body_extrude_keeps_its_combine_unread() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss" Type="BossExtrude" id="9"/><Revolve Name="Turn" Type="Revolve" id="10"/></Keywords>"#,
        &[("moExtrusion_c", "Boss", 9), ("moRevolution_c", "Turn", 10)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let Operation::Extrude(extrude) = &timeline_feature(&timeline, "Boss").definition.operation
    else {
        panic!("extrude")
    };
    assert_eq!(extrude.output.body, Some(BodyForm::Solid));
    let feature = timeline_feature(&timeline, "Turn");
    let Operation::Revolve(revolve) = &feature.definition.operation else {
        panic!("revolve")
    };
    assert_eq!(revolve.output.body, Some(BodyForm::Solid));
    assert_eq!(revolve.output.boolean, None);
    assert!(unread(feature, &typed).contains("how the result combines with the bodies"));
}

#[test]
fn a_helix_names_the_circle_of_its_input_sketch() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::ids::SketchEntityId;

    let ir = part_with_history(
        br#"<Keywords Name="Block">
        <Feature Name="Front" id="2"/><Feature Name="Top" id="3"/><Feature Name="Right" id="4"/>
        <Sketch Name="Origin" Type="OriginProfileFeature" id="106"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="8">
            <Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension>
            <Dimension Name="D3">&lt;MOD-DIAM&gt;10</Dimension>
        </Sketch>
        <Feature Name="Coil" id="9"><Dimension Name="D3">20mm</Dimension><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">10</Dimension><Dimension Name="D7">90deg</Dimension></Feature>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
    </Keywords>"#,
        &[
            ("moRefPlane_c", "Front", 2),
            ("moRefPlane_c", "Top", 3),
            ("moRefPlane_c", "Right", 4),
            ("moOriginProfileFeature_c", "Origin", 106),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moHelix_c", "Coil", 9),
            ("moExtrusion_c", "Boss", 7),
        ],
    );
    let (ir, read) = super::state_zero::read_fixture_for(ir);
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let hole = SketchEntityId::mint("sldprt:model:sketch-entity#test:hole").unwrap();
    let mut two_circles = read.clone();
    let second = two_circles
        .sketch_entities
        .iter()
        .find(|entity| entity.id() == &hole)
        .unwrap()
        .clone();
    two_circles
        .sketch_entities
        .push(crate::design_read::sketches::SketchEntity::new(
            SketchEntityId::mint("sldprt:model:sketch-entity#test:second").unwrap(),
            second.sketch.clone(),
            second.geometry.clone(),
        ));

    let picked = |native: &crate::native::SldprtNative, read: &crate::design_read::DesignRead| {
        let objects = objects(&native.feature_histories, &native.feature_input_lanes);
        let (timeline, _, typed) =
            super::typed_timeline_with_read(&ir, native, None, objects, read);
        let feature = timeline_feature(&timeline, "Coil");
        let Operation::Curve(curve) = &feature.definition.operation else {
            panic!("curve")
        };
        let CurveDefinition::Helix(helix) = &curve.definition else {
            panic!("helix")
        };
        assert!(helix.placement.resolved.is_none());
        let [input] = helix.placement.inputs.as_slice() else {
            panic!("one input")
        };
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("picks")
        };
        let targets = match &selection.picks {
            Picks::Named(picks) => picks
                .as_slice()
                .iter()
                .map(|pick| pick.target.clone())
                .collect(),
            Picks::Unread => Vec::new(),
            other @ Picks::Rule { .. } => panic!("{other:?}"),
        };
        assert!(unread(feature, &typed).contains("the frame of a helix"));
        targets
    };

    assert_eq!(picked(&native, &read), Vec::new());
    native.feature_histories[0]
        .features
        .iter_mut()
        .find(|record| record.name == "Coil")
        .unwrap()
        .properties
        .insert(cadmpeg_core::nonblank_literal!("Profile"), "8".into());
    assert_eq!(picked(&native, &read), vec![PickTarget::SketchEntity(hole)]);
    let [PickTarget::Sketch(_)] = picked(&native, &two_circles).as_slice() else {
        panic!("sketch")
    };
}

#[test]
fn a_structural_member_is_a_sweep_whose_profile_and_path_are_unread() {
    bare("moWeldMemberFeat_c", &[], |operation, _| {
        let Operation::Sweep(sweep) = operation else {
            panic!("expected sweep: {operation:?}")
        };
        assert!(matches!(&sweep.section, SweepSection::Profile(profile) if is_unread(profile)));
        assert!(is_unread(&sweep.path));
    });
}
