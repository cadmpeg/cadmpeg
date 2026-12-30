// SPDX-License-Identifier: Apache-2.0
//! Strict containment of circular holes in a planar cap.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

const EPS_CAP_CONTAINMENT: f64 = 1.0e-9;

pub(in crate::decode) fn convex_polygon_contains_circles(
    polygon: &[[f64; 2]],
    circles: &[([f64; 2], f64)],
) -> bool {
    if polygon.len() < 3 || polygon.iter().flatten().any(|value| !value.is_finite()) {
        return false;
    }
    let scale = polygon
        .iter()
        .flat_map(|point| {
            [
                (point[0] - polygon[0][0]).abs(),
                (point[1] - polygon[0][1]).abs(),
            ]
        })
        .chain(circles.iter().map(|(_, radius)| *radius))
        .fold(1.0_f64, f64::max);
    let tolerance = EPS_CAP_CONTAINMENT * scale;
    let cross = |first: [f64; 2], second: [f64; 2], point: [f64; 2]| {
        (second[0] - first[0]).mul_add(
            point[1] - first[1],
            -(second[1] - first[1]) * (point[0] - first[0]),
        )
    };
    let winding = cross(polygon[0], polygon[1], polygon[2]).signum();
    if !winding.is_finite() || winding == 0.0 {
        return false;
    }
    for (index, first) in polygon.iter().copied().enumerate() {
        let Some(next) = index
            .checked_add(1)
            .and_then(|next| next.checked_rem(polygon.len()))
        else {
            return false;
        };
        let second = polygon[next];
        let length = (second[0] - first[0]).hypot(second[1] - first[1]);
        if !length.is_finite() || length <= tolerance {
            return false;
        }
        if polygon.iter().copied().enumerate().any(|(vertex, point)| {
            vertex != index
                && vertex != next
                && winding * cross(first, second, point) / length <= tolerance
        }) || circles.iter().any(|(center, radius)| {
            !radius.is_finite()
                || *radius <= 0.0
                || winding * cross(first, second, *center) / length <= *radius + tolerance
        }) {
            return false;
        }
    }
    circles_are_separate(circles, tolerance)
}

pub(in crate::decode) fn polygon_contains_circles(
    polygon: &[[f64; 2]],
    circles: &[([f64; 2], f64)],
) -> bool {
    if polygon.len() < 3 || polygon.iter().flatten().any(|value| !value.is_finite()) {
        return false;
    }
    let scale = polygon
        .iter()
        .flat_map(|point| {
            [
                (point[0] - polygon[0][0]).abs(),
                (point[1] - polygon[0][1]).abs(),
            ]
        })
        .chain(circles.iter().map(|(_, radius)| *radius))
        .fold(1.0_f64, f64::max);
    let tolerance = EPS_CAP_CONTAINMENT * scale;
    let finite = |point: [f64; 2]| {
        cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(point[0], point[1]))
    };
    circles.iter().all(|(center, radius)| {
        let Some(finite_center) = finite(*center) else {
            return false;
        };
        radius.is_finite()
            && *radius > 0.0
            && crate::decode::analytic::carriers::polygon_strictly_contains(polygon, *center)
            && (0..polygon.len()).all(|index| {
                let Some(next) = index
                    .checked_add(1)
                    .and_then(|next| next.checked_rem(polygon.len()))
                else {
                    return false;
                };
                let [Some(first), Some(second)] = [polygon[index], polygon[next]].map(finite)
                else {
                    return false;
                };
                cadmpeg_ir::numeric::planar::point_segment_distance(finite_center, first, second)
                    > *radius + tolerance
            })
    }) && circles_are_separate(circles, tolerance)
}

fn circles_are_separate(circles: &[([f64; 2], f64)], tolerance: f64) -> bool {
    !circles
        .iter()
        .enumerate()
        .any(|(index, (first, first_radius))| {
            index
                .checked_add(1)
                .and_then(|next| circles.get(next..))
                .is_none_or(|rest| {
                    rest.iter().any(|(second, second_radius)| {
                        (first[0] - second[0]).hypot(first[1] - second[1])
                            <= first_radius + second_radius + tolerance
                    })
                })
        })
}
