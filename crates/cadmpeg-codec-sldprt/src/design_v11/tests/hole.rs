// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    Bore, CenterSource, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape, Thread,
    ThreadLength,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::sketches::SketchId;

use super::dressup::{dressed, unread};
use super::{part_with_history, timeline_feature, typed_timeline};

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
