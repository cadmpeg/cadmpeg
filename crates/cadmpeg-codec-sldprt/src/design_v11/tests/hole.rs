// SPDX-License-Identifier: Apache-2.0

use crate::test_support::carchive::walk_of;
use crate::test_support::put_cstring;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchId};
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape, Thread,
    ThreadLength,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;

use super::dressup::{dressed, named_natively, unread};
use super::hole_start::{
    hole_case_setup, hole_lane, hole_name_record, project_hole_with_witnessed,
};
use super::{
    noted, objects, part_with_history, timeline_feature, typed_timeline, typed_timeline_of,
    typed_timeline_with_read, witnessed,
};
use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
};
use crate::test_support::hops::EdgeLane;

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
        ir.model.product_definitions[0].units =
            Some(cadmpeg_ir::design::units::UnitSystem::new(length));
    }
    let native = crate::test_support::native::sldprt_native(&ir);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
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

/// The hole of identity `hole` whose record names the position sketch of
/// identity `position`, before a counterbored profile of identity `profile`.
/// The lane ends after `lane_bytes`.
fn hole_before_serialized_profile(
    hole: u32,
    position: u32,
    profile: u32,
    lane_bytes: usize,
) -> Hole {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use crate::records::{FeatureInputName, ObjectId};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::math::Point2;

    let keywords = format!(
        r#"<Keywords><Feature Name="Hole" id="{hole}"/><Sketch Name="Position" id="{position}"/><Sketch Name="Profile" id="{profile}"><Dimension Name="Bore">&lt;MOD-DIAM&gt;10.541mm</Dimension><Dimension Name="Depth">31.75mm</Dimension><Dimension Name="Recess">&lt;MOD-DIAM&gt;15.875mm</Dimension><Dimension Name="RecessDepth">12.7mm</Dimension></Sketch></Keywords>"#
    );
    let ir = part_with_history(
        keywords.as_bytes(),
        &[
            ("moHoleWzd_c", "Hole", hole),
            ("moProfileFeature_c", "Position", position),
            ("moProfileFeature_c", "Profile", profile),
        ],
    );
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let lane = &mut native.feature_input_lanes[0];
    let mut payload = vec![0; 300];
    let trailer = 6 + "Hole".encode_utf16().count() * 2;
    payload[trailer..trailer + 8].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0x40]);
    payload[trailer + 8..trailer + 12].copy_from_slice(&hole.to_le_bytes());
    payload[trailer + 48..trailer + 50].copy_from_slice(&[0, 0xc0]);
    payload[trailer + 50..trailer + 54].copy_from_slice(&position.to_le_bytes());
    payload.truncate(lane_bytes);
    lane.native_payload = payload.into();
    lane.names = [
        ("Hole", hole, 0),
        ("Position", position, 100),
        ("Profile", profile, 200),
    ]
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
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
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
    hole.as_ref().clone()
}

#[test]
fn a_serialized_successor_with_axial_geometry_supplies_the_hole_profile() {
    let hole = hole_before_serialized_profile(9, 7, 8, 300);
    assert!(matches!(hole.extent, Some(Limit::ThroughAll)));
    assert!(matches!(
        &hole.shape,
        HoleShape::Bore(Bore {
            head: Some(HoleHead::Counterbore { .. }),
            ..
        })
    ));
}

/// The position sketch can be much older than its hole. The profile is then the
/// hole's by the identity next after the hole's, and by no later one.
#[test]
fn a_profile_next_after_its_hole_supplies_the_bore_of_an_old_position_sketch() {
    let next = hole_before_serialized_profile(19, 7, 20, 300);
    assert!(matches!(next.extent, Some(Limit::ThroughAll)));
    assert!(bore(&next).diameter.is_some());
    assert!(matches!(
        bore(&next).head,
        Some(HoleHead::Counterbore {
            diameter: Some(_),
            depth: Some(_),
        })
    ));

    let later = hole_before_serialized_profile(19, 7, 21, 300);
    assert!(bore(&later).diameter.is_none());
}

#[test]
fn a_hole_record_cut_before_its_position_reference_ends_states_no_bore() {
    let cut = hole_before_serialized_profile(19, 7, 20, 60);
    assert!(bore(&cut).diameter.is_none());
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
fn a_drill_point_of_a_half_turn_is_a_flat_bottom() {
    use cadmpeg_ir::design::ops::dressup::HoleBottom;
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Hole Name="Drill" id="9"><Dimension Name="Diameter">4mm</Dimension><Dimension Name="DrillPointAngle">180deg</Dimension></Hole></Keywords>"#,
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
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("bore")
    };
    assert_eq!(bore.bottom, Some(HoleBottom::Flat));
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

struct ThreadedHole {
    hole: Hole,
    hole_id: FeatureId,
    thread: Thread,
    thread_id: FeatureId,
    inferred: Vec<(FeatureId, &'static str)>,
    operand_note: String,
}

impl ThreadedHole {
    fn marked(&self, feature: &FeatureId, path: &str) -> bool {
        self.inferred
            .iter()
            .any(|(marked, name)| marked == feature && *name == path)
    }
}

#[derive(Clone, Copy)]
enum FacePath {
    Terminal,
    Traversed,
}

fn hole_and_thread(
    family: u32,
    hole_dimensions: &[(&str, &str)],
    thread_dimensions: &[(&str, &str)],
    path: FacePath,
) -> ThreadedHole {
    hole_and_threads(family, hole_dimensions, &[thread_dimensions], path)
}

fn hole_and_threads(
    family: u32,
    hole_dimensions: &[(&str, &str)],
    threads: &[&[(&str, &str)]],
    path: FacePath,
) -> ThreadedHole {
    use std::fmt::Write as _;
    let dimensions = |dimensions: &[(&str, &str)]| {
        let mut text = String::new();
        for (name, value) in dimensions {
            write!(text, r#"<Dimension Name="{name}">{value}</Dimension>"#)
                .expect("a string takes the text");
        }
        text
    };
    let hole_dimensions = dimensions(hole_dimensions);
    let mut features = String::new();
    let mut classes = vec![
        ("moProfileFeature_c", "Sketch1".to_owned(), 10),
        ("moHoleWzd_c", "Hole1".to_owned(), 11),
    ];
    for (ordinal, thread) in threads.iter().enumerate() {
        let name = format!("Thread{}", ordinal + 1);
        let text = dimensions(thread);
        let id = 12 + u32::try_from(ordinal).expect("a thread index fits a u32");
        write!(
            features,
            r#"<Feature Name="{name}" id="{id}">{text}</Feature>"#
        )
        .expect("a string takes the text");
        classes.push(("moCosmeticThread_c", name, id));
    }
    let keywords = format!(
        r#"<Keywords Name="Part">
        <Sketch Name="Sketch1" Type="ProfileFeature" id="10"/>
        <HoleWizard Name="Hole1" Type="HoleWizard" id="11" DissectableChildren="10">{hole_dimensions}</HoleWizard>
        {features}
    </Keywords>"#
    );
    let classes = classes
        .iter()
        .map(|(class, name, id)| (*class, name.as_str(), *id))
        .collect::<Vec<_>>();
    let (ir, native) = hole_case_setup(&keywords, &classes);
    let record = |name: &str| {
        native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.name == name)
            .unwrap()
            .id
            .clone()
    };
    let mut payload = vec![0; 320];
    payload.extend_from_slice(&hole_record(&data_header(0), 220, family));
    payload.resize(
        payload.len() + 64 + 160 * threads.len().saturating_sub(1),
        0,
    );
    let mut lane = EdgeLane::new().lane();
    lane.configuration = Some("0".into());
    lane.native_payload = payload.into();
    lane.names = vec![
        hole_name_record(&lane.id, 0, 100, "Sketch1", 10),
        hole_name_record(&lane.id, 1, 300, "Hole1", 11),
    ];
    for ordinal in 0..threads.len() {
        let id = u32::try_from(ordinal).expect("a thread index fits a u32");
        lane.names.push(hole_name_record(
            &lane.id,
            2 + id,
            400 + 100 * u64::from(id),
            &format!("Thread{}", ordinal + 1),
            12 + id,
        ));
    }
    let (terminal, producers) = match path {
        FacePath::Terminal => (Some(record("Hole1")), Vec::new()),
        FacePath::Traversed => (
            Some(record("Sketch1")),
            vec![record("Hole1"), record("Sketch1")],
        ),
    };
    for ordinal in 0..threads.len() {
        lane.surface_selections.push(FeatureInputSurfaceSelection {
            id: format!("face:{ordinal}"),
            parent: lane.id.clone(),
            ordinal: u32::try_from(ordinal).expect("a thread index fits a u32"),
            offset: 0,
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: record(&format!("Thread{}", ordinal + 1)),
            producer_feature_refs: producers.clone(),
            terminal_feature_ref: terminal.clone(),
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(0),
            }],
        });
    }
    project_hole_and_thread(&ir, &native, lane)
}

fn project_hole_and_thread(
    ir: &cadmpeg_ir::document::CadIr,
    native: &crate::native::SldprtNative,
    lane: crate::records::FeatureInputLane,
) -> ThreadedHole {
    let exact = crate::resolved_features::profiles::ExactProfiles::default();
    let patterns = crate::resolved_features::walked_patterns::WalkedPatterns::default();
    let witnessed = crate::design_v11::Witnessed {
        patterns: &patterns,
        exact_profiles: &exact,
    };
    let (timeline, typed) =
        project_hole_with_witnessed(ir, &native.feature_histories, lane, &[], witnessed);
    let hole_feature = timeline_feature(&timeline, "Hole1");
    let hole = match &hole_feature.definition.operation {
        FeatureOperation::Hole(hole) => (**hole).clone(),
        _ => panic!("expected hole"),
    };
    let thread_feature = timeline_feature(&timeline, "Thread1");
    let thread = match &thread_feature.definition.operation {
        FeatureOperation::Thread(thread) => (**thread).clone(),
        _ => panic!("expected thread"),
    };
    let operand_note = noted(
        &typed.operations,
        crate::loss::SldprtLossCode::DesignOperandUnread,
    )
    .map(|note| note.message.clone())
    .unwrap_or_default();
    ThreadedHole {
        hole,
        hole_id: hole_feature.id.clone(),
        thread,
        thread_id: thread_feature.id.clone(),
        inferred: typed.inferred.clone(),
        operand_note,
    }
}

#[track_caller]
fn assert_m6_standard(pair: &ThreadedHole) {
    let standard = pair.thread.spec.standard.as_ref().expect("a standard");
    assert_eq!(standard.standard.as_str(), "ISO");
    assert_eq!(standard.kind.as_ref().unwrap().as_str(), "Kind A");
    assert!(matches!(
        &standard.size,
        Some(Dimension::Literal(size)) if size.as_str() == "M6x1.0"
    ));
}

/// The one hole whose face a cosmetic thread names states its catalogue
/// designation and its pitch (`sldprt.md` §2), and the thread's record stores
/// neither value, so the decoder marks both inferred.
#[test]
fn a_cosmetic_thread_states_the_standard_of_its_hole() {
    let pair = hole_and_thread(
        3,
        &[],
        &[("D1", "12"), ("D2", "&lt;MOD-DIAM&gt;6")],
        FacePath::Terminal,
    );
    assert_m6_standard(&pair);
    assert!(pair.thread.spec.pitch.is_none());
    assert!(pair.hole.thread.is_some());
    assert!(pair.marked(&pair.thread_id, "definition.operation.value.spec.standard"));
    assert!(!pair.marked(&pair.thread_id, "definition.operation.value.spec.pitch"));
}

/// A cosmetic thread without a diameter takes the `ThreadMajorDiameter` of its
/// hole, where the hole states its thread depth and its drill point too and is
/// not wider (`sldprt.md` §2).
#[test]
fn a_cosmetic_thread_takes_the_diameter_that_its_hole_states() {
    let stated = [
        ("Diameter", "5mm"),
        ("ThreadMajorDiameter", "6mm"),
        ("ThreadDepth", "10mm"),
        ("DrillPointAngle", "118deg"),
    ];
    let diameter = |hole: &[(&str, &str)]| {
        let pair = hole_and_thread(3, hole, &[], FacePath::Terminal);
        let marked = pair.marked(
            &pair.thread_id,
            "definition.operation.value.spec.major_diameter",
        );
        assert_eq!(pair.thread.spec.major_diameter.is_some(), marked);
        marked
    };
    assert!(diameter(&stated));
    assert!(!diameter(&[&stated[..2], &stated[3..]].concat()));
    assert!(!diameter(&[&[("Diameter", "6mm")], &stated[1..]].concat()));
    assert!(!diameter(
        &[&stated[..], &[("CounterboreDepth", "2mm")]].concat()
    ));
}

/// The hole whose record lies on the path of a cosmetic thread's face states
/// that thread's catalogue designation, and a feature that is no hole on the
/// same path does not block the join (`sldprt.md` §2). The tapped hole takes
/// the sizes of that one thread, whose face component terminates elsewhere.
#[test]
fn a_cosmetic_thread_states_the_standard_of_the_hole_on_its_face_path() {
    let pair = hole_and_thread(
        3,
        &[],
        &[("D1", "12"), ("D2", "&lt;MOD-DIAM&gt;6")],
        FacePath::Traversed,
    );
    assert_m6_standard(&pair);
    assert!(pair.marked(&pair.thread_id, "definition.operation.value.spec.standard"));
    let thread = pair.hole.thread.as_ref().expect("a thread");
    assert!(thread.major_diameter.is_some());
    assert!(pair.marked(
        &pair.hole_id,
        "definition.operation.value.thread.major_diameter"
    ));
    assert!(!pair
        .operand_note
        .contains("the sizes of the thread of a hole"));
}

/// A tapped hole that two cosmetic threads name and that neither thread's face
/// component terminates at leaves its thread sizes unread (`sldprt.md` §2).
#[test]
fn a_tapped_hole_of_two_threads_on_its_path_leaves_its_sizes_unread() {
    let pair = hole_and_threads(
        3,
        &[],
        &[
            &[("D1", "12"), ("D2", "&lt;MOD-DIAM&gt;6")],
            &[("D2", "&lt;MOD-DIAM&gt;6")],
        ],
        FacePath::Traversed,
    );
    let thread = pair.hole.thread.as_ref().expect("a thread");
    assert!(thread.major_diameter.is_none());
    assert!(thread.length.is_none());
    assert!(pair
        .operand_note
        .contains("the sizes of the thread of a hole"));
    assert!(pair.thread.spec.standard.is_some());
}

/// A tapped hole that states no thread sizes takes those of the one cosmetic
/// thread on a face it made (`sldprt.md` §2), and marks the two sizes that
/// thread's record states as inferred.
#[test]
fn a_tapped_hole_states_the_sizes_of_its_cosmetic_thread() {
    let pair = hole_and_thread(
        3,
        &[],
        &[("D1", "12"), ("D2", "&lt;MOD-DIAM&gt;6")],
        FacePath::Terminal,
    );
    let thread = pair.hole.thread.as_ref().expect("a thread");
    assert!(thread.major_diameter.is_some());
    assert!(matches!(thread.length, Some(ThreadLength::Blind(_))));
    assert!(thread.standard.is_some());
    assert!(pair.marked(
        &pair.hole_id,
        "definition.operation.value.thread.major_diameter"
    ));
    assert!(pair.marked(&pair.hole_id, "definition.operation.value.thread.length"));
    assert!(!pair.marked(&pair.hole_id, "definition.operation.value.thread.standard"));
}

#[test]
fn a_tapped_hole_takes_the_one_size_of_the_threads_on_its_faces() {
    let size: &[(&str, &str)] = &[("D2", "&lt;MOD-DIAM&gt;6")];
    let other: &[(&str, &str)] = &[("D2", "&lt;MOD-DIAM&gt;8")];
    for (second, path, read) in [
        (size, FacePath::Terminal, true),
        (size, FacePath::Traversed, true),
        (other, FacePath::Terminal, false),
    ] {
        let pair = hole_and_threads(3, &[], &[size, second], path);
        let thread = pair.hole.thread.as_ref().expect("a thread");
        assert_eq!(thread.major_diameter.is_some(), read);
        let sizes = "the sizes of the thread of a hole";
        assert_eq!(pair.operand_note.contains(sizes), !read);
    }
}

/// A cosmetic thread that states no `D1` length dimension is a through thread,
/// so the tapped hole states a full thread length (`sldprt.md` §2).
#[test]
fn a_tapped_hole_of_a_through_cosmetic_thread_states_a_full_thread() {
    let pair = hole_and_thread(3, &[], &[("D2", "&lt;MOD-DIAM&gt;6")], FacePath::Terminal);
    let thread = pair.hole.thread.as_ref().expect("a thread");
    assert!(thread.major_diameter.is_some());
    assert_eq!(thread.length, Some(ThreadLength::Full));
}

/// A tapped hole states the pitch that its own record holds beside the sizes
/// of its cosmetic thread (`sldprt.md` §2).
#[test]
fn a_tapped_hole_states_the_pitch_of_its_own_record() {
    let pair = hole_and_thread(
        3,
        &[("ThreadPitch", "1mm")],
        &[("D2", "&lt;MOD-DIAM&gt;6")],
        FacePath::Terminal,
    );
    let thread = pair.hole.thread.as_ref().expect("a thread");
    assert!(thread.pitch.is_some());
    assert!(!pair.marked(&pair.hole_id, "definition.operation.value.thread.pitch"));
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
    thread(
        &[("D1", "0mm"), ("D2", "&lt;MOD-DIAM&gt;8")],
        |thread, _| {
            assert_eq!(thread.spec.length, None);
        },
    );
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
fn a_cosmetic_thread_takes_the_pitch_of_its_values() {
    use crate::carchive::reader::ThreadValues;
    use crate::resolved_features::profiles::ExactProfiles;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Thread1" id="20"/></Keywords>"#,
        &[("moCosmeticThread_c", "Thread1", 20)],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let at = lane.names.iter().find(|name| name.value == "Thread1");
    let at = usize::try_from(at.unwrap().offset).unwrap() + 1;
    let din = || ["DIN", "Machine thread", "M12x1.25"].map(str::to_owned);
    for (per_mm, stored, names, read) in [
        (Some(0.5), None, Default::default(), Some(2.0)),
        (Some(1.0), None, Default::default(), None),
        (None, Some(0.00125), din(), Some(1.25)),
    ] {
        let mut exact = ExactProfiles::default();
        let named = !names[0].is_empty();
        walk_of(&mut exact, &lane.id).thread_values = vec![ThreadValues {
            at,
            per_mm,
            pitch: stored,
            names,
        }];
        let mut objects = super::objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, typed) = super::typed_timeline_with(&ir, &native, None, objects);
        let feature = timeline_feature(&timeline, "Thread1");
        let FeatureOperation::Thread(thread) = &feature.definition.operation else {
            panic!("thread")
        };
        let pitch = thread.spec.pitch.as_ref().map(|pitch| match pitch {
            Dimension::Literal(pitch) => pitch.get(),
            pitch => panic!("{pitch:?}"),
        });
        assert_eq!(pitch, read);
        let clause = "the pitch and the hand of a thread";
        assert_eq!(unread(feature, &typed).contains(clause), read.is_none());
        let standard = thread.spec.standard.as_ref();
        assert_eq!(standard.is_some(), named);
        if let Some(standard) = standard {
            assert_eq!(standard.standard.as_str(), "DIN");
            assert!(
                matches!(&standard.size, Some(Dimension::Literal(size)) if size.as_str() == "M12x1.25")
            );
        }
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
    let mut native = crate::test_support::native::sldprt_native(&ir);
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

#[test]
fn a_cosmetic_thread_takes_the_diameter_that_its_holes_agree_on() {
    const TAPPED: u32 = 3;
    const COUNTERBORE: u32 = 1;
    for (holes, second, family, agreed) in [
        (["Hole7", "Hole7"], "5", TAPPED, false),
        (["Hole7", "Hole8"], "5", TAPPED, true),
        (["Hole7", "Hole8"], "6", TAPPED, false),
        (["Hole7", "Hole7"], "5", COUNTERBORE, false),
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
        let mut native = crate::test_support::native::sldprt_native(&ir);
        let record = |name: &str| {
            let records = &native.feature_histories[0].features;
            let record = records.iter().find(|record| record.name == name);
            record.unwrap().id.clone()
        };
        let mut lane = EdgeLane::new().lane();
        let mut payload = vec![0; 320];
        payload.extend(hole_record(&data_header(0), 220, family));
        lane.native_payload = payload.into();
        lane.names = vec![hole_name_record(&lane.id, 0, 300, "Hole7", 17)];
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
                .filter(|_| holes[0] == holes[1] && family == TAPPED)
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
        let mut native = crate::test_support::native::sldprt_native(&ir);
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
            nodes: crate::node_read::read(
                &native.feature_histories,
                &datums,
                &native.feature_input_lanes,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .unwrap(),
            ..Default::default()
        };
        let spatial = mint::<SpatialSketchId>("synthetic:test:spatial-sketch#position");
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
                    mint::<SpatialSketchEntityId>("synthetic:test:spatial-entity#point"),
                    spatial.clone(),
                    geometry.clone(),
                )
                .with_native_ref(Some(marker_id.clone())),
            );
        }
        if helper.is_some() {
            let mut entity = SpatialSketchEntity::new(
                mint::<SpatialSketchEntityId>("synthetic:test:spatial-entity#helper"),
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
                    mint::<SpatialSketchEntityId>("synthetic:test:spatial-entity#duplicate"),
                    spatial.clone(),
                    geometry.clone(),
                )
                .with_native_ref(Some(marker_id)),
            );
        }
        read.spatial_sketch_entities.push(
            SpatialSketchEntity::new(
                mint::<SpatialSketchEntityId>("synthetic:test:spatial-entity#anchor"),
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

fn marked_position_picks(
    marker_id: &str,
    object_index: Option<u32>,
    entities: impl FnOnce(&SketchId) -> Vec<crate::design_read::sketches::SketchEntity>,
) -> (Picks<cadmpeg_ir::design::selection::Ordered>, SketchId) {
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
    let mut native = crate::test_support::native::sldprt_native(&ir);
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
    let mut marker = SketchInputEntity::new(marker_id, &lane.id, 0, 0, SketchInputKind::Point)
        .with_test_identity(object_index, None);
    marker.feature_ref = Some(position_id.clone());
    lane.sketch_entities.push(marker);
    native.feature_input_lanes = vec![lane];
    let datums = crate::resolved_features::datums::Datums::default();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::node_read::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        )
        .unwrap(),
        ..Default::default()
    };
    let id = mint::<SketchId>("synthetic:test:sketch#position");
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
    read.sketch_entities.extend(entities(&id));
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
    (points.picks.clone(), id)
}

#[test]
fn a_planar_hole_keeps_its_sketch_when_an_indexed_marker_names_no_point() {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::math::Point2;

    fn positions(shared: usize) -> (Picks<cadmpeg_ir::design::selection::Ordered>, SketchId) {
        let marker_id = "synthetic:test:marker#indexed";
        marked_position_picks(marker_id, Some(4), |id| {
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
                return vec![point("seat", "synthetic:test:marker#seat")];
            }
            (0..shared)
                .map(|index| point(&index.to_string(), marker_id))
                .collect()
        })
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
        let mut native = crate::test_support::native::sldprt_native(&ir);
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
            assert!(noted(
                &typed.operations,
                crate::loss::SldprtLossCode::DesignHoleStartAssumed
            )
            .is_none());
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
    let lane = hole_lane(payload, 100);
    let (timeline, typed) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed());
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    let inferred = typed
        .inferred
        .contains(&(feature.id.clone(), "definition.operation.value.extent"));
    ((**hole).clone(), unread(feature, &typed), inferred)
}

fn hole_record(before_names: &[u8], hole_type: u32, family: u32) -> Vec<u8> {
    let mut bytes = before_names.to_vec();
    put_cstring(&mut bytes, "Label A");
    put_cstring(&mut bytes, "Label B");
    for value in [hole_type, family, 0] {
        bytes.extend(value.to_le_bytes());
    }
    for value in ["ISO", "Kind A", "M6x1.0"] {
        put_cstring(&mut bytes, value);
    }
    bytes
}

fn data_header(end: u32) -> Vec<u8> {
    let mut bytes = end.to_le_bytes().to_vec();
    push_fields(&mut bytes, "u16:0 f64:0.0 u32:1");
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
    let lane = hole_lane(vec![0; 64], 10);
    let (timeline, _) =
        project_hole_with_witnessed(&ir, &native.feature_histories, lane, &[], witnessed());
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole");
    };
    assert!(hole.standard.is_none());
    assert!(hole.extent.is_none());
}

#[test]
fn a_bare_length_without_a_document_unit_reads_alike_in_a_profile_and_a_thread() {
    let ir = part_with_history(
        r#"<Keywords Name="Part"><Sketch Name="Sketch1" id="7"/><Sketch Name="Sketch2" id="8"><Dimension Name="D1">&lt;MOD-DIAM&gt;5</Dimension><Dimension Name="D2">12</Dimension><Dimension Name="D3">118°</Dimension></Sketch><Feature Name="Hole1" id="9" DissectableChildren="7,8"/></Keywords>"#
            .as_bytes(),
        &[
            ("moProfileFeature_c", "Sketch1", 7),
            ("moProfileFeature_c", "Sketch2", 8),
            ("moHoleWzd_c", "Hole1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let (timeline, entries, _) = typed_timeline(&ir, &native);
    let owner = &timeline_feature(&timeline, "Sketch2").id;
    let FeatureOperation::Hole(hole) = &timeline_feature(&timeline, "Hole1").definition.operation
    else {
        panic!("hole")
    };
    let parameter = |name: &str| entries.owned(owner, name).unwrap().clone();
    assert_eq!(
        bore(hole).diameter,
        Some(Dimension::Parameter(parameter("D1")))
    );
    assert_eq!(
        hole.extent,
        Some(Limit::Amount(Dimension::Parameter(parameter("D2"))))
    );
}

#[test]
fn conflicting_hole_families_are_reported_as_unread() {
    let mut data = hole_record(&data_header(0), 220, 0);
    data.extend(hole_record(&data_header(0), 220, 9));
    let (hole, unread, _) = hole_with_data("", &data);
    assert_eq!(bore(&hole).head, None);
    assert!(unread.contains("the family of a hole"), "{unread}");
}

#[test]
fn cosmetic_thread_count_prefixed_diameter_is_not_a_blind_length() {
    let pair = hole_and_thread(
        3,
        &[],
        &[("D1", "12"), ("D2", "4X &lt;MOD-DIAM&gt;6")],
        FacePath::Traversed,
    );
    let plain = hole_and_thread(
        3,
        &[],
        &[("D1", "12"), ("D2", "&lt;MOD-DIAM&gt;6")],
        FacePath::Traversed,
    );
    assert_eq!(
        pair.thread.spec.major_diameter.is_some(),
        plain.thread.spec.major_diameter.is_some(),
        "count-prefixed <MOD-DIAM> must resolve the same major diameter as bare <MOD-DIAM>"
    );
    assert_eq!(pair.thread.spec.length, plain.thread.spec.length);
}
