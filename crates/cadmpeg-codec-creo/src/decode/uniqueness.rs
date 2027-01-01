// SPDX-License-Identifier: Apache-2.0
//! Unique-owner lookups for feature definitions, transforms, profiles, and datum planes.

use crate::decode::source_carriers::SourceUnitCarriers;

use crate::container::ContainerScan;
use cadmpeg_core::decode::exactly_one;

use super::feature_history::axes::section_profile_ref;
use super::operation::Profile;
use super::sketch_ids::feature_sketch_record_id;

pub(super) fn unique_owned_feature_definition(
    definitions: &[crate::feature::definitions::FeatureDefinition],
    feature_id: u32,
) -> Option<&crate::feature::definitions::FeatureDefinition> {
    exactly_one(
        definitions
            .iter()
            .filter(|definition| definition.identity.owner_feature_id() == Some(feature_id)),
    )
}

pub(super) fn unique_feature_section_transform(
    transforms: &[crate::placement::FeatureSectionTransform],
    definition_id: u32,
    section_offset: usize,
) -> Option<&crate::placement::FeatureSectionTransform> {
    let transform = exactly_one(transforms.iter().filter(|transform| {
        transform.definition_id == definition_id && transform.offset == section_offset
    }))?;
    if let Some(feature_id) = transform.feature_id {
        let feature_matches = transforms
            .iter()
            .filter(|candidate| candidate.feature_id == Some(feature_id))
            .count();
        if feature_matches != 1 {
            return None;
        }
    }
    Some(transform)
}

/// The section transforms that `unique_feature_section_transform` finds.
pub(super) fn unique_section_transforms(
    transforms: &[crate::placement::FeatureSectionTransform],
) -> impl Iterator<Item = &crate::placement::FeatureSectionTransform> {
    transforms.iter().filter(|transform| {
        unique_feature_section_transform(transforms, transform.definition_id, transform.offset)
            .is_some()
    })
}

pub(super) fn unique_feature_definition_for_transform<'a>(
    definitions: &'a [crate::feature::definitions::FeatureDefinition],
    transform: &crate::placement::FeatureSectionTransform,
) -> Option<&'a crate::feature::definitions::FeatureDefinition> {
    exactly_one(definitions.iter().filter(|definition| {
        definition.identity.id() == transform.definition_id
            && definition
                .section_3d
                .as_ref()
                .is_some_and(|section| section.offset == transform.offset)
    }))
}

pub(super) fn unique_feature_profile_definition<'a>(
    definitions: &'a [crate::feature::definitions::FeatureDefinition],
    transforms: &'a [crate::placement::FeatureSectionTransform],
    feature_id: u32,
) -> Option<&'a crate::feature::definitions::FeatureDefinition> {
    let places_chain = |transform: &crate::placement::FeatureSectionTransform| {
        unique_feature_definition_for_transform(definitions, transform)
            .is_some_and(crate::feature::definitions::FeatureDefinition::is_curve_chain)
    };
    let mut feature_transforms = transforms
        .iter()
        .filter(|transform| transform.feature_id == Some(feature_id) && !places_chain(transform));
    match (feature_transforms.next(), feature_transforms.next()) {
        (Some(transform), None) => unique_feature_definition_for_transform(definitions, transform),
        (None, None) => exactly_one(definitions.iter().filter(|definition| {
            definition.identity.owner_feature_id() == Some(feature_id)
                && !definition.is_curve_chain()
        })),
        _ => None,
    }
}

pub(super) fn unique_feature_profile_ref(
    scan: &ContainerScan,
    source_carriers: &SourceUnitCarriers,
    feature_id: u32,
) -> Profile {
    unique_feature_profile_definition(
        &scan.features.definitions,
        &scan.features.section_transforms,
        feature_id,
    )
    .map_or(Profile::Unread, |definition| {
        section_profile_ref(
            source_carriers,
            feature_sketch_record_id(source_carriers.definition_counts(scan), definition),
        )
    })
}

pub(super) fn unique_feature_datum_plane(
    datums: &[crate::datum::DatumPlaneRecord],
    feature_id: u32,
) -> Option<&crate::datum::DatumPlaneRecord> {
    exactly_one(datums.iter().filter(|datum| datum.feature_id == feature_id))
}
