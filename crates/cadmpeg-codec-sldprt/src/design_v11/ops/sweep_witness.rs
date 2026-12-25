// SPDX-License-Identifier: Apache-2.0
//! What the solid shows of the law that orients the section of a sweep.
//!
//! No field of the sweep record that states the law is known. Along a helix
//! the laws differ in the solid. A section that follows the path turns about
//! the axis of the helix with it, so two lines of the swept surface keep the
//! ratio of their distances from the axis, the angle between them and their
//! distance along the axis. A section of fixed orientation moves without a
//! turn, and a section that twists turns by another angle: each changes one
//! of the three.

use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::FinitePoint3;

use super::Reader;
use crate::records;

/// How far the ratio of the distances, the angle in radians and the distance
/// along the axis in millimetres of two lines can change along the path.
const EPS_LINE_PAIR: f64 = 1.0e-4;
/// The least change of one of these three that shows another law than that of
/// a section that follows the path. The axis is fitted, so a smaller change
/// tells nothing.
const MIN_LINE_CHANGE: f64 = 1.0e-2;
/// How far the ratio of the distances of two lines from the axis has to lie
/// from one, so that the pair tells the laws apart.
const MIN_LINE_RATIO: f64 = 1.0e-2;
/// The share of its rise by which the rise of a line can differ from that of
/// the helix over the same turn.
const EPS_LEAD_SHARE: f64 = 1.0e-2;
/// The least turn about the axis, in radians, of a line that runs along the
/// path.
const MIN_LINE_TURN: f64 = 0.1;

/// Whether the section of the sweep follows the helix of `path`, where the
/// solid shows it. It follows where every NURBS face that the sweep made keeps
/// its pole lines together about the axis, and one of them tells the laws
/// apart. It does not where two lines of a face move apart.
pub(super) fn follows_helix(reader: &Reader<'_>, path: &records::Feature) -> Option<bool> {
    let context = reader.context;
    let fit = context.read.objects.helix_fits.get(&path.id)?;
    let source = reader.record.source_value()?;
    let (mut told, mut unread) = (false, false);
    for identity in context.names.identities() {
        if identity.values.get(1) != Some(&source) {
            continue;
        }
        let surface = context
            .faces
            .iter()
            .find(|face| face.id == identity.target)
            .and_then(|face| context.surfaces.iter().find(|row| row.id == face.surface));
        let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) =
            surface.and_then(|surface| surface.geometry.solved())
        else {
            continue;
        };
        let axis = (fit.origin, fit.axis);
        let lines = lines_along(nurbs, axis, fit.pitch.get());
        match lines.and_then(|lines| together(&lines, axis)) {
            Some(Pair::Together { telling }) => told |= telling,
            Some(Pair::Apart) => return Some(false),
            None => unread = true,
        }
    }
    (told && !unread).then_some(true)
}

/// The pole lines of `surface` in the direction that runs along the helix of
/// `pitch` about `axis`: the one direction whose lines rise with their turn as
/// the helix does.
fn lines_along(
    surface: &NurbsSurface,
    axis: (Point3, Vector3),
    pitch: f64,
) -> Option<Vec<Vec<Point3>>> {
    let [u, v] = [true, false].map(|along_v| {
        let (u, v) = (surface.u_count(), surface.v_count());
        let (across, along) = if along_v { (u, v) } else { (v, u) };
        let line = |at: usize| {
            (0..along)
                .map(|step| {
                    let pole = if along_v {
                        surface.pole(at, step)
                    } else {
                        surface.pole(step, at)
                    };
                    pole.map(FinitePoint3::get)
                })
                .collect::<Option<Vec<_>>>()
        };
        let lines = (0..across).map(line).collect::<Option<Vec<_>>>()?;
        lines
            .iter()
            .all(|line| runs_along(line, axis, pitch))
            .then_some(lines)
    });
    match (u, v) {
        (Some(lines), None) | (None, Some(lines)) => Some(lines),
        _ => None,
    }
}

/// The part of `point` across `axis`, and its height along it.
fn split(point: &Point3, (origin, axis): (Point3, Vector3)) -> (Vector3, f64) {
    let length = axis.norm();
    let along = Vector3::new(axis.x / length, axis.y / length, axis.z / length);
    let from = point.vector_from(origin);
    let height = from.dot(along);
    let radial = Vector3::new(
        from.x - along.x * height,
        from.y - along.y * height,
        from.z - along.z * height,
    );
    (radial, height)
}

/// The angle about `axis` from `from` to `to`, two vectors across it.
fn turn(from: Vector3, to: Vector3, axis: Vector3) -> f64 {
    let sine = axis.dot(from.cross(to)) / axis.norm();
    sine.atan2(from.dot(to))
}

/// Whether the pole line `line` turns about `axis` and rises along it as a
/// helix of `pitch` does.
fn runs_along(line: &[Point3], axis: (Point3, Vector3), pitch: f64) -> bool {
    let [first, .., last] = line else {
        return false;
    };
    let turned = line
        .windows(2)
        .map(|poles| {
            let [from, to] = [0, 1].map(|at| split(&poles[at], axis).0);
            turn(from, to, axis.1)
        })
        .sum::<f64>()
        .abs();
    let rise = (split(last, axis).1 - split(first, axis).1).abs();
    let lead = pitch.abs() * turned / std::f64::consts::TAU;
    turned >= MIN_LINE_TURN && (rise - lead).abs() <= EPS_LEAD_SHARE * lead
}

#[derive(Debug, PartialEq, Eq)]
enum Pair {
    /// The lines keep together about the axis. `telling` holds where they lie
    /// at two distances from it.
    Together {
        telling: bool,
    },
    Apart,
}

/// How the `lines` lie to the first of them about `axis`. `None` where they
/// change by an amount that tells nothing, have unequal numbers of poles, or
/// meet the axis.
fn together(lines: &[Vec<Point3>], axis: (Point3, Vector3)) -> Option<Pair> {
    let (first, others) = lines.split_first()?;
    let (mut told, mut unread) = (false, others.is_empty());
    for other in others {
        match pair([first, other], axis) {
            Some(Pair::Together { telling }) => told |= telling,
            Some(Pair::Apart) => return Some(Pair::Apart),
            None => unread = true,
        }
    }
    (!unread).then_some(Pair::Together { telling: told })
}

/// How two lines lie to each other about `axis`, as [`together`] states it.
fn pair([first, second]: [&[Point3]; 2], axis: (Point3, Vector3)) -> Option<Pair> {
    if first.len() != second.len() {
        return None;
    }
    let relation = |(one, other): (&Point3, &Point3)| {
        let ((from, low), (to, high)) = (split(one, axis), split(other, axis));
        let (near, far) = (from.norm(), to.norm());
        if near <= EPS_LINE_PAIR || far <= EPS_LINE_PAIR {
            return None;
        }
        Some([far / near, turn(from, to, axis.1), high - low])
    };
    let mut relations = first.iter().zip(second).map(relation);
    let start = relations.next()??;
    let mut change = 0.0_f64;
    for next in relations {
        let [ratio, angle, height] = next?;
        let turned = (angle - start[1]).abs();
        change = change
            .max((ratio - start[0]).abs())
            .max(turned.min(std::f64::consts::TAU - turned))
            .max((height - start[2]).abs());
    }
    if change >= MIN_LINE_CHANGE {
        return Some(Pair::Apart);
    }
    (change <= EPS_LINE_PAIR).then_some(Pair::Together {
        telling: (start[0] - 1.0).abs() >= MIN_LINE_RATIO,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::{Point3, Vector3};

    use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

    use super::{lines_along, together, Pair};

    /// The line on which a point at `radius` and `lift` from a helix of radius 4 moves, where the
    /// section turns `turn` times as fast as the path.
    fn line(radius: f64, lift: f64, turn: f64) -> Vec<Point3> {
        (0_u8..40)
            .map(|step| {
                let angle = f64::from(step) * 0.3;
                let (path, section) = (angle, angle * turn);
                let away = radius - 4.0;
                Point3::new(
                    4.0 * path.cos() + away * section.cos(),
                    4.0 * path.sin() + away * section.sin(),
                    0.2 * angle + lift,
                )
            })
            .collect()
    }

    fn lines(second: Vec<Point3>) -> Option<Pair> {
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 2.0));
        together(&[line(4.0, 0.0, 1.0), second], axis)
    }

    #[test]
    fn a_section_that_follows_the_helix_keeps_its_lines_together() {
        let together = |telling| Some(Pair::Together { telling });
        assert_eq!(lines(line(5.0, 0.3, 1.0)), together(true));
        // Two lines at one distance from the axis keep together under each law.
        assert_eq!(lines(line(4.0, 0.3, 1.0)), together(false));
    }

    #[test]
    fn a_section_of_fixed_orientation_or_with_a_twist_does_not() {
        assert_eq!(lines(line(5.0, 0.3, 0.0)), Some(Pair::Apart));
        assert_eq!(lines(line(5.0, 0.3, 1.1)), Some(Pair::Apart));
        // A change that an inexact axis can make tells nothing.
        assert_eq!(lines(line(5.0, 0.3, 1.000_2)), None);
    }

    /// The pole lines of a closed section start and end at one line, and a line between them tells
    /// the laws apart, also one on the far side of the axis.
    #[test]
    fn a_line_between_the_borders_tells_the_laws_apart() {
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 2.0));
        let closed = |inner| together(&[line(4.0, 0.0, 1.0), inner, line(4.0, 0.0, 1.0)], axis);
        let shown = Some(Pair::Together { telling: true });
        assert_eq!(closed(line(5.0, 0.3, 1.0)), shown);
        assert_eq!(closed(line(-5.0, 0.3, 1.0)), shown);
        assert_eq!(closed(line(5.0, 0.3, 0.0)), Some(Pair::Apart));
    }

    /// The degree-1 surface that `across` lines of `poles` poles along the path span, with the
    /// path along u where `along_u` holds, else along v.
    fn swept(poles: usize, across: usize, along_u: bool) -> NurbsSurface {
        let rows = (0..across)
            .map(|at| {
                let at = cadmpeg_core::convert::f64_from_index(at).expect("a small index");
                line(4.0 + at / 10.0, at / 20.0, 1.0)[..poles].to_vec()
            })
            .collect::<Vec<_>>();
        let grid = if along_u {
            (0..poles)
                .map(|step| rows.iter().map(|row| row[step]).collect())
                .collect()
        } else {
            rows
        };
        let axis = |count: usize| {
            let inner = (0..count)
                .map(|knot| cadmpeg_core::convert::f64_from_index(knot).expect("a small index"));
            let last = cadmpeg_core::convert::f64_from_index(count - 1).expect("a small index");
            let knots: Vec<f64> = std::iter::once(0.0).chain(inner).chain([last]).collect();
            NurbsSurfaceAxis::new(1, knots, false)
        };
        let (u, v) = if along_u {
            (poles, across)
        } else {
            (across, poles)
        };
        NurbsSurface::from_lanes(axis(u), axis(v), NurbsSurfaceLanes::new(grid, None), false)
            .expect("a surface")
    }

    /// The direction along the path is found by its turn and rise, whichever direction holds more
    /// poles.
    #[test]
    fn the_border_lines_run_along_the_path() {
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let pitch = 0.2 * std::f64::consts::TAU;
        for along_u in [true, false] {
            for (poles, across) in [(30, 3), (6, 12)] {
                let lines =
                    lines_along(&swept(poles, across, along_u), axis, pitch).expect("lines");
                assert_eq!(lines[0], line(4.0, 0.0, 1.0)[..poles]);
                assert_eq!(
                    together(&lines, axis),
                    Some(Pair::Together { telling: true })
                );
                // A helix of another pitch does not run along either direction.
                assert_eq!(
                    lines_along(&swept(poles, across, along_u), axis, 3.0 * pitch),
                    None
                );
            }
        }
    }
}
