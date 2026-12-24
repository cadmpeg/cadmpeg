// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::FRAC_PI_2;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::dressup::HolePositions;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, Sketch, SketchPlane};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::Vector3;

use crate::sketches::sketch_id;
use crate::test_support::messages;
use crate::test_support::pattern_profile::{
    document, document_with_replaced_member, document_with_single_table_source, Pattern, PATTERN,
};
use crate::test_support::{Dress, HoleProps, Member2d, ProfileFrame, Slot};
use crate::SolidEdgeCodec;

const EPS: f64 = 1e-9;
const EXTRUDE: &str = "JMProtrusionFunction";
const ASSUMED: &str = "sketch.pattern-profile-assumed";
const LINK: &str = "sketch.pattern-link-not-transferred";
const UNREAD: &str = "sketch.unread";

fn decode(bytes: Vec<u8>) -> DecodeResult {
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

/// A frame on the plane y = 0.03, parallel to no source profile.
fn tilted() -> ProfileFrame {
    ProfileFrame {
        origin: [0.01, 0.03, 0.02],
        normal: [0.0, -1.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
    }
}

fn pattern(members: &[(u32, u8)]) -> Pattern<'_> {
    Pattern {
        frame: tilted(),
        members,
        count_error: 0,
    }
}

fn corner() -> [Member2d; 3] {
    [
        Member2d::Line([0.0, 0.0, 0.01, 0.0]),
        Member2d::Arc([0.0, 0.0, 0.01, 0.0, FRAC_PI_2]),
        Member2d::Line([0.0, 0.01, 0.0, 0.0]),
    ]
}

fn sketch(result: &DecodeResult, profile: u32) -> &Sketch {
    let id = sketch_id(profile);
    result
        .ir()
        .design
        .sketches
        .iter()
        .find(|sketch| sketch.id == id)
        .unwrap()
}

fn curves(result: &DecodeResult, profile: u32) -> Vec<&PlanarCurve> {
    let id = sketch_id(profile);
    result
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == id)
        .map(|entity| match &entity.definition {
            EntityDefinition::Free(curve) => curve,
            EntityDefinition::Defined { .. } => panic!("expected a free curve"),
        })
        .collect()
}

fn assert_on_tilted_frame(sketch: &Sketch) {
    let SketchPlane::Placed(plane) = &sketch.plane else {
        panic!("expected a placed sketch");
    };
    let frame = plane.resolved.as_ref().unwrap();
    let near = |actual: Vector3, expected: [f64; 3]| {
        let expected = Vector3::new(expected[0], expected[1], expected[2]);
        assert!((actual.x - expected.x).abs() <= EPS);
        assert!((actual.y - expected.y).abs() <= EPS);
        assert!((actual.z - expected.z).abs() <= EPS);
    };
    let origin = frame.origin.get();
    near(
        Vector3::new(origin.x, origin.y, origin.z),
        [10.0, 30.0, 20.0],
    );
    near(Vector3::from(frame.x_axis), [1.0, 0.0, 0.0]);
    near(Vector3::from(frame.y_axis), [0.0, 0.0, 1.0]);
    near(Vector3::from(frame.z_axis), [0.0, -1.0, 0.0]);
}

fn source_option(sketch: &Sketch) -> Option<&NativeOption> {
    let key = CodecName::new(
        &cadmpeg_ir::codec_id!("solidedge"),
        "pattern-source-profile-object",
    )
    .unwrap();
    sketch.native_options.get(&key)
}

#[test]
fn inline_members_lie_on_the_frame_of_the_pattern_profile() {
    let result = decode(document(
        EXTRUDE,
        &[(72, PATTERN)],
        &[&corner()],
        &[pattern(&[(200, b'g'), (201, b't'), (202, b'g')])],
        &[],
    ));
    assert_eq!(result.ir().design.sketches.len(), 1);
    let stated = sketch(&result, PATTERN);
    assert_on_tilted_frame(stated);
    assert_eq!(
        source_option(stated),
        Some(&NativeOption::Integer(Dimension::Literal(101)))
    );
    let curves = curves(&result, PATTERN);
    assert_eq!(curves.len(), 3);
    let PlanarCurve::Line { start, end } = curves[0] else {
        panic!("expected a line");
    };
    assert!(start.get().u.abs() <= EPS && start.get().v.abs() <= EPS);
    assert!((end.get().u - 10.0).abs() <= EPS && end.get().v.abs() <= EPS);
    assert!(matches!(curves[1], PlanarCurve::Arc { .. }));
    assert_eq!(messages(&result, ASSUMED).len(), 1);
    assert!(messages(&result, LINK)[0].contains("0x65"));
    assert!(messages(&result, UNREAD).is_empty());
}

#[test]
fn members_of_two_profiles_state_one_sketch_without_a_single_source() {
    let result = decode(document(
        EXTRUDE,
        &[(72, PATTERN)],
        &[&corner(), &corner()],
        &[pattern(&[(201, b't'), (1200, b'g')])],
        &[],
    ));
    let stated = sketch(&result, PATTERN);
    assert_on_tilted_frame(stated);
    assert_eq!(source_option(stated), None);
    assert_eq!(curves(&result, PATTERN).len(), 2);
    let link = messages(&result, LINK);
    assert_eq!(link.len(), 1);
    assert!(link[0].contains("0x65") && link[0].contains("0x44d"));
}

#[test]
fn a_hole_reads_its_position_from_a_pattern_profile() {
    let props = HoleProps {
        kind: 0,
        diameter: 0.004,
        head_diameter: 0.0,
        head_depth: 0.0,
        sink_degrees: 0.0,
        depth: 0.0,
        thread_depth: 0.0,
        thread: None,
    };
    let result = decode(document(
        "JMHoleFunction",
        &[(68, PATTERN)],
        &[&[Member2d::Hole([0.004, 0.005])]],
        &[pattern(&[(200, b's')])],
        &[
            (96, Dress::Props(props)),
            (208, Dress::Value(Slot::Double(16.0))),
            (236, Dress::Value(Slot::Double(1.0))),
        ],
    ));
    assert_on_tilted_frame(sketch(&result, PATTERN));
    let curves = curves(&result, PATTERN);
    let [PlanarCurve::Point(point)] = curves.as_slice() else {
        panic!("expected one point");
    };
    assert!((point.get().u - 4.0).abs() <= EPS && (point.get().v - 5.0).abs() <= EPS);
    let FeatureOperation::Hole(hole) = &result.ir().design.features[0].definition.operation else {
        panic!("expected a hole");
    };
    assert!(matches!(hole.positions, HolePositions::Points { .. }));
}

#[test]
fn a_revolve_names_its_pattern_profile() {
    let axis = Slot::Axis {
        point: [0.03, 0.03, 0.0],
        direction: [0.0, 0.0, 1.0],
    };
    let result = decode(document(
        "JMRevolvedProtrusionFunction",
        &[(72, PATTERN)],
        &[&[Member2d::Line([0.0, 0.0, 0.0, 0.02])]],
        &[pattern(&[(200, b'g')])],
        &[
            (100, Dress::Value(Slot::Double(13.0))),
            (128, Dress::Value(Slot::Double(3.0))),
            (184, Dress::Value(axis)),
            (212, Dress::Value(Slot::Double(FRAC_PI_2))),
        ],
    ));
    assert!(matches!(
        result.ir().design.features[0].definition.operation,
        FeatureOperation::Revolve(_)
    ));
    assert_on_tilted_frame(sketch(&result, PATTERN));
}

#[test]
fn loft_sections_that_share_curves_are_separate_sketches() {
    let members = [(200, b'g'), (202, b'g')];
    let mut second = pattern(&members);
    second.frame.origin = [0.01, 0.05, 0.02];
    let result = decode(document(
        "JMLoftedProtrusionFunction",
        &[(72, PATTERN), (92, PATTERN + 1)],
        &[&corner()],
        &[pattern(&members), second],
        &[],
    ));
    let FeatureOperation::Loft(loft) = &result.ir().design.features[0].definition.operation else {
        panic!("expected a loft");
    };
    assert_eq!(loft.sections.len(), 2);
    assert_eq!(curves(&result, PATTERN).len(), 2);
    assert_eq!(curves(&result, PATTERN + 1).len(), 2);
    let ids: std::collections::BTreeSet<_> = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect();
    assert_eq!(ids.len(), 4);
}

#[test]
fn a_source_profile_names_its_curve_from_the_second_member_table() {
    let closed = corner();
    let mut apart = corner();
    apart[2] = Member2d::Line([-0.01, 0.01, -0.01, 0.0]);
    for (source, stale) in [
        (&closed, 999),
        (&closed, u32::MAX),
        (&apart, u32::MAX),
        (&closed, 0xFFFF_FFFD),
    ] {
        let result = decode(document_with_replaced_member(
            EXTRUDE,
            &[(72, PATTERN)],
            &[source],
            &[pattern(&[(202, b'g')])],
            stale,
        ));
        let expected = NativeOption::Integer(Dimension::Literal(101));
        assert_eq!(source_option(sketch(&result, PATTERN)), Some(&expected));
        assert_eq!(messages(&result, LINK).len(), 1);
        assert_eq!(curves(&result, PATTERN).len(), 1);
    }
}

#[test]
fn a_profile_keeps_its_curve_keys_beside_a_pattern_profile() {
    let members = [(200, b'g'), (202, b'g')];
    let result = decode(document(
        "JMLoftedProtrusionFunction",
        &[(72, 101), (92, PATTERN)],
        &[&corner()],
        &[pattern(&members)],
        &[],
    ));
    let mut keys: Vec<_> = result
        .ir()
        .design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.as_str().rsplit('#').next().unwrap())
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["200", "201", "202", "310-200", "310-202"]);
    assert_eq!(messages(&result, LINK).len(), 1);
    assert!(messages(&result, "sketch.shared-curve-link-not-transferred").is_empty());
}

#[test]
fn an_unknown_entry_tag_leaves_the_frame_unread() {
    let result = decode(document(
        EXTRUDE,
        &[(72, PATTERN)],
        &[&corner()],
        &[pattern(&[(200, b'g'), (201, b'z')])],
        &[],
    ));
    assert!(result.ir().design.sketches.is_empty());
    assert!(messages(&result, UNREAD)[0].contains("tag 0x7a"));
}

#[test]
fn a_pattern_profile_without_the_repeated_count_has_no_inline_members() {
    let mut other = pattern(&[(200, b'g')]);
    other.count_error = 1;
    let result = decode(document(
        EXTRUDE,
        &[(72, PATTERN)],
        &[&corner()],
        &[other],
        &[],
    ));
    assert!(result.ir().design.sketches.is_empty());
    assert!(messages(&result, UNREAD)[0].contains("not a profile"));
}

#[test]
fn a_single_table_source_profile_links_to_a_pattern_profile_and_skips_sentinels() {
    let result = decode(document_with_single_table_source(
        EXTRUDE,
        &[(72, 101), (92, PATTERN)],
        &[&corner()],
        &[pattern(&[(200, b'g')])],
        &[200, 0xFFFF_FFFD, 0xFFFF_FFFE, 0xFFFF_FFFF],
    ));
    assert_eq!(messages(&result, LINK).len(), 1);
    assert!(messages(&result, LINK)[0].contains("0x65"));
    assert_eq!(messages(&result, "sketch.current-member-assumed").len(), 1);
    assert!(messages(&result, UNREAD).is_empty());
}
