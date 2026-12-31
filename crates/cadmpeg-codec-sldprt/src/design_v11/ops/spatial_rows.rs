// SPDX-License-Identifier: Apache-2.0
//! The relations of spatial sketches that the rows of their relation tables state.

use std::collections::BTreeMap;

use std::collections::HashMap;

use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::{SpatialSketchConstraintId, SpatialSketchEntityId};
use cadmpeg_ir::design::ops::sketch::{
    Derivation, DerivationMode, EntityDefinition, EntityForm, Operand, SketchConstraint,
    SketchRelation, Spatial,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, PrincipalEntity, Selection};
use cadmpeg_ir::design::stated_relation::{Statement, StoredOperand};

use cadmpeg_ir::design::sketch_measure::Shape;

use super::super::sketch::relations::stored_options;
use super::super::sketch::spatial::Restated;
use super::super::swept::Context;
use super::agreement::{holds, Reach, Track};
use super::outside::{projection, relation, USE_EDGE};
use super::{Out, Reader};
use crate::design_read::relations::{
    class_tag_property, native_operand, ArrayKind, RecordOperand, RecordOrigin, RecordRelation,
    RowRelations, SketchNativeOperand,
};

/// The axis that a line lies along by a row of code `code`.
fn axis(code: u32) -> Option<PrincipalEntity> {
    match code {
        50 => Some(PrincipalEntity::ZAxis),
        64 => Some(PrincipalEntity::XAxis),
        65 => Some(PrincipalEntity::YAxis),
        _ => None,
    }
}

fn model(pick: Picked) -> Operand<Spatial> {
    Operand::Model(Box::new(Selection::one(Anchor::Input, pick)))
}

/// What the handle of `operand` stores.
fn stored(operand: &RecordOperand, resolved: bool) -> SketchNativeOperand {
    let record = operand.record.clone();
    native_operand(Some(operand.kind), operand.slot, record, resolved)
}

/// What the row of `relation` stores beside its code, where each operand is `resolved` or not.
fn row_options(relation: &RecordRelation, resolved: &[bool]) -> NativeOptions {
    let tags = relation.operands.iter().enumerate();
    let tags = tags.map(|(at, operand)| (class_tag_property(at), operand.tag.clone()));
    let operands = relation.operands.iter().zip(resolved);
    let operands = operands.map(|(operand, resolved)| stored(operand, *resolved));
    stored_options(
        &tags.collect::<BTreeMap<_, _>>(),
        Some(u64::from(relation.flag)),
        &operands.collect::<Vec<_>>(),
    )
}

/// The relation of a row of code `code` between `operands`, in stored order.
fn statement(
    code: u32,
    operands: Vec<(ArrayKind, Operand<Spatial>)>,
) -> Option<Statement<Spatial>> {
    let along = axis(code).filter(|_| matches!(operands[..], [(ArrayKind::Line, _)]));
    let Some(entity) = along else {
        return match (code, &operands[..]) {
            // Of two points, these codes state no plane that they share.
            (4 | 5 | 25 | 26, _) => None,
            _ => relation(code, operands),
        };
    };
    let axis = model(Picked::new(PickTarget::Principal {
        entity,
        container: None,
    }));
    let (_, line) = operands.into_iter().next()?;
    let parallel = SketchRelation::Parallel { a: line, b: axis };
    Some(Statement::Relations(parallel, Vec::new()))
}

/// What the rows of spatial sketches state.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Stated {
    constraints: Vec<SketchConstraint<Spatial>>,
    /// The entities that are copies of model edges.
    derived: HashMap<SpatialSketchEntityId, Derivation>,
    /// The rows that keep their native relation.
    native: Vec<SpatialSketchConstraintId>,
    /// The rows with an operand that has no name in the design.
    unnamed: Vec<SpatialSketchConstraintId>,
}

impl Stated {
    /// State the relations in `sketches`. Gives the rows with an operand that has no name.
    pub(in crate::design_v11) fn apply(
        mut self,
        sketches: &mut [Restated],
    ) -> Vec<SpatialSketchConstraintId> {
        for sketch in sketches {
            let own =
                |constraint: &SketchConstraint<Spatial>| constraint.sketch == sketch.sketch.id;
            let (own, others): (Vec<_>, Vec<_>) = self.constraints.into_iter().partition(own);
            self.constraints = others;
            let native = self.native.iter();
            let native = native.filter(|id| {
                let mut stated = own.iter();
                stated.any(|constraint| &constraint.id == *id)
            });
            sketch.native_relations.extend(native.cloned());
            sketch.constraints.extend(own);
            for entity in &mut sketch.entities {
                let EntityDefinition::Free(curve) = &entity.definition else {
                    continue;
                };
                if let Some(derivation) = self.derived.remove(&entity.id) {
                    entity.definition = EntityDefinition::Defined {
                        form: Box::new(EntityForm::Derived(Box::new(derivation))),
                        solved: Some(curve.clone()),
                    };
                }
            }
        }
        self.unnamed
    }
}

/// Whether the geometry of `sketch` has the `statement` of a row of code `code`, whose operands
/// are all entities of the sketch where `own`.
fn agrees(sketch: &Restated, code: u32, statement: &Statement<Spatial>, own: bool) -> bool {
    let stored = |operand: &Operand<Spatial>| {
        let Operand::Entity(id) = operand else {
            return None;
        };
        let entity = sketch.entities.iter().find(|entity| &entity.id == id)?;
        match &entity.definition {
            EntityDefinition::Free(curve) => Some(curve),
            EntityDefinition::Defined { solved, .. } => solved.as_ref(),
        }
    };
    let shape = |operand: &Operand<Spatial>| Shape::of_spatial(stored(operand)?);
    let track = |operand: &Operand<Spatial>| Track::of_spatial(stored(operand)?);
    if let (Some(entity), Statement::Relations(SketchRelation::Parallel { a, .. }, _)) =
        (axis(code), statement)
    {
        let direction = match entity {
            PrincipalEntity::XAxis => [1.0, 0.0, 0.0],
            PrincipalEntity::YAxis => [0.0, 1.0, 0.0],
            _ => [0.0, 0.0, 1.0],
        };
        return track(a).is_some_and(|line| line.runs_along(direction));
    }
    // No stored spatial row is known to hold a point past the ends of an arc.
    holds(statement, own, shape, track) == Some(Reach::Within)
}

/// The relations that the rows of `read` state in the spatial sketches `sketches`.
pub(in crate::design_v11) fn state(
    features: &[Feature],
    context: &Context<'_>,
    read: &RowRelations,
    sketches: &[Restated],
    out: &mut Out,
) -> Stated {
    let geometry_hole_profiles = HashMap::new();
    let mut stated = Stated::default();
    for row in &read.spatial {
        let mut held = sketches.iter();
        let Some(sketch) = held.find(|sketch| sketch.sketch.id == row.sketch) else {
            continue;
        };
        let mut owners = features.iter();
        let owner = owners.find(|feature| feature.id == sketch.sketch.owner);
        let record = owner.and_then(|feature| Some((feature, context.read.record(feature)?)));
        let Some((feature, record)) = record else {
            continue;
        };
        let reader = Reader {
            feature,
            record,
            context,
            geometry_hole_profiles: &geometry_hole_profiles,
            body: true,
            out: &mut *out,
        };
        let mut resolved = Vec::new();
        let operands = row.relation.operands.iter().zip(&row.entities);
        let operands = operands.map(|(operand, entity)| {
            let place = entity.clone().map(Operand::Entity).or_else(|| {
                let RecordOrigin::Outside(Some(projection)) = &operand.origin else {
                    return None;
                };
                reader.projected(projection, read).map(model)
            });
            resolved.push(place.is_some());
            let place = place.unwrap_or_else(|| {
                let stored = stored(operand, false);
                StoredOperand::from(&stored)
                    .unresolved(cadmpeg_ir::codec_id!("sldprt"), &Anchor::Input)
            });
            (operand.kind, place)
        });
        let operands = operands.collect::<Vec<_>>();
        if resolved.contains(&false) {
            stated.unnamed.push(row.id.clone());
        }
        let code = row.relation.code;
        if code == USE_EDGE {
            if let Some((entity, source)) = projection(operands.clone()) {
                let derivation = Derivation::new(DerivationMode::Include, source);
                stated.derived.insert(entity, derivation);
                continue;
            }
        }
        let relation = statement(code, operands.clone());
        let own = row.entities.iter().all(Option::is_some);
        let relation = relation.filter(|relation| agrees(sketch, code, relation, own));
        let mut options = NativeOptions::new();
        let relation = relation.unwrap_or_else(|| {
            options = row_options(&row.relation, &resolved);
            stated.native.push(row.id.clone());
            let native = SketchRelation::Native {
                kind: cadmpeg_core::nonblank_literal!("sldprt:sketch-relation:{code}"),
                operands: operands.into_iter().map(|(_, operand)| operand).collect(),
                values: Vec::new(),
            };
            Statement::Relations(native, Vec::new())
        });
        stated.constraints.extend(relation.constraints(
            row.id.clone(),
            &sketch.sketch.id,
            options,
            None,
        ));
    }
    stated
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::ids::mint;

    fn own(name: &str) -> Operand<Spatial> {
        let id = format!("sldprt:model:spatial-sketch#test:entity:{name}");
        Operand::Entity(mint::<SpatialSketchEntityId>(&id))
    }

    /// `docs/formats/sldprt.md`: the codes that lay a line along an axis of the model.
    #[test]
    fn a_line_along_an_axis_is_parallel_to_it() {
        let along = |code| statement(code, vec![(ArrayKind::Line, own("line"))]);
        for (code, entity) in [
            (50, PrincipalEntity::ZAxis),
            (64, PrincipalEntity::XAxis),
            (65, PrincipalEntity::YAxis),
        ] {
            let axis = Picked::new(PickTarget::Principal {
                entity,
                container: None,
            });
            let parallel = SketchRelation::Parallel {
                a: own("line"),
                b: model(axis),
            };
            let stated = Statement::Relations(parallel, Vec::new());
            assert_eq!(along(code), Some(stated));
        }
        // A spatial sketch has no horizontal and no vertical.
        assert_eq!(along(4), None);
        let points = || {
            ["a", "b"]
                .map(|name| (ArrayKind::Point, own(name)))
                .to_vec()
        };
        assert_eq!(statement(64, points()), None);
        assert_eq!(statement(25, points()), None);
    }

    /// `docs/formats/sldprt.md` §2: a native relation keeps the row flag and, for each operand, the
    /// kind, the slot, the class tag and the record.
    #[test]
    fn a_native_row_keeps_what_its_handles_store() {
        use crate::design_read::sketches::ListRecord;
        use cadmpeg_ir::design::dimension::Dimension;
        use cadmpeg_ir::design::names::CodecName;
        use cadmpeg_ir::design::options::NativeOption;

        let operand = |tag: &str, slot| RecordOperand {
            kind: ArrayKind::Point,
            tag: tag.to_owned(),
            slot,
            record: Some(format!("marker:{slot}")),
            list_record: ListRecord {
                lane: "7".into(),
                offset: usize::from(slot),
            },
            origin: RecordOrigin::Sketch,
        };
        let relation = RecordRelation {
            code: 66,
            flag: 0,
            operands: vec![operand("0x8012", 3), operand("sgPointHandle", 5)],
        };
        let options = row_options(&relation, &[true, false]);
        let name = |name: &str| CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name).unwrap();
        let integer = |value| NativeOption::Integer(Dimension::Literal(value));
        for (option, value) in [
            ("native_flags", integer(0)),
            ("operand.0.index", integer(3)),
            ("operand.1.index", integer(5)),
            ("operand.0.class-tag", NativeOption::text("0x8012")),
            ("operand.1.class-tag", NativeOption::text("sgPointHandle")),
            (
                "operand.0.kind",
                NativeOption::text("sldprt:relation-operand:point"),
            ),
            (
                "operand.1.kind",
                NativeOption::text("sldprt:relation-operand:point:unresolved"),
            ),
        ] {
            assert_eq!(options.get(&name(option)), Some(&value), "{option}");
        }
        let record = stored(&relation.operands[1], false).native_ref;
        assert_eq!(record.as_deref(), Some("marker:5"));
    }
}
