// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape, Thread,
    ThreadLength,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::scalar::PositiveLength;

use super::dressup::{dressed, named_natively, unread};
use super::{
    objects, part_with_history, timeline_feature, typed_timeline, typed_timeline_of,
    typed_timeline_with_read,
};
use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
};
use crate::test_support::hops::EdgeLane;

/// The hole of a part whose position sketch has the dimensions of
/// `position` and whose profile sketch those of `profile`, with the
/// parameter of each dimension of the profile and the two sketches.
fn hole(
    children: &str,
    position: &[(&str, &str)],
    profile: &[(&str, &str)],
    unit: Option<cadmpeg_ir::design::units::UnitSymbol>,
    check: impl FnOnce(&Hole, &dyn Fn(&str) -> ParameterId, [&SketchId; 2]),
) {
    let dimensions = |dimensions: &[(&str, &str)]| {
        dimensions
            .iter()
            .map(|(name, text)| {
                let suffix = if text.ends_with('°') || unit.is_some() {
                    ""
                } else {
                    "mm"
                };
                [
                    r#"<Dimension Name=""#,
                    name,
                    r#"">"#,
                    text,
                    suffix,
                    "</Dimension>",
                ]
                .concat()
            })
            .collect::<String>()
    };
    let history = [
        r#"<Keywords Name="Part"><Sketch Name="Sketch1" id="7">"#,
        &dimensions(position),
        r#"</Sketch><Sketch Name="Sketch2" id="8">"#,
        &dimensions(profile),
        r#"</Sketch><Feature Name="Hole1" id="9" "#,
        children,
        "/></Keywords>",
    ]
    .concat();
    let mut ir = part_with_history(
        history.as_bytes(),
        &[
            ("moProfileFeature_c", "Sketch1", 7),
            ("moProfileFeature_c", "Sketch2", 8),
            ("moHoleWzd_c", "Hole1", 9),
        ],
    );
    if let Some(length) = unit {
        ir.model.product_definitions[0].units = Some(cadmpeg_ir::design::units::UnitSystem {
            length,
            angle: None,
            mass: None,
            time: None,
        });
    }
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };
    for name in ["Sketch1", "Sketch2"] {
        let node = read
            .nodes
            .iter_mut()
            .find(|node| node.name.as_deref() == Some(name))
            .unwrap();
        let id = SketchId::mint(format!("sldprt:model:sketch#test:{name}")).unwrap();
        node.role = crate::design_read::nodes::Role::Sketch(Some(id.clone()));
        read.sketches.push(crate::design_read::sketches::Sketch {
            id,
            name: Some(name.into()),
            configuration: None,
            placement: crate::design_read::sketches::SketchPlacement::Unresolved {},
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: None,
        });
    }
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (timeline, entries, typed) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let sketch = |name: &str| {
        let FeatureOperation::Sketch(sketch) =
            &timeline_feature(&timeline, name).definition.operation
        else {
            panic!("expected sketch")
        };
        sketch
    };
    let feature = timeline_feature(&timeline, "Hole1");
    let unread_operands = unread(feature, &typed);
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("expected hole")
    };
    let inferred = |path: &str| typed.inferred.contains(&(feature.id.clone(), path));
    assert_eq!(
        inferred("definition.operation.value.extent"),
        hole.extent.is_some()
    );
    assert!(unread_operands.contains("the end condition of a hole"));
    assert!(unread_operands.contains("the start face of a hole"));
    let bottom = match &hole.shape {
        HoleShape::Bore(bore) => bore.bottom.as_ref(),
        _ => None,
    };
    assert_eq!(
        inferred("definition.operation.value.shape.bottom.value.depth_to"),
        matches!(bottom, Some(HoleBottom::DrillPoint { .. }))
    );
    let owner = &timeline_feature(&timeline, "Sketch2").id;
    let parameter = |name: &str| entries.owned(owner, name).unwrap().clone();
    check(hole, &parameter, [sketch("Sketch1"), sketch("Sketch2")]);
}

const CHILDREN: &str = r#"DissectableChildren="7,8""#;

fn bore(hole: &Hole) -> &Bore {
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("expected bore")
    };
    bore
}

#[test]
fn a_drilled_hole_states_its_profile_by_the_dimensions_of_the_sketch() {
    let profile = [("D1", "&lt;MOD-DIAM&gt;5"), ("D2", "12"), ("D3", "118°")];
    hole(
        CHILDREN,
        &[("D1", "4")],
        &profile,
        None,
        |hole, id, [position, _]| {
            let HolePositions::Points { points, centers } = &hole.positions else {
                panic!("expected points")
            };
            let Picks::Named(picks) = &points.picks else {
                panic!("expected a pick")
            };
            assert_eq!(
                picks.as_slice()[0].target,
                PickTarget::Sketch(position.clone())
            );
            assert_eq!(centers, &Some([CenterSource::Points].into()));
            let bore = bore(hole);
            assert_eq!(bore.diameter, Some(Dimension::Parameter(id("D1"))));
            assert_eq!(bore.head, Some(HoleHead::Plain));
            assert_eq!(
                bore.bottom,
                Some(HoleBottom::DrillPoint {
                    angle: Some(Dimension::Parameter(id("D3"))),
                    depth_to: Some(DepthTo::Shoulder),
                })
            );
            let depth = Limit::Amount(Dimension::Parameter(id("D2")));
            assert_eq!((&hole.extent, &hole.thread), (&Some(depth), &None));
        },
    );
}

#[test]
fn a_profile_uses_the_document_unit_when_its_lengths_have_no_scalar() {
    let profile = [("D1", "&lt;MOD-DIAM&gt;0.2"), ("D2", "0.5"), ("D3", "118°")];
    hole(
        CHILDREN,
        &[],
        &profile,
        Some(cadmpeg_ir::design::units::UnitSymbol::In),
        |hole, id, _| {
            assert_eq!(bore(hole).diameter, Some(Dimension::Parameter(id("D1"))));
            assert_eq!(
                hole.extent,
                Some(Limit::Amount(Dimension::Parameter(id("D2"))))
            );
        },
    );
}

#[test]
fn a_serialized_successor_with_axial_geometry_supplies_the_hole_profile() {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use crate::records::{FeatureInputName, ObjectId};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::math::Point2;

    let ir = part_with_history(
        br#"<Keywords><Feature Name="Hole" id="9"/><Sketch Name="Position" id="7"/><Sketch Name="Profile" id="8"><Dimension Name="Bore">&lt;MOD-DIAM&gt;10.541mm</Dimension><Dimension Name="Depth">31.75mm</Dimension><Dimension Name="Recess">&lt;MOD-DIAM&gt;15.875mm</Dimension><Dimension Name="RecessDepth">12.7mm</Dimension></Sketch></Keywords>"#,
        &[("moHoleWzd_c", "Hole", 9), ("moProfileFeature_c", "Position", 7), ("moProfileFeature_c", "Profile", 8)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let lane = &mut native.feature_input_lanes[0];
    lane.native_payload = vec![0; 300].into();
    let trailer = 6 + "Hole".encode_utf16().count() * 2;
    lane.native_payload[trailer..trailer + 8].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0x40]);
    lane.native_payload[trailer + 8..trailer + 12].copy_from_slice(&9_u32.to_le_bytes());
    lane.native_payload[trailer + 48..trailer + 50].copy_from_slice(&[0, 0xc0]);
    lane.native_payload[trailer + 50..trailer + 54].copy_from_slice(&7_u32.to_le_bytes());
    lane.names = [("Hole", 9, 0), ("Position", 7, 100), ("Profile", 8, 200)]
        .into_iter()
        .enumerate()
        .map(|(ordinal, (name, id, offset))| FeatureInputName {
            id: format!("name-{ordinal}"),
            parent: lane.id.clone(),
            ordinal: u32::try_from(ordinal).unwrap(),
            offset,
            value: name.into(),
            object_id: ObjectId::from_value(id),
        })
        .collect();
    let datums = crate::resolved_features::datums::Datums::default();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
        )
        .unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, &native.feature_histories)
            .unwrap(),
        ..Default::default()
    };
    let mut profile_id = None;
    for name in ["Position", "Profile"] {
        let id = SketchId::mint(format!("synthetic:test:sketch#{name}")).unwrap();
        read.nodes
            .iter_mut()
            .find(|node| node.name.as_deref() == Some(name))
            .unwrap()
            .role = Role::Sketch(Some(id.clone()));
        read.sketches.push(Sketch {
            id: id.clone(),
            name: Some(name.into()),
            configuration: None,
            placement: SketchPlacement::Unresolved {},
            profiles: SketchProfiles::default(),
            native_ref: None,
        });
        if name == "Profile" {
            profile_id = Some(id);
        }
    }
    let profile_id = profile_id.unwrap();
    for (index, (start, end)) in [
        ((0.0, 7.9375), (-12.7, 7.9375)),
        ((-12.7, 7.9375), (-12.7, 5.2705)),
        ((-12.7, 5.2705), (-31.75, 5.2705)),
    ]
    .into_iter()
    .enumerate()
    {
        let geometry = SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(start.0, start.1),
            end: Point2::new(end.0, end.1),
        })
        .unwrap();
        read.sketch_entities.push(SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:entity#{index}")).unwrap(),
            profile_id.clone(),
            geometry,
        ));
    }
    let objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let (timeline, _, _) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let FeatureOperation::Hole(hole) = &timeline_feature(&timeline, "Hole").definition.operation
    else {
        panic!("hole")
    };
    assert!(matches!(hole.extent, Some(Limit::ThroughAll)));
    assert!(matches!(
        &hole.shape,
        HoleShape::Bore(Bore {
            head: Some(HoleHead::Counterbore { .. }),
            ..
        })
    ));
}

#[test]
fn a_threaded_profile_states_the_thread_beside_the_bore() {
    let profile = [
        ("D1", "&lt;MOD-DIAM&gt;4.2"),
        ("D2", "12.4"),
        ("D3", "&lt;MOD-DIAM&gt;5"),
        ("D4", "10"),
        ("D5", "118°"),
    ];
    hole(CHILDREN, &[], &profile, None, |hole, id, _| {
        assert_eq!(bore(hole).diameter, Some(Dimension::Parameter(id("D1"))));
        let thread = hole.thread.as_ref().unwrap();
        assert_eq!(thread.major_diameter, Some(Dimension::Parameter(id("D3"))));
        let length = ThreadLength::Blind(Dimension::Parameter(id("D4")));
        assert_eq!(thread.length, Some(length));
        let depth = Limit::Amount(Dimension::Parameter(id("D2")));
        assert_eq!(hole.extent, Some(depth));
    });
}

#[test]
fn a_counterdrilled_profile_states_the_cone_above_the_recess() {
    let profile = [
        ("D1", "12.4"),
        ("D2", "&lt;MOD-DIAM&gt;5.5"),
        ("D3", "118°"),
        ("D4", "&lt;MOD-DIAM&gt;10.05"),
        ("D5", "90°"),
        ("D6", "5.4"),
        ("D7", "&lt;MOD-DIAM&gt;9.95"),
    ];
    hole(CHILDREN, &[], &profile, None, |hole, id, _| {
        let bore = bore(hole);
        assert_eq!(
            bore.head,
            Some(HoleHead::Counterbore {
                diameter: Some(Dimension::Parameter(id("D7"))),
                depth: Some(Dimension::Parameter(id("D6"))),
            })
        );
        let chamfer = bore.near_chamfer.as_ref().unwrap();
        assert_eq!(chamfer.diameter, Some(Dimension::Parameter(id("D4"))));
        assert_eq!(chamfer.angle, Some(Dimension::Parameter(id("D5"))));
    });
}

#[test]
fn a_profile_of_another_form_is_revolved() {
    let profile = [
        ("D1", "&lt;MOD-DIAM&gt;5"),
        ("D2", "&lt;MOD-DIAM&gt;9"),
        ("D3", "3"),
    ];
    hole(CHILDREN, &[], &profile, None, |hole, _, [_, profile]| {
        let HoleShape::Revolved(picks) = &hole.shape else {
            panic!("expected a revolved profile")
        };
        let Picks::Named(picks) = &picks.picks else {
            panic!("expected a pick")
        };
        assert_eq!(
            picks.as_slice()[0].target,
            PickTarget::Sketch(profile.clone())
        );
        assert_eq!(hole.extent, None);
    });
}

#[test]
fn a_hole_of_no_established_sketch_leaves_its_positions_and_shape_unread() {
    hole("", &[("D1", "4")], &[("D1", "6")], None, |hole, _, _| {
        let HolePositions::Points { points, centers } = &hole.positions else {
            panic!("expected points")
        };
        assert_eq!((&points.picks, centers), (&Picks::Unread, &None));
        assert_eq!(bore(hole).diameter, None);
        assert_eq!(hole.extent, None);
    });
}

#[test]
fn a_hole_states_its_own_diameter_and_end_condition() {
    for through in [false, true] {
        let end = if through {
            r#" EndCondition="ThroughAll""#
        } else {
            ""
        };
        let history = format!(
            r#"<Keywords Name="Part"><Hole Name="Drill" id="9" Face="face:4"{end}><Dimension Name="Diameter">4mm</Dimension><Dimension Name="Depth">5mm</Dimension></Hole></Keywords>"#
        );
        let ir = part_with_history(history.as_bytes(), &[("moHoleWzd_c", "Drill", 9)]);
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Drill"))
            .unwrap();
        let parameter = |name: &str| {
            ir.design
                .parameters
                .iter()
                .find(|parameter| {
                    parameter
                        .name
                        .as_ref()
                        .is_some_and(|value| value.as_str() == name)
                })
                .unwrap()
                .id
                .clone()
        };
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole")
        };
        let HoleShape::Bore(bore) = &hole.shape else {
            panic!("bore")
        };
        let Picks::Named(faces) = &hole.start.as_ref().unwrap().picks else {
            panic!("start face")
        };
        let [face] = faces.as_slice() else {
            panic!("one start face")
        };
        assert!(
            matches!(&face.native.as_ref().unwrap().value, cadmpeg_ir::design::names::NativeNameValue::Text(name) if name.as_str() == "face:4")
        );
        assert_eq!(
            bore.diameter,
            Some(Dimension::Parameter(parameter("Diameter")))
        );
        if through {
            assert_eq!(hole.extent, Some(Limit::ThroughAll));
        } else {
            assert_eq!(
                hole.extent,
                Some(Limit::Amount(Dimension::Parameter(parameter("Depth"))))
            );
        }
    }
}

#[test]
fn a_hole_states_its_explicit_recess_and_drill_point() {
    use cadmpeg_ir::design::ops::dressup::{HoleBottom, HoleHead};
    for (dimensions, counterbore) in [
        (
            r#"<Dimension Name="CounterboreDiameter">8mm</Dimension><Dimension Name="CounterboreDepth">2mm</Dimension><Dimension Name="DrillPointAngle">120deg</Dimension>"#,
            true,
        ),
        (
            r#"<Dimension Name="CountersinkDiameter">8mm</Dimension><Dimension Name="CountersinkAngle">90deg</Dimension>"#,
            false,
        ),
    ] {
        let history = format!(
            r#"<Keywords Name="Part"><Hole Name="Drill" id="9"><Dimension Name="Diameter">4mm</Dimension>{dimensions}</Hole></Keywords>"#
        );
        let ir = part_with_history(history.as_bytes(), &[("moHoleWzd_c", "Drill", 9)]);
        let feature = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Drill"))
            .unwrap();
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole")
        };
        let HoleShape::Bore(bore) = &hole.shape else {
            panic!("bore")
        };
        if counterbore {
            assert!(matches!(
                &bore.head,
                Some(HoleHead::Counterbore {
                    diameter: Some(_),
                    depth: Some(_)
                })
            ));
            assert!(matches!(
                &bore.bottom,
                Some(HoleBottom::DrillPoint { angle: Some(_), .. })
            ));
        } else {
            assert!(
                matches!(&bore.head, Some(HoleHead::Countersink(cone)) if cone.diameter.is_some() && cone.angle.is_some())
            );
        }
    }
}

#[test]
fn a_hole_states_its_explicit_thread() {
    use cadmpeg_ir::design::ops::dressup::ThreadLength;
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Hole Name="Drill" id="9"><Dimension Name="Diameter">4mm</Dimension><Dimension Name="ThreadMajorDiameter">5mm</Dimension><Dimension Name="ThreadDepth">6mm</Dimension><Dimension Name="ThreadPitch">1mm</Dimension><Dimension Name="DrillPointAngle">120deg</Dimension></Hole></Keywords>"#,
        &[("moHoleWzd_c", "Drill", 9)],
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Drill"))
        .unwrap();
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    let thread = hole.thread.as_ref().unwrap();
    assert!(thread.major_diameter.is_some());
    assert!(matches!(thread.length, Some(ThreadLength::Blind(_))));
    assert!(thread.pitch.is_some());
}

#[test]
fn a_hole_keeps_an_explicit_position_and_direction() {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Hole Name="Drill" id="9" Position="1mm,2mm,3mm" Direction="0,0,-2"><Dimension Name="Diameter">4mm</Dimension></Hole></Keywords>"#,
        &[("moHoleWzd_c", "Drill", 9)],
    );
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Drill"))
        .unwrap();
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    let HolePositions::Placed(positions) = &hole.positions else {
        panic!("placed hole")
    };
    let [position] = positions.as_slice() else {
        panic!("one position")
    };
    assert_eq!(
        position.resolved.unwrap().get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    let direction = hole.direction.as_ref().unwrap().resolved.unwrap();
    assert_eq!(
        cadmpeg_ir::math::Vector3::from(direction),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)
    );
    super::assert_no_design_findings(&ir);
}

#[test]
fn a_hole_follows_the_sketches_of_its_positions_and_its_profile() {
    let ir = part_with_history(
        br#"<Keywords Name="Part">
            <Feature Name="Hole1" id="9" DissectableChildren="7,8"/>
            <Sketch Name="Sketch1" id="7"><Dimension Name="D1">4</Dimension></Sketch>
            <Sketch Name="Sketch2" id="8">
                <Dimension Name="D1">&lt;MOD-DIAM&gt;5</Dimension>
                <Dimension Name="D2">12</Dimension>
            </Sketch>
        </Keywords>"#,
        &[
            ("moProfileFeature_c", "Sketch1", 7),
            ("moProfileFeature_c", "Sketch2", 8),
            ("moHoleWzd_c", "Hole1", 9),
        ],
    );
    let [Container::Ordered { members, .. }] = ir.design.containers.as_slice() else {
        panic!("expected one timeline")
    };
    let position = |name: &str| {
        let mut features = ir.design.features.iter();
        let feature = features
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        members
            .iter()
            .position(|member| *member == Member::Feature(feature.id.clone()))
            .unwrap()
    };
    assert!(position("Sketch1") < position("Sketch2"));
    assert!(position("Sketch2") < position("Hole1"));
}

fn thread(dimensions: &[(&str, &str)], check: impl FnOnce(&Thread, &dyn Fn(&str) -> ParameterId)) {
    dressed(
        ("Feature", "moCosmeticThread_c"),
        dimensions,
        |_| Vec::new(),
        |feature, id, typed| {
            unread(feature, typed);
            let FeatureOperation::Thread(thread) = &feature.definition.operation else {
                panic!("expected thread")
            };
            assert_eq!(thread.face.picks, Picks::Unread);
            assert_eq!(thread.spec.modeled, Some(Dimension::Literal(false)));
            check(thread, id);
        },
    );
}

/// The specification's cosmetic thread (§2): the diameter-displayed dimension
/// is the nominal diameter, and a length dimension selects a blind thread.
#[test]
fn a_cosmetic_thread_states_its_diameter_and_its_length() {
    thread(&[("D1", "6"), ("D2", "&lt;MOD-DIAM&gt;8")], |thread, id| {
        let diameter = Dimension::Parameter(id("D2"));
        assert_eq!(thread.spec.major_diameter, Some(diameter));
        let length = ThreadLength::Blind(Dimension::Parameter(id("D1")));
        assert_eq!(thread.spec.length, Some(length));
    });
    thread(&[("M", "&lt;MOD-DIAM&gt;8")], |thread, id| {
        let diameter = Dimension::Parameter(id("M"));
        assert_eq!(thread.spec.major_diameter, Some(diameter));
        assert_eq!(thread.spec.length, Some(ThreadLength::Full));
    });
    thread(&[], |thread, _| {
        assert_eq!(thread.spec.major_diameter, None);
    });
}

#[test]
fn a_thread_requires_its_face_selections_to_agree() {
    for same in [true, false] {
        dressed(
            ("Feature", "moCosmeticThread_c"),
            &[],
            |record| {
                let mut lane = EdgeLane::new().lane();
                lane.surface_selections = [7, if same { 7 } else { 9 }]
                    .into_iter()
                    .zip(0_u32..)
                    .map(|(local, ordinal)| FeatureInputSurfaceSelection {
                        id: format!("face:{ordinal}"),
                        parent: "lane".into(),
                        ordinal,
                        offset: u64::from(ordinal),
                        selector: 0,
                        kind: FeatureInputSurfaceSelectionKind::Component,
                        object_name_ref: "name".into(),
                        feature_ref: record.into(),
                        producer_feature_refs: Vec::new(),
                        terminal_feature_ref: None,
                        components: vec![FeatureInputComponentPathEntry {
                            instance: Some(1),
                            type_signature: [0; 12].into(),
                            local_id: Some(local),
                        }],
                    })
                    .collect();
                vec![lane]
            },
            |feature, _, typed| {
                let FeatureOperation::Thread(thread) = &feature.definition.operation else {
                    panic!("thread")
                };
                if same {
                    let Picks::Named(picks) = &thread.face.picks else {
                        panic!("face")
                    };
                    assert_eq!(picks.as_slice().len(), 1);
                } else {
                    assert_eq!(thread.face.picks, Picks::Unread);
                    assert_eq!(named_natively(feature, typed), 0);
                }
            },
        );
    }
}

#[test]
fn a_thread_uses_the_face_of_its_active_configuration() {
    use cadmpeg_ir::design::names::NativeNameValue;
    use cadmpeg_ir::design::selection::NativeOwner;
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Producer" id="10"/><Feature Name="Thread1" id="20"/></Keywords>"#,
        &[("moExtrusion_c", "Producer", 10), ("moCosmeticThread_c", "Thread1", 20)],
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
    let (producer, thread) = (record("Producer"), record("Thread1"));
    native.feature_input_lanes = [("0", 7), ("1", 9)]
        .into_iter()
        .map(|(configuration, local)| {
            let mut lane = EdgeLane::new().lane();
            lane.id = format!("lane:{configuration}");
            lane.configuration = Some(configuration.into());
            lane.surface_selections.push(FeatureInputSurfaceSelection {
                id: format!("face:{configuration}"),
                parent: lane.id.clone(),
                ordinal: 0,
                offset: 0,
                selector: 0,
                kind: FeatureInputSurfaceSelectionKind::Component,
                object_name_ref: "name".into(),
                feature_ref: thread.clone(),
                producer_feature_refs: vec![producer.clone()],
                terminal_feature_ref: Some(producer.clone()),
                components: vec![FeatureInputComponentPathEntry {
                    instance: Some(1),
                    type_signature: [0; 12].into(),
                    local_id: Some(local),
                }],
            });
            lane
        })
        .collect();
    for (configuration, suffix) in [(0, ":7"), (1, ":9")] {
        let (timeline, _, typed) = typed_timeline_of(&ir, &native, Some(configuration));
        let producer = &timeline_feature(&timeline, "Producer").id;
        let feature = timeline_feature(&timeline, "Thread1");
        let FeatureOperation::Thread(thread) = &feature.definition.operation else {
            panic!("thread")
        };
        let Picks::Named(picks) = &thread.face.picks else {
            panic!("face")
        };
        let [pick] = picks.as_slice() else {
            panic!("one face")
        };
        assert_eq!(
            pick.target,
            PickTarget::Native {
                within: Some(NativeOwner::Feature(producer.clone()))
            }
        );
        assert!(
            matches!(&pick.native.as_ref().unwrap().value, NativeNameValue::Text(path) if path.as_str().ends_with(suffix))
        );
        assert!(typed
            .named
            .contains(&(producer.clone(), feature.id.clone())));
    }
}

/// The faces of a thread that shows no diameter are of one hole, or of two
/// whose profiles state threads of one diameter or of two.
#[test]
fn a_cosmetic_thread_takes_the_diameter_that_its_holes_agree_on() {
    for (holes, second, agreed) in [
        (["Hole7", "Hole7"], "5", false),
        (["Hole7", "Hole8"], "5", true),
        (["Hole7", "Hole8"], "6", false),
    ] {
        let profile = |source: u32, major: &str| {
            let dimensions = [
                ("D1", "&lt;MOD-DIAM&gt;4.2"),
                ("D2", "12.4"),
                ("D3", &["&lt;MOD-DIAM&gt;", major].concat()),
                ("D4", "10"),
                ("D5", "118°"),
            ]
            .map(|(name, text)| {
                let unit = if text.ends_with('°') { "" } else { "mm" };
                format!(r#"<Dimension Name="{name}">{text}{unit}</Dimension>"#)
            })
            .concat();
            format!(
                r#"<Sketch Name="Sketch{source}" id="{source}">{dimensions}</Sketch><Feature Name="Hole{source}" id="{hole}" DissectableChildren="{source}"/>"#,
                hole = source + 10,
            )
        };
        let history = [
            r#"<Keywords Name="Part">"#,
            &profile(7, "5"),
            &profile(8, second),
            r#"<Feature Name="Thread1" id="30"/></Keywords>"#,
        ]
        .concat();
        let ir = part_with_history(
            history.as_bytes(),
            &[
                ("moProfileFeature_c", "Sketch7", 7),
                ("moHoleWzd_c", "Hole7", 17),
                ("moProfileFeature_c", "Sketch8", 8),
                ("moHoleWzd_c", "Hole8", 18),
                ("moCosmeticThread_c", "Thread1", 30),
            ],
        );
        let mut native = crate::test_support::native::load_under(
            ir.native.namespace("sldprt").unwrap(),
            cadmpeg_core::decode::ResourceLimits::default(),
            ir.tolerances.linear,
        )
        .unwrap();
        let record = |name: &str| {
            let records = &native.feature_histories[0].features;
            let record = records.iter().find(|record| record.name == name);
            record.unwrap().id.clone()
        };
        let mut lane = EdgeLane::new().lane();
        lane.surface_selections = holes
            .into_iter()
            .zip(0..)
            .map(|(hole, ordinal)| FeatureInputSurfaceSelection {
                id: format!("face:{ordinal}"),
                parent: "lane".into(),
                ordinal,
                offset: u64::from(ordinal),
                selector: 0,
                kind: FeatureInputSurfaceSelectionKind::Component,
                object_name_ref: "name".into(),
                feature_ref: record("Thread1"),
                producer_feature_refs: Vec::new(),
                terminal_feature_ref: Some(record(hole)),
                components: vec![FeatureInputComponentPathEntry {
                    instance: Some(1),
                    type_signature: [0; 12].into(),
                    local_id: Some(ordinal),
                }],
            })
            .collect();
        native.feature_input_lanes = vec![lane];
        let (timeline, entries, typed) = typed_timeline(&ir, &native);
        let feature = timeline_feature(&timeline, "Thread1");
        let FeatureOperation::Thread(thread) = &feature.definition.operation else {
            panic!("expected thread")
        };
        unread(feature, &typed);
        let drawn = entries.owned(&timeline_feature(&timeline, "Sketch7").id, "D3");
        let expected = if agreed {
            PositiveLength::new(5.0).map(Dimension::Literal)
        } else {
            drawn
                .filter(|_| holes[0] == holes[1])
                .cloned()
                .map(Dimension::Parameter)
        };
        assert_eq!(thread.spec.major_diameter, expected, "{holes:?} {second}");
        let chosen = typed.operations.iter().any(|note| {
            note.message
                .contains("which of several equal dimensions a size of a hole is")
        });
        assert_eq!(chosen, agreed);
    }
}

#[test]
fn spatial_hole_positions_name_only_uniquely_owned_points() {
    use crate::design_read::nodes::Role;
    use crate::design_read::spatial_sketches::{
        SpatialSketch, SpatialSketchEntity, SpatialSketchGeometry, SpatialSketchGeometryDefinition,
    };
    use crate::records::{SketchInputEntity, SketchInputKind};
    use cadmpeg_ir::design::ids::{SpatialSketchEntityId, SpatialSketchId};
    use cadmpeg_ir::math::Point3;

    fn positions(
        (missing, duplicate, other_configuration, indexed): (bool, bool, bool, bool),
        helper: Option<crate::design_read::sketches::Helper>,
    ) -> Picks<cadmpeg_ir::design::selection::Ordered> {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Sketch Name="Position" id="7"/><Feature Name="Hole1" id="9"/></Keywords>"#,
            &[("mo3DProfileFeature_c", "Position", 7), ("moHoleWzd_c", "Hole1", 9)],
        );
        let mut native = crate::test_support::native::load_under(
            ir.native.namespace("sldprt").unwrap(),
            cadmpeg_core::decode::ResourceLimits::default(),
            ir.tolerances.linear,
        )
        .unwrap();
        let position_id = native
            .feature_histories
            .iter()
            .flat_map(|h| &h.features)
            .find(|feature| feature.name == "Position")
            .unwrap()
            .id
            .clone();
        let hole_id = native
            .feature_histories
            .iter()
            .flat_map(|h| &h.features)
            .find(|feature| feature.name == "Hole1")
            .unwrap()
            .id
            .clone();
        let lane = native.feature_input_lanes.first_mut().unwrap();
        lane.configuration = Some("0".into());
        let mut marker = SketchInputEntity::new(
            "synthetic:test:marker#point",
            "lane",
            0,
            0,
            SketchInputKind::Point,
        )
        .with_test_identity(indexed.then_some(1), None);
        marker.feature_ref = Some(position_id.clone());
        let marker_id = marker.id().to_owned();
        lane.sketch_entities.push(marker);
        if helper.is_some() {
            let mut extra = SketchInputEntity::new(
                "synthetic:test:marker#helper",
                "lane",
                2,
                2,
                SketchInputKind::Point,
            )
            .with_test_identity(Some(2), None);
            extra.feature_ref = Some(position_id.clone());
            lane.sketch_entities.push(extra);
        }
        let mut anchor = SketchInputEntity::new(
            "synthetic:test:marker#anchor",
            "lane",
            1,
            1,
            SketchInputKind::Point,
        )
        .with_test_identity(None, None);
        anchor.feature_ref = Some(position_id.clone());
        lane.sketch_entities.push(anchor);
        if other_configuration {
            let mut other = lane.clone();
            other.id = "other-lane".into();
            other.configuration = Some("1".into());
            native.feature_input_lanes.push(other);
        }
        let datums = crate::resolved_features::datums::Datums::default();
        let mut read = crate::design_read::DesignRead {
            nodes: crate::design_read::nodes::read(
                &native.feature_histories,
                &datums,
                &native.feature_input_lanes,
            )
            .unwrap(),
            ..Default::default()
        };
        let spatial = SpatialSketchId::mint("synthetic:test:spatial-sketch#position").unwrap();
        read.nodes
            .iter_mut()
            .find(|node| node.name.as_deref() == Some("Position"))
            .unwrap()
            .role = Role::SpatialSketch(Some(spatial.clone()));
        read.spatial_sketches.push(SpatialSketch {
            id: spatial.clone(),
            name: Some("Position".into()),
            configuration: Some("0".into()),
            native_ref: None,
        });
        let geometry = SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Point {
            position: Point3::new(1.0, 2.0, 3.0),
        })
        .unwrap();
        if !missing {
            read.spatial_sketch_entities.push(
                SpatialSketchEntity::new(
                    SpatialSketchEntityId::mint("synthetic:test:spatial-entity#point").unwrap(),
                    spatial.clone(),
                    geometry.clone(),
                )
                .with_native_ref(Some(marker_id.clone())),
            );
        }
        if helper.is_some() {
            let mut entity = SpatialSketchEntity::new(
                SpatialSketchEntityId::mint("synthetic:test:spatial-entity#helper").unwrap(),
                spatial.clone(),
                geometry.clone(),
            )
            .with_native_ref(Some("synthetic:test:marker#helper".into()));
            entity.helper = helper;
            read.spatial_sketch_entities.push(entity);
        }
        if duplicate {
            read.spatial_sketch_entities.push(
                SpatialSketchEntity::new(
                    SpatialSketchEntityId::mint("synthetic:test:spatial-entity#duplicate").unwrap(),
                    spatial.clone(),
                    geometry.clone(),
                )
                .with_native_ref(Some(marker_id)),
            );
        }
        read.spatial_sketch_entities.push(
            SpatialSketchEntity::new(
                SpatialSketchEntityId::mint("synthetic:test:spatial-entity#anchor").unwrap(),
                spatial,
                geometry,
            )
            .with_construction(true)
            .with_native_ref(Some("synthetic:test:marker#anchor".into())),
        );
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        let record = native
            .feature_histories
            .iter()
            .flat_map(|h| &h.features)
            .find(|feature| feature.id == position_id)
            .unwrap();
        objects.hole_positions.insert(hole_id, record);
        let (timeline, _, _) = typed_timeline_with_read(&ir, &native, None, objects, &read);
        let FeatureOperation::Hole(hole) =
            &timeline_feature(&timeline, "Hole1").definition.operation
        else {
            panic!("hole")
        };
        let HolePositions::Points { points, centers } = &hole.positions else {
            panic!("points")
        };
        assert_eq!(*centers, None);
        points.picks.clone()
    }

    use crate::design_read::sketches::Helper;
    let Picks::Named(points) = positions((false, false, false, true), None) else {
        panic!("named point")
    };
    assert!(
        matches!(&points.as_slice()[0].target, PickTarget::SpatialSketchEntity(id) if id.as_str() == "synthetic:test:spatial-entity#point")
    );
    assert_eq!(positions((true, false, false, true), None), Picks::Unread);
    assert_eq!(positions((false, true, false, true), None), Picks::Unread);
    assert_eq!(
        positions((false, false, true, true), None),
        Picks::Named(points.clone())
    );
    assert_eq!(positions((false, false, false, false), None), Picks::Unread);
    for helper in [Helper::Stated, Helper::PointType(8)] {
        assert_eq!(
            positions((false, false, false, true), Some(helper)),
            Picks::Named(points.clone()),
            "{helper:?} is no position"
        );
    }
    let Picks::Named(with_six) = positions((false, false, false, true), Some(Helper::PointType(6)))
    else {
        panic!("named points")
    };
    assert_eq!(
        with_six.as_slice().len(),
        2,
        "a point record of type 6 is a position"
    );
}

#[test]
fn a_planar_hole_position_ignores_an_unindexed_anchor() {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
    use crate::records::{SketchInputEntity, SketchInputKind};
    let ir = part_with_history(
        br#"<Keywords><Sketch Name="Position" id="7"/><Feature Name="Hole1" id="9"/></Keywords>"#,
        &[
            ("moProfileFeature_c", "Position", 7),
            ("moHoleWzd_c", "Hole1", 9),
        ],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let records = &native.feature_histories[0].features;
    let position_id = records
        .iter()
        .find(|record| record.name == "Position")
        .unwrap()
        .id
        .clone();
    let hole_id = records
        .iter()
        .find(|record| record.name == "Hole1")
        .unwrap()
        .id
        .clone();
    let mut lane = EdgeLane::new().lane();
    lane.configuration = None;
    let mut anchor = SketchInputEntity::new(
        "synthetic:test:marker#anchor",
        &lane.id,
        0,
        0,
        SketchInputKind::Point,
    )
    .with_test_identity(None, None);
    anchor.feature_ref = Some(position_id.clone());
    lane.sketch_entities.push(anchor);
    native.feature_input_lanes = vec![lane];
    let datums = crate::resolved_features::datums::Datums::default();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
        )
        .unwrap(),
        ..Default::default()
    };
    let id = SketchId::mint("synthetic:test:sketch#position").unwrap();
    read.nodes
        .iter_mut()
        .find(|node| node.native_ref == position_id)
        .unwrap()
        .role = Role::Sketch(Some(id.clone()));
    read.sketches.push(Sketch {
        id: id.clone(),
        name: Some("Position".into()),
        configuration: None,
        placement: SketchPlacement::Unresolved {},
        profiles: SketchProfiles::default(),
        native_ref: None,
    });
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let position = native.feature_histories[0]
        .features
        .iter()
        .find(|record| record.id == position_id)
        .unwrap();
    objects.hole_positions.insert(hole_id, position);
    let (timeline, _, _) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let FeatureOperation::Hole(hole) = &timeline_feature(&timeline, "Hole1").definition.operation
    else {
        panic!("hole")
    };
    let HolePositions::Points { points, .. } = &hole.positions else {
        panic!("positions")
    };
    assert!(
        matches!(&points.picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(sketch) if sketch == &id))
    );
}

#[test]
fn a_planar_hole_keeps_its_sketch_when_an_indexed_marker_names_no_point() {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use crate::records::{SketchInputEntity, SketchInputKind};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::math::Point2;

    fn positions(shared: usize) -> (Picks<cadmpeg_ir::design::selection::Ordered>, SketchId) {
        let ir = part_with_history(
            br#"<Keywords><Sketch Name="Position" id="7"/><Feature Name="Hole1" id="9"/></Keywords>"#,
            &[
                ("moProfileFeature_c", "Position", 7),
                ("moHoleWzd_c", "Hole1", 9),
            ],
        );
        let mut native = crate::test_support::native::load_under(
            ir.native.namespace("sldprt").unwrap(),
            cadmpeg_core::decode::ResourceLimits::default(),
            ir.tolerances.linear,
        )
        .unwrap();
        let records = &native.feature_histories[0].features;
        let position_id = records
            .iter()
            .find(|record| record.name == "Position")
            .unwrap()
            .id
            .clone();
        let hole_id = records
            .iter()
            .find(|record| record.name == "Hole1")
            .unwrap()
            .id
            .clone();
        let mut lane = EdgeLane::new().lane();
        lane.configuration = None;
        let marker_id = "synthetic:test:marker#indexed";
        let mut marker = SketchInputEntity::new(marker_id, &lane.id, 0, 0, SketchInputKind::Point)
            .with_test_identity(Some(4), None);
        marker.feature_ref = Some(position_id.clone());
        lane.sketch_entities.push(marker);
        native.feature_input_lanes = vec![lane];
        let datums = crate::resolved_features::datums::Datums::default();
        let mut read = crate::design_read::DesignRead {
            nodes: crate::design_read::nodes::read(
                &native.feature_histories,
                &datums,
                &native.feature_input_lanes,
            )
            .unwrap(),
            ..Default::default()
        };
        let id = SketchId::mint("synthetic:test:sketch#position").unwrap();
        read.nodes
            .iter_mut()
            .find(|node| node.native_ref == position_id)
            .unwrap()
            .role = Role::Sketch(Some(id.clone()));
        read.sketches.push(Sketch {
            id: id.clone(),
            name: Some("Position".into()),
            configuration: None,
            placement: SketchPlacement::Unresolved {},
            profiles: SketchProfiles::default(),
            native_ref: None,
        });
        let point = |name: &str, native: &str| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:entity#{name}")).unwrap(),
                id.clone(),
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(1.0, 2.0),
                })
                .unwrap(),
            )
            .with_native_ref(Some(native.into()))
        };
        if shared == 0 {
            read.sketch_entities
                .push(point("seat", "synthetic:test:marker#seat"));
        }
        for index in 0..shared {
            read.sketch_entities
                .push(point(&index.to_string(), marker_id));
        }
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        let position = native.feature_histories[0]
            .features
            .iter()
            .find(|record| record.id == position_id)
            .unwrap();
        objects.hole_positions.insert(hole_id, position);
        let (timeline, _, _) = typed_timeline_with_read(&ir, &native, None, objects, &read);
        let FeatureOperation::Hole(hole) =
            &timeline_feature(&timeline, "Hole1").definition.operation
        else {
            panic!("hole")
        };
        let HolePositions::Points { points, .. } = &hole.positions else {
            panic!("positions")
        };
        (points.picks.clone(), id)
    }

    let sketch_of = |picks: &Picks<_>, sketch: &SketchId| matches!(picks, Picks::Named(picks) if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(id) if id == sketch));
    let (none, sketch) = positions(0);
    assert!(sketch_of(&none, &sketch), "a marker that names no point");
    let (one, sketch) = positions(1);
    assert!(sketch_of(&one, &sketch), "a marker that names one point");
    assert_eq!(positions(2).0, Picks::Unread);
}

#[test]
fn an_unknown_hole_end_condition_does_not_use_the_depth_as_its_limit() {
    let history = br#"<Keywords Name="Part"><Hole Name="Drill" id="9" EndCondition="UpToSurface"><Dimension Name="Diameter">4mm</Dimension><Dimension Name="Depth">5mm</Dimension></Hole></Keywords>"#;
    let ir = part_with_history(history, &[("moHoleWzd_c", "Drill", 9)]);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Drill"))
        .unwrap();
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    assert!(hole.extent.is_none());
    assert!(hole.start.is_none());
    assert!(matches!(&hole.shape, HoleShape::Bore(bore) if bore.diameter.is_some()));
}

#[test]
fn a_hole_uses_only_one_face_of_its_position_sketch() {
    for count in [0, 1, 2] {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Sketch Name="Sketch1" id="7"/><Sketch Name="Sketch2" id="8"><Dimension Name="D1">&lt;MOD-DIAM&gt;5</Dimension></Sketch><Feature Name="Hole1" id="9" DissectableChildren="7,8"/></Keywords>"#,
            &[
                ("moProfileFeature_c", "Sketch1", 7),
                ("moProfileFeature_c", "Sketch2", 8),
                ("moHoleWzd_c", "Hole1", 9),
            ],
        );
        let mut native = crate::test_support::native::load_under(
            ir.native.namespace("sldprt").unwrap(),
            cadmpeg_core::decode::ResourceLimits::default(),
            ir.tolerances.linear,
        )
        .unwrap();
        let history = &native.feature_histories[0];
        let id = |name: &str| {
            history
                .features
                .iter()
                .find(|feature| feature.name == name)
                .unwrap()
                .id
                .clone()
        };
        let position = id("Sketch1");
        let profile = id("Sketch2");
        let mut lane = EdgeLane::new().lane();
        lane.surface_selections = (0..=count)
            .map(|ordinal| FeatureInputSurfaceSelection {
                id: format!("face:{ordinal}"),
                parent: "lane".into(),
                ordinal,
                offset: u64::from(ordinal),
                selector: 0,
                kind: FeatureInputSurfaceSelectionKind::Component,
                object_name_ref: "name".into(),
                feature_ref: if ordinal == count {
                    profile.clone()
                } else {
                    position.clone()
                },
                producer_feature_refs: Vec::new(),
                terminal_feature_ref: None,
                components: vec![FeatureInputComponentPathEntry {
                    instance: Some(1),
                    type_signature: [0; 12].into(),
                    local_id: Some(7 + ordinal),
                }],
            })
            .collect();
        native.feature_input_lanes = vec![lane];
        let (timeline, _, typed) = typed_timeline(&ir, &native);
        let feature = timeline_feature(&timeline, "Hole1");
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole")
        };
        assert_eq!(hole.start.is_some(), count == 1);
        if let Some(start) = &hole.start {
            let Picks::Named(picks) = &start.picks else {
                panic!("start face")
            };
            assert_eq!(picks.as_slice().len(), 1);
            assert!(matches!(
                picks.as_slice()[0].target,
                PickTarget::Native { .. }
            ));
            assert_eq!(named_natively(feature, &typed), 1);
        } else {
            assert!(unread(feature, &typed).contains("the start face of a hole"));
        }
    }
}

fn hole_case_setup(
    keywords: &str,
    classes: &[(&str, &str, u32)],
) -> (cadmpeg_ir::document::CadIr, crate::native::SldprtNative) {
    let ir = part_with_history(keywords.as_bytes(), classes);
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    (ir, native)
}

fn hole_name_record(
    lane_id: &str,
    ordinal: u32,
    offset: u64,
    value: &str,
    object_id: u32,
) -> crate::records::FeatureInputName {
    crate::records::FeatureInputName {
        id: format!("name-{ordinal}"),
        parent: lane_id.to_owned(),
        ordinal,
        offset,
        object_id: Some(crate::records::ObjectId::Id(
            crate::brep::feature_source::FeatureSourceId::try_from(object_id).unwrap(),
        )),
        value: value.to_owned(),
    }
}

fn project_hole_with_witnessed<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    histories: &[crate::records::FeatureHistory],
    lane: crate::records::FeatureInputLane,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    witnessed: crate::design_v11::Witnessed<'_>,
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    project_hole_on_planes(
        ir,
        histories,
        lane,
        persistent_faces,
        witnessed,
        std::collections::HashMap::new(),
    )
}

/// [`project_hole_with_witnessed`] where the lane's plane table is
/// `plane_frames`.
fn project_hole_on_planes<'a>(
    ir: &cadmpeg_ir::document::CadIr,
    histories: &[crate::records::FeatureHistory],
    lane: crate::records::FeatureInputLane,
    persistent_faces: &'a [crate::brep::attrib::NativeIdentity<cadmpeg_ir::ids::FaceId>],
    witnessed: crate::design_v11::Witnessed<'_>,
    plane_frames: std::collections::HashMap<
        u32,
        crate::resolved_features::curves::SketchPlaneFrame,
    >,
) -> (super::super::tree::Timeline, super::super::typed::Typed<'a>) {
    let lanes = [lane];
    let persistent = crate::design_v11::Persistent {
        faces: persistent_faces,
        wrapped: &[],
        bodies: &[],
    };
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut stated = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(histories, &datums, &lanes).unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, histories).unwrap(),
        ..Default::default()
    };
    if let Some(node) = stated
        .nodes
        .iter_mut()
        .find(|node| node.name.as_deref() == Some("Sketch1"))
    {
        let sketch_id = SketchId::mint("sldprt:model:sketch#test:Sketch1").unwrap();
        node.role = crate::design_read::nodes::Role::Sketch(Some(sketch_id.clone()));
        stated.sketches.push(crate::design_read::sketches::Sketch {
            id: sketch_id,
            name: Some("Sketch1".into()),
            configuration: Some("0".into()),
            placement: crate::design_read::sketches::SketchPlacement::Unresolved {},
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: None,
        });
    }
    let mut timeline = super::super::tree::timeline(histories).unwrap();
    let mut entries =
        super::super::parameters::Entries::new(histories, histories, &timeline).unwrap();
    entries.hold(&super::super::parameters::Readings::new(
        super::super::parameters::Decoded::new(
            &stated.parameters,
            &lanes,
            &crate::resolved_features::assembly::ConfigurationMaps::new(),
        ),
        ir.model
            .product_definitions
            .first()
            .and_then(|definition| definition.units.as_ref().map(|units| units.length)),
        None,
        std::collections::HashMap::new(),
    ));
    let mut objects = super::super::read::objects::Objects::read(
        &ctx,
        &[],
        histories,
        &lanes,
        None,
        witnessed,
        None,
    )
    .unwrap();
    if let (Some(hole_rec), Some(pos_rec)) = (
        histories[0].features.iter().find(|f| f.name == "Hole1"),
        histories[0].features.iter().find(|f| f.name == "Sketch1"),
    ) {
        objects.hole_positions.insert(hole_rec.id.clone(), pos_rec);
    }
    objects
        .plane_frames
        .insert(lanes[0].id.clone(), plane_frames);
    let hops = super::super::read::selections::Hops::read(
        &lanes,
        histories,
        witnessed.exact_profiles,
        None,
        persistent,
        Some(0),
        &mut Vec::new(),
    );
    let datums = crate::resolved_features::datums::Datums::default();
    let read = super::super::read::Read::new(
        histories,
        &lanes,
        &datums,
        &datums,
        hops,
        objects,
        ir.tolerances.angular.get(),
    );
    let scope = super::super::typed::Scope {
        ctx: &ctx,
        definition: &ir.design.scopes[0].definition,
        outside_profile: &std::collections::HashSet::new(),
        geometry: &ir.geometry,
        linear: ir.tolerances.linear.get(),
        configured: &[],
        active: None,
        built: None,
        sheet: crate::design_v11::sheet_metal::Inputs::default(),
    };
    let typed = super::super::typed::project(
        &ir.model.tessellations,
        &stated,
        &read,
        &mut timeline,
        &entries,
        &scope,
        persistent,
    )
    .expect("project hole fixture");
    (timeline, typed)
}

#[test]
fn hole_start_resolves_walked_plane_face_without_datum_fallback() {
    use crate::brep::attrib::NativeIdentity;
    use crate::carchive::reader::{
        PlaneObject, SketchPlanePointer, WalkedFaceHop, WalkedFaceReference,
    };
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Front" id="2"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Front", 2),
        ("moExtrusion_c", "Boss", 5),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_planes(
        &lane.id,
        vec![SketchPlanePointer {
            site: 260,
            plane: Some(PlaneObject {
                start: 150,
                end: 250,
                feature: Some(2),
            }),
        }],
    );
    exact.insert_face_details(
        &lane.id,
        vec![WalkedFaceReference {
            start: 180,
            end: 245,
            marker: 202,
            hops: vec![WalkedFaceHop {
                class: "moFromSktEntSurfIdRep_c".into(),
                fid: 5,
                ts: 1_500_000_000,
                own: vec![3, 0, 0, 0],
            }],
        }],
        std::collections::HashMap::from([(150, vec![0])]),
        std::collections::HashMap::new(),
    );
    let persistent_faces = vec![NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![74, 5, 1_500_000_000, 0, 3],
    }];
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, _) = project_hole_with_witnessed(
        &ir,
        &native.feature_histories,
        lane,
        &persistent_faces,
        witnessed,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected start face");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
}

#[test]
fn hole_start_resolves_explicit_datum_plane_without_face_reference() {
    use crate::carchive::reader::{PlaneObject, SketchPlanePointer};

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Plane1" Type="RefPlane" id="30"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Plane1", 30),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    exact.insert_planes(
        &lane.id,
        vec![SketchPlanePointer {
            site: 260,
            plane: Some(PlaneObject {
                start: 150,
                end: 250,
                feature: Some(30),
            }),
        }],
    );
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, _) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected start datum");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum { feature, part: None } if feature.as_str().ends_with(":0")
    ));
}

/// A padded declared `moCompRefPlane_c` record of the principal plane that
/// `selector` names, after the class name and the feature number `before`.
fn padded_plane_record(before: u32, selector: u16) -> Vec<u8> {
    let mut bytes = b"moCompRefPlane_c".to_vec();
    bytes.extend([0; 8]);
    bytes.extend(before.to_le_bytes());
    bytes.extend(0x4f96_6817_u32.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(selector.to_le_bytes());
    bytes.extend([0; 27]);
    bytes.extend(1.0f64.to_le_bytes());
    bytes.extend([
        0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0xf9, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        0x68,
    ]);
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn hole_start_resolves_a_padded_principal_plane_record_through_the_plane_table() {
    use crate::classification::PrincipalPlane;
    use crate::resolved_features::curves::SketchPlaneFrame;

    let keywords = r#"<Keywords Name="Part">
        <Feature Name="Front" Type="RefPlane" id="2"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moRefPlane_c", "Front", 2),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    let mut payload = vec![0; 120];
    payload.extend(padded_plane_record(2, 3));
    payload.resize(512, 0);
    lane.native_payload = payload.into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let hole_start = |plane_frames| {
        let (timeline, _) = project_hole_on_planes(
            &ir,
            &native.feature_histories,
            lane.clone(),
            &[],
            witnessed,
            plane_frames,
        );
        let feature = timeline_feature(&timeline, "Hole1");
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole");
        };
        hole.start.clone()
    };
    let table = std::collections::HashMap::from([
        (2, SketchPlaneFrame::principal(PrincipalPlane::Front)),
        (3, SketchPlaneFrame::principal(PrincipalPlane::Top)),
        (4, SketchPlaneFrame::principal(PrincipalPlane::Right)),
    ]);
    let Some(start) = hole_start(table) else {
        panic!("expected start datum");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Datum { feature, part: None } if feature.as_str().ends_with(":0")
    ));
    assert!(hole_start(std::collections::HashMap::new()).is_none());
}

#[test]
fn hole_start_stays_unread_when_no_face_or_datum_is_stated() {
    let keywords = r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 512].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, typed) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    assert!(hole.start.is_none());
    assert!(unread(feature, &typed).contains("the start face of a hole"));
}

#[test]
fn hole_start_resolves_post_stop_comp_ref_plane_face_marker() {
    use crate::brep::attrib::NativeIdentity;
    use crate::records::FeatureInputClass;
    use cadmpeg_ir::design::names::{NameKind, TopoName};

    let keywords = r#"<Keywords Name="Part">
        <Extrusion Name="Boss" Type="BossExtrude" id="5"/>
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moExtrusion_c", "Boss", 5),
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);

    let mut payload = vec![0u8; 100];
    // Synthetic moFaceRefPlnData_c trailer + moCompFace_c body + moFaceRef_c inline + MARKER + inline hop.
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0]);
    payload.extend_from_slice(&[0u8; 24]);
    let face_ref_decl = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x0b, 0x00]);
    payload.extend_from_slice(b"moFaceRef_c");
    payload.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0]);
    payload.extend_from_slice(&crate::layout::identity_reference_header::MARKER_VALUE);
    payload.extend_from_slice(&[0, 0]);
    let hop_class = b"moSimpleSurfIdRep_c";
    let hop_off = payload.len();
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload.extend_from_slice(&u16::try_from(hop_class.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(hop_class);
    payload.extend_from_slice(&[0, 0]);
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 0x06, 0x00]);
    payload.extend_from_slice(b"moFR_c");
    payload.extend_from_slice(&290_u16.to_le_bytes());
    payload.extend_from_slice(&5_u32.to_le_bytes());
    payload.extend_from_slice(&1_500_000_000_u32.to_le_bytes());
    payload.extend_from_slice(&9_u32.to_le_bytes());
    let hole_offset = payload.len();
    payload.resize(hole_offset + 64, 0);

    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = payload.into();
    lane.classes = vec![
        FeatureInputClass {
            id: "cls-faceref".into(),
            parent: lane.id.clone(),
            ordinal: 0,
            offset: u64::try_from(face_ref_decl).unwrap(),
            name: "moFaceRef_c".into(),
        },
        FeatureInputClass {
            id: "cls-hop".into(),
            parent: lane.id.clone(),
            ordinal: 1,
            offset: u64::try_from(hop_off).unwrap(),
            name: "moSimpleSurfIdRep_c".into(),
        },
    ];
    lane.names = vec![
        hole_name_record(&lane.id, 0, 50, "Sketch1", 10),
        hole_name_record(
            &lane.id,
            1,
            u64::try_from(hole_offset).unwrap(),
            "Hole1",
            11,
        ),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let persistent_faces = vec![NativeIdentity {
        target: ir.geometry.faces[0].id.clone(),
        values: vec![77, 5, 1_500_000_000, 0, 9],
    }];
    let (timeline, _) = project_hole_with_witnessed(
        &ir,
        &native.feature_histories,
        lane,
        &persistent_faces,
        witnessed,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let Some(start) = &hole.start else {
        panic!("expected post-stop start face");
    };
    let Picks::Named(picks) = &start.picks else {
        panic!("named pick");
    };
    assert_eq!(picks.as_slice().len(), 1);
    assert!(matches!(
        &picks.as_slice()[0].target,
        PickTarget::Entity(TopoName::Generated {
            kind: NameKind::Face,
            ..
        })
    ));
}

/// The hole of a part whose Hole Wizard element has `attributes` and whose
/// lane holds `data` after the hole's object, with the message of its unread
/// operands and whether its extent is inferred.
fn hole_with_data(attributes: &str, data: &[u8]) -> (Hole, String, bool) {
    let keywords = format!(
        r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"{attributes}/>
    </Keywords>"#
    );
    let classes = &[
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(&keywords, classes);
    let mut payload = vec![0; 320];
    payload.extend_from_slice(data);
    payload.resize(payload.len() + 64, 0);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = payload.into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, typed) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let inferred = typed
        .inferred
        .contains(&(feature.id.clone(), "definition.operation.value.extent"));
    ((**hole).clone(), unread(feature, &typed), inferred)
}

/// A UTF-16 `CString` of `value`.
fn cstring(bytes: &mut Vec<u8>, value: &str) {
    let units = u8::try_from(value.encode_utf16().count()).expect("short test string");
    bytes.extend([0xff, 0xfe, 0xff, units]);
    for unit in value.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
}

/// A data record: the 18 bytes before the parameter names, the names, the
/// hole type and family, and the designation.
fn hole_record(before_names: &[u8], hole_type: u32, family: u32) -> Vec<u8> {
    let mut bytes = before_names.to_vec();
    cstring(&mut bytes, "Label A");
    cstring(&mut bytes, "Label B");
    for value in [hole_type, family, 0] {
        bytes.extend(value.to_le_bytes());
    }
    for value in ["ISO", "Kind A", "M6x1.0"] {
        cstring(&mut bytes, value);
    }
    bytes
}

/// The data header of end condition `end`.
fn data_header(end: u32) -> Vec<u8> {
    let mut bytes = end.to_le_bytes().to_vec();
    bytes.extend(0u16.to_le_bytes());
    bytes.extend(0.0f64.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes
}

#[test]
fn the_data_header_states_the_end_condition_of_a_hole() {
    for (end, limit) in [(1, Limit::ThroughAll), (2, Limit::Next)] {
        let (hole, unread, inferred) = hole_with_data("", &hole_record(&data_header(end), 210, 0));
        assert_eq!(hole.extent, Some(limit));
        assert!(!inferred);
        assert!(!unread.contains("the end condition of a hole"));
    }
    let (hole, unread, _) = hole_with_data("", &hole_record(&data_header(0), 220, 0));
    assert_eq!(hole.extent, None);
    assert!(unread.contains("the depth of a hole"));
}

#[test]
fn a_keywords_end_condition_precedes_the_data_header() {
    let record = hole_record(&data_header(0), 210, 0);
    let (hole, _, _) = hole_with_data(r#" EndCondition="ThroughNext""#, &record);
    assert_eq!(hole.extent, Some(Limit::Next));
    let record = hole_record(&data_header(2), 210, 0);
    let (hole, unread, _) = hole_with_data(r#" EndCondition="UpToSurface""#, &record);
    assert_eq!(hole.extent, None);
    assert!(unread.contains("the end condition of a hole"));
}

#[test]
fn the_hole_type_of_the_second_data_form_states_whether_a_hole_goes_through() {
    let mut second = Vec::new();
    for value in [-1.0f64, 1.0, 1.0, -1.0] {
        second.extend(value.to_le_bytes());
    }
    // The identifier bytes where the data header stands read as Through All.
    for value in [0u32, 1 << 16, 0] {
        second.extend(value.to_le_bytes());
    }
    second.extend(0.0f64.to_le_bytes());
    second.extend(1u32.to_le_bytes());
    let (hole, unread, inferred) = hole_with_data("", &hole_record(&second, 230, 0));
    assert_eq!(hole.extent, Some(Limit::ThroughAll));
    assert!(inferred);
    assert!(unread.contains("the end condition of a hole"));
    let (hole, unread, _) = hole_with_data("", &hole_record(&second, 220, 0));
    assert_eq!(hole.extent, None);
    assert!(unread.contains("the end condition of a hole"));
}

#[test]
fn the_data_family_types_the_recess_and_the_thread_of_an_unread_shape() {
    let (hole, _, _) = hole_with_data("", &hole_record(&data_header(1), 210, 1));
    assert_eq!(
        bore(&hole).head,
        Some(HoleHead::Counterbore {
            diameter: None,
            depth: None
        })
    );
    assert!(hole.thread.is_none());
    assert_eq!(hole.standard.as_ref().unwrap().standard.as_str(), "ISO");
    let (hole, unread, _) = hole_with_data("", &hole_record(&data_header(0), 243, 3));
    assert_eq!(bore(&hole).head, Some(HoleHead::Plain));
    assert!(hole.standard.is_none());
    let thread = hole.thread.as_ref().unwrap();
    let standard = thread.standard.as_ref().unwrap();
    assert_eq!(standard.standard.as_str(), "ISO");
    assert!(thread.major_diameter.is_none());
    assert!(unread.contains("the sizes of the thread of a hole"));
    assert!(!unread.contains("the length and the direction of a slot"));
}

#[test]
fn a_slot_family_keeps_its_section_and_leaves_the_slot_unread() {
    let (hole, unread, _) = hole_with_data("", &hole_record(&data_header(1), 210, 7));
    assert_eq!(
        bore(&hole).head,
        Some(HoleHead::Counterbore {
            diameter: None,
            depth: None
        })
    );
    assert!(unread.contains("the length and the direction of a slot"));
    let (hole, unread, _) = hole_with_data("", &hole_record(&data_header(0), 220, 9));
    assert_eq!(bore(&hole).head, Some(HoleHead::Plain));
    assert!(unread.contains("the length and the direction of a slot"));
}

#[test]
fn a_hole_object_past_its_lane_leaves_the_data_unread() {
    let keywords = r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10"/>
    </Keywords>"#;
    let classes = &[
        ("moProfileFeature_c", "Sketch1", 10),
        ("moHoleWzd_c", "Hole1", 11),
    ];
    let (ir, native) = hole_case_setup(keywords, classes);
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = vec![0; 64].into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 10, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, _) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    assert!(hole.standard.is_none());
    assert!(hole.extent.is_none());
}
