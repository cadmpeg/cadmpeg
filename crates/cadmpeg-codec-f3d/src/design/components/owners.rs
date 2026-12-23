// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use super::LocalComponentSources;

/// The world placement of the component `owner` through the one carrier of each
/// component above it. A loss names each choice between several carriers.
pub(crate) fn placement(
    sources: &LocalComponentSources<'_>,
    stream: &str,
    mut owner: u64,
    external_carrier: u64,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    let components = sources.components.get(stream)?;
    let root = components.roots.get(&components.root_component?)?;
    let mut visited = BTreeSet::new();
    let mut world = Transform::identity();
    let mut assumed = Vec::new();
    loop {
        if !visited.insert(owner)
            || components
                .roots
                .values()
                .filter(|definition| definition.root_entity == owner)
                .count()
                != 1
        {
            return None;
        }
        if owner == root.root_entity {
            losses.append(&mut assumed);
            return Some(world);
        }
        let carriers = sources.occurrences.iter().filter(|carrier| {
            crate::ids::native_stream(&carrier.id) == Some(stream)
                && components
                    .roots
                    .get(&carrier.component_record_index)
                    .is_some_and(|definition| definition.root_entity == owner)
        });
        let choice = crate::records::feature::assembly_features::unique_carrier(carriers)?;
        let carrier = choice.carrier;
        if sources
            .occurrences
            .iter()
            .filter(|other| {
                crate::ids::native_stream(&other.id) == Some(stream)
                    && other
                        .occurrence_guid
                        .as_str()
                        .eq_ignore_ascii_case(carrier.occurrence_guid.as_str())
            })
            .count()
            != 1
        {
            return None;
        }
        let local = super::neutral_transform(
            carrier
                .transform()
                .map_or(super::IDENTITY, |frame| frame.value.into()),
        )
        .ok()?;
        world = local.compose(world).ok()?;
        assumed.extend(choice.loss(&format!(
            "the owner of external occurrence carrier {external_carrier}"
        )));
        owner = carrier.owner_entity;
    }
}
