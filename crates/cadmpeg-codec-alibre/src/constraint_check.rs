// SPDX-License-Identifier: Apache-2.0
//! Agreement of the constraints of a sketch with its stored geometry
//! (`alibre.md` §4.3).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::stated_relation::CurvePoint;
use std::collections::BTreeMap;

use crate::frame::Vec2;
use crate::sketch::{Constraint, Curve, Primitive, SketchAxis, SketchPoint};

const HOLDS_WITHIN_MM: f64 = 1e-5;

pub(crate) struct Geometry<'a> {
    points: BTreeMap<u32, &'a SketchPoint>,
    curves: BTreeMap<u32, Curve>,
}

fn meet(a: Vec2, b: Vec2) -> bool {
    (a[0] - b[0]).hypot(a[1] - b[1]) <= HOLDS_WITHIN_MM
}

impl<'a> Geometry<'a> {
    pub(crate) fn new(points: &BTreeMap<u32, &'a SketchPoint>, primitives: &[Primitive]) -> Self {
        Self {
            points: points.clone(),
            curves: primitives
                .iter()
                .map(|primitive| (primitive.record, primitive.curve))
                .collect(),
        }
    }

    pub(crate) fn refuses(&self, constraint: &Constraint) -> Option<&'static str> {
        match *constraint {
            Constraint::Distance { .. } => None,
            Constraint::Coincident { a, b, .. } => {
                let (Some(a), Some(b)) = (self.points.get(&a), self.points.get(&b)) else {
                    return Some("a point of the pair is not read");
                };
                (!meet(a.position, b.position)).then_some("the two points lie apart")
            }
            Constraint::Parallel { line, axis, .. } => {
                let Some(Curve::Line { start, end }) = self.curves.get(&line) else {
                    return Some("the pair names no line that is read");
                };
                let across = match axis {
                    SketchAxis::X => end[1] - start[1],
                    SketchAxis::Y => end[0] - start[0],
                };
                (across.abs() > HOLDS_WITHIN_MM)
                    .then_some("the line is not parallel to the sketch axis")
            }
        }
    }

    pub(crate) fn refuses_own_point(&self, kind: i64, point: u32) -> Option<&'static str> {
        let Some((point, (owner, role))) = self
            .points
            .get(&point)
            .and_then(|point| Some((point, point.owner?)))
        else {
            return Some("the point of the pair is not read");
        };
        let stated = match kind {
            2 => role == CurvePoint::Center,
            6 => matches!(role, CurvePoint::Start | CurvePoint::End),
            _ => false,
        };
        if !stated {
            return Some("the pair kind does not agree with the role of the point on its curve");
        }
        let place = match (self.curves.get(&owner), role) {
            (Some(Curve::Line { start, .. } | Curve::Arc { start, .. }), CurvePoint::Start) => {
                start
            }
            (Some(Curve::Line { end, .. } | Curve::Arc { end, .. }), CurvePoint::End) => end,
            (
                Some(Curve::Circle { center, .. } | Curve::Arc { center, .. }),
                CurvePoint::Center,
            ) => center,
            _ => return Some("the pair names no curve that is read"),
        };
        (!meet(point.position, *place))
            .then_some("the point lies apart from its place on the curve")
    }
}
