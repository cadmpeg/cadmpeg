// SPDX-License-Identifier: Apache-2.0
//! Join live Body-container membership to component definitions.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::records::body_ownership::roster::{
    names_once, owner_links, roster_links, OwnerRoster, OWNER_BASE_GUID, OWNER_GUID, ROSTER_GUID,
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
    ]
    .iter()
    .any(|guid| data.type_guid.as_str().eq_ignore_ascii_case(guid))
}

/// Whether `data` registers a record between a Body container and its
/// component definition.
pub(crate) fn roster_type(data: &SegmentTypeData) -> bool {
    [OWNER_GUID, ROSTER_GUID]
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
    fusion_type(data, ROSTER_GUID, CONTAINER_BASE_GUID, 0)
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
            owner.names_untyped_owner()
                && lookup(roster.record_index).is_some_and(owner_roster)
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
/// names that component definition. Empty when a registered roster is unread.
fn owner_rosters(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    frames: &[super::meta::DesignPrimaryFrame<'_>],
) -> BTreeMap<u64, Option<OwnerRoster>> {
    let is_roster =
        |data: &SegmentTypeData| data.type_guid.as_str().eq_ignore_ascii_case(ROSTER_GUID);
    let registered = meta
        .types
        .iter()
        .filter(|data| is_roster(data))
        .map(|data| data.entities.len())
        .sum::<usize>();
    let mut rosters = Vec::new();
    let mut roster_by_component = BTreeMap::<u64, Option<u64>>::new();
    for frame in frames.iter().filter(|frame| is_roster(frame.design_type)) {
        let Some(links) = owner_roster(frame.design_type)
            .then(|| roster_links(&bytes[frame.start..frame.end]))
            .flatten()
        else {
            return BTreeMap::new();
        };
        roster_by_component
            .entry(links.component())
            .and_modify(|entry| *entry = None)
            .or_insert(Some(frame.entity_id));
        rosters.push((frame.entity_id, links));
    }
    if rosters.len() != registered {
        return BTreeMap::new();
    }
    let linked = frames
        .iter()
        .filter(|frame| component_definition(frame.design_type))
        .filter(|frame| {
            roster_by_component
                .get(&frame.entity_id)
                .copied()
                .flatten()
                .is_some_and(|roster| names_once(&bytes[frame.start..frame.end], roster))
        })
        .map(|frame| frame.entity_id)
        .collect::<BTreeSet<_>>();
    let mut owners = BTreeMap::new();
    for (roster, links) in &rosters {
        for (ordinal, owner) in links.owners().iter().enumerate() {
            let proof = linked
                .contains(&links.component())
                .then(|| links.proof(*roster, ordinal))
                .flatten();
            owners
                .entry(*owner)
                .and_modify(|entry| *entry = None)
                .or_insert(proof);
        }
    }
    owners
}

/// Give each body without a direct owner the component definition that the
/// roster of its container's owner record names. `named` holds the memberships
/// without an admitted direct owner.
fn join_rosters(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    frames: &[super::meta::DesignPrimaryFrame<'_>],
    registered: &BTreeMap<u64, Option<&SegmentTypeData>>,
    named: Vec<(u64, BodyOwnership)>,
    result: &mut BTreeMap<u64, OwnerResolution>,
) {
    let named_owners = named
        .iter()
        .filter_map(|(body, owner)| owner.owner_for(*body))
        .collect::<BTreeSet<_>>();
    if !meta
        .types
        .iter()
        .filter(|data| container_owner(data))
        .flat_map(|data| data.entities.values())
        .any(|entity| named_owners.contains(entity))
    {
        return;
    }
    let mut joined: BTreeMap<u64, Option<&SegmentTypeData>> = BTreeMap::new();
    for data in meta.types.iter().filter(|data| roster_type(data)) {
        for entity in data.entities.values() {
            joined
                .entry(*entity)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(data));
        }
    }
    let lookup = |entity| {
        registered
            .get(&entity)
            .or_else(|| joined.get(&entity))
            .copied()
            .flatten()
    };
    let rosters = owner_rosters(bytes, meta, frames);
    let links = frames
        .iter()
        .filter(|frame| rosters.contains_key(&frame.entity_id))
        .filter_map(|frame| {
            Some((
                frame.entity_id,
                owner_links(&bytes[frame.start..frame.end])?,
            ))
        })
        .collect::<BTreeMap<_, _>>();
    for (body, mut owner) in named {
        let Some(record) = owner.owner_for(body) else {
            continue;
        };
        let (Some((container, named_roster)), Some(Some(roster))) =
            (links.get(&record), rosters.get(&record))
        else {
            continue;
        };
        if *container != owner.container_record_index || *named_roster != roster.record_index {
            continue;
        }
        owner.roster = Some(roster.clone());
        if !valid_owner(&owner, body, lookup) {
            continue;
        }
        let Some(existing) = result.get_mut(&body) else {
            continue;
        };
        if existing
            .admitted()
            .is_none_or(|previous| previous.roster.is_some())
        {
            existing.merge(OwnerResolution::Admitted(owner), body);
        }
    }
}

/// Leave the roster owner of each binding unresolved whose solved body another
/// binding gives to no component definition or to a different one.
pub(crate) fn release_contested_roster_owners(
    bindings: &mut [crate::records::bodies::DesignBodyBinding],
) {
    let through_roster = |binding: &crate::records::bodies::DesignBodyBinding| {
        binding
            .component_owner
            .as_ref()
            .is_some_and(|owner| owner.roster.is_some())
    };
    if !bindings.iter().any(through_roster) {
        return;
    }
    let mut components = std::collections::HashMap::new();
    for binding in bindings.iter() {
        let Some(body) = binding.body.as_ref() else {
            continue;
        };
        let component = binding.component_owner.as_ref().and_then(|owner| {
            Some((
                crate::ids::native_stream(binding.id())?,
                owner.component_for(binding.entity_suffix)?,
            ))
        });
        components
            .entry(body)
            .and_modify(|entry| {
                if *entry != component {
                    *entry = None;
                }
            })
            .or_insert(component);
    }
    let contested = bindings
        .iter()
        .map(|binding| {
            through_roster(binding)
                && binding
                    .body
                    .as_ref()
                    .is_some_and(|body| components.get(body).copied().flatten().is_none())
        })
        .collect::<Vec<_>>();
    for (binding, contested) in bindings.iter_mut().zip(contested) {
        if contested {
            binding.component_owner = None;
            binding.component_owner_unresolved = true;
        }
    }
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
    let mut named = Vec::new();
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
            let Some(owner) = join.proof(
                frame.entity_id,
                cadmpeg_core::decode::u64_from_index(frame.start + start),
                ordinal,
            ) else {
                complete = false;
                continue;
            };
            ctx.retain_bytes(
                cadmpeg_core::decode::u64_from_index(std::mem::size_of::<OwnerResolution>()),
                "Fusion component body membership",
            )?;
            let incoming = if owner.component_for(body) == Some(join.component)
                && valid_owner(&owner, body, lookup)
            {
                OwnerResolution::Admitted(owner)
            } else {
                complete = false;
                named.push((body, owner));
                OwnerResolution::Unadmitted
            };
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
    join_rosters(bytes, meta, frames, &registered, named, &mut result);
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
