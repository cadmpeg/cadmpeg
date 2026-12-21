// SPDX-License-Identifier: Apache-2.0
//! The two-section `skinsur` form whose solved surface is ruled.
//!
//! The record states two section curves and a solved surface. It states no
//! parameterization of the sections, so the directrices are the two boundary
//! rows of the solved surface. The form is typed only when the solved surface
//! is linear between those rows within its fit tolerance, and each row ends on
//! the section that the record states for it.

use crate::nurbs::core::surface_block;
use crate::nurbs::reader::LEN_TO_MM;
use crate::nurbs::toks::Cur;
use crate::sab::Token;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, NurbsSurface};
use cadmpeg_ir::math::Point3;

/// Smallest distance, in millimetres, that separates two points when the
/// stored fit tolerance is smaller.
const COINCIDENT_MM: f64 = 1e-9;

/// The two directrices of a ruled two-section skin and the fit tolerance of
/// its solved surface in millimetres.
pub(super) struct RuledSkin {
    pub(super) first: NurbsCurve,
    pub(super) second: NurbsCurve,
    pub(super) fit_tolerance: f64,
}

/// The end points that a section descriptor states, in millimetres.
struct Section {
    start: Point3,
    end: Point3,
    line: bool,
}

/// Read `scope`, the tokens of one `skinsur` subtype from its opening to its
/// close, as a ruled two-section skin.
pub(super) fn ruled_two_section_skin(scope: &[Token]) -> Option<RuledSkin> {
    let mut cur = Cur::at(scope, 2);
    cur.take_long()?;
    if [cur.take_bool()?, cur.take_bool()?, cur.take_bool()?] != [false, true, false]
        || cur.take_long()? != 2
    {
        return None;
    }
    let sections = [section(&mut cur, 0.0)?, section(&mut cur, 1.0)?];
    if cur.take_long()? != 0 || cur.take_enum()? != 0 {
        return None;
    }
    let (surface, end) = surface_block(scope, cur.pos())?;
    cur.set_pos(end);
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
            && row
                .iter()
                .any(|pole| distance_to_line(*pole, section.start, section.end) > tolerance)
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

/// One section: four `-1`, its section parameter, a curve descriptor with both
/// bounds, a zero vector, and no support, law, or parameter curve.
fn section(cur: &mut Cur<'_>, parameter: f64) -> Option<Section> {
    for expected in [-1.0, -1.0, -1.0, -1.0, parameter] {
        if cur.take_f64()? != expected {
            return None;
        }
    }
    let kind = cur.take_ident()?;
    let origin = millimetres(cur.take_position()?);
    let section = match kind {
        "straight" => {
            let direction = millimetres(cur.take_vector3()?);
            if cur.take_f64()? != 1.0 {
                return None;
            }
            let [low, high] = bounds(cur)?;
            let at = |t: f64| {
                Point3::new(
                    origin.x + direction.x * t,
                    origin.y + direction.y * t,
                    origin.z + direction.z * t,
                )
            };
            Section {
                start: at(low),
                end: at(high),
                line: true,
            }
        }
        "ellipse" => {
            let n = cur.take_vector3()?;
            let major = millimetres(cur.take_vector3()?);
            if cur.take_f64()? != 1.0 {
                return None;
            }
            let [low, high] = bounds(cur)?;
            // The second axis is `normal x major` for a circle.
            let minor = Point3::new(
                n[1] * major.z - n[2] * major.y,
                n[2] * major.x - n[0] * major.z,
                n[0] * major.y - n[1] * major.x,
            );
            let at = |t: f64| {
                let (sin, cos) = t.sin_cos();
                Point3::new(
                    origin.x + major.x * cos + minor.x * sin,
                    origin.y + major.y * cos + minor.y * sin,
                    origin.z + major.z * cos + minor.z * sin,
                )
            };
            Section {
                start: at(low),
                end: at(high),
                line: false,
            }
        }
        _ => return None,
    };
    let zero = cur.take_vector3()?;
    if zero != [0.0; 3]
        || cur.take_ident()? != "null_surface"
        || cur.take_f64()? != 0.0
        || cur.take_str()? != "null_law"
        || cur.take_ident()? != "null_pcurve"
    {
        return None;
    }
    Some(section)
}

/// The rows of `surface` at the two ends of its v domain `[0, 1]`, when the
/// surface is polynomial and linear in v within `tolerance`.
fn boundary_rows(surface: &NurbsSurface, tolerance: f64) -> Option<[Vec<Point3>; 2]> {
    let v_degree = surface.v_degree();
    let degree = usize::try_from(v_degree).ok()?;
    let count = surface.v_count();
    let knots = surface.v_knots().as_slice();
    let bezier = count == degree + 1
        && knots.len() == 2 * count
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
            // Equally spaced Bezier poles are a linear function of v.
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

fn bounds(cur: &mut Cur<'_>) -> Option<[f64; 2]> {
    let mut values = [0.0; 2];
    for value in &mut values {
        if !cur.take_bool()? {
            return None;
        }
        *value = cur.take_f64()?;
    }
    Some(values)
}

fn millimetres(value: [f64; 3]) -> Point3 {
    Point3::new(
        value[0] * LEN_TO_MM,
        value[1] * LEN_TO_MM,
        value[2] * LEN_TO_MM,
    )
}

/// The distance from `left`, in millimetres, to `right`, in millimetres.
fn distance(left: Point3, right: Point3) -> f64 {
    (left.x - right.x)
        .hypot(left.y - right.y)
        .hypot(left.z - right.z)
}

fn distance_to_line(at: Point3, start: Point3, end: Point3) -> f64 {
    let along = [end.x - start.x, end.y - start.y, end.z - start.z];
    let offset = [at.x - start.x, at.y - start.y, at.z - start.z];
    let length = along[0].hypot(along[1]).hypot(along[2]);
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

    fn straight(parameter: f64, height: f64) -> Vec<Token> {
        let mut tokens = vec![Token::Double(-1.0); 4];
        tokens.extend([
            Token::Double(parameter),
            Token::Ident("straight".into()),
            Token::Position([1.0, 0.0, height]),
            Token::Vector3([0.0, 1.0, 0.0]),
            Token::Double(1.0),
            Token::True,
            Token::Double(0.0),
            Token::True,
            Token::Double(2.0),
            Token::Vector3([0.0; 3]),
            Token::Ident("null_surface".into()),
            Token::Double(0.0),
            Token::Str("null_law".into()),
            Token::Ident("null_pcurve".into()),
        ]);
        tokens
    }

    /// A skin between two parallel lines 2 cm apart, degree 1 along the
    /// sections and degree 2 across them. `bulge` moves the middle row of
    /// poles off the ruled surface, in centimetres.
    fn skin(bulge: f64) -> Vec<Token> {
        let mut tokens = vec![
            Token::SubtypeOpen,
            Token::Ident("skinsur".into()),
            Token::Long(0),
            Token::False,
            Token::True,
            Token::False,
            Token::Long(2),
        ];
        tokens.extend(straight(0.0, 0.0));
        tokens.extend(straight(1.0, 2.0));
        tokens.extend([Token::Long(0), Token::Enum(0), Token::Ident("nubs".into())]);
        tokens.extend([Token::Long(1), Token::Long(2)]);
        tokens.extend(vec![Token::Enum(0); 4]);
        tokens.extend([Token::Long(2), Token::Long(2)]);
        for multiplicity in [1, 2] {
            for knot in [0.0, 1.0] {
                tokens.extend([Token::Double(knot), Token::Long(multiplicity)]);
            }
        }
        for (x, z) in [(1.0, 0.0), (1.0 + bulge, 1.0), (1.0, 2.0)] {
            for y in [0.0, 2.0] {
                tokens.extend([Token::Double(x), Token::Double(y), Token::Double(z)]);
            }
        }
        tokens.push(Token::Double(1e-6));
        tokens.extend(vec![Token::Long(0); 6]);
        tokens.push(Token::SubtypeClose);
        tokens
    }

    #[test]
    fn a_linear_skin_states_its_two_boundary_rows() {
        let skin = ruled_two_section_skin(&skin(0.0)).unwrap();
        for (curve, height) in [(skin.first, 0.0), (skin.second, 20.0)] {
            let poles = curve
                .control_points()
                .into_iter()
                .map(|pole| {
                    let pole = pole.get();
                    [pole.x, pole.y, pole.z]
                })
                .collect::<Vec<_>>();
            assert_eq!(poles, [[10.0, 0.0, height], [10.0, 20.0, height]]);
        }
    }

    #[test]
    fn a_skin_that_leaves_the_ruled_surface_is_not_typed() {
        assert!(ruled_two_section_skin(&skin(0.1)).is_none());
    }
}
