// SPDX-License-Identifier: Apache-2.0
//! The spatial sketches of a part.

use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::SpatialSketchConstraintId;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DistanceAxis, EntityDefinition, EntityForm, Operand, SketchConstraint,
    SketchEntity, SketchRelation, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::units::UnitVector3;

use super::records::{self, only, Records};
use super::relations::{native_name, native_operands, operand_options, Value};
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
        std::collections::HashMap<SpatialSketchEntityId, crate::design_read::sketches::Helper>,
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
        helper_points: std::collections::HashMap::new(),
    };
    for entity in &stated.entities {
        if let Some(helper) = entity.helper.filter(|helper| helper.no_position()) {
            restated.helper_points.insert(entity.id().clone(), helper);
        }
        let curve = curve(&entity.geometry);
        if curve.is_none() {
            restated.native_entities.push(entity.id().clone());
        }
        restated.entities.push(SketchEntity {
            id: entity.id().clone(),
            sketch: read.id.clone(),
            definition: curve.map_or_else(
                || EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(native_name("line"))),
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
            Some(_) => Some(Value::Bound(parameter)),
            None => context
                .records
                .parameter(parameter)
                .and_then(|source| source.stored(quantity))
                .map(Value::Stored),
        });
        let relation = relation(kind, value).unwrap_or_else(|| {
            restated.native_relations.push(id.clone());
            let value =
                dimension.and_then(|(_, quantity)| value.and_then(|value| value.scalar(quantity)));
            let (name, operands) = match kind {
                Kind::PointLineDistance { point, line, .. } => (
                    "point_line_distance",
                    [point, line].map(|id| Operand::Entity(id.clone())).into(),
                ),
                Kind::Native {
                    native_kind,
                    operands,
                    ..
                } => (
                    native_kind.as_str(),
                    native_operands(operands, at, |operand| {
                        let native = operand.native_ref.as_deref()?;
                        carried.get(native).map(|id| (*id).clone())
                    }),
                ),
            };
            SketchRelation::Native {
                kind: native_name(name),
                operands,
                values: value.into_iter().collect(),
            }
        });
        restated.constraints.push(SketchConstraint {
            id,
            sketch: read.id.clone(),
            relation,
            name: None,
            active: None,
            native_options: match kind {
                Kind::Native { operands, .. } => operand_options(operands),
                Kind::PointLineDistance { .. } => NativeOptions::new(),
            },
            source_settings: NativeOptions::new(),
            native_ref: constraint.native_ref.clone().and_then(native_record_id),
        });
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
    }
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

/// The distance that `kind` states of `value`.
fn relation(kind: &Kind, value: Option<Value<'_>>) -> Option<SketchRelation<Spatial>> {
    let Kind::PointLineDistance { point, line, .. } = kind else {
        return None;
    };
    Some(SketchRelation::Distance {
        a: Operand::Entity(point.clone()),
        b: Operand::Entity(line.clone()),
        along: Some(DistanceAxis::Aligned),
        doubled: None,
        value: value?.length()?,
    })
}
