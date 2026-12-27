// SPDX-License-Identifier: Apache-2.0
//! The seeds, the area and the sizes of a fill pattern.

use super::super::{objects, part_with_history, timeline_feature, typed_timeline_with};
use crate::axis_tail::AxisTail;
use crate::carchive::reader::{WalkedEntity, WalkedFill, WalkedLine};
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::body::{Pattern, PatternSeeds};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::selection::Picks;

/// The fill pattern whose object names `direction` and `boundary`, and what its
/// notes state.
fn filled(shape: Option<u32>, direction: u32, boundary: &[u32]) -> (Pattern, String) {
    filled_along(shape, Some(WalkedEntity::Datum(direction)), None, boundary)
}

/// [`filled`], where `line` can give the direction.
fn filled_along(
    shape: Option<u32>,
    direction: Option<WalkedEntity>,
    line: Option<WalkedLine>,
    boundary: &[u32],
) -> (Pattern, String) {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Plane1" id="5"/><Feature Name="Fill1" id="9"><Dimension Name="D1">22</Dimension><Dimension Name="D2">60deg</Dimension><Dimension Name="D4">5mm</Dimension><Dimension Name="D5">other</Dimension></Feature></Keywords>"#,
        &[
            ("moRefPlane_c", "Plane1", 5),
            ("moAPattern_c", "Fill1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Fill1");
    let fill = WalkedFill {
        at: usize::try_from(name.unwrap().offset).unwrap(),
        shape,
        direction,
        line,
        boundary: boundary
            .iter()
            .map(|source| Some(WalkedEntity::Datum(*source)))
            .collect(),
        points: vec![[0.0, 0.1, 0.2], [0.0, 0.1, 0.3]],
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).fills = vec![fill];
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let Operation::Pattern(pattern) = &timeline_feature(&timeline, "Fill1").definition.operation
    else {
        panic!("a pattern")
    };
    let notes = typed.operations.iter().map(|note| note.message.as_str());
    ((**pattern).clone(), notes.collect())
}

#[test]
fn a_fill_pattern_keeps_its_area_and_its_sizes_as_options() {
    let (pattern, notes) = filled(Some(1), 5, &[5]);
    assert!(matches!(pattern.layout, PatternLayout::Native(_)));
    let names = pattern.native_options.keys().map(ToString::to_string);
    let expected = [
        "sldprt:D1",
        "sldprt:D2",
        "sldprt:D4",
        "sldprt:boundary",
        "sldprt:direction",
        "sldprt:instance_offsets_m",
        "sldprt:seed_shape",
    ];
    assert_eq!(names.collect::<Vec<_>>(), expected);
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("feature seeds")
    };
    // The pattern makes its seed itself, so it selects no feature.
    assert!(matches!(&features.picks, Picks::Named(picks) if picks.as_slice().is_empty()));
    // `D5` has neither a kind nor a value.
    assert!(notes.contains("a dimension that no operand holds"));
    assert!(!notes.contains("the seeds of a pattern"));
}

#[test]
fn a_fill_pattern_reports_the_operands_that_name_nothing() {
    let (pattern, notes) = filled(None, 999, &[]);
    assert!(notes.contains("the seeds of a pattern"));
    assert!(notes.contains("the direction of a fill pattern"));
    assert!(notes.contains("the boundary of a fill pattern"));
    assert!(!pattern
        .native_options
        .keys()
        .any(|name| name.to_string() == "sldprt:seed_shape"));
}

/// The sketch 77 holds no line at the place that the reference stores.
#[test]
fn a_fill_pattern_along_a_line_from_the_model_keeps_the_stored_direction() {
    use cadmpeg_ir::design::options::NativeOption;

    let line = WalkedLine {
        at: 0,
        sketch: 77,
        slot: 5,
        held: AxisTail {
            length: 0.9,
            point: [0.0, 0.1, 0.2],
            direction: [0.0, 1.0, 0.0],
        },
    };
    let (pattern, notes) = filled_along(Some(1), None, Some(line), &[5]);
    assert!(!notes.contains("the direction of a fill pattern"));
    let mut options = pattern.native_options.iter();
    let direction = options.find(|(name, _)| name.to_string() == "sldprt:direction");
    let Some((_, NativeOption::Vector(direction))) = direction else {
        panic!("a direction")
    };
    assert_eq!(direction.get().y.to_bits(), 1.0_f64.to_bits());
}
