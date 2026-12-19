// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{Sweep, SweepSection};
use cadmpeg_ir::design::options::{BodyForm, Boolean};
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picks};

use crate::features::feature_id;
use crate::sketches::sketch_id;
use crate::test_support::sweep::{sweep_document, sweep_section_set, sweep_trace_set};
use crate::test_support::{Member2d, ProfileFrame};
use crate::SolidEdgeCodec;

/// The path profile: the XY plane with normal +Z.
const PATH_FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

/// The section profile: the YZ plane with normal +X, at the path start.
const SECTION_FRAME: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [1.0, 0.0, 0.0],
    x_axis: [0.0, 1.0, 0.0],
};

fn decode(bytes: Vec<u8>) -> DecodeResult {
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

fn operation(result: &DecodeResult) -> &FeatureOperation {
    &result.ir().design.features[0].definition.operation
}

/// A straight path of 50 mm along x.
fn path() -> Vec<Member2d> {
    vec![Member2d::Line([0.0, 0.0, 0.050, 0.0])]
}

/// A guide of 50 mm along x, offset by 5 mm.
fn guide() -> Vec<Member2d> {
    vec![Member2d::Line([0.0, 0.005, 0.050, 0.005])]
}

/// A square section of 10 mm.
fn square() -> Vec<Member2d> {
    vec![
        Member2d::Line([0.0, 0.0, 0.010, 0.0]),
        Member2d::Line([0.010, 0.0, 0.010, 0.010]),
        Member2d::Line([0.010, 0.010, 0.0, 0.010]),
        Member2d::Line([0.0, 0.010, 0.0, 0.0]),
    ]
}

fn picked_sketch(selection: &OrderedSelection) -> PickTarget {
    let Picks::Named(members) = &selection.picks else {
        panic!("expected a named selection");
    };
    let [pick] = members.as_slice() else {
        panic!("expected one pick");
    };
    pick.target.clone()
}

fn sweep_of(result: &DecodeResult) -> &Sweep {
    let FeatureOperation::Sweep(sweep) = operation(result) else {
        panic!("expected a sweep, found {:?}", operation(result));
    };
    sweep
}

#[test]
fn a_square_section_along_a_straight_path_is_a_sweep() {
    let path = path();
    let square = square();
    let result = decode(sweep_document(
        &[(&PATH_FRAME, &path)],
        &[(&SECTION_FRAME, &square)],
    ));
    let sweep = sweep_of(&result);
    let SweepSection::Profile(section) = &sweep.section else {
        panic!("expected a profile section");
    };
    assert_eq!(
        picked_sketch(section),
        PickTarget::Sketch(sketch_id(sweep_section_set(0) + 1))
    );
    assert_eq!(
        picked_sketch(&sweep.path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(0) + 1))
    );
    assert!(sweep.guides.is_empty());
    assert_eq!(sweep.output.body, Some(BodyForm::Solid));
    assert!(matches!(sweep.output.boolean, Some(Boolean::NewBody)));
    let design = &result.ir().design;
    let owner = feature_id(10);
    assert_eq!(
        design
            .sketches
            .iter()
            .filter(|sketch| sketch.owner == owner)
            .count(),
        2
    );
    // The path line and the four section lines.
    assert_eq!(design.sketch_entities.len(), 5);
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
    assert!(!codes(&result).contains(&"sketch.unread".to_owned()));
}

#[test]
fn a_second_trace_curve_is_a_guide_and_the_section_follows_both() {
    let path = path();
    let guide = guide();
    let square = square();
    let result = decode(sweep_document(
        &[(&PATH_FRAME, &path), (&PATH_FRAME, &guide)],
        &[(&SECTION_FRAME, &square)],
    ));
    let sweep = sweep_of(&result);
    let SweepSection::Profile(section) = &sweep.section else {
        panic!("expected a profile section");
    };
    assert_eq!(
        picked_sketch(section),
        PickTarget::Sketch(sketch_id(sweep_section_set(0) + 1))
    );
    assert_eq!(
        picked_sketch(&sweep.path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(0) + 1))
    );
    let [stated] = sweep.guides.as_slice() else {
        panic!("expected one guide");
    };
    assert_eq!(
        picked_sketch(&stated.path),
        PickTarget::Sketch(sketch_id(sweep_trace_set(1) + 1))
    );
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 3);
    // The path line, the guide line and the four section lines.
    assert_eq!(design.sketch_entities.len(), 6);
    let codes = codes(&result);
    assert!(!codes.contains(&"feature.extent-unread".to_owned()));
    assert!(!codes.contains(&"sketch.unread".to_owned()));
}

#[test]
fn a_sweep_without_a_section_stays_unresolved() {
    let path = path();
    let result = decode(sweep_document(&[(&PATH_FRAME, &path)], &[]));
    assert!(matches!(
        operation(&result),
        FeatureOperation::Unresolved { native_options, .. }
            if native_options.keys().any(|key| key.as_str() == "solidedge:profile")
    ));
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
}

#[test]
fn scale_law_follows_both_variable_profile_lists() {
    use crate::test_support::sweep::scaled_sweep_document;
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::shared::Law;
    use cadmpeg_ir::design::ops::swept::ScalingLaw;
    let path = path();
    let section = square();
    for count in [1, 2, 3] {
        for finish in [2.0, 3.0] {
            let result = decode(scaled_sweep_document(
                &vec![(&PATH_FRAME, path.as_slice()); count],
                &vec![(&SECTION_FRAME, section.as_slice()); count],
                Some([1.0, finish]),
            ));
            let Some(ScalingLaw::Law(Law::Linear {
                start: Some(Dimension::Literal(start)),
                end: Some(Dimension::Literal(end)),
            })) = &sweep_of(&result).controls.scaling
            else {
                panic!("expected linear scaling");
            };
            assert_eq!(start.get(), 1.0);
            assert_eq!(end.get(), finish);
            assert!(!codes(&result).contains(&"feature.sweep-scale-unread".to_owned()));
        }
    }
}

/// The incompleteness mark of each feature.
fn marks(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<Option<cadmpeg_ir::topology::Unstated>> {
    let features = &result.ir().design.features;
    features.iter().map(|feature| feature.unstated).collect()
}

#[test]
fn unread_scale_retains_sweep_and_reports_loss() {
    use crate::test_support::sweep::scaled_sweep_document;
    let path = path();
    let section = square();
    for scales in [None, Some([f64::NAN, 2.0]), Some([1.0, f64::INFINITY])] {
        let result = decode(scaled_sweep_document(
            &[(&PATH_FRAME, &path)],
            &[(&SECTION_FRAME, &section)],
            scales,
        ));
        assert!(sweep_of(&result).controls.scaling.is_none());
        assert!(codes(&result).contains(&"feature.sweep-scale-unread".to_owned()));
        assert_eq!(
            marks(&result),
            [Some(cadmpeg_ir::topology::Unstated::Members)]
        );
    }
}

#[test]
fn unit_scale_pair_has_no_scale_law() {
    let path = path();
    let section = square();
    let result = decode(sweep_document(
        &[(&PATH_FRAME, &path)],
        &[(&SECTION_FRAME, &section)],
    ));
    assert!(sweep_of(&result).controls.scaling.is_none());
    assert!(!codes(&result).contains(&"feature.sweep-scale-unread".to_owned()));
    assert_eq!(marks(&result), [None]);
}

#[test]
fn a_sweep_with_a_second_section_is_marked_as_incomplete() {
    let result = decode(sweep_document(
        &[(&PATH_FRAME, &path())],
        &[(&SECTION_FRAME, &square()), (&SECTION_FRAME, &square())],
    ));
    assert_eq!(
        marks(&result),
        [Some(cadmpeg_ir::topology::Unstated::Members)]
    );
    assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
}
