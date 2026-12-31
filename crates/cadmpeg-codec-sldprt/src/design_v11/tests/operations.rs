// SPDX-License-Identifier: Apache-2.0

use crate::test_support::carchive::walk_of;
use crate::test_support::design;
use crate::test_support::history::bare_lane;
use crate::test_support::history::{component_face, record_id};
use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::body::{ScaleFactors, SplitMode, SplitTool, TransformStep};
use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize};
use cadmpeg_ir::design::ops::shared::{Limit, Locus, PatternLayout, Spacing, Span};
use cadmpeg_ir::design::ops::surface::CurveDefinition;
use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape, HelixStart};
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, PrincipalEntity, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::Exactness;

use super::dressup::{dressed, unread};
use super::{
    noted, objects, part_with_history, timeline_feature, typed_timeline, typed_timeline_with,
};
use crate::loss::SldprtLossCode;
use crate::records::FeatureInputSurfaceSelection;
use crate::resolved_features::lofts::LoftOperands;
use crate::resolved_features::sweeps::SweepOperands;
use crate::resolved_features::terminations::CombineSelection;

mod body_identifiers;
mod body_moves;
mod class_operations;
mod composite_curves;
mod deformations;
mod deleted_faces;
mod drafts;
mod extensions;
mod fillet_sizes;
mod flexes;
mod helix;
mod members;
mod molds;
mod patches;
mod projected_curves;
mod replaced_faces;
mod ribs;
mod ruled;
mod sized_edges;
mod split_lines;
mod surface_cuts;
mod surfaces;
mod sweep_edges;
mod sweep_paths;
mod thin_cuts;
mod thread_ends;
mod wraps;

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

fn fitted_coil(
    keywords: &[u8],
    fit: crate::resolved_features::helix::Fit,
    check: impl FnOnce(
        &cadmpeg_ir::design::ops::swept::Helix,
        &cadmpeg_ir::design::feature::Feature,
        &super::super::typed::Typed<'_>,
        &crate::records::Feature,
    ),
) {
    let ir = part_with_history(keywords, &[("moHelix_c", "Coil", 9)]);
    let native = crate::test_support::native::sldprt_native(&ir);
    let record = native.feature_histories[0]
        .features
        .iter()
        .find(|feature| feature.name == "Coil")
        .unwrap();
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.helix_fits.insert(record.id.clone(), fit);
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Coil");
    let Operation::Curve(curve) = &feature.definition.operation else {
        panic!("curve")
    };
    let CurveDefinition::Helix(helix) = &curve.definition else {
        panic!("helix")
    };
    check(helix, feature, &typed, record);
}

#[test]
fn a_fitted_helix_states_its_axis_radius_and_advance() {
    use cadmpeg_ir::design::ops::shared::RadialDimension;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, NonZeroLength};

    let keywords = br#"<Keywords><Feature Name="Coil" id="9"><Dimension Name="D3">20mm</Dimension><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">10</Dimension><Dimension Name="D7">90deg</Dimension></Feature></Keywords>"#;
    fitted_coil(
        keywords,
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
        |helix, feature, typed, record| {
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
        },
    );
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
        let keywords = format!(
            r#"<Keywords><Feature Name="Coil" id="9"><Dimension Name="D3">20mm</Dimension><Dimension Name="D4">2mm</Dimension><Dimension Name="D5">10</Dimension>{dimension}<Dimension Name="D7">90deg</Dimension></Feature></Keywords>"#
        );
        fitted_coil(
            keywords.as_bytes(),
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
            |helix, feature, typed, _| {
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
            },
        );
    }
}

#[test]
fn a_body_deletion_states_its_selected_bodies_and_retention() {
    use crate::records::{BodyRetention, FeatureInputBodySelection};
    use crate::test_support::hops::EdgeLane;
    use cadmpeg_ir::design::ops::body::Retention;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    for (duplicate, mode) in [
        (false, Some(BodyRetention::KeepSelected)),
        (true, Some(BodyRetention::KeepSelected)),
        (false, None),
    ] {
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
                    mode,
                });
                vec![lane]
            },
            |feature, _, typed| {
                let Operation::DeleteBodies(delete) = &feature.definition.operation else {
                    panic!("expected body deletion")
                };
                let assumed = mode.is_none();
                let retain = if assumed {
                    Retention::DeleteSelected
                } else {
                    Retention::KeepSelected
                };
                assert_eq!(delete.retain, Some(retain));
                let note = noted(
                    &typed.operations,
                    SldprtLossCode::DesignBodyRetentionAssumed,
                );
                assert_eq!(note.is_some(), assumed);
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
fn a_body_deletion_keeps_the_mode_of_its_lanes() {
    use crate::records::{BodyRetention, FeatureInputBodySelection};
    use crate::test_support::hops::EdgeLane;
    use cadmpeg_ir::design::ops::body::Retention;

    let keep = BodyRetention::KeepSelected;
    let delete = BodyRetention::DeleteSelected;
    for (modes, retain) in [
        ([keep, keep], Some(Retention::KeepSelected)),
        ([delete, delete], Some(Retention::DeleteSelected)),
        ([keep, delete], None),
    ] {
        dressed(
            ("Feature", "moDeleteBody_c"),
            &[],
            |record| {
                let lanes = modes.iter().map(|mode| {
                    let mut lane = EdgeLane::new().lane();
                    lane.body_selections.push(FeatureInputBodySelection {
                        id: "bodies".into(),
                        parent: "lane".into(),
                        ordinal: 0,
                        offset: 0,
                        object_name_ref: "name".into(),
                        feature_ref: record.into(),
                        local_body_ids: vec![3, 4],
                        body_state_ids: Vec::new(),
                        mode: Some(*mode),
                    });
                    lane
                });
                lanes.collect()
            },
            |feature, _, typed| {
                let Operation::DeleteBodies(deletion) = &feature.definition.operation else {
                    panic!("expected body deletion")
                };
                assert_eq!(deletion.retain, retain);
                let code = SldprtLossCode::DesignBodyRetentionAssumed;
                assert!(noted(&typed.operations, code).is_none());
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
    use cadmpeg_ir::scalar::UnitVector3;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Draft1" id="9"/></Keywords>"#,
        &[("moDraft_c", "Draft1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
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
    use crate::test_support::hops::EdgeLane;
    use cadmpeg_ir::design::selection::NativeOwner;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Target" id="10"/><Feature Name="Tool" id="20"/><Feature Name="Cut" id="30"/></Keywords>"#,
        &[("moExtrusion_c", "Target", 10), ("moExtrusion_c", "Tool", 20), ("moSurfCut_c", "Cut", 30)],
    );
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let (target, tool, cut) = (
        record_id(&native, "Target"),
        record_id(&native, "Tool"),
        record_id(&native, "Cut"),
    );
    let mut lane = EdgeLane::new().lane();
    lane.surface_selections = [(target, vec![0, 3, 2]), (tool, vec![0, 7])]
        .into_iter()
        .zip(0_u32..)
        .map(|((owner, path), ordinal)| FeatureInputSurfaceSelection {
            id: format!("selection:{ordinal}"),
            selector: if ordinal == 0 { 7 } else { 1 },
            ..component_face(&cut, owner, ordinal, path)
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
fn a_sweep_of_a_generated_circle_joins_the_bodies_before_it() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Extrusion Name="Boss1" Type="BossExtrude" id="8"/><Feature Name="Sweep1" id="9"/></Keywords>"#,
        &[("moExtrusion_c", "Boss1", 8), ("moSweep_c", "Sweep1", 9)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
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
fn combine_body_paths_keep_their_producers_and_local_identifiers() {
    use cadmpeg_ir::design::names::{NameKind, NativeNameValue, TopoName};
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Target" id="42"/><Feature Name="Tool" id="43"/><Feature Name="Combine1" id="44"/></Keywords>"#,
        &[("moICE_c", "Target", 42), ("moICE_c", "Tool", 43), ("moCombineBodies_c", "Combine1", 44)],
    );
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let mut payload = vec![0; 200];
    for (marker, source, local) in [(12usize, 42u32, 6u32), (112, 43, 7)] {
        payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
        payload[marker - 8..marker - 4].copy_from_slice(&[0, 3, 0, 0]);
        payload[marker..marker + 16]
            .copy_from_slice(&crate::layout::identity_reference_header::MARKER_VALUE);
        let entry = marker + 18;
        payload[entry..entry + 4].copy_from_slice(&[0x32, 0x80, 0, 0]);
        payload[entry + 4..entry + 16].fill(1);
        payload[entry + 8..entry + 12].copy_from_slice(&source.to_le_bytes());
        payload[entry + 16..entry + 20].copy_from_slice(&local.to_le_bytes());
    }
    let lane = crate::records::FeatureInputLane {
        native_payload: payload.into(),
        ..bare_lane("lane#7")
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
            assert_eq!(
                layout.angular.spacing,
                Spacing::Span {
                    count: Some(Dimension::Parameter(id("D1"))),
                    span: Some(Dimension::Parameter(id("D3"))),
                }
            );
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
    let native = crate::test_support::native::sldprt_native(&ir);
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (timeline, _, typed) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Sketch(sketch) = &timeline_feature(&timeline, "Sketch1").definition.operation
    else {
        panic!("expected sketch")
    };
    let rib_feature = timeline_feature(&timeline, "Rib1");
    let Operation::Rib(rib) = &rib_feature.definition.operation else {
        panic!("expected rib")
    };
    assert!(
        typed
            .inferred
            .iter()
            .any(|(id, field)| id == &rib_feature.id
                && *field == "definition.operation.value.boolean"),
        "{:?}",
        typed.inferred
    );
    let Picks::Named(picks) = &rib.profile.picks else {
        panic!("expected a pick")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Sketch(sketch.clone())
    );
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

#[test]
fn the_line_that_the_axis_reference_names_is_read() {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
    let part = crate::test_support::nist::ftc_06();
    let exactness = part.source_fidelity().annotations.exactness();
    for name in ["Revolve1", "Revolve2"] {
        let feature = design::feature(part.ir(), name);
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
    let native = crate::test_support::native::sldprt_native(&ir);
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
fn a_walked_sketch_path_is_the_one_chain_of_the_sketch() {
    use crate::design_read::sketches::SketchGeometryDefinition;

    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Sketch Name="Sketch1" Type="ProfileFeature" id="8"><Dimension Name="D1">50</Dimension><Dimension Name="D2">30</Dimension><Dimension Name="D3">10</Dimension></Sketch>
            <Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="D1">10</Dimension></Extrusion>
            <Feature Name="Sweep1" Type="Sweep" id="9"/>
        </Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8), ("moExtrusion_c", "Boss", 7), ("moSweep_c", "Sweep1", 9)],
    );
    let (ir, read) = super::state_zero::read_fixture_for(ir);
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    let sweep = crate::carchive::reader::WalkedSweep {
        name: "Sweep1".to_owned(),
        section: crate::carchive::reader::WalkedSweepSection::Unread,
        path: Some(8),
        options: None,
        curve: crate::carchive::reader::WalkedSweepCurve::Unread,
        chain: None,
        partial: false,
    };
    walk_of(&mut exact, &native.feature_input_lanes[0].id).sweeps = vec![sweep];
    let sides = read.sketch_entities.iter().filter(|entity| {
        matches!(
            entity.geometry.definition(),
            SketchGeometryDefinition::Line { .. }
        )
    });
    let sides = sides.map(|entity| entity.id().clone()).collect::<Vec<_>>();
    assert_eq!(sides.len(), 4);
    for chain in [true, false] {
        let mut read = read.clone();
        if chain {
            read.sketch_entities
                .retain(|entity| sides.contains(entity.id()));
        }
        let mut objects = super::objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) =
            super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Sweep1").definition.operation
        else {
            panic!("sweep")
        };
        let assumed = SldprtLossCode::FeatureSweepPathOrientationAssumed;
        assert_eq!(noted(&typed.operations, assumed).is_some(), chain);
        if !chain {
            assert!(is_unread(&sweep.path));
            continue;
        }
        let Picks::Named(picks) = &sweep.path.picks else {
            panic!("a named path")
        };
        assert_eq!(picks.as_slice().len(), sides.len());
        assert!(picks.as_slice().iter().all(|pick| matches!(
            &pick.target,
            PickTarget::SketchEntity(entity) if sides.contains(entity)
        )));

        let settled = crate::design_read::SweepPath::Planar(vec![sides[0].clone()]);
        read.sweep_paths
            .insert(record_id(&native, "Sweep1"), settled);
        let mut objects = super::objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        objects.sweeps.insert(
            record_id(&native, "Sweep1"),
            SweepOperands {
                path: Some(record_id(&native, "Sketch1")),
                radius: None,
            },
        );
        let (_, _, typed) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        assert!(noted(&typed.operations, assumed).is_none());
    }
}

fn loft_of(
    stored: impl FnOnce(&str, &str) -> LoftOperands,
    check: impl FnOnce(
        &cadmpeg_ir::design::ops::swept::Loft,
        &cadmpeg_ir::design::feature::Feature,
        &super::super::typed::Typed<'_>,
    ),
) {
    loft_from(
        |native| stored(&record_id(native, "Sketch1"), &record_id(native, "Boss")),
        check,
    );
}

pub(super) fn loft_from(
    stored: impl FnOnce(&crate::native::SldprtNative) -> LoftOperands,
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
    let native = crate::test_support::native::sldprt_native(&ir);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let operands = stored(&native);
    objects.lofts.insert(record_id(&native, "Loft1"), operands);
    let (timeline, _, typed) = super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Loft1");
    let Operation::Loft(loft) = &feature.definition.operation else {
        panic!("loft")
    };
    check(loft, feature, &typed);
}

fn sketched(
    sketch: &str,
    sections: usize,
    guides: Result<Vec<Option<Result<String, String>>>, &'static str>,
    short_form: bool,
) -> LoftOperands {
    LoftOperands {
        sections: Ok(vec![Ok(sketch.to_owned()); sections]),
        guides,
        short_form,
        guide_short_form: false,
    }
}

pub(super) fn sketch_sections(loft: &cadmpeg_ir::design::ops::swept::Loft) -> usize {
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
fn a_loft_of_three_sections_states_their_assumed_order() {
    loft_of(
        |sketch, _| sketched(sketch, 3, Ok(vec![]), false),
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
            assert!(
                typed.operations.iter().any(|note| {
                    note.code == SldprtLossCode::DesignOperandUnread.kind()
                        && note.message.contains("the spine of a loft")
                }),
                "{:#?}",
                typed.operations
            );
        },
    );
}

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
                    guide_short_form: false,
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
        |sketch, _| {
            sketched(
                sketch,
                2,
                Err("its guide-curve records are unreadable"),
                false,
            )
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

fn scaled(factors: Option<&str>) -> (cadmpeg_ir::design::ops::body::TransformStep, String) {
    scaled_about(factors, None)
}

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
    let native = crate::test_support::native::sldprt_native(&ir);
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

/// The Origin feature of the tree states the principal origin, so a scale about it picks that
/// feature.
#[test]
fn a_scale_about_the_origin_picks_the_origin_feature() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Origin" id="4"/><Feature Name="Edge1" id="9" ScaleFactors="2,2,2" ScaleCenter="Origin"/></Keywords>"#,
        &[
            ("moOriginProfileFeature_c", "Origin", 4),
            ("moScale_c", "Edge1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let (timeline, _, _) = typed_timeline(&ir, &native);
    let origin = timeline_feature(&timeline, "Origin").id.clone();
    let Operation::TransformBodies(transform) =
        &timeline_feature(&timeline, "Edge1").definition.operation
    else {
        panic!("expected a body transformation")
    };
    let [TransformStep::Scale {
        center: Some(Locus::Point(point)),
        ..
    }] = &transform.transformation.steps[..]
    else {
        panic!("expected a scale about a point")
    };
    let Some(InputReference::Picks(selection)) = &point.inputs[0].reference else {
        panic!("expected picks")
    };
    assert!(matches!(
        &selection.picks,
        Picks::Named(picks) if matches!(
            picks.as_slice(),
            [picked] if picked.target == PickTarget::Datum { feature: origin.clone(), part: None }
        )
    ));
}

/// `docs/formats/sldprt.md` §2.3: unequal factors apply along the axes of the part where the center
/// is the centroid or the origin. No other center tells the axes.
#[test]
fn unequal_scale_factors_apply_along_the_axes_of_the_part() {
    for (center, known) in [
        (Some("Centroid"), true),
        (Some("Origin"), true),
        (None, false),
    ] {
        let (step, unread) = scaled_about(Some("0.5,1,1"), center);
        let TransformStep::Scale {
            factors: Some(ScaleFactors::PerAxis { factors, frame }),
            ..
        } = step
        else {
            panic!("expected a scale with a factor for each axis")
        };
        let factor = |value| {
            let value = cadmpeg_ir::scalar::NonZeroReal::new(value);
            value.map(cadmpeg_ir::design::dimension::Dimension::Literal)
        };
        assert_eq!(factors, [factor(0.5), factor(1.0), factor(1.0)]);
        let picked = frame.as_ref().map(|frame| {
            let [input] = frame.inputs.as_slice() else {
                panic!("expected one input")
            };
            input.reference.clone()
        });
        let principal = matches!(
            &picked,
            Some(Some(InputReference::Picks(selection)))
                if matches!(&selection.picks, Picks::Named(picks) if matches!(
                    picks.as_slice(),
                    [picked] if picked.target == PickTarget::Principal {
                        entity: PrincipalEntity::Frame,
                        container: None,
                    }
                ))
        );
        assert_eq!(principal, known, "{center:?}");
        assert_eq!(unread.contains("the frame of a per-axis scale"), !known);
    }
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
fn a_rib_with_no_body_before_it_makes_the_body() {
    use cadmpeg_ir::design::options::{Boolean, BooleanOp};
    for (boss, joins) in [("", false), (r#"<Extrusion Name="Boss" id="5"/>"#, true)] {
        let keywords = format!(
            r#"<Keywords Name="Part">{boss}<Feature Name="Rib1" id="9"><Dimension Name="D1">2mm</Dimension></Feature></Keywords>"#
        );
        let ir = part_with_history(
            keywords.as_bytes(),
            &[("moExtrusion_c", "Boss", 5), ("moRib_c", "Rib1", 9)],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let (timeline, _, typed) = super::typed_timeline(&ir, &native);
        let feature = timeline_feature(&timeline, "Rib1");
        let marks = typed.inferred.iter().filter(|(id, _)| *id == feature.id);
        let assumed: &[&str] = &["definition.operation.value.boolean"];
        assert_eq!(marks.map(|(_, field)| *field).collect::<Vec<_>>(), assumed);
        let Operation::Rib(rib) = &feature.definition.operation else {
            panic!("expected rib")
        };
        match &rib.boolean {
            Some(Boolean::Apply {
                op: BooleanOp::Join,
                ..
            }) => assert!(joins),
            Some(Boolean::NewBody) => assert!(!joins),
            other => panic!("{other:?}"),
        }
    }
}
