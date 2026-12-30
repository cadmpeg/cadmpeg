// SPDX-License-Identifier: Apache-2.0

use crate::sab::Token;

fn ident(name: &str) -> Token {
    Token::Ident(name.into())
}

fn knots(out: &mut Vec<Token>) {
    out.extend([
        Token::Double(0.0),
        Token::Long(1),
        Token::Double(1.0),
        Token::Long(1),
    ]);
}

fn curve(out: &mut Vec<Token>) {
    out.extend([
        ident("nubs"),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(2),
    ]);
    knots(out);
    out.extend([0.0, 0.0, 0.0, 1.0, 0.0, 0.0].map(Token::Double));
}

fn arrays(out: &mut Vec<Token>) {
    out.extend(std::iter::repeat_n(Token::Long(0), 6));
    out.push(Token::False);
}

fn extrusion(out: &mut Vec<Token>, incomplete_interval: bool) {
    out.extend([
        Token::SubtypeOpen,
        ident("cyl_spl_sur"),
        Token::Long(22000),
        ident("intcurve"),
        Token::False,
        Token::SubtypeOpen,
        ident("exact_int_cur"),
    ]);
    curve(out);
    out.extend([Token::Double(0.0), Token::SubtypeClose]);
    if incomplete_interval {
        out.extend([Token::False, Token::True, Token::Double(1.0)]);
    } else {
        out.extend([
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(1.0),
        ]);
    }
    out.extend([
        Token::Vector3([0.0, 0.0, 1.0]),
        Token::Position([0.5, 0.0, 0.0]),
        Token::Enum(2),
    ]);
    for _ in 0..2 {
        out.extend([
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(1.0),
        ]);
    }
    out.extend(std::iter::repeat_n(Token::Enum(0), 4));
    arrays(out);
    out.push(Token::SubtypeClose);
}

fn side_tail(out: &mut Vec<Token>) {
    out.extend([
        Token::Position([0.0; 3]),
        ident("nullbs"),
        Token::Long(0),
        ident("nullbs"),
    ]);
}

fn value(out: &mut Vec<Token>, name: &str, lengths: &[f64]) {
    out.extend([
        ident(name),
        Token::Enum(0),
        Token::True,
        Token::Double(0.0),
        Token::Double(1.0),
    ]);
    out.extend(lengths.iter().copied().map(Token::Double));
}

/// A ruled chamfer on a cacheless extrusion and a plane.
/// The tokens of [`tokens`] with a reversed `spline` wrapper on the support.
pub(crate) fn reversed_support_tokens(
    contradiction: bool,
    incomplete_interval: bool,
    finite_upper: bool,
) -> Vec<Token> {
    let mut out = tokens(contradiction, incomplete_interval, finite_upper);
    let wrapper = out
        .iter()
        .position(|token| *token == ident("spline"))
        .expect("support wrapper");
    out[wrapper + 1] = Token::True;
    out
}

pub(crate) fn tokens(
    contradiction: bool,
    incomplete_interval: bool,
    finite_upper: bool,
) -> Vec<Token> {
    let mut out = vec![
        Token::SubtypeOpen,
        ident("srf_srf_v_bl_spl_sur"),
        Token::Long(22000),
        Token::Str("blend_support_surface".into()),
        ident("spline"),
        Token::False,
    ];
    extrusion(&mut out, incomplete_interval);
    out.extend(std::iter::repeat_n(Token::False, 4));
    out.extend([
        ident("null_curve"),
        ident("nubs"),
        Token::Long(1),
        Token::Enum(0),
        Token::Long(2),
    ]);
    knots(&mut out);
    out.extend([0.0, 0.2, 1.0, 0.2].map(Token::Double));
    side_tail(&mut out);
    out.extend([
        Token::Str("blend_support_surface".into()),
        ident("plane"),
        Token::Position([0.0; 3]),
        Token::Vector3([0.0, 0.0, 1.0]),
        Token::Vector3([1.0, 0.0, 0.0]),
        Token::False,
    ]);
    out.extend(std::iter::repeat_n(Token::False, 4));
    out.extend([ident("null_curve"), ident("nullbs")]);
    side_tail(&mut out);
    out.extend([
        ident("straight"),
        Token::Position([0.0; 3]),
        Token::Vector3([1.0, 0.0, 0.0]),
        Token::False,
        Token::False,
        Token::Double(0.0),
        Token::Double(0.0),
        Token::Enum(1),
    ]);
    value(&mut out, "edge_offset", &[0.2]);
    value(&mut out, "edge_offset", &[0.3]);
    out.extend([Token::Enum(3), Token::True]);
    value(&mut out, "two_ends", &[0.0, 0.0]);
    out.extend([
        Token::True,
        Token::Double(0.0),
        Token::True,
        Token::Double(1.0),
        Token::False,
    ]);
    if finite_upper {
        out.extend([Token::True, Token::Double(1.0)]);
    } else {
        out.push(Token::False);
    }
    out.extend([
        Token::Long(1),
        Token::Double(0.001),
        Token::Double(0.001),
        Token::Long(-1),
        Token::Enum(0),
        ident("nubs"),
        Token::Long(1),
        Token::Long(1),
    ]);
    out.extend(std::iter::repeat_n(Token::Enum(0), 4));
    out.extend([Token::Long(2), Token::Long(2)]);
    knots(&mut out);
    knots(&mut out);
    let height = if contradiction { 0.7 } else { 0.2 };
    for point in [
        [0.0, 0.0, height],
        [0.0, 0.3, 0.0],
        [1.0, 0.0, height],
        [1.0, 0.3, 0.0],
    ] {
        out.extend(point.map(Token::Double));
    }
    out.push(Token::Double(0.001));
    arrays(&mut out);
    out.extend([
        Token::Long(0),
        Token::Long(0),
        Token::Long(0),
        ident("null_curve"),
        Token::True,
        Token::False,
        Token::False,
        Token::False,
        ident("nullbs"),
        ident("nullbs"),
        Token::SubtypeClose,
    ]);
    out
}
