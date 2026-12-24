// SPDX-License-Identifier: Apache-2.0
//! Component placements and component patterns in the v11 design layer
//! (§6.7).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::assembly::{ComponentInstance, ComponentPattern, Place, PlaceSet};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::body::Source;
use super::joint::Places;
use super::records::Records;
use crate::design::features::{composed_name_loss, stored_name};
use crate::ids::native_stream;
use crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode;
use crate::records::feature::scope::DesignParameterScope;
use cadmpeg_ir::design::construction::{kinds, Construction, PostStep};
use cadmpeg_ir::design::ops::assembly::PlacementBase;

/// Project creation groups and bind occurrence-transfer carriers.
pub(super) fn creations(
    features: &mut [Feature],
    containers: &[Container],
    items: &BTreeMap<FeatureId, (String, u64)>,
    records: &Records,
    places: &Places<'_>,
    spanned: &BTreeSet<ProductDefinitionId>,
) -> HashMap<FeatureId, OccurrenceId> {
    let Some(item_kind) = NonBlankString::new("NewComponent") else {
        return HashMap::new();
    };
    let mut carriers = HashMap::new();
    for carrier in &records.design_component_occurrences {
        if let Some(stream) = native_stream(&carrier.id) {
            carriers
                .entry((stream, carrier.record_index))
                .and_modify(|entry| *entry = None)
                .or_insert(Some(carrier));
        }
    }
    let mut occurrences = HashMap::new();
    for occurrence in places.occurrences {
        if let Some(native) = occurrence.native_ref.as_ref() {
            occurrences
                .entry(native.as_str())
                .and_modify(|entry| *entry = None)
                .or_insert(Some(occurrence));
        }
    }
    let mut groups = HashMap::new();
    for group in &records.design_new_components {
        if let Some(stream) = native_stream(&group.id) {
            groups
                .entry((stream, u64::from(group.record_index)))
                .and_modify(|entry| *entry = None)
                .or_insert(Some(group));
        }
    }
    let scopes = records
        .design_parameter_scopes
        .iter()
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    let listed = containers
        .iter()
        .filter_map(|container| match container {
            Container::Ordered { members, .. } => Some(members),
            Container::Unordered { .. } | Container::Unstated { .. } => None,
        })
        .flatten()
        .filter_map(|member| match member {
            Member::Feature(id) => Some(id),
            Member::Container(_) => None,
        })
        .collect::<HashSet<_>>();
    let mut existing = HashSet::new();
    for feature in features.iter() {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        if let Some(placed) = &scope.placed_occurrences {
            existing.extend(placed.occurrences.iter().cloned());
        }
    }
    let mut candidates = HashMap::new();
    let mut count = HashMap::<OccurrenceId, usize>::new();
    for feature in features.iter() {
        if !listed.contains(&feature.id) {
            continue;
        }
        let Some((stream, record)) = items.get(&feature.id) else {
            continue;
        };
        let Some(Some(group)) = groups.get(&(stream.as_str(), *record)) else {
            continue;
        };
        let FeatureOperation::Native { kind, .. } = &feature.definition.operation else {
            continue;
        };
        if kind.as_str() != "f3d:NewComponent" {
            continue;
        }
        let Some(Some(carrier)) = carriers.get(&(stream.as_str(), group.occurrence_record_index))
        else {
            continue;
        };
        let Some(Some(occurrence)) = occurrences.get(carrier.id.as_str()) else {
            continue;
        };
        if existing.contains(&occurrence.id)
            || !places
                .owners
                .get(&occurrence.id)
                .is_some_and(|owner| spanned.contains(*owner))
        {
            continue;
        }
        *count.entry(occurrence.id.clone()).or_default() += 1;
        candidates.insert(
            feature.id.clone(),
            (stream.as_str(), group, carrier, occurrence.id.clone()),
        );
    }
    candidates.retain(|_, (_, _, _, occurrence)| count.get(occurrence) == Some(&1));
    let by_feature = features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect::<HashMap<_, _>>();
    let mut moves = HashMap::new();
    for feature in features.iter() {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        let Some(intent) = scope.occurrence_transfer_intent.as_ref() else {
            continue;
        };
        if scope.kind_name() != "CutPaste" || !intent.valid_for_scope(scope) {
            continue;
        }
        let Some(stream) = native_stream(&scope.id) else {
            continue;
        };
        let Some(index) = intent.occurrence_record_index else {
            continue;
        };
        let local = carriers
            .get(&(stream, index))
            .and_then(|carrier| *carrier)
            .filter(|carrier| {
                intent
                    .component_record_index
                    .is_none_or(|component| component == carrier.component_record_index)
            })
            .map(|carrier| carrier.id.as_str());
        let external = records
            .xref_references
            .iter()
            .filter(|reference| {
                reference.placement_source.as_ref().is_some_and(|source| {
                    source.stream == stream && source.carrier_record_index == u64::from(index)
                })
            })
            .map(|reference| reference.id.as_str());
        let mut joined = local
            .into_iter()
            .chain(external)
            .filter_map(|native| occurrences.get(native).and_then(|occurrence| *occurrence))
            .filter(|occurrence| {
                places
                    .owners
                    .get(&occurrence.id)
                    .is_some_and(|owner| spanned.contains(*owner))
            });
        if let (Some(occurrence), None) = (joined.next(), joined.next()) {
            moves.insert(feature.id.clone(), occurrence.id.clone());
        }
    }
    for container in containers {
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        let mut earlier = HashMap::new();
        for member in members {
            let Member::Feature(id) = member else {
                continue;
            };
            if let Some((stream, _, carrier, occurrence)) = candidates.get(id) {
                earlier.insert(
                    (*stream, carrier.record_index),
                    (carrier.component_record_index, occurrence),
                );
                continue;
            }
            let Some((stream, _)) = items.get(id) else {
                continue;
            };
            let Some(feature) = by_feature.get(id) else {
                continue;
            };
            let Some(scope) = feature
                .native_ref
                .as_ref()
                .and_then(|id| scopes.get(id.as_str()))
            else {
                continue;
            };
            let Some(intent) = scope.occurrence_transfer_intent.as_ref() else {
                continue;
            };
            if native_stream(&scope.id) != Some(stream.as_str())
                || scope.kind_name() != "CutPaste"
                || intent.mode != DesignOccurrenceTransferMode::Reparent
                || !intent.valid_for_scope(scope)
            {
                continue;
            }
            let Some(occurrence_index) = intent.occurrence_record_index else {
                continue;
            };
            let Some((component, occurrence)) = earlier.get(&(stream.as_str(), occurrence_index))
            else {
                continue;
            };
            if intent.component_record_index == Some(*component) {
                moves.insert(id.clone(), (*occurrence).clone());
            }
        }
    }
    unbind_first_moves(
        containers,
        &by_feature,
        &scopes,
        |id| candidates.get(id).map(|(_, _, _, occurrence)| occurrence),
        &mut moves,
    );
    drop(by_feature);
    for feature in features {
        let Some((_, group, _, occurrence)) = candidates.get(&feature.id) else {
            continue;
        };
        feature.definition.operation = FeatureOperation::Place(Box::new(Place {
            occurrence: occurrence.clone(),
            placement: None,
            scale: None,
            base: None,
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::from([(
                cadmpeg_ir::codec_name!("f3d:item_kind"),
                NativeOption::Text(Dimension::Literal(item_kind.clone())),
            )]),
        }));
        feature.native_ref = cadmpeg_ir::native::native_record_id(group.id.clone());
    }
    moves
}

/// Removes each binding of a `CutPaste` after the rollback whose occurrence no
/// earlier member names. The item that creates the occurrence is then not
/// read, and the first `Place` that names an occurrence states that it creates
/// it (§6.7).
fn unbind_first_moves<'a>(
    containers: &[Container],
    features: &HashMap<&FeatureId, &Feature>,
    scopes: &HashMap<&str, &'a DesignParameterScope>,
    created: impl Fn(&FeatureId) -> Option<&'a OccurrenceId>,
    moves: &mut HashMap<FeatureId, OccurrenceId>,
) {
    for container in containers {
        let Container::Ordered {
            members,
            rollback: Some(rollback),
            ..
        } = container
        else {
            continue;
        };
        let Some(built) = rollback.built(members).map(<[Member]>::len) else {
            continue;
        };
        let mut named = HashSet::new();
        for (at, member) in members.iter().enumerate() {
            let Member::Feature(id) = member else {
                continue;
            };
            named.extend(created(id).cloned());
            let placed = features
                .get(id)
                .and_then(|feature| scopes.get(feature.native_ref.as_ref()?.as_str()))
                .and_then(|scope| scope.placed_occurrences.as_ref());
            if let Some(placed) = placed {
                named.extend(placed.occurrences.iter().cloned());
            }
            let Some(moved) = moves.get(id) else {
                continue;
            };
            if at < built || named.contains(moved) {
                named.insert(moved.clone());
            } else {
                moves.remove(id);
            }
        }
    }
}

/// Give each item that pastes or cuts one occurrence the name that Fusion
/// shows: the stored kind spelling and the name of the occurrence. Each name
/// is composed and charged; an item whose occurrence has no known name keeps
/// the kind spelling and the ordinal.
pub(super) fn names(
    features: &mut [Feature],
    occurrences: &[Occurrence],
    definitions: &[ProductDefinition],
    records: &Records,
    losses: &mut Vec<LossNote>,
) {
    let scopes = records
        .design_parameter_scopes
        .iter()
        .filter(|scope| {
            matches!(scope.kind_name(), "CopyPaste" | "CutPaste") && stored_name(scope).is_none()
        })
        .map(|scope| (scope.id.as_str(), scope))
        .collect::<HashMap<_, _>>();
    if scopes.is_empty() {
        return;
    }
    let occurrences = occurrences
        .iter()
        .map(|occurrence| (&occurrence.id, occurrence))
        .collect::<HashMap<_, _>>();
    let definitions = definitions
        .iter()
        .filter_map(|definition| Some((&definition.id, definition.source_name.as_deref()?)))
        .collect::<HashMap<_, _>>();
    let ordinals = records
        .design_component_occurrences
        .iter()
        .map(|carrier| (carrier.id.as_str(), carrier.occurrence_ordinal()))
        .collect::<HashMap<_, _>>();
    for feature in features {
        let Some(scope) = feature
            .native_ref
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()))
        else {
            continue;
        };
        let shown = match &feature.definition.operation {
            FeatureOperation::Place(place) => {
                occurrences.get(&place.occurrence).and_then(|occurrence| {
                    occurrence.name.clone().or_else(|| {
                        let ordinal = ordinals.get(occurrence.native_ref.as_ref()?.as_str())?;
                        let definition = definitions.get(&occurrence.prototype)?;
                        Some(format!("{definition}:{ordinal}"))
                    })
                })
            }
            _ => None,
        };
        if let Some(shown) = shown {
            feature.name = Some(format!("{} {shown}", scope.source_kind_name()));
        }
        losses.push(composed_name_loss(
            scope,
            feature.name.as_deref().unwrap_or_default(),
        ));
    }
}

/// The occurrences that the scope places. A source whose record joins no
/// occurrence is an insert member of its own.
pub(super) fn place(source: &mut Source<'_>) -> Option<FeatureOperation> {
    if source.scope.kind_name() == "CutPaste" {
        let intent = source.scope.occurrence_transfer_intent.as_ref()?;
        let mut options = NativeOptions::new();
        for (name, value) in [
            (
                "source_owner",
                intent.source_owner_component_record_index.map(u64::from),
            ),
            (
                "target_owner",
                intent.target_owner_component_record_index.map(u64::from),
            ),
        ] {
            if let Some(value) = value.and_then(|value| i64::try_from(value).ok()) {
                let key =
                    cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?;
                options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
            }
        }
        for (name, transform) in [
            (
                cadmpeg_ir::codec_name!("f3d:source_world_transform_cm"),
                intent.source_transform,
            ),
            (
                cadmpeg_ir::codec_name!("f3d:target_transform_cm"),
                intent.target_transform,
            ),
        ] {
            let Some(transform) = transform else { continue };
            let rows = transform
                .rows()
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|value| {
                            FiniteReal::new(value)
                                .map(|value| NativeOption::Real(Dimension::Literal(value)))
                        })
                        .collect::<Option<Vec<_>>>()
                        .map(NativeOption::List)
                })
                .collect::<Option<Vec<_>>>()?;
            options.insert(name, NativeOption::List(rows));
        }
        if let Some(collection) = intent.target_owner_collection_record_index {
            options.insert(
                cadmpeg_ir::codec_name!("f3d:target_owner_collection"),
                NativeOption::Integer(Dimension::Literal(i64::from(collection))),
            );
        }
        if let Some(occurrence) = source.cut_occurrence {
            if intent.source_transform.is_none() {
                source.unread.push("the earlier placement (DR-1193)");
            }
            let placement = intent.target_transform.and_then(|matrix| {
                let transform = crate::design::components::neutral_affine(matrix)?;
                let mut placement = Construction::<kinds::Frame>::default();
                placement.after.push(PostStep::Fixed(transform));
                Some(placement)
            });
            if placement.is_none() {
                source.unread.push("the target placement");
            } else {
                options.remove(&cadmpeg_ir::codec_name!("f3d:target_transform_cm"));
            }
            return Some(FeatureOperation::Place(Box::new(Place {
                occurrence: occurrence.clone(),
                base: placement.as_ref().map(|_| PlacementBase::Parent),
                placement,
                scale: None,
                constraints: Vec::new(),
                packaged: None,
                native_options: options,
                source_settings: NativeOptions::from([(
                    cadmpeg_ir::codec_name!("f3d:item_kind"),
                    NativeOption::Text(Dimension::Literal(NonBlankString::new("CutPaste")?)),
                )]),
            })));
        }
        let mode = match intent.mode {
            crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Copy => "copy",
            crate::records::feature::occurrence_transfer::DesignOccurrenceTransferMode::Reparent => "reparent",
        };
        options.insert(
            cadmpeg_ir::codec_name!("f3d:mode"),
            NativeOption::Text(Dimension::Literal(NonBlankString::new(mode)?)),
        );
        for (name, value) in [
            ("relation", intent.relation_record_index.map(u64::from)),
            ("occurrence", intent.occurrence_record_index.map(u64::from)),
            ("component", intent.component_record_index),
        ] {
            if let Some(value) = value.and_then(|value| i64::try_from(value).ok()) {
                let key =
                    cadmpeg_ir::design::names::CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name)?;
                options.insert(key, NativeOption::Integer(Dimension::Literal(value)));
            }
        }
        source.unread.push(if intent.source_transform.is_some() {
            "the transferred occurrence"
        } else {
            "the transferred occurrence and earlier placement"
        });
        return Some(FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:CutPaste"),
            marker: None,
            native_options: options,
            source_settings: NativeOptions::new(),
        });
    }
    let placed = source.scope.placed_occurrences.as_ref()?;
    let occurrences = placed
        .occurrences
        .iter()
        .filter(|occurrence| source.read.places_occurrence(occurrence))
        .cloned()
        .collect::<Vec<_>>();
    if occurrences.len() != placed.occurrences.len() {
        const COMPONENT: &str = "a placed component";
        if occurrences.is_empty() {
            source.unread.push(COMPONENT);
        } else {
            source.unstated(COMPONENT);
        }
    }
    let source_settings = NativeOptions::from([(
        cadmpeg_ir::codec_name!("f3d:item_kind"),
        NativeOption::Text(Dimension::Literal(NonBlankString::new(
            source.scope.kind_name(),
        )?)),
    )]);
    Some(match occurrences.as_slice() {
        [] => {
            let sources = placed.unjoined.len() + placed.occurrences.len();
            FeatureOperation::unresolved(if sources > 1 {
                OperationFamily::PlaceSet
            } else {
                OperationFamily::Place
            })
        }
        [occurrence] if placed.complete() => FeatureOperation::Place(Box::new(Place {
            occurrence: occurrence.clone(),
            placement: None,
            scale: None,
            base: None,
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings,
        })),
        _ => {
            let mut native_options = NativeOptions::new();
            if !placed.complete() {
                let records = placed
                    .unjoined
                    .iter()
                    .filter_map(|record| i64::try_from(*record).ok())
                    .map(|record| NativeOption::Integer(Dimension::Literal(record)))
                    .collect();
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:insert_members"),
                    NativeOption::List(records),
                );
            }
            FeatureOperation::PlaceSet(Box::new(PlaceSet {
                occurrences,
                native_options,
                source_settings,
            }))
        }
    })
}

/// A pattern whose seed and instances are component occurrences.
pub(super) fn pattern(
    layout: PatternLayout,
    index: impl Fn(u32) -> Option<InstanceIndex>,
    native_options: NativeOptions,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const SEED: &str = "the seed component";
    let placed = source.scope.placed_occurrences.as_ref();
    let seed = placed
        .and_then(|placed| placed.occurrences.first())
        .and_then(|seed| source.read.component(seed, source.component));
    let seeds = source.selection(seed.into_iter().collect(), SEED);
    let generated = placed.map_or(&[][..], |placed| placed.occurrences.get(1..).unwrap_or(&[]));
    let instances = (1..)
        .zip(generated)
        .filter(|(_, occurrence)| source.read.places_occurrence(occurrence))
        .filter_map(|(position, occurrence)| {
            Some(ComponentInstance {
                index: index(position)?,
                occurrences: vec![occurrence.clone()],
            })
        })
        .collect::<Vec<_>>();
    let stored = placed.map_or(0, |placed| placed.occurrences.len() + placed.unjoined.len());
    if instances.len() + 1 < stored.max(2) {
        source.unstated("an instance of the pattern");
    }
    FeatureOperation::ComponentPattern(Box::new(ComponentPattern {
        seeds,
        layout,
        instances,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests;
