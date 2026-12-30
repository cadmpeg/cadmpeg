// SPDX-License-Identifier: Apache-2.0
//! Recursive BREP geometry nesting contracts.

use crate::geometry_records::{read_curve2d, read_surface};
use crate::record_source::{BinaryCursor, TextLexer};
use crate::{TextCurve2d, TextSurface};

fn text_offset_surface_tokens(wrappers: usize) -> Vec<String> {
    let mut tokens = Vec::new();
    for _ in 0..wrappers {
        tokens.push("11".to_owned());
        tokens.push("1.0".to_owned());
    }
    tokens.push("1".to_owned());
    for token in [
        "0.0", "0.0", "0.0", "0.0", "0.0", "1.0", "1.0", "0.0", "0.0", "0.0", "1.0", "0.0",
    ] {
        tokens.push(token.to_owned());
    }
    tokens
}

fn binary_offset_surface_bytes(wrappers: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..wrappers {
        bytes.push(11);
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    }
    bytes.push(1);
    bytes.extend_from_slice(&[0; 96]);
    bytes
}

fn binary_offset_curve2d_bytes(wrappers: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..wrappers {
        bytes.push(9);
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    }
    bytes.push(1);
    bytes.extend_from_slice(&[0; 32]);
    bytes
}

fn text_offset_surface_wrappers(surface: &TextSurface) -> usize {
    match surface {
        TextSurface::Offset { basis, .. } => 1 + text_offset_surface_wrappers(basis.surface()),
        _ => 0,
    }
}

fn binary_offset_curve2d_wrappers(curve: &TextCurve2d) -> usize {
    match curve {
        TextCurve2d::Offset { basis, .. } => 1 + binary_offset_curve2d_wrappers(basis.curve()),
        _ => 0,
    }
}

fn text_extrusion_tokens(wrappers: usize) -> Vec<String> {
    let mut tokens = vec![
        "6".to_owned(),
        "0.0".to_owned(),
        "0.0".to_owned(),
        "1.0".to_owned(),
    ];
    for _ in 0..wrappers {
        for token in ["8", "0.0", "1.0"] {
            tokens.push(token.to_owned());
        }
    }
    for token in ["1", "0.0", "0.0", "0.0", "0.0", "0.0", "1.0"] {
        tokens.push(token.to_owned());
    }
    tokens
}

fn binary_extrusion_bytes(wrappers: usize) -> Vec<u8> {
    let mut bytes = vec![6];
    bytes.extend_from_slice(&[0; 16]);
    bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    for _ in 0..wrappers {
        bytes.push(8);
        bytes.extend_from_slice(&0.0_f64.to_le_bytes());
        bytes.extend_from_slice(&1.0_f64.to_le_bytes());
    }
    bytes.push(1);
    bytes.extend_from_slice(&[0; 48]);
    bytes
}

#[test]
fn a_directrix_spends_the_same_budget_as_its_surface_on_both_routes() {
    let admitted = super::super::MAX_GEOMETRY_NESTING_DEPTH - 1;

    let tokens = text_extrusion_tokens(admitted);
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let text = tokens.join(" ");
    let mut cursor = TextLexer::new(&text);
    read_surface(&mut cursor, 0, 1).expect("the budget is admitted");
    assert!(cursor.is_empty());

    let tokens = text_extrusion_tokens(admitted + 1);
    let tokens: Vec<&str> = tokens.iter().map(String::as_str).collect();
    let error = read_surface(&mut TextLexer::new(&tokens.join(" ")), 0, 1)
        .expect_err("one record past the budget is refused");
    assert!(
        error
            .to_string()
            .contains("text B-rep 3D curve nesting exceeds 64"),
        "{error}"
    );

    let bytes = binary_extrusion_bytes(admitted);
    let mut cursor = BinaryCursor::new(&bytes);
    read_surface(&mut cursor, 0, 1).expect("the budget is admitted");
    assert_eq!(cursor.remaining(), 0);

    let bytes = binary_extrusion_bytes(admitted + 1);
    let error = read_surface(&mut BinaryCursor::new(&bytes), 0, 1)
        .expect_err("one record past the budget is refused");
    assert!(
        error
            .to_string()
            .contains("binary 3D curve nesting exceeds 64"),
        "{error}"
    );
}

#[test]
fn the_text_surface_parser_admits_the_budget_and_refuses_one_record_past_it() {
    let admitted = text_offset_surface_tokens(super::super::MAX_GEOMETRY_NESTING_DEPTH);
    let tokens: Vec<&str> = admitted.iter().map(String::as_str).collect();
    let text = tokens.join(" ");
    let mut cursor = TextLexer::new(&text);
    let surface = read_surface(&mut cursor, 0, 1).expect("the budget is admitted");
    assert_eq!(
        text_offset_surface_wrappers(&surface),
        super::super::MAX_GEOMETRY_NESTING_DEPTH
    );
    assert!(cursor.is_empty());

    let refused = text_offset_surface_tokens(super::super::MAX_GEOMETRY_NESTING_DEPTH + 1);
    let tokens: Vec<&str> = refused.iter().map(String::as_str).collect();
    let error = read_surface(&mut TextLexer::new(&tokens.join(" ")), 0, 1)
        .expect_err("one record past the budget is refused");
    assert!(
        error
            .to_string()
            .contains("text B-rep surface nesting exceeds 64"),
        "{error}"
    );
}

#[test]
fn the_binary_surface_parser_admits_the_budget_and_refuses_one_record_past_it() {
    let admitted = binary_offset_surface_bytes(super::super::MAX_GEOMETRY_NESTING_DEPTH);
    let mut cursor = BinaryCursor::new(&admitted);
    let surface = read_surface(&mut cursor, 0, 1).expect("the budget is admitted");
    assert_eq!(
        text_offset_surface_wrappers(&surface),
        super::super::MAX_GEOMETRY_NESTING_DEPTH
    );
    assert_eq!(cursor.remaining(), 0);

    let refused = binary_offset_surface_bytes(super::super::MAX_GEOMETRY_NESTING_DEPTH + 1);
    let error = read_surface(&mut BinaryCursor::new(&refused), 0, 1)
        .expect_err("one record past the budget is refused");
    assert!(
        error
            .to_string()
            .contains("binary surface nesting exceeds 64"),
        "{error}"
    );
}

#[test]
fn the_binary_parameter_curve_parser_admits_the_budget_and_refuses_one_record_past_it() {
    let admitted = binary_offset_curve2d_bytes(super::super::MAX_GEOMETRY_NESTING_DEPTH);
    let mut cursor = BinaryCursor::new(&admitted);
    let curve = read_curve2d(&mut cursor, 0, 1).expect("the budget is admitted");
    assert_eq!(
        binary_offset_curve2d_wrappers(&curve),
        super::super::MAX_GEOMETRY_NESTING_DEPTH
    );
    assert_eq!(cursor.remaining(), 0);

    let refused = binary_offset_curve2d_bytes(super::super::MAX_GEOMETRY_NESTING_DEPTH + 1);
    let error = read_curve2d(&mut BinaryCursor::new(&refused), 0, 1)
        .expect_err("one record past the budget is refused");
    assert!(
        error
            .to_string()
            .contains("binary parameter-curve nesting exceeds 64"),
        "{error}"
    );
}
