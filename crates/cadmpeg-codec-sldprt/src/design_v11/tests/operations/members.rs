// SPDX-License-Identifier: Apache-2.0
//! The path, the profile placement and the trims of a structural member.

use super::sweep_paths::with_chained_sketch;
use super::*;
use crate::axis_tail::AxisTail;
use crate::carchive::reader::{MemberPart, WalkedLine};
use crate::loss::SldprtLossCode;
use cadmpeg_ir::design::options::Boolean;

/// The structural member whose segment and trim name the line `held` of the sketch 8, and what its
/// notes state.
fn member(held: [f64; 7]) -> (cadmpeg_ir::design::ops::swept::Sweep, String) {
    let (ir, read, native, _) = with_chained_sketch("moWeldMemberFeat_c");
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Last");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let line = WalkedLine {
        at,
        sketch: 8,
        slot: 0,
        held: AxisTail::of(held),
    };
    let parts = vec![
        (at, MemberPart::Alignment(vec![line, line])),
        (at, MemberPart::Segment(Some((line, [1, 5, 5])))),
        (
            at,
            MemberPart::Trim(Some(([0.0, 0.1, 0.2], 0.25, Some(line)))),
        ),
    ];
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    walk_of(&mut exact, &lane.id).member_parts = parts;
    let mut objects = super::super::objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) =
        super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let Operation::Sweep(sweep) = &timeline_feature(&timeline, "Last").definition.operation else {
        panic!("a sweep")
    };
    let code = SldprtLossCode::DesignMemberLayoutNative.kind();
    assert!(typed.operations.iter().any(|note| note.code == code));
    let notes = typed.operations.iter().map(|note| note.message.as_str());
    ((**sweep).clone(), notes.collect())
}

const PATH: &str = "the path segments of a structural member";
const TRIMS: &str = "the trims of a structural member";

#[test]
fn a_structural_member_follows_the_lines_of_its_segments() {
    let (sweep, notes) = member([0.05, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    assert!(!notes.contains(PATH) && !notes.contains(TRIMS), "{notes}");
    let Picks::Named(picks) = &sweep.path.picks else {
        panic!("a path")
    };
    let [pick] = picks.as_slice() else {
        panic!("one segment")
    };
    assert!(matches!(pick.target, PickTarget::SketchEntity(_)));
    assert_eq!(sweep.output.boolean, Some(Boolean::NewBody));
    let names = sweep.native_options.keys().map(ToString::to_string);
    let expected = [
        "sldprt:profile_placement",
        "sldprt:segment_words",
        "sldprt:trims",
    ];
    assert_eq!(names.collect::<Vec<_>>(), expected);
}

#[test]
fn a_structural_member_reports_the_lines_that_its_sketch_does_not_hold() {
    let (sweep, notes) = member([0.05, 0.9, 0.0, 0.0, 0.0, 1.0, 0.0]);
    assert!(notes.contains(PATH) && notes.contains(TRIMS), "{notes}");
    let names = sweep.native_options.keys().map(ToString::to_string);
    assert_eq!(names.collect::<Vec<_>>(), ["sldprt:segment_words"]);
}

/// The segments of one group can be parallel. A sweep has one connected path, so the segments are
/// then a spine, and the profile is an option.
#[test]
fn segments_that_form_no_chain_are_a_spine() {
    let (ir, read, native, _) = with_chained_sketch("moWeldMemberFeat_c");
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Last");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let operation = |second: [f64; 7]| {
        let segment = |held| {
            let line = WalkedLine {
                at,
                sketch: 8,
                slot: 0,
                held: AxisTail::of(held),
            };
            (at, MemberPart::Segment(Some((line, [1, 5, 5]))))
        };
        let first = [0.05, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        walk_of(&mut exact, &lane.id).member_parts = vec![segment(first), segment(second)];
        let mut objects =
            super::super::objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let (timeline, _, _) =
            super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
        let operation = &timeline_feature(&timeline, "Last").definition.operation;
        operation.clone()
    };
    let joined = operation([0.02, 0.05, 0.0, 0.0, 0.0, 1.0, 0.0]);
    assert!(matches!(joined, Operation::Sweep(_)));
    let apart = operation([0.05, 0.0, 0.02, 0.0, 1.0, 0.0, 0.0]);
    let Operation::ImplicitSweep(apart) = apart else {
        panic!("a spine")
    };
    assert!(apart.spine.is_some());
    let mut names = apart.native_options.keys().map(ToString::to_string);
    assert!(names.any(|name| name == "sldprt:profile"));
}
