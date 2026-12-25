use super::*;
use crate::layout::sketch_record_head as head;
use crate::resolved_features::sweeps::tests::sketch;

const EPS_TEST: f64 = 1.0e-12;

#[test]
fn planar_path_orders_the_lines_and_arc_by_their_endpoints() {
    let lane = sketch(false);
    let read = planar(&lane, "source", None).unwrap();
    assert!(!read.orientation_assumed);
    let curves = &read.curves;
    assert_eq!(curves.len(), 3);
    assert_eq!(curves[0].start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(curves[2].end, Point3::new(18.0, 22.0, 0.0));
    assert!(
        matches!(curves[1].geometry.definition(), SketchGeometryDefinition::Arc { radius, .. } if (radius.get() - 6.0).abs() < EPS_TEST)
    );
    assert!(curves[0].end.vector_from(curves[1].start).norm() <= PATH_JOIN_TOLERANCE_MM);
    assert!(curves[1].end.vector_from(curves[2].start).norm() <= PATH_JOIN_TOLERANCE_MM);
}

#[test]
fn spatial_path_uses_the_same_framed_point_roster() {
    let lane = sketch(true);
    let read = spatial(&lane, "source").unwrap();
    assert!(!read.orientation_assumed);
    let curves = &read.curves;
    assert_eq!(curves.len(), 2);
    assert_eq!(curves[0].start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(curves[1].end, Point3::new(12.0, 14.0, 9.0));
    assert_eq!(curves[0].end, curves[1].start);
}

#[test]
fn a_curve_with_an_out_of_range_endpoint_retains_native_geometry() {
    let mut lane = sketch(true);
    let offset = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    lane.native_payload[offset + 64..offset + 66].copy_from_slice(&100u16.to_le_bytes());
    assert!(spatial(&lane, "source").is_none());
}

#[test]
fn a_disconnected_path_is_retained() {
    let mut lane = sketch(false);
    lane.sketch_entities.remove(2);
    assert!(planar(&lane, "source", None).is_none());
}

#[test]
fn spatial_coordinate_mask_keeps_its_low_state_bit() {
    use crate::resolved_features::sketch_lists::{ListedRecord, SketchRecordLists};
    let mut lane = sketch(true);
    let lists = SketchRecordLists::new(&lane.native_payload);
    let offset = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        panic!("curve")
    };
    let point = sketch.point(2).unwrap();
    lane.native_payload[point + 64..point + 66].copy_from_slice(&0x0fu16.to_le_bytes());
    let curves = spatial(&lane, "source").unwrap().curves;
    assert_eq!(curves[1].end, Point3::new(12.0, 14.0, 9.0));
}

fn unframed_spatial() -> crate::records::FeatureInputLane {
    let mut lane = sketch(true);
    crate::resolved_features::sweeps::tests::unframe(&mut lane);
    lane
}

#[test]
fn unframed_spatial_lines_use_one_based_primary_point_positions() {
    let mut lane = unframed_spatial();
    let curves = spatial(&lane, "source").unwrap().curves;
    assert_eq!(curves.len(), 2);
    assert_eq!(curves[0].start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(curves[1].end, Point3::new(12.0, 14.0, 9.0));
    let offset = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    lane.native_payload[offset + 64..offset + 66].fill(0);
    assert!(spatial(&lane, "source").is_none());
}

#[test]
fn an_earlier_framed_sketch_keeps_its_point_roster() {
    use crate::records::{SketchInputEntity, SketchInputKind};
    let mut lane = sketch(false);
    let lists = SketchRecordLists::new(&lane.native_payload);
    let offset = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        panic!("curve")
    };
    let first_point = sketch.point(0).unwrap();
    let mut marker = SketchInputEntity::new(
        "earlier-point",
        "lane#1",
        0,
        u64::try_from(first_point).unwrap(),
        SketchInputKind::Point,
    );
    marker.feature_ref = Some("other".into());
    lane.sketch_entities.push(marker);
    for marker in &mut lane.sketch_entities {
        marker.feature_ref = Some("other".into());
    }
    let shift = lane.native_payload.len();
    let source = unframed_spatial();
    let mut payload = lane.native_payload.to_vec();
    payload.extend_from_slice(&source.native_payload);
    lane.native_payload = payload.into();
    for marker in source.sketch_entities {
        let offset = marker.offset() + u64::try_from(shift).unwrap();
        let mut projected = SketchInputEntity::new(
            format!("source#{offset}"),
            "lane#1",
            0,
            offset,
            marker.kind(),
        );
        projected.feature_ref = Some("source".into());
        lane.sketch_entities.push(projected);
    }
    let curves = spatial(&lane, "source").unwrap().curves;
    assert_eq!(curves.len(), 2);
    assert_eq!(curves[0].start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(curves[1].end, Point3::new(12.0, 14.0, 9.0));
}

#[test]
fn an_unreadable_primary_point_keeps_its_roster_position() {
    let mut lane = unframed_spatial();
    lane.sketch_entities.remove(0);
    let point = usize::try_from(lane.sketch_entities[1].offset()).unwrap();
    lane.native_payload[point + 64..point + 66].copy_from_slice(&0x0fu16.to_le_bytes());
    assert_eq!(
        spatial(&lane, "source").unwrap().curves[0].start,
        Point3::new(0.0, 0.0, 0.0)
    );
    lane.native_payload[point + 66..point + 74].copy_from_slice(&f64::NAN.to_le_bytes());
    assert!(spatial(&lane, "source").is_none());
}

fn point_markers(lane: &mut crate::records::FeatureInputLane, owner: &str) -> usize {
    use crate::records::{SketchInputEntity, SketchInputKind};
    let lists = SketchRecordLists::new(&lane.native_payload);
    let offset = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(offset) else {
        panic!("curve")
    };
    let points = (0..5)
        .map(|index| sketch.point(index).unwrap())
        .collect::<Vec<_>>();
    for point in &points {
        let mut marker = SketchInputEntity::new(
            format!("marker#{point}"),
            "lane#1",
            9,
            u64::try_from(*point).unwrap(),
            SketchInputKind::Point,
        );
        marker.feature_ref = Some(owner.into());
        lane.sketch_entities.push(marker);
    }
    points.len()
}

#[test]
fn selected_point_records_are_no_path_members() {
    let mut lane = sketch(false);
    let points = point_markers(&mut lane, "source");
    assert_eq!(points, 5);
    let first = usize::try_from(lane.sketch_entities[3].offset()).unwrap();
    assert!(selected_curve(&lane.native_payload, first));
    let curves = planar(&lane, "source", None).unwrap().curves;
    assert_eq!(curves.len(), 3);
    assert_eq!(curves[0].start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(curves[2].end, Point3::new(18.0, 22.0, 0.0));
}

#[test]
fn selected_point_records_of_another_feature_leave_the_path_unchanged() {
    let mut lane = sketch(false);
    point_markers(&mut lane, "other");
    assert_eq!(planar(&lane, "source", None).unwrap().curves.len(), 3);
}

#[test]
fn a_missing_curve_still_breaks_a_path_that_lists_its_points() {
    let mut lane = sketch(false);
    point_markers(&mut lane, "source");
    lane.sketch_entities.remove(2);
    assert!(planar(&lane, "source", None).is_none());
}

#[test]
fn an_unadmitted_selected_marker_retains_the_path() {
    let mut lane = sketch(false);
    assert!(planar(&lane, "source", None).is_some());
    let mut record = Vec::new();
    crate::test_support::sketch_records::sketch_record_head(&mut record);
    record.extend_from_slice(&[0; 40]);
    append_selected_record(&mut lane, &record);
    let offset = usize::try_from(lane.sketch_entities.last().unwrap().offset()).unwrap();
    assert!(selected_curve(&lane.native_payload, offset));
    assert!(SketchRecordLists::new(&lane.native_payload)
        .record(offset)
        .is_none());
    assert!(planar(&lane, "source", None).is_none());
}

fn append_selected_record(lane: &mut crate::records::FeatureInputLane, record: &[u8]) {
    use crate::records::{SketchInputEntity, SketchInputKind};
    let mut bytes = lane.native_payload.to_vec();
    let offset = bytes.len();
    bytes.extend_from_slice(record);
    lane.native_payload = bytes.into();
    let mut marker = SketchInputEntity::new(
        format!("marker#{offset}"),
        "lane#1",
        9,
        u64::try_from(offset).unwrap(),
        SketchInputKind::LineOrCircle,
    );
    marker.feature_ref = Some("source".into());
    lane.sketch_entities.push(marker);
}

#[test]
fn a_selected_spatial_curve_in_a_later_list_retains_the_path() {
    let mut lane = sketch(true);
    assert_eq!(
        spatial(&lane, "source").map(|read| read.curves.len()),
        Some(2)
    );
    let first = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    let second = usize::try_from(lane.sketch_entities[1].offset()).unwrap();
    let line = lane.native_payload[first..second].to_vec();
    // A record that is neither a curve nor external ends the first curve list.
    let mut separator = Vec::new();
    crate::test_support::sketch_records::sketch_record_head(&mut separator);
    separator.extend_from_slice(&[0; 40]);
    let mut bytes = lane.native_payload.to_vec();
    bytes.extend_from_slice(&separator);
    lane.native_payload = bytes.into();
    append_selected_record(&mut lane, &line);
    let lists = SketchRecordLists::new(&lane.native_payload);
    let offset = usize::try_from(lane.sketch_entities.last().unwrap().offset()).unwrap();
    assert!(matches!(
        lists.record(offset),
        Some(ListedRecord::Curve { later: true, .. })
    ));
    assert!(spatial(&lane, "source").is_none());
}

#[test]
fn a_selected_unlisted_spatial_record_retains_the_path() {
    let mut lane = sketch(true);
    let mut record = Vec::new();
    crate::test_support::sketch_records::sketch_record_head(&mut record);
    record.extend_from_slice(&[0; 40]);
    // A selector other than the point selector `4` leaves a selected record unread.
    record[head::SELECTOR..head::SELECTOR + 2].copy_from_slice(&2u16.to_le_bytes());
    append_selected_record(&mut lane, &record);
    let offset = usize::try_from(lane.sketch_entities.last().unwrap().offset()).unwrap();
    assert!(SketchRecordLists::new(&lane.native_payload)
        .record(offset)
        .is_none());
    assert!(spatial(&lane, "source").is_none());
}

fn line(start: [f64; 2], end: [f64; 2]) -> SketchGeometry {
    use cadmpeg_ir::units::FinitePoint2;
    let point = |[u, v]: [f64; 2]| FinitePoint2::new(Point2::new(u, v)).unwrap();
    SketchGeometry::from_parts(SketchGeometryDefinition::Line {
        start: point(start),
        end: point(end),
    })
    .unwrap()
}

fn arc(center: [f64; 2], radius: f64, start: f64, end: f64) -> SketchGeometry {
    use cadmpeg_ir::scalar::{Angle, PositiveLength};
    use cadmpeg_ir::units::FinitePoint2;
    SketchGeometry::from_parts(SketchGeometryDefinition::Arc {
        center: FinitePoint2::new(Point2::new(center[0], center[1])).unwrap(),
        radius: PositiveLength::new(radius).unwrap(),
        start_angle: Angle::new(start).unwrap(),
        end_angle: Angle::new(end).unwrap(),
    })
    .unwrap()
}

#[test]
fn two_readings_that_differ_in_the_last_digits_are_one_curve() {
    assert!(same_curve(
        &line([0.0, 0.0], [30.0, 0.0]),
        &line([0.0, 0.0], [30.0 + 5.0e-15, 0.0])
    ));
    assert!(same_curve(
        &arc([30.0, 10.0], 10.0, -std::f64::consts::FRAC_PI_2, 0.0),
        &arc(
            [30.0, 10.000_000_000_000_005],
            10.000_000_000_000_005,
            -std::f64::consts::FRAC_PI_2,
            -4.4e-16
        )
    ));
}

#[test]
fn a_curve_that_moves_by_more_than_the_tolerance_is_another_curve() {
    assert!(!same_curve(
        &line([0.0, 0.0], [30.0, 0.0]),
        &line([0.0, 0.0], [30.001, 0.0])
    ));
    assert!(!same_curve(
        &line([0.0, 0.0], [30.0, 0.0]),
        &line([30.0, 0.0], [0.0, 0.0])
    ));
    let quarter = arc([0.0, 0.0], 10.0, 0.0, std::f64::consts::FRAC_PI_2);
    assert!(!same_curve(
        &quarter,
        &arc([0.0, 0.0], 10.0, 0.0, std::f64::consts::FRAC_PI_2 + 1.0e-3)
    ));
    assert!(!same_curve(
        &quarter,
        &arc([0.0, 0.0], 10.001, 0.0, std::f64::consts::FRAC_PI_2)
    ));
    assert!(!same_curve(&quarter, &line([0.0, 0.0], [10.0, 0.0])));
    let round = full_circle([0.0, 0.0], 10.0);
    assert!(same_curve(&round, &round));
    assert!(!same_curve(&round, &full_circle([0.0, 0.0], 10.001)));
    assert!(!same_curve(&round, &quarter));
}

fn full_circle(center: [f64; 2], radius: f64) -> SketchGeometry {
    use cadmpeg_ir::scalar::{Length, PositiveLength};
    SketchGeometry::try_from(SketchGeometryDefinition::Circle {
        center: Point2::new(center[0], center[1]),
        radius: Length::from(PositiveLength::new(radius).unwrap()),
    })
    .unwrap()
}

#[test]
fn an_unadmitted_first_or_last_curve_retains_the_planar_path() {
    for index in [0, 1] {
        let mut lane = sketch(false);
        lane.sketch_entities.remove(index);
        assert!(planar(&lane, "source", None).is_none());
    }
}

#[test]
fn a_selected_planar_curve_in_a_later_list_is_no_path_member() {
    let mut lane = sketch(false);
    let first = usize::try_from(lane.sketch_entities[0].offset()).unwrap();
    let second = usize::try_from(lane.sketch_entities[1].offset()).unwrap();
    let line = lane.native_payload[first..second].to_vec();
    let mut bytes = lane.native_payload.to_vec();
    crate::test_support::sketch_records::sketch_record_head(&mut bytes);
    bytes.extend_from_slice(&[0; 40]);
    lane.native_payload = bytes.into();
    append_selected_record(&mut lane, &line);
    let offset = usize::try_from(lane.sketch_entities.last().unwrap().offset()).unwrap();
    assert!(matches!(
        SketchRecordLists::new(&lane.native_payload).record(offset),
        Some(ListedRecord::Curve { later: true, .. })
    ));
    let curves = planar(&lane, "source", None).unwrap().curves;
    assert_eq!(curves.len(), 3);
    assert_eq!(curves[0].start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(curves[2].end, Point3::new(18.0, 22.0, 0.0));
}

#[test]
fn a_selector_bit_0_record_is_not_a_path_member() {
    let mut lane = sketch(false);
    let mut record = Vec::new();
    crate::test_support::sketch_records::sketch_record_head(&mut record);
    record.extend_from_slice(&[0; 40]);
    record[head::SELECTOR..head::SELECTOR + 2].copy_from_slice(&5u16.to_le_bytes());
    append_selected_record(&mut lane, &record);
    let offset = usize::try_from(lane.sketch_entities.last().unwrap().offset()).unwrap();
    assert!(!selected_curve(&lane.native_payload, offset));
    let read = planar(&lane, "source", None).unwrap();
    assert!(!read.orientation_assumed);
    assert_eq!(read.curves.len(), 3);
    assert_eq!(read.curves[0].start, Point3::new(0.0, 0.0, 0.0));
}

#[test]
fn a_reversed_arc_is_ordered_by_shared_endpoints() {
    let mut lane = sketch(false);
    let offset = usize::try_from(lane.sketch_entities[2].offset()).unwrap();
    // Clockwise sense between the same point records is the other arc, so the
    // canonical endpoints no longer continue one directed chain. Swapping the
    // point indices as well rebuilds the original arc.
    lane.native_payload[offset + 80..offset + 84].copy_from_slice(&(-1i32).to_le_bytes());
    let read = planar(&lane, "source", None).unwrap();
    assert!(read.orientation_assumed);
    assert_eq!(read.curves.len(), 3);
    assert_eq!(read.curves[0].start, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(read.curves[2].end, Point3::new(18.0, 22.0, 0.0));
}

#[test]
fn one_full_circle_is_a_path_with_an_assumed_orientation() {
    let mut lane = sketch(false);
    for index in [0, 1] {
        let offset = usize::try_from(lane.sketch_entities[index].offset()).unwrap();
        lane.native_payload[offset + head::SELECTOR..offset + head::SELECTOR + 2]
            .copy_from_slice(&12u16.to_le_bytes());
    }
    let arc = usize::try_from(lane.sketch_entities[2].offset()).unwrap();
    lane.native_payload[arc + 66..arc + 68].copy_from_slice(&2u16.to_le_bytes());
    let read = planar(&lane, "source", None).unwrap();
    assert!(read.orientation_assumed);
    assert_eq!(read.curves.len(), 1);
    assert!(matches!(
        read.curves[0].geometry.definition(),
        SketchGeometryDefinition::Circle { .. }
    ));
}

fn placed(offset: usize, start: [f64; 2], end: [f64; 2]) -> Curve<SketchGeometry> {
    Curve {
        offset,
        native: format!("curve-{offset}"),
        geometry: line(start, end),
        start: Point3::new(start[0], start[1], 0.0),
        end: Point3::new(end[0], end[1], 0.0),
        assumed: None,
    }
}

#[test]
fn a_closed_chain_starts_at_the_earliest_record() {
    let (curves, assumed) = ordered(vec![
        placed(30, [0.0, 1.0], [0.0, 0.0]),
        placed(10, [0.0, 0.0], [1.0, 0.0]),
        placed(20, [1.0, 0.0], [0.0, 1.0]),
    ])
    .unwrap();
    assert!(assumed);
    assert_eq!(
        curves.iter().map(|curve| curve.offset).collect::<Vec<_>>(),
        vec![10, 20, 30]
    );
}

#[test]
fn a_path_that_meets_itself_has_no_order() {
    // Each line starts where the line before it ends.
    let run = |points: &[[f64; 2]]| {
        ordered(
            points
                .windows(2)
                .enumerate()
                .map(|(offset, ends)| placed(offset, ends[0], ends[1]))
                .collect(),
        )
    };
    let [a, b, c, d] = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 1.0]];
    assert!(run(&[a, b, c, d]).is_some());
    assert!(run(&[a, b, c, b]).is_none());
    assert!(run(&[a, b, c, d, b]).is_none());
}

#[test]
fn a_branch_is_not_a_path() {
    assert!(ordered(vec![
        placed(1, [0.0, 0.0], [1.0, 0.0]),
        placed(2, [1.0, 0.0], [2.0, 0.0]),
        placed(3, [1.0, 0.0], [1.0, 1.0]),
    ])
    .is_none());
}
