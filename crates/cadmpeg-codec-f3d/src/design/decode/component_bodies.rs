// SPDX-License-Identifier: Apache-2.0
//! Join live Body-container membership to component definitions.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::records::body_ownership::roster::{
    names_once, owner_links, roster_links, OwnerRoster, OWNER_BASE_GUID, OWNER_GUID,
    ROSTER_BASE_GUID, ROSTER_GUID,
};
use crate::records::body_ownership::{
    back_reference_proof, membership, terminal_membership_for_bodies, BodyOwnership,
    CONTAINER_BASE_GUID, CONTAINER_GUID,
};
use crate::records::entity_header::SegmentTypeData;

pub(crate) enum OwnerResolution {
    Admitted(BodyOwnership),
    Unadmitted,
    Conflicting,
}

impl OwnerResolution {
    pub(crate) fn admitted(&self) -> Option<&BodyOwnership> {
        match self {
            Self::Admitted(owner) => Some(owner),
            Self::Unadmitted | Self::Conflicting => None,
        }
    }

    fn merge(&mut self, incoming: Self, body: u64) {
        let Self::Admitted(owner) = incoming else {
            return;
        };
        match self {
            Self::Unadmitted => *self = Self::Admitted(owner),
            Self::Admitted(previous)
                if previous.component_for(body) != owner.component_for(body) =>
            {
                *self = Self::Conflicting;
            }
            Self::Admitted(_) | Self::Conflicting => {}
        }
    }
}

pub(crate) fn ownership_type(data: &SegmentTypeData) -> bool {
    [
        CONTAINER_GUID,
        crate::records::body_ownership::COMPONENT_GUID,
        crate::records::presentation::BODY_PRESENTATION_TYPE_GUID,
        OWNER_GUID,
        ROSTER_GUID,
    ]
    .iter()
    .any(|guid| data.type_guid.as_str().eq_ignore_ascii_case(guid))
}

pub(crate) fn supported_container(data: &SegmentTypeData) -> bool {
    data.module == "Body"
        && data.version == 4
        && data.type_guid.as_str().eq_ignore_ascii_case(CONTAINER_GUID)
        && data
            .base_type_guid
            .value()
            .is_some_and(|base| base.as_str().eq_ignore_ascii_case(CONTAINER_BASE_GUID))
}

fn fusion_type(data: &SegmentTypeData, guid: &str, base: &str, version: u32) -> bool {
    data.module == "Fusion"
        && data.version == version
        && data.type_guid.as_str().eq_ignore_ascii_case(guid)
        && data
            .base_type_guid
            .value()
            .is_some_and(|actual| actual.as_str().eq_ignore_ascii_case(base))
}

fn container_owner(data: &SegmentTypeData) -> bool {
    fusion_type(data, OWNER_GUID, OWNER_BASE_GUID, 1)
}

fn owner_roster(data: &SegmentTypeData) -> bool {
    fusion_type(data, ROSTER_GUID, ROSTER_BASE_GUID, 0)
}

fn component_definition(data: &SegmentTypeData) -> bool {
    data.type_guid
        .as_str()
        .eq_ignore_ascii_case(crate::records::body_ownership::COMPONENT_GUID)
}

pub(crate) fn valid_owner<'a>(
    owner: &BodyOwnership,
    body: u64,
    lookup: impl Fn(u64) -> Option<&'a SegmentTypeData>,
) -> bool {
    let Some(component) = owner.component_for(body) else {
        return false;
    };
    lookup(owner.container_record_index).is_some_and(supported_container)
        && lookup(component).is_some_and(component_definition)
        && owner.roster.as_ref().is_none_or(|roster| {
            lookup(roster.record_index).is_some_and(owner_roster)
                && roster
                    .owner()
                    .and_then(&lookup)
                    .is_some_and(container_owner)
        })
        && lookup(body).is_some_and(|data| {
            data.type_guid
                .as_str()
                .eq_ignore_ascii_case(crate::records::presentation::BODY_PRESENTATION_TYPE_GUID)
        })
}

/// The roster proof of each owner record that exactly one roster lists, where
/// the roster and its component definition name each other and no other roster
/// names that component definition.
fn owner_rosters<'a>(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    frames: &[super::meta::DesignPrimaryFrame<'_>],
    lookup: impl Fn(u64) -> Option<&'a SegmentTypeData>,
) -> Result<BTreeMap<u64, Option<OwnerRoster>>, CodecError> {
    let mut rosters = Vec::new();
    let mut roster_by_component = BTreeMap::<u64, Option<u64>>::new();
    for frame in frames
        .iter()
        .filter(|frame| owner_roster(frame.design_type))
    {
        let Some(links) = roster_links(&bytes[frame.start..frame.end]) else {
            continue;
        };
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(std::mem::size_of_val(links.owners())),
            "Fusion Body-container owner roster",
        )?;
        roster_by_component
            .entry(links.component())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(frame.entity_id));
        rosters.push((frame.entity_id, links));
    }
    let mut linked = BTreeMap::<u64, bool>::new();
    for frame in frames
        .iter()
        .filter(|frame| component_definition(frame.design_type))
    {
        let Some(Some(roster)) = roster_by_component.get(&frame.entity_id) else {
            continue;
        };
        let named = names_once(&bytes[frame.start..frame.end], *roster);
        linked
            .entry(frame.entity_id)
            .and_modify(|entry| *entry = false)
            .or_insert(named);
    }
    let mut owners = BTreeMap::new();
    for (roster, links) in &rosters {
        let admitted = linked.get(&links.component()) == Some(&true)
            && lookup(*roster).is_some_and(owner_roster);
        for (ordinal, owner) in links.owners().iter().enumerate() {
            ctx.retain_bytes(
                cadmpeg_core::decode::u64_from_index(
                    std::mem::size_of::<(u64, Option<OwnerRoster>)>(),
                ),
                "Fusion Body-container owner roster",
            )?;
            let proof = admitted.then(|| links.proof(*roster, ordinal)).flatten();
            owners
                .entry(*owner)
                .and_modify(|entry| *entry = None)
                .or_insert(proof);
        }
    }
    Ok(owners)
}

/// Body-container memberships of one Design stream.
pub(crate) struct BodyMemberships {
    /// Owner resolution of each Body entity listed in a container's forward
    /// membership run.
    pub(crate) owners: BTreeMap<u64, OwnerResolution>,
    /// Owner resolution of each Body presentation whose terminal container
    /// reference points to an admitted Body container owned by a component.
    /// Kept separate from `owners` so forward-list absence continues to gate
    /// `history_only` detection.
    pub(crate) back_owners: BTreeMap<u64, OwnerResolution>,
    /// Whether the stream registers a Body container and every registered
    /// container has a primary frame with an admitted membership, so an entity
    /// absent from `owners` is absent from every list.
    pub(crate) complete: bool,
}

/// Resolve proven Body-container component record indices for `history_only`
/// body bindings via their `BodyPresentation` terminal back-references.
pub(crate) fn history_back_reference_owners(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
    bindings: &[crate::records::bodies::DesignBodyBinding],
) -> Result<BTreeMap<(String, u64), u64>, CodecError> {
    let mut needed: BTreeMap<String, std::collections::BTreeSet<u64>> = BTreeMap::new();
    for binding in bindings.iter().filter(|binding| binding.history_only) {
        if let Some(stream) = crate::ids::native_stream(binding.id()) {
            needed
                .entry(stream.to_owned())
                .or_default()
                .insert(binding.entity_suffix);
        }
    }
    let mut out = BTreeMap::new();
    if needed.is_empty() {
        return Ok(out);
    }
    for entry in scan.entries.iter().filter(|entry| {
        scan.is_design_stream(entry, cadmpeg_core::container::ContainerRole::Bulkstream)
    }) {
        let stream = crate::ids::native_scope(&entry.name);
        let Some(entities) = needed.get(&stream) else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let Some(metadata) =
            crate::design::decode::meta::metadata_for_bulk_stream(scan, &entry.name)?
        else {
            continue;
        };
        let memberships = owners_from_scan(ctx, scan, &entry.name, bytes, &metadata)?;
        for entity in entities {
            let Some(resolution) = memberships.back_owners.get(entity) else {
                continue;
            };
            let Some(component) = resolution
                .admitted()
                .and_then(|owner| owner.component_for(*entity))
            else {
                continue;
            };
            out.insert((stream.clone(), *entity), component);
        }
    }
    Ok(out)
}

pub(crate) fn owners_from_scan(
    ctx: &DecodeContext<'_>,
    scan: &crate::container::ContainerScan<'_>,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<BodyMemberships, CodecError> {
    let frames = super::meta::scan_design_primary_frames(scan, entry_name, meta)?;
    owners_with_frames(ctx, bytes, meta, &frames)
}

fn owners_with_frames(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    frames: &[super::meta::DesignPrimaryFrame<'_>],
) -> Result<BodyMemberships, CodecError> {
    let mut result: BTreeMap<u64, OwnerResolution> = BTreeMap::new();
    let registered_containers = meta
        .types
        .iter()
        .filter(|data| data.type_guid.as_str().eq_ignore_ascii_case(CONTAINER_GUID))
        .map(|data| data.entities.len())
        .sum::<usize>();
    let mut admitted_containers = 0_usize;
    let mut complete = true;
    let mut registered: BTreeMap<u64, Option<&SegmentTypeData>> = BTreeMap::new();
    for data in meta.types.iter().filter(|data| ownership_type(data)) {
        for entity in data.entities.values() {
            if !registered.contains_key(entity) {
                ctx.retain_bytes(
                    cadmpeg_core::decode::u64_from_index(std::mem::size_of::<(
                        u64,
                        Option<&SegmentTypeData>,
                    )>()),
                    "Fusion component ownership type index",
                )?;
            }
            registered
                .entry(*entity)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(data));
        }
    }
    let lookup = |entity| registered.get(&entity).copied().flatten();
    let rosters = owner_rosters(ctx, bytes, frames, lookup)?;
    let mut owner_frames: BTreeMap<u64, Option<(u64, u64)>> = BTreeMap::new();
    for frame in frames
        .iter()
        .filter(|frame| rosters.contains_key(&frame.entity_id))
    {
        let links = container_owner(frame.design_type)
            .then(|| owner_links(&bytes[frame.start..frame.end]))
            .flatten();
        owner_frames
            .entry(frame.entity_id)
            .and_modify(|entry| *entry = None)
            .or_insert(links);
    }
    let roster_of = |container: u64, owner: u64| {
        let (named_container, named_roster) = owner_frames.get(&owner).copied().flatten()?;
        let roster = rosters.get(&owner)?.as_ref()?;
        (named_container == container && named_roster == roster.record_index)
            .then(|| roster.clone())
    };
    let mut container_frames: BTreeMap<u64, Option<&[u8]>> = BTreeMap::new();
    for frame in frames {
        if !supported_container(frame.design_type) {
            continue;
        }
        let record = &bytes[frame.start..frame.end];
        container_frames
            .entry(frame.entity_id)
            .and_modify(|entry| *entry = None)
            .or_insert(Some(record));
        let Some(start) = terminal_membership_for_bodies(record, |body| {
            lookup(body).is_some_and(|data| {
                data.type_guid
                    .as_str()
                    .eq_ignore_ascii_case(crate::records::presentation::BODY_PRESENTATION_TYPE_GUID)
            })
        }) else {
            complete = false;
            continue;
        };
        let tail = &record[start..];
        let Some(join) = membership(tail) else {
            complete = false;
            continue;
        };
        admitted_containers += 1;
        for (ordinal, body) in join.bodies().enumerate() {
            let Some(mut owner) = join.proof(
                frame.entity_id,
                cadmpeg_core::decode::u64_from_index(frame.start + start),
                ordinal,
            ) else {
                complete = false;
                continue;
            };
            let direct = owner.component_for(body) == Some(join.component)
                && valid_owner(&owner, body, lookup);
            if !direct {
                complete = false;
                owner.roster = roster_of(frame.entity_id, join.component);
            }
            let incoming = if direct || owner.roster.is_some() && valid_owner(&owner, body, lookup)
            {
                OwnerResolution::Admitted(owner)
            } else {
                OwnerResolution::Unadmitted
            };
            ctx.retain_bytes(
                cadmpeg_core::decode::u64_from_index(std::mem::size_of::<OwnerResolution>()),
                "Fusion component body membership",
            )?;
            match result.entry(body) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(incoming);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().merge(incoming, body);
                }
            }
        }
    }
    let container_lookup = |entity| container_frames.get(&entity).copied().flatten();
    let mut back_owners: BTreeMap<u64, OwnerResolution> = BTreeMap::new();
    for frame in frames {
        if !frame
            .design_type
            .type_guid
            .as_str()
            .eq_ignore_ascii_case(crate::records::presentation::BODY_PRESENTATION_TYPE_GUID)
        {
            continue;
        }
        let body = frame.entity_id;
        let record = &bytes[frame.start..frame.end];
        let Some(owner) = back_reference_proof(record, frame.start, container_lookup) else {
            continue;
        };
        if !valid_owner(&owner, body, lookup) {
            continue;
        }
        let incoming = OwnerResolution::Admitted(owner);
        if let Some(existing) = result.get_mut(&body) {
            if let (Some(fwd), Some(back)) = (existing.admitted(), incoming.admitted()) {
                if fwd.component_for(body) != back.component_for(body) {
                    *existing = OwnerResolution::Conflicting;
                }
            }
            continue;
        }
        ctx.retain_bytes(
            cadmpeg_core::decode::u64_from_index(std::mem::size_of::<OwnerResolution>()),
            "Fusion component body back-reference",
        )?;
        match back_owners.entry(body) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(incoming);
            }
            std::collections::btree_map::Entry::Occupied(mut entry) => {
                entry.get_mut().merge(incoming, body);
            }
        }
    }
    Ok(BodyMemberships {
        owners: result,
        back_owners,
        complete: complete
            && admitted_containers != 0
            && admitted_containers == registered_containers,
    })
}

#[cfg(test)]
mod tests;
