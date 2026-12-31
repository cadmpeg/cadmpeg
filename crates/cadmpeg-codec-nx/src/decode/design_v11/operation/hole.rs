// SPDX-License-Identifier: Apache-2.0
//! The design operation of a hole.

use std::collections::BTreeSet;

use cadmpeg_ir::design::construction::{kinds, AnyConstruction, AxisValue, Construction, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    Bore, Cone, Hole, HoleBottom, HoleHead, HolePositions, HoleShape,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::scalar::{NonzeroVector3, UnitVector3};

/// How near a half turn a stored tip angle is to state a flat hole bottom.
const FLAT_TIP_TOLERANCE_RAD: f64 = 1.0e-9;

use super::{coincident, mark_dim_bound, resolved_construction, unread, ParameterIndex, Stated};
use crate::native::operation::{
    Hole as HoleRecord, HoleChamfer, HoleExtent, HoleHead as HeadRecord, HolePosition, Operation,
};
use crate::om::feature_constructions::ResolvedHoleShape;

pub(super) fn state(
    hole: &HoleRecord,
    operation: &Operation,
    parameters: &ParameterIndex<'_>,
) -> Stated {
    let mut bound = BTreeSet::new();
    let mut diameter = hole.diameter.map(Dimension::Literal);
    let mut head = head(hole.head);
    let mut bottom = None;
    let mut extent = hole.extent.map(|extent| match extent {
        HoleExtent::Through => Limit::ThroughAll,
        HoleExtent::Blind(depth) => Limit::Amount(Dimension::Literal(depth.into())),
    });

    if let Some(resolved) = &hole.resolved {
        let mut bore_dia_value = hole.diameter.map(PositiveLength::get);
        let dia_name = match &resolved.shape {
            ResolvedHoleShape::SimpleBlind {
                diameter_expression,
                ..
            }
            | ResolvedHoleShape::SimpleOpen {
                diameter_expression,
                ..
            }
            | ResolvedHoleShape::HeadedBlind {
                diameter_expression,
                ..
            }
            | ResolvedHoleShape::HeadedOpen {
                diameter_expression,
                ..
            } => diameter_expression.as_str(),
        };
        if let Some(dim) = parameters.positive_length_dim(dia_name) {
            mark_dim_bound(&mut bound, operation, &dim);
            if let Some(param) = parameters.unique(dia_name, Quantity::LENGTH) {
                bore_dia_value = ParameterIndex::cached_number(param);
            }
            diameter = Some(dim);
        }

        let resolve_head = |head: &mut Option<HoleHead>,
                            bound: &mut BTreeSet<String>,
                            head_dia_name: &str,
                            second_name: &str| {
            let head_dia = parameters.positive_length_dim(head_dia_name).filter(|_| {
                let Some(bore_val) = bore_dia_value else {
                    return true;
                };
                parameters
                    .unique(head_dia_name, Quantity::LENGTH)
                    .and_then(ParameterIndex::cached_number)
                    .is_none_or(|head_val| head_val > bore_val)
            });
            if let Some(cbore_depth) = parameters.positive_length_dim(second_name) {
                if let Some(ref d) = head_dia {
                    mark_dim_bound(bound, operation, d);
                }
                mark_dim_bound(bound, operation, &cbore_depth);
                *head = Some(HoleHead::Counterbore {
                    diameter: head_dia,
                    depth: Some(cbore_depth),
                });
            } else if let Some(csink_angle) = parameters.interior_angle_dim(second_name) {
                if let Some(ref d) = head_dia {
                    mark_dim_bound(bound, operation, d);
                }
                mark_dim_bound(bound, operation, &csink_angle);
                *head = Some(HoleHead::Countersink(Cone {
                    diameter: head_dia,
                    angle: Some(csink_angle),
                    ..Cone::new()
                }));
            }
        };

        let resolve_bottom = |bottom: &mut Option<HoleBottom>,
                              bound: &mut BTreeSet<String>,
                              tip_name: Option<&str>| {
            let Some(tip_name) = tip_name else {
                return;
            };
            if let Some(angle_dim) = parameters.interior_angle_dim(tip_name) {
                mark_dim_bound(bound, operation, &angle_dim);
                *bottom = Some(HoleBottom::DrillPoint {
                    angle: Some(angle_dim),
                    depth_to: None,
                });
            } else if let Some(param) = parameters.unique(tip_name, Quantity::ANGLE) {
                if ParameterIndex::cached_number(param).is_some_and(|angle| {
                    angle == 0.0 || HoleBottom::is_flat_tip_angle(angle, FLAT_TIP_TOLERANCE_RAD)
                }) {
                    *bottom = Some(HoleBottom::Flat);
                }
            }
        };

        let resolve_blind = |extent: &mut Option<Limit<Length>>,
                             bottom: &mut Option<HoleBottom>,
                             bound: &mut BTreeSet<String>,
                             depth_expression: &str,
                             tip_angle_expression: Option<&str>| {
            if let Some(depth_dim) = parameters.positive_length_dim(depth_expression) {
                mark_dim_bound(bound, operation, &depth_dim);
                let len_dim = match depth_dim {
                    Dimension::Parameter(id) => Dimension::Parameter(id),
                    Dimension::Negated(id) => Dimension::Negated(id),
                    Dimension::Literal(v) => Dimension::Literal(v.into()),
                };
                *extent = Some(Limit::Amount(len_dim));
            }
            resolve_bottom(bottom, bound, tip_angle_expression);
        };

        match &resolved.shape {
            ResolvedHoleShape::SimpleBlind {
                depth_expression,
                tip_angle_expression,
                ..
            } => {
                if head.is_none() {
                    head = Some(HoleHead::Plain);
                }
                resolve_blind(
                    &mut extent,
                    &mut bottom,
                    &mut bound,
                    depth_expression,
                    tip_angle_expression.as_deref(),
                );
            }
            ResolvedHoleShape::SimpleOpen { through, .. } => {
                if head.is_none() {
                    head = Some(HoleHead::Plain);
                }
                if extent.is_none() {
                    extent = Some(if *through {
                        Limit::ThroughAll
                    } else {
                        Limit::ToGeometry {
                            target: unread(),
                            offset: None,
                            extend: None,
                            far: None,
                        }
                    });
                }
            }
            ResolvedHoleShape::HeadedBlind {
                head_diameter_expression,
                depth_expression,
                head_second_expression,
                tip_angle_expression,
                ..
            } => {
                resolve_head(
                    &mut head,
                    &mut bound,
                    head_diameter_expression,
                    head_second_expression,
                );
                resolve_blind(
                    &mut extent,
                    &mut bottom,
                    &mut bound,
                    depth_expression,
                    tip_angle_expression.as_deref(),
                );
            }
            ResolvedHoleShape::HeadedOpen {
                head_diameter_expression,
                head_second_expression,
                through,
                ..
            } => {
                resolve_head(
                    &mut head,
                    &mut bound,
                    head_diameter_expression,
                    head_second_expression,
                );
                if extent.is_none() {
                    extent = Some(if *through {
                        Limit::ThroughAll
                    } else {
                        Limit::ToGeometry {
                            target: unread(),
                            offset: None,
                            extend: None,
                            far: None,
                        }
                    });
                }
            }
        }
    }

    let (positions, direction) = if !hole.positions.is_empty() {
        (positions(&hole.positions), direction(&hole.positions))
    } else if let Some(resolved) = &hole.resolved {
        if let Some((origin, dir)) = resolved.direct_placement {
            (
                HolePositions::Placed(vec![resolved_construction(Some(origin))]),
                Some(resolved_construction(Some(dir))),
            )
        } else if !resolved.package_points.is_empty() {
            (
                HolePositions::Placed(
                    resolved
                        .package_points
                        .iter()
                        .copied()
                        .map(|pt| resolved_construction(Some(pt)))
                        .collect(),
                ),
                None,
            )
        } else {
            (
                HolePositions::Points {
                    points: unread(),
                    centers: None,
                },
                None,
            )
        }
    } else {
        (
            HolePositions::Points {
                points: unread(),
                centers: None,
            },
            None,
        )
    };

    let mut stated = Stated::partly_read(FeatureOperation::Hole(Box::new(Hole {
        direction,
        extent,
        ..Hole::new(
            positions,
            HoleShape::Bore(Bore {
                diameter,
                head,
                bottom,
                near_chamfer: hole.near_chamfer.map(chamfer),
                far_chamfer: hole.far_chamfer.map(chamfer),
                ..Bore::new()
            }),
        )
    })));
    stated.bound = bound;
    stated
}

const CONE: Cone = Cone::new();

fn head(head: HeadRecord) -> Option<HoleHead> {
    Some(match head {
        HeadRecord::Unread => return None,
        HeadRecord::Plain => HoleHead::Plain,
        HeadRecord::Counterbore(size) => HoleHead::Counterbore {
            diameter: size.map(|size| Dimension::Literal(size.diameter)),
            depth: size.map(|size| Dimension::Literal(size.depth)),
        },
        HeadRecord::Countersink => HoleHead::Countersink(CONE),
    })
}

fn chamfer(chamfer: HoleChamfer) -> Cone {
    match chamfer {
        HoleChamfer::Unread => CONE,
        HoleChamfer::Measured(size) => Cone {
            diameter: Some(Dimension::Literal(size.diameter)),
            depth: None,
            angle: Some(Dimension::Literal(size.angle)),
        },
    }
}

fn unit(direction: NonzeroVector3) -> Option<UnitVector3> {
    UnitVector3::normalized_nonzero(direction.into())
}

fn positions(positions: &[HolePosition]) -> HolePositions {
    let placed = positions
        .iter()
        .map(position)
        .collect::<Option<Vec<_>>>()
        .filter(|placed| !placed.is_empty());
    placed.map_or_else(
        || HolePositions::Points {
            points: unread(),
            centers: None,
        },
        HolePositions::Placed,
    )
}

fn position(position: &HolePosition) -> Option<Construction<kinds::Point>> {
    Some(match *position {
        HolePosition::Directed { position, .. } => resolved_construction(Some(position)),
        HolePosition::Axis { origin, axis } => coincident(
            Subject::Whole,
            AnyConstruction::Axis(resolved_construction(Some(AxisValue {
                origin,
                direction: unit(axis)?,
            }))),
        ),
    })
}

fn direction(positions: &[HolePosition]) -> Option<Construction<kinds::Direction>> {
    let mut shared = None;
    for position in positions {
        let HolePosition::Directed { direction, .. } = *position else {
            return None;
        };
        if shared.is_some_and(|shared| shared != direction) {
            return None;
        }
        shared = Some(direction);
    }
    Some(resolved_construction(Some(unit(shared?)?)))
}
