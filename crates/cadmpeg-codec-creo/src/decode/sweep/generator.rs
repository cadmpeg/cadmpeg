// SPDX-License-Identifier: Apache-2.0
//! The straight edge between two patches of one stored cylinder.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::decode::analytic::equations::CylinderEquation;
use crate::decode::surfaces::intersection_resolve::curve_contains_points;
use crate::surface::PositionalCylinderFrame;
use crate::uniqueness::exactly_one;
use crate::vecmath::dot;
use cadmpeg_ir::geometry::{analytic::LineCurve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use std::f64::consts::TAU;

const EPS_GENERATOR_POSITION: f64 = 1.0e-9;
const EPS_GENERATOR_ANGLE: f64 = 1.0e-10;

#[derive(Clone, Copy)]
pub(in crate::decode) struct CylinderPatch {
    pub(in crate::decode) frame: PositionalCylinderFrame,
    pub(in crate::decode) bounds: [[f64; 2]; 2],
}

impl CylinderPatch {
    pub(in crate::decode) fn is_partial(&self) -> bool {
        let span = self.bounds[0][1] - self.bounds[0][0];
        span > EPS_GENERATOR_ANGLE && span < TAU - EPS_GENERATOR_ANGLE
    }

    fn directions(&self) -> [[f64; 3]; 3] {
        let axis = self.frame.frame().axis();
        let reference = self.frame.frame().ref_direction();
        let quarter = Vector3::from(axis).cross(Vector3::from(reference));
        [reference, quarter.into(), axis]
    }

    fn point(&self, [angle, height]: [f64; 2]) -> [f64; 3] {
        let [u, v, axis] = self.directions();
        let (origin, radius) = (self.frame.frame().origin(), self.frame.radius().get());
        std::array::from_fn(|i| {
            origin[i] + radius * (u[i] * angle.cos() + v[i] * angle.sin()) + axis[i] * height
        })
    }

    fn holds(&self, [angle, height]: [f64; 2], tolerance: f64) -> bool {
        let [angular, axial] = self.bounds;
        let turn = f64::rem_euclid(angle - angular[0], TAU);
        let slack = (tolerance / self.frame.radius().get()).max(EPS_GENERATOR_ANGLE);
        (turn <= angular[1] - angular[0] + slack || turn >= TAU - slack)
            && height >= axial[0].min(axial[1]) - tolerance
            && height <= axial[0].max(axial[1]) + tolerance
    }

    fn inward(&self, bound: usize) -> [f64; 3] {
        let [u, v, _] = self.directions();
        let (sin, cos) = self.bounds[0][bound].sin_cos();
        let sense = if bound == 0 { 1.0 } else { -1.0 };
        std::array::from_fn(|i| sense * (v[i] * cos - u[i] * sin))
    }
}

pub(in crate::decode) fn chart_paths(body: &[u8]) -> Option<[[[f64; 2]; 2]; 2]> {
    let body = if body.first() == Some(&0xfc) {
        let (count, start) = crate::psb::compact_int(body, 1)?;
        (count == 2).then_some(())?;
        body.get(start..)?
    } else {
        body
    };
    let values = crate::curve::body::endpoint_prefix(body, &crate::scalar::ScalarCache::default())
        .filter(|(_, end)| *end == body.len())?
        .0
        .values;
    Some([
        [[values[0], values[1]], [values[4], values[5]]],
        [[values[2], values[3]], [values[6], values[7]]],
    ])
}

pub(in crate::decode) fn shared_generator_line(
    faces: &[CylinderEquation; 2],
    origin: [f64; 3],
    direction: [f64; 3],
    points: [[f64; 3]; 2],
) -> Option<CurveGeometry> {
    faces[0].is_same(&faces[1]).then_some(())?;
    let line = LineCurve::try_new(Point3::from(origin), Vector3::from(direction)).ok()?;
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(line));
    curve_contains_points(&geometry, points).then_some(geometry)
}

type ResolvedCurveGenerator<'a> = (
    &'a crate::curve::CurveParameterRecord,
    [CylinderPatch; 2],
    [[[f64; 2]; 2]; 2],
);

pub(in crate::decode) fn resolve_curve_generator<'a>(
    parameters: &'a [crate::curve::CurveParameterRecord],
    row: &crate::curve::CurveTopologyRow,
    mut patch_for_face: impl FnMut(u32) -> Option<CylinderPatch>,
) -> Option<ResolvedCurveGenerator<'a>> {
    let record = exactly_one(
        parameters
            .iter()
            .filter(|record| record.curve_id == row.id && record.type_byte == row.type_byte),
    )?;
    let [Some(first_face), Some(second_face)] = row.faces else {
        return None;
    };
    let [Some(first), Some(second)] =
        [first_face, second_face].map(|face| patch_for_face(face.get()))
    else {
        return None;
    };
    let paths = chart_paths(&record.body)?;
    Some((record, [first, second], paths))
}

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
    let equations = patches
        .each_ref()
        .map(|patch| CylinderEquation::from(&patch.frame));
    equations[0].is_same(&equations[1]).then_some(())?;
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
    shared_generator_line(
        &equations,
        patches[witness].point(paths[witness][0]),
        patches[witness].frame.frame().axis(),
        points,
    )
}

#[cfg(test)]
mod tests {
    use super::{chart_paths, shared_generator, CylinderEquation, CylinderPatch};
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
    fn chart_paths_share_the_owned_endpoint_quarter_reading() {
        let expected = Some([[[0.25; 2]; 2]; 2]);
        assert_eq!(chart_paths(&[0x0d, 0xe6, 0xe6, 0xe4]), expected);
        assert_eq!(chart_paths(&[0xfc, 2, 0x0d, 0xe6, 0xe6, 0xe4]), expected);
        assert!(chart_paths(&[0x0d, 0xe6, 0xe6]).is_none());
        assert!(chart_paths(&[0xfc, 3, 0x0d, 0xe6, 0xe6, 0xe4]).is_none());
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
    fn patches_with_tilted_axes_share_no_cylinder() {
        let tilted = CylinderPatch {
            frame: positional_cylinder_frame(
                [0.0; 3],
                [0.0, 1.0e-5, 1.0],
                [1.0, 0.0, 0.0],
                2.0,
                None,
            ),
            ..patch([-1.0, 0.0])
        };
        let equation = |patch: &CylinderPatch| CylinderEquation {
            origin: patch.frame.frame().origin(),
            axis: patch.frame.frame().axis(),
            ref_direction: patch.frame.frame().ref_direction(),
            radius: patch.frame.radius().get(),
        };
        let upright = patch([0.0, 1.0]);
        assert!(equation(&upright).is_same(&equation(&upright)));
        assert!(!equation(&upright).is_same(&equation(&tilted)));
        assert!(shared_generator(&[upright, tilted], [path(0.0); 2], POINTS).is_none());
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
