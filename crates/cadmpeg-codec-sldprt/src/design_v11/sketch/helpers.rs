//! The sketch records that the design leaves out (`docs/formats/sldprt.md`,
//! "Sketch objects"): helper records that no relation, profile, feature or
//! name needs, and state `0` curve records that repeat a state `1` curve
//! record of the same sketch.

use std::collections::HashSet;

use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::{Planar, SketchConstraint, SketchEntity, SketchRelation};
use cadmpeg_ir::document::Design;

use crate::design_read::sketches::{self, SketchGeometryDefinition as Geometry};

/// A state `0` curve that the design leaves out for the state `1` curve it
/// repeats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::design_v11) struct Repeated {
    pub(in crate::design_v11) kept: SketchEntityId,
    pub(in crate::design_v11) dropped: SketchEntityId,
    /// The relations that tie the two records, which the design leaves out.
    pub(in crate::design_v11) relations: Vec<SketchConstraintId>,
}

/// The state `0` curves of a sketch that repeat a state `1` curve record of
/// the sketch: the same geometry, end records, center record and
/// construction flag. A curve that `keep` admits stays, as does a curve that a relation
/// names other than a relation without a value that names the two curves.
/// Those relations leave `constraints`.
pub(super) fn repeats(
    entities: &[&sketches::SketchEntity],
    outside_profile: &HashSet<SketchEntityId>,
    keep: impl Fn(&SketchEntityId) -> bool,
    constraints: &mut Vec<SketchConstraint<Planar>>,
) -> Vec<Repeated> {
    let mut repeated = Vec::new();
    let mut tied = HashSet::new();
    for dropped in entities {
        let id = dropped.id();
        if !outside_profile.contains(id)
            || keep(id)
            || dropped.endpoint_refs.is_empty()
            || matches!(dropped.geometry.definition(), Geometry::Point { .. })
        {
            continue;
        }
        let Some(kept) = entities.iter().find(|kept| {
            kept.native_ref.is_some()
                && !outside_profile.contains(kept.id())
                && kept.geometry == dropped.geometry
                && kept.endpoint_refs == dropped.endpoint_refs
                && kept.center_ref == dropped.center_ref
                && kept.construction == dropped.construction
        }) else {
            continue;
        };
        let naming = constraints
            .iter()
            .filter(|constraint| super::names(&constraint.relation, id))
            .collect::<Vec<_>>();
        if !naming
            .iter()
            .all(|constraint| ties(&constraint.relation, kept.id()))
        {
            continue;
        }
        let relations = naming
            .iter()
            .map(|constraint| constraint.id.clone())
            .collect::<Vec<_>>();
        tied.extend(relations.iter().cloned());
        repeated.push(Repeated {
            kept: kept.id().clone(),
            dropped: id.clone(),
            relations,
        });
    }
    constraints.retain(|constraint| !tied.contains(&constraint.id));
    repeated
}

/// Whether `relation`, which names a repeated curve, is a native relation
/// without a value that also names `kept`.
fn ties(relation: &SketchRelation<Planar>, kept: &SketchEntityId) -> bool {
    bare(relation) && super::names(relation, kept)
}

/// The helpers of one sketch that the design can leave out.
#[derive(Debug, Default)]
pub(in crate::design_v11) struct Helpers {
    /// The helper entities that no profile curve and no relation but those
    /// of [`Self::relations`] names, and the derived points whose roles are
    /// all on those helper curves.
    pub(in crate::design_v11) entities: Vec<SketchEntityId>,
    /// The native relations without a value that name a helper entity.
    pub(in crate::design_v11) relations: Vec<SketchConstraintId>,
}

/// The helpers of a sketch: its helper entities that no profile curve of
/// `uses` and no relation of `constraints` names other than a native
/// relation without a value, and the points of `derived` whose roles are all
/// on those helper curves.
pub(super) fn sketch_helpers<'a>(
    entities: &[&sketches::SketchEntity],
    derived: impl Iterator<Item = &'a SketchEntity<Planar>>,
    uses: &HashSet<&SketchEntityId>,
    constraints: &[SketchConstraint<Planar>],
) -> Helpers {
    let candidates = entities
        .iter()
        .filter(|entity| entity.helper && !uses.contains(entity.id()))
        .map(|entity| entity.id().as_str())
        .collect::<HashSet<_>>();
    if candidates.is_empty() {
        return Helpers::default();
    }
    let mut named = HashSet::new();
    let mut relations = Vec::new();
    for constraint in constraints {
        let Ok(value) = cadmpeg_core::serde_erase::to_json_value(&constraint.relation) else {
            return Helpers::default();
        };
        let mut mentioned = HashSet::new();
        strings(&value, &mut mentioned);
        if bare(&constraint.relation)
            && mentioned
                .iter()
                .any(|text| candidates.contains(text.as_str()))
        {
            relations.push(constraint.id.clone());
        } else {
            named.extend(mentioned);
        }
    }
    let free = |id: &SketchEntityId| !uses.contains(id) && !named.contains(id.as_str());
    let mut helpers = entities
        .iter()
        .filter(|entity| entity.helper && free(entity.id()))
        .map(|entity| entity.id().clone())
        .collect::<Vec<_>>();
    let curves = helpers.iter().cloned().collect::<HashSet<_>>();
    helpers.extend(
        derived
            .filter(|point| {
                !point.roles.is_empty()
                    && point.roles.iter().all(|role| curves.contains(&role.of))
                    && free(&point.id)
            })
            .map(|point| point.id.clone()),
    );
    Helpers {
        entities: helpers,
        relations,
    }
}

/// Whether `relation` is a native relation without a value.
fn bare(relation: &SketchRelation<Planar>) -> bool {
    matches!(relation, SketchRelation::Native { values, .. } if values.is_empty())
}

/// Leave the entities of `helpers.entities` that nothing else in `design`
/// names out of its sketches, the relations of `helpers.relations` that
/// name only entities left out with them, and the roles on those entities
/// out of the other entities. The entities and the relations left out.
pub(in crate::design_v11) fn leave_out(
    design: &mut Design,
    helpers: &Helpers,
) -> (Vec<SketchEntityId>, Vec<SketchConstraintId>) {
    if helpers.entities.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let candidates = helpers.relations.iter().collect::<HashSet<_>>();
    let entities = std::mem::take(&mut design.sketch_entities);
    let constraints = std::mem::take(&mut design.sketch_constraints);
    let (bare, rest): (Vec<_>, Vec<_>) = constraints
        .iter()
        .partition(|constraint| candidates.contains(&constraint.id));
    let rest = cadmpeg_core::serde_erase::to_json_value(&rest);
    let value = cadmpeg_core::serde_erase::to_json_value(&*design);
    let mentions = bare
        .iter()
        .map(|constraint| {
            let value = cadmpeg_core::serde_erase::to_json_value(&constraint.relation).ok()?;
            let mut mentioned = HashSet::new();
            strings(&value, &mut mentioned);
            Some((constraint.id.clone(), mentioned))
        })
        .collect::<Option<Vec<_>>>();
    design.sketch_entities = entities;
    design.sketch_constraints = constraints;
    let (Ok(rest), Ok(value), Some(mentions)) = (rest, value, mentions) else {
        return (Vec::new(), Vec::new());
    };
    let mut named = HashSet::new();
    strings(&rest, &mut named);
    strings(&value, &mut named);
    let ids = design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.as_str().to_owned())
        .collect::<HashSet<_>>();
    let mut gone = helpers
        .entities
        .iter()
        .filter(|id| !named.contains(id.as_str()))
        .map(|id| id.as_str().to_owned())
        .collect::<HashSet<_>>();
    let mut dropped = HashSet::new();
    loop {
        dropped.clear();
        let mut kept = HashSet::new();
        for (id, mentioned) in &mentions {
            let operands = mentioned
                .iter()
                .filter(|text| ids.contains(*text))
                .collect::<Vec<_>>();
            if !operands.is_empty() && operands.iter().all(|text| gone.contains(*text)) {
                dropped.insert(id.clone());
            } else {
                kept.extend(operands.into_iter().cloned());
            }
        }
        let before = gone.len();
        gone.retain(|id| !kept.contains(id));
        if gone.len() == before {
            break;
        }
    }
    if gone.is_empty() {
        return (Vec::new(), Vec::new());
    }
    design
        .sketch_entities
        .retain(|entity| !gone.contains(entity.id.as_str()));
    for entity in &mut design.sketch_entities {
        entity.roles.retain(|role| !gone.contains(role.of.as_str()));
    }
    design
        .sketch_constraints
        .retain(|constraint| !dropped.contains(&constraint.id));
    (
        helpers
            .entities
            .iter()
            .filter(|id| gone.contains(id.as_str()))
            .cloned()
            .collect(),
        helpers
            .relations
            .iter()
            .filter(|id| dropped.contains(*id))
            .cloned()
            .collect(),
    )
}

/// Every string and object key of `value`, into `into`.
fn strings(value: &serde_json::Value, into: &mut HashSet<String>) {
    match value {
        serde_json::Value::String(text) => {
            into.insert(text.clone());
        }
        serde_json::Value::Array(items) => items.iter().for_each(|item| strings(item, into)),
        serde_json::Value::Object(fields) => {
            for (key, item) in fields {
                into.insert(key.clone());
                strings(item, into);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::{leave_out, Helpers};
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{
        DefiningRole, EntityDefinition, EntityRole, Operand, Planar, PlanarCurve, SketchConstraint,
        SketchEntity, SketchRelation,
    };
    use cadmpeg_ir::design::options::NativeOptions;
    use cadmpeg_ir::document::Design;
    use cadmpeg_ir::units::FinitePoint2;

    fn sketch() -> SketchId {
        SketchId::mint("synthetic:test:sketch#helpers").unwrap()
    }

    fn entity_id(key: &str) -> SketchEntityId {
        SketchEntityId::mint(format!("synthetic:test:entity#{key}")).unwrap()
    }

    fn relation_id(key: &str) -> SketchConstraintId {
        SketchConstraintId::mint(format!("synthetic:test:relation#{key}")).unwrap()
    }

    fn point(key: &str, roles: Vec<EntityRole<Planar>>) -> SketchEntity<Planar> {
        SketchEntity {
            id: entity_id(key),
            sketch: sketch(),
            definition: EntityDefinition::Free(PlanarCurve::Point(FinitePoint2::ZERO)),
            roles,
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }

    fn bare(key: &str, operands: &[&str]) -> SketchConstraint<Planar> {
        SketchConstraint {
            id: relation_id(key),
            sketch: sketch(),
            relation: SketchRelation::Native {
                kind: cadmpeg_core::nonblank_literal!("synthetic:relation"),
                operands: operands
                    .iter()
                    .map(|key| Operand::Entity(entity_id(key)))
                    .collect(),
                values: Vec::new(),
            },
            name: None,
            active: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }
    }

    /// A helper leaves with the relations without a value that name only
    /// helpers; a relation that also names a kept entity keeps its helper.
    #[test]
    fn helpers_leave_with_the_relations_that_name_only_helpers() {
        let mut design = Design::default();
        let end = EntityRole {
            of: entity_id("helper-a"),
            role: DefiningRole::End,
        };
        design.sketch_entities = vec![
            point("kept", vec![end]),
            point("helper-a", Vec::new()),
            point("helper-b", Vec::new()),
        ];
        design.sketch_constraints = vec![
            bare("only-a", &["helper-a"]),
            bare("b-and-kept", &["helper-b", "kept"]),
        ];
        let helpers = Helpers {
            entities: vec![entity_id("helper-a"), entity_id("helper-b")],
            relations: vec![relation_id("only-a"), relation_id("b-and-kept")],
        };
        let (entities, relations) = leave_out(&mut design, &helpers);
        assert_eq!(entities, [entity_id("helper-a")]);
        assert_eq!(relations, [relation_id("only-a")]);
        let kept = design
            .sketch_entities
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>();
        assert_eq!(kept, [entity_id("kept"), entity_id("helper-b")]);
        assert!(design.sketch_entities[0].roles.is_empty());
        assert_eq!(design.sketch_constraints.len(), 1);
    }
}
