// SPDX-License-Identifier: Apache-2.0
//! Declared B-rep counts are bounded by the input that follows them.

use cadmpeg_core::CodecError;

use super::super::geometry_records::{
    normalize_periodic_surface, read_curve, read_curve2d, read_knots, read_surface,
};
use super::super::record_source::{BinaryCursor, TextLexer};
use super::super::TextCurve2d;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FinitePoint3;

const ABOVE_A_MILLION: usize = 1_000_001;

fn text_section(following: usize) -> Vec<&'static str> {
    let mut tokens = vec!["TShapes", "1000001"];
    tokens.resize(2 + following, "Ve");
    tokens
}

fn binary_section(following: usize) -> Vec<u8> {
    let mut bytes = b"TShapes 1000001\n".to_vec();
    bytes.resize(bytes.len() + following, 0);
    bytes
}

fn is_malformed(error: &CodecError, message: &str) -> bool {
    matches!(error, CodecError::Malformed(text) if text.contains(message))
}

#[test]
fn text_section_count_that_its_tokens_hold_is_read() {
    let tokens = text_section(ABOVE_A_MILLION);
    assert_eq!(
        TextLexer::new(&tokens.join(" "))
            .section("TShapes")
            .expect("count fits its tokens"),
        ABOVE_A_MILLION
    );
}

#[test]
fn text_section_count_past_its_tokens_is_malformed() {
    let tokens = text_section(ABOVE_A_MILLION - 1);
    let error = TextLexer::new(&tokens.join(" "))
        .section("TShapes")
        .expect_err("count past its tokens");
    assert!(
        is_malformed(&error, "TShapes count exceeds remaining input"),
        "{error}"
    );
}

#[test]
fn binary_section_count_that_its_bytes_hold_is_read() {
    let bytes = binary_section(ABOVE_A_MILLION);
    let mut cursor = BinaryCursor::new(&bytes);
    assert_eq!(
        cursor
            .section_count("TShapes")
            .expect("count fits its bytes"),
        ABOVE_A_MILLION
    );
}

#[test]
fn binary_section_count_past_its_bytes_is_malformed() {
    let bytes = binary_section(ABOVE_A_MILLION - 1);
    let mut cursor = BinaryCursor::new(&bytes);
    let error = cursor
        .section_count("TShapes")
        .expect_err("count past its bytes");
    assert!(
        is_malformed(&error, "binary TShapes count exceeds remaining input"),
        "{error}"
    );
}

#[test]
fn binary_element_count_is_bounded_by_element_size() {
    let declared = i32::try_from(ABOVE_A_MILLION).unwrap();
    let mut fits = declared.to_le_bytes().to_vec();
    fits.resize(4 + 4 * ABOVE_A_MILLION, 0);
    let mut cursor = BinaryCursor::new(&fits);
    assert_eq!(
        cursor.count("node count", 4).expect("nodes fit"),
        ABOVE_A_MILLION
    );

    fits.truncate(fits.len() - 1);
    let mut cursor = BinaryCursor::new(&fits);
    let error = cursor.count("node count", 4).expect_err("nodes past input");
    assert!(
        is_malformed(&error, "node count exceeds remaining input"),
        "{error}"
    );
}

#[test]
fn text_element_count_is_bounded_by_element_size() {
    let fits = ["2", "0", "0", "0", "1", "1", "1"];
    assert_eq!(
        TextLexer::new(&fits.join(" "))
            .declared("node count", 3)
            .expect("two nodes of three tokens"),
        2
    );

    let error = TextLexer::new(&fits[..6].join(" "))
        .declared("node count", 3)
        .expect_err("two nodes past five tokens");
    assert!(
        is_malformed(&error, "node count exceeds remaining input"),
        "{error}"
    );
}

#[test]
fn binary_knots_number_at_most_their_maximum() {
    let mut bytes = Vec::new();
    for (knot, multiplicity) in [(0.0_f64, 2_i32), (0.5, 1), (1.0, 2)] {
        bytes.extend_from_slice(&knot.to_le_bytes());
        bytes.extend_from_slice(&multiplicity.to_le_bytes());
    }
    let knots = read_knots(&mut BinaryCursor::new(&bytes), 3, 1, 5).expect("five knots");
    assert_eq!(knots.len(), 5);
    let error =
        read_knots(&mut BinaryCursor::new(&bytes), 3, 1, 4).expect_err("five knots past four");
    assert!(
        is_malformed(&error, "B-spline knot multiplicities exceed 4"),
        "{error}"
    );
}

#[test]
fn text_knots_number_at_most_their_maximum() {
    let tokens = ["0", "2", "0.5", "1", "1", "2"];
    let knots = read_knots(&mut TextLexer::new(&tokens.join(" ")), 3, 1, 5).expect("five knots");
    assert_eq!(knots.len(), 5);
    let error = read_knots(&mut TextLexer::new(&tokens.join(" ")), 3, 1, 4)
        .expect_err("five knots past four");
    assert!(
        is_malformed(&error, "B-spline knot multiplicities exceed 4"),
        "{error}"
    );
}

#[test]
fn unpadded_surface_grid_above_two_million_poles_is_kept() {
    // Degree one in both directions: two u poles and 1,000,001 v poles.
    let v_poles = 1_000_001;
    let clamped = |poles: usize| {
        let mut knots = vec![FiniteReal::ZERO];
        let mut knot = 0.0;
        for _ in 0..poles {
            knots.push(FiniteReal::new(knot).unwrap());
            knot += 1.0;
        }
        knots.push(*knots.last().unwrap());
        knots
    };
    let surface = normalize_periodic_surface(
        [1, 1],
        [clamped(2), clamped(v_poles)],
        [2, v_poles],
        vec![FinitePoint3::ZERO; 2 * v_poles],
        None,
        [false, false],
    )
    .expect("an unpadded grid keeps its poles");
    assert_eq!((surface.u_count(), surface.v_count()), (2, v_poles));
}

#[test]
fn curve_with_surplus_knots_is_malformed() {
    // Degree one, two poles, three knots of multiplicities 2, 1 and 2.
    let tokens = [
        "7", "0", "0", "1", "2", "3", "0", "0", "0", "1", "1", "1", "0", "2", "0.5", "1", "1", "2",
    ];
    let error =
        read_curve(&mut TextLexer::new(&tokens.join(" ")), 0, 1).expect_err("surplus knots");
    assert!(matches!(error, CodecError::Malformed(_)), "{error}");
}

#[test]
fn parameter_curve_keeps_surplus_knots_for_the_transfer_to_refuse() {
    // Degree one, two poles, three knots of multiplicities 2, 1 and 2.
    let tokens = [
        "7", "0", "0", "1", "2", "3", "0", "0", "1", "1", "0", "2", "0.5", "1", "1", "2",
    ];
    let text = tokens.join(" ");
    let mut cursor = TextLexer::new(&text);
    let curve = read_curve2d(&mut cursor, 0, 1).expect("the record is read");
    assert!(cursor.is_empty(), "every knot record is read");
    let TextCurve2d::Nurbs(spline) = &curve else {
        panic!("expected a B-spline, found {curve:?}");
    };
    let knots = spline
        .knots
        .iter()
        .map(|knot| knot.get())
        .collect::<Vec<_>>();
    assert_eq!(knots, [0.0, 0.0, 0.5, 1.0, 1.0]);
    let refused = crate::test_support::with_default_context(|ctx| {
        crate::topology_transfer::pcurve_geometry(ctx, &curve).is_err()
    });
    assert!(refused, "the transfer refuses the pcurve");
}

#[test]
fn surface_with_an_empty_pole_grid_is_malformed_before_its_knots() {
    // Degrees one, five u poles, no v poles.
    let tokens = [
        "9", "0", "0", "0", "0", "1", "1", "5", "0", "2", "0", "0", "2", "1", "2",
    ];
    let error = read_surface(&mut TextLexer::new(&tokens.join(" ")), 0, 1).expect_err("empty grid");
    assert!(is_malformed(&error, "pole grid is empty"), "{error}");

    let mut bytes = vec![9, 0, 0, 0, 0];
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    for count in [16_i32, 0, 1, 0] {
        bytes.extend_from_slice(&count.to_le_bytes());
    }
    bytes.extend_from_slice(&0_f64.to_le_bytes());
    bytes.extend_from_slice(&17_i32.to_le_bytes());
    bytes.resize(bytes.len() + 16, 0);
    let error = read_surface(&mut BinaryCursor::new(&bytes), 0, 1).expect_err("empty grid");
    assert!(is_malformed(&error, "pole grid is empty"), "{error}");
}

#[test]
fn text_table_above_a_million_records_parses() {
    let (facts, _) = super::test_parse_text(&crate::test_support::brep_text::polygon_payload(
        ABOVE_A_MILLION,
    ))
    .expect("table fits its tokens");
    assert_eq!(facts.polygons3d.len(), ABOVE_A_MILLION);
}
