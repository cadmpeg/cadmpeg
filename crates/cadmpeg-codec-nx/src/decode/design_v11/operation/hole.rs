// SPDX-License-Identifier: Apache-2.0
//! The design operation of a hole.

use cadmpeg_ir::design::construction::{kinds, AnyConstruction, AxisValue, Construction, Subject};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{Bore, Cone, Hole, HoleHead, HolePositions, HoleShape};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::units::FiniteNonzeroSquaredNormVector3;
use cadmpeg_ir::units::UnitVector3;

use super::{coincident, resolved_construction, unread};
use crate::native::operation::{
    Hole as HoleRecord, HoleChamfer, HoleExtent, HoleHead as HeadRecord, HolePosition,
};

pub(super) fn state(hole: &HoleRecord) -> FeatureOperation {
    FeatureOperation::Hole(Box::new(Hole {
        positions: positions(&hole.positions),
        start: None,
        direction: direction(&hole.positions),
        shape: HoleShape::Bore(Bore {
            diameter: hole.diameter.map(Dimension::Literal),
            head: head(hole.head),
            taper: None,
            bottom: None,
            near_chamfer: hole.near_chamfer.map(chamfer),
            neck_chamfer: None,
            far_chamfer: hole.far_chamfer.map(chamfer),
        }),
        extent: hole.extent.map(|extent| match extent {
            HoleExtent::Through => Limit::ThroughAll,
            HoleExtent::Blind(depth) => Limit::Amount(Dimension::Literal(depth.into())),
        }),
        standard: None,
        thread: None,
        targets: None,
        series: Vec::new(),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

const CONE: Cone = Cone {
    diameter: None,
    depth: None,
    angle: None,
};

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

fn unit(direction: FiniteNonzeroSquaredNormVector3) -> Option<UnitVector3> {
    UnitVector3::normalized_nonzero(direction.into())
}

/// The positions of a hole. Where the decoder reads only the line a hole lies
/// on, its position is a point on that line.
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

/// The drilling direction that every position states.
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
