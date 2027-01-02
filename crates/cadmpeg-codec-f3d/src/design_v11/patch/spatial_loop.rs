// SPDX-License-Identifier: Apache-2.0
//! The closed loop of spatial Sketch curves that one boundary group of a
//! surface patch picks.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ops::sketch::{BoundedCurve, SpatialCurve};
use cadmpeg_ir::design::regions::chains::{chains, Chain};
use cadmpeg_ir::design::selection::{PickTarget, Picked, Witness};
use cadmpeg_ir::eval::decode::curve_point;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::nurbs::nurbs_domain_knots;
use cadmpeg_ir::geometry::{InlineCurve, SolvedCurveGeometry};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, IncreasingParameterInterval};

use super::super::body::Source;

/// The curves of a closed loop, in the order of the loop.
pub(super) struct SpatialLoop<'a> {
    curves: Vec<(&'a SpatialSketchEntityId, &'a InlineCurve)>,
}

impl SpatialLoop<'_> {
    pub(super) fn picks(&self) -> Vec<Picked> {
        self.curves
            .iter()
            .map(|(entity, _)| Picked::new(PickTarget::SpatialSketchEntity((*entity).clone())))
            .collect()
    }

    pub(super) fn witness(&self) -> Witness {
        Witness {
            curves: self
                .curves
                .iter()
                .map(|(_, carrier)| (*carrier).clone())
                .collect(),
            ..Witness::default()
        }
    }
}

/// The loop that the one member of `group` picks. `None` where it picks
/// another form, curves that do not close into one loop, or a Sketch of another
/// component.
pub(super) fn of_group<'a>(
    ctx: &DecodeContext<'_>,
    source: &Source<'a>,
    group: &DesignConstructionOperandGroup,
) -> Result<Option<SpatialLoop<'a>>, CodecError> {
    let [member] = group.members() else {
        return Ok(None);
    };
    let Some(entities) =
        source
            .read
            .spatial_selection_loop(source.scope, source.component, member.value)
    else {
        return Ok(None);
    };
    let distinct = entities
        .iter()
        .map(|entity| &entity.id)
        .collect::<BTreeSet<_>>();
    if distinct.len() != entities.len() {
        return Ok(None);
    }
    let mut curves = Vec::with_capacity(entities.len());
    let mut joined = Vec::with_capacity(entities.len());
    for entity in entities {
        let Some(SpatialCurve::Bounded(piece)) = entity.definition.solved_curve() else {
            return Ok(None);
        };
        curves.push((&entity.id, &piece.carrier));
        match ends(ctx, piece)? {
            Some(Ends::Two(both)) => joined.extend(both),
            Some(Ends::Closed) if distinct.len() == 1 => {
                return Ok(Some(SpatialLoop { curves }));
            }
            Some(Ends::Closed) | None => return Ok(None),
        }
    }
    let tolerance = source.read.tolerances.linear.get();
    let joints = PointGrid::<_, 3>::of(tolerance, joined).joints();
    let found = chains(joints.as_chunks::<2>().0);
    let [Chain::Closed(links)] = found.as_slice() else {
        return Ok(None);
    };
    Ok(Some(SpatialLoop {
        curves: links.iter().map(|link| curves[link.curve]).collect(),
    }))
}

enum Ends {
    Two([Point3; 2]),
    Closed,
}

fn ends(ctx: &DecodeContext<'_>, piece: &BoundedCurve) -> Result<Option<Ends>, CodecError> {
    let stated = piece.range.map(IncreasingParameterInterval::endpoints);
    let (geometry, range) = match (&piece.carrier, stated) {
        (InlineCurve::Circle(_) | InlineCurve::Ellipse(_), None) => {
            return Ok(Some(Ends::Closed));
        }
        (InlineCurve::Nurbs(curve), None) if curve.periodic() => {
            return Ok(Some(Ends::Closed));
        }
        (InlineCurve::Line(line), _) => (SolvedCurveGeometry::Line(*line), stated),
        (InlineCurve::Circle(circle), _) => (SolvedCurveGeometry::Circle(*circle), stated),
        (InlineCurve::Ellipse(ellipse), _) => (SolvedCurveGeometry::Ellipse(*ellipse), stated),
        (InlineCurve::Nurbs(curve), _) => (
            SolvedCurveGeometry::Nurbs(curve.clone()),
            stated
                .or_else(|| nurbs_domain_knots(curve.degree(), curve.knots(), curve.pole_count())),
        ),
        _ => return Ok(None),
    };
    let Some([start, end]) = range else {
        return Ok(None);
    };
    let start = finite_or_refusal(curve_point(ctx, &geometry, start))?;
    let end = finite_or_refusal(curve_point(ctx, &geometry, end))?;
    Ok(start
        .zip(end)
        .map(|(start, end)| Ends::Two([start, end].map(FinitePoint3::get))))
}
