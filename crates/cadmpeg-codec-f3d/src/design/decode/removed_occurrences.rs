// SPDX-License-Identifier: Apache-2.0
//! Component occurrences that a Remove takes out of the product.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::loss::LossNote;

use super::hidden_occurrences::{occurrences_of_paths, stream_roots, CarrierPath};
use super::new_component::{
    supported, GROUP_BASE as TIMELINE_ITEM_BASE, STEP_BASE as RELATION_BASE,
};
use super::scopes::parameter_scope::item_tail_flags;
use crate::bytes::{
    is_guid_hyphenated, lp_utf16_bounded, lp_utf16_bounded_view_no_control, take_reference,
    TYPED_LOCAL_REFERENCE_LEN,
};
use crate::container::ContainerScan;
use crate::layout::remove_instance_prefix as prefix;
use crate::loss::F3dLossCode;
use crate::metastream::{
    indexed_header_selects, primary_record_frames, MetaStream, MODERN_SERIALIZER_MAGIC,
};
use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, DERIVED_INSTANCE_RELATION_TYPE_GUID, OCCURRENCE_PLACEMENT_TYPE_GUID,
};
use crate::records::feature::occurrence_transfer::{DesignOccurrenceTransferSource, OWNER_TYPE};
use crate::records::feature::scope::{DesignParameterScope, DesignScopeTailFlags};
use crate::records::xref::XrefReference;

/// Registered type of a `RemoveInstance` record.
const REMOVE_INSTANCE_TYPE_GUID: &str = "D3DC9613-9714-4DBE-99C4-0A76DB3327F1";
const REMOVE_INSTANCE_VERSIONS: [u32; 2] = [2, 3];
/// Occurrence key of a Remove that is no part of a `CutPaste`.
const NULL_KEY: &str = "00000000-0000-0000-0000-000000000000";
/// Zero bytes between the occurrence key and the history state.
const KEY_ZEROS: usize = prefix::HISTORY_STATE - prefix::ZERO_RUN_7;
/// The placement carrier of an occurrence that an applied Remove takes out.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RemovedOccurrence {
    /// Native scope of the Design stream.
    stream: String,
    /// Record index of the placement carrier.
    target: u32,
    /// The stream can store an occurrence path in the operation table of the
    /// carrier, so the Remove can act on one placement of the container.
    path_unread: bool,
}

/// The standalone Removes of a design.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Removals {
    /// The occurrences that the applied Removes take out.
    applied: BTreeSet<RemovedOccurrence>,
    /// `RemoveInstance` records without the specified form, and those with a
    /// nonnull key that belong to no `CutPaste`.
    unread: usize,
    /// The assumptions under which an item tail is read.
    notes: Vec<LossNote>,
    /// The design stores a configuration table.
    configured: bool,
}

/// Read each standalone Remove of the Design streams.
pub(crate) fn decode_removals(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    scopes: &[DesignParameterScope],
) -> Result<Removals, CodecError> {
    let mut out = Removals {
        configured: scan
            .entries
            .iter()
            .any(|entry| scan.is_design_asset_entry(entry, ContainerRole::DesignConfig)),
        ..Removals::default()
    };
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = super::meta::metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let meta_name = super::components::meta_stream_name(&entry.name);
        let magic = crate::metastream::serializer_magic(scan.entry_bytes(&meta_name)?, &meta_name)?;
        let scope = crate::ids::native_scope(&entry.name);
        let stream = StreamRemovals {
            ctx,
            bytes: scan.entry_bytes(&entry.name)?,
            meta: &meta,
            scope: &scope,
            cuts: CutRemovals::of(scopes, &scope),
            path_unread: magic != MODERN_SERIALIZER_MAGIC,
        };
        stream.read(&mut out)?;
    }
    Ok(out)
}

/// The `RemoveInstance` records of a stream that a `CutPaste` states.
#[derive(Default)]
struct CutRemovals {
    named: BTreeSet<u64>,
    /// A `CutPaste` of the stream does not state its removal.
    partial: bool,
}

impl CutRemovals {
    fn of(scopes: &[DesignParameterScope], stream: &str) -> Self {
        let mut out = Self::default();
        for scope in scopes.iter().filter(|scope| {
            scope.kind_name() == "CutPaste" && crate::ids::native_stream(&scope.id) == Some(stream)
        }) {
            match scope.occurrence_transfer.as_ref().map(|cut| &cut.source) {
                Some(DesignOccurrenceTransferSource::Cut {
                    removal_record_index,
                    ..
                }) => {
                    out.named.insert(u64::from(*removal_record_index));
                }
                _ => out.partial = true,
            }
        }
        out
    }
}

/// One Design stream whose standalone Removes are read.
struct StreamRemovals<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    bytes: &'a [u8],
    meta: &'a MetaStream,
    scope: &'a str,
    cuts: CutRemovals,
    path_unread: bool,
}

/// A record that one type-table row registers and its indexed header selects.
struct RegisteredRecord<'a> {
    /// The class members, without the paired header.
    members: &'a [u8],
    /// The owner collection that the paired header names.
    owner: u64,
}

impl StreamRemovals<'_, '_> {
    fn read(&self, out: &mut Removals) -> Result<(), CodecError> {
        let removals = self
            .meta
            .types
            .iter()
            .filter(|row| {
                row.type_guid
                    .as_str()
                    .eq_ignore_ascii_case(REMOVE_INSTANCE_TYPE_GUID)
            })
            .flat_map(|row| row.entities.values().copied())
            .collect::<BTreeSet<_>>();
        if removals.is_empty() {
            return Ok(());
        }
        let records = self.records()?;
        for entity in removals.difference(&self.cuts.named).copied() {
            let removal = records
                .get(&entity)
                .and_then(|record| Some((read_removal(record.members)?, record.owner)));
            let Some((removal, owner)) = removal else {
                out.unread += 1;
                continue;
            };
            let (state, target) = match removal {
                Removal::Moved => {
                    out.unread += usize::from(!self.cuts.partial);
                    continue;
                }
                Removal::Inactive(state) => (state, None),
                Removal::Applied { relation, state } => {
                    let Some(target) = self.carrier(&records, relation, owner)? else {
                        out.unread += 1;
                        continue;
                    };
                    (state, Some(target))
                }
            };
            out.notes.extend(
                state.assumption_notes(&format!("Remove record {entity} of {}", self.scope)),
            );
            let Some(target) = target else {
                continue;
            };
            out.applied.insert(RemovedOccurrence {
                stream: self.scope.to_owned(),
                target,
                path_unread: self.path_unread,
            });
        }
        Ok(())
    }

    /// The Remove and relation records of the stream by entity id. A record
    /// that two rows register, whose header selects another row, or whose
    /// paired header names no owner collection, is absent.
    fn records(&self) -> Result<HashMap<u64, RegisteredRecord<'_>>, CodecError> {
        let mut row_of = HashMap::new();
        for (ordinal, row) in self.meta.types.iter().enumerate() {
            for &entity in row.entities.values() {
                row_of
                    .entry(entity)
                    .and_modify(|row| *row = None)
                    .or_insert(Some(ordinal));
            }
        }
        let mut out = HashMap::new();
        for frame in primary_record_frames(self.meta, self.bytes.len())? {
            let Some(ordinal) = row_of.get(&frame.entity_id).copied().flatten() else {
                continue;
            };
            let row = &self.meta.types[ordinal];
            if !REMOVE_INSTANCE_VERSIONS.into_iter().any(|version| {
                supported(row, REMOVE_INSTANCE_TYPE_GUID, TIMELINE_ITEM_BASE, version)
            }) && !supported(row, DERIVED_INSTANCE_RELATION_TYPE_GUID, RELATION_BASE, 0)
            {
                continue;
            }
            let record = self
                .bytes
                .get(frame.start..frame.member_end)
                .filter(|members| indexed_header_selects(members, ordinal, frame.entity_id))
                .and_then(|members| {
                    let owner = super::scopes::occurrence_transfer::owner(
                        self.bytes.get(..frame.end)?,
                        frame.member_end,
                        u32::try_from(frame.entity_id).ok()?,
                    )?;
                    let owner_row = row_of.get(&owner).copied().flatten()?;
                    self.meta.types[owner_row]
                        .type_guid
                        .as_str()
                        .eq_ignore_ascii_case(OWNER_TYPE)
                        .then_some(RegisteredRecord { members, owner })
                });
            if let Some(record) = record {
                out.insert(frame.entity_id, record);
            }
        }
        Ok(out)
    }

    /// The placement carrier that the relation `index` names. The relation
    /// has the owner collection `owner` of its Remove.
    fn carrier(
        &self,
        records: &HashMap<u64, RegisteredRecord<'_>>,
        index: u64,
        owner: u64,
    ) -> Result<Option<u32>, CodecError> {
        let Some(record) = records.get(&index).filter(|record| record.owner == owner) else {
            return Ok(None);
        };
        Ok(
            super::scopes::occurrence_relation(self.ctx, record.members)?
                .map(|relation| relation.carrier_reference)
                .filter(|carrier| carrier.matches_type(OCCURRENCE_PLACEMENT_TYPE_GUID))
                .and_then(|carrier| u32::try_from(carrier.target).ok()),
        )
    }
}

/// The effect of a `RemoveInstance` record on the current design state.
#[derive(Debug, PartialEq)]
enum Removal {
    /// The removal half of a `CutPaste`: its occurrence key is not null.
    Moved,
    /// A Remove that is suppressed or stands after the rollback marker.
    Inactive(DesignScopeTailFlags),
    /// A Remove of the occurrence that the relation names.
    Applied {
        relation: u64,
        state: DesignScopeTailFlags,
    },
}

/// Read a `RemoveInstance` record without its paired header. The relation
/// reference, the occurrence key, seven zero bytes, the history state, the
/// localized item kind and the item tail are contiguous and end the record.
fn read_removal(record: &[u8]) -> Option<Removal> {
    let length = 36_u32.to_le_bytes();
    let mut keys = memchr::memmem::find_iter(record, &length).filter_map(|key_at| {
        let (key, zeros_at) = lp_utf16_bounded(record, key_at, 36..=36)?;
        let history_at = zeros_at.checked_add(KEY_ZEROS)?;
        let kind_at = history_at.checked_add(prefix::KIND_LENGTH - prefix::HISTORY_STATE)?;
        if !is_guid_hyphenated(&key) || record.get(zeros_at..history_at)? != [0; KEY_ZEROS] {
            return None;
        }
        let (_, kind_end) = lp_utf16_bounded_view_no_control(record, kind_at, 1..=64)?;
        Some((key_at, key, kind_end))
    });
    let (key_at, key, kind_end) = keys.next()?;
    if keys.next().is_some() {
        return None;
    }
    if key != NULL_KEY {
        return Some(Removal::Moved);
    }
    let state = item_tail_flags(record, kind_end, record.len())?;
    if state.suppressed() || state.rolled_back {
        return Some(Removal::Inactive(state));
    }
    let ending_at_key = |width: usize| {
        let mut at = key_at.checked_sub(width)?;
        let (relation, inline) = take_reference(record, &mut at)?.into_local()?;
        (at == key_at
            && inline
                .is_none_or(|guid| guid.eq_ignore_ascii_case(DERIVED_INSTANCE_RELATION_TYPE_GUID)))
        .then_some(relation)
    };
    let relation = ending_at_key(prefix::OCCURRENCE_KEY - prefix::SOURCE_RELATION_REFERENCE)
        .or_else(|| ending_at_key(TYPED_LOCAL_REFERENCE_LEN))?;
    Some(Removal::Applied { relation, state })
}

/// Take each occurrence that an applied Remove names out of the product, and
/// return the losses of the Removes.
pub(crate) fn apply_removals(
    occurrences: &mut [Occurrence],
    parents_of: &BTreeMap<OccurrenceId, OccurrenceId>,
    carriers: &[DesignComponentOccurrence],
    references: &[XrefReference],
    removals: Removals,
    components: &BTreeMap<String, super::components::StreamComponents>,
) -> Vec<LossNote> {
    let applied = removals.applied.iter().collect::<Vec<_>>();
    let paths = applied
        .iter()
        .map(|entry| CarrierPath {
            stream: &entry.stream,
            target: entry.target,
            ancestors: &[],
        })
        .collect::<Vec<_>>();
    let mut named = occurrences_of_paths(
        occurrences,
        parents_of,
        carriers,
        references,
        &paths,
        components,
    );
    let roots = stream_roots(occurrences, components);
    named.retain(|(position, _)| !roots.contains_key(&occurrences[*position].id));
    let bound = named.iter().map(|(_, path)| *path).collect::<BTreeSet<_>>();
    let assumed = named
        .iter()
        .filter(|(position, path)| {
            applied[*path].path_unread
                && parents_of
                    .get(&occurrences[*position].id)
                    .is_some_and(|parent| !roots.contains_key(parent))
        })
        .map(|(position, _)| *position)
        .collect::<BTreeSet<_>>()
        .len();
    let removed = named
        .iter()
        .map(|(position, _)| *position)
        .collect::<BTreeSet<_>>();
    for &position in &removed {
        occurrences[position].suppressed = Some(true);
    }
    let mut losses = removals.notes;
    if !removed.is_empty() {
        let assumption = if assumed == 0 {
            String::new()
        } else {
            format!(
                " {assumed} of them stand in a component of a stream that can store an occurrence path for the Remove; the Remove is read as acting on every placement of that component (open item DR-4344)."
            )
        };
        let configured = if removals.configured {
            " The design has configurations; the state of the Remove in the active one is stated for all of them."
        } else {
            ""
        };
        losses.push(F3dLossCode::RemovedOccurrenceSuppressed.note(format!(
            "{} occurrence(s) that a Remove takes out of the design are stated as suppressed; no neutral operation states the Remove.{assumption}{configured}",
            removed.len()
        )));
    }
    let unread = removals.unread;
    let unplaced = applied.len() - bound.len();
    if unread + unplaced != 0 {
        losses.push(F3dLossCode::RemovedOccurrenceNative.note(format!(
            "{unread} Remove record(s) do not have the specified form, and {unplaced} occurrence(s) that a Remove names are not placed; the content that such a Remove takes out of the design is not stated as suppressed."
        )));
    }
    losses
}

#[cfg(test)]
mod tests;
