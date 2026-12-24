// SPDX-License-Identifier: Apache-2.0

use super::face_resolution::{entity_in_brep_source, historical_brep_source};
use crate::history_records::fast_map::FastMap;
use crate::history_records::AsmHistory;
use crate::records::{
    feature::scope::DesignParameterScope, recipes::ConstructionRecipe,
    sketch_links::PersistentSubentityTag, topology::edge_identity::DesignEdgeOperand,
};
use cadmpeg_ir::{attributes::AttributeTarget, ids::FaceId};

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
    /// The faces of the bodies outside the current model.
    past: std::collections::HashSet<&'a str>,
}

impl<'a> Index<'a> {
    pub(super) fn new(sources: Sources<'a>) -> Self {
        let mut index = Self {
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

    /// The faces of the edge recipes of `scope` that name their B-rep, those
    /// of bodies outside the current model included.
    fn qualified_faces(&self, scope: &DesignParameterScope) -> Vec<&'a FaceId> {
        let mut faces = Vec::new();
        let key = (crate::ids::native_stream(&scope.id), scope.record_index);
        for operand in self.operands.get(&key).into_iter().flatten() {
            let member = crate::ids::member_key(&operand.id);
            faces.extend(&operand.candidate_faces);
            for reference in &operand.recipe_references {
                faces.extend(&reference.candidate_faces);
                faces.extend(
                    self.tags
                        .get(&(member, reference.design_reference))
                        .into_iter()
                        .flatten()
                        .filter(|(tag, _)| {
                            tag.token.as_str() == reference.token
                                && tag.selector == reference.selector
                        })
                        .map(|&(_, face)| face),
                );
            }
            if let Some(&Some(reference)) = self.recipes.get(operand.recipe_id.as_str()) {
                faces.extend(
                    self.tags
                        .get(&(member, reference))
                        .into_iter()
                        .flatten()
                        .map(|&(_, face)| face),
                );
            }
        }
        faces.retain(|face| face.as_str().starts_with("f3d:brep/"));
        faces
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
