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
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::Reader;
use crate::records;
use crate::resolved_features::helix::axial_sweep;

const EPS_LINE_PAIR: f64 = 1.0e-4;
const MIN_LINE_CHANGE: f64 = 1.0e-2;
const MIN_LINE_RATIO: f64 = 1.0e-2;
const EPS_LEAD_SHARE: f64 = 1.0e-2;
const MIN_LINE_TURN: f64 = 0.1;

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

fn lines_along(
    surface: &NurbsSurface,
    (origin, axis): (Point3, Vector3),
    pitch: f64,
) -> Option<Vec<Vec<Point3>>> {
    let axis = UnitVector3::normalized(axis)?;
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
            .all(|line| runs_along(line, (origin, axis), pitch))
            .then_some(lines)
    });
    match (u, v) {
        (Some(lines), None) | (None, Some(lines)) => Some(lines),
        _ => None,
    }
}

fn runs_along(line: &[Point3], (origin, axis): (Point3, UnitVector3), pitch: f64) -> bool {
    let Some((turned, rise)) = axial_sweep(line, origin, axis, std::f64::consts::FRAC_PI_2) else {
        return false;
    };
    let (turned, rise) = (turned.abs(), rise.abs());
    let lead = pitch.abs() * turned / std::f64::consts::TAU;
    turned >= MIN_LINE_TURN && (rise - lead).abs() <= EPS_LEAD_SHARE * lead
}

#[derive(Debug, PartialEq, Eq)]
enum Pair {
    Together { telling: bool },
    Apart,
}

fn together(lines: &[Vec<Point3>], (origin, axis): (Point3, Vector3)) -> Option<Pair> {
    let axis = UnitVector3::normalized(axis)?;
    let (first, others) = lines.split_first()?;
    let (mut told, mut unread) = (false, others.is_empty());
    for other in others {
        match pair([first, other], (origin, axis)) {
            Some(Pair::Together { telling }) => told |= telling,
            Some(Pair::Apart) => return Some(Pair::Apart),
            None => unread = true,
        }
    }
    (!unread).then_some(Pair::Together { telling: told })
}

fn pair([first, second]: [&[Point3]; 2], (origin, axis): (Point3, UnitVector3)) -> Option<Pair> {
    if first.len() != second.len() {
        return None;
    }
    let relation = |(one, other): (&Point3, &Point3)| {
        let from_vec = one.vector_from(origin);
        let to_vec = other.vector_from(origin);
        let (low, high) = (from_vec.dot(*axis.as_raw()), to_vec.dot(*axis.as_raw()));
        let (from, to) = (
            axis.perpendicular_part(from_vec),
            axis.perpendicular_part(to_vec),
        );
        let (near, far) = (from.norm(), to.norm());
        if !near.is_finite() || !far.is_finite() || near <= EPS_LINE_PAIR || far <= EPS_LINE_PAIR {
            return None;
        }
        let angle = axis.as_raw().dot(from.cross(to)).atan2(from.dot(to));
        angle.is_finite().then_some([far / near, angle, high - low])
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
    fn a_section_of_fixed_orientation_or_with_a_twist_does_not() {
        assert_eq!(lines(line(5.0, 0.3, 0.0)), Some(Pair::Apart));
        assert_eq!(lines(line(5.0, 0.3, 1.1)), Some(Pair::Apart));
        assert_eq!(lines(line(5.0, 0.3, 1.000_2)), None);
    }

    #[test]
    fn the_scale_of_the_section_does_not_set_the_tolerance_of_its_ratio() {
        let helix = |radius: f64, noise: f64| {
            (0_u8..40)
                .map(|step| {
                    let angle = f64::from(step) * 0.3;
                    let radius = radius + if step % 2 == 0 { noise } else { -noise };
                    Point3::new(radius * angle.cos(), radius * angle.sin(), 0.2 * angle)
                })
                .collect::<Vec<_>>()
        };
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        assert_eq!(
            together(&[helix(0.01, 1.0e-6), helix(100.0, 0.0)], axis),
            Some(Pair::Together { telling: true })
        );
    }

    #[test]
    fn a_line_between_the_borders_tells_the_laws_apart() {
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 2.0));
        let closed = |inner| together(&[line(4.0, 0.0, 1.0), inner, line(4.0, 0.0, 1.0)], axis);
        let shown = Some(Pair::Together { telling: true });
        assert_eq!(closed(line(5.0, 0.3, 1.0)), shown);
        assert_eq!(closed(line(-5.0, 0.3, 1.0)), shown);
        assert_eq!(closed(line(5.0, 0.3, 0.0)), Some(Pair::Apart));
    }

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
                assert_eq!(
                    lines_along(&swept(poles, across, along_u), axis, 3.0 * pitch),
                    None
                );
            }
        }
    }

    #[test]
    fn zero_axis_and_aliased_pole_rows_are_rejected() {
        let zero_axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 0.0));
        let row_a = line(4.0, 0.0, 1.0);
        let row_b = line(5.0, 0.3, 1.0);
        assert_eq!(together(&[row_a, row_b], zero_axis), None);

        // Coarse pole row jumping 1.2 * PI per step aliases in atan2 to -0.8 * PI.
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let step_angle = 1.2 * std::f64::consts::PI;
        let wrapped_step = 0.8 * std::f64::consts::PI;
        let aliased_pitch = std::f64::consts::TAU / wrapped_step;
        let rows: Vec<Vec<Point3>> = (0..3_usize)
            .map(|at| {
                let r = 4.0 + f64::from(u32::try_from(at).unwrap());
                (0..6_usize)
                    .map(|k| {
                        let k = f64::from(u32::try_from(k).unwrap());
                        let angle = k * step_angle;
                        Point3::new(r * angle.cos(), r * angle.sin(), k)
                    })
                    .collect()
            })
            .collect();
        let make_axis = |count: usize| {
            let inner = (0..count)
                .map(|knot| cadmpeg_core::convert::f64_from_index(knot).expect("a small index"));
            let last = cadmpeg_core::convert::f64_from_index(count - 1).expect("a small index");
            let knots: Vec<f64> = std::iter::once(0.0).chain(inner).chain([last]).collect();
            NurbsSurfaceAxis::new(1, knots, false)
        };
        let coarse = NurbsSurface::from_lanes(
            make_axis(3),
            make_axis(6),
            NurbsSurfaceLanes::new(rows, None),
            false,
        )
        .expect("a surface");
        assert_eq!(lines_along(&coarse, axis, aliased_pitch), None);
    }
}
