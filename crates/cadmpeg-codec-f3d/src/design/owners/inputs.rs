// SPDX-License-Identifier: Apache-2.0
//! The features that a feature consumes: the one before it in its history, and
//! those that its operands name.

use std::collections::{BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::sketches::SketchId;

use super::Owned;
use crate::design::feature_project::scope_order::{ScopeHistoryGraph, ScopeHistoryPredecessor};
use crate::design::sketches::Sketches;
use crate::ids::{native_stream, neutral_sketch_id};
use crate::native::F3dNative;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::feature::swept_selection::DesignSelectedProfile;
use crate::records::topology::entity_selection::DesignEntitySelectionOperand;

/// The features of a document by the records that name them.
struct Index<'a> {
    scopes: HashMap<(&'a str, u32), (usize, &'a DesignParameterScope)>,
    /// By the entity id of the sketch.
    placements: HashMap<(&'a str, u64), usize>,
    sketches: HashMap<&'a SketchId, usize>,
}

impl<'a> Index<'a> {
    fn new(native: &'a F3dNative, features: &'a [Owned]) -> Self {
        let sketches = features
            .iter()
            .enumerate()
            .filter_map(|(position, feature)| Some((feature.placed.as_ref()?, position)))
            .collect::<HashMap<_, _>>();
        let placements = native
            .design_sketch_placements
            .iter()
            .filter_map(|placement| {
                let position = *sketches.get(&neutral_sketch_id(placement))?;
                let suffix = placement.entity_id.suffix();
                Some(((native_stream(&placement.id)?, suffix), position))
            })
            .collect();
        let scopes = features
            .iter()
            .enumerate()
            .filter_map(|(position, feature)| {
                let scope = &native.design_parameter_scopes[feature.scope];
                let key = (native_stream(&scope.id)?, scope.record_index);
                Some((key, (position, scope)))
            })
            .collect();
        Self {
            scopes,
            placements,
            sketches,
        }
    }

    fn scope(&self, stream: &str, record: u32) -> Option<usize> {
        Some(self.scopes.get(&(stream, record))?.0)
    }

    /// The feature that an entity selection of a feature of `kind` names: a
    /// sketch by a part of it, the seed of a pattern, or a work plane.
    fn selected(
        &self,
        stream: &str,
        kind: &DesignFeatureKind,
        selection: &DesignEntitySelectionOperand,
    ) -> Option<usize> {
        let Some(identity) = selection.compact_identity() else {
            return self
                .placements
                .get(&(stream, selection.primary_identity))
                .copied();
        };
        let identity = u32::try_from(identity).ok()?;
        let seed = self
            .scopes
            .get(&(stream, identity))
            .filter(|(_, seed)| pattern(kind) && seed.history_state_id().is_some());
        let plane = || {
            self.scopes
                .get(&(stream, identity.checked_add(1)?))
                .filter(|(_, plane)| plane.kind() == DesignFeatureKind::WorkPlane)
        };
        Some(seed.or_else(plane)?.0)
    }
}

fn pattern(kind: &DesignFeatureKind) -> bool {
    matches!(
        kind,
        DesignFeatureKind::CPattern
            | DesignFeatureKind::CircularPattern
            | DesignFeatureKind::RPattern
            | DesignFeatureKind::RectangularPattern
            | DesignFeatureKind::PathPattern
            | DesignFeatureKind::Mirror
    )
}

/// The positions of the features that each of `features` consumes.
pub(super) fn read(
    native: &F3dNative,
    sketches: &Sketches,
    features: &[Owned],
) -> Result<Vec<BTreeSet<usize>>, CodecError> {
    let index = Index::new(native, features);
    let history = ScopeHistoryGraph::new(
        &native.design_parameter_scopes,
        &native.design_body_bindings,
        &native.design_body_recipe_operands,
        crate::history::edge_recipe_scope::Sources {
            operands: &native.design_edge_operands,
            recipes: &native.construction_recipes,
            tags: &native.persistent_subentity_tags,
        },
        &native.design_component_naming_spaces,
        &native.asm_histories,
    );
    let entities = sketches
        .entities
        .iter()
        .map(|entity| (entity.id(), &entity.sketch))
        .collect::<HashMap<_, _>>();
    let mut consumed = vec![BTreeSet::new(); features.len()];
    for (&(stream, _), &(position, scope)) in &index.scopes {
        let consumed = &mut consumed[position];
        let held = |scope: &DesignParameterScope| {
            native_stream(&scope.id)
                .is_some_and(|stream| index.scope(stream, scope.record_index).is_some())
        };
        if let ScopeHistoryPredecessor::Scope(before) = history.predecessor(scope, held)? {
            consumed.extend(
                native_stream(&before.id)
                    .and_then(|stream| index.scope(stream, before.record_index)),
            );
        }
        let profiles = scope
            .sketch_profiles()
            .chain(scope.extrude_native_profiles().unwrap_or_default());
        consumed.extend(profiles.filter_map(|profile| {
            let key = (stream, profile.entity_id.suffix());
            index.placements.get(&key).copied()
        }));
        if let Some(mirror) = scope.mirror_construction() {
            let named = [
                mirror.seed_feature_scope_record_index,
                mirror.plane_scope_record_index,
            ];
            consumed.extend(
                named
                    .into_iter()
                    .flatten()
                    .filter_map(|record| index.scope(stream, record.value)),
            );
        }
        let selected = scope
            .swept_selection
            .as_ref()
            .and_then(|swept| swept.profile.as_ref());
        let named = match selected {
            Some(DesignSelectedProfile::Sketch(sketch)) => vec![sketch],
            Some(DesignSelectedProfile::Regions(regions)) => vec![&regions.sketch],
            Some(DesignSelectedProfile::Entities(selected)) => selected
                .iter()
                .filter_map(|entity| entities.get(entity).copied())
                .collect(),
            None => Vec::new(),
        };
        consumed.extend(
            named
                .into_iter()
                .filter_map(|sketch| index.sketches.get(sketch).copied()),
        );
    }
    let groups = native
        .design_construction_operand_groups
        .iter()
        .filter_map(|group| {
            let stream = native_stream(&group.id)?;
            let suffix = group.sketch_profile.as_ref()?.entity_id.suffix();
            let named = *index.placements.get(&(stream, suffix))?;
            Some((index.scope(stream, group.scope_record_index)?, named))
        });
    let curves = native
        .design_profile_curve_selections
        .iter()
        .filter_map(|selection| {
            let stream = native_stream(&selection.id)?;
            let suffix = selection.owner_text.parse().ok()?;
            let named = *index.placements.get(&(stream, suffix))?;
            Some((index.scope(stream, selection.scope_record_index)?, named))
        });
    let selections = native
        .design_entity_selection_operands
        .iter()
        .filter_map(|selection| {
            let stream = native_stream(&selection.id)?;
            let (position, scope) = index.scopes.get(&(stream, selection.scope_record_index))?;
            let named = index.selected(stream, &scope.kind(), selection)?;
            Some((*position, named))
        });
    for (position, named) in groups.chain(curves).chain(selections).collect::<Vec<_>>() {
        consumed[position].insert(named);
    }
    for (position, consumed) in consumed.iter_mut().enumerate() {
        consumed.remove(&position);
    }
    Ok(consumed)
}
