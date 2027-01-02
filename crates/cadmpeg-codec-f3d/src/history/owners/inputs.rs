// SPDX-License-Identifier: Apache-2.0
//! The features that a feature consumes: the one before it in its history, and
//! those that its operands name.

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_ir::design::ids::SketchId;

use super::Owned;
use crate::design::datum::{entity_scopes::EntityScopes, work_point_input_history_state_id};
use crate::design::scope_histories::ScopeHistories;
use crate::design::sketches::Sketches;
use crate::history::scope_graph::{ScopeHistoryGraph, ScopeHistoryPredecessor};
use crate::record_ids::{neutral_sketch_id, neutral_spatial_sketch_id};
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::native::F3dNative;
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::feature::swept_selection::DesignSelectedProfile;
use cadmpeg_f3d_native::records::feature::work_geometry::{
    DesignWorkPointInput, DesignWorkPointInputCarrier,
};
use cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand;

struct Index<'a> {
    scopes: FastMap<(&'a str, u32), (usize, &'a DesignParameterScope)>,
    placements: FastMap<(&'a str, u64), usize>,
    sketches: FastMap<&'a SketchId, usize>,
    points: FastMap<&'a str, usize>,
    point_records: FastMap<(&'a str, u32), usize>,
    entity_scopes: EntityScopes,
}

impl<'a> Index<'a> {
    fn new(native: &'a F3dNative, drawn: &'a Sketches, features: &'a [Owned]) -> Self {
        let sketches = features
            .iter()
            .enumerate()
            .filter_map(|(position, feature)| Some((feature.placed.as_ref()?, position)))
            .collect::<FastMap<_, _>>();
        let spatial = native
            .design_sketch_placements
            .iter()
            .filter_map(|placement| {
                let position = *sketches.get(&neutral_sketch_id(placement))?;
                Some((neutral_spatial_sketch_id(placement), position))
            })
            .collect::<FastMap<_, _>>();
        let planar = drawn.entities.iter().filter_map(|entity| {
            let position = *sketches.get(&entity.sketch)?;
            Some((entity.native_ref.as_deref()?, position))
        });
        let points = drawn
            .spatial_entities
            .iter()
            .filter_map(|entity| {
                let position = *spatial.get(&entity.sketch)?;
                Some((entity.native_ref.as_deref()?, position))
            })
            .chain(planar)
            .collect::<FastMap<_, _>>();
        let point_records = native
            .sketch_points
            .iter()
            .filter_map(|point| {
                let position = *points.get(point.id.as_str())?;
                Some(((native_stream(&point.id)?, point.record_index), position))
            })
            .collect();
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
            points,
            point_records,
            entity_scopes: EntityScopes::new(&native.design_parameter_scopes),
        }
    }

    fn scope(&self, stream: &str, record: u32) -> Option<usize> {
        Some(self.scopes.get(&(stream, record))?.0)
    }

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
        let seed = u32::try_from(identity)
            .ok()
            .and_then(|identity| self.scopes.get(&(stream, identity)))
            .filter(|(_, seed)| pattern(kind) && seed.history_state_id().is_some())
            .map(|(position, _)| *position);
        seed.or_else(|| self.scope(stream, self.entity_scopes.work_plane(stream, identity)?))
    }

    fn carried(&self, stream: &str, input: &DesignWorkPointInput) -> Option<usize> {
        match input.carrier()? {
            DesignWorkPointInputCarrier::SketchPoint { selection } => {
                self.points.get(selection.point_native_id.as_str()).copied()
            }
            DesignWorkPointInputCarrier::WorkPlane { selection } => {
                self.scope(stream, selection.work_plane_scope_record_index)
            }
            DesignWorkPointInputCarrier::EdgeRecipe { .. }
            | DesignWorkPointInputCarrier::VertexRecipe { .. }
            | DesignWorkPointInputCarrier::OriginPlane { .. } => None,
        }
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

fn takes_bodies(kind: &DesignFeatureKind) -> bool {
    pattern(kind)
        || matches!(
            kind,
            DesignFeatureKind::Combine
                | DesignFeatureKind::Move
                | DesignFeatureKind::RemoveBody
                | DesignFeatureKind::ReverseNormal
        )
}

fn expressions(
    parameters: &[crate::design::parameters::Parameter],
    features: &[Owned],
) -> Vec<(usize, usize)> {
    let features = features
        .iter()
        .enumerate()
        .map(|(position, feature)| (&feature.id, position))
        .collect::<FastMap<_, _>>();
    let owners = parameters
        .iter()
        .filter_map(|parameter| {
            let feature = *features.get(parameter.owner.feature()?)?;
            Some((&parameter.id, feature))
        })
        .collect::<FastMap<_, _>>();
    parameters
        .iter()
        .filter_map(|parameter| Some((*owners.get(&parameter.id)?, &parameter.dependencies)))
        .flat_map(|(feature, named)| {
            named
                .iter()
                .filter_map(|named| owners.get(named).copied())
                .map(move |named| (feature, named))
                .collect::<Vec<_>>()
        })
        .collect()
}

pub(super) fn read(
    native: &F3dNative,
    sketches: &Sketches,
    features: &[Owned],
    parameters: &[crate::design::parameters::Parameter],
    scope_histories: &ScopeHistories,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<BTreeSet<usize>>, CodecError> {
    let index = Index::new(native, sketches, features);
    let history = ScopeHistoryGraph::settled(native, scope_histories);
    let producers = crate::history::body_producers::BodyProducerIndex::new(native, &history);
    let entities = sketches
        .entities
        .iter()
        .map(|entity| (entity.id(), &entity.sketch))
        .collect::<FastMap<_, _>>();
    let mut consumed = vec![BTreeSet::new(); features.len()];
    let feature =
        |scope: &DesignParameterScope| index.scope(native_stream(&scope.id)?, scope.record_index);
    let held = |scope: &DesignParameterScope| feature(scope).is_some();
    for (&(stream, _), &(position, scope)) in &index.scopes {
        let consumed = &mut consumed[position];
        match history.predecessor(scope, held)? {
            ScopeHistoryPredecessor::Scope(before) => {
                consumed.extend(feature(before));
            }
            ScopeHistoryPredecessor::Cyclic => {
                losses.push(crate::loss::F3dLossCode::HistoryStateUnread.note(format!(
                    "Scope {} has a cyclic history-state dependency; its preceding feature is left unresolved.",
                    scope.id
                )));
            }
            ScopeHistoryPredecessor::None | ScopeHistoryPredecessor::Ambiguous => {}
        }
        if let Some(point) = scope.work_point_construction() {
            for input in point.rule.inputs() {
                consumed.extend(index.carried(stream, input));
                let state =
                    work_point_input_history_state_id(scope, input, &native.design_edge_operands);
                consumed.extend(
                    state
                        .and_then(|state| history.state_scope(scope, state, held))
                        .and_then(feature),
                );
            }
        }
        if let Some(hole) = scope
            .hole_construction()
            .filter(|hole| hole.placed_by_sketch_points())
        {
            consumed.extend(hole.locations.iter().filter_map(|location| {
                index
                    .carried(stream, location.vertex_input.as_ref()?)
                    .or_else(|| {
                        let record = location.vertex_record?;
                        index.point_records.get(&(stream, record)).copied()
                    })
            }));
        }
        if let Some([unfold]) = scope
            .refold_operation()
            .map(|refold| refold.preceding_unfolds.as_slice())
        {
            consumed.extend(index.scope(stream, *unfold));
        }
        if takes_bodies(&scope.kind()) {
            let bodies = producers.read(native, &history, scope);
            consumed.extend(bodies.into_iter().filter_map(feature));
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
            Some(
                DesignSelectedProfile::Sketch(sketch) | DesignSelectedProfile::WithinSketch(sketch),
            ) => vec![sketch],
            Some(DesignSelectedProfile::Regions(regions)) => vec![&regions.sketch],
            Some(DesignSelectedProfile::Entities(selected)) => selected
                .iter()
                .filter_map(|entity| entities.get(entity).copied())
                .collect(),
            Some(
                DesignSelectedProfile::SpatialEntities(_)
                | DesignSelectedProfile::SpatialPieces(_)
                | DesignSelectedProfile::WithinSpatialSketch(_),
            )
            | None => Vec::new(),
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
    let expressions = expressions(parameters, features);
    for (position, named) in groups.chain(curves).chain(selections).chain(expressions) {
        consumed[position].insert(named);
    }
    for (position, consumed) in consumed.iter_mut().enumerate() {
        consumed.remove(&position);
    }
    Ok(consumed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cyclic_scope_history_dependency_emits_loss_without_failing_decode() {
        let scope = |record_index: u32, current: i64, previous: i64| {
            let mut scope = DesignParameterScope::try_empty(
                &format!("f3d:stream:design-parameter-scope#{record_index}"),
                DesignFeatureKind::Extrude,
                record_index,
            )
            .unwrap();
            scope
                .try_edit(|draft| {
                    draft.history_state_id = Some(current);
                    draft.previous_history_state_id = Some(previous);
                    draft.layout_fixture_tail();
                })
                .unwrap();
            scope
        };
        let native = F3dNative {
            design_parameter_scopes: vec![scope(1, 5, 7), scope(2, 7, 5), scope(3, 9, 7)],
            ..F3dNative::default()
        };
        let feature = Owned {
            scope: 2,
            id: cadmpeg_ir::design::ids::FeatureId::mint("f3d:stream:feature#3").unwrap(),
            owner: None,
            outputs: Vec::new(),
            placed: None,
            sketch: None,
            partial: false,
            consumed: None,
            recorded: Vec::new(),
            stated: false,
            changes_history: true,
        };
        let mut losses = Vec::new();
        let consumed = read(
            &native,
            &Sketches::default(),
            &[feature],
            &[],
            &ScopeHistories::default(),
            &mut losses,
        )
        .expect("cycle must not fail decode");
        assert_eq!(consumed.len(), 1);
        assert!(losses.iter().any(|loss| {
            loss.code == crate::loss::F3dLossCode::HistoryStateUnread.kind()
                && loss.message.contains("cyclic history-state dependency")
        }));
    }
}
