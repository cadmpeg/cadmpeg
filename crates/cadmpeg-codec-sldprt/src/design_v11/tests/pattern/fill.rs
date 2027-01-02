// SPDX-License-Identifier: Apache-2.0
//! The seeds, the area and the sizes of a fill pattern.

use super::super::{
    objects, part_with_history, timeline_feature, typed_timeline_with, typed_timeline_with_read,
};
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

/// The history shows the dimensions of a sketch that the object holds with those of the pattern.
#[test]
fn a_fill_pattern_does_not_keep_the_dimensions_of_its_sketch() {
    use crate::records::{ArchiveParameterClass, FeatureInputScalar, FeatureInputScalarRole};

    let names = |holds: bool| {
        let ir = part_with_history(
            br#"<Keywords Name="Part"><Sketch Name="Sketch1" id="6"><Dimension Name="Lean">22deg</Dimension></Sketch><Feature Name="Plane1" id="7"/><Feature Name="Fill1" id="9"><Dimension Name="D2">60deg</Dimension><Dimension Name="Lean">22deg</Dimension></Feature></Keywords>"#,
            &[
                ("moProfileFeature_c", "Sketch1", 6),
                ("moRefPlane_c", "Plane1", 7),
                ("moAPattern_c", "Fill1", 9),
            ],
        );
        let mut native = crate::test_support::native::sldprt_native(&ir);
        let lane = &mut native.feature_input_lanes[0];
        let offset = u64::try_from(lane.native_payload.len()).unwrap();
        let name = crate::test_support::records::input_name("lean", &lane.id, offset, "Lean");
        lane.names.push(name);
        lane.scalars.push(FeatureInputScalar {
            id: "scalar".to_owned(),
            parent: lane.id.clone(),
            feature_ref: None,
            ordinal: 0,
            offset,
            object_id: None,
            name: "lean".to_owned(),
            value: cadmpeg_ir::scalar::FiniteReal::new(22.0_f64.to_radians()),
            role: FeatureInputScalarRole::Native,
            operands: Vec::new(),
            archive_class: Some(ArchiveParameterClass::Angle),
            archive_object_id: None,
        });
        let at = lane.names.iter().find(|name| name.value == "Fill1");
        let at = usize::try_from(at.unwrap().offset).unwrap();
        let mut exact = ExactProfiles::default();
        walk_of(&mut exact, &lane.id).fills = vec![WalkedFill::new(at)];
        if holds {
            walk_of(&mut exact, &lane.id).feature_children = vec![(9, vec![6])];
        }
        let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
        objects.witnessed.exact_profiles = &exact;
        let context = cadmpeg_core::decode::test_support::service_decode_context();
        let histories = &native.feature_histories;
        let datums = crate::resolved_features::datums::Datums::default();
        let mut read = crate::design_read::DesignRead {
            nodes: crate::node_read::read(
                histories,
                &datums,
                &native.feature_input_lanes,
                &crate::resolved_features::stream_votes::StreamVotes::default(),
            )
            .unwrap(),
            parameters: crate::history::parameters::project_parameters(&context, histories)
                .unwrap(),
            ..Default::default()
        };
        // The scalar gives the value of the dimension of the sketch.
        let mut parameters = read.parameters.iter_mut();
        let lean = parameters.find(|parameter| parameter.name == "Lean");
        lean.unwrap().native_ref = Some("scalar".to_owned());
        let (timeline, _, _) = typed_timeline_with_read(&ir, &native, None, objects, &read);
        let Operation::Pattern(pattern) =
            &timeline_feature(&timeline, "Fill1").definition.operation
        else {
            panic!("a pattern")
        };
        let names = pattern.native_options.keys().map(ToString::to_string);
        let sizes = names.filter(|name| name != "sldprt:instance_offsets_m");
        sizes.collect::<Vec<_>>()
    };
    assert_eq!(names(true), ["sldprt:D2"]);
    assert_eq!(names(false), ["sldprt:D2", "sldprt:Lean"]);
}
