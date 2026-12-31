// SPDX-License-Identifier: Apache-2.0
//! The two-section `skinsur` form whose solved surface is ruled.
//!
//! The record states two section curves and a solved surface. It states no
//! parameterization of the sections, so the directrices are the two boundary
//! rows of the solved surface. The form is typed only when the solved surface
//! is linear between those rows within its fit tolerance, and each row ends on
//! the section that the record states for it.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::nurbs::proc_curve::{take_bounded_base_curve, BaseCurve};
use crate::nurbs::toks::Cur;
use crate::sab::Token;
use crate::units::LEN_TO_MM;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::math::Point3;

const COINCIDENT_MM: f64 = 1e-9;

pub(super) struct RuledSkin {
    pub(super) first: NurbsCurve,
    pub(super) second: NurbsCurve,
    pub(super) fit_tolerance: f64,
}

struct Section {
    start: Point3,
    end: Point3,
    line: bool,
}

pub(super) fn ruled_two_section_skin(scope: &[Token]) -> Option<RuledSkin> {
    let mut cur = Cur::at(scope, 2);
    let ruled = if cur.take_word("FALSE") {
        cur.take_word("ISO") && cur.take_word("SKIN")
    } else {
        cur.take_long()?;
        [cur.take_bool()?, cur.take_bool()?, cur.take_bool()?] == [false, true, false]
    };
    if !ruled || cur.take_long()? != 2 {
        return None;
    }
    let sections = [section(&mut cur, 0.0)?, section(&mut cur, 1.0)?];
    if cur.take_long()? != 0 || cur.take_enum()? != 0 {
        return None;
    }
    let surface = cur.take_surface_block()?;
    let fit_tolerance = cur.take_f64()? * LEN_TO_MM;
    for _ in 0..6 {
        if !cur.take_float_array()?.is_empty() {
            return None;
        }
    }
    if !cur.at_scope_end() || fit_tolerance.is_nan() || fit_tolerance < 0.0 {
        return None;
    }
    let tolerance = fit_tolerance.max(COINCIDENT_MM);
    let [first, second] = boundary_rows(&surface, tolerance)?;
    for (row, section) in [&first, &second].into_iter().zip(&sections) {
        let (start, end) = (*row.first()?, *row.last()?);
        if distance(start, section.start) > tolerance || distance(end, section.end) > tolerance {
            return None;
        }
        if section.line
            && row.iter().any(|pole| {
                let d = distance_to_line(*pole, section.start, section.end);
                !d.is_finite() || d > tolerance
            })
        {
            return None;
        }
    }
    let curve = |row: Vec<Point3>| {
        NurbsCurve::new(
            surface.u_degree(),
            surface.u_knots().as_slice().to_vec(),
            NurbsPoles3::Polynomial { points: row },
            false,
        )
        .ok()
    };
    Some(RuledSkin {
        first: curve(first)?,
        second: curve(second)?,
        fit_tolerance,
    })
}

fn section(cur: &mut Cur<'_>, parameter: f64) -> Option<Section> {
    for expected in [-1.0, -1.0, -1.0, -1.0, parameter] {
        if cur.take_f64()? != expected {
            return None;
        }
    }
    let (curve, bounds) = take_bounded_base_curve(cur)?;
    let [Some(low), Some(high)] = bounds else {
        return None;
    };
    let (curve, line) = match curve {
        BaseCurve::Line(line) => (line.over([low, high])?, true),
        BaseCurve::Conic(conic) => (conic.nurbs(bounds)?, false),
        _ => return None,
    };
    let poles = curve.control_points();
    let section = Section {
        start: poles.first()?.get(),
        end: poles.last()?.get(),
        line,
    };
    let zero = cur.take_vector3()?;
    if zero != [0.0; 3]
        || cur.take_ident()? != "null_surface"
        || cur.take_f64()? != 0.0
        || cur.take_str()? != "null_law"
    {
        return None;
    }
    // A record without a revision integer ends the section at the law.
    cur.take_word("null_pcurve");
    Some(section)
}

fn boundary_rows(surface: &NurbsSurface, tolerance: f64) -> Option<[Vec<Point3>; 2]> {
    let v_degree = surface.v_degree();
    let degree = usize::try_from(v_degree).ok()?;
    let count = surface.v_count();
    let knots = surface.v_knots().as_slice();
    let bezier = degree.checked_add(1) == Some(count)
        && count.checked_mul(2) == Some(knots.len())
        && knots.iter().take(count).all(|knot| *knot == 0.0)
        && knots.iter().skip(count).all(|knot| *knot == 1.0);
    if !bezier || surface.u_periodic() || surface.v_periodic() || surface.pole_weights().is_some() {
        return None;
    }
    let mut rows = [Vec::new(), Vec::new()];
    for u in 0..surface.u_count() {
        let first = surface.pole(u, 0)?.get();
        let last = surface.pole(u, degree)?.get();
        for (v, step) in (1..v_degree).zip(1..degree) {
            let t = f64::from(v) / f64::from(v_degree);
            let linear = Point3::new(
                first.x + (last.x - first.x) * t,
                first.y + (last.y - first.y) * t,
                first.z + (last.z - first.z) * t,
            );
            if distance(surface.pole(u, step)?.get(), linear) > tolerance {
                return None;
            }
        }
        rows[0].push(first);
        rows[1].push(last);
    }
    Some(rows)
}

fn distance(left: Point3, right: Point3) -> f64 {
    (left.x - right.x)
        .hypot(left.y - right.y)
        .hypot(left.z - right.z)
}

fn distance_to_line(at: Point3, start: Point3, end: Point3) -> f64 {
    let along = [end.x - start.x, end.y - start.y, end.z - start.z];
    let offset = [at.x - start.x, at.y - start.y, at.z - start.z];
    let length = along[0].hypot(along[1]).hypot(along[2]);
    if length == 0.0 {
        return distance(at, start);
    }
    let cross = [
        along[1] * offset[2] - along[2] * offset[1],
        along[2] * offset[0] - along[0] * offset[2],
        along[0] * offset[1] - along[1] * offset[0],
    ];
    cross[0].hypot(cross[1]).hypot(cross[2]) / length
}

#[cfg(test)]
mod tests {
    use super::ruled_two_section_skin;
    use crate::sab::Token;

    fn two_section_skin_scope(direction: [f64; 3], mid_pole: [f64; 3], end_x: f64) -> Vec<Token> {
        let mut scope = vec![
            Token::SubtypeOpen,
            Token::Ident("skinsur".into()),
            Token::Ident("FALSE".into()),
            Token::Ident("ISO".into()),
            Token::Ident("SKIN".into()),
            Token::Long(2),
        ];
        for parameter in [0.0, 1.0] {
            for value in [-1.0, -1.0, -1.0, -1.0, parameter] {
                scope.push(Token::Double(value));
            }
            scope.extend([
                Token::Ident("straight".into()),
                Token::Position([0.0, 0.0, parameter]),
                Token::Vector3(direction),
                Token::True,
                Token::Double(0.0),
                Token::True,
                Token::Double(1.0),
                Token::Vector3([0.0, 0.0, 0.0]),
                Token::Ident("null_surface".into()),
                Token::Double(0.0),
                Token::Str("null_law".into()),
            ]);
        }
        // Degree-2 u, degree-1 v Bezier surface with v-major pole layout.
        scope.extend([
            Token::Long(0),
            Token::Enum(0),
            Token::Ident("nubs".into()),
            Token::Long(2),
            Token::Long(1),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Enum(0),
            Token::Long(2),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(2),
            Token::Double(1.0),
            Token::Long(2),
            Token::Double(0.0),
            Token::Long(1),
            Token::Double(1.0),
            Token::Long(1),
        ]);
        for [x, y, z] in [
            [0.0, 0.0, 0.0],
            mid_pole,
            [end_x, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [end_x * 0.5, 0.0, 1.0],
            [end_x, 0.0, 1.0],
        ] {
            scope.extend([Token::Double(x), Token::Double(y), Token::Double(z)]);
        }
        scope.push(Token::Double(0.001));
        for _ in 0..6 {
            scope.push(Token::Long(0));
        }
        scope.push(Token::SubtypeClose);
        scope
    }

    #[test]
    fn degenerate_straight_section_rejects_curved_boundary_row() {
        let valid = two_section_skin_scope([1.0, 0.0, 0.0], [0.5, 0.0, 0.0], 1.0);
        assert!(
            ruled_two_section_skin(&valid).is_some(),
            "control fixture must parse as a ruled two-section skin"
        );
        // Zero direction with bounds [0.0, 1.0] gives section.start == section.end;
        // a bulging interior pole must not pass via 0.0 / 0.0 = NaN.
        let degenerate = two_section_skin_scope([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 0.0);
        assert!(ruled_two_section_skin(&degenerate).is_none());
    }
}
