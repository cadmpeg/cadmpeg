// SPDX-License-Identifier: Apache-2.0

use std::cmp::Ordering;
use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::numeric::planar::{orientation, segments_intersect};

use super::{refuse, Curve};

fn key(p: Point2) -> [u64; 2] {
    [p.u, p.v].map(|x| cadmpeg_ir::math::normalize_zero(x).to_bits())
}

pub(super) fn check(geometry: &[Curve]) -> Result<(), CodecError> {
    let mut lines = Vec::new();
    let mut circles = 0;
    let mut adjacent = BTreeMap::<_, Vec<_>>::new();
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
                if start == end {
                    return Err(refuse("zero-length profile line"));
                }
                let (a, b) = (start.get(), end.get());
                adjacent.entry(key(a)).or_default().push(key(b));
                adjacent.entry(key(b)).or_default().push(key(a));
                lines.push(if a.u <= b.u { (a, b) } else { (b, a) });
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
    let mut next = key(lines[0].0);
    let mut previous = key(lines[0].1);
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
    lines.sort_by(|(a, _), (b, _)| a.u.total_cmp(&b.u));
    for (i, &(a, b)) in lines.iter().enumerate() {
        for &(c, d) in &lines[i + 1..] {
            if c.u > b.u {
                break;
            }
            let common = if a == c {
                Some((a, b, d))
            } else if a == d {
                Some((a, b, c))
            } else if b == c {
                Some((b, a, d))
            } else if b == d {
                Some((b, a, c))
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
            } else if segments_intersect(a, b, c, d, 0.0) {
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
        check(&rectangle).unwrap();
        let bowtie = check(&polygon(&[(0., 0.), (3., 2.), (3., 0.), (0., 2.)]))
            .expect_err("self-intersecting bowtie must be refused");
        assert!(
            matches!(&bowtie, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{bowtie}"
        );
        // Vertex (1, 0) also touches the non-adjacent bottom edge, which is checked before the
        // shared-endpoint collinear overlap check.
        let overlap = check(&polygon(&[(0., 0.), (3., 0.), (1., 0.), (0., 2.)]))
            .expect_err("overlapping collinear edges must be refused");
        assert!(
            matches!(&overlap, CodecError::NotImplemented(reason) if reason.contains("self-intersecting profile")),
            "{overlap}"
        );
        rectangle.extend(polygon(&[(1., 0.5), (2., 0.5), (2., 1.)]));
        let disconnected = check(&rectangle).expect_err("disconnected inner loop must be refused");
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
        check(&rectangle).expect("endpoints differing by 1e-12 must close");
    }
}
