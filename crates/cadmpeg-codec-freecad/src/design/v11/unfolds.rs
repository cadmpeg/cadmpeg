// SPDX-License-Identifier: Apache-2.0
//! The unfolds that no object stores: one after each wall whose object stores
//! its unfolded shape.
//!
//! The wall keeps the feature of its object. The unfold has the shape that the
//! object stores, so each other record that names the object names the unfold.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::evaluation::CurrentState;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::rename::RenameIdentities;

use super::sketches::Projected;

pub(crate) fn derived(features: &[Feature]) -> HashMap<&str, &FeatureId> {
    features
        .iter()
        .filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::SheetMetal(sheet)
                    if matches!(sheet.kind, SheetMetalKind::Unfold { .. })
            )
        })
        .filter_map(|feature| Some((feature.native_ref.as_ref()?.as_str(), &feature.id)))
        .collect()
}

pub(super) fn after(wall: &Feature, operation: FeatureOperation) -> Result<Feature, CodecError> {
    Ok(Feature {
        id: FeatureId::mint(format!("{}:unfold", wall.id)).map_err(CodecError::malformed)?,
        name: None,
        definition: FeatureDefinition::new(operation),
        placement: None,
        ..wall.clone()
    })
}

pub(super) fn insert(
    unfolds: BTreeMap<FeatureId, Feature>,
    features: &mut Vec<Feature>,
    sketches: &mut Projected,
    containers: &mut [Container],
    current: &mut [CurrentState],
) -> Result<(), CodecError> {
    if unfolds.is_empty() {
        return Ok(());
    }
    for container in containers {
        let Container::Ordered { members, .. } = container else {
            continue;
        };
        *members = std::mem::take(members)
            .into_iter()
            .flat_map(|member| {
                let unfold = match &member {
                    Member::Feature(feature) => unfolds
                        .get(feature)
                        .map(|unfold| Member::Feature(unfold.id.clone())),
                    Member::Container(_) => None,
                };
                std::iter::once(member).chain(unfold)
            })
            .collect();
    }
    for state in current {
        if let Position::After(Member::Feature(feature)) = &mut state.at {
            if let Some(unfold) = unfolds.get(feature) {
                *feature = unfold.id.clone();
            }
        }
    }
    let names = unfolds
        .iter()
        .map(|(wall, unfold)| (wall.to_string(), unfold.id.to_string()))
        .collect::<HashMap<_, _>>();
    features.extend(unfolds.into_values());
    for feature in features.iter_mut() {
        let own = feature.id.to_string();
        feature
            .rename_identities(&|id| names.get(id).filter(|_| own != id).cloned())
            .map_err(CodecError::malformed)?;
    }
    let unfolded = |id: &str| names.get(id).cloned();
    for sketch in &mut sketches.sketches {
        sketch
            .rename_identities(&unfolded)
            .map_err(CodecError::malformed)?;
    }
    for entity in &mut sketches.entities {
        entity
            .rename_identities(&unfolded)
            .map_err(CodecError::malformed)?;
    }
    for constraint in &mut sketches.constraints {
        constraint
            .rename_identities(&unfolded)
            .map_err(CodecError::malformed)?;
    }
    features.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::ids::Identity;

    use super::super::sketches::Projected;
    use super::{after, insert};

    #[test]
    fn insert_renames_a_reference_and_keeps_a_name_equal_to_the_wall_id() {
        let wall_id = FeatureId::mint("fcstd:design:feature#Wall").unwrap();
        let other_id = FeatureId::mint("fcstd:design:feature#Other").unwrap();
        let op = || FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("fcstd:test"),
            marker: None,
            geometry: None,
            native_options: BTreeMap::default(),
            source_settings: BTreeMap::default(),
        };
        let wall = Feature::new(wall_id.clone(), FeatureDefinition::new(op()));
        let mut other = Feature::new(other_id.clone(), FeatureDefinition::new(op()));
        other.name = Some(wall_id.to_string());
        other.native_ref = Some(Identity::new(wall_id.as_str()).unwrap());
        let unfold = after(&wall, op()).unwrap();
        let unfold_id = unfold.id.clone();
        let mut features = vec![wall, other];
        let mut sketches = Projected::default();
        insert(
            BTreeMap::from([(wall_id.clone(), unfold)]),
            &mut features,
            &mut sketches,
            &mut [],
            &mut [],
        )
        .unwrap();
        let found = features.iter().find(|f| f.id == other_id).unwrap();
        assert_eq!(found.name.as_deref(), Some(wall_id.as_str()));
        assert_eq!(
            found.native_ref.as_ref().unwrap().as_str(),
            unfold_id.as_str()
        );
    }
}
