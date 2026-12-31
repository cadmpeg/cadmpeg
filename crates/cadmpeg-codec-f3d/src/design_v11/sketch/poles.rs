// SPDX-License-Identifier: Apache-2.0
//! The points at the poles of a spline, which its control polygon joins (§6.1,
//! Splines).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::unique_index;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::{DefiningRole, EntityRole, Planar, PlanarCurve};
use cadmpeg_ir::design::stated_relation::CurvePoint;

use super::Points;
use crate::design::sketches::{
    polygon_sides, SketchConstraint, SketchConstraintDefinition as Kind,
};

/// The `Pole` roles that the spline groups of a sketch state.
#[derive(Default)]
pub(super) struct Poles<'a> {
    roles: HashMap<&'a SketchEntityId, Vec<EntityRole<Planar>>>,
    consumed: HashSet<&'a SketchConstraintId>,
}

impl<'a> Poles<'a> {
    pub(super) fn new(constraints: &[&'a SketchConstraint], points: &Points<'a>) -> Self {
        let polygons = constraints
            .iter()
            .filter_map(|constraint| {
                let (spline, held) = polygon(&constraint.definition, points)?;
                Some((&constraint.id, spline, held))
            })
            .collect::<Vec<_>>();
        let sole = unique_index(polygons.iter().map(|(_, spline, _)| (*spline, ())));
        let mut poles = Self::default();
        for (group, spline, held) in polygons {
            if sole.get(spline).copied().flatten().is_none() {
                continue;
            }
            for (point, index) in held.into_iter().zip(0..) {
                poles.roles.entry(point).or_default().push(EntityRole {
                    of: spline.clone(),
                    role: DefiningRole::Pole(index),
                });
            }
            poles.consumed.insert(group);
        }
        poles
    }

    pub(super) fn roles(&self, point: &SketchEntityId) -> Vec<EntityRole<Planar>> {
        self.roles.get(point).cloned().unwrap_or_default()
    }

    /// Whether the roles state all that the spline group `id` states.
    pub(super) fn consumed(&self, id: &SketchConstraintId) -> bool {
        self.consumed.contains(id)
    }
}

/// The spline of the group `kind` and the point entity at each of its poles,
/// where the other members are its control polygon: two consecutive lines
/// share a point entity, and the spline ends at the points of the polygon.
fn polygon<'a>(
    kind: &'a Kind,
    points: &Points<'a>,
) -> Option<(&'a SketchEntityId, Vec<&'a SketchEntityId>)> {
    let Kind::SplineGroup { entities } = kind else {
        return None;
    };
    let spline = entities.last()?;
    let Some(PlanarCurve::Nurbs(curve)) = points.curve(spline) else {
        return None;
    };
    let poles = curve.pole_rows();
    let count = poles.count();
    let sides = polygon_sides(
        entities,
        count,
        (0..count).filter_map(|index| poles.point_at(index)),
    )?;
    let weighted = curve
        .weights()
        .is_some_and(|weights| weights.windows(2).any(|pair| pair[0] != pair[1]));
    if curve.periodic() || weighted {
        return None;
    }
    let mut held = Vec::<&SketchEntityId>::with_capacity(count);
    for (line, [first, second]) in sides {
        let Some(PlanarCurve::Line { start, end }) = points.curve(line) else {
            return None;
        };
        if !points.within_linear(*start, first) || !points.within_linear(*end, second) {
            return None;
        }
        let start = points.standing(line, CurvePoint::Start)?;
        match held.last() {
            None => held.push(start),
            Some(last) if *last == start => {}
            Some(_) => return None,
        }
        held.push(points.standing(line, CurvePoint::End)?);
    }
    if points.standing(spline, CurvePoint::Start) != held.first().copied()
        || points.standing(spline, CurvePoint::End) != held.last().copied()
    {
        return None;
    }
    Some((spline, held))
}
