// SPDX-License-Identifier: Apache-2.0

use super::face_resolution::{entity_in_brep_source, historical_brep_source};
use crate::history_records::fast_map::FastMap;
use crate::history_records::AsmHistory;
use crate::records::{
    feature::scope::DesignParameterScope, recipes::ConstructionRecipe,
    sketch_links::PersistentSubentityTag, topology::edge_identity::DesignEdgeOperand,
};
use cadmpeg_ir::{attributes::AttributeTarget, ids::FaceId};
use std::collections::HashSet;

#[derive(Clone, Copy, Default)]
pub(crate) struct Sources<'a> {
    pub(crate) operands: &'a [DesignEdgeOperand],
    pub(crate) recipes: &'a [ConstructionRecipe],
    pub(crate) tags: &'a [PersistentSubentityTag],
}

type TaggedFace<'a> = (&'a PersistentSubentityTag, &'a FaceId);

#[derive(Default)]
pub(super) struct Index<'a> {
    operands: FastMap<(Option<&'a str>, u32), Vec<&'a DesignEdgeOperand>>,
    recipes: FastMap<&'a str, Option<i64>>,
    tags: FastMap<(Option<&'a str>, i64), Vec<TaggedFace<'a>>>,
    discriminated: HashSet<&'a str>,
    /// The faces of the bodies outside the current model.
    past: HashSet<&'a str>,
}

impl<'a> Index<'a> {
    pub(super) fn new(sources: Sources<'a>) -> Self {
        let mut index = Self {
            discriminated: crate::records::sketch_links::discriminated_attributes(sources.tags),
            past: crate::records::sketch_links::past_faces(sources.tags),
            ..Self::default()
        };
        for operand in sources.operands {
            index
                .operands
                .entry((
                    crate::ids::native_stream(&operand.id),
                    operand.scope_record_index,
                ))
                .or_default()
                .push(operand);
        }
        for recipe in sources.recipes {
            index.recipes.entry(&recipe.id).or_insert_with(|| {
                recipe
                    .record_index
                    .map(|index| i64::from(index.value))
                    .filter(|&value| value >= 0)
            });
        }
        for tag in sources.tags {
            if let AttributeTarget::Face(face) = &tag.target {
                let member = crate::ids::member_key(&tag.id);
                for &reference in &tag.design_references {
                    index
                        .tags
                        .entry((member, reference))
                        .or_default()
                        .push((tag, face));
                }
            }
        }
        index
    }

    /// The tagged faces of `member` that `reference` joins.
    fn joined(&self, member: Option<&'a str>, reference: Option<i64>) -> &[TaggedFace<'a>] {
        reference
            .and_then(|reference| self.tags.get(&(member, reference)))
            .map_or(&[], Vec::as_slice)
    }

    /// Whether `face` joins `reference` only through attributes that hold a
    /// nonzero discriminator.
    fn is_discriminated(
        &self,
        member: Option<&'a str>,
        reference: Option<i64>,
        face: &FaceId,
    ) -> bool {
        if self.discriminated.is_empty() {
            return false;
        }
        let mut tags = self
            .joined(member, reference)
            .iter()
            .filter(|(_, tagged)| *tagged == face)
            .peekable();
        tags.peek().is_some()
            && tags.all(|(tag, _)| self.discriminated.contains(tag.attribute_id()))
    }

    /// The faces of the edge recipes of `scope` that name their B-rep, those
    /// of bodies outside the current model included. The faces that only
    /// attributes with a nonzero discriminator supply count where there are no
    /// others.
    fn qualified_faces(&self, scope: &DesignParameterScope) -> Vec<&'a FaceId> {
        let mut faces = Vec::new();
        let mut discriminated = Vec::new();
        let mut add = |member, reference, face: &'a FaceId| {
            if !face.as_str().starts_with("f3d:brep/") {
                return;
            }
            if self.is_discriminated(member, reference, face) {
                discriminated.push(face);
            } else {
                faces.push(face);
            }
        };
        let key = (crate::ids::native_stream(&scope.id), scope.record_index);
        for operand in self.operands.get(&key).into_iter().flatten() {
            let member = crate::ids::member_key(&operand.id);
            let recipe = self
                .recipes
                .get(operand.recipe_id.as_str())
                .copied()
                .flatten();
            for face in &operand.candidate_faces {
                add(member, recipe, face);
            }
            for reference in &operand.recipe_references {
                let id = Some(reference.design_reference);
                for face in &reference.candidate_faces {
                    add(member, id, face);
                }
                for &(tag, face) in self.joined(member, id) {
                    if tag.token.as_str() == reference.token
                        && tag.discriminator == reference.discriminator
                        && tag.selector == reference.selector
                    {
                        add(member, id, face);
                    }
                }
            }
            for &(_, face) in self.joined(member, recipe) {
                add(member, recipe, face);
            }
        }
        if faces.is_empty() {
            discriminated
        } else {
            faces
        }
    }

    pub(super) fn select<'h>(
        &self,
        scope: &DesignParameterScope,
        histories: &[&'h AsmHistory],
    ) -> Option<&'h AsmHistory> {
        scope.previous_history_state_id()?;
        let mut faces = self.qualified_faces(scope);
        if faces.iter().any(|face| !self.past.contains(face.as_str())) {
            faces.retain(|face| !self.past.contains(face.as_str()));
        }
        faces.first()?;
        let mut matches = histories.iter().copied().filter(|history| {
            historical_brep_source(&history.id).is_some_and(|source| {
                faces
                    .iter()
                    .all(|face| entity_in_brep_source(face.as_str(), source))
            })
        });
        let history = matches.next()?;
        matches.next().is_none().then_some(history)
    }
}
