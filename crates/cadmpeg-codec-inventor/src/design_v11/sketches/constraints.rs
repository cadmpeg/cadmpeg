// SPDX-License-Identifier: Apache-2.0
//! Established sketch relations in the v11 operand vocabulary.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::ScalarDimension;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{
    DistanceAxis, Operand, Planar, RadialMeasure, SketchConstraint, SketchRelation,
};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::projection::sketch::{self, Loci};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::sketches::{
    SketchConstraint as LegacyConstraint, SketchConstraintDefinitionInput as Kind,
    SketchCoordinateAxis, SketchEntity, SketchEntityId, SketchId, SketchLocus,
};

fn entity(id: &SketchEntityId) -> Operand<Planar> {
    Operand::Entity(id.clone())
}

fn locus(value: &SketchLocus) -> Option<Operand<Planar>> {
    match value {
        SketchLocus::Entity(id) => Some(entity(id)),
        _ => None,
    }
}

pub(super) fn project(
    source: &LegacyConstraint,
    kinds: &BTreeMap<cadmpeg_ir::features::ParameterId, cadmpeg_ir::design::units::ValueKind>,
    entities: &[SketchEntity],
) -> SketchConstraint<Planar> {
    let codec = cadmpeg_core::nonblank_literal!("inventor");
    let kind = source.definition.kind();
    let mut native_options = sketch::native_options(&codec, kind);
    if let Some(value) = source.orientation {
        native_options.insert(
            cadmpeg_ir::codec_name!("inventor:orientation"),
            NativeOption::Integer(Dimension::Literal(i64::from(value))),
        );
    }
    let relation = relation(kind).unwrap_or_else(|| {
        let values = sketch::dimension_parameter(kind, |_, id| match kinds.get(id) {
            Some(cadmpeg_ir::design::units::ValueKind::Quantity(quantity)) => Some(*quantity),
            _ => None,
        })
        .and_then(|(id, quantity)| scalar_parameter(id, quantity))
        .into_iter()
        .collect();
        sketch::native_relation(
            &codec,
            kind,
            values,
            &EntityLoci {
                entities,
                sketch: &source.sketch,
            },
            &Anchor::Input,
        )
    });
    SketchConstraint {
        id: source.id.clone(),
        sketch: source.sketch.clone(),
        relation,
        name: source.name.clone(),
        active: source.active.map(Dimension::Literal),
        native_options,
        source_settings: BTreeMap::default(),
        native_ref: source.native_ref.clone(),
    }
}

pub(super) fn loss(
    source: &LegacyConstraint,
    kinds: &BTreeMap<cadmpeg_ir::features::ParameterId, cadmpeg_ir::design::units::ValueKind>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let kind = source.definition.kind();
    if !matches!(kind, Kind::Native { .. }) && relation(kind).is_some() {
        return None;
    }
    let missing_parameter = match kind {
        Kind::Native {
            parameter: Some(id),
            ..
        } => match kinds.get(id) {
            Some(cadmpeg_ir::design::units::ValueKind::Quantity(quantity)) => {
                scalar_parameter(id, *quantity).is_none()
            }
            _ => true,
        },
        _ => false,
    };
    let detail = if missing_parameter {
        "The parameter binding is omitted because its quantity is not supported."
    } else {
        "Native relation semantics and source details without a typed home are not stated."
    };
    Some(
        crate::loss::InventorLossCode::SketchDesignConstraintNative
            .note(format!("Sketch constraint {}: {detail}", source.id)),
    )
}

struct EntityLoci<'a> {
    entities: &'a [SketchEntity],
    sketch: &'a SketchId,
}

impl Loci for EntityLoci<'_> {
    fn operand(&self, value: &SketchLocus) -> Option<Operand<Planar>> {
        locus(value)
    }

    fn position(&self, _: &SketchLocus) -> Option<[f64; 2]> {
        None
    }

    fn record(
        &self,
        operand: &cadmpeg_ir::sketches::SketchNativeOperand,
    ) -> Option<Operand<Planar>> {
        let native = operand.native_ref.as_deref()?;
        let mut named = self.entities.iter().filter(|entity| {
            &entity.sketch == self.sketch && entity.native_ref.as_deref() == Some(native)
        });
        match (named.next(), named.next()) {
            (Some(entity), None) => Some(self.entity(entity.id())),
            _ => None,
        }
    }
}

fn scalar_parameter(
    id: &cadmpeg_ir::features::ParameterId,
    quantity: cadmpeg_ir::design::units::Quantity,
) -> Option<ScalarDimension> {
    use cadmpeg_ir::design::units::Quantity;
    if quantity == Quantity::LENGTH {
        Some(ScalarDimension::Length(Dimension::Parameter(id.clone())))
    } else if quantity == Quantity::ANGLE {
        Some(ScalarDimension::Angle(Dimension::Parameter(id.clone())))
    } else if quantity == Quantity::REAL {
        Some(ScalarDimension::Ratio(Dimension::Parameter(id.clone())))
    } else {
        None
    }
}

fn relation(kind: &Kind) -> Option<SketchRelation<Planar>> {
    Some(match kind {
        Kind::Coincident { entities } if entities.len() == 2 => SketchRelation::Coincident {
            a: entity(&entities[0]),
            b: entity(&entities[1]),
        },
        Kind::CoincidentLoci { loci } if loci.len() == 2 => SketchRelation::Coincident {
            a: locus(&loci[0])?,
            b: locus(&loci[1])?,
        },
        Kind::PointOnObject { point, entity: id } => SketchRelation::Coincident {
            a: locus(point)?,
            b: entity(id),
        },
        Kind::Concentric { first, second } => SketchRelation::Concentric {
            a: entity(first),
            b: entity(second),
        },
        Kind::Collinear { first, second } => SketchRelation::Collinear {
            a: entity(first),
            b: entity(second),
        },
        Kind::Parallel { first, second } => SketchRelation::Parallel {
            a: entity(first),
            b: entity(second),
        },
        Kind::Perpendicular { first, second } => SketchRelation::Perpendicular {
            a: entity(first),
            b: entity(second),
        },
        Kind::Tangent { first, second } => SketchRelation::Tangent {
            a: entity(first),
            b: entity(second),
            contact: None,
        },
        Kind::Horizontal { entity: id } => SketchRelation::Horizontal {
            a: entity(id),
            b: None,
        },
        Kind::Vertical { entity: id } => SketchRelation::Vertical {
            a: entity(id),
            b: None,
        },
        Kind::Fixed { entity: id } => SketchRelation::Fixed { of: entity(id) },
        Kind::Equal { first, second } => SketchRelation::Equal {
            members: vec![entity(first), entity(second)],
        },
        Kind::Midpoint {
            point: SketchLocus::Entity(point),
            entity: id,
        } => SketchRelation::Midpoint {
            point: point.clone(),
            of: entity(id),
        },
        Kind::SameCoordinate { relation } => match relation.axis() {
            SketchCoordinateAxis::U => SketchRelation::Vertical {
                a: locus(relation.first())?,
                b: Some(locus(relation.second())?),
            },
            SketchCoordinateAxis::V => SketchRelation::Horizontal {
                a: locus(relation.first())?,
                b: Some(locus(relation.second())?),
            },
        },
        Kind::Symmetric {
            first,
            second,
            axis,
        } => SketchRelation::Symmetric {
            a: locus(first)?,
            b: locus(second)?,
            about: entity(axis),
        },
        Kind::EqualDistance { first, second } => SketchRelation::EqualDistance {
            first: [locus(&first.first)?, locus(&first.second)?],
            second: [locus(&second.first)?, locus(&second.second)?],
        },
        Kind::DistanceLoci {
            first,
            second,
            parameter,
        } => SketchRelation::Distance {
            a: locus(first)?,
            b: locus(second)?,
            along: Some(DistanceAxis::Aligned),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::HorizontalDistance {
            first,
            second,
            parameter,
        } => SketchRelation::Distance {
            a: locus(first)?,
            b: locus(second)?,
            along: Some(DistanceAxis::Horizontal),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::VerticalDistance {
            first,
            second,
            parameter,
        } => SketchRelation::Distance {
            a: locus(first)?,
            b: locus(second)?,
            along: Some(DistanceAxis::Vertical),
            doubled: None,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::Radius { entity, parameter } => SketchRelation::Radial {
            of: entity.clone(),
            measure: RadialMeasure::Radius,
            value: Dimension::Parameter(parameter.clone()),
        },
        Kind::Diameter { entity, parameter } => SketchRelation::Radial {
            of: entity.clone(),
            measure: RadialMeasure::Diameter,
            value: Dimension::Parameter(parameter.clone()),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
