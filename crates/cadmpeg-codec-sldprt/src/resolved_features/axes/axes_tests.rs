//! Tests for the `axes` module.

use super::super::CLASS_MARKER;
use super::{common_generated_surface_axis, enrich_history_revolution_inputs};
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName};
use crate::test_support::carchive::walk_of;
use crate::test_support::history::bare_lane;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use std::collections::BTreeMap;

fn enrich_history_revolution_inputs_test(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    enrich_history_revolution_inputs(
        histories,
        lanes,
        None,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    )
}

fn length(index: usize) -> f64 {
    const PRIMES: [u32; 16] = [
        11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71,
    ];
    f64::from(PRIMES[index]) / 7000.0
}

fn mm(index: usize) -> f64 {
    length(index) * 1000.0
}

fn write_values(payload: &mut [u8], frame: usize, values: &[f64]) {
    for (index, value) in values.iter().enumerate() {
        let offset = frame + index * 8;
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
}

fn write_handles(payload: &mut [u8], at: usize, count: usize) {
    for marker in payload[at..at + 4 * count].chunks_exact_mut(4) {
        marker.copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
}

#[test]
fn generated_revolution_axis_requires_multiple_coaxial_surfaces() {
    let cylinder = |id: &str, origin: Point3| {
        Surface::new(
            SurfaceId::mint(format!("test:model:entity#{id}")).expect("identity grammar"),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    origin,
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                    5.0,
                )
                .unwrap(),
            )),
        )
    };
    let first = cylinder("first", Point3::new(0.0, 0.0, 0.0));
    let second = cylinder("second", Point3::new(10.0, 0.0, 0.0));

    assert_eq!(
        common_generated_surface_axis(std::slice::from_ref(&first)),
        None
    );
    assert_eq!(
        common_generated_surface_axis(&[first.clone(), second]),
        Some(AxisValue {
            origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            direction: UnitVector3::X_AXIS,
        })
    );
    assert_eq!(
        common_generated_surface_axis(&[first, cylinder("offset", Point3::new(0.0, 1.0, 0.0)),]),
        None
    );
}

#[test]
fn revolution_consumes_the_preceding_profile_object() {
    let feature = |id: &str, source: &str, class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("test feature source id")),
        ordinal: 0,
        name: id.to_string(),
        kind: String::new(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::default(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    let mut histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature("profile", "23", "moProfileFeature_c"),
            feature("revolution", "28", "moRevolution_c"),
            feature("cut-profile", "29", "moProfileFeature_c"),
            feature("cut", "30", "moRevCut_c"),
        ],
    }];
    let lane = FeatureInputLane {
        native_payload: vec![0; 256].into(),
        names: vec![
            FeatureInputName {
                id: "profile-name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 100,
                object_id: ObjectId::from_value(23),
                value: "profile".into(),
            },
            FeatureInputName {
                id: "revolution-name".into(),
                parent: "lane".into(),
                ordinal: 1,
                offset: 200,
                object_id: ObjectId::from_value(28),
                value: "revolution".into(),
            },
            FeatureInputName {
                id: "cut-profile-name".into(),
                parent: "lane".into(),
                ordinal: 2,
                offset: 220,
                object_id: ObjectId::from_value(29),
                value: "cut-profile".into(),
            },
            FeatureInputName {
                id: "cut-name".into(),
                parent: "lane".into(),
                ordinal: 3,
                offset: 240,
                object_id: ObjectId::from_value(30),
                value: "cut".into(),
            },
        ],
        ..bare_lane("lane")
    };

    enrich_history_revolution_inputs_test(&mut histories, std::slice::from_ref(&lane));

    assert_eq!(
        histories[0].features[1].properties.get("Profile"),
        Some(&"23".into())
    );
    assert_eq!(
        histories[0].features[3].properties.get("Profile"),
        Some(&"29".into())
    );

    for feature in &mut histories[0].features {
        feature.source_id = None;
        feature.properties.clear();
    }
    enrich_history_revolution_inputs_test(&mut histories, &[lane]);
    assert_eq!(
        histories[0].features[1].properties.get("Profile"),
        Some(&"23".into())
    );
    assert_eq!(
        histories[0].features[3].properties.get("Profile"),
        Some(&"29".into())
    );
}

fn revolution_with_tail_records(
    records: &[(usize, [f64; 3], [f64; 3])],
) -> ([FeatureHistory; 1], FeatureInputLane) {
    let mut payload = vec![0; 640];
    for &(handles, point, direction) in records {
        write_handles(&mut payload, handles, 2);
        let tail = handles + 8 + 24;
        let values = std::iter::once(length(8))
            .chain(point)
            .chain(direction)
            .collect::<Vec<_>>();
        write_values(&mut payload, tail, &values);
        payload[tail + 57..tail + 61].copy_from_slice(CLASS_MARKER);
    }
    revolution_with_payload(payload)
}

fn revolution_with_payload(payload: Vec<u8>) -> ([FeatureHistory; 1], FeatureInputLane) {
    let feature = |id: &str, source: &str, class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("test feature source id")),
        ordinal: 0,
        name: id.to_string(),
        kind: String::new(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::default(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    let histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature("profile", "23", "moProfileFeature_c"),
            feature("revolution", "28", "moRevolution_c"),
        ],
    }];
    let name = |id: &str, ordinal, offset, source| FeatureInputName {
        id: format!("{id}-name"),
        parent: "lane".into(),
        ordinal,
        offset,
        object_id: ObjectId::from_value(source),
        value: id.into(),
    };
    let lane = FeatureInputLane {
        native_payload: payload.into(),
        names: vec![name("profile", 0, 100, 23), name("revolution", 1, 200, 28)],
        ..bare_lane("lane")
    };
    (histories, lane)
}

#[test]
fn revolution_takes_the_axis_from_the_tail_of_an_unread_line_reference_record() {
    let (mut histories, lane) =
        revolution_with_tail_records(&[(300, [0.0, length(9), 0.0], [0.0, 0.0, -1.0])]);

    let notes = enrich_history_revolution_inputs_test(&mut histories, &[lane]);

    let revolution = &histories[0].features[1];
    assert_eq!(
        revolution.properties.get("AxisOrigin"),
        Some(&format!("0mm,{}mm,0mm", mm(9)))
    );
    assert_eq!(
        revolution.properties.get("AxisDirection"),
        Some(&"0,0,-1".into())
    );
    let [note] = notes.as_slice() else {
        panic!("one note: {notes:?}");
    };
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::FeatureRevolveAxisRecordPrefixUnread.kind()
    );
    assert!(note
        .message
        .starts_with("1 revolution(s) take their axis from the tail"));
    assert!(note.message.ends_with("DI-86): revolution."));
}

#[test]
fn unread_line_reference_records_with_different_tails_give_no_axis() {
    let (mut histories, lane) = revolution_with_tail_records(&[
        (300, [0.0, length(9), 0.0], [0.0, 0.0, -1.0]),
        (420, [0.0, length(9), 0.0], [0.0, 1.0, 0.0]),
    ]);

    let notes = enrich_history_revolution_inputs_test(&mut histories, &[lane]);

    let revolution = &histories[0].features[1];
    assert_eq!(revolution.properties.get("AxisOrigin"), None);
    assert_eq!(revolution.properties.get("AxisDirection"), None);
    let [note] = notes.as_slice() else {
        panic!("one note: {notes:?}");
    };
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::FeatureRevolveAxisRecordPrefixUnread.kind()
    );
    assert!(note
        .message
        .starts_with("1 revolution(s) hold `moLineRef_w` records"));
    assert!(note.message.ends_with("DI-86): revolution."));
}

#[test]
fn two_lanes_whose_axes_differ_in_the_last_digit_state_one_axis() {
    let lane = |y| revolution_with_tail_records(&[(300, [0.0, y, 0.0], [0.0, 0.0, -1.0])]);
    let (histories, first) = lane(length(9));
    let (_, second) = lane(length(9) * (1.0 + 4.0 * f64::EPSILON));
    assert_ne!(first.native_payload, second.native_payload);
    let revolutions = super::revolution_inputs(
        &histories,
        &[first, second],
        None,
        &crate::resolved_features::stream_votes::StreamVotes::default(),
    );
    assert!(revolutions.inputs["revolution"].axis.is_some());
}

#[test]
fn the_stream_of_the_active_configuration_states_the_axis() {
    let lane = |slot: u32, y| {
        let (histories, mut lane) =
            revolution_with_tail_records(&[(300, [0.0, y, 0.0], [0.0, 0.0, -1.0])]);
        lane.id = format!("lane#{slot}");
        lane.configuration = Some(slot.to_string());
        (histories, lane)
    };
    let (histories, first) = lane(0, length(9));
    let (_, second) = lane(1, length(8));
    let votes = crate::resolved_features::stream_votes::StreamVotes::new(Some(1));
    let origin = |lanes: &[_]| {
        let revolutions = super::revolution_inputs(&histories, lanes, None, &votes);
        let axis = revolutions.inputs["revolution"].axis.as_ref();
        axis.map(|axis| axis.origin)
    };
    let stated = origin(std::slice::from_ref(&second));
    assert!(stated.is_some());
    assert_eq!(origin(&[first, second]), stated);
}

#[test]
fn the_first_of_several_walked_lines_is_the_axis() {
    let (mut histories, mut lane) = revolution_with_tail_records(&[
        (300, [0.0, length(9), 0.0], [0.0, 0.0, -1.0]),
        (420, [0.0, length(9), 0.0], [0.0, 1.0, 0.0]),
    ]);
    let line = |at, held| crate::carchive::reader::WalkedLine {
        at,
        sketch: 23,
        slot: 0,
        held: crate::axis_tail::AxisTail::of(held),
    };
    let first = [0.01, 0.0, length(9), 0.0, 0.0, 0.0, -1.0];
    let other = [0.01, 0.0, length(9), 0.0, 0.0, 1.0, 0.0];
    for (second, several) in [(first, false), (other, true)] {
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        walk_of(&mut exact, "lane").lines = vec![line(300, first), line(420, second)];
        let lanes = std::slice::from_ref(&lane);
        let mut revolutions = super::revolution_inputs(
            &histories,
            lanes,
            None,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        revolutions.add_walked_axes(
            &histories,
            lanes,
            &exact,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        let input = &revolutions.inputs["revolution"];
        assert_eq!(input.first_of_several, several);
        let axis = input.axis.as_ref().expect("the first line");
        assert_eq!(Vector3::from(axis.direction), Vector3::new(0.0, 0.0, -1.0));
    }

    // The object of another feature stands between the lines, in that of the revolution.
    let mut inner = histories[0].features[0].clone();
    inner.id = "inner".into();
    inner.name = "inner".into();
    inner.source_id = Some(FeatureSource::try_from("30").unwrap());
    histories[0].features.push(inner);
    let mut name = lane.names[1].clone();
    name.id = "inner-name".into();
    name.value = "inner".into();
    (name.ordinal, name.offset, name.object_id) = (2, 350, ObjectId::from_value(30));
    lane.names.push(name);
    let nested = crate::carchive::reader::NestedFeature {
        parent: 28,
        at: 340,
        end: 360,
        headed: false,
    };
    for (second, several) in [(first, false), (other, true)] {
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        walk_of(&mut exact, "lane").nested_features = vec![nested];
        walk_of(&mut exact, "lane").lines = vec![line(300, first), line(420, second)];
        walk_of(&mut exact, "lane").surface_turns = vec![(430, 1)];
        let lanes = std::slice::from_ref(&lane);
        let mut revolutions = super::revolution_inputs(
            &histories,
            lanes,
            None,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        revolutions.add_walked_axes(
            &histories,
            lanes,
            &exact,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        let input = &revolutions.inputs["revolution"];
        assert_eq!(input.first_of_several, several);
        let reversed = crate::resolved_features::turn_sense::TurnSense::Reversed;
        assert_eq!(input.sense, Some(reversed));
    }
}

#[test]
fn the_data_of_a_revolved_surface_state_its_turn_sense() {
    use crate::resolved_features::turn_sense::TurnSense;
    let held = crate::axis_tail::AxisTail::of([0.01, 0.0, length(9), 0.0, 0.0, 0.0, -1.0]);
    let (mut histories, lane) =
        revolution_with_tail_records(&[(300, [0.0, length(9), 0.0], [0.0, 0.0, -1.0])]);
    let revolution = histories[0].features.iter_mut();
    let mut revolution = revolution.filter(|feature| feature.id == "revolution");
    revolution.next().unwrap().input_class = Some("moRevolvRefSurf_c".to_owned());
    for (turns, sense) in [
        (vec![(280, 0)], Some(TurnSense::Stored)),
        (vec![(280, 1)], Some(TurnSense::Reversed)),
        (vec![], None),
        (vec![(280, 0), (290, 1)], None),
    ] {
        let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
        walk_of(&mut exact, "lane").lines = vec![crate::carchive::reader::WalkedLine {
            at: 300,
            sketch: 23,
            slot: 0,
            held,
        }];
        walk_of(&mut exact, "lane").surface_turns = turns;
        let lanes = std::slice::from_ref(&lane);
        let mut revolutions = super::revolution_inputs(
            &histories,
            lanes,
            None,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        revolutions.add_walked_axes(
            &histories,
            lanes,
            &exact,
            &crate::resolved_features::stream_votes::StreamVotes::default(),
        );
        let input = &revolutions.inputs["revolution"];
        assert_eq!(input.sense, sense);
        let turned = input.turned_axis().expect("the axis").direction;
        let z = if sense == Some(TurnSense::Reversed) {
            1.0
        } else {
            -1.0
        };
        assert_eq!(Vector3::from(turned), Vector3::new(0.0, 0.0, z));
    }
}

#[test]
fn inherited_revolution_axis_keeps_its_turn_sense() {
    use super::{RevolutionInput, TurnSense};
    let axis = AxisValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        direction: UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
    };
    for sense in [None, Some(TurnSense::Stored), Some(TurnSense::Reversed)] {
        let base = RevolutionInput {
            profile: Some(8),
            axis: Some(axis.clone()),
            sense,
            ..Default::default()
        };
        let mut own = RevolutionInput::default();
        own.inherit(&base);
        assert_eq!(own.profile, Some(8));
        assert_eq!(own.sense, sense);
        assert_eq!(own.turned_axis(), base.turned_axis());
        let mut explicit = RevolutionInput {
            profile: Some(9),
            axis: Some(axis.clone()),
            sense: Some(TurnSense::Stored),
            ..Default::default()
        };
        explicit.inherit(&base);
        assert_eq!(explicit.profile, Some(9));
        assert_eq!(explicit.sense, Some(TurnSense::Stored));
        assert_eq!(explicit.turned_axis(), Some(axis.clone()));
    }
}

#[test]
fn a_temporary_axis_after_the_first_names_its_class_by_a_token() {
    use crate::test_support::history::authored_temporary_axis;

    const TOKEN: [u8; 2] = [0x09, 0x80];
    let declared = authored_temporary_axis([0.01, 0.02, 0.03], [0.0, 0.0, 1.0], true);
    let mut payload = declared.clone();
    let object = payload.len();
    payload.extend(TOKEN);
    let second = authored_temporary_axis([0.04, 0.05, 0.06], [1.0, 0.0, 0.0], true);
    payload.extend_from_slice(&second[21..]);
    let end = payload.len();
    assert_eq!(
        super::temporary_axis_reference(&payload, object, end),
        Some(AxisValue {
            origin: FinitePoint3::new(Point3::new(40.0, 50.0, 60.0)).unwrap(),
            direction: UnitVector3::X_AXIS
        })
    );
    payload[..21].fill(0);
    assert_eq!(super::temporary_axis_reference(&payload, object, end), None);
}

#[test]
fn a_point_far_along_a_principal_axis_lies_on_it_by_its_angle() {
    use crate::test_support::sketch_records::framed_line_sketch;

    let points = [[0.0, 0.0], [10.0, 2.0e-9], [10.0, 1.0]];
    let (payload, point_offsets, line_offsets) =
        framed_line_sketch(&points, &[(0, 1, 4), (1, 2, 4), (2, 0, 4)]);
    let mut markers = Vec::new();
    for (index, (offset, point)) in point_offsets.iter().zip(points).enumerate() {
        let mut marker = crate::records::SketchInputEntity::new(
            format!("point-{index}"),
            "lane",
            0,
            *offset,
            crate::records::SketchInputKind::Point,
        );
        marker.feature_ref = Some("profile".into());
        marker.coordinates_m = cadmpeg_ir::scalar::FiniteVector::new(point);
        markers.push(marker.with_test_identity(u32::try_from(index).ok(), None));
    }
    for offset in line_offsets {
        let mut marker = crate::records::SketchInputEntity::new(
            format!("line-{offset}"),
            "lane",
            0,
            offset,
            crate::records::SketchInputKind::LineOrCircle,
        );
        marker.feature_ref = Some("profile".into());
        markers.push(marker);
    }
    let lane = FeatureInputLane {
        native_payload: payload.into(),
        sketch_entities: markers,
        ..bare_lane("lane")
    };
    let lists =
        crate::resolved_features::sketch_lists::SketchRecordLists::new(&lane.native_payload);
    let rosters = super::CoordinateRosters::new(lane.sketch_entities.iter().collect(), &lists);
    assert_eq!(
        super::profile_roster_principal_axis_endpoints(&lane, "profile", &rosters),
        Some([[0.0, 0.0], [1.0, 0.0]])
    );
}
