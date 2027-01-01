// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, TAU};

use super::edge_chart_range;
use crate::brep::dense::RecordKind;
use crate::sab::{Record, Token};

fn record(name: &str, tokens: Vec<Token>) -> Record {
    Record {
        index: 0,
        name: name.into(),
        tokens: tokens.into(),
        offset: 0,
        len: 0,
    }
}

fn edge([first, last]: [f64; 2]) -> Record {
    record(
        "edge",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(1),
            Token::Double(first),
            Token::Ref(2),
            Token::Double(last),
            Token::Ref(-1),
            Token::Ref(3),
            Token::False,
        ],
    )
}

fn range_on(stored: [f64; 2], kind: RecordKind, curve: &Record) -> ([f64; 2], bool) {
    let range = edge_chart_range(&edge(stored), Some((kind, curve))).unwrap();
    (range.ends, range.computed)
}

/// An ellipse about the z axis whose first semiaxis is `major` and whose
/// second is `ratio` times as long.
fn ellipse(ratio: f64) -> Record {
    record(
        "ellipse",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([0.0; 3]),
            Token::Vector3([0.0, 0.0, 1.0]),
            Token::Vector3([2.0, 0.0, 0.0]),
            Token::Double(ratio),
        ],
    )
}

#[test]
fn an_edge_range_is_computed_unless_it_moves_by_whole_turns() {
    let line = record(
        "straight",
        vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Position([0.0; 3]),
            Token::Vector3([3.0, 4.0, 0.0]),
        ],
    );
    assert_eq!(
        range_on([1.0, 2.0], RecordKind::Straight, &line),
        ([50.0, 100.0], true)
    );
    let quarter = [0.0, FRAC_PI_2];
    for conic in [ellipse(1.0), ellipse(0.5)] {
        assert_eq!(
            range_on(quarter, RecordKind::Ellipse, &conic),
            (quarter, false)
        );
        let (moved, computed) = range_on([TAU, TAU + 1.0], RecordKind::Ellipse, &conic);
        assert!(moved[0].abs() < 1e-12 && (moved[1] - 1.0).abs() < 1e-12);
        assert!(!computed);
    }
    let (turned, computed) = range_on([FRAC_PI_2, TAU / 2.0], RecordKind::Ellipse, &ellipse(2.0));
    assert!(turned[0].abs() < 1e-12 && (turned[1] - FRAC_PI_2).abs() < 1e-12);
    assert!(computed);
}
