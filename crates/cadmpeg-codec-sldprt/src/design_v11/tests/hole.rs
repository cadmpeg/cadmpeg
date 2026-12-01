// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape, Thread,
    ThreadLength,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::sketches::SketchId;

use super::dressup::{dressed, unread};
use super::{part_with_history, timeline_feature, typed_timeline};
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
    check: impl FnOnce(&Hole, &dyn Fn(&str) -> ParameterId, [&SketchId; 2]),
) {
    let dimensions = |dimensions: &[(&str, &str)]| {
        dimensions
            .iter()
            .map(|(name, text)| {
                [r#"<Dimension Name=""#, name, r#"">"#, text, "</Dimension>"].concat()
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
    let ir = part_with_history(
        history.as_bytes(),
        &[
            ("moProfileFeature_c", "Sketch1", 7),
            ("moProfileFeature_c", "Sketch2", 8),
            ("moHoleWzd_c", "Hole1", 9),
        ],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let sketch = |name: &str| {
        let FeatureOperation::Sketch(sketch) =
            &timeline_feature(&timeline, name).definition.operation
        else {
            panic!("expected sketch")
        };
        sketch
    };
    let feature = timeline_feature(&timeline, "Hole1");
    unread(feature, &typed);
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("expected hole")
    };
    let inferred = |path: &str| typed.inferred.contains(&(feature.id.clone(), path));
    assert_eq!(
        inferred("definition.operation.value.extent"),
        hole.extent == Some(Limit::ThroughAll)
    );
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
fn a_threaded_profile_states_the_thread_beside_the_bore() {
    let profile = [
        ("D1", "&lt;MOD-DIAM&gt;4.2"),
        ("D2", "12.4"),
        ("D3", "&lt;MOD-DIAM&gt;5"),
        ("D4", "10"),
        ("D5", "118°"),
    ];
    hole(CHILDREN, &[], &profile, |hole, id, _| {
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
    hole(CHILDREN, &[], &profile, |hole, id, _| {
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
    hole(CHILDREN, &[], &profile, |hole, _, [_, profile]| {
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
    hole("", &[("D1", "4")], &[("D1", "6")], |hole, _, _| {
        let HolePositions::Points { points, centers } = &hole.positions else {
            panic!("expected points")
        };
        assert_eq!((&points.picks, centers), (&Picks::Unread, &None));
        assert_eq!(bore(hole).diameter, None);
        assert_eq!(hole.extent, None);
    });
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
            .map(|(name, text)| format!(r#"<Dimension Name="{name}">{text}</Dimension>"#))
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
