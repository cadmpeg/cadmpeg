// SPDX-License-Identifier: Apache-2.0
//! Restrict the historical body centres of a feature to the bodies of its
//! product definition.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::{Feature, FeatureId};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Body;

use super::history_states::PlacedState;
use crate::history_records::AsmHistory;
use crate::loss::F3dLossCode;

/// The source of the product owner of one body slot of a history.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SlotOwner {
    /// The one active model body at the slot in the history's BREP.
    Body(BodyId),
    /// The first feature in timeline order whose state holds the slot.
    Creator(FeatureId),
}

#[derive(Debug)]
pub(crate) struct FeatureCenterSlots {
    feature: FeatureId,
    slots: Vec<(i64, SlotOwner)>,
}

/// The owner sources of the `body_centers` slots of each feature.
#[derive(Debug, Default)]
pub(crate) struct BodyCenterScopes {
    features: Vec<FeatureCenterSlots>,
}

fn body_centers() -> NonBlankString {
    cadmpeg_core::nonblank_literal!("body_centers")
}

fn affected_bodies() -> NonBlankString {
    cadmpeg_core::nonblank_literal!("affected_bodies")
}

fn center_slots(value: &str) -> impl Iterator<Item = Option<i64>> + '_ {
    value
        .split(';')
        .map(|entry| entry.split_once(':').and_then(|(id, _)| id.parse().ok()))
}

pub(crate) fn collect(
    features: &[Feature],
    histories: &[AsmHistory],
    placements: &[Option<PlacedState>],
    active_bodies: &[Body],
    primary_brep: Option<&str>,
) -> BodyCenterScopes {
    let active = super::stored_bodies::ActiveBodies::new(active_bodies, primary_brep);
    let mut order: Vec<usize> = (0..features.len()).collect();
    order.sort_by_key(|&index| features[index].ordinal);
    let mut creators = HashMap::<(usize, i64), &FeatureId>::new();
    let mut out = Vec::new();
    for index in order {
        let feature = &features[index];
        let Some(placement) = placements.get(index).and_then(Option::as_ref) else {
            continue;
        };
        let history = placement.history;
        let Some(history_record) = histories.get(history) else {
            continue;
        };
        let source = super::face_resolution::historical_brep_source(&history_record.id);
        let centers = feature
            .source_properties
            .get(&body_centers())
            .map(|value| center_slots(value).collect::<Option<Vec<_>>>());
        let incomplete = feature
            .source_properties
            .get(&cadmpeg_core::nonblank_literal!("body_centers_incomplete"))
            .map(|value| {
                value
                    .split(';')
                    .map(|slot| slot.parse().ok())
                    .collect::<Option<Vec<i64>>>()
            });
        if centers.is_none() && incomplete.is_none() {
            continue;
        }
        let (Some(mut slots), Some(incomplete)) = (
            centers.unwrap_or(Some(Vec::new())),
            incomplete.unwrap_or(Some(Vec::new())),
        ) else {
            continue;
        };
        for slot in incomplete {
            if !slots.contains(&slot) {
                slots.push(slot);
            }
        }
        let slots = slots
            .into_iter()
            .map(|slot| {
                let creator = *creators.entry((history, slot)).or_insert(&feature.id);
                let owner = active.owner_body(slot, source).map_or_else(
                    || SlotOwner::Creator(creator.clone()),
                    |body| SlotOwner::Body(body.clone()),
                );
                (slot, owner)
            })
            .collect();
        out.push(FeatureCenterSlots {
            feature: feature.id.clone(),
            slots,
        });
    }
    BodyCenterScopes { features: out }
}

/// Remove from each feature's `body_centers`, `body_centers_exact`, and
/// `body_centers_incomplete` the slots that another product definition owns.
pub(crate) fn apply(model: &mut Model, scopes: &BodyCenterScopes, losses: &mut Vec<LossNote>) {
    let mut body_owners = HashMap::<&BodyId, BTreeSet<&ProductDefinitionId>>::new();
    for definition in &model.product_definitions {
        for body in &definition.bodies {
            body_owners.entry(body).or_default().insert(&definition.id);
        }
    }
    let features: HashMap<&FeatureId, &Feature> = model
        .features
        .iter()
        .map(|feature| (&feature.id, feature))
        .collect();
    let feature_owners: HashMap<&FeatureId, &ProductDefinitionId> = model
        .features
        .iter()
        .filter_map(|feature| Some((&feature.id, feature.product_definition.as_ref()?)))
        .collect();
    let mut removals = BTreeMap::<FeatureId, (BTreeSet<i64>, Option<LossNote>)>::new();
    for entry in &scopes.features {
        let Some(&owner) = feature_owners.get(&entry.feature) else {
            continue;
        };
        let Some(feature) = features.get(&entry.feature) else {
            continue;
        };
        let affected: BTreeSet<i64> = feature
            .source_properties
            .get(&affected_bodies())
            .into_iter()
            .flat_map(|value| value.split(','))
            .filter_map(|slot| slot.parse().ok())
            .collect();
        let mut removed = BTreeSet::new();
        let mut inferred = Vec::new();
        let mut unresolved = Vec::new();
        for (slot, source) in &entry.slots {
            let slot_owner = match source {
                SlotOwner::Body(body) => body_owners
                    .get(body)
                    .filter(|owners| owners.len() == 1)
                    .and_then(|owners| owners.first().copied()),
                SlotOwner::Creator(creator) => feature_owners.get(creator).copied(),
            };
            match slot_owner {
                Some(slot_owner) if slot_owner != owner && !affected.contains(slot) => {
                    removed.insert(*slot);
                    if matches!(source, SlotOwner::Creator(_)) {
                        inferred.push(*slot);
                    }
                }
                Some(_) => {}
                None => unresolved.push(*slot),
            }
        }
        if removed.is_empty() {
            continue;
        }
        let note = (!inferred.is_empty() || !unresolved.is_empty()).then(|| {
            let list = |slots: &[i64]| {
                slots
                    .iter()
                    .map(i64::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            F3dLossCode::HistoricalBodyCenterOwnerAssumed.note(format!(
                "{} body centres hold bodies of several product definitions; slot(s) [{}] take the owner of the first feature that holds them, and slot(s) [{}] with no owner stay listed.",
                entry.feature,
                list(&inferred),
                list(&unresolved)
            ))
        });
        removals.insert(entry.feature.clone(), (removed, note));
    }
    for feature in &mut model.features {
        let Some((removed, note)) = removals.remove(&feature.id) else {
            continue;
        };
        let keep = |slot: &str| {
            !slot
                .parse::<i64>()
                .is_ok_and(|slot| removed.contains(&slot))
        };
        rewrite(feature, body_centers(), ';', |entry| {
            entry.split_once(':').is_none_or(|(slot, _)| keep(slot))
        });
        rewrite(
            feature,
            cadmpeg_core::nonblank_literal!("body_centers_exact"),
            ',',
            keep,
        );
        rewrite(
            feature,
            cadmpeg_core::nonblank_literal!("body_centers_incomplete"),
            ';',
            keep,
        );
        losses.extend(note);
    }
}

fn rewrite(
    feature: &mut Feature,
    key: NonBlankString,
    separator: char,
    keep: impl Fn(&str) -> bool,
) {
    let Some(value) = feature.source_properties.get(&key) else {
        return;
    };
    let kept = value
        .split(separator)
        .filter(|entry| keep(entry))
        .collect::<Vec<_>>()
        .join(&separator.to_string());
    if kept.is_empty() {
        feature.source_properties.remove(&key);
    } else {
        feature.source_properties.insert(key, kept);
    }
}

#[cfg(test)]
mod tests;
