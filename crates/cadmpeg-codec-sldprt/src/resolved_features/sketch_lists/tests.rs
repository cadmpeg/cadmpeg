use super::*;
use crate::test_support::records::feature_lane;
use crate::test_support::sketch_records::coded_point_record;
use crate::test_support::sketch_records::sketch_record_head;

/// Agreement of computed lengths and angles.
const EPS_TEST: f64 = 1.0e-12;

fn point(out: &mut Vec<u8>, u: f64, v: f64) -> usize {
    coded_point_record(out, 1, u, v)
}

/// A curve record: endpoint indices, a u32, f64 `-1`, the sense word, and for
/// an arc the centre index and four i32 `-2`.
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
    sketch_record_head(out);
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

/// The reason [`read`] gives a spline record of `payload` at `record`.
fn spline_conflict(payload: &[u8], record: usize) -> &'static str {
    match read(payload, record, &millimetres) {
        Some(Err(ChordConflict::SplineUnread(reason))) => reason,
        other => panic!("the spline record read as {other:?}"),
    }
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

/// The lane that holds such a record charges the loss naming the record and
/// its head word.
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
