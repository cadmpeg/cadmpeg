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
/// How far the ratio of the distances of two lines from the axis has to lie
/// from one, so that the pair tells the laws apart.
const MIN_LINE_RATIO: f64 = 1.0e-2;
/// The fewest poles of a line that runs along the path.
const MIN_LINE_POLES: usize = 8;

/// Whether the solid shows that the section of the sweep follows the helix of
/// `path`: every NURBS face that the sweep made keeps its two border lines
/// together about the axis, and one of them tells the laws apart.
pub(super) fn follows_helix(reader: &Reader<'_>, path: &records::Feature) -> bool {
    let context = reader.context;
    let Some(fit) = context.read.objects.helix_fits.get(&path.id) else {
        return false;
    };
    let Some(source) = reader.record.source_value() else {
        return false;
    };
    let mut told = false;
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
        match borders(nurbs).and_then(|lines| pair(&lines, fit.origin, fit.axis)) {
            Some(Pair::Together { telling }) => told |= telling,
            Some(Pair::Apart) | None => return false,
        }
    }
    told
}

/// The first and the last pole line of `surface` along its longer direction.
fn borders(surface: &NurbsSurface) -> Option<[Vec<Point3>; 2]> {
    let (u, v) = (surface.u_count(), surface.v_count());
    let along_v = v >= u;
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
    Some([line(0)?, line(across.checked_sub(1)?)?])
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

/// How the two `lines` lie to each other about the axis from `origin` along
/// `axis`. `None` where they are too short or meet the axis.
fn pair(lines: &[Vec<Point3>; 2], origin: Point3, axis: Vector3) -> Option<Pair> {
    let [first, second] = lines;
    if first.len() != second.len() || first.len() < MIN_LINE_POLES {
        return None;
    }
    let length = axis.norm();
    let along = Vector3::new(axis.x / length, axis.y / length, axis.z / length);
    let split = |point: &Point3| {
        let from = point.vector_from(origin);
        let height = from.dot(along);
        let radial = Vector3::new(
            from.x - along.x * height,
            from.y - along.y * height,
            from.z - along.z * height,
        );
        (radial, height)
    };
    let relation = |(one, other): (&Point3, &Point3)| {
        let ((from, low), (to, high)) = (split(one), split(other));
        let (near, far) = (from.norm(), to.norm());
        if near <= EPS_LINE_PAIR || far <= EPS_LINE_PAIR {
            return None;
        }
        let angle = along.dot(from.cross(to)).atan2(from.dot(to));
        Some([far / near, angle, high - low])
    };
    let mut relations = first.iter().zip(second).map(relation);
    let start = relations.next()??;
    for next in relations {
        let next = next?;
        let changed = start
            .iter()
            .zip(next)
            .any(|(start, next)| (start - next).abs() > EPS_LINE_PAIR);
        if changed {
            return Some(Pair::Apart);
        }
    }
    Some(Pair::Together {
        telling: (start[0] - 1.0).abs() >= MIN_LINE_RATIO,
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::{pair, Pair};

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
        pair(&[line(4.0, 0.0, 1.0), second], axis.0, axis.1)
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
    }

    #[test]
    fn short_lines_show_nothing() {
        let short = |line: Vec<Point3>| line[..4].to_vec();
        let axis = (Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
        let lines = [short(line(4.0, 0.0, 1.0)), short(line(5.0, 0.0, 1.0))];
        assert_eq!(pair(&lines, axis.0, axis.1), None);
    }
}
