// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Boolean, BooleanOp};
use cadmpeg_ir::design::regions::Arrangement;
use cadmpeg_ir::design::selection::Picks;

use crate::test_support::{
    decode, messages, profile_run_document, profile_run_document_in_set, Member2d, ProfileFrame,
    Slot,
};

fn xy() -> ProfileFrame {
    ProfileFrame {
        origin: [0.0; 3],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    }
}

fn circle(x: f64, radius: f64) -> Vec<Member2d> {
    vec![Member2d::Circle([x, 0.0, radius])]
}

fn rectangle([a, b]: [f64; 2], [c, d]: [f64; 2]) -> Vec<Member2d> {
    vec![
        Member2d::Line([a, b, c, b]),
        Member2d::Line([c, b, c, d]),
        Member2d::Line([c, d, a, d]),
        Member2d::Line([a, d, a, b]),
    ]
}

fn check(function: &str, profiles: &[(ProfileFrame, Vec<Member2d>)], assumed: bool) {
    let document = profile_run_document_in_set(function, profiles);
    check_document(function, document, 1, assumed);
}

fn check_separate(profiles: &[(ProfileFrame, Vec<Member2d>)]) {
    let function = "JMCutoutFunction";
    let document = profile_run_document(function, profiles, false, Slot::Empty, Slot::Double(0.01));
    check_document(function, document, profiles.len(), true);
}

fn check_document(function: &str, document: Vec<u8>, sketches: usize, assumed: bool) {
    let result = decode(document);
    assert_eq!(
        messages(&result, "feature.profile-combination-assumed").len(),
        usize::from(assumed)
    );
    let FeatureOperation::Extrude(extrude) = &result.ir().design.features[0].definition.operation
    else {
        panic!("extrusion")
    };
    let Picks::Named(picks) = &extrude.profile.picks else {
        panic!("profiles")
    };
    assert_eq!(picks.as_slice().len(), sketches);
    assert_eq!(result.ir().design.sketches.len(), sketches);
    assert_eq!(
        matches!(
            extrude.output.boolean,
            Some(Boolean::Apply {
                op: BooleanOp::Cut,
                ..
            })
        ),
        function != "JMProtrusionFunction"
    );
    assert!(messages(&result, "feature.extent-unread").is_empty());
}

fn cut(profiles: Vec<Vec<Member2d>>, assumed: bool) {
    check(
        "JMCutoutFunction",
        &profiles
            .into_iter()
            .map(|curves| (xy(), curves))
            .collect::<Vec<_>>(),
        assumed,
    );
}

#[test]
fn cutout_combination_settles_three_nested_levels_in_any_order() {
    for radii in [
        [0.01, 0.006, 0.002],
        [0.002, 0.01, 0.006],
        [0.006, 0.002, 0.01],
    ] {
        cut(radii.map(|r| circle(0.0, r)).into(), false);
    }
    cut(
        vec![
            rectangle([0.0, 0.0], [0.03, 0.02]),
            rectangle([0.01, 0.005], [0.02, 0.01]),
        ],
        false,
    );
    cut(
        vec![circle(0.0, 0.01), circle(0.0, 0.006), circle(0.03, 0.002)],
        false,
    );
    cut(
        vec![
            circle(0.0, 0.01),
            circle(0.0, 0.006),
            circle(0.0, 0.004),
            circle(0.0, 0.002),
        ],
        true,
    );
}

#[test]
fn cutout_combination_settles_disjoint_loops_and_two_crossings() {
    cut(vec![circle(0.0, 0.003), circle(0.01, 0.003)], false);
    cut(vec![circle(0.0, 0.003), circle(0.003, 0.003)], false);
    cut(
        vec![
            rectangle([0.0, 0.0], [0.02, 0.01]),
            rectangle([0.01, 0.005], [0.03, 0.02]),
        ],
        false,
    );
    let arcs = vec![
        Member2d::Arc([0.0, 0.0, 0.003, 0.0, std::f64::consts::PI]),
        Member2d::Arc([0.0, 0.0, 0.003, std::f64::consts::PI, std::f64::consts::TAU]),
    ];
    cut(vec![arcs, circle(0.01, 0.002)], false);
}

#[test]
fn cutout_combination_keeps_assumptions_for_touching_shared_or_more_crossings() {
    for curves in [
        circle(0.006, 0.003),
        circle(0.002, 0.001),
        rectangle([0.005, -0.005], [0.01, 0.015]),
    ] {
        let first = if matches!(curves.first(), Some(Member2d::Circle(_))) {
            circle(0.0, 0.003)
        } else {
            rectangle([0.0, 0.0], [0.02, 0.01])
        };
        cut(vec![first, curves], true);
    }
    for other in [
        rectangle([0.02, 0.002], [0.03, 0.008]),
        rectangle([0.02, 0.01], [0.03, 0.02]),
    ] {
        cut(vec![rectangle([0.0, 0.0], [0.02, 0.01]), other], true);
    }
    cut(
        vec![
            circle(0.0, 0.003),
            circle(0.003, 0.003),
            circle(0.006, 0.002),
        ],
        true,
    );
    cut(
        vec![
            circle(0.0, 0.01),
            [circle(-0.003, 0.001), circle(0.003, 0.001)].concat(),
        ],
        true,
    );
}

#[test]
fn cutout_combination_keeps_assumptions_for_other_functions_and_curve_forms() {
    const POLES: [[f64; 2]; 4] = [[0.0, 0.0], [0.003, 0.003], [0.006, 0.003], [0.01, 0.0]];
    const KNOTS: [(u32, f64); 2] = [(4, 0.0), (4, 1.0)];
    let nested = [(xy(), circle(0.0, 0.003)), (xy(), circle(0.0, 0.001))];
    check("JMProtrusionFunction", &nested, true);
    check(crate::feature_list::SHEET_CUTOUT_FUNCTION, &nested, true);
    let ellipse = vec![Member2d::EllipticalArc(
        [0.0, 0.0, 0.004, 0.0, 0.5, 0.0, std::f64::consts::TAU],
        0,
    )];
    cut(vec![ellipse, circle(0.01, 0.001)], true);
    let mut open = rectangle([0.0, 0.0], [0.01, 0.01]);
    let closing = vec![open.pop().unwrap()];
    cut(vec![open, closing], true);
    cut(
        vec![
            vec![
                Member2d::Spline(&POLES, &KNOTS),
                Member2d::Line([0.01, 0.0, 0.0, 0.0]),
            ],
            circle(0.02, 0.001),
        ],
        true,
    );
}

#[test]
fn cutout_combination_keeps_assumptions_for_separate_sketches() {
    for other in [circle(0.0, 0.006), circle(0.03, 0.002), circle(0.01, 0.01)] {
        check_separate(&[(xy(), circle(0.0, 0.01)), (xy(), other)]);
    }
    let mut turned = xy();
    turned.x_axis = [0.0, 1.0, 0.0];
    turned.origin = [0.01, 0.0, 0.0];
    let mut moved = xy();
    moved.origin[2] = 0.001;
    let tilted = ProfileFrame {
        origin: [0.0; 3],
        normal: [0.0, 1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    for frame in [turned, moved, tilted] {
        let profiles = [(xy(), circle(0.0, 0.002)), (frame, circle(0.0, 0.002))];
        check_separate(&profiles);
        check_document(
            "JMCutoutFunction",
            profile_run_document_in_set("JMCutoutFunction", &profiles),
            2,
            true,
        );
    }
}

#[test]
fn cutout_combination_preserves_profile_set_islands_and_crossing_union() {
    for (curves, faces, holes) in [
        (vec![circle(0.0, 0.01), circle(0.0, 0.006)], 1, vec![1]),
        (
            vec![circle(0.0, 0.01), circle(0.0, 0.006), circle(0.0, 0.002)],
            2,
            vec![0, 1],
        ),
        (vec![circle(0.0, 0.003), circle(0.01, 0.003)], 2, vec![0, 0]),
        (
            vec![circle(0.0, 0.003), circle(0.003, 0.003)],
            3,
            vec![0, 0, 0],
        ),
    ] {
        let profiles = curves
            .into_iter()
            .map(|curves| (xy(), curves))
            .collect::<Vec<_>>();
        let result = decode(profile_run_document_in_set("JMCutoutFunction", &profiles));
        assert!(messages(&result, "feature.profile-combination-assumed").is_empty());
        let design = &result.ir().design;
        assert_eq!(design.sketches.len(), 1);
        let sketch = &design.sketches[0];
        let FeatureOperation::Extrude(extrude) = &design.features[0].definition.operation else {
            panic!("cutout")
        };
        let arrangement = Arrangement::new(&design.sketch_entities, &sketch.id).unwrap();
        let taken = arrangement.taken_in(&extrude.profile, sketch).unwrap();
        assert_eq!(
            taken
                .iter()
                .map(std::collections::BTreeSet::len)
                .sum::<usize>(),
            faces
        );
        let indices = taken
            .iter()
            .flatten()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(indices.len(), faces);
        let bounded = arrangement.faces().unwrap();
        let mut found = indices
            .into_iter()
            .map(|index| bounded.faces()[index].holes.len())
            .collect::<Vec<_>>();
        found.sort_unstable();
        assert_eq!(found, holes);
    }
}
