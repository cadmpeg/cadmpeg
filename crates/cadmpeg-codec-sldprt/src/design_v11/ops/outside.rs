// SPDX-License-Identifier: Apache-2.0
//! The rows of the sketch relation tables that name entities outside their sketch.

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{FeatureId, SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::names::{CodecName, GenerationRole, Generator, NameKind, TopoName};
use cadmpeg_ir::design::ops::sketch::{
    Derivation, DerivationMode, Operand, Planar, SketchConstraint, SketchRelation,
};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, Selection};
use cadmpeg_ir::design::stated_relation::Statement;

use super::super::swept::Context;
use super::picks::TEMPORARY_AXIS_CLASS;
use super::{Out, Reader};
use crate::carchive::reader::{WalkedEntity, WalkedProjection};
use crate::design_read::relations::{ArrayKind, RowRelations};

/// The end of the id of the second relation of a coradial row.
const EQUAL_TAIL: &str = "equal";

/// The code of a row whose first entity is the projection of the second.
const USE_EDGE: u32 = 32;

/// An operand of a row: an entity of its sketch, or what the row names outside it.
#[derive(Debug, Clone)]
pub(in crate::design_v11) enum Place {
    Own(SketchEntityId),
    Outside(Option<WalkedProjection>),
}

/// A row of the relation table of a sketch of the feature `owner`.
#[derive(Debug, Clone)]
pub(in crate::design_v11) struct Row {
    pub(in crate::design_v11) relation: SketchConstraintId,
    pub(in crate::design_v11) owner: FeatureId,
    pub(in crate::design_v11) code: u32,
    pub(in crate::design_v11) operands: Vec<(ArrayKind, Place)>,
}

/// What the rows state.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Stated {
    pub(in crate::design_v11) relations: Vec<(SketchConstraintId, Statement<Planar>)>,
    /// The entities that are projections of model geometry, by the row that states each.
    pub(in crate::design_v11) derived: Vec<(SketchConstraintId, SketchEntityId, Derivation)>,
    /// The rows with an operand that has no name in the design.
    pub(in crate::design_v11) unnamed: Vec<SketchConstraintId>,
}

pub(in crate::design_v11) fn rows(
    features: &[Feature],
    context: &Context<'_>,
    (rows, read): (&[Row], &RowRelations),
    constraints: &[SketchConstraint<Planar>],
    out: &mut Out,
) -> Stated {
    let mut stated = Stated::default();
    let geometry_hole_profiles = std::collections::HashMap::new();
    for row in rows {
        let feature = features.iter().find(|feature| feature.id == row.owner);
        let Some((feature, record)) =
            feature.and_then(|feature| Some((feature, context.read.record(feature)?)))
        else {
            continue;
        };
        let reader = Reader {
            feature,
            record,
            context,
            geometry_hole_profiles: &geometry_hole_profiles,
            body: true,
            out,
        };
        let native = constraints.iter().find(|native| native.id == row.relation);
        let Some(SketchRelation::Native { operands, .. }) = native.map(|native| &native.relation)
        else {
            continue;
        };
        let mut unnamed = false;
        let operands = row
            .operands
            .iter()
            .zip(operands)
            .map(|((kind, place), stored)| {
                let operand = match place {
                    Place::Own(entity) => Operand::Entity(kept(context, entity).clone()),
                    Place::Outside(projection) => {
                        let picked = projection
                            .as_ref()
                            .and_then(|projection| reader.projected(projection, read));
                        unnamed |= picked.is_none();
                        picked.map_or_else(
                            || stored.clone(),
                            |picked| {
                                Operand::Model(Box::new(Selection::one(Anchor::Input, picked)))
                            },
                        )
                    }
                };
                (*kind, operand)
            });
        let operands = operands.collect::<Vec<_>>();
        if row.code == USE_EDGE {
            let Some((entity, source)) = projection(operands) else {
                continue;
            };
            let derivation = Derivation::new(DerivationMode::Project, source);
            let relation = row.relation.clone();
            stated.derived.push((relation, entity, derivation));
        } else {
            let Some(statement) = relation(row.code, operands) else {
                continue;
            };
            stated.relations.push((row.relation.clone(), statement));
        }
        if unnamed {
            stated.unnamed.push(row.relation.clone());
        }
    }
    stated
}

/// The entity that states what `entity` stated, where the design leaves that out as a repeat.
fn kept<'a>(context: &'a Context<'_>, entity: &'a SketchEntityId) -> &'a SketchEntityId {
    let mut merged = context.merged.iter();
    let kept = merged.find(|(dropped, _)| &dropped.id == entity);
    kept.map_or(entity, |(_, kept)| kept)
}

/// The entity of the sketch and the model entity that a use-edge row names.
fn projection(
    operands: Vec<(ArrayKind, Operand<Planar>)>,
) -> Option<(SketchEntityId, OrderedSelection)> {
    let [(_, one), (_, other)] = <[_; 2]>::try_from(operands).ok()?;
    match (one, other) {
        (Operand::Entity(entity), Operand::Model(source))
        | (Operand::Model(source), Operand::Entity(entity)) => Some((entity, *source)),
        _ => None,
    }
}

/// The relation of a row of code `code` between `operands`, in stored order.
fn relation(code: u32, operands: Vec<(ArrayKind, Operand<Planar>)>) -> Option<Statement<Planar>> {
    use ArrayKind::{Arc, Line, Point};
    let mut points = Vec::new();
    let mut curves = Vec::new();
    let kinds = operands.iter().map(|(kind, _)| *kind).collect::<Vec<_>>();
    let mut stored = operands.into_iter().map(|(_, operand)| operand);
    let one = |relation| Some(Statement::Relations(relation, Vec::new()));
    match (code, kinds.as_slice()) {
        (4, [Line]) | (4 | 25, [Point, Point]) => one(SketchRelation::Horizontal {
            a: stored.next()?,
            b: stored.next(),
        }),
        (5, [Line]) | (5 | 26, [Point, Point]) => one(SketchRelation::Vertical {
            a: stored.next()?,
            b: stored.next(),
        }),
        (6, [Line | Arc, Arc] | [Arc, Line]) => one(SketchRelation::Tangent {
            a: stored.next()?,
            b: stored.next()?,
            contact: None,
        }),
        (7, [Line, Line]) => one(SketchRelation::Parallel {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (8, [Line, Line]) => one(SketchRelation::Perpendicular {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (27, [Line, Line]) => one(SketchRelation::Collinear {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (10, [Arc, Arc]) => one(SketchRelation::Concentric {
            a: stored.next()?,
            b: stored.next()?,
        }),
        (14, [Line, Line] | [Arc, Arc]) => one(SketchRelation::Equal {
            members: stored.collect(),
        }),
        (28, [Arc, Arc]) => {
            let (a, b) = (stored.next()?, stored.next()?);
            let members = vec![a.clone(), b.clone()];
            Some(Statement::Relations(
                SketchRelation::Concentric { a, b },
                vec![(EQUAL_TAIL.to_owned(), SketchRelation::Equal { members })],
            ))
        }
        (11, [Point, Point, Line] | [Arc, Arc, Line]) => one(SketchRelation::Symmetric {
            a: stored.next()?,
            b: stored.next()?,
            about: stored.next()?,
        }),
        (17, [_]) => one(SketchRelation::Fixed { of: stored.next()? }),
        (9, [Point, _] | [_, Point]) | (12, [Point, Line] | [Line, Point]) => {
            for (kind, operand) in kinds.iter().zip(stored) {
                match kind {
                    Point => points.push(operand),
                    Line | Arc => curves.push(operand),
                }
            }
            let mut places = points.into_iter().chain(curves);
            let (a, b) = (places.next()?, places.next()?);
            match (code, a) {
                (9, a) => one(SketchRelation::Coincident { a, b }),
                (_, Operand::Entity(point)) => one(SketchRelation::Midpoint { point, of: b }),
                _ => None,
            }
        }
        _ => None,
    }
}

impl Reader<'_> {
    /// The pick of what a record projected from outside its sketch names.
    fn projected(&self, projection: &WalkedProjection, read: &RowRelations) -> Option<Picked> {
        let entity = projection.entity.as_ref()?;
        match entity {
            WalkedEntity::SketchPoint { sketch, slot, .. } => self
                .vertex_entity(entity, None)
                .or_else(|| self.sketch_record(*sketch, ArrayKind::Point, (*slot)?, read)),
            WalkedEntity::SketchCurve {
                sketch,
                handle,
                slot,
            } => {
                let kind = crate::resolved_features::relation_table::class_kind(handle)?;
                self.sketch_record(*sketch, kind, *slot, read)
            }
            WalkedEntity::Face(list) if projection.axis => {
                let (_, feature) = self.preceding(*list.get(1)?)?;
                let face = self.named_face(list)?;
                let PickTarget::Entity(name) = face.target else {
                    return None;
                };
                let class = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), TEMPORARY_AXIS_CLASS);
                let mut picked = Picked::new(PickTarget::Entity(TopoName::Generated {
                    kind: NameKind::Curve,
                    feature: feature.clone(),
                    role: class.map(GenerationRole::Other),
                    generator: Some(Generator::Entity(Box::new(name))),
                    index: None,
                }));
                picked.native = face.native;
                Some(picked)
            }
            _ if projection.axis => None,
            _ => self.entity(entity),
        }
    }

    /// The entity of the record at `slot` of the records of `kind` of the sketch `source`.
    fn sketch_record(
        &self,
        source: u32,
        kind: ArrayKind,
        slot: u16,
        read: &RowRelations,
    ) -> Option<Picked> {
        let context = self.context;
        let (_, feature) = self.preceding(source)?;
        let owner = context.sketch_aliases.get(feature).unwrap_or(feature);
        let sketch = context.sketch_of.get(owner)?;
        let entity = read.slots.get(&(sketch.clone(), kind, slot))?;
        let entity = kept(context, entity);
        let stated = context.entities.iter().any(|stated| &stated.id == entity);
        stated.then(|| Picked::new(PickTarget::SketchEntity(entity.clone())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::ids::mint;

    fn own(name: &str) -> Operand<Planar> {
        Operand::Entity(mint(&format!("sldprt:model:sketch-entity#test:{name}")))
    }

    fn model() -> Operand<Planar> {
        let pick = Picked::new(PickTarget::Native { within: None });
        Operand::Model(Box::new(Selection::one(Anchor::Input, pick)))
    }

    #[test]
    fn a_row_states_the_relation_of_its_code_with_the_point_first() {
        use ArrayKind::{Arc, Line, Point};
        let one = |relation| Some(Statement::Relations(relation, Vec::new()));
        assert_eq!(
            relation(9, vec![(Line, own("line")), (Point, model())]),
            one(SketchRelation::Coincident {
                a: model(),
                b: own("line"),
            })
        );
        let Operand::Entity(point) = own("point") else {
            panic!("an entity of the sketch");
        };
        assert_eq!(
            relation(12, vec![(Line, model()), (Point, own("point"))]),
            one(SketchRelation::Midpoint { point, of: model() })
        );
        assert_eq!(
            relation(12, vec![(Line, own("line")), (Point, model())]),
            None
        );
        assert_eq!(
            relation(28, vec![(Arc, own("arc")), (Arc, model())]),
            Some(Statement::Relations(
                SketchRelation::Concentric {
                    a: own("arc"),
                    b: model(),
                },
                vec![(
                    EQUAL_TAIL.to_owned(),
                    SketchRelation::Equal {
                        members: vec![own("arc"), model()],
                    }
                )],
            ))
        );
        assert_eq!(relation(7, vec![(Line, own("line")), (Arc, model())]), None);
    }

    #[test]
    fn a_use_edge_row_projects_the_model_entity_in_either_order() {
        use ArrayKind::Line;
        let (Operand::Entity(line), Operand::Model(edge)) = (own("line"), model()) else {
            panic!("an entity and a model pick");
        };
        let projected = Some((line, *edge));
        let row = vec![(Line, own("line")), (Line, model())];
        let turned = row.iter().rev().cloned().collect();
        assert_eq!(projection(row), projected);
        assert_eq!(projection(turned), projected);
        assert_eq!(
            projection(vec![(Line, own("line")), (Line, own("other"))]),
            None
        );
    }
}
