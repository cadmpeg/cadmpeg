// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::regions::{Arrangement, Face};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use crate::sketches::sketch_id;
use crate::test_support::{profile_run_document, run_profile, Member2d, ProfileFrame, Slot};
use crate::SolidEdgeCodec;

/// Agreement of a computed millimetre or radian value with the hand-computed
/// one.
const EPS_VALUE: f64 = 1e-9;

const EXTRUDE: &str = "JMProtrusionFunction";
const CUTOUT: &str = "JMCutoutFunction";

/// A profile on the XY plane with normal +Z.
const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

type Profiles = [(ProfileFrame, Vec<Member2d>)];

fn decode(function: &str, profiles: &Profiles) -> DecodeResult {
    let bytes = profile_run_document(function, profiles, false, Slot::Empty, Slot::Dim(0.007));
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn circle(x: f64, radius: f64) -> Vec<Member2d> {
    vec![Member2d::Circle([x, 0.0, radius])]
}

/// Three sides of a square of side 10 mm, open towards +X.
fn three_sides() -> Vec<Member2d> {
    vec![
        Member2d::Line([0.01, 0.0, 0.0, 0.0]),
        Member2d::Line([0.0, 0.0, 0.0, 0.01]),
        Member2d::Line([0.0, 0.01, 0.01, 0.01]),
    ]
}

fn extrude_of(result: &DecodeResult) -> &Extrude {
    match &result.ir().design.features[0].definition.operation {
        FeatureOperation::Extrude(extrude) => extrude,
        other => panic!("expected an extrude, found {other:?}"),
    }
}

fn picked(result: &DecodeResult) -> Vec<PickTarget> {
    let Picks::Named(picks) = &extrude_of(result).profile.picks else {
        panic!("expected named picks");
    };
    picks
        .as_slice()
        .iter()
        .map(|pick| pick.target.clone())
        .collect()
}

fn count(result: &DecodeResult, code: &str) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .count()
}

fn assert_valid(result: &DecodeResult) {
    let mut ir = result.ir().clone();
    ir.source = None;
    let errors = cadmpeg_ir::validate::validate_neutral(&ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert_eq!(errors, Vec::<String>::new());
}

/// The faces that the profile of a feature with one combined sketch takes,
/// after the checks that hold for each such feature.
fn taken_faces(result: &DecodeResult, profiles: usize) -> Vec<Face> {
    let design = &result.ir().design;
    let id = sketch_id(run_profile(0));
    assert_eq!(picked(result), vec![PickTarget::Sketch(id.clone())]);
    assert_eq!(design.sketches.len(), 1);
    assert_eq!(design.sketches[0].id, id);
    assert!(design.sketch_entities.iter().all(|e| e.sketch == id));
    let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "combined-profiles").unwrap();
    let listed = (0..profiles)
        .map(|index| NativeOption::Integer(Dimension::Literal(i64::from(run_profile(index)))))
        .collect();
    assert_eq!(
        design.sketches[0].native_options.get(&key),
        Some(&NativeOption::List(listed))
    );
    assert_eq!(count(result, "feature.profile-combination-assumed"), 1);
    assert_eq!(count(result, "feature.open-profile-side-assumed"), 0);
    assert_eq!(count(result, "feature.open-profile-side-unread"), 0);
    assert_eq!(count(result, "feature.extent-unread"), 0);
    assert_valid(result);
    let arrangement = Arrangement::new(&design.sketch_entities, &id).unwrap();
    let faces = arrangement.faces().unwrap().faces();
    arrangement
        .taken(&extrude_of(result).profile)
        .unwrap()
        .into_iter()
        .flatten()
        .map(|face| faces[face].clone())
        .collect()
}

fn assert_separate(result: &DecodeResult, profiles: usize) {
    let expected = (0..profiles)
        .map(|index| PickTarget::Sketch(sketch_id(run_profile(index))))
        .collect::<Vec<_>>();
    assert_eq!(picked(result), expected);
    assert_eq!(result.ir().design.sketches.len(), profiles);
    assert!(result
        .ir()
        .design
        .sketches
        .iter()
        .all(|sketch| sketch.native_options.is_empty()));
    assert_eq!(count(result, "feature.profile-combination-assumed"), 1);
    assert_valid(result);
}

#[test]
fn a_profile_inside_another_bounds_a_hole() {
    for function in [EXTRUDE, CUTOUT] {
        for radii in [[0.003, 0.001], [0.001, 0.003]] {
            let result = decode(function, &radii.map(|radius| (XY, circle(0.0, radius))));
            let taken = taken_faces(&result, 2);
            assert_eq!(taken.len(), 1);
            assert_eq!(taken[0].outer.len(), 1);
            assert_eq!(taken[0].holes.len(), 1);
            let outer = result
                .ir()
                .design
                .sketch_entities
                .iter()
                .find(|entity| entity.id == taken[0].outer[0].entity)
                .unwrap();
            let EntityDefinition::Free(PlanarCurve::Circle { radius, .. }) = &outer.definition
            else {
                panic!("expected a circle");
            };
            assert!((radius.get() - 3.0).abs() <= EPS_VALUE);
        }
    }
}

#[test]
fn a_profile_apart_from_nested_profiles_is_a_region_of_its_own() {
    let result = decode(
        EXTRUDE,
        &[
            (XY, circle(0.0, 0.003)),
            (XY, circle(0.0, 0.001)),
            (XY, circle(0.01, 0.002)),
        ],
    );
    let mut holes = taken_faces(&result, 3)
        .iter()
        .map(|face| face.holes.len())
        .collect::<Vec<_>>();
    holes.sort_unstable();
    assert_eq!(holes, vec![0, 1]);
}

/// A frame at (10, 5) mm whose x axis is the model y axis.
const TURNED: ProfileFrame = ProfileFrame {
    origin: [0.01, 0.005, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [0.0, 1.0, 0.0],
};

#[test]
fn chains_that_close_only_together_bound_one_region() {
    // The model arc from -90 to 90 degrees runs from -180 to 0 degrees in the
    // turned frame.
    let result = decode(
        EXTRUDE,
        &[
            (XY, three_sides()),
            (TURNED, vec![Member2d::Arc([0.0, 0.0, 0.005, -PI, 0.0])]),
        ],
    );
    let taken = taken_faces(&result, 2);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].outer.len(), 4);
    assert!(taken[0].holes.is_empty());
    let (center, start, end) = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Arc {
                center, start, end, ..
            }) => Some((center.get(), start.get(), end.get())),
            _ => None,
        })
        .unwrap();
    assert!((center.u - 10.0).abs() <= EPS_VALUE);
    assert!((center.v - 5.0).abs() <= EPS_VALUE);
    assert!((start + FRAC_PI_2).abs() <= EPS_VALUE);
    assert!((end - FRAC_PI_2).abs() <= EPS_VALUE);
}

/// The curves of the one sketch that three sides of a square and `closing`,
/// which closes them in the turned frame, make.
fn closed_by(closing: Member2d) -> Vec<PlanarCurve> {
    let result = decode(EXTRUDE, &[(XY, three_sides()), (TURNED, vec![closing])]);
    let taken = taken_faces(&result, 2);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].outer.len(), 4);
    result
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter_map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) => Some(curve.clone()),
            EntityDefinition::Defined { .. } => None,
        })
        .collect()
}

#[test]
fn an_elliptical_arc_closes_a_chain_of_another_frame() {
    let arc = Member2d::EllipticalArc([0.0, 0.0, 0.005, 0.0, 0.5, -PI, 0.0], 1);
    let ends = closed_by(arc)
        .iter()
        .find_map(|curve| match curve {
            PlanarCurve::Ellipse { major, .. } => {
                let [u, v] = major.get();
                assert!(u.abs() <= EPS_VALUE && (v - 1.0).abs() <= EPS_VALUE);
                curve.ends()
            }
            _ => None,
        })
        .unwrap();
    for (end, v) in ends.into_iter().zip([0.0, 10.0]) {
        assert!((end.get().u - 10.0).abs() <= EPS_VALUE);
        assert!((end.get().v - v).abs() <= EPS_VALUE);
    }
}

#[test]
fn a_spline_closes_a_chain_of_another_frame() {
    const POLES: &[[f64; 2]] = &[
        [-0.005, 0.0],
        [-0.005, -0.003],
        [0.005, -0.003],
        [0.005, 0.0],
    ];
    let poles = closed_by(Member2d::Spline(POLES, &[(4, 0.0), (4, 1.0)]))
        .iter()
        .find_map(|curve| match curve {
            PlanarCurve::Nurbs(spline) => Some(spline.control_points()),
            _ => None,
        })
        .unwrap();
    let expected = [[10.0, 0.0], [13.0, 0.0], [13.0, 10.0], [10.0, 10.0]];
    assert_eq!(poles.len(), expected.len());
    for (pole, [u, v]) in poles.iter().zip(expected) {
        assert!((pole.get().u - u).abs() <= EPS_VALUE);
        assert!((pole.get().v - v).abs() <= EPS_VALUE);
    }
}

#[test]
fn profiles_that_are_apart_keep_their_sketches() {
    let result = decode(
        EXTRUDE,
        &[(XY, circle(0.0, 0.001)), (XY, circle(0.01, 0.001))],
    );
    assert_separate(&result, 2);
}

#[test]
fn profiles_on_two_planes_keep_their_sketches() {
    let raised = ProfileFrame {
        origin: [0.0, 0.0, 0.005],
        ..XY
    };
    let opposed = ProfileFrame {
        normal: [0.0, 0.0, -1.0],
        ..XY
    };
    for frame in [raised, opposed] {
        let result = decode(
            EXTRUDE,
            &[(XY, circle(0.0, 0.003)), (frame, circle(0.0, 0.001))],
        );
        assert_separate(&result, 2);
    }
}

#[test]
fn crossing_profiles_keep_their_sketches() {
    let result = decode(
        EXTRUDE,
        &[(XY, circle(0.0, 0.003)), (XY, circle(0.003, 0.003))],
    );
    assert_separate(&result, 2);
}

#[test]
fn an_open_chain_beside_nested_profiles_keeps_the_sketches() {
    let result = decode(
        EXTRUDE,
        &[
            (XY, three_sides()),
            (XY, circle(0.03, 0.003)),
            (XY, circle(0.03, 0.001)),
        ],
    );
    assert_separate(&result, 3);
}

#[test]
fn touching_profiles_keep_their_sketches() {
    // A circle inside, tangent to the first one.
    let inside = [(XY, circle(0.0, 0.003)), (XY, circle(0.002, 0.001))];
    assert_separate(&decode(EXTRUDE, &inside), 2);
    // A circle outside, tangent to one that holds a nested circle.
    let beside = [
        (XY, circle(0.0, 0.003)),
        (XY, circle(0.0, 0.001)),
        (XY, circle(0.005, 0.002)),
    ];
    assert_separate(&decode(EXTRUDE, &beside), 3);
    // Two squares that share one corner, one of them around a circle.
    let square = |low: f64, high: f64| {
        vec![
            Member2d::Line([low, low, high, low]),
            Member2d::Line([high, low, high, high]),
            Member2d::Line([high, high, low, high]),
            Member2d::Line([low, high, low, low]),
        ]
    };
    let corner = [
        (XY, square(-0.01, 0.01)),
        (XY, circle(0.0, 0.001)),
        (XY, square(0.01, 0.02)),
    ];
    assert_separate(&decode(EXTRUDE, &corner), 3);
}

#[test]
fn a_profile_that_is_partly_inside_another_keeps_the_sketches() {
    let two = |first: [f64; 2], second: [f64; 2]| {
        [circle(first[0], first[1]), circle(second[0], second[1])].concat()
    };
    // One loop of the second profile is inside the first, and one is apart.
    let apart = [
        (XY, circle(0.0, 0.003)),
        (XY, two([0.0, 0.001], [0.01, 0.001])),
    ];
    assert_separate(&decode(EXTRUDE, &apart), 2);
    // The second profile is between the two loops of the first.
    let between = [
        (XY, two([0.0, 0.003], [0.0, 0.001])),
        (XY, circle(0.0, 0.002)),
    ];
    assert_separate(&decode(EXTRUDE, &between), 2);
}

#[test]
fn a_profile_with_all_loops_inside_another_bounds_holes() {
    let holes = [circle(-0.002, 0.001), circle(0.002, 0.001)].concat();
    let result = decode(EXTRUDE, &[(XY, circle(0.0, 0.005)), (XY, holes)]);
    let taken = taken_faces(&result, 2);
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].holes.len(), 2);
}

#[test]
fn the_native_options_of_a_later_profile_keep_its_position() {
    let result = decode(
        EXTRUDE,
        &[(XY, circle(0.0, 0.001)), (XY, circle(0.01, 0.001))],
    );
    let codec = cadmpeg_ir::codec_id!("solidedge");
    let key = |name: &str| CodecName::new(&codec, name).unwrap();
    let value = |value: i64| NativeOption::Integer(Dimension::Literal(value));
    let mut sketches = result.ir().design.sketches.clone();
    for (sketch, plane) in sketches.iter_mut().zip([7, 8]) {
        sketch
            .native_options
            .insert(key("profile-plane-object"), value(plane));
    }
    let options = super::native_options(&[101, 1101], &[&sketches[0], &sketches[1]]).unwrap();
    assert_eq!(
        options,
        BTreeMap::from([
            (
                key("combined-profiles"),
                NativeOption::List(vec![value(101), value(1101)]),
            ),
            (key("profile-plane-object"), value(7)),
            (key("profile-plane-object-2"), value(8)),
        ])
    );
}

#[test]
fn throwaway_debug() {
    const POLES: &[[f64; 2]] = &[
        [-0.005, 0.0],
        [-0.005, -0.003],
        [0.005, -0.003],
        [0.005, 0.0],
    ];
    for closing in [
        Member2d::Arc([0.0, 0.0, 0.005, -PI, 0.0]),
        Member2d::EllipticalArc([0.0, 0.0, 0.005, 0.0, 0.5, -PI, 0.0], 1),
        Member2d::Spline(POLES, &[(4, 0.0), (4, 1.0)]),
    ] {
        let result = decode(EXTRUDE, &[(XY, three_sides()), (TURNED, vec![closing])]);
        let ir = result.ir();
        println!("== unstated {:?}", ir.design.features[0].unstated);
        for loss in &result.report().losses {
            println!("loss {} {}", loss.code, loss.message);
        }
        let base = super::sketch_frame(ir, &ir.design.sketches[0].id).unwrap();
        let mut entities = Vec::new();
        for entity in &ir.design.sketch_entities {
            let frame = super::sketch_frame(ir, &entity.sketch).unwrap();
            println!(
                "{} same plane {}",
                entity.id,
                super::same_plane(&base, &frame)
            );
            let EntityDefinition::Free(curve) = &entity.definition else {
                println!("defined {:?}", entity.definition);
                continue;
            };
            let moved = super::in_frame(curve, &frame, &base);
            println!("  {curve:?}\n  -> {moved:?}");
            if let Some(moved) = moved {
                entities.push(cadmpeg_ir::design::ops::sketch::SketchEntity {
                    sketch: ir.design.sketches[0].id.clone(),
                    definition: EntityDefinition::Free(moved),
                    ..entity.clone()
                });
            }
        }
        let arrangement = Arrangement::new(&entities, &ir.design.sketches[0].id).unwrap();
        for entity in &entities {
            println!("cuts {:?}", arrangement.borders(&entity.id));
        }
        println!(
            "faces {:?}",
            arrangement.faces().map(|faces| faces.faces().to_vec())
        );
        println!(
            "loops {:?}",
            arrangement.whole_loops().map(|loops| loops.len())
        );
    }
}
