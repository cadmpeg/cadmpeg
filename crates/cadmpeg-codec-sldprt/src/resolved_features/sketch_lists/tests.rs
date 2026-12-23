use super::*;
use crate::test_support::sketch_records::{
    sgsketch_header, shorter_arc_record, shorter_line_record, shorter_point_record,
    shorter_record_head, ShorterHead,
};
use std::f64::consts::{FRAC_PI_2, PI};

/// Agreement of computed lengths and angles.
const EPS_TEST: f64 = 1.0e-12;

/// The 64-byte head of a record (`docs/formats/sldprt.md`, "Sketch objects").
fn head(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0xff, 0xff, 0x1f, 0x00, 0x03]);
    out.extend_from_slice(&[0xff; 8]);
    out.extend_from_slice(&F32_MINUS_ONE);
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&F32_MINUS_ONE);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&[0; 9]);
    out.extend_from_slice(&1.0f64.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
}

fn point(out: &mut Vec<u8>, u: f64, v: f64) -> usize {
    let at = out.len();
    head(out);
    out.extend_from_slice(&0x1eu16.to_le_bytes());
    out.extend_from_slice(&u.to_le_bytes());
    out.extend_from_slice(&v.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&[0; 6]);
    out.extend_from_slice(&I32_MINUS_TWO);
    out.extend_from_slice(&[0; 36]);
    out.extend_from_slice(&[0; 10]);
    at
}

/// A curve record: endpoint indices, a u32, f64 `-1`, the sense word, and for
/// an arc the centre index and four i32 `-2`.
fn curve(out: &mut Vec<u8>, start: u16, end: u16, sense: i32, center: Option<u16>) -> usize {
    let at = out.len();
    head(out);
    out[at + STATE..at + STATE + 2].copy_from_slice(&1u16.to_le_bytes());
    write_curve_fields(out, start, end, sense, center);
    at
}

fn write_curve_fields(out: &mut Vec<u8>, start: u16, end: u16, sense: i32, center: Option<u16>) {
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&end.to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&F64_MINUS_ONE);
    out.extend_from_slice(&sense.to_le_bytes());
    if let Some(center) = center {
        out.extend_from_slice(&center.to_le_bytes());
        for _ in 0..4 {
            out.extend_from_slice(&I32_MINUS_TWO);
        }
    }
    out.extend_from_slice(&[0; 10]);
}

fn header(out: &mut Vec<u8>, count: u32) {
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
    out.extend_from_slice(&1u32.to_le_bytes());
}

/// Points 0 (the centre), 1 and 2, a line 1-2, an arc 1-2 about 0 and a full
/// circle through 1 about 0.
struct Sample {
    payload: Vec<u8>,
    points: [usize; 3],
    line: usize,
    arc: usize,
    circle: usize,
}

fn sample() -> Sample {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let points = [
        point(&mut payload, 0.0, 0.0),
        point(&mut payload, 0.01, 0.0),
        point(&mut payload, 0.0, 0.01),
    ];
    payload.extend_from_slice(&0u32.to_le_bytes());
    let line = curve(&mut payload, 1, 2, 0, None);
    let arc = curve(&mut payload, 1, 2, 1, Some(0));
    let circle = curve(&mut payload, 1, 1, 1, Some(0));
    Sample {
        payload,
        points,
        line,
        arc,
        circle,
    }
}

/// Metres to millimetres, no other change.
fn millimetres(point: [f64; 2]) -> Option<Point2> {
    scaled(point, 1.0)
}

/// Metres to millimetres with the v axis mirrored.
fn mirrored(point: [f64; 2]) -> Option<Point2> {
    scaled(point, -1.0)
}

/// Metres to millimetres with the v axis scaled by `v_sign`; `None` for a
/// coordinate that does not stay finite.
fn scaled(point: [f64; 2], v_sign: f64) -> Option<Point2> {
    let (u, v) = (point[0] * 1000.0, v_sign * point[1] * 1000.0);
    (u.is_finite() && v.is_finite()).then_some(Point2::new(u, v))
}

/// What [`listed_entity`] reads at `offset` when every point record belongs
/// to the marker's feature object.
fn read(
    payload: &[u8],
    offset: usize,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<Result<ListedEntity, ChordConflict>> {
    let lists = SketchRecordLists::new(payload);
    listed_entity(payload, &lists, offset, &|_| true, project, None)
}

/// The geometry [`listed_entity`] reads at `offset`.
fn listed_geometry(
    payload: &[u8],
    offset: usize,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<SketchGeometry> {
    read(payload, offset, project)?
        .ok()
        .map(|entity| entity.geometry)
}

fn geometry(sample: &Sample, offset: usize) -> Option<SketchGeometry> {
    listed_geometry(&sample.payload, offset, &millimetres)
}

fn expected(definition: SketchGeometryDefinition) -> Option<SketchGeometry> {
    SketchGeometry::try_from(definition).ok()
}

/// Centre, radius and the two angles of an arc.
fn arc_parts(geometry: Option<SketchGeometry>) -> (Point2, f64, f64, f64) {
    let geometry = geometry.expect("arc record did not read");
    let SketchGeometryDefinition::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } = geometry.definition()
    else {
        panic!("arc record did not read as an arc");
    };
    (
        center.get(),
        radius.get(),
        start_angle.get(),
        end_angle.get(),
    )
}

/// A point record is a point, whatever its u32 at +17 (`1` here, a curve
/// code in a marker's roster).
#[test]
fn point_records_supply_points() {
    let sample = sample();
    let at = sample.points[2] + 17;
    assert_eq!(View::u32_le_at(&sample.payload, at), Some(1));
    assert_eq!(
        read(&sample.payload, sample.points[2], &millimetres),
        Some(Ok(ListedEntity {
            geometry: expected(SketchGeometryDefinition::Point {
                position: Point2::new(0.0, 10.0)
            })
            .unwrap(),
            endpoints: None,
            center: None,
            construction: None,
            outside_profile: false,
        }))
    );
}

#[test]
fn a_line_joins_the_point_records_its_indices_select() {
    let sample = sample();
    assert_eq!(
        geometry(&sample, sample.line),
        expected(SketchGeometryDefinition::Line {
            start: Point2::new(10.0, 0.0),
            end: Point2::new(0.0, 10.0),
        })
    );
}

#[test]
fn an_arc_runs_counterclockwise_from_its_first_index() {
    let sample = sample();
    let (center, radius, start_angle, end_angle) = arc_parts(geometry(&sample, sample.arc));
    assert_eq!(center, Point2::new(0.0, 0.0));
    assert!((radius - 10.0).abs() < EPS_TEST);
    assert!(start_angle.abs() < EPS_TEST);
    assert!((end_angle - FRAC_PI_2).abs() < EPS_TEST);
}

#[test]
fn a_mirroring_map_keeps_the_arc_on_its_own_side() {
    let sample = sample();
    let (_, _, start_angle, end_angle) =
        arc_parts(listed_geometry(&sample.payload, sample.arc, &mirrored));
    // The mirrored quarter arc runs from -pi/2 to 0.
    assert!((start_angle + FRAC_PI_2).abs() < EPS_TEST);
    assert!(end_angle.abs() < EPS_TEST);
}

#[test]
fn equal_endpoint_indices_make_a_full_circle() {
    let sample = sample();
    let circle = geometry(&sample, sample.circle).expect("circle record did not read");
    let SketchGeometryDefinition::Circle { center, radius } = circle.definition() else {
        panic!("circle record did not read as a circle");
    };
    assert_eq!(center.get(), Point2::new(0.0, 0.0));
    assert!((radius.get() - 10.0).abs() < EPS_TEST);
}

#[test]
fn a_flagged_sketch_admits_construction_line_circle_and_arc_records() {
    let mut sample = sample();
    let flag = sample.points[0] - SKETCH_HEADER_LEN + size_of::<u32>();
    sample.payload[flag..flag + 2].copy_from_slice(&1u16.to_le_bytes());
    for offset in [sample.line, sample.arc, sample.circle] {
        sample.payload[offset + SELECTOR..offset + SELECTOR + 2]
            .copy_from_slice(&12u16.to_le_bytes());
        sample.payload[offset + STATE..offset + STATE + 2].copy_from_slice(&0u16.to_le_bytes());
        let profile = offset + CURRENT_FIELDS + size_of::<[u16; 2]>();
        sample.payload[profile..profile + size_of::<u32>()].fill(0);
        let read = read(&sample.payload, offset, &millimetres)
            .expect("listed curve")
            .expect("planar construction geometry");
        assert_eq!(read.construction, Some(true));
        assert!(read.outside_profile);
    }
    assert_eq!(
        geometry(&sample, sample.line),
        expected(SketchGeometryDefinition::Line {
            start: Point2::new(10.0, 0.0),
            end: Point2::new(0.0, 10.0),
        })
    );
    let (center, radius, start, end) = arc_parts(geometry(&sample, sample.arc));
    assert_eq!(center, Point2::new(0.0, 0.0));
    assert!((radius - 10.0).abs() < EPS_TEST);
    assert!(start.abs() < EPS_TEST);
    assert!((end - FRAC_PI_2).abs() < EPS_TEST);
    let circle = geometry(&sample, sample.circle).expect("circle");
    let SketchGeometryDefinition::Circle { center, radius } = circle.definition() else {
        panic!("circle geometry");
    };
    assert_eq!(center.get(), Point2::new(0.0, 0.0));
    assert!((radius.get() - 10.0).abs() < EPS_TEST);
}

#[test]
fn a_header_whose_count_covers_a_curve_record_frames_no_sketch() {
    let mut payload = vec![0; 7];
    header(&mut payload, 2);
    let first = point(&mut payload, 0.0, 0.0);
    curve(&mut payload, 0, 0, 0, None);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let line = curve(&mut payload, 0, 1, 0, None);
    let lists = SketchRecordLists::new(&payload);
    assert_eq!(lists.record(first), None);
    assert_eq!(listed_geometry(&payload, line, &millimetres), None);
}

#[test]
fn an_unread_curve_type_and_an_index_past_the_points_stay_unresolved() {
    let mut payload = vec![0; 7];
    header(&mut payload, 2);
    point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let reversed = curve(&mut payload, 1, 1, 0x40, Some(0));
    let past = curve(&mut payload, 0, 5, 0, None);
    let lists = SketchRecordLists::new(&payload);
    assert!(matches!(
        lists.record(reversed),
        Some(ListedRecord::Curve { .. })
    ));
    assert_eq!(listed_geometry(&payload, reversed, &millimetres), None);
    assert_eq!(listed_geometry(&payload, past, &millimetres), None);
}

/// Points 0 (the centre), 1 at 0 degrees and 2 at 90 degrees, then `arc`
/// joining endpoint indices `start` and `end` about point 0 in `sense`.
fn quarter_points_arc(start: u16, end: u16, sense: i32) -> (Vec<u8>, usize) {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    point(&mut payload, 0.0, 0.01);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let arc = curve(&mut payload, start, end, sense, Some(0));
    (payload, arc)
}

/// Sense `1` sweeps counterclockwise from the first index to the second, also
/// past half a turn: from 90 degrees to 0 degrees is three quarters of a turn.
#[test]
fn a_counterclockwise_arc_can_sweep_past_half_a_turn() {
    let (payload, arc) = quarter_points_arc(2, 1, 1);
    for project in [millimetres, mirrored] {
        let (_, _, start_angle, end_angle) = arc_parts(listed_geometry(&payload, arc, &project));
        assert!((end_angle - start_angle - 3.0 * FRAC_PI_2).abs() < EPS_TEST);
    }
    let (_, _, start_angle, _) = arc_parts(listed_geometry(&payload, arc, &millimetres));
    assert!((start_angle - FRAC_PI_2).abs() < EPS_TEST);
}

/// Sense `-1` sweeps clockwise from the first index to the second.
#[test]
fn a_clockwise_arc_runs_from_its_second_index_counterclockwise() {
    let (payload, arc) = quarter_points_arc(2, 1, -1);
    let (center, radius, start_angle, end_angle) =
        arc_parts(listed_geometry(&payload, arc, &millimetres));
    assert_eq!(center, Point2::new(0.0, 0.0));
    assert!((radius - 10.0).abs() < EPS_TEST);
    assert!(start_angle.abs() < EPS_TEST);
    assert!((end_angle - FRAC_PI_2).abs() < EPS_TEST);
    let (payload, arc) = quarter_points_arc(1, 2, -1);
    let (_, _, start_angle, end_angle) = arc_parts(listed_geometry(&payload, arc, &millimetres));
    assert!((start_angle - FRAC_PI_2).abs() < EPS_TEST);
    assert!((end_angle - 2.0 * PI).abs() < EPS_TEST);
}

#[test]
fn a_curve_whose_selector_has_bit_zero_set_stays_unresolved() {
    let mut sample = sample();
    for offset in [sample.line, sample.circle] {
        sample.payload[offset + SELECTOR] = 5;
    }
    let lists = SketchRecordLists::new(&sample.payload);
    assert!(matches!(
        lists.record(sample.circle),
        Some(ListedRecord::Curve { .. })
    ));
    assert_eq!(geometry(&sample, sample.line), None);
    assert_eq!(geometry(&sample, sample.circle), None);
    assert!(geometry(&sample, sample.arc).is_some());
}

#[test]
fn unresolved_handles_name_the_record_failure() {
    let mut sample = sample();
    let lists = SketchRecordLists::new(&sample.payload);
    assert_eq!(
        unresolved_handle_reason(&sample.payload, &lists, 0, None),
        CURVE_RECORD_NOT_LISTED
    );
    sample.payload[sample.line + SELECTOR] = 5;
    assert_eq!(
        unresolved_handle_reason(&sample.payload, &lists, sample.line, None),
        "curve-index-selector-bit-0-unresolved"
    );
    sample.payload[sample.line + SELECTOR] = 4;
    sample.payload[sample.line + CURRENT_FIELDS..sample.line + CURRENT_FIELDS + 2]
        .copy_from_slice(&99u16.to_le_bytes());
    assert_eq!(
        unresolved_handle_reason(&sample.payload, &lists, sample.line, None),
        "point-record-index-out-of-range"
    );
}

/// A slot that holds a curve record which no curve list holds: the list can end
/// before the record, so the handle keeps its marker role and its reason.
#[test]
fn a_handle_whose_record_no_curve_list_holds_names_that_failure() {
    let sample = sample();
    let lists = SketchRecordLists::new(&sample.payload);
    assert!(matches!(
        lists.record(sample.arc),
        Some(ListedRecord::Curve { .. })
    ));
    let none = SketchRecordLists::new(&[0; 8]);
    assert_eq!(
        unresolved_handle_reason(&sample.payload, &none, sample.arc, None),
        CURVE_RECORD_OUTSIDE_ITS_LIST
    );
}

/// Write `value` as a little-endian u32 at `at`.
fn put_u32(payload: &mut [u8], at: usize, value: u32) {
    payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

/// Where a current-layout line record stores its trailer u32.
const LINE_TRAILER: usize = 84;
/// Where a current-layout line record stores its identity.
const LINE_IDENTITY: usize = 88;

/// A line's indices select point records whatever its trailer and identity.
#[test]
fn a_line_reads_point_positions_whatever_its_trailer_and_identity() {
    for (trailer, identity) in [(1, 7), (0, 7), (0, u32::MAX)] {
        let mut sample = sample();
        put_u32(&mut sample.payload, sample.line + LINE_TRAILER, trailer);
        put_u32(&mut sample.payload, sample.line + LINE_IDENTITY, identity);
        assert_eq!(
            geometry(&sample, sample.line),
            expected(SketchGeometryDefinition::Line {
                start: Point2::new(10.0, 0.0),
                end: Point2::new(0.0, 10.0),
            })
        );
    }
}

/// Selectors `68` and `132` have bit 0 clear: their indices select point
/// records.
#[test]
fn a_link_bearing_selector_reads_point_positions() {
    for selector in [0x44, 0x84] {
        let mut sample = sample();
        let plain =
            [sample.line, sample.arc, sample.circle].map(|offset| geometry(&sample, offset));
        for offset in [sample.line, sample.arc, sample.circle] {
            sample.payload[offset + SELECTOR] = selector;
        }
        for (offset, plain) in [sample.line, sample.arc, sample.circle]
            .into_iter()
            .zip(plain)
        {
            assert!(plain.is_some());
            assert_eq!(geometry(&sample, offset), plain);
        }
    }
}

/// A curve record in the layout before `swVersion` 11000: the head without
/// its eight zero bytes, so the endpoint indices stand at +56, f64 `-1` at
/// +64 and the sense at +72.
fn compact_curve(
    out: &mut Vec<u8>,
    start: u16,
    end: u16,
    sense: i32,
    center: Option<u16>,
) -> usize {
    let at = out.len();
    head(out);
    out.truncate(out.len() - 8);
    write_curve_fields(out, start, end, sense, center);
    at
}

/// In the layout before `swVersion` 11000 the endpoint and centre indices
/// also select point records.
#[test]
fn a_curve_without_the_eight_zero_bytes_reads_point_positions() {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    point(&mut payload, 0.0, 0.01);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let line = compact_curve(&mut payload, 1, 2, 0, None);
    let arc = compact_curve(&mut payload, 1, 2, 1, Some(0));
    let circle = compact_curve(&mut payload, 1, 1, 1, Some(0));
    assert_eq!(
        listed_geometry(&payload, line, &millimetres),
        expected(SketchGeometryDefinition::Line {
            start: Point2::new(10.0, 0.0),
            end: Point2::new(0.0, 10.0),
        })
    );
    let (center, radius, start_angle, end_angle) =
        arc_parts(listed_geometry(&payload, arc, &millimetres));
    assert_eq!(center, Point2::new(0.0, 0.0));
    assert!((radius - 10.0).abs() < EPS_TEST);
    assert!(start_angle.abs() < EPS_TEST);
    assert!((end_angle - FRAC_PI_2).abs() < EPS_TEST);
    let circle =
        listed_geometry(&payload, circle, &millimetres).expect("circle record did not read");
    assert!(matches!(
        circle.definition(),
        SketchGeometryDefinition::Circle { .. }
    ));
}

#[test]
fn a_curve_after_a_projected_or_unread_record_belongs_to_the_preceding_sketch() {
    for external in [false, true] {
        let mut payload = vec![0; 7];
        header(&mut payload, 2);
        point(&mut payload, 0.0, 0.0);
        point(&mut payload, 0.01, 0.0);
        payload.extend_from_slice(&0u32.to_le_bytes());
        curve(&mut payload, 0, 1, 0, None);
        let separator = payload.len();
        head(&mut payload);
        payload[separator + head::OBJECT_POINTER] = u8::from(external);
        payload.extend_from_slice(&[0; 24]);
        let later = curve(&mut payload, 1, 0, 0, None);
        let lists = SketchRecordLists::new(&payload);
        assert_eq!(
            matches!(lists.record(separator), Some(ListedRecord::Curve { .. })),
            external
        );
        // After a projected record the curve stays in the first curve list;
        // after an unread record it belongs to a later one.
        assert_eq!(lists.listed_curve(&payload, later).is_some(), external);
        assert_eq!(
            listed_geometry(&payload, later, &millimetres),
            expected(SketchGeometryDefinition::Line {
                start: Point2::new(10.0, 0.0),
                end: Point2::new(0.0, 0.0),
            })
        );
    }
}

/// A line or an arc names the point records it runs between, the first at
/// the start of its geometry; a full circle names none.
#[test]
fn a_curve_names_its_endpoint_point_records_from_its_start() {
    let sample = sample();
    let endpoints = |offset, project: &dyn Fn([f64; 2]) -> Option<Point2>| {
        read(&sample.payload, offset, &project)
            .and_then(Result::ok)
            .map(|entity| entity.endpoints)
    };
    let forward = Some(Some([sample.points[1], sample.points[2]]));
    assert_eq!(endpoints(sample.line, &millimetres), forward);
    assert_eq!(endpoints(sample.arc, &millimetres), forward);
    // The mirrored quarter arc starts at the mirrored second point record.
    assert_eq!(
        endpoints(sample.arc, &mirrored),
        Some(Some([sample.points[2], sample.points[1]]))
    );
    assert_eq!(endpoints(sample.circle, &millimetres), Some(None));
}

/// Selector bit 3 (`12`, `8`) marks a construction curve.
#[test]
fn selector_bit_three_marks_construction() {
    for (selector, construction) in [(4, false), (12, true), (8, true)] {
        let mut sample = sample();
        for offset in [sample.line, sample.arc] {
            sample.payload[offset + SELECTOR] = selector;
            let entity = read(&sample.payload, offset, &millimetres)
                .and_then(Result::ok)
                .expect("curve record reads");
            assert_eq!(entity.construction, Some(construction));
        }
    }
}

/// A curve record of state `0` (+29) stands outside the sketch's profile, and
/// one of state `1` or `2` belongs to it.
#[test]
fn a_curve_record_of_state_zero_stands_outside_the_profile() {
    for (state, outside_profile) in [(1u16, false), (2, false), (0, true)] {
        let mut sample = sample();
        for offset in [sample.line, sample.arc, sample.circle] {
            sample.payload[offset + STATE..offset + STATE + 2]
                .copy_from_slice(&state.to_le_bytes());
            let entity = read(&sample.payload, offset, &millimetres)
                .and_then(Result::ok)
                .expect("curve record reads");
            assert_eq!(entity.outside_profile, outside_profile);
        }
    }
}

/// A curve record that indexes a point record outside the marker's feature
/// object gives no entity; the marker keeps its other readings.
#[test]
fn a_curve_indexing_a_point_record_of_another_object_gives_no_entity() {
    let sample = sample();
    let lists = SketchRecordLists::new(&sample.payload);
    let outside = sample.points[2];
    let owns = |at: usize| at != outside;
    for offset in [sample.line, sample.arc] {
        assert_eq!(
            listed_entity(&sample.payload, &lists, offset, &owns, &millimetres, None),
            None
        );
    }
    assert!(listed_entity(
        &sample.payload,
        &lists,
        sample.circle,
        &owns,
        &millimetres,
        None,
    )
    .is_some_and(|read| read.is_ok()));
}

/// A projection that stretches the sketch's v axis by `stretch` moves the
/// record's end point record off the circle through its start, so the arc
/// reads only when the stretch moves that end by at most the linear
/// resolution.
#[test]
fn a_sensed_record_whose_arc_ends_off_its_point_records_conflicts() {
    let sample = sample();
    let reading = |stretch: f64| {
        let project = |[u, v]: [f64; 2]| Some(Point2::new(u * 1000.0, v * 1000.0 * stretch));
        read(&sample.payload, sample.arc, &project)
    };
    let within = 1.0 + 0.5 * LINEAR_RESOLUTION_MM / 10.0;
    assert!(matches!(reading(within), Some(Ok(_))));
    for beyond in [1.0 + 2.0 * LINEAR_RESOLUTION_MM / 10.0, 2.0] {
        assert_eq!(reading(beyond), Some(Err(ChordConflict::MissesChord)));
    }
    assert!(ChordConflict::MissesChord
        .to_string()
        .contains("ends off its endpoint point records"));
}

/// The arc that [`listed_entity`] refuses for ending off its point records
/// reads through [`off_chord_arc`]: about its centre point record from its
/// start, to the direction of its end, without endpoints. Another record
/// reads as [`listed_entity`] reads it.
#[test]
fn an_arc_that_ends_off_its_point_records_reads_off_the_chord() {
    let sample = sample();
    let lists = SketchRecordLists::new(&sample.payload);
    let stretched = |[u, v]: [f64; 2]| Some(Point2::new(u * 1000.0, v * 2000.0));
    let entity = off_chord_arc(&sample.payload, &lists, sample.arc, &stretched, None).unwrap();
    assert_eq!(entity.endpoints, None);
    let (center, radius, start, end) = arc_parts(Some(entity.geometry));
    assert_eq!(center, Point2::new(0.0, 0.0));
    assert!((radius - 10.0).abs() < EPS_TEST);
    assert!(start.abs() < EPS_TEST);
    assert!((end - FRAC_PI_2).abs() < EPS_TEST);
    assert_eq!(
        off_chord_arc(&sample.payload, &lists, sample.line, &millimetres, None),
        read(&sample.payload, sample.line, &millimetres).and_then(Result::ok)
    );
}

#[test]
fn unequal_radii_and_an_index_past_the_points_conflict() {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    point(&mut payload, 0.0, 0.02);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let unequal = curve(&mut payload, 1, 2, -1, Some(0));
    let past = curve(&mut payload, 1, 5, 1, Some(0));
    assert_eq!(
        read(&payload, unequal, &millimetres),
        Some(Err(ChordConflict::NoArc))
    );
    assert_eq!(
        read(&payload, past, &millimetres),
        Some(Err(ChordConflict::PointUnread))
    );
}

#[test]
fn a_line_sense_with_unresolved_indices_keeps_a_typed_conflict() {
    for selector in [1u16, 5, 13] {
        let mut sample = sample();
        sample.payload[sample.line + SELECTOR..sample.line + SELECTOR + 2]
            .copy_from_slice(&selector.to_le_bytes());
        assert_eq!(curve_form(&sample.payload, sample.line), None);
        assert_eq!(
            read(&sample.payload, sample.line, &millimetres),
            Some(Err(ChordConflict::OpenSelector))
        );
        let lists = SketchRecordLists::new(&sample.payload);
        assert_eq!(
            unresolved_handle_reason(&sample.payload, &lists, sample.line, None),
            "curve-index-selector-bit-0-unresolved"
        );
    }
}

#[test]
fn an_arc_sense_with_selector_bit_zero_set_conflicts() {
    let mut sample = sample();
    sample.payload[sample.arc + SELECTOR] = 5;
    let conflict = ChordConflict::OpenSelector;
    assert_eq!(
        read(&sample.payload, sample.arc, &millimetres),
        Some(Err(conflict))
    );
    assert!(conflict.to_string().contains("EV-27"));
}

#[test]
fn an_arc_sense_without_the_minus_two_cells_is_an_ellipse_that_conflicts() {
    let (mut payload, arc) = quarter_points_arc(2, 1, -1);
    let cells = arc + CURRENT_FIELDS + CENTER + 2;
    payload[cells..cells + 4].copy_from_slice(&3u32.to_le_bytes());
    let conflict = ChordConflict::Ellipse;
    assert_eq!(read(&payload, arc, &millimetres), Some(Err(conflict)));
    assert!(conflict.to_string().contains("ellipse"));
}

#[test]
fn a_sense_word_that_is_neither_a_line_nor_an_arc_conflicts() {
    let mut sample = sample();
    let sense = sample.arc + CURRENT_FIELDS + SENSE;
    sample.payload[sense..sense + 4].copy_from_slice(&3i32.to_le_bytes());
    let conflict = ChordConflict::OtherSense(3);
    assert_eq!(
        read(&sample.payload, sample.arc, &millimetres),
        Some(Err(conflict))
    );
    assert!(conflict.to_string().contains("sense word 3"));
    sample.payload[sense..sense + 4].copy_from_slice(&2i32.to_le_bytes());
    assert!(matches!(
        read(&sample.payload, sample.arc, &millimetres),
        Some(Err(ChordConflict::SplineUnread(_)))
    ));
}

/// A line that a reading other than [`listed_entity`] gives conflicts with
/// every arc record, the full circle included, and with no line record.
#[test]
fn an_arc_record_conflicts_with_a_line_no_chord_test_compared() {
    let sample = sample();
    let lists = SketchRecordLists::new(&sample.payload);
    let conflict = |offset| unchecked_record_conflict(&sample.payload, &lists, offset, None);
    assert_eq!(conflict(sample.arc), Some(ChordConflict::Unchecked));
    assert_eq!(conflict(sample.circle), Some(ChordConflict::Unchecked));
    assert_eq!(conflict(sample.line), None);
    assert_eq!(conflict(sample.points[0]), None);
    assert!(ChordConflict::Unchecked
        .to_string()
        .contains("does not compare the record"));
}

#[test]
fn geometry_locus_arcs_and_circles_keep_point_record_readings() {
    let mut sample = sample();
    for (offset, end) in [(sample.arc, 2), (sample.circle, 1)] {
        sample.payload[offset + head::LOCUS..offset + head::LOCUS + 4]
            .copy_from_slice(&OBJECT_INDEX_LOCUS);
        assert_eq!(
            curve_form(&sample.payload, offset),
            Some(CurveForm::Arc {
                start: 1,
                end,
                center: 0,
                counterclockwise: true,
            })
        );
        assert!(read(&sample.payload, offset, &millimetres)
            .and_then(Result::ok)
            .is_some());
    }
    let (center, radius, start, end) = arc_parts(geometry(&sample, sample.arc));
    assert_eq!(center, Point2::new(0.0, 0.0));
    assert!((radius - 10.0).abs() < EPS_TEST);
    assert!(start.abs() < EPS_TEST);
    assert!((end - FRAC_PI_2).abs() < EPS_TEST);
    assert_eq!(
        geometry(&sample, sample.circle),
        expected(SketchGeometryDefinition::Circle {
            center: Point2::new(0.0, 0.0),
            radius: Length::new(10.0).unwrap()
        })
    );
}

/// A framed 92-byte selector-4 line on locus `05 00 01 00` reads by
/// point-record position whether or not a record head follows it: the four
/// lines of a corner rectangle are such records, and only positions close
/// the rectangle on the corners of the solid extruded from it.
#[test]
fn current_prefix_92_byte_selector_four_geometry_locus_line_uses_point_record_positions() {
    let mut sample = sample();
    sample.payload.drain(sample.line + 92..sample.line + 94);
    sample.payload[sample.line + head::LOCUS..sample.line + head::LOCUS + 4]
        .copy_from_slice(&OBJECT_INDEX_LOCUS);
    assert_eq!(
        curve_form(&sample.payload, sample.line),
        Some(CurveForm::Line { start: 1, end: 2 })
    );
    sample.payload.truncate(sample.line + 92);
    assert_eq!(
        curve_form(&sample.payload, sample.line),
        Some(CurveForm::Line { start: 1, end: 2 })
    );
}

#[test]
fn geometry_locus_lines_rejected_by_object_index_gate_keep_point_record_readings() {
    for (field, value) in [
        (48, 2.0f64.to_le_bytes().to_vec()),
        (27, 2u16.to_le_bytes().to_vec()),
        (68, 2u32.to_le_bytes().to_vec()),
    ] {
        let mut sample = sample();
        sample.payload.drain(sample.line + 92..sample.line + 94);
        sample.payload[sample.line + head::LOCUS..sample.line + head::LOCUS + 4]
            .copy_from_slice(&OBJECT_INDEX_LOCUS);
        sample.payload[sample.line + field..sample.line + field + value.len()]
            .copy_from_slice(&value);
        assert!(
            super::super::endpoints::wide_indexed_curve_endpoint_indices(
                &sample.payload,
                sample.line
            )
            .is_none()
        );
        assert_eq!(
            curve_form(&sample.payload, sample.line),
            Some(CurveForm::Line { start: 1, end: 2 })
        );
        assert_eq!(
            geometry(&sample, sample.line),
            expected(SketchGeometryDefinition::Line {
                start: Point2::new(10.0, 0.0),
                end: Point2::new(0.0, 10.0),
            })
        );
    }
}

#[test]
fn geometry_locus_lines_of_other_sizes_selectors_and_prefixes_keep_their_reading() {
    for (short, selector, slot) in [(false, 4u16, 3), (true, 12, 3), (true, 4, 1)] {
        let mut sample = sample();
        if short {
            sample.payload.drain(sample.line + 92..sample.line + 94);
        }
        sample.payload[sample.line + head::LOCUS..sample.line + head::LOCUS + 4]
            .copy_from_slice(&OBJECT_INDEX_LOCUS);
        sample.payload[sample.line + SELECTOR..sample.line + SELECTOR + 2]
            .copy_from_slice(&selector.to_le_bytes());
        sample.payload[sample.line + 4] = slot;
        assert_eq!(
            curve_form(&sample.payload, sample.line),
            Some(CurveForm::Line { start: 1, end: 2 })
        );
        assert_eq!(
            geometry(&sample, sample.line),
            expected(SketchGeometryDefinition::Line {
                start: Point2::new(10.0, 0.0),
                end: Point2::new(0.0, 10.0),
            })
        );
    }
}

#[test]
fn listed_lines_and_arcs_are_listed_curves_and_points_are_not() {
    let sample = sample();
    let lists = SketchRecordLists::new(&sample.payload);
    for offset in [sample.line, sample.arc, sample.circle] {
        assert!(lists.listed_curve(&sample.payload, offset).is_some());
    }
    for offset in sample.points {
        assert!(lists.listed_curve(&sample.payload, offset).is_none());
    }
}

#[test]
fn an_unread_curve_form_or_an_unlisted_record_is_not_a_listed_curve() {
    let mut sample = sample();
    sample.payload[sample.line + SELECTOR] = 5;
    let lists = SketchRecordLists::new(&sample.payload);
    assert!(lists.listed_curve(&sample.payload, sample.line).is_none());
    assert!(lists.listed_curve(&sample.payload, sample.arc).is_some());

    let mut payload = vec![0; 7];
    let unlisted = curve(&mut payload, 0, 1, 0, None);
    let lists = SketchRecordLists::new(&payload);
    assert!(lists.listed_curve(&payload, unlisted).is_none());
}

#[test]
fn selector_bit_three_marks_a_construction_record() {
    let mut sample = sample();
    sample.payload[sample.line + SELECTOR] = 12;
    assert!(construction_record(&sample.payload, sample.line));
    assert!(!construction_record(&sample.payload, sample.arc));
    let lists = SketchRecordLists::new(&sample.payload);
    assert!(lists.listed_curve(&sample.payload, sample.line).is_some());
}

/// A record projected from outside the sketch: an object pointer at +35.
fn projected(out: &mut Vec<u8>) -> usize {
    let at = out.len();
    head(out);
    out[at + 35..at + 37].copy_from_slice(&0x8001u16.to_le_bytes());
    out.extend_from_slice(&[0; 40]);
    at
}

#[test]
fn a_projected_record_leading_the_curve_run_keeps_the_list() {
    let mut payload = vec![0; 7];
    header(&mut payload, 2);
    let first = point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let outside = projected(&mut payload);
    let line = curve(&mut payload, 0, 1, 0, None);
    let trailing = projected(&mut payload);
    let lists = SketchRecordLists::new(&payload);
    assert_eq!(lists.record(first), Some(ListedRecord::Point));
    assert!(lists.listed_curve(&payload, line).is_some());
    assert!(lists.listed_curve(&payload, outside).is_none());
    assert_eq!(lists.record(trailing), None);
    assert_eq!(
        listed_geometry(&payload, line, &millimetres),
        expected(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(10.0, 0.0),
        })
    );
}

#[test]
fn projected_records_alone_frame_no_list() {
    let mut payload = vec![0; 7];
    header(&mut payload, 1);
    let first = point(&mut payload, 0.0, 0.0);
    payload.extend_from_slice(&0u32.to_le_bytes());
    projected(&mut payload);
    projected(&mut payload);
    let lists = SketchRecordLists::new(&payload);
    assert_eq!(lists.record(first), None);
}

/// Writes the external flag `1` of the record that starts next.
fn flag_next_external(payload: &mut [u8]) {
    let at = payload.len() - EXTERNAL_FLAG_BEFORE;
    payload[at..at + 2].copy_from_slice(&1u16.to_le_bytes());
}

/// A sketch of points alone, closed by a projected record with its external
/// flag, frames its point records: each reads as a point whatever its u32 at
/// +17, and one whose selector has bit 0 set is a helper.
#[test]
fn a_sketch_of_points_alone_frames_its_point_records() {
    let mut payload = vec![0; 7];
    header(&mut payload, 2);
    let first = point(&mut payload, 0.0, 0.0);
    let open = point(&mut payload, 0.01, 0.0);
    payload[first + 17] = 2;
    payload[open + SELECTOR] = 5;
    payload.extend_from_slice(&0u32.to_le_bytes());
    flag_next_external(&mut payload);
    let outside = projected(&mut payload);
    let lists = SketchRecordLists::new(&payload);
    assert_eq!(lists.record(first), Some(ListedRecord::Point));
    assert_eq!(lists.record(open), Some(ListedRecord::Point));
    assert_eq!(lists.record(outside), None);
    assert_eq!(
        listed_geometry(&payload, first, &millimetres),
        expected(SketchGeometryDefinition::Point {
            position: Point2::new(0.0, 0.0)
        })
    );
    assert_eq!(helper(&payload, first), None);
    assert_eq!(helper(&payload, open), Some(Helper::Stated));
}

/// A sketch of points alone that the first point record of the next sketch
/// follows frames, and so does the next sketch.
#[test]
fn a_sketch_of_points_alone_before_the_next_sketch_frames() {
    let mut payload = vec![0; 7];
    header(&mut payload, 1);
    let first = point(&mut payload, 0.0, 0.0);
    header(&mut payload, 2);
    let next = point(&mut payload, 0.01, 0.0);
    point(&mut payload, 0.0, 0.01);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let line = curve(&mut payload, 0, 1, 0, None);
    let lists = SketchRecordLists::new(&payload);
    assert_eq!(lists.record(first), Some(ListedRecord::Point));
    assert_eq!(lists.record(next), Some(ListedRecord::Point));
    assert!(lists.listed_curve(&payload, line).is_some());
}

/// A header-shaped run frames no sketch of points alone where its records are
/// all projected, or where neither a flagged projected record nor the next
/// sketch follows its points.
#[test]
fn a_run_of_points_alone_without_its_closing_frames_no_list() {
    let mut payload = vec![0; 7];
    header(&mut payload, 1);
    let outside = projected(&mut payload);
    flag_next_external(&mut payload);
    projected(&mut payload);
    assert_eq!(SketchRecordLists::new(&payload).record(outside), None);

    let mut payload = vec![0; 7];
    header(&mut payload, 1);
    let first = point(&mut payload, 0.0, 0.0);
    point(&mut payload, 0.01, 0.0);
    assert_eq!(SketchRecordLists::new(&payload).record(first), None);
}

/// A marker on a point record of a sketch is a point of the sketch whatever
/// its u32 at +17, and states no relation; a marker on a point record outside
/// every sketch can.
#[test]
fn markers_on_listed_point_records_state_no_relation() {
    use crate::records::{SketchInputEntity, SketchInputKind};
    let mut payload = vec![0; 7];
    header(&mut payload, 1);
    let listed = point(&mut payload, 0.0, 0.0);
    payload[listed + 17] = 3;
    payload.extend_from_slice(&0u32.to_le_bytes());
    flag_next_external(&mut payload);
    projected(&mut payload);
    let loose = point(&mut payload, 0.01, 0.0);
    let mut lane = crate::test_support::hops::EdgeLane::new().lane();
    lane.native_payload = payload.into();
    for (key, offset) in [("listed", listed), ("loose", loose)] {
        lane.sketch_entities.push(SketchInputEntity::new(
            key,
            "lane",
            0,
            u64::try_from(offset).unwrap(),
            SketchInputKind::Point,
        ));
    }
    assert_eq!(record_markers(&lane), HashSet::from(["listed"]));
}

#[test]
fn an_opaque_point_holds_its_roster_position() {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let opaque = point(&mut payload, 4.0, 7.0);
    payload[opaque + CURRENT_FIELDS..opaque + CURRENT_FIELDS + 2]
        .copy_from_slice(&0x5eu16.to_le_bytes());
    let start = point(&mut payload, 0.0, 0.0);
    let end = point(&mut payload, 0.01, 0.0);
    payload.extend_from_slice(&0u32.to_le_bytes());
    let line = curve(&mut payload, 1, 2, 0, None);
    let unread = curve(&mut payload, 0, 2, 0, None);
    let lists = SketchRecordLists::new(&payload);
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(line) else {
        panic!("the point array must retain opaque slots");
    };
    assert_eq!(sketch.point(0), Some(opaque));
    assert_eq!(sketch.point(1), Some(start));
    assert_eq!(sketch.point(2), Some(end));
    assert_eq!(point_coordinates(&payload, opaque), None);
    assert_eq!(
        listed_geometry(&payload, line, &millimetres),
        expected(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(10.0, 0.0),
        })
    );
    assert_eq!(listed_geometry(&payload, unread, &millimetres), None);
    assert_eq!(
        unresolved_handle_reason(&payload, &lists, unread, None),
        "point-record-coordinates-unread"
    );
}

/// A spline record (curve type `2`) from the first to the last of the fit
/// points `fit` (`docs/formats/sldprt.md`, "Sketch objects"), written from
/// the bytes the spec states: the fit-point list object, two u16 flags and a
/// u32, two f64 `-1000`, eight zero bytes and u32 `9`, 50 further bytes, the
/// knot vector, the control points in metres and a u32 weight count of
/// `weights`.
fn spline(
    out: &mut Vec<u8>,
    fit: &[u16],
    knots: &[f64],
    poles: &[[f64; 3]],
    weights: u32,
) -> usize {
    let at = out.len();
    head(out);
    out[at + 29..at + 31].copy_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&fit[0].to_le_bytes());
    out.extend_from_slice(&fit[fit.len() - 1].to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes());
    out.extend_from_slice(&(-1.0f64).to_le_bytes());
    out.extend_from_slice(&2i32.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    let name = b"cptsSplineList_c";
    out.extend_from_slice(&[0xff, 0xff]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
    out.extend_from_slice(name);
    out.extend_from_slice(&u16::try_from(fit.len()).unwrap().to_le_bytes());
    for &index in fit {
        out.extend_from_slice(&0x8305u16.to_le_bytes());
        out.extend_from_slice(&index.to_le_bytes());
        out.extend_from_slice(&(-1i32).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&(-1000.0f64).to_le_bytes());
    out.extend_from_slice(&(-1000.0f64).to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&9u32.to_le_bytes());
    out.extend_from_slice(&[0; 50]);
    out.extend_from_slice(&u32::try_from(knots.len()).unwrap().to_le_bytes());
    for knot in knots {
        out.extend_from_slice(&knot.to_le_bytes());
    }
    out.extend_from_slice(&u32::try_from(poles.len()).unwrap().to_le_bytes());
    for pole in poles {
        for coordinate in pole {
            out.extend_from_slice(&coordinate.to_le_bytes());
        }
    }
    out.extend_from_slice(&weights.to_le_bytes());
    out.extend_from_slice(&[0; 10]);
    at
}

/// Three point records and a spline of degree 2 through them with `knots`
/// and three control points whose ends are the first and the last point.
fn spline_sample(knots: &[f64], weights: u32) -> (Vec<u8>, [usize; 3], usize) {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let points = [
        point(&mut payload, 0.0, 0.0),
        point(&mut payload, 0.01, 0.01),
        point(&mut payload, 0.02, 0.0),
    ];
    payload.extend_from_slice(&0u32.to_le_bytes());
    let record = spline(
        &mut payload,
        &[0, 1, 2],
        knots,
        &[[0.0, 0.0, 0.0], [0.01, 0.02, 0.0], [0.02, 0.0, 0.0]],
        weights,
    );
    (payload, points, record)
}

/// Where the first fit point's index stands in the record of
/// [`spline_sample`]: past the head, the curve fields to the u16 `4`, the
/// class declaration of `cptsSplineList_c`, the count and the class tag.
const FIRST_FIT_INDEX: usize = 64 + 22 + 6 + 16 + 2 + 2;

/// The reason [`read`] gives a spline record of `payload` at `record`.
fn spline_conflict(payload: &[u8], record: usize) -> &'static str {
    match read(payload, record, &millimetres) {
        Some(Err(ChordConflict::SplineUnread(reason))) => reason,
        other => panic!("the spline record read as {other:?}"),
    }
}

#[test]
fn a_spline_record_reads_its_knots_and_control_points() {
    let (payload, points, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let entity = read(&payload, record, &millimetres)
        .expect("listed record")
        .expect("spline record reads");
    assert_eq!(entity.endpoints, Some([points[0], points[2]]));
    assert_eq!(entity.construction, Some(false));
    let SketchGeometryDefinition::Nurbs { curve } = entity.geometry.definition() else {
        panic!("spline record did not read as a NURBS curve");
    };
    assert_eq!(curve.degree(), 2);
    assert_eq!(curve.knots().as_slice(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    let poles = curve.control_points();
    let ends = [poles[0].get(), poles[poles.len() - 1].get()];
    for (end, expected) in ends.into_iter().zip([[0.0, 0.0], [20.0, 0.0]]) {
        assert!((end.u - expected[0]).hypot(end.v - expected[1]) <= EPS_TEST);
    }
}

#[test]
fn a_spline_record_that_does_not_read_as_a_curve_conflicts() {
    for knots in [
        &[0.0, 0.0, 1.0, 0.5, 1.0, 1.0][..],
        &[0.0, 1.0, 1.0][..],
        &[0.0, 0.0, 0.0, 0.0, 0.0, 0.0][..],
    ] {
        let (payload, _, record) = spline_sample(knots, 0);
        spline_conflict(&payload, record);
    }
}

#[test]
fn a_spline_record_with_weights_conflicts() {
    let (payload, _, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 3);
    assert!(spline_conflict(&payload, record).contains("weights"));
}

#[test]
fn a_spline_record_off_its_stated_layout_conflicts() {
    let (mut payload, _, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let nine = record + FIRST_FIT_INDEX - 2 + 3 * 12 + 8 + 16 + 8;
    assert_eq!(payload[nine], 9);
    payload[nine] = 8;
    assert!(spline_conflict(&payload, record).contains("u32 9"));
}

#[test]
fn a_spline_whose_fit_points_or_ends_miss_its_point_records_conflicts() {
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let (mut payload, _, record) = spline_sample(&knots, 0);
    let first = record + FIRST_FIT_INDEX;
    payload[first..first + 2].copy_from_slice(&1u16.to_le_bytes());
    assert!(spline_conflict(&payload, record).contains("fit points"));

    let (mut payload, points, record) = spline_sample(&knots, 0);
    let v = points[2] + 64 + 2 + 8;
    payload[v..v + 8].copy_from_slice(&0.001f64.to_le_bytes());
    assert!(spline_conflict(&payload, record).contains("ends off"));
}

#[test]
fn a_spline_ends_where_de_boor_evaluates_its_domain_ends() {
    let poles = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
    let knots = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
    assert_eq!(spline_end(2, &knots, &poles, false), Some([0.0, 0.0]));
    assert_eq!(spline_end(2, &knots, &poles, true), Some([4.0, 0.0]));
    let unclamped = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let start = spline_end(2, &unclamped, &poles, false).expect("a start span");
    assert!((start[0] - 0.5).abs() <= EPS_TEST && (start[1] - 1.0).abs() <= EPS_TEST);
}

/// De Boor's algorithm divides by the length of a knot interval; knots out
/// of order give an empty interval there and no point, as does a pole that
/// is not finite.
#[test]
fn a_spline_point_needs_ordered_knots_and_finite_poles() {
    let poles = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
    assert_eq!(
        spline_end(2, &[0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0], &poles, false),
        None
    );
    let infinite = [[0.0, 0.0], [f64::INFINITY, 2.0], [3.0, 2.0], [4.0, 0.0]];
    let knots = [0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0];
    assert_eq!(spline_end(2, &knots, &infinite, false), None);
    assert_eq!(spline_point(2, &knots, &infinite, 0.25), None);
}

/// `docs/formats/sldprt.md` §2.3: the spline passes through each fit point.
/// The quadratic Bézier curve of [`spline_sample`] (control points (0, 0),
/// (0.01, 0.02) and (0.02, 0) m) is (0.02 t, 0.04 t (1 - t)) m: de Boor's
/// algorithm gives its apex (0.01, 0.01) at t = 0.5 and (0.006, 0.0084) at
/// t = 0.3. A middle fit point record at the latter reads; one 2 mm above
/// the apex lies 2 mm from the curve, the apex being its closest point, and
/// the record gives no curve.
#[test]
fn a_spline_whose_interior_fit_point_lies_off_the_curve_conflicts() {
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let poles = [[0.0, 0.0], [0.01, 0.02], [0.02, 0.0]];
    let apex = spline_point(2, &knots, &poles, 0.5).expect("the apex evaluates");
    assert!((apex[0] - 0.01).abs() <= EPS_TEST && (apex[1] - 0.01).abs() <= EPS_TEST);
    let off = span_distance(2, &knots, &poles, 2, [0.01, 0.012]).expect("the span evaluates");
    assert!((off - 0.002).abs() <= EPS_TEST);
    assert_eq!(
        passes_near(2, &knots, &poles, [0.01, 0.012], 0.002 + EPS_TEST),
        Some(true)
    );
    assert_eq!(
        passes_near(2, &knots, &poles, [0.01, 0.012], EPS_SPLINE_END_M),
        Some(false)
    );

    let (mut payload, points, record) = spline_sample(&knots, 0);
    let [u, v] = [points[1] + 64 + 2, points[1] + 64 + 2 + 8];
    payload[u..u + 8].copy_from_slice(&0.006f64.to_le_bytes());
    payload[v..v + 8].copy_from_slice(&0.0084f64.to_le_bytes());
    assert!(matches!(
        read(&payload, record, &millimetres),
        Some(Ok(ListedEntity { .. }))
    ));
    payload[u..u + 8].copy_from_slice(&0.01f64.to_le_bytes());
    payload[v..v + 8].copy_from_slice(&0.012f64.to_le_bytes());
    assert!(spline_conflict(&payload, record).contains("passes off a fit point"));
}

/// `docs/formats/sldprt.md` §2.3: a record of curve type `1` whose u16 `0`
/// and u16 `0xffff` precede a `cptsSplineList_c` is a spline. With the knot
/// and control point fields of curve type `2` after its list it reads as
/// that curve; with the zero run in their place it gives no curve, and the
/// record charges as an unread spline. Curve type `1` with another class
/// after its u16 `0xffff` states no spline.
#[test]
fn a_curve_type_one_record_with_a_spline_list_is_a_spline() {
    let (mut payload, points, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let fields = record + CURRENT_FIELDS;
    payload[fields + SENSE..fields + SENSE + 4].copy_from_slice(&1i32.to_le_bytes());
    payload[fields + SPLINE_LIST_MARK..fields + SPLINE_LIST_MARK + 2]
        .copy_from_slice(&TYPE_ONE_SPLINE_MARK.to_le_bytes());
    let entity = read(&payload, record, &millimetres)
        .expect("listed record")
        .expect("the type-1 spline reads");
    assert_eq!(entity.endpoints, Some([points[0], points[2]]));
    assert!(matches!(
        entity.geometry.definition(),
        SketchGeometryDefinition::Nurbs { .. }
    ));

    let nine = record + FIRST_FIT_INDEX - 2 + 3 * 12 + 8 + 16 + 8;
    assert_eq!(payload[nine], 9);
    payload[nine] = 0;
    assert!(spline_conflict(&payload, record).contains("u32 9"));
    let lists = SketchRecordLists::new(&payload);
    assert!(matches!(
        unchecked_record_conflict(&payload, &lists, record, None),
        Some(ChordConflict::SplineUnread(_))
    ));

    let name = fields + SPLINE_POINT_LIST + 6;
    payload[name..name + 16].copy_from_slice(b"moOtherObject_c_");
    assert_eq!(
        read(&payload, record, &millimetres),
        Some(Err(ChordConflict::Ellipse))
    );
}

/// A type-1 record whose `0xffff` is followed by a class reference is a
/// spline only when the lane class map names a spline-list class. A null
/// pointer stays an unread spline. A reference the map does not resolve to
/// a list class, and a reference with no map, is an ellipse.
#[test]
fn a_type_one_class_reference_is_a_spline_only_for_a_spline_list_class() {
    let (payload, points, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let fields = record + CURRENT_FIELDS;
    let mut referenced = payload;
    referenced[fields + SENSE..fields + SENSE + 4].copy_from_slice(&1i32.to_le_bytes());
    referenced[fields + SPLINE_LIST_MARK..fields + SPLINE_LIST_MARK + 2]
        .copy_from_slice(&TYPE_ONE_SPLINE_MARK.to_le_bytes());
    let list = fields + SPLINE_POINT_LIST;
    let declaration = 2 + 2 + 2 + b"cptsSplineList_c".len();
    assert_eq!(&referenced[list..list + 2], CLASS_DECLARATION.as_slice());
    assert_eq!(
        &referenced[list + 6..list + declaration],
        b"cptsSplineList_c"
    );
    let rest = referenced[list + declaration..].to_vec();
    referenced.truncate(list);
    referenced.extend_from_slice(&0x8001u16.to_le_bytes());
    referenced.extend_from_slice(&rest);
    let lists = SketchRecordLists::new(&referenced);
    let read_with = |classes: Option<&HashMap<u16, String>>| {
        listed_entity(
            &referenced,
            &lists,
            record,
            &|_| true,
            &millimetres,
            classes,
        )
    };
    let list_class = HashMap::from([(1, "cptsSplineList_c".to_owned())]);
    let entity = read_with(Some(&list_class))
        .expect("listed record")
        .expect("a spline-list reference reads");
    assert_eq!(entity.endpoints, Some([points[0], points[2]]));
    assert!(matches!(
        entity.geometry.definition(),
        SketchGeometryDefinition::Nurbs { .. }
    ));
    let other = HashMap::from([(1, "moOtherObject_c".to_owned())]);
    assert_eq!(read_with(Some(&other)), Some(Err(ChordConflict::Ellipse)));
    let assumed = read_with(None)
        .expect("listed record")
        .expect("a reference the class map does not resolve reads as a spline list");
    assert_eq!(assumed.endpoints, entity.endpoints);

    let mut null_tag = referenced.clone();
    null_tag[list..list + 2].copy_from_slice(&0u16.to_le_bytes());
    let lists = SketchRecordLists::new(&null_tag);
    assert!(matches!(
        listed_entity(&null_tag, &lists, record, &|_| true, &millimetres, None),
        Some(Err(ChordConflict::SplineUnread(_)))
    ));
}

fn helper(payload: &[u8], offset: usize) -> Option<Helper> {
    helper_record(payload, &SketchRecordLists::new(payload), offset, None)
}

#[test]
fn helper_records_are_open_records_and_helper_point_types() {
    let mut sample = sample();
    assert_eq!(helper(&sample.payload, sample.points[1]), None);
    assert_eq!(helper(&sample.payload, sample.line), None);
    let point_type = sample.points[1] + 64 + 18;
    for (kind, expected) in [
        (0u16, None),
        (1, None),
        (2, Some(Helper::Stated)),
        (6, Some(Helper::PointType(6))),
        (8, Some(Helper::PointType(8))),
        (19, Some(Helper::Stated)),
    ] {
        sample.payload[point_type..point_type + 2].copy_from_slice(&kind.to_le_bytes());
        assert_eq!(helper(&sample.payload, sample.points[1]), expected);
    }
    sample.payload[point_type..point_type + 2].copy_from_slice(&0u16.to_le_bytes());
    sample.payload[sample.points[1] + 37] = 0;
    assert_eq!(
        helper(&sample.payload, sample.points[1]),
        Some(Helper::SelectorZero)
    );
    for kind in [1u16, 11, 14] {
        sample.payload[point_type..point_type + 2].copy_from_slice(&kind.to_le_bytes());
        assert_eq!(helper(&sample.payload, sample.points[1]), None, "{kind}");
    }
    sample.payload[point_type..point_type + 2].copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(
        helper(&sample.payload, sample.points[1]),
        Some(Helper::Stated)
    );
    sample.payload[sample.line + 37] = 0;
    assert_eq!(helper(&sample.payload, sample.line), None);
    sample.payload[sample.points[0] + 37] = 5;
    assert_eq!(
        helper(&sample.payload, sample.points[0]),
        Some(Helper::Stated)
    );
    sample.payload[sample.line + 37] = 5;
    assert_eq!(helper(&sample.payload, sample.line), Some(Helper::Stated));
    sample.payload[sample.line + 37] = 13;
    assert_eq!(helper(&sample.payload, sample.line), Some(Helper::Stated));
    sample.payload[sample.line + 37] = 12;
    assert_eq!(helper(&sample.payload, sample.line), None);
    sample.payload[sample.line + 37] = 69;
    assert_eq!(helper(&sample.payload, sample.line), None);
    sample.payload[sample.line + 37] = 8;
    assert_eq!(helper(&sample.payload, sample.line), Some(Helper::Stated));
    sample.payload[sample.line + 37] = 12;
    sample.payload[sample.arc + 37] = 8;
    assert_eq!(helper(&sample.payload, sample.arc), Some(Helper::Stated));
    sample.payload[sample.arc + 37] = 5;
    assert_eq!(helper(&sample.payload, sample.arc), Some(Helper::Stated));
    sample.payload[sample.circle + 37] = 1;
    assert_eq!(helper(&sample.payload, sample.circle), Some(Helper::Stated));
    assert_eq!(helper(&sample.payload, 0), None);
}

/// A spline record whose selector has bit 0 set gives its own curve and is
/// no helper.
#[test]
fn a_spline_record_with_selector_bit_0_is_no_helper() {
    let (mut payload, _, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    payload[record + 37] = 5;
    assert_eq!(helper(&payload, record), None);
}

#[test]
fn an_external_record_is_no_helper_whatever_the_word_at_its_selector() {
    let mut sample = sample();
    sample.payload[sample.line + 37] = 5;
    sample.payload[sample.line + 35..sample.line + 37].copy_from_slice(&0x8001u16.to_le_bytes());
    assert_eq!(helper(&sample.payload, sample.line), None);
}

#[test]
fn a_curve_record_that_holds_a_text_object_is_a_helper() {
    let mut sample = sample();
    let at = sample.line + 64 + 16;
    let mut text = vec![0xff, 0xff];
    text.extend_from_slice(&1u16.to_le_bytes());
    text.extend_from_slice(&11u16.to_le_bytes());
    text.extend_from_slice(b"moDimText_c");
    if sample.payload.len() < at + text.len() {
        sample.payload.resize(at + text.len(), 0);
    }
    sample.payload[at..at + text.len()].copy_from_slice(&text);
    assert_eq!(helper(&sample.payload, sample.line), Some(Helper::Stated));
    sample.payload[at + 6] = b'x';
    assert_eq!(helper(&sample.payload, sample.line), None);

    sample.payload[at..at + 2].copy_from_slice(&0x8023u16.to_le_bytes());
    let lists = SketchRecordLists::new(&sample.payload);
    let classes = HashMap::from([(0x23, "moDimText_c".to_owned())]);
    assert_eq!(
        helper_record(&sample.payload, &lists, sample.line, Some(&classes)),
        Some(Helper::Stated)
    );
    let other = HashMap::from([(0x23, "moSketchFoo_c".to_owned())]);
    assert_eq!(
        helper_record(&sample.payload, &lists, sample.line, Some(&other)),
        None
    );
    assert_eq!(helper(&sample.payload, sample.line), None);
}

/// Points 0 (the centre, kind `3`), 1 (kind `2`) and 2, lines 1-2 and 2-1
/// whose u16 after the f64 `-1` is `2` and `1`, an arc 1-2 about 0 and a full
/// circle through 1 about 0.
struct ShorterSample {
    payload: Vec<u8>,
    points: [usize; 3],
    lines: [usize; 2],
    arc: usize,
    circle: usize,
}

fn shorter_sample(form: ShorterHead) -> ShorterSample {
    let mut payload = vec![0; 7];
    sgsketch_header(&mut payload, 3);
    let points = [
        shorter_point_record(&mut payload, form, 3, 4, [0.0, 0.0]),
        shorter_point_record(&mut payload, form, 2, 4, [0.01, 0.0]),
        shorter_point_record(&mut payload, form, 0, 4, [0.0, 0.01]),
    ];
    payload.extend_from_slice(&0u32.to_le_bytes());
    let lines = [
        shorter_line_record(&mut payload, form, 4, [1, 2], 2),
        shorter_line_record(&mut payload, form, 4, [2, 1], 1),
    ];
    let arc = shorter_arc_record(&mut payload, form, [1, 2], 0);
    let circle = shorter_arc_record(&mut payload, form, [1, 1], 0);
    payload.extend_from_slice(&[0; 36]);
    ShorterSample {
        payload,
        points,
        lines,
        arc,
        circle,
    }
}

#[test]
fn shorter_heads_hold_point_and_curve_records() {
    for form in [ShorterHead::Bytes48, ShorterHead::Bytes42] {
        let sample = shorter_sample(form);
        let lists = SketchRecordLists::new(&sample.payload);
        for point in sample.points {
            assert_eq!(lists.record(point), Some(ListedRecord::Point), "{form:?}");
            assert!(shorter_head_marker(&sample.payload, point), "{form:?}");
        }
        for curve in [sample.lines[0], sample.lines[1], sample.arc, sample.circle] {
            assert!(lists.is_curve(&sample.payload, curve), "{form:?}");
            assert!(shorter_head_marker(&sample.payload, curve), "{form:?}");
        }
        assert_eq!(
            listed_geometry(&sample.payload, sample.points[0], &millimetres),
            expected(SketchGeometryDefinition::Point {
                position: Point2::new(0.0, 0.0)
            }),
            "{form:?}"
        );
    }
}

/// A line after the 42-byte head reads as a line whatever its u16 after the
/// f64 `-1`: `2` is no spline and `1` no arc without the four i32 `-2`.
#[test]
fn shorter_head_lines_join_their_point_records() {
    for form in [ShorterHead::Bytes48, ShorterHead::Bytes42] {
        let sample = shorter_sample(form);
        assert_eq!(
            listed_geometry(&sample.payload, sample.lines[0], &millimetres),
            expected(SketchGeometryDefinition::Line {
                start: Point2::new(10.0, 0.0),
                end: Point2::new(0.0, 10.0),
            }),
            "{form:?}"
        );
        assert_eq!(
            listed_geometry(&sample.payload, sample.lines[1], &millimetres),
            expected(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 10.0),
                end: Point2::new(10.0, 0.0),
            }),
            "{form:?}"
        );
    }
}

#[test]
fn shorter_head_arcs_and_circles_read_about_their_centre() {
    for form in [ShorterHead::Bytes48, ShorterHead::Bytes42] {
        let sample = shorter_sample(form);
        let (center, radius, start_angle, end_angle) =
            arc_parts(listed_geometry(&sample.payload, sample.arc, &millimetres));
        assert_eq!(center, Point2::new(0.0, 0.0), "{form:?}");
        assert!((radius - 10.0).abs() < EPS_TEST, "{form:?}");
        assert!(start_angle.abs() < EPS_TEST, "{form:?}");
        assert!((end_angle - FRAC_PI_2).abs() < EPS_TEST, "{form:?}");
        let circle = listed_geometry(&sample.payload, sample.circle, &millimetres)
            .expect("circle record did not read");
        let SketchGeometryDefinition::Circle { center, radius } = circle.definition() else {
            panic!("circle record did not read as a circle");
        };
        assert_eq!(center.get(), Point2::new(0.0, 0.0), "{form:?}");
        assert!((radius.get() - 10.0).abs() < EPS_TEST, "{form:?}");
    }
}

/// A 42-byte-head line ends where a record head, a curve list header, the
/// zero bytes that close the list, or a list's u32 count and u16 `0` follow
/// its 68 bytes; elsewhere it states no form the decoder reads.
#[test]
fn a_shorter_head_line_ends_at_a_record_a_list_header_or_zero_bytes() {
    let sample = shorter_sample(ShorterHead::Bytes42);
    let line = sample.lines[1];
    let after = line + 68;
    assert_eq!(&sample.payload[after..after + 2], &[0xff, 0xff]);
    for (bytes, read) in [
        ([0, 0, 1, 0, 0, 0], true),
        ([3, 0, 0, 0, 0, 0], true),
        ([0x10, 0x10, 0, 0, 0, 0], false),
        ([3, 0, 0, 0, 1, 0], false),
    ] {
        let mut payload = sample.payload.clone();
        payload[after..after + 6].copy_from_slice(&bytes);
        assert_eq!(
            matches!(curve_form(&payload, line), Some(CurveForm::Line { .. })),
            read,
            "{bytes:?}"
        );
        if !read {
            let lists = SketchRecordLists::new(&payload);
            assert_eq!(
                unread_form_conflict(&payload, &lists, line, None),
                Some(ChordConflict::LineUnbounded)
            );
        }
    }
}

/// A curve record with selector bit 0 set is no marker, nor is a record that
/// writes an object at its object pointer. A point record with selector bit 0
/// set is a marker and a helper, listed or not.
#[test]
fn shorter_head_markers_leave_open_curves_and_external_records_out() {
    let mut sample = shorter_sample(ShorterHead::Bytes42);
    let line = sample.lines[0];
    sample.payload[line + 31] = 5;
    assert!(!shorter_head_marker(&sample.payload, line));
    let point = sample.points[2];
    sample.payload[point + 31] = 5;
    assert!(shorter_head_marker(&sample.payload, point));
    assert!(shorter_head_helper_point(&sample.payload, point));
    let unlisted = SketchRecordLists::default();
    assert_eq!(
        helper_record(&sample.payload, &unlisted, point, None),
        Some(Helper::Stated)
    );
    let point = sample.points[1];
    sample.payload[point + 29..point + 31].copy_from_slice(&[0xff, 0xff]);
    assert!(!shorter_head_marker(&sample.payload, point));
}

/// A curve record after a 42-byte head whose curve type place holds a
/// `moDimText_c` class declaration is a text's record, no line.
#[test]
fn a_shorter_head_text_record_is_a_helper() {
    let mut payload = vec![0; 7];
    let at = payload.len();
    shorter_record_head(&mut payload, ShorterHead::Bytes42, 1, 1, 4);
    payload.extend_from_slice(&[0; 8]);
    payload.extend_from_slice(&F64_MINUS_ONE);
    payload.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload.extend_from_slice(&u16::try_from(TEXT_CLASS.len()).unwrap().to_le_bytes());
    payload.extend_from_slice(TEXT_CLASS);
    payload.extend_from_slice(&[0; 16]);
    let lists = SketchRecordLists::default();
    assert_eq!(
        helper_record(&payload, &lists, at, None),
        Some(Helper::Stated)
    );
    assert_eq!(curve_form(&payload, at), None);
}

/// Writes `word` at the head word of the record at `at`.
fn head_word(payload: &mut [u8], at: usize, word: u16) {
    payload[at + head::SCHEMA..at + head::SCHEMA + 2].copy_from_slice(&word.to_le_bytes());
}

/// Two point records and a u32, the point list and separator a sketch's curve
/// records follow.
fn point_list(payload: &mut Vec<u8>) {
    header(payload, 2);
    point(payload, 0.0, 0.0);
    point(payload, 1.0, 0.0);
    payload.extend_from_slice(&0u32.to_le_bytes());
}

/// A curve record whose head word is `18 00` is no record head: the scan
/// lists it apart from the records it reads, so no list holds it.
#[test]
fn a_curve_record_head_word_no_reader_reads_is_listed_apart() {
    let mut payload = vec![0; 7];
    point_list(&mut payload);
    let read = curve(&mut payload, 0, 1, 0, None);
    let unread = curve(&mut payload, 1, 0, 0, None);
    head_word(&mut payload, unread, 0x18);
    let lists = SketchRecordLists::new(&payload);
    let expected: &[(usize, u16)] = &[(unread, 0x18)];
    assert_eq!(lists.unread_heads(), expected);
    assert!(lists.record(read).is_some());
    assert!(lists.record(unread).is_none());
}

/// A helper curve record of an unread head word is listed apart as well: no
/// reader reads a curve of such a record, whatever its selector.
#[test]
fn a_helper_curve_record_of_an_unread_head_word_is_listed_apart() {
    let mut payload = vec![0; 7];
    point_list(&mut payload);
    let read = curve(&mut payload, 0, 1, 0, None);
    let helper = curve(&mut payload, 1, 0, 0, None);
    head_word(&mut payload, helper, 0x1b);
    payload[helper + SELECTOR..helper + SELECTOR + 2].copy_from_slice(&1u16.to_le_bytes());
    let lists = SketchRecordLists::new(&payload);
    assert_eq!(lists.unread_heads(), [(helper, 0x1b)]);
    assert!(lists.record(read).is_some());
    assert!(lists.record(helper).is_none());
}

/// The lane that holds such a record charges the loss naming the record and
/// its head word.
#[test]
fn a_lane_whose_curve_record_heads_19_00_charges_the_unread_head_loss() {
    let mut payload = vec![0; 7];
    point_list(&mut payload);
    let unread = curve(&mut payload, 0, 1, 0, None);
    head_word(&mut payload, unread, 0x19);
    let lane = lane_with_payload("sldprt:feature-input:synthetic#1", payload);
    let lanes = std::slice::from_ref(&lane);
    let cache = LaneScanCache::new(&[], lanes);
    let mut losses = Vec::new();
    report_unread_record_heads(lanes, &cache, &mut losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        SldprtLossCode::SketchRecordHeadUnread.kind()
    );
    assert_eq!(losses[0].severity, cadmpeg_ir::report::Severity::Warning);
    assert!(losses[0].message.contains("19 00"), "{}", losses[0].message);
    assert!(
        losses[0].message.contains(&unread.to_string()),
        "{}",
        losses[0].message
    );
}

/// The lane that holds a spline record whose point list is a class reference
/// that its class map does not resolve charges the assumed list class; the
/// same record charges nothing where the map resolves the reference to
/// another class.
#[test]
fn a_spline_list_class_that_does_not_resolve_charges_the_assumed_class() {
    let (payload, _points, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let fields = record + CURRENT_FIELDS;
    let mut referenced = payload;
    referenced[fields + SENSE..fields + SENSE + 4].copy_from_slice(&1i32.to_le_bytes());
    referenced[fields + SPLINE_LIST_MARK..fields + SPLINE_LIST_MARK + 2]
        .copy_from_slice(&TYPE_ONE_SPLINE_MARK.to_le_bytes());
    let list = fields + SPLINE_POINT_LIST;
    let declaration = 2 + 2 + 2 + b"cptsSplineList_c".len();
    let rest = referenced[list + declaration..].to_vec();
    referenced.truncate(list);
    referenced.extend_from_slice(&0x8001u16.to_le_bytes());
    referenced.extend_from_slice(&rest);
    let lane = lane_with_payload("sldprt:feature-input:synthetic#2", referenced);
    let lanes = std::slice::from_ref(&lane);
    let cache = LaneScanCache::new(&[], lanes);
    let unresolved = |_: &str| -> Option<&HashMap<u16, String>> { None };
    let mut losses = Vec::new();
    report_assumed_spline_lists(lanes, &cache, &unresolved, &mut losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        SldprtLossCode::SketchSplineListClassAssumed.kind()
    );
    assert!(
        losses[0].message.contains(&record.to_string()),
        "{}",
        losses[0].message
    );
    let other = HashMap::from([(1u16, "moOtherObject_c".to_owned())]);
    let resolved = |_: &str| -> Option<&HashMap<u16, String>> { Some(&other) };
    let mut losses = Vec::new();
    report_assumed_spline_lists(lanes, &cache, &resolved, &mut losses);
    assert!(losses.is_empty());
}

/// A lane that holds the payload, with no other record.
fn lane_with_payload(id: &str, payload: Vec<u8>) -> FeatureInputLane {
    FeatureInputLane {
        id: id.into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}
