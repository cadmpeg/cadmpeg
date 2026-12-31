// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::configuration::FeatureStateOverride;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::ids::{BodyId, Identity};
use cadmpeg_ir::report::loss::LossNote;

use super::configurations::Configurations;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

const IMPORTED_SURFACE_TOKEN: &str = "Surface-Imported";

/// States each import feature of `histories` as stored geometry, with the
/// bodies of `bodies` that it owns. `local_body_owners` gives the owning
/// feature of each imported-body site by name.
pub(super) fn project(
    features: &mut [Feature],
    histories: &[FeatureHistory],
    local_body_owners: &[(String, String)],
    bodies: &[BodyId],
    losses: &mut Vec<LossNote>,
) {
    for record in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|record| is_import_feature(record.input_class.as_deref()))
    {
        if !stated_import(features, record.id.as_str(), losses) {
            continue;
        }
        let same_name = histories
            .iter()
            .flat_map(|history| &history.features)
            .filter(|other| other.name == record.name)
            .count();
        if same_name == 1 {
            bind(
                features,
                record.id.as_str(),
                owned_bodies(&record.name, local_body_owners, bodies),
            );
        }
        if surface_import_assumed(record.input_class.as_deref(), &record.kind) {
            losses.push(
                SldprtLossCode::FeatureImportedSurfaceAssumed
                    .note(format!(
                        "feature {}: reference surface of type {} is read as an imported surface.",
                        record.id, record.kind
                    ))
                    .with_entity(record.id.as_str()),
            );
        }
    }
}

/// The bodies of `bodies` that the imported-body sites of the feature `name`
/// hold.
fn owned_bodies(
    name: &str,
    local_body_owners: &[(String, String)],
    bodies: &[BodyId],
) -> Vec<BodyId> {
    bodies
        .iter()
        .filter(|body| {
            local_body_owners.iter().any(|(site, owner)| {
                owner == name
                    && body
                        .as_str()
                        .strip_suffix(site.as_str())
                        .is_some_and(|rest| rest.ends_with('@'))
            })
        })
        .cloned()
        .collect()
}

/// States `owned` as the bodies of the stored import that `record` gives.
fn bind(features: &mut [Feature], record: &str, owned: Vec<BodyId>) {
    if owned.is_empty() {
        return;
    }
    if let Some(FeatureOperation::Stored { bodies, .. }) = features
        .iter_mut()
        .find(|feature| feature.native_ref.as_ref().map(Identity::as_str) == Some(record))
        .map(|feature| &mut feature.definition.operation)
    {
        *bodies = Some(owned);
    }
}

/// Keeps the bodies that an import names to the active configuration: each
/// other configuration states the import without bodies. A configuration takes
/// the definition of its parent, so only one without a parent, or whose parent
/// is active, states its own, and an active one with a parent states the
/// bodies again.
pub(super) fn unbind_inactive(features: &[Feature], configurations: &mut Configurations) {
    let active = configurations.active.as_ref();
    for feature in features {
        if !matches!(
            &feature.definition.operation,
            FeatureOperation::Stored {
                bodies: Some(_),
                origin: StoredOrigin::Imported {},
                ..
            }
        ) {
            continue;
        }
        let mut unbound = feature.definition.clone();
        if let FeatureOperation::Stored { bodies, .. } = &mut unbound.operation {
            *bodies = None;
        }
        for record in &mut configurations.records {
            let is_active = active == Some(&record.id);
            let definition = match &record.parent {
                None if is_active => continue,
                Some(_) if is_active => &feature.definition,
                Some(parent) if active != Some(parent) => continue,
                _ => &unbound,
            };
            let state = record.overrides.features.entry(feature.id.clone());
            state
                .or_insert_with(FeatureStateOverride::new)
                .definition
                .get_or_insert_with(|| definition.clone());
        }
    }
}

fn is_import_feature(class: Option<&str>) -> bool {
    matches!(
        class,
        Some(super::operation::BASE_BODY_CLASS | "moMBimport_c" | "moRefSurface_c")
    )
}

fn surface_import_assumed(class: Option<&str>, kind: &str) -> bool {
    class == Some("moRefSurface_c") && !kind.eq_ignore_ascii_case(IMPORTED_SURFACE_TOKEN)
}

fn stated_import(features: &mut [Feature], record: &str, losses: &mut Vec<LossNote>) -> bool {
    let Some(feature) = super::sole_feature_of_record(features, record) else {
        return false;
    };
    if !state(&mut feature.definition.operation) {
        return false;
    }
    losses.push(SldprtLossCode::FeatureImportedOptionsUnread.note(format!(
        "feature {}: import options remain unread; current bodies and native values are retained.",
        feature.id
    )));
    true
}

fn state(operation: &mut FeatureOperation) -> bool {
    super::keep_stored(operation, || StoredOrigin::Imported {})
}

#[cfg(test)]
mod tests;
