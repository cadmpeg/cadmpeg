// SPDX-License-Identifier: Apache-2.0
//! Native Tagging selection diagnostics.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::decode::unique_index;
use cadmpeg_ir::report::loss::LossNote;

use super::{
    ClassId, FeatureInventory, PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily, OBJECT_COLLECTION_TYPE, SURFACE_BODY_TYPE,
};
use crate::loss::InventorLossCode;
use crate::pmdc::{type_id_string, PmDcReference};

pub(crate) const CLASS_ID: ClassId = ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
    0xe8, 0x99, 0xdb, 0xdf, 0xd3, 0x11, 0x65, 0xaf, 0xc0, 0x00, 0x01, 0x85, 0xe8, 0x9c, 0x6b, 0x4f,
]));

pub(crate) fn unique_owner(labels: &[super::PmDcFeatureLabel], feature: &PmDcFeature) -> bool {
    labels
        .iter()
        .filter(|label| {
            label.identity.segment_token == feature.identity.segment_token
                && label.header.owner.record_ordinal() == Some(feature.identity.record_ordinal)
        })
        .take(2)
        .count()
        == 1
}

fn local(reference: PmDcReference) -> bool {
    reference.qualified() && reference.index() != 0
}

fn refusal<'a>(
    feature: &PmDcFeature,
    property: impl FnMut(u32) -> Option<&'a PmDcFeatureProperty>,
) -> &'static str {
    match selected_body(feature, property) {
        Ok(_) => {
            "slot 0 body selection requires its input/result revision and topology-naming effect"
        }
        Err(reason) => reason,
    }
}

/// The ordinal of the one surface-body wrapper in a structurally read
/// Tagging selection. `Err` is the first structural refusal.
fn selected_body<'a>(
    feature: &PmDcFeature,
    mut property: impl FnMut(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Result<u32, &'static str> {
    if feature.properties.marker() != 2 {
        return Err("property-vector marker requires the type-2 form");
    }
    let [reference] = feature.properties.references() else {
        return Err("property vector requires one slot");
    };
    if !local(*reference) {
        return Err("slot 0 requires a qualified non-null collection reference");
    }
    let collection_ordinal = reference.index() - 1;
    let Some(collection) = property(collection_ordinal) else {
        return Err("slot 0 requires one typed collection record");
    };
    if collection.identity.segment_token != feature.identity.segment_token
        || collection.identity.record_ordinal != collection_ordinal
        || collection.save_version_major != feature.save_version_major
        || collection.identity.type_id.as_str() != type_id_string(OBJECT_COLLECTION_TYPE)
    {
        return Err("slot 0 requires the same-segment object-collection type and version");
    }
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::ObjectCollection,
        items,
    } = &collection.kind
    else {
        return Err("slot 0 requires the object-collection property form");
    };
    if items.marker() != 2 {
        return Err("slot 0 collection requires the type-2 member list");
    }
    let [member] = items.references() else {
        return Err("slot 0 collection requires one surface-body member");
    };
    if !local(*member) {
        return Err("slot 0 member requires a qualified non-null body-wrapper reference");
    }
    let body_ordinal = member.index() - 1;
    let Some(body) = property(body_ordinal) else {
        return Err("slot 0 member requires one typed surface-body wrapper");
    };
    if body.identity.segment_token != feature.identity.segment_token
        || body.identity.record_ordinal != body_ordinal
        || body.save_version_major != feature.save_version_major
        || body.identity.type_id.as_str() != type_id_string(SURFACE_BODY_TYPE)
        || !matches!(body.kind, PmDcFeaturePropertyKind::SurfaceBody { .. })
    {
        return Err("slot 0 member requires the same-segment surface-body type, form, and version");
    }
    Ok(body_ordinal)
}

fn property<'a>(
    inventory: &'a FeatureInventory,
    token: &str,
    ordinal: u32,
) -> Option<&'a PmDcFeatureProperty> {
    let mut found = None;
    for record in &inventory.properties {
        if record.identity.segment_token.as_str() != token
            || record.identity.record_ordinal != ordinal
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(record);
    }
    found
}

fn tagging_label<'a>(
    inventory: &'a FeatureInventory,
    feature: &PmDcFeature,
) -> Option<&'a super::PmDcFeatureLabel> {
    if !unique_owner(&inventory.labels, feature) {
        return None;
    }
    inventory.labels.iter().find(|label| {
        label.identity.segment_token == feature.identity.segment_token
            && label.header.owner.record_ordinal() == Some(feature.identity.record_ordinal)
            && label.class_id() == CLASS_ID
    })
}

fn derived_feature<'a>(inventory: &'a FeatureInventory, token: &str) -> Option<&'a PmDcFeature> {
    let mut found = None;
    for feature in &inventory.features {
        if feature.identity.segment_token.as_str() != token {
            continue;
        }
        let derived = inventory.labels.iter().any(|label| {
            label.identity.segment_token.as_str() == token
                && label.class_id() == super::derived::CLASS_ID
                && label.header.owner.record_ordinal() == Some(feature.identity.record_ordinal)
        });
        if !derived {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(feature);
    }
    found
}

/// The Tagging record is the next feature after the segment's single derived
/// stored-body feature, and its only collection member is that feature's
/// slot-1 result wrapper.
fn selects_derived_result(feature: &PmDcFeature, inventory: &FeatureInventory) -> bool {
    let Some(label) = tagging_label(inventory, feature) else {
        return false;
    };
    if !label.participants.references().is_empty() {
        return false;
    }
    let token = feature.identity.segment_token.as_str();
    let Ok(member) = selected_body(feature, |ordinal| property(inventory, token, ordinal)) else {
        return false;
    };
    let Some(derived) = derived_feature(inventory, token) else {
        return false;
    };
    let Some(slot) = derived
        .properties
        .references()
        .get(1)
        .copied()
        .filter(|reference| local(*reference))
    else {
        return false;
    };
    if slot.record_ordinal() != Some(member) {
        return false;
    }
    let derived_ordinal = derived.identity.record_ordinal;
    let tagging_ordinal = feature.identity.record_ordinal;
    tagging_ordinal > derived_ordinal
        && !inventory.features.iter().any(|other| {
            other.identity.segment_token.as_str() == token
                && derived_ordinal < other.identity.record_ordinal
                && other.identity.record_ordinal < tagging_ordinal
        })
}

/// Tagging records that select the segment's single derived result as the
/// next feature and whose history step touches no part solid.
///
/// Each is one open operation-graph charge. The record stays native, and
/// the topology-naming loss stays.
pub(crate) fn non_solid_derived_result_count(
    inventory: &FeatureInventory,
    effects: &BTreeMap<String, super::step_effects::StepEffect>,
) -> usize {
    if effects.is_empty() {
        return 0;
    }
    inventory
        .features
        .iter()
        .filter(|feature| {
            effects.get(feature.id().as_str())
                == Some(&super::step_effects::StepEffect::NoPartSolidTouched)
                && selects_derived_result(feature, inventory)
        })
        .count()
}

pub(crate) fn native_losses(inventory: &FeatureInventory) -> Vec<LossNote> {
    if !inventory
        .labels
        .iter()
        .any(|label| label.class_id() == CLASS_ID)
    {
        return Vec::new();
    }
    let features = unique_index(inventory.features.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let properties = unique_index(inventory.properties.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let mut counts = BTreeMap::new();
    let mut owners = HashSet::new();
    for label in inventory
        .labels
        .iter()
        .filter(|label| label.class_id() == CLASS_ID)
    {
        let token = label.identity.segment_token.as_str();
        let owner = label
            .header
            .owner
            .record_ordinal()
            .ok_or(label.identity.record_ordinal);
        if !owners.insert((token, owner)) {
            continue;
        }
        let reason = label
            .header
            .owner
            .record_ordinal()
            .and_then(|ordinal| features.get(&(token, ordinal)))
            .and_then(Option::as_ref)
            .map_or("label owner requires one typed feature record", |feature| {
                if unique_owner(&inventory.labels, feature) {
                    refusal(feature, |ordinal| {
                        properties.get(&(token, ordinal))?.as_ref().copied()
                    })
                } else {
                    "label owner requires one feature label"
                }
            });
        let derived = inventory.labels.iter().any(|other| {
            other.identity.segment_token == label.identity.segment_token
                && other.class_id() == super::derived::CLASS_ID
        });
        *counts.entry((derived, reason)).or_insert(0_usize) += 1;
    }
    counts
        .into_iter()
        .map(|((derived, reason), count)| {
            let code = if derived {
                InventorLossCode::FeatureDerivedTaggingNative
            } else {
                InventorLossCode::FeatureTaggingNative
            };
            code.note(format!(
                "{count} Tagging feature(s) remain native: {reason}."
            ))
        })
        .collect()
}

#[cfg(test)]
mod tests;
