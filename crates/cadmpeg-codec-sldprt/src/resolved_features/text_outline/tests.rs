// SPDX-License-Identifier: Apache-2.0
use std::sync::Arc;

use super::{curves, LINE, SPLINE};
use crate::carchive::reader::{
    GlyphOutline, TextSize, WalkedCharFormat, WalkedCharacter, WalkedText,
};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;

/// The largest coordinate error, in millimetres.
const NEAR: f64 = 1.0e-9;

type Segment<'a> = (u32, &'a [[f64; 2]]);

fn outline(loops: &[&[Segment<'_>]]) -> GlyphOutline {
    let mut outline = GlyphOutline::default();
    for segments in loops {
        outline
            .loop_segment_counts
            .push(u32::try_from(segments.len()).unwrap());
        for (kind, points) in *segments {
            outline.segment_kinds.push(*kind);
            outline
                .segment_point_counts
                .push(u32::try_from(points.len()).unwrap());
            outline
                .points
                .extend(points.iter().map(|&[x, y]| [x, y, 0.0]));
        }
    }
    outline
}

fn text(outline: GlyphOutline, characters: Vec<WalkedCharacter>) -> WalkedText {
    WalkedText {
        outline: Arc::new(outline),
        characters,
        at: 0,
        content: "A".to_owned(),
        position: [0.0; 3],
        format: None,
        on_path: true,
    }
}

fn character(position: [f64; 2], loops: u32, normal: [f64; 2]) -> WalkedCharacter {
    WalkedCharacter {
        position: [position[0], position[1], 0.0],
        loops,
        normal: [normal[0], normal[1], 0.0],
    }
}

/// The curves of `text` among the texts `walked`, from metres to millimetres.
fn read_among(text: &WalkedText, walked: &[WalkedText]) -> Option<Vec<Vec<PlanarCurve>>> {
    curves(text, walked, &|[x, y]| {
        Some(Point2::new(1000.0 * x, 1000.0 * y))
    })
}

fn read(text: &WalkedText) -> Option<Vec<Vec<PlanarCurve>>> {
    read_among(text, std::slice::from_ref(text))
}

/// An arc-like segment from `[1, 0]` to `[0, 0]` over the x axis.
const BOW: [[f64; 2]; 5] = [
    [1.0, 0.0],
    [0.75, 0.375],
    [0.5, 0.5],
    [0.25, 0.375],
    [0.0, 0.0],
];

const BASE: [[f64; 2]; 2] = [[0.0, 0.0], [1.0, 0.0]];

fn assert_near(a: Point2, [u, v]: [f64; 2]) {
    assert!((a.u - u).abs() <= NEAR, "{a:?} is not {u}, {v}");
    assert!((a.v - v).abs() <= NEAR, "{a:?} is not {u}, {v}");
}

/// The point at `at` of the B-spline of `degree` with `knots` and `poles`, by
/// de Boor's rule.
fn point_at(degree: usize, knots: &[f64], poles: &[[f64; 2]], at: f64) -> [f64; 2] {
    let mut span = degree;
    while span + 1 < poles.len() && knots[span + 1] <= at {
        span += 1;
    }
    let first = span - degree;
    let mut row = poles[first..=span].to_vec();
    for level in 1..=degree {
        for index in (level..=degree).rev() {
            let (low, high) = (knots[first + index], knots[span + 1 + index - level]);
            let factor = (at - low) / (high - low);
            let before = row[index - 1];
            let own = row[index];
            row[index] =
                std::array::from_fn(|axis| (1.0 - factor) * before[axis] + factor * own[axis]);
        }
    }
    row[degree]
}

/// The knots and poles of the derivative of a B-spline of `degree`.
fn derivative(degree: u32, knots: &[f64], poles: &[[f64; 2]]) -> (Vec<f64>, Vec<[f64; 2]>) {
    let width = usize::try_from(degree).unwrap();
    let steps = poles
        .windows(2)
        .enumerate()
        .map(|(index, pair)| {
            let scale = f64::from(degree) / (knots[index + 1 + width] - knots[index + 1]);
            std::array::from_fn(|axis| scale * (pair[1][axis] - pair[0][axis]))
        })
        .collect();
    (knots[1..knots.len() - 1].to_vec(), steps)
}

/// The point and the second derivative of a cubic curve at `at`.
fn evaluate(curve: &PcurveNurbs, at: f64) -> (Point2, [f64; 2]) {
    let knots = curve.knots().to_vec();
    let poles = curve
        .control_points()
        .into_iter()
        .map(|point| [point.get().u, point.get().v])
        .collect::<Vec<_>>();
    let (first_knots, first) = derivative(3, &knots, &poles);
    let (second_knots, second) = derivative(2, &first_knots, &first);
    let [u, v] = point_at(3, &knots, &poles, at);
    (Point2::new(u, v), point_at(1, &second_knots, &second, at))
}

#[test]
fn a_line_and_a_curved_segment_close_one_loop() {
    let text = text(
        outline(&[&[(LINE, &BASE), (SPLINE, &BOW)]]),
        vec![character([2.0, 3.0], 1, [0.0, 1.0])],
    );
    let loops = read(&text).expect("a closed loop");
    let [curves] = loops.as_slice() else {
        panic!("one loop: {loops:?}")
    };
    let [PlanarCurve::Line { start, end }, PlanarCurve::Nurbs(curve)] = curves.as_slice() else {
        panic!("a line and a spline: {curves:?}")
    };
    assert_near(start.get(), [2000.0, 3000.0]);
    assert_near(end.get(), [3000.0, 3000.0]);
    // One knot at each point, at its chord length from the first.
    let mut length = 0.0;
    let mut lengths = vec![0.0];
    for pair in BOW.windows(2) {
        length += 1000.0 * (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]);
        lengths.push(length);
    }
    assert_eq!(curve.degree(), 3);
    assert_eq!(curve.control_points().len(), BOW.len() + 2);
    for (&at, [x, y]) in lengths.iter().zip(BOW) {
        let (point, _) = evaluate(curve, at);
        assert_near(point, [1000.0 * (x + 2.0), 1000.0 * (y + 3.0)]);
    }
    // The ends have no curvature, and the middle of the bow has.
    for at in [0.0, length] {
        let (_, second) = evaluate(curve, at);
        assert!(second[0].hypot(second[1]) <= 1.0e-12, "{second:?}");
    }
    let (_, middle) = evaluate(curve, lengths[2]);
    assert!(middle[1] < -1.0e-4, "{middle:?}");
}

#[test]
fn a_letter_with_a_hole_keeps_two_loops_in_stored_order() {
    let outer = [[0.0, 0.0], [4.0, 0.0], [0.0, 4.0]];
    let inner = [[1.0, 1.0], [1.0, 2.0], [2.0, 1.0]];
    let sides = |p: [[f64; 2]; 3]| [[p[0], p[1]], [p[1], p[2]], [p[2], p[0]]];
    let (outer, inner) = (sides(outer), sides(inner));
    let outer = outer.iter().map(|side| (LINE, side.as_slice()));
    let inner = inner.iter().map(|side| (LINE, side.as_slice()));
    let (outer, inner) = (outer.collect::<Vec<_>>(), inner.collect::<Vec<_>>());
    let text = text(
        outline(&[&outer, &inner]),
        vec![character([0.0, 0.0], 2, [0.0, 1.0])],
    );
    let loops = read(&text).expect("two closed loops");
    assert_eq!(loops.iter().map(Vec::len).collect::<Vec<_>>(), [3, 3]);
    let PlanarCurve::Line { start, .. } = &loops[1][0] else {
        panic!("a line")
    };
    assert_near(start.get(), [1000.0, 1000.0]);
}

#[test]
fn a_turned_character_moves_its_stored_points_without_turning_them() {
    // The points of a character whose baseline runs along +y are stored
    // turned: a character moves them and its normal does not.
    let turned = [[0.0, 0.0], [0.0, 1.0]];
    let back = [[0.0, 1.0], [-1.0, 0.5], [0.0, 0.0]];
    let text = text(
        outline(&[&[(LINE, &turned), (SPLINE, &back)]]),
        vec![
            character([9.0, 9.0], 0, [-1.0, 0.0]),
            character([5.0, 1.0], 1, [-1.0, 0.0]),
        ],
    );
    let loops = read(&text).expect("a closed loop");
    let PlanarCurve::Line { start, end } = &loops[0][0] else {
        panic!("a line")
    };
    assert_near(start.get(), [5000.0, 1000.0]);
    assert_near(end.get(), [5000.0, 2000.0]);
}

#[test]
fn an_outline_the_record_leaves_open_states_no_curve() {
    let closed: &[Segment<'_>] = &[(LINE, &BASE), (SPLINE, &BOW)];
    let one = || vec![character([0.0, 0.0], 1, [0.0, 1.0])];
    assert!(read(&text(outline(&[closed]), one())).is_some());
    let short = [[1.0, 0.0], [0.5, 0.5], [0.0, 0.25]];
    let repeated = [[1.0, 0.0], [1.0, 0.0], [0.0, 0.0]];
    let refused: [(&str, GlyphOutline, Vec<WalkedCharacter>); 8] = [
        (
            "a loop that does not close",
            outline(&[&[(LINE, &BASE), (SPLINE, &short)]]),
            one(),
        ),
        (
            "an unknown segment kind",
            outline(&[&[(LINE, &BASE), (3, &BOW)]]),
            one(),
        ),
        (
            "a line of more than two points",
            outline(&[&[(LINE, &BASE), (LINE, &BOW)]]),
            one(),
        ),
        (
            "a spline of two points",
            outline(&[&[(LINE, &BASE), (SPLINE, &[BASE[1], BASE[0]])]]),
            one(),
        ),
        (
            "two equal neighbors",
            outline(&[&[(LINE, &BASE), (SPLINE, &repeated)]]),
            one(),
        ),
        ("no character", outline(&[closed]), Vec::new()),
        (
            "fewer loops than the characters count",
            outline(&[closed]),
            vec![character([0.0, 0.0], 2, [0.0, 1.0])],
        ),
        ("no loop", GlyphOutline::default(), one()),
    ];
    for (reason, outline, characters) in refused {
        assert_eq!(read(&text(outline, characters)), None, "{reason}");
    }
    let mut raised = text(outline(&[closed]), one());
    raised.characters[0].position[2] = 1.0;
    assert_eq!(read(&raised), None);
}

#[test]
fn a_text_that_is_not_on_a_path_states_no_curve() {
    let mut text = text(
        outline(&[&[(LINE, &BASE), (SPLINE, &BOW)]]),
        vec![character([2.0, 3.0], 1, [0.0, 1.0])],
    );
    assert!(read(&text).is_some());
    text.on_path = false;
    assert_eq!(read(&text), None);
}

#[test]
fn texts_of_different_content_that_share_a_format_state_no_curve() {
    let format = WalkedCharFormat {
        outline: Arc::default(),
        at: 7,
        font: "Font A".to_owned(),
        size: TextSize::CapHeight(1.0),
    };
    let mut first = text(
        outline(&[&[(LINE, &BASE), (SPLINE, &BOW)]]),
        vec![character([0.0, 0.0], 1, [0.0, 1.0])],
    );
    first.format = Some(format);
    let mut second = first.clone();
    let same = [first.clone(), second.clone()];
    assert!(read_among(&first, &same).is_some());
    second.content = "B".to_owned();
    let other = [first.clone(), second.clone()];
    assert_eq!(read_among(&first, &other), None);
    assert_eq!(read_among(&second, &other), None);
}
