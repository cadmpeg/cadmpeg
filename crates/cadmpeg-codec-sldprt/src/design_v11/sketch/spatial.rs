// SPDX-License-Identifier: Apache-2.0
//! The spatial sketches of a part.

use std::collections::HashMap;

use cadmpeg_ir::design::construction::ScalarDimension;
use std::f64::consts::TAU;

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DistanceAxis, EntityDefinition, EntityForm, Operand, SketchConstraint,
    SketchEntity, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::stated_relation::{
    CurvePoint, EntityClass, Place, SketchPlaces, StatedRelation, Statement,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::geometry::analytic::{CircleCurve, LineCurve};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::units::UnitVector3;

use super::records::{self, only, Records};
use super::relations::{native_name, native_operands, operand_options};
use super::{Context, Sketches};
use crate::design_read::spatial_sketches::{
    self as record, SpatialSketchConstraintDefinitionInput as Kind,
    SpatialSketchGeometryDefinition as Geometry,
};

/// A spatial sketch, its entities, and its relations.
#[derive(Debug)]
pub(in crate::design_v11) struct Restated {
    pub(in crate::design_v11) sketch: SpatialSketch,
    pub(in crate::design_v11) configuration: Option<String>,
    pub(in crate::design_v11) entities: Vec<SketchEntity<Spatial>>,
    pub(in crate::design_v11) constraints: Vec<SketchConstraint<Spatial>>,
    /// The lines with no direction, stated by their native kind.
    pub(in crate::design_v11) native_entities: Vec<SpatialSketchEntityId>,
    /// The relations stated by their native kind.
    pub(in crate::design_v11) native_relations: Vec<SpatialSketchConstraintId>,
    /// The dimensions that bind no parameter of the design.
    pub(in crate::design_v11) unbound: Vec<SpatialSketchConstraintId>,
    /// The entities whose point record is no position of a hole
    /// ([`crate::design_read::sketches::Helper::no_position`]).
    pub(in crate::design_v11) helper_points:
        HashMap<SpatialSketchEntityId, crate::design_read::sketches::Helper>,
}

impl Restated {
    /// The points of the sketch that are positions of a hole, each with its
    /// place in model space: no construction points and no helper points.
    pub(in crate::design_v11) fn position_points(
        &self,
    ) -> impl Iterator<Item = (&SketchEntity<Spatial>, [f64; 3])> {
        self.entities
            .iter()
            .filter(|entity| entity.construction != Some(true))
            .filter(|entity| !self.helper_points.contains_key(&entity.id))
            .filter_map(|entity| match entity.definition.solved_curve()? {
                SpatialCurve::Point(point) => {
                    let at = point.get();
                    Some((entity, [at.x, at.y, at.z]))
                }
                SpatialCurve::Bounded(_) => None,
            })
    }
}

/// State `read` as the sketch of `owner`, whose selections anchor at `at`. Its
/// dimensions bind the parameters of the tree.
pub(super) fn restate(
    owner: &FeatureId,
    read: &record::SpatialSketch,
    context: &Context<'_>,
    at: &Anchor,
    out: &mut Sketches,
) {
    let unread = records::Spatial::default();
    let stated = context.records.spatial(&read.id).unwrap_or(&unread);
    let carried = only(
        stated
            .entities
            .iter()
            .filter_map(|entity| Some((entity.native_ref.as_deref()?, entity.id()))),
    );
    let mut restated = Restated {
        configuration: read.configuration.clone(),
        sketch: SpatialSketch {
            id: read.id.clone(),
            owner: owner.clone(),
            name: read.name.clone(),
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: read.native_ref.clone().and_then(native_record_id),
        },
        entities: Vec::new(),
        constraints: Vec::new(),
        native_entities: Vec::new(),
        native_relations: Vec::new(),
        unbound: Vec::new(),
        helper_points: HashMap::new(),
    };
    for entity in &stated.entities {
        if let Some(helper) = entity.helper.filter(|helper| helper.no_position()) {
            restated.helper_points.insert(entity.id().clone(), helper);
        }
        let curve = curve(&entity.geometry);
        let shape = match entity.geometry.definition() {
            Geometry::Point { .. } => "point",
            Geometry::Line { .. } => "line",
            Geometry::Arc(_) => "arc",
        };
        if curve.is_none() {
            restated.native_entities.push(entity.id().clone());
        }
        restated.entities.push(SketchEntity {
            id: entity.id().clone(),
            sketch: read.id.clone(),
            definition: curve.map_or_else(
                || EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(native_name(shape))),
                    solved: None,
                },
                EntityDefinition::Free,
            ),
            roles: Vec::new(),
            construction: entity.construction,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: entity.native_ref.clone().and_then(native_record_id),
        });
    }
    let mut places = Places(
        stated
            .entities
            .iter()
            .map(|entity| (entity.id(), &entity.geometry))
            .collect(),
    );
    for constraint in &stated.constraints {
        let id = constraint.id.clone();
        let kind = constraint.definition.kind();
        let dimension = dimension(kind, context.records);
        let bound = dimension.filter(|(parameter, _)| context.entries.contains(parameter));
        out.bound
            .extend(bound.map(|(parameter, quantity)| (parameter.clone(), quantity)));
        if dimension.is_some() && bound.is_none() {
            restated.unbound.push(id.clone());
        }
        let value = dimension.and_then(|(parameter, quantity)| match bound {
            Some(_) => ScalarDimension::bound(parameter.clone(), quantity),
            None => {
                let source = context.records.parameter(parameter)?;
                ScalarDimension::literal(source.stored(quantity)?, quantity)
            }
        });
        let (name, stated, stored, native_options) = match kind {
            Kind::PointLineDistance { point, line, .. } => (
                "point_line_distance",
                StatedRelation::Distance {
                    between: [(point, None), (line, None)],
                    along: DistanceAxis::Aligned,
                    doubled: false,
                },
                Vec::new(),
                NativeOptions::new(),
            ),
            Kind::Native {
                native_kind,
                operands,
                ..
            } => (
                native_kind.as_str(),
                StatedRelation::Other(Vec::new()),
                native_operands(operands, at, |operand| {
                    let native = operand.native_ref.as_deref()?;
                    carried.get(native).map(|id| (*id).clone())
                }),
                operand_options(operands),
            ),
        };
        let statement = stated
            .typed(&mut places, value.as_ref(), false)
            .unwrap_or_else(|| {
                restated.native_relations.push(id.clone());
                let values = value.into_iter().collect();
                let native = stated.native(native_name(name), stored, &mut places, values);
                Statement::Relations(native, Vec::new())
            });
        restated.constraints.extend(
            statement.constraints(
                id,
                &read.id,
                native_options,
                constraint
                    .native_ref
                    .clone()
                    .and_then(native_record_id)
                    .as_ref(),
            ),
        );
    }
    out.spatial.push(restated);
}

fn curve(geometry: &record::SpatialSketchGeometry) -> Option<SpatialCurve> {
    match geometry.definition() {
        Geometry::Point { position } => Some(SpatialCurve::Point(*position)),
        Geometry::Line { start, end } => {
            let along = end.get().vector_from(start.get());
            let direction = UnitVector3::normalized_nonzero(FiniteVector3::new(along)?)?;
            Some(SpatialCurve::Bounded(BoundedCurve {
                carrier: InlineCurve::Line(LineCurve::new(*start, direction)),
                range: Some(IncreasingParameterInterval::new([0.0, along.norm()])?),
            }))
        }
        Geometry::Arc(arc) => arc_curve(arc),
    }
}

/// The circle of `arc` with its start at the parameter zero.
fn arc_curve(arc: &record::SpatialArc) -> Option<SpatialCurve> {
    let center = arc.center.get();
    let [first, last] = [arc.start, arc.end].map(|end| end.get().vector_from(center));
    let radius = first.norm();
    let normal = arc.normal;
    // The start can depart from the plane of the normal by the tolerance of the arc.
    let along = first.dot(normal);
    let across = Vector3::new(
        first.x - along * normal.x,
        first.y - along * normal.y,
        first.z - along * normal.z,
    );
    let across = *UnitVector3::normalized(across)?.as_raw();
    let angle = first.cross(last).dot(normal).atan2(first.dot(last));
    let turn = if arc.start == arc.end {
        TAU
    } else {
        angle.rem_euclid(TAU)
    };
    let circle = CircleCurve::try_new(center, normal, across, radius).ok()?;
    Some(SpatialCurve::Bounded(BoundedCurve {
        carrier: InlineCurve::Circle(circle),
        range: Some(IncreasingParameterInterval::new([0.0, turn])?),
    }))
}

/// The parameter that the dimension `kind` names and the quantity it
/// measures: that of the value its record stores for a native dimension.
fn dimension<'k>(kind: &'k Kind, records: &Records<'_>) -> Option<(&'k ParameterId, Quantity)> {
    match kind {
        Kind::PointLineDistance { parameter, .. } => Some((parameter, Quantity::LENGTH)),
        Kind::Native { parameter, .. } => {
            let parameter = parameter.as_ref()?;
            Some((parameter, records.parameter(parameter)?.quantity()?))
        }
    }
}

/// The entities of one spatial sketch. Its relations name no point of a
/// curve.
struct Places<'a>(HashMap<&'a SpatialSketchEntityId, &'a record::SpatialSketchGeometry>);

impl SketchPlaces<Spatial> for Places<'_> {
    fn entity(&self, entity: &SpatialSketchEntityId) -> Operand<Spatial> {
        Operand::Entity(entity.clone())
    }

    fn point(&mut self, _: &SpatialSketchEntityId, _: CurvePoint) -> Option<Operand<Spatial>> {
        None
    }

    fn position(&mut self, _: Place<'_, SpatialSketchEntityId>) -> Option<[f64; 2]> {
        None
    }

    fn class(&self, entity: &SpatialSketchEntityId) -> Option<EntityClass> {
        Some(match self.0.get(entity)?.definition() {
            Geometry::Point { .. } => EntityClass::Point,
            Geometry::Line { .. } => EntityClass::Line,
            Geometry::Arc(_) => EntityClass::Circle,
        })
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::units::FinitePoint3;

    use super::{arc_curve, record};

    /// The stored points of an arc can depart from one circle by a rounding.
    #[test]
    fn an_arc_with_rounded_points_has_a_circle() {
        const DEPARTURE: f64 = 5.0e-6;
        let points = |start: [f64; 3], pole: [f64; 3]| {
            [start, [0.0, 10.0, 0.0], [0.0; 3], pole]
                .map(|[x, y, z]| FinitePoint3::new(Point3::new(x, y, z)).unwrap())
        };
        for (start, pole) in [
            ([10.0, 0.0, 0.0], [0.0, 0.0, 10.0 + DEPARTURE]),
            ([10.0, 0.0, DEPARTURE], [0.0, 0.0, 10.0]),
        ] {
            for reversed in [false, true] {
                let arc = record::SpatialArc::from_points(points(start, pole), reversed);
                let arc = arc.expect("an arc within the tolerance");
                assert!((arc.normal.norm() - 1.0).abs() < 1.0e-12);
                assert!(arc_curve(&arc).is_some());
            }
        }
    }
}
