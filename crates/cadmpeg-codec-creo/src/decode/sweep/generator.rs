// SPDX-License-Identifier: Apache-2.0
//! The straight edge between two patches of one stored cylinder.

use crate::decode::surfaces::intersection_resolve::curve_contains_points;
use crate::decode::uniqueness::exactly_one;
use crate::surface::PositionalCylinderFrame;
use crate::vecmath::dot;
use cadmpeg_ir::geometry::{analytic::LineCurve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use std::f64::consts::TAU;

const EPS_GENERATOR_POSITION: f64 = 1.0e-9;
const EPS_GENERATOR_ANGLE: f64 = 1.0e-10;

/// A stored cylinder patch: its frame, and its angular and axial bounds.
#[derive(Clone, Copy)]
pub(in crate::decode) struct CylinderPatch {
    pub(in crate::decode) frame: PositionalCylinderFrame,
    pub(in crate::decode) bounds: [[f64; 2]; 2],
}

impl CylinderPatch {
    /// Whether the angular bounds leave a part of the full turn open. Only then
    /// is an angular bound the edge of the patch.
    pub(in crate::decode) fn is_partial(&self) -> bool {
        let span = self.bounds[0][1] - self.bounds[0][0];
        span > EPS_GENERATOR_ANGLE && span < TAU - EPS_GENERATOR_ANGLE
    }

    /// The unit directions of the frame: reference, its quarter turn and axis.
    fn directions(&self) -> [[f64; 3]; 3] {
        let axis = self.frame.frame().axis();
        let reference = self.frame.frame().ref_direction();
        let quarter = Vector3::from(axis).cross(Vector3::from(reference));
        [reference, quarter.into(), axis]
    }

    /// The model point at an angle and a height.
    fn point(&self, [angle, height]: [f64; 2]) -> [f64; 3] {
        let [u, v, axis] = self.directions();
        let (origin, radius) = (self.frame.frame().origin(), self.frame.radius().get());
        std::array::from_fn(|i| {
            origin[i] + radius * (u[i] * angle.cos() + v[i] * angle.sin()) + axis[i] * height
        })
    }

    /// Whether the patch holds a chart point to within the length `tolerance`,
    /// around the cylinder and along it.
    fn holds(&self, [angle, height]: [f64; 2], tolerance: f64) -> bool {
        let [angular, axial] = self.bounds;
        let turn = (angle - angular[0]).rem_euclid(TAU);
        let slack = (tolerance / self.frame.radius().get()).max(EPS_GENERATOR_ANGLE);
        (turn <= angular[1] - angular[0] + slack || turn >= TAU - slack)
            && height >= axial[0].min(axial[1]) - tolerance
            && height <= axial[0].max(axial[1]) + tolerance
    }

    /// The unit tangent that leads from an angular bound into the patch.
    fn inward(&self, bound: usize) -> [f64; 3] {
        let [u, v, _] = self.directions();
        let (sin, cos) = self.bounds[0][bound].sin_cos();
        let sense = if bound == 0 { 1.0 } else { -1.0 };
        std::array::from_fn(|i| sense * (v[i] * cos - u[i] * sin))
    }
}

/// The two chart paths of an edge: for each face, the first and the last point.
///
/// The record states the eight coordinates directly, or as a counted two-row
/// chart.
pub(in crate::decode) fn chart_paths(body: &[u8]) -> Option<[[[f64; 2]; 2]; 2]> {
    let body = if body.first() == Some(&0xfc) {
        let (count, start) = crate::psb::compact_int(body, 1);
        (count == 2 && start > 1).then_some(())?;
        body.get(start..)?
    } else {
        body
    };
    let values =
        crate::scalar::decode_pcurve_scalar_frame(body, &crate::scalar::ScalarCache::default())?
            .values;
    Some([
        [[values[0], values[1]], [values[4], values[5]]],
        [[values[2], values[3]], [values[6], values[7]]],
    ])
}

/// The generator line that two neighbouring patches of one cylinder share.
///
/// Both patches have one axis line and radius. Exactly one angular bound of each
/// patch contains both edge vertices, and the patches lie on opposite sides of
/// that line. Each path keeps its angle, stays inside its patch and maps to the
/// two vertices in one order, which is the same for both. The line starts at the
/// first point of the path whose angle is exactly constant.
pub(in crate::decode) fn shared_generator(
    patches: &[CylinderPatch; 2],
    paths: [[[f64; 2]; 2]; 2],
    points: [[f64; 3]; 2],
) -> Option<CurveGeometry> {
    let radii = patches.each_ref().map(|patch| patch.frame.radius().get());
    let scale = radii
        .into_iter()
        .chain(
            patches
                .iter()
                .map(|patch| (patch.bounds[1][1] - patch.bounds[1][0]).abs()),
        )
        .fold(1.0, f64::max);
    let tolerance = EPS_GENERATOR_POSITION * scale;
    let agrees = |left: [f64; 3], right: [f64; 3]| {
        left.into_iter()
            .zip(right)
            .all(|(left, right)| (left - right).abs() <= tolerance && (left - right).is_finite())
    };
    let axes = patches.each_ref().map(|patch| patch.frame.frame().axis());
    let origins = patches.each_ref().map(|patch| patch.frame.frame().origin());
    let offset = std::array::from_fn(|i| origins[1][i] - origins[0][i]);
    let along = dot(offset, axes[0]);
    ((radii[0] - radii[1]).abs() <= tolerance
        && (dot(axes[0], axes[1]).abs() - 1.0).abs() <= EPS_GENERATOR_ANGLE
        && agrees(offset, axes[0].map(|component| component * along)))
    .then_some(())?;
    let mut orders = [true; 2];
    let mut inward = [[0.0; 3]; 2];
    for ((patch, path), inward) in patches.iter().zip(paths).zip(&mut inward) {
        let turn = (path[1][0] - path[0][0]).abs();
        (patch.is_partial()
            && turn <= EPS_GENERATOR_ANGLE
            && patch.frame.radius().get() * turn <= tolerance
            && path.into_iter().all(|point| patch.holds(point, tolerance)))
        .then_some(())?;
        let mapped = path.map(|point| patch.point(point));
        orders[0] &= agrees(mapped[0], points[0]) && agrees(mapped[1], points[1]);
        orders[1] &= agrees(mapped[0], points[1]) && agrees(mapped[1], points[0]);
        let bound = exactly_one((0..2).filter(|&bound| {
            points.iter().all(|point| {
                let relative = std::array::from_fn(|i| point[i] - patch.frame.frame().origin()[i]);
                let height = dot(relative, patch.frame.frame().axis());
                agrees(*point, patch.point([patch.bounds[0][bound], height]))
            })
        }))?;
        *inward = patch.inward(bound);
    }
    (matches!(orders, [true, false] | [false, true])
        && dot(inward[0], inward[1]) <= -1.0 + EPS_GENERATOR_ANGLE)
        .then_some(())?;
    let witness = paths
        .iter()
        .position(|path| path[0][0] == path[1][0])
        .unwrap_or(0);
    let line = LineCurve::try_new(
        Point3::from(patches[witness].point(paths[witness][0])),
        Vector3::from(axes[witness]),
    )
    .ok()?;
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(line));
    curve_contains_points(&geometry, points).then_some(geometry)
}

#[cfg(test)]
mod tests {
    use super::{shared_generator, CylinderPatch};
    use crate::test_support::positional_cylinder_frame;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use std::f64::consts::PI;

    const POINTS: [[f64; 3]; 2] = [[2.0, 0.0, 0.0], [2.0, 0.0, 5.0]];

    fn patch(angular: [f64; 2]) -> CylinderPatch {
        CylinderPatch {
            frame: positional_cylinder_frame([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0, None),
            bounds: [angular, [0.0, 5.0]],
        }
    }

    fn path(angle: f64) -> [[f64; 2]; 2] {
        [[angle, 0.0], [angle, 5.0]]
    }

    #[test]
    fn neighbours_share_the_line_from_the_first_chart_point() {
        let Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(line))) = shared_generator(
            &[patch([0.0, 1.0]), patch([-1.0, 0.0])],
            [path(0.0); 2],
            POINTS,
        ) else {
            panic!("shared generator");
        };
        assert_eq!(<[f64; 3]>::from(line.origin().get()), POINTS[0]);
    }

    #[test]
    fn patches_on_one_side_of_a_line_are_not_neighbours_along_it() {
        assert!(shared_generator(
            &[patch([0.0, 1.0]), patch([0.0, 2.0])],
            [path(0.0); 2],
            POINTS,
        )
        .is_none());
    }

    #[test]
    fn descending_heights_bound_the_same_patch() {
        let mut reversed = patch([-1.0, 0.0]);
        reversed.bounds[1].reverse();
        assert!(
            shared_generator(&[patch([0.0, 1.0]), reversed], [path(0.0); 2], POINTS,).is_some()
        );
    }

    #[test]
    fn a_line_inside_a_patch_is_not_its_edge() {
        assert!(shared_generator(
            &[patch([-1.0, 1.0]), patch([-PI, 0.0])],
            [path(0.0); 2],
            POINTS,
        )
        .is_none());
    }
}
