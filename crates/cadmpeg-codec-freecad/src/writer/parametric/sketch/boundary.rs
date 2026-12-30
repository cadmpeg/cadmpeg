// SPDX-License-Identifier: Apache-2.0

use std::cmp::Ordering;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::{orientation, segments_intersect};

use super::{refuse, Curve};

fn vertex_id(vertices: &mut Vec<Point2>, point: Point2, tolerance: f64) -> usize {
    if let Some(index) = vertices
        .iter()
        .position(|known| (known.u - point.u).hypot(known.v - point.v) <= tolerance)
    {
        index
    } else {
        let index = vertices.len();
        vertices.push(point);
        index
    }
}

pub(super) fn check(geometry: &[Curve], tolerance: f64) -> Result<(), CodecError> {
    let mut vertices = Vec::new();
    let mut lines = Vec::new();
    let mut circles = 0;
    let mut adjacent = BTreeMap::<usize, Vec<usize>>::new();
    for curve in geometry {
        match curve {
            Curve::Circle {
                construction: false,
                ..
            } => circles += 1,
            Curve::Line {
                start,
                end,
                construction: false,
            } => {
                let (a, b) = (start.get(), end.get());
                if (a.u - b.u).hypot(a.v - b.v) <= tolerance {
                    return Err(refuse("zero-length profile line"));
                }
                let (va, vb) = (
                    vertex_id(&mut vertices, a, tolerance),
                    vertex_id(&mut vertices, b, tolerance),
                );
                adjacent.entry(va).or_default().push(vb);
                adjacent.entry(vb).or_default().push(va);
                lines.push(if a.u <= b.u {
                    (a, b, va, vb)
                } else {
                    (b, a, vb, va)
                });
            }
            _ => (),
        }
    }
    if circles == 1 && lines.is_empty() {
        return Ok(());
    }
    if circles != 0 || lines.len() < 3 {
        return Err(refuse("profile needs one circle or one closed line loop"));
    }
    let mut next = lines[0].2;
    let mut previous = lines[0].3;
    while let Some(neighbors) = adjacent.remove(&next) {
        let [left, right] = neighbors.as_slice() else {
            return Err(refuse("open or branching profile"));
        };
        let other = if *left == previous { *right } else { *left };
        previous = next;
        next = other;
    }
    if !adjacent.is_empty() {
        return Err(refuse("disconnected or nested profile loops"));
    }
    lines.sort_by(|(a, _, _, _), (b, _, _, _)| a.u.total_cmp(&b.u));
    for (i, &(a, b, va, vb)) in lines.iter().enumerate() {
        for &(c, d, vc, vd) in &lines[i + 1..] {
            if c.u > b.u + tolerance {
                break;
            }
            let common = if va == vc {
                Some((vertices[va], b, d))
            } else if va == vd {
                Some((vertices[va], b, c))
            } else if vb == vc {
                Some((vertices[vb], a, d))
            } else if vb == vd {
                Some((vertices[vb], a, c))
            } else {
                None
            };
            if let Some((shared, p, q)) = common {
                if orientation(shared, p, q) == Some(Ordering::Equal)
                    && (shared.u < p.u.min(q.u)
                        || shared.u > p.u.max(q.u)
                        || shared.v < p.v.min(q.v)
                        || shared.v > p.v.max(q.v))
                {
                    return Err(refuse("overlapping profile edges"));
                }
            } else if segments_intersect(a, b, c, d, tolerance) {
                return Err(refuse("self-intersecting profile"));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::design::point;

    const LINEAR_TOLERANCE: f64 = 1.0e-6;

    #[test]
    fn one_connected_cycle_must_also_be_simple() {
        let polygon = |points: &[(f64, f64)]| {
            points
                .iter()
                .enumerate()
                .map(|(index, &(u, v))| {
                    let (x, y) = points[(index + 1) % points.len()];
                    Curve::Line {
                        start: point(u, v),
                        end: point(x, y),
                        construction: false,
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut rectangle = polygon(&[(0., 0.), (3., 0.), (3., 2.), (0., 2.)]);
        rectangle.swap(0, 2);
        check(&rectangle, LINEAR_TOLERANCE).unwrap();
        let bowtie = check(
            &polygon(&[(0., 0.), (3., 2.), (3., 0.), (0., 2.)]),
            LINEAR_TOLERANCE,
        )
        .expect_err("self-intersecting bowtie must be refused");
        assert!(
            matches!(&bowtie, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{bowtie}"
        );
        // Vertex (1, 0) also touches the non-adjacent bottom edge, which is checked before the
        // shared-endpoint collinear overlap check.
        let overlap = check(
            &polygon(&[(0., 0.), (3., 0.), (1., 0.), (0., 2.)]),
            LINEAR_TOLERANCE,
        )
        .expect_err("overlapping collinear edges must be refused");
        assert!(
            matches!(&overlap, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{overlap}"
        );
        rectangle.extend(polygon(&[(1., 0.5), (2., 0.5), (2., 1.)]));
        let disconnected = check(&rectangle, LINEAR_TOLERANCE)
            .expect_err("disconnected inner loop must be refused");
        assert!(
            matches!(&disconnected, CodecError::NotImplemented(reason) if reason.contains("disconnected or nested profile loops")),
            "{disconnected}"
        );
    }

    #[test]
    fn closed_loop_within_linear_tolerance_is_accepted() {
        let rectangle = vec![
            Curve::Line {
                start: point(0.0, 0.0),
                end: point(3.0, 0.0),
                construction: false,
            },
            Curve::Line {
                start: point(3.0, 1.0e-12),
                end: point(3.0, 2.0),
                construction: false,
            },
            Curve::Line {
                start: point(3.0, 2.0),
                end: point(0.0, 2.0),
                construction: false,
            },
            Curve::Line {
                start: point(0.0, 2.0),
                end: point(0.0, 0.0),
                construction: false,
            },
        ];
        check(&rectangle, LINEAR_TOLERANCE).expect("endpoints differing by 1e-12 must close");
    }
}
