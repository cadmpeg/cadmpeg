// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::numeric::planar::polygon_is_simple;

use super::{refuse, Curve};

pub(super) fn check(geometry: &[Curve], tolerance: f64) -> Result<(), CodecError> {
    let mut points = Vec::new();
    let mut circles = 0;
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
                points.extend([a, b]);
            }
            _ => (),
        }
    }
    let joints = PointGrid::<_, 2>::of(tolerance, points.iter().copied()).joints();
    let ends = joints.as_chunks::<2>().0;
    if circles == 1 && ends.is_empty() {
        return Ok(());
    }
    if circles != 0 || ends.len() < 3 {
        return Err(refuse("profile needs one circle or one closed line loop"));
    }
    let parts = chains(ends);
    if !parts.iter().all(|part| matches!(part, Chain::Closed(_))) {
        return Err(refuse("open or branching profile"));
    }
    let [Chain::Closed(links)] = parts.as_slice() else {
        return Err(refuse("disconnected or nested profile loops"));
    };
    let ring = links
        .iter()
        .map(|link| points[ends[link.curve][usize::from(link.reversed)]])
        .collect::<Vec<_>>();
    if !polygon_is_simple(&ring, tolerance) {
        return Err(refuse("self-intersecting profile"));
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
