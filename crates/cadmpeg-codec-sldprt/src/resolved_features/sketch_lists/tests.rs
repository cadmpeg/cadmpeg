use super::*;
use crate::test_support::records::feature_lane;
use crate::test_support::sketch_records::coded_point_record;
use crate::test_support::sketch_records::{sketch_record_head, spline_record};
use cadmpeg_test_support::bytes::push_fields;

const EPS_ELLIPSE_TEST: f64 = 1.0e-9;

fn point(out: &mut Vec<u8>, u: f64, v: f64) -> usize {
    coded_point_record(out, 1, u, v)
}

fn curve(out: &mut Vec<u8>, start: u16, end: u16, sense: i32, center: Option<u16>) -> usize {
    let at = out.len();
    sketch_record_head(out);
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

fn millimetres(point: [f64; 2]) -> Option<Point2> {
    scaled(point, 1.0)
}

fn scaled(point: [f64; 2], v_sign: f64) -> Option<Point2> {
    let (u, v) = (point[0] * 1000.0, v_sign * point[1] * 1000.0);
    (u.is_finite() && v.is_finite()).then_some(Point2::new(u, v))
}

fn read(
    payload: &[u8],
    offset: usize,
    project: &impl Fn([f64; 2]) -> Option<Point2>,
) -> Option<Result<ListedEntity, ChordConflict>> {
    let lists = SketchRecordLists::new(payload);
    listed_entity(
        payload,
        &lists,
        offset,
        &|_| true,
        project,
        ChordTest::Required,
        None,
    )
}

#[test]
fn a_curve_indexing_a_point_record_of_another_object_gives_no_entity() {
    let sample = sample();
    let lists = SketchRecordLists::new(&sample.payload);
    let outside = sample.points[2];
    let owns = |at: usize| at != outside;
    for offset in [sample.line, sample.arc] {
        assert_eq!(
            listed_entity(
                &sample.payload,
                &lists,
                offset,
                &owns,
                &millimetres,
                ChordTest::Required,
                None
            ),
            None
        );
    }
    assert!(listed_entity(
        &sample.payload,
        &lists,
        sample.circle,
        &owns,
        &millimetres,
        ChordTest::Required,
        None
    )
    .is_some_and(|read| read.is_ok()));
}

fn spline_sample(knots: &[f64], weights: u32) -> (Vec<u8>, [usize; 3], usize) {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let points = [
        point(&mut payload, 0.0, 0.0),
        point(&mut payload, 0.01, 0.01),
        point(&mut payload, 0.02, 0.0),
    ];
    payload.extend_from_slice(&0u32.to_le_bytes());
    let record = spline_record(
        &mut payload,
        &[0, 1, 2],
        knots,
        &[[0.0, 0.0, 0.0], [0.01, 0.02, 0.0], [0.02, 0.0, 0.0]],
        weights,
    );
    (payload, points, record)
}

fn spline_conflict(payload: &[u8], record: usize) -> &'static str {
    match read(payload, record, &millimetres) {
        Some(Err(ChordConflict::SplineUnread(reason))) => reason,
        other => panic!("the spline record read as {other:?}"),
    }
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

/// `docs/formats/sldprt.md` §2.3 gives the words that can stand before the knots of a spline.
#[test]
fn a_spline_reads_with_each_word_that_the_layout_admits_before_its_knots() {
    let (mut payload, _, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let ends = [(-1000.0_f64).to_le_bytes(); 2].concat();
    let ends = memchr::memmem::find(&payload, &ends).unwrap();
    let word = ends + 16 + 8;
    assert_eq!(payload[word..word + 4], 9_u32.to_le_bytes());
    for admitted in [1_u32, 9, 11, 13, 15] {
        payload[word..word + 4].copy_from_slice(&admitted.to_le_bytes());
        let spline = read(&payload, record, &millimetres);
        assert!(matches!(spline, Some(Ok(_))), "{admitted}");
    }
    for other in [0_u32, 7] {
        payload[word..word + 4].copy_from_slice(&other.to_le_bytes());
        assert!(spline_conflict(&payload, record).contains("1, 9, 11, 13 or 15"));
    }
}

fn head_word(payload: &mut [u8], at: usize, word: u16) {
    payload[at + head::SCHEMA..at + head::SCHEMA + 2].copy_from_slice(&word.to_le_bytes());
}

fn point_list(payload: &mut Vec<u8>) {
    header(payload, 2);
    point(payload, 0.0, 0.0);
    point(payload, 1.0, 0.0);
    payload.extend_from_slice(&0u32.to_le_bytes());
}

#[test]
fn a_lane_whose_curve_record_heads_19_00_charges_the_unread_head_loss() {
    let mut payload = vec![0; 7];
    point_list(&mut payload);
    let unread = curve(&mut payload, 0, 1, 0, None);
    head_word(&mut payload, unread, 0x19);
    let lane = feature_lane("sldprt:feature-input:synthetic#1", payload);
    let lanes = std::slice::from_ref(&lane);
    let cache = LaneScanCache::new(&[], lanes);
    let mut losses = Vec::new();
    report_unread_records(lanes, &cache, &|_| None, &mut losses);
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

/// The words before a projected point record that stands among the curves can
/// have the form of a header of one record. The curves after it keep the point
/// records of their sketch.
#[test]
fn a_projected_record_among_the_curves_opens_no_list() {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let points = [
        point(&mut payload, 0.0, 0.0),
        point(&mut payload, 0.01, 0.0),
        point(&mut payload, 0.0, 0.01),
    ];
    payload.extend_from_slice(&0u32.to_le_bytes());
    curve(&mut payload, 1, 2, 0, None);
    // A helper point, at which the first run of curves ends.
    point(&mut payload, 0.0, 0.0);
    header(&mut payload, 1);
    let projected = point(&mut payload, 0.0, 0.0);
    payload[projected + 35..projected + 37].copy_from_slice(&[0x41, 0x9d]);
    let last = curve(&mut payload, 0, 2, 0, None);
    let lists = SketchRecordLists::new(&payload);
    let Some(ListedRecord::Curve { sketch, .. }) = lists.record(last) else {
        panic!("a listed curve")
    };
    assert_eq!(sketch.point(2), Some(points[2]));
}

/// Three spatial point records and a spline of degree 2 through them, whose
/// middle control point has the height `height`.
fn spatial_spline_sample(height: f64) -> (Vec<u8>, [usize; 3], usize) {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let places = [[0.0, 0.0, 0.01], [0.01, 0.01, 0.03], [0.02, 0.0, 0.01]];
    let mut points = [0; 3];
    for (index, place) in places.into_iter().enumerate() {
        points[index] = payload.len();
        sketch_record_head(&mut payload);
        payload.extend(0x0e_u16.to_le_bytes());
        payload.extend(place.iter().flat_map(|value: &f64| value.to_le_bytes()));
        if index < 2 {
            payload.extend(u32::try_from(index + 2).unwrap().to_le_bytes());
        }
    }
    payload.extend(1u32.to_le_bytes());
    payload.extend([0; 2]);
    payload.extend(24u32.to_le_bytes());
    payload.extend(5u32.to_le_bytes());
    let poles = [[0.0, 0.0, 0.01], [0.01, 0.02, height], [0.02, 0.0, 0.01]];
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let record = spline_record(&mut payload, &[0, 1, 2], &knots, &poles, 0);
    (payload, points, record)
}

#[test]
fn a_spline_record_of_a_spatial_sketch_is_a_space_curve() {
    let (payload, points, record) = spatial_spline_sample(0.05);
    let lists = SketchRecordLists::new(&payload);
    let read = spatial_spline(&payload, &lists, record, None);
    let (curve, ends) = read.expect("a spatial spline").expect("the spline reads");
    assert_eq!(ends, [points[0], points[2]]);
    assert_eq!(curve.degree(), 2);
    assert_eq!(spline_failure(&payload, &lists, record, None), None);
    // The curve then misses its middle fit point.
    let (payload, _, record) = spatial_spline_sample(0.01);
    let lists = SketchRecordLists::new(&payload);
    let reason = spline_failure(&payload, &lists, record, None);
    assert_eq!(reason, Some("the curve passes off a fit point record"));
}

#[test]
fn a_spatial_spline_with_the_curve_type_of_an_arc_is_a_spline() {
    let (mut payload, points, record) = spatial_spline_sample(0.05);
    payload[record + 80..record + 84].copy_from_slice(&[1, 0, 0, 0]);
    payload[record + 84..record + 86].copy_from_slice(&[0xff, 0xff]);
    let lists = SketchRecordLists::new(&payload);
    let Some(SpatialForm::Spline(Ok((_, ends)))) = spatial_form(&payload, &lists, record) else {
        panic!("a spline")
    };
    assert_eq!(ends, [points[0], points[2]]);
    assert!(spatial_arc(&payload, record).is_some());
}

/// A line record of selector `5` and value `0` joins the point records at its
/// endpoint indices where other curves of the sketch end on both.
#[test]
fn a_helper_line_of_value_zero_joins_points_where_curves_end() {
    let Sample {
        mut payload, line, ..
    } = sample();
    let kind = line + kind_offset(&payload, line);
    payload[kind..kind + 4].copy_from_slice(&0u32.to_le_bytes());
    payload[line + 37..line + 39].copy_from_slice(&5u16.to_le_bytes());
    let joined = read(&payload, line, &millimetres).unwrap().unwrap();
    assert!(matches!(
        joined.geometry.definition(),
        SketchGeometryDefinition::Line { start, end }
            if (start.u, end.v) == (10.0, 10.0)
    ));
    let mut free = payload.clone();
    free[line + 64..line + 66].copy_from_slice(&0u16.to_le_bytes());
    assert_eq!(
        read(&free, line, &millimetres),
        Some(Err(ChordConflict::OpenSelector))
    );
    payload[kind..kind + 4].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        read(&payload, line, &millimetres),
        Some(Err(ChordConflict::OpenSelector))
    );
}

#[test]
fn a_curve_record_of_a_deleted_entity_or_an_absent_copy_is_a_helper() {
    let Sample {
        mut payload, line, ..
    } = sample();
    let mut helper = |selector: u16| {
        payload[line + SELECTOR..line + SELECTOR + 2].copy_from_slice(&selector.to_le_bytes());
        helper_record(&payload, &SketchRecordLists::new(&payload), line, None)
    };
    for selector in [1, 9] {
        assert_eq!(helper(selector), Some(Helper::Stated), "{selector}");
    }
    for selector in [0, 5, 13, 69, 133, 261, 325] {
        assert_eq!(helper(selector), Some(Helper::Deleted), "{selector}");
    }
    for selector in [4, 12, 65, 68, 132, 260] {
        assert_eq!(helper(selector), None, "{selector}");
    }
}

/// The u32 after a 48-byte head is `0` for a line that names its points otherwise.
#[test]
fn a_line_with_a_short_head_is_no_helper_line() {
    let mut payload = vec![0; 160];
    let mut put = |at: usize, bytes: &[u8]| payload[at..at + bytes.len()].copy_from_slice(bytes);
    put(head48::TAG, &head48::TAG_VALUE);
    put(head48::SCHEMA, &head48::SCHEMA_VALUE.to_le_bytes());
    put(
        head48::ATTRIBUTE_WORD,
        &head48::ATTRIBUTE_WORD_VALUE.to_le_bytes(),
    );
    put(head48::LOCUS, &[0x04, 0x00, 0x02, 0x00]);
    put(head48::SELECTOR, &5_u16.to_le_bytes());
    put(head48::UNIT, &head48::UNIT_VALUE.to_le_bytes());
    let starts = field_starts(&payload, 0)
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let fields = starts[0];
    payload[fields..fields + 4].copy_from_slice(&[1, 0, 2, 0]);
    payload[fields + MINUS_ONE..fields + MINUS_ONE + 8].copy_from_slice(&F64_MINUS_ONE);
    assert_eq!(RecordHead::at(&payload, 0).form, HeadForm::Head48);
    assert_eq!(record_selector(&payload, 0), Some(5));
    assert_eq!(curve_fields(&payload, 0), Some(fields));
    assert_eq!(helper_line(&payload, 0), None);
}

fn spline_through(places: &[[f64; 2]], fit: &[u16], knots: &[f64], poles: &[[f64; 3]]) -> Vec<u8> {
    let mut payload = vec![0; 7];
    header(&mut payload, u32::try_from(places.len()).unwrap());
    for [u, v] in places {
        point(&mut payload, *u, *v);
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    spline_record(&mut payload, fit, knots, poles, 0);
    payload
}

fn last_curve(payload: &[u8]) -> usize {
    let lists = SketchRecordLists::new(payload);
    lists.curves_in(0..usize::MAX).last().expect("a curve")
}

/// The curve ((t - 1/32)(t - 1/2), (t - 1/32)/100) m passes through the origin
/// at t = 1/32, and near it at t = 1/2.
#[test]
fn a_fit_point_that_a_spline_passes_fast_is_on_the_spline() {
    let poles = [
        [0.015_625, -0.000_312_5, 0.0],
        [-0.25, 0.004_687_5, 0.0],
        [0.484_375, 0.009_687_5, 0.0],
    ];
    let [[a, b, _], _, [c, d, _]] = poles;
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let payload = spline_through(&[[a, b], [0.0, 0.0], [c, d]], &[0, 1, 2], &knots, &poles);
    let entity = read(&payload, last_curve(&payload), &millimetres);
    assert!(matches!(entity, Some(Ok(_))), "{entity:?}");
}

/// `docs/formats/sldprt.md` §2.3: the ends of a spline can trim a longer curve. The curve
/// (t, t (1 - t)) / 10 m passes (0.025, 0.018 75) at t = 1/4 and (0.05, 0.025) at t = 1/2.
#[test]
fn the_endpoints_of_a_spline_trim_a_longer_curve() {
    let poles = [[0.0, 0.0, 0.0], [0.05, 0.05, 0.0], [0.1, 0.0, 0.0]];
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let ends = [[0.025, 0.018_75], [0.05, 0.025]];
    let read = |places: &[[f64; 2]]| {
        let payload = spline_through(places, &[0, 1], &knots, &poles);
        read(&payload, last_curve(&payload), &millimetres)
    };
    let Some(Ok(entity)) = read(&ends) else {
        panic!("a trimmed spline");
    };
    let SketchGeometryDefinition::Nurbs { curve } = entity.geometry.definition() else {
        panic!("a spline");
    };
    let PcurveNurbsPoles::Polynomial { points } = curve.pole_rows() else {
        panic!("no weights");
    };
    let expected = [[25.0, 18.75], [37.5, 25.0], [50.0, 25.0]];
    assert_eq!(points.len(), expected.len());
    for (point, [u, v]) in points.iter().zip(expected) {
        let point = point.get();
        assert!((point.u - u).hypot(point.v - v) < 1e-5, "{points:?}");
    }
    let [start, end] = ends;
    let off = [[start, [0.05, 0.026]], [end, start]];
    for places in off {
        let Some(Err(ChordConflict::SplineUnread(reason))) = read(&places) else {
            panic!("no part of the curve");
        };
        assert!(reason.contains("ends off"));
    }
}

/// `docs/formats/sldprt.md` §2.3: an end of a longer curve can stand up to 1 µm off it. The record
/// then ends at the nearest place, and a loss names the assumption.
#[test]
fn a_spline_ends_at_the_nearest_place_to_a_point_just_off_it() {
    let poles = [[0.0, 0.0, 0.0], [0.05, 0.05, 0.0], [0.1, 0.0, 0.0]];
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let assumed = SldprtLossCode::SketchSplineEndAssumed.kind();
    for (off, near) in [(0.0, false), (4.0e-7, true)] {
        let places = [[0.025, 0.018_75], [0.05, 0.025 + off]];
        let payload = spline_through(&places, &[0, 1], &knots, &poles);
        let record = last_curve(&payload);
        let Some(Ok(entity)) = read(&payload, record, &millimetres) else {
            panic!("a trimmed spline");
        };
        let [_, end] = entity.geometry.ends().expect("two ends");
        assert!((end.u - 50.0).hypot(end.v - 25.0) < 1e-5, "{end:?}");
        let lane = feature_lane("sldprt:feature-input:synthetic#1", payload);
        let lanes = std::slice::from_ref(&lane);
        let cache = LaneScanCache::new(&[], lanes);
        let mut losses = Vec::new();
        report_unread_records(lanes, &cache, &|_| None, &mut losses);
        assert_eq!(losses.iter().any(|loss| loss.code == assumed), near);
    }
}

/// `docs/formats/sldprt.md` §2.3: a spline whose record has no knots states its fit points alone.
#[test]
fn a_spline_without_knots_is_known_by_its_fit_points() {
    let places = [[0.0, 0.0], [0.03, 0.02], [0.04, 0.0]];
    let mut payload = spline_through(&places, &[0, 1, 2], &[], &[]);
    let record = last_curve(&payload);
    assert!(matches!(read(&payload, record, &millimetres), Some(Err(_))));
    let ends = [(-1000.0_f64).to_le_bytes(); 2].concat();
    let word = memchr::memmem::find(&payload, &ends).unwrap() + 24;
    payload[word..word + 4].copy_from_slice(&[0; 4]);
    let Some(Ok(entity)) = read(&payload, record, &millimetres) else {
        panic!("a spline");
    };
    let SketchGeometryDefinition::Interpolated { fit } = entity.geometry.definition() else {
        panic!("a spline without a curve");
    };
    let fit = fit.iter().map(|at| [at.get().u, at.get().v]);
    assert_eq!(
        fit.collect::<Vec<_>>(),
        [[0.0, 0.0], [30.0, 20.0], [40.0, 0.0]]
    );
    let lists = SketchRecordLists::new(&payload);
    assert_eq!(super::spline_failure(&payload, &lists, record, None), None);
}

/// `docs/formats/sldprt.md` §2.3: a spline record with a null list states no curve. With the
/// selector of a deleted entity it is a helper.
#[test]
fn a_deleted_spline_without_a_list_is_a_helper() {
    let places = [[0.0, 0.0], [0.04, 0.0]];
    for (kind, mark) in [(SPLINE_SENSE, 4_u16), (COUNTERCLOCKWISE, 0xffff)] {
        for (selector, expected) in [(5, Some(Helper::Deleted)), (4, None)] {
            let mut payload = spline_through(&places, &[0, 1], &[], &[]);
            let record = last_curve(&payload);
            let fields = record + CURRENT_FIELDS;
            payload[record + SELECTOR..record + SELECTOR + 2]
                .copy_from_slice(&u16::to_le_bytes(selector));
            payload[fields + SENSE..fields + SENSE + 4].copy_from_slice(&kind.to_le_bytes());
            payload.truncate(fields + SPLINE_LIST_MARK);
            payload.extend_from_slice(&mark.to_le_bytes());
            push_fields(&mut payload, "u16:0 00*8 f64:-1000.0 f64:-1000.0 00*124");
            let lists = SketchRecordLists::new(&payload);
            let helper = helper_record(&payload, &lists, record, None);
            assert_eq!(helper, expected, "{kind} {selector}");
        }
    }
}

/// A closed spline whose one endpoint point record stands away from its seam stays whole.
#[test]
fn a_closed_spline_with_one_endpoint_is_whole() {
    let poles = [
        [0.0, 0.0, 0.0],
        [0.03, 0.0, 0.0],
        [0.0, 0.03, 0.0],
        [0.0; 3],
    ];
    let knots = [0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0];
    let at = [0.011_25, 0.011_25];
    let payload = spline_through(&[at], &[0, 0], &knots, &poles);
    let entity = read(&payload, last_curve(&payload), &millimetres);
    let Some(Ok(entity)) = entity else {
        panic!("a closed spline: {entity:?}");
    };
    let SketchGeometryDefinition::Nurbs { curve } = entity.geometry.definition() else {
        panic!("a spline");
    };
    assert_eq!(curve.knots().to_vec(), knots);
}

/// `docs/formats/sldprt.md` §2.3: a spline can hold another value in place of the f64 `-1`, and a
/// line cannot.
#[test]
fn a_spline_with_a_value_in_place_of_minus_one_reads() {
    let (mut payload, _, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let value = record + CURRENT_FIELDS + MINUS_ONE;
    payload[value..value + 8].copy_from_slice(&0.0094_f64.to_le_bytes());
    let spline = read(&payload, record, &millimetres);
    assert!(matches!(spline, Some(Ok(_))), "{spline:?}");
    let lane = feature_lane("sldprt:feature-input:synthetic#1", payload.clone());
    let lanes = std::slice::from_ref(&lane);
    let cache = LaneScanCache::new(&[], lanes);
    let mut losses = Vec::new();
    report_unread_records(lanes, &cache, &|_| None, &mut losses);
    let codes = losses.iter().map(|loss| loss.code.clone());
    let assumed = SldprtLossCode::SketchSplineValueAssumed.kind();
    assert_eq!(codes.collect::<Vec<_>>(), [assumed]);
    let sense = record + CURRENT_FIELDS + SENSE;
    payload[sense..sense + 4].copy_from_slice(&[0; 4]);
    assert!(read(&payload, record, &millimetres).is_none());
}

/// The list and the handles of a spline can have class tags of the long form.
#[test]
fn a_spline_whose_list_has_a_long_class_tag_reads() {
    let (payload, _, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let list = record + CURRENT_FIELDS + SPLINE_POINT_LIST;
    let after = memchr::memmem::find(&payload, &(-1000.0_f64).to_le_bytes()).unwrap();
    let mut long = payload[..list].to_vec();
    push_fields(&mut long, "ff 7f 3f c2 00 80 u16:3");
    for slot in 0..3 {
        push_fields(
            &mut long,
            &format!("ff 7f 85 08 01 80 u16:{slot} i32:-1 u32:0"),
        );
    }
    push_fields(&mut long, "00*8");
    long.extend_from_slice(&payload[after..]);
    let spline = read(&long, record, &millimetres);
    assert!(matches!(spline, Some(Ok(_))), "{spline:?}");
}

/// `docs/formats/sldprt.md` §2.3: a style spline without knots is the Bézier curve of the point
/// records that its list names.
#[test]
fn a_style_spline_is_the_bezier_curve_of_its_control_points() {
    let places = [[0.0, 0.0], [0.03, 0.02], [0.01, 0.02], [0.04, 0.0]];
    let mut payload = vec![0; 7];
    header(&mut payload, 4);
    for [u, v] in places {
        point(&mut payload, u, v);
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    let record = spline_record(&mut payload, &[0, 2, 1, 3], &[], &[], 0);
    let sense = record + CURRENT_FIELDS + SENSE;
    payload[sense..sense + 4].copy_from_slice(&STYLE_SPLINE_SENSE.to_le_bytes());
    let ends = [(-1000.0_f64).to_le_bytes(); 2].concat();
    let after = memchr::memmem::find(&payload, &ends).unwrap() + 16;
    assert!(spline_conflict(&payload, record).contains("style spline"));
    payload.resize(after, 0);
    push_fields(&mut payload, "00*60 u16:1 00*40");
    let Some(Ok(entity)) = read(&payload, record, &millimetres) else {
        panic!("a style spline");
    };
    let SketchGeometryDefinition::Nurbs { curve } = entity.geometry.definition() else {
        panic!("a spline");
    };
    let PcurveNurbsPoles::Polynomial { points } = curve.pole_rows() else {
        panic!("no weights");
    };
    let points = points.iter().map(|point| [point.get().u, point.get().v]);
    let expected = [[0.0, 0.0], [10.0, 20.0], [30.0, 20.0], [40.0, 0.0]];
    for ([u, v], [x, y]) in points.zip(expected) {
        assert!((u - x).hypot(v - y) < 1e-9);
    }
    assert_eq!((curve.degree(), curve.knots().len()), (3, 8));
}

#[test]
fn a_spline_with_too_many_fit_points_for_its_spans_is_not_searched() {
    let count = 20_000u16;
    let poles = (0..count)
        .map(|index| [f64::from(index), 0.0, 0.0])
        .collect::<Vec<_>>();
    let mut knots = vec![0.0; 2];
    knots.extend((0..=count - 2).map(f64::from));
    knots.extend([f64::from(count - 2); 2]);
    let mut fit = vec![1; usize::from(count)];
    fit[0] = 0;
    fit[usize::from(count) - 1] = 2;
    let places = [[0.0, 0.0], [0.0, 1.0], [f64::from(count - 1), 0.0]];
    let payload = spline_through(&places, &fit, &knots, &poles);
    assert!(spline_conflict(&payload, last_curve(&payload)).contains("too many"));
}

#[test]
fn a_curve_with_one_end_word_after_its_centre_index_is_no_arc() {
    let Sample {
        mut payload, arc, ..
    } = sample();
    let second = arc + CURRENT_FIELDS + MINUS_TWO + 4;
    payload[second..second + 4].fill(0);
    assert_eq!(curve_form(&payload, arc), None);
    assert_eq!(framed_curve(&payload, arc), None);
}

#[test]
fn a_listed_line_between_points_at_one_place_is_a_degenerate_line() {
    use crate::loss::SldprtLossCode;
    use crate::resolved_features::profiles::{finalize_unread_marker_entities, HeldMarkerGeometry};
    use cadmpeg_test_support::ids::mint;

    let Sample {
        mut payload,
        points,
        line,
        ..
    } = sample();
    let second = points[2] + CURRENT_FIELDS + 2;
    payload.copy_within(
        points[1] + CURRENT_FIELDS + 2..points[1] + CURRENT_FIELDS + 18,
        second,
    );
    let Some(Ok(entity)) = read(&payload, line, &millimetres) else {
        panic!("the line record gives an entity");
    };
    assert_eq!(entity.endpoints, Some([points[1], points[2]]));
    let mut entities = vec![crate::design_read::sketches::SketchEntity::new(
        mint("synthetic:test:id#line"),
        mint("synthetic:test:id#sketch"),
        entity.geometry,
    )];
    let mut losses = Vec::new();
    finalize_unread_marker_entities(&mut entities, HeldMarkerGeometry::default(), &mut losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, SldprtLossCode::SketchLineDegenerate.kind());
}

#[test]
fn an_arc_whose_points_coincide_is_charged_as_degenerate() {
    use crate::loss::SldprtLossCode;
    use crate::resolved_features::profiles::{finalize_unread_marker_entities, HeldMarkerGeometry};
    use cadmpeg_test_support::ids::mint;

    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let points = [(); 3].map(|()| point(&mut payload, 0.01, 0.02));
    payload.extend_from_slice(&0_u32.to_le_bytes());
    let arc = curve(&mut payload, 1, 2, 1, Some(0));
    let circle = curve(&mut payload, 1, 1, 1, Some(0));
    for (offset, endpoints) in [(arc, Some([points[1], points[2]])), (circle, None)] {
        let Some(Ok(entity)) = read(&payload, offset, &millimetres) else {
            panic!("the arc record gives an entity");
        };
        assert_eq!(entity.endpoints, endpoints);
        assert_eq!(entity.center, Some(points[0]));
        let mut entities = vec![crate::design_read::sketches::SketchEntity::new(
            mint("synthetic:test:id#arc"),
            mint("synthetic:test:id#sketch"),
            entity.geometry,
        )];
        let mut losses = Vec::new();
        finalize_unread_marker_entities(&mut entities, HeldMarkerGeometry::default(), &mut losses);
        let codes = losses.iter().map(|loss| loss.code.clone());
        let degenerate = SldprtLossCode::SketchArcDegenerate.kind();
        assert_eq!(codes.collect::<Vec<_>>(), vec![degenerate]);
    }
}

#[test]
fn the_radii_at_the_ends_of_an_arc_agree_within_the_linear_resolution() {
    for (excess, arc_read) in [(5.0e-9, true), (2.0e-8, false)] {
        let mut payload = vec![0; 7];
        header(&mut payload, 3);
        point(&mut payload, 0.0, 0.0);
        point(&mut payload, 0.01, 0.0);
        point(&mut payload, 0.0, 0.01 + excess);
        payload.extend_from_slice(&0_u32.to_le_bytes());
        let arc = curve(&mut payload, 1, 2, 1, Some(0));
        let read = read(&payload, arc, &millimetres);
        assert_eq!(matches!(read, Some(Ok(_))), arc_read);
    }
}

/// A point record of mask `12 00` keeps its place in the point array although
/// its marker has no coordinates.
#[test]
fn a_line_ends_on_the_point_records_at_its_positions() {
    use crate::records::SketchInputKind;
    use crate::resolved_features::endpoints::coordinate_rosters::CoordinateRosters;
    use crate::resolved_features::endpoints::output_curve_endpoint_markers;
    use crate::test_support::sketch_records::lane_marker;
    use cadmpeg_core::decode::{index_from_u64, u64_from_index};

    let places = [
        [0.0, 0.0],
        [0.01, 0.0],
        [0.0, 0.0],
        [0.02, 0.0],
        [0.0, 0.02],
    ];
    let mut payload = vec![0; 7];
    header(&mut payload, 5);
    let points = places.map(|[u, v]| point(&mut payload, u, v));
    payload[points[2] + 64..points[2] + 66].copy_from_slice(&0x12u16.to_le_bytes());
    payload.extend_from_slice(&0u32.to_le_bytes());
    let mut helper = |start, end| {
        let at = curve(&mut payload, start, end, 0, None);
        let kind = at + kind_offset(&payload, at);
        payload[kind..kind + 4].copy_from_slice(&0u32.to_le_bytes());
        payload[at + SELECTOR..at + SELECTOR + 2].copy_from_slice(&5u16.to_le_bytes());
        at
    };
    let lines = [helper(1, 3), helper(3, 4), helper(1, 2), helper(3, 5)];

    let marker = |at: usize, kind, coordinates| {
        lane_marker(
            &at.to_string(),
            "feature",
            0,
            u64_from_index(at),
            kind,
            coordinates,
        )
    };
    let markers = points
        .iter()
        .zip(places)
        .map(|(&at, place)| {
            let place = (at != points[2]).then_some(place);
            marker(at, SketchInputKind::Point, place)
        })
        .chain(lines.map(|at| marker(at, SketchInputKind::LineOrCircle, None)))
        .collect::<Vec<_>>();
    let by_id = markers
        .iter()
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    let lists = SketchRecordLists::new(&payload);
    let rosters = CoordinateRosters::new(markers.iter().collect(), &lists);
    let ends = lines.map(|line| {
        let line = by_id[line.to_string().as_str()];
        output_curve_endpoint_markers(&payload, line, &by_id, &rosters)
            .into_iter()
            .map(|end| index_from_u64(end.offset()).unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(
        ends,
        [
            vec![points[1], points[3]],
            vec![points[3], points[4]],
            Vec::new(),
            Vec::new()
        ]
    );
    assert_eq!(
        [lines[2], lines[3]].map(|line| unresolved_handle_reason(&payload, &lists, line, None)),
        [SELECTOR_BIT_0_UNRESOLVED, "point-record-index-out-of-range"]
    );
}

/// Six point records and the record of an ellipse arc about the first, with
/// the sense `sense`: the four ends of its axes, then a point on it.
fn ellipse_sample(sense: i32, on: [f64; 2]) -> (Vec<u8>, [usize; 6], usize) {
    let mut payload = vec![0; 7];
    header(&mut payload, 6);
    let places = [
        [0.01, 0.0],
        [0.01, 0.002],
        [0.015, 0.0],
        [0.01, -0.002],
        [0.005, 0.0],
        on,
    ];
    let points = places.map(|[u, v]| point(&mut payload, u, v));
    payload.extend_from_slice(&0u32.to_le_bytes());
    let record = curve(&mut payload, 2, 5, sense, Some(0));
    let axes = record + 64 + CENTER + 2;
    for (index, axis) in [1_u16, 2, 3, 4].into_iter().enumerate() {
        payload[axes + 2 * index..axes + 2 * index + 2].copy_from_slice(&axis.to_le_bytes());
    }
    (payload, points, record)
}

#[test]
fn an_ellipse_record_names_its_center_and_the_ends_of_its_axes() {
    let on = [0.01, 0.002];
    for (sense, bounds) in [(1, [0.0, 0.5]), (-1, [0.5, 2.0])] {
        let (payload, points, record) = ellipse_sample(sense, on);
        let entity = read(&payload, record, &millimetres).unwrap().unwrap();
        assert_eq!(entity.center, Some(points[0]));
        assert!(entity.endpoints.is_some());
        let SketchGeometryDefinition::Ellipse {
            radii,
            bounds: read,
            ..
        } = entity.geometry.definition()
        else {
            panic!("an ellipse")
        };
        assert!((radii.major().get() - 5.0).abs() <= EPS_ELLIPSE_TEST);
        assert!((radii.minor().get() - 2.0).abs() <= EPS_ELLIPSE_TEST);
        let read = read
            .expect("an arc")
            .map(|bound| bound.get() / std::f64::consts::PI);
        assert!(
            (read[0] - bounds[0]).abs() <= EPS_ELLIPSE_TEST
                && (read[1] - bounds[1]).abs() <= EPS_ELLIPSE_TEST
        );
    }
    // The start is the end of a whole ellipse, which has no end.
    let (mut payload, _, record) = ellipse_sample(1, on);
    let start = record + 64;
    payload[start..start + 2].copy_from_slice(&5_u16.to_le_bytes());
    let whole = read(&payload, record, &millimetres).unwrap().unwrap();
    assert!(matches!(
        whole.geometry.definition(),
        SketchGeometryDefinition::Ellipse { bounds: None, .. }
    ));
    assert_eq!(whole.endpoints, None);
    let (payload, _, record) = ellipse_sample(1, [0.01, 0.003]);
    let off = read(&payload, record, &millimetres);
    assert_eq!(off, Some(Err(ChordConflict::Ellipse)));
}

/// A line handle counts the projected lines too. The arcs after the lines are no part of the run.
#[test]
fn the_line_records_of_a_sketch_include_the_projected_ones() {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let points = [
        point(&mut payload, 0.0, 0.0),
        point(&mut payload, 0.01, 0.0),
        point(&mut payload, 0.0, 0.01),
    ];
    header(&mut payload, 3);
    let first = curve(&mut payload, 1, 2, 0, None);
    payload.extend([0; 14]);
    let projected = point(&mut payload, 0.0, 0.0);
    payload[projected + 35..projected + 37].copy_from_slice(&[0x41, 0x9d]);
    let last = curve(&mut payload, 0, 2, 0, None);
    let arc = curve(&mut payload, 1, 2, 1, Some(0));
    let lines = Some(vec![first, projected, last]);
    assert_eq!(line_records(&payload, points[0]), lines);
    assert_eq!(line_records(&payload, arc), lines);
    assert_eq!(line_records(&payload, 3), None);
    // The count takes in the arc, so the run is not one of lines.
    payload[first - 14..first - 10].copy_from_slice(&4_u32.to_le_bytes());
    assert_eq!(line_records(&payload, points[0]), None);
}

/// `docs/formats/sldprt.md`, "Sketch objects": a point record of mask `10 00` or `5e 00` writes two
/// coordinates and keeps its place in the point array, and one of mask `5e 00` is a helper.
#[test]
fn a_point_array_holds_the_points_of_a_text_and_of_mask_10() {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let places = [[0.01, 0.02], [0.03, 0.0], [0.0, 0.04]];
    let points = places.map(|[u, v]| point(&mut payload, u, v));
    for (at, mask) in points.into_iter().zip([0x5e_u16, 0x10, 0x1e]) {
        payload[at + 64..at + 66].copy_from_slice(&mask.to_le_bytes());
    }
    payload.extend_from_slice(&0u32.to_le_bytes());
    let line = curve(&mut payload, 1, 2, 0, None);

    let lists = SketchRecordLists::new(&payload);
    let ends = [Some(points[1]), Some(points[2])];
    assert_eq!(lists.curve_points(&payload, line), Some(ends));
    for (at, place) in points.into_iter().zip(places) {
        assert_eq!(point_coordinates(&payload, at), Some(place));
    }
    let helpers = points.map(|at| helper_record(&payload, &lists, at, None));
    assert_eq!(helpers[0], Some(Helper::Stated));
    assert_eq!(helpers[1], helpers[2]);
}

/// `docs/formats/sldprt.md`, "Sketch objects": the object of a projected line can hold the records
/// of another sketch. The lines after it are lines of the sketch around it.
#[test]
fn a_line_after_the_object_of_a_projected_line_ends_on_the_points_of_its_own_sketch() {
    let mut payload = vec![0; 7];
    header(&mut payload, 3);
    let places = [[0.0, 0.0], [0.01, 0.0], [0.0, 0.01]];
    let points = places.map(|[u, v]| point(&mut payload, u, v));
    header(&mut payload, 3);
    let first = curve(&mut payload, 0, 1, 0, None);
    let projected = curve(&mut payload, 0, 0, 0, None);
    let object = projected + head::OBJECT_POINTER;
    payload[object..object + 2].copy_from_slice(&0x8021_u16.to_le_bytes());
    header(&mut payload, 2);
    let held = [[0.05, 0.0], [0.06, 0.0]].map(|[u, v]| point(&mut payload, u, v));
    header(&mut payload, 1);
    let inner = curve(&mut payload, 0, 1, 0, None);
    point(&mut payload, 0.07, 0.0);
    let last = curve(&mut payload, 1, 2, 0, None);
    let later = curve(&mut payload, 0, 1, 0, None);

    let lists = SketchRecordLists::new(&payload);
    let ends = |line, [a, b]: [usize; 2]| {
        assert_eq!(lists.curve_points(&payload, line), Some([Some(a), Some(b)]));
    };
    ends(first, [points[0], points[1]]);
    ends(inner, held);
    ends(last, [points[1], points[2]]);
    // The count of the lines leaves no place for another.
    ends(later, held);
}

#[test]
fn passing_handles_knot_span_exceeding_f64_max() {
    let spline = super::SplineRecord {
        degree: 1,
        knots: vec![-1.0e308, -1.0e308, 1.0e308, 1.0e308],
        poles: vec![[0.0, 0.0], [1.0, 0.0]],
        fit: Vec::new(),
    };
    let at = super::passing(&spline, [0.5, 0.0], -1.0e308, super::EPS_SPLINE_END_M)
        .expect("passing parameter on span wider than f64::MAX");
    assert!(at.is_finite(), "at={at}");
    assert!(at.abs() < 1.0e292, "expected parameter near 0, got {at}");
}

/// `docs/formats/sldprt.md` §2.3: a record of curve type `0` with a fit-point list is a spline.
#[test]
fn a_record_of_curve_type_0_with_a_fit_point_list_is_a_spline() {
    let (mut payload, _, record) = spline_sample(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0);
    let typed = read(&payload, record, &millimetres);
    let typed = typed.expect("a listed record").expect("a spline").geometry;
    let sense = record + CURRENT_FIELDS + SENSE;
    payload[sense..sense + 4].copy_from_slice(&0_i32.to_le_bytes());
    let untyped = read(&payload, record, &millimetres);
    assert_eq!(
        untyped
            .expect("a listed record")
            .expect("a spline")
            .geometry,
        typed
    );
}
