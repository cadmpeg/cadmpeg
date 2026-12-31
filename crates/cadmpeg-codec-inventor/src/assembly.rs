// SPDX-License-Identifier: Apache-2.0
//! Typed assembly occurrence and placement records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::unique_index;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{Identity, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{dropped_with, GivenUpRecord};
use cadmpeg_ir::ExternalDocument;

use crate::compact_matrix::CompactMatrix;
use crate::native::ufrx::{ExternalReferenceRecord, UfrxOccurrenceRecord};
use crate::native::{
    AssemblyGroundingRecord, AssemblyOccurrence, AssemblyOccurrenceRecord, AssemblyPlacementRecord,
    ComponentInstanceRecord, DatabaseReferenceRecord, DesignViewRepresentationRecord,
    DesignViewVisibilityOffRecord,
};
use crate::reader::Cursor;
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::records::RseRecordTable;
use crate::rse::{RecordReferenceTargets, RseInventory, SegmentDescriptor, SegmentKind};
use crate::unresolved::count_unresolved;

const SUPPRESSED_OCCURRENCE_FLAG: u32 = 0x0000_0100;

/// The design records that an assembly stores in its `AmDc` segment.
#[derive(Debug, Default)]
pub(crate) struct AssemblyDesignRecords {
    pub(crate) labels: Vec<crate::label::PmDcFeatureLabel>,
    pub(crate) work_planes: Vec<crate::feature::PmDcWorkPlane>,
    pub(crate) work_axes: Vec<crate::feature::PmDcFeatureProperty>,
    pub(crate) work_points: Vec<crate::feature::PmDcFeatureProperty>,
    pub(crate) roots: Vec<crate::record_identity::RecordIdentity>,
    pub(crate) end_markers: Vec<crate::record_identity::RecordIdentity>,
    pub(crate) tables: Vec<crate::design::scope::PmDcParameterTable>,
    pub(crate) face_placements: Vec<crate::sketch::FacePlacement>,
    pub(crate) feature_items: Vec<crate::record_identity::Located<features::FeatureItemPayload>>,
    pub(crate) feature_item_records: usize,
}

pub(crate) const OCCURRENCE_TYPE: [u8; 16] = crate::pmdc::inventor_id(0x9087_4d60);
pub(crate) const PLACEMENT_TYPE_CA: [u8; 16] = [
    0xa2, 0x63, 0x71, 0xca, 0xd0, 0x11, 0xb2, 0xd3, 0x00, 0x08, 0xbf, 0xbb, 0x21, 0xed, 0xdc, 0x09,
];
const PLACEMENT_TYPE_B9: [u8; 16] = [
    0x07, 0xd0, 0xd0, 0xb9, 0xd4, 0x11, 0x2d, 0x5f, 0x60, 0x00, 0xf8, 0x83, 0x0e, 0x73, 0xfc, 0xb0,
];
const OCCURRENCE_PATH_TYPE: [u8; 16] = [
    0x55, 0x3a, 0x6b, 0x21, 0xd3, 0x11, 0x23, 0x65, 0x60, 0x00, 0xf5, 0x87, 0x34, 0x6b, 0xfb, 0xb0,
];
const DESIGN_VIEW_REPRESENTATION_TYPE: [u8; 16] = [
    0x41, 0xa2, 0xc2, 0x9d, 0xd2, 0x11, 0xcc, 0x99, 0xa0, 0x00, 0x2a, 0xa9, 0x76, 0xd4, 0x56, 0xc9,
];
const VISIBILITY_OFF_TYPE: [u8; 16] = [
    0x21, 0x23, 0xc2, 0x71, 0xd2, 0x11, 0x87, 0xa9, 0xa0, 0x00, 0x2e, 0xa9, 0x76, 0xd4, 0x56, 0xc9,
];
pub(crate) const OCCURRENCE_GROUNDING_TYPE: [u8; 16] = crate::pmdc::inventor_id(0x9087_4d61);
pub(crate) const COMPONENT_INSTANCE_TYPE: [u8; 16] = [
    0xbc, 0x92, 0x27, 0x23, 0xb0, 0x44, 0x80, 0xc8, 0x2c, 0x6d, 0x52, 0x8f, 0xa1, 0x17, 0xde, 0x79,
];
const COMPONENT_REFERENCE_TYPE: [u8; 16] = [
    0xb7, 0x12, 0x78, 0x3b, 0x6e, 0x48, 0x9f, 0x62, 0x1f, 0x97, 0x88, 0x92, 0x91, 0xc2, 0x22, 0x43,
];
const COMPONENT_INSTANCE_STATE_LEN: usize = 101;
const GROUNDED_FLAGS_BIT: u32 = 0x0200_0000;
const IDENTITY_MODE_LABEL: u16 = 0x0200;
const IDENTITY_MODE_REFERENCE: u16 = 0x0202;
const LAST_COMPONENT_INSTANCE_MAJOR: u8 = 10;
const FIRST_MAJOR_WITHOUT_VERSION_WORDS: u8 = 15;

/// Whether assembly records of a segment major version store u32 version words.
///
/// Version 0 is a segment without a registry join; it uses the current grammar.
const fn stores_version_words(version: u8) -> bool {
    version != 0 && version < FIRST_MAJOR_WITHOUT_VERSION_WORDS
}

/// Whether a segment of this major version stores component instances in its
/// `AmRx` segment and placements without a graphics label.
///
/// Version 0 is a segment without a registry join; it uses the current grammar.
pub(crate) const fn stores_component_instances(version: u8) -> bool {
    version != 0 && version <= LAST_COMPONENT_INSTANCE_MAJOR
}

pub(crate) mod changed_solids;
pub(crate) mod constraints;
pub(crate) mod features;
mod native_records;
mod segment_records;
pub(crate) mod work_geometry;

#[derive(Debug)]
pub(crate) struct AssemblyInventory<'a> {
    pub(crate) occurrences: Vec<AssemblyOccurrence>,
    pub(crate) placements: Vec<AssemblyPlacement<'a>>,
    pub(crate) representations: Vec<DesignViewRepresentation<'a>>,
    pub(crate) visibility_off: Vec<DesignViewVisibilityOff<'a>>,
    pub(crate) visibility_unread: usize,
    pub(crate) groundings: Vec<OccurrenceGrounding<'a>>,
    pub(crate) instances: Vec<ComponentInstance>,
    pub(crate) issues: Vec<RecordIssue>,
    /// Whether the document has `AmDc` and `AmGraphics` segments, the records of
    /// each are framed, and every occurrence and placement record parses.
    pub(crate) every_occurrence_record_read: bool,
}

#[derive(Debug)]
pub(crate) struct ComponentInstance {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_id: u16,
    pub(crate) component_reference: u32,
    pub(crate) reference_index: Option<u32>,
    pub(crate) transform: CompactMatrix,
    pub(crate) occurrence_id: u32,
    pub(crate) occurrence_key: u32,
    pub(crate) instance_number: u32,
}

#[derive(Debug)]
pub(crate) struct AssemblyPlacement<'a> {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_id: u16,
    pub(crate) owner_reference: u32,
    pub(crate) attribute_reference: u32,
    pub(crate) state: u8,
    pub(crate) transform_prefix: bool,
    pub(crate) transform: CompactMatrix,
    pub(crate) branch: u8,
    pub(crate) graphics_state: u8,
    pub(crate) occurrence_id: u32,
    pub(crate) graphics_index: u32,
    pub(crate) object_reference: u32,
    pub(crate) suffix: View<'a>,
}

#[derive(Debug)]
pub(crate) struct DesignViewRepresentation<'a> {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) name: String,
    pub(crate) member_references: Vec<u32>,
    pub(crate) suffix: View<'a>,
}

#[derive(Debug)]
pub(crate) struct DesignViewVisibilityOff<'a> {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) occurrence_path: Vec<u32>,
    pub(crate) value: u8,
    pub(crate) path_tail: View<'a>,
    pub(crate) suffix: View<'a>,
}

#[derive(Debug)]
pub(crate) struct OccurrenceGrounding<'a> {
    pub(crate) placement_key: Option<u32>,
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) next_reference: u32,
    pub(crate) flags: u32,
    pub(crate) suffix: View<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UnresolvedCause {
    ExternalReference,
    OccurrenceRecord,
    DuplicateOccurrence,
    InvalidTransform,
    Placement,
    NoStoredPlacement,
}

impl UnresolvedCause {
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::ExternalReference => "external reference is missing or ambiguous",
            Self::OccurrenceRecord => "AmDc occurrence is missing or ambiguous",
            Self::DuplicateOccurrence => "occurrence ID is duplicated",
            Self::InvalidTransform => "placement transform is not affine after unit conversion",
            Self::Placement => "AmGraphics placement is missing or ambiguous",
            Self::NoStoredPlacement => {
                "no AmGraphics placement names the occurrence and no AmDc occurrence links it to a state"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropCause {
    ExternalReference,
    OccurrenceRecord,
    InvalidTransform,
    Placement,
    /// Every occurrence and placement record was read. None places the
    /// occurrence or links it to a state, and its external reference sets
    /// state bit `0x2000` or is the factory of a family member.
    NoStoredPlacement,
}

impl DropCause {
    pub(crate) const fn unresolved(self) -> UnresolvedCause {
        match self {
            Self::ExternalReference => UnresolvedCause::ExternalReference,
            Self::OccurrenceRecord => UnresolvedCause::OccurrenceRecord,
            Self::InvalidTransform => UnresolvedCause::InvalidTransform,
            Self::Placement => UnresolvedCause::Placement,
            Self::NoStoredPlacement => UnresolvedCause::NoStoredPlacement,
        }
    }

    pub(crate) const fn give_up_cause(self) -> cadmpeg_ir::unknown::part::Cause {
        match self {
            Self::InvalidTransform => cadmpeg_ir::unknown::part::Cause::Unreadable,
            Self::ExternalReference
            | Self::OccurrenceRecord
            | Self::Placement
            | Self::NoStoredPlacement => cadmpeg_ir::unknown::part::Cause::Undecoded,
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct OccurrenceStates<'a> {
    pub(crate) active_design_view: Option<&'a str>,
    pub(crate) representations: &'a [DesignViewRepresentationRecord],
    pub(crate) visibility_off: &'a [DesignViewVisibilityOffRecord],
    pub(crate) groundings: &'a [AssemblyGroundingRecord],
    pub(crate) record_ordinals: Option<&'a RecordReferenceTargets>,
    /// Whether every occurrence and placement record of the document was read.
    pub(crate) every_record_read: bool,
    /// Entries of the `UFRxDoc` occurrence table from the record on that ended
    /// its read.
    pub(crate) unread_entries: u64,
}

#[derive(Debug)]
pub(crate) struct AssemblyProjection {
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    pub(crate) grounded: BTreeSet<OccurrenceId>,
    pub(crate) nested_hidden: usize,
    /// Visibility records that no active representation admits or rejects.
    pub(crate) view_unmatched: usize,
    pub(crate) suppressed_flagged: usize,
    /// Component instances whose state record has no placement to join.
    pub(crate) state_unlinked: usize,
    pub(crate) unblocked: usize,
    /// The occurrences that have an `AmDc` occurrence and name no reference.
    pub(crate) unreferenced: usize,
    /// The records that stand for a document and have an `AmDc` occurrence.
    pub(crate) kind_conflicts: usize,
    pub(crate) unresolved_placements: BTreeMap<UnresolvedCause, NonZeroUsize>,
    pub(crate) unbuilt_placements: Vec<(String, DropCause)>,
}

enum Placed {
    At(Transform),
    Absent,
    GivenUp,
}

#[derive(Default)]
struct OccurrenceBuilder {
    definitions: BTreeMap<u32, ProductDefinition>,
    claimed: HashSet<u32>,
    occurrences: Vec<Occurrence>,
    grounded: BTreeSet<OccurrenceId>,
    unresolved: BTreeMap<UnresolvedCause, NonZeroUsize>,
    given_up: Vec<(u32, DropCause)>,
}

fn instance_id(occurrence_id: u32) -> OccurrenceId {
    OccurrenceId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
        occurrence_id,
    )
}

impl OccurrenceBuilder {
    fn give_up(&mut self, occurrence_id: u32, cause: DropCause) -> Result<(), CodecError> {
        count_unresolved(&mut self.unresolved, cause.unresolved())?;
        self.given_up.push((occurrence_id, cause));
        Ok(())
    }

    fn claim(&mut self, occurrence_id: u32) -> Result<bool, CodecError> {
        let first = self.claimed.insert(occurrence_id);
        if !first {
            count_unresolved(&mut self.unresolved, UnresolvedCause::DuplicateOccurrence)?;
        }
        Ok(first)
    }

    fn place(
        &mut self,
        occurrence_id: u32,
        placements: &HashMap<u32, Option<&AssemblyPlacementRecord>>,
        suppressed: bool,
    ) -> Result<Placed, CodecError> {
        let cause = match placements.get(&occurrence_id) {
            Some(Some(placement)) => match placement.transform.placement() {
                Some(transform) => return Ok(Placed::At(transform)),
                None => DropCause::InvalidTransform,
            },
            None if suppressed => return Ok(Placed::Absent),
            Some(None) | None => DropCause::Placement,
        };
        self.give_up(occurrence_id, cause)?;
        Ok(Placed::GivenUp)
    }

    fn occurrence(
        &mut self,
        ctx: &DecodeContext<'_>,
        occurrence_id: u32,
        reference_key: u32,
        document: impl FnOnce() -> ExternalDocument,
        transform: Option<Transform>,
    ) -> Result<Occurrence, CodecError> {
        ctx.charge_entities(1, "project Inventor occurrence")?;
        let prototype = match self.definitions.entry(reference_key) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.get().id.clone(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                ctx.charge_entities(1, "project Inventor referenced document")?;
                let definition = ProductDefinition::new(
                    ProductDefinitionId::compose(
                        &cadmpeg_ir::identity_namespace!("inventor", "assembly", "document"),
                        reference_key,
                    ),
                    Storage::External(document()),
                );
                entry.insert(definition).id.clone()
            }
        };
        Ok(Occurrence::new(
            instance_id(occurrence_id),
            prototype,
            transform,
        ))
    }

    fn finish(self) -> AssemblyProjection {
        let built = self
            .occurrences
            .iter()
            .map(|occurrence| occurrence.id.clone())
            .collect::<HashSet<_>>();
        let mut dropped = HashSet::new();
        let unbuilt_placements = self
            .given_up
            .into_iter()
            .filter_map(|(occurrence_id, cause)| {
                let id = instance_id(occurrence_id);
                (!built.contains(&id) && dropped.insert(occurrence_id))
                    .then(|| (id.as_str().to_owned(), cause))
            })
            .collect();
        AssemblyProjection {
            definitions: self.definitions.into_values().collect(),
            occurrences: self.occurrences,
            grounded: self.grounded,
            nested_hidden: 0,
            view_unmatched: 0,
            suppressed_flagged: 0,
            state_unlinked: 0,
            unblocked: 0,
            unreferenced: 0,
            kind_conflicts: 0,
            unresolved_placements: self.unresolved,
            unbuilt_placements,
        }
    }
}

pub(crate) fn project_assembly(
    ctx: &DecodeContext<'_>,
    ufrx: &crate::native::ufrx::UfrxRecord,
    component_instances: &[ComponentInstanceRecord],
    database_references: &[DatabaseReferenceRecord],
    assembly_occurrences: &[AssemblyOccurrenceRecord],
    assembly_placements: &[AssemblyPlacementRecord],
    states: OccurrenceStates<'_>,
) -> Result<AssemblyProjection, CodecError> {
    if ufrx.occurrences().is_empty() && !component_instances.is_empty() {
        project_component_instances(
            ctx,
            component_instances,
            database_references,
            assembly_placements,
            states.groundings,
        )
    } else {
        project_occurrences(
            ctx,
            ufrx.occurrences(),
            ufrx.external_references(),
            assembly_occurrences,
            assembly_placements,
            states,
        )
    }
}

pub(crate) fn project_occurrences(
    ctx: &DecodeContext<'_>,
    ufrx_occurrences: &[UfrxOccurrenceRecord],
    external_references: &[ExternalReferenceRecord],
    assembly_occurrences: &[AssemblyOccurrenceRecord],
    assembly_placements: &[AssemblyPlacementRecord],
    states: OccurrenceStates<'_>,
) -> Result<AssemblyProjection, CodecError> {
    let occurrence_records = unique_index(
        assembly_occurrences
            .iter()
            .map(|record| (record.occurrence_id, record)),
    );
    let placements = unique_index(
        assembly_placements
            .iter()
            .map(|record| (record.occurrence_id, record)),
    );
    let active_paths = active_hidden_paths(&states);
    let view_unmatched = match active_paths {
        Some(_) => 0,
        None => stored_hidden(&states).count(),
    };
    let hidden_paths = active_paths.unwrap_or_default();
    let hidden_ids: HashSet<u32> = hidden_paths
        .iter()
        .filter_map(|path| match path {
            [id] => Some(*id),
            _ => None,
        })
        .collect();
    let nested_hidden = hidden_paths.iter().filter(|path| path.len() > 1).count();
    let grounding_records = unique_index(states.groundings.iter().map(|record| {
        (
            (record.segment_token.clone(), record.record_ordinal),
            record,
        )
    }));
    let mut projection = OccurrenceBuilder::default();
    let mut suppressed_flagged: usize = 0;
    let mut unreferenced: usize = 0;
    let mut kind_conflicts: usize = 0;

    let resolve = crate::native::ufrx::occurrence_resolver(external_references);
    let members = crate::native::ufrx::FamilyMembers::of(external_references);
    for source in ufrx_occurrences {
        let recorded = occurrence_records.contains_key(&source.occurrence_id);
        kind_conflicts = kind_conflicts
            .checked_add(usize::from(recorded && source.stands_for_a_document()))
            .ok_or_else(|| {
                CodecError::malformed("Inventor assembly kind conflict count overflows")
            })?;
        if source.is_document_entry() {
            // The one record of an empty assembly is the entry of the document.
            let alone = ufrx_occurrences.len() == 1 && states.unread_entries == 0;
            let other = !source.stands_for_a_document() && !alone;
            unreferenced = unreferenced
                .checked_add(usize::from(recorded || other))
                .ok_or_else(|| {
                    CodecError::malformed("Inventor assembly unreferenced count overflows")
                })?;
            continue;
        }
        let occurrence_id = source.occurrence_id;
        let Some(reference) = resolve(source) else {
            projection.give_up(occurrence_id, DropCause::ExternalReference)?;
            continue;
        };
        let identity = occurrence_records.get(&occurrence_id);
        if states.every_record_read
            && members.allow_no_record(reference)
            && !placements.contains_key(&occurrence_id)
            && identity.is_none_or(|record| {
                record.is_some_and(|record| record.related_references.is_empty())
            })
        {
            if !source.stands_for_a_document() || recorded {
                projection.give_up(occurrence_id, DropCause::NoStoredPlacement)?;
            }
            continue;
        }
        let Some(occurrence_record) = identity.and_then(Option::as_ref) else {
            projection.give_up(occurrence_id, DropCause::OccurrenceRecord)?;
            continue;
        };
        if !projection.claim(occurrence_id)? {
            continue;
        }

        let state_records = states
            .record_ordinals
            .map(|positions| linked_state_records(occurrence_record, &grounding_records, positions))
            .unwrap_or_default();
        let suppressed = state_records
            .iter()
            .any(|record| record.flags & SUPPRESSED_OCCURRENCE_FLAG != 0);
        if suppressed {
            suppressed_flagged = suppressed_flagged.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor assembly suppressed occurrence count overflows")
            })?;
        }
        let grounded_state = state_records
            .iter()
            .any(|record| record.flags & GROUNDED_FLAGS_BIT != 0);
        let transform = match projection.place(occurrence_id, &placements, suppressed)? {
            Placed::At(transform) => Some(transform),
            Placed::Absent => None,
            Placed::GivenUp => continue,
        };

        let mut occurrence = projection.occurrence(
            ctx,
            occurrence_id,
            reference.ordinal(),
            || reference.document(),
            transform,
        )?;
        occurrence.name = source.title.clone().filter(|title| !title.is_empty());
        occurrence.suppressed = suppressed.then_some(true);
        occurrence.visible = hidden_ids.contains(&occurrence_id).then_some(false);
        occurrence.native_ref = native_record_id(source.id.clone());
        if grounded_state {
            ctx.charge_entities(1, "project Inventor occurrence grounding")?;
            projection.grounded.insert(occurrence.id.clone());
        }
        projection.occurrences.push(occurrence);
    }

    let blocked: HashSet<u32> = ufrx_occurrences
        .iter()
        .map(|occurrence| occurrence.occurrence_id)
        .collect();
    let unblocked = occurrence_records
        .keys()
        .filter(|id| !blocked.contains(*id))
        .count();
    Ok(AssemblyProjection {
        nested_hidden,
        view_unmatched,
        suppressed_flagged,
        unblocked,
        unreferenced,
        kind_conflicts,
        ..projection.finish()
    })
}

pub(crate) fn project_component_instances(
    ctx: &DecodeContext<'_>,
    instances: &[ComponentInstanceRecord],
    references: &[DatabaseReferenceRecord],
    assembly_placements: &[AssemblyPlacementRecord],
    groundings: &[AssemblyGroundingRecord],
) -> Result<AssemblyProjection, CodecError> {
    let references = unique_index(references.iter().map(|record| (record.index, record)));
    let placements = unique_index(
        assembly_placements
            .iter()
            .map(|record| (record.occurrence_id, record)),
    );
    let grounding_keys = unique_index(
        groundings
            .iter()
            .filter_map(|state| state.placement_key.map(|key| (key, state))),
    );
    let linked_flags = grounding_keys
        .into_iter()
        .filter_map(|(key, state)| {
            let digest = cadmpeg_ir::hash::digest::Sha256Digest::digest(&key.to_le_bytes());
            Some((digest, state?.flags))
        })
        .collect::<std::collections::HashMap<_, _>>();
    let placed_once = cadmpeg_core::decode::unique_keys(
        placements
            .values()
            .flatten()
            .filter_map(|placement| placement.component_digest()),
    );
    let mut suppressed_flagged: usize = 0;
    let mut state_unlinked: usize = 0;
    let mut projection = OccurrenceBuilder::default();
    for source in instances {
        let occurrence_id = source.occurrence_id;
        let Some(reference) = source
            .reference_index
            .and_then(|index| references.get(&index))
            .and_then(Option::as_ref)
        else {
            projection.give_up(occurrence_id, DropCause::ExternalReference)?;
            continue;
        };
        if !projection.claim(occurrence_id)? {
            continue;
        }
        let placement = placements.get(&occurrence_id).copied().flatten();
        let flags = placement
            .and_then(AssemblyPlacementRecord::component_digest)
            .filter(|digest| placed_once.contains(digest))
            .and_then(|digest| linked_flags.get(digest))
            .copied()
            .unwrap_or(0);
        let suppressed = flags & SUPPRESSED_OCCURRENCE_FLAG != 0;
        if suppressed {
            suppressed_flagged = suppressed_flagged.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor component suppressed occurrence count overflows")
            })?;
        }
        if placement.is_none() {
            state_unlinked = state_unlinked.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor component unlinked state count overflows")
            })?;
        }
        let Some(transform) = placement
            .and_then(|placement| placement.transform.placement())
            .or_else(|| source.transform.placement())
        else {
            projection.give_up(occurrence_id, DropCause::InvalidTransform)?;
            continue;
        };
        let mut occurrence = projection.occurrence(
            ctx,
            occurrence_id,
            reference.index,
            || ExternalDocument {
                path: cadmpeg_core::text::NonBlankString::new(reference.path.as_str()),
                ..ExternalDocument::default()
            },
            Some(transform),
        )?;
        if flags & GROUNDED_FLAGS_BIT != 0 {
            ctx.charge_entities(1, "project Inventor component grounding")?;
            projection.grounded.insert(occurrence.id.clone());
        }
        occurrence.suppressed = suppressed.then_some(true);
        occurrence.native_ref = native_record_id(source.id.clone());
        projection.occurrences.push(occurrence);
    }
    Ok(AssemblyProjection {
        suppressed_flagged,
        state_unlinked,
        ..projection.finish()
    })
}

pub(crate) fn unbuilt_losses(
    unbuilt: &[(String, DropCause)],
    rejected: &[(u32, Identity)],
) -> Result<Vec<LossNote>, CodecError> {
    let mut held = HashMap::new();
    for (occurrence_id, stub) in rejected {
        let id = instance_id(*occurrence_id);
        held.entry(id.as_str().to_owned()).or_insert(stub);
    }
    unbuilt
        .iter()
        .map(|(record, cause)| {
            let record = Identity::new(record)?;
            Ok(match held.get(record.as_str()) {
                Some(stub) if *cause == DropCause::Placement => {
                    dropped_with(record, (*stub).clone())
                }
                _ => GivenUpRecord::new(
                    record,
                    cause.give_up_cause(),
                    format_args!(
                        "an assembly occurrence placement is not transferred: {}",
                        cause.unresolved().description()
                    ),
                )
                .loss(),
            })
        })
        .collect()
}

fn stored_hidden<'a>(
    states: &OccurrenceStates<'a>,
) -> impl Iterator<Item = &'a DesignViewVisibilityOffRecord> {
    states
        .visibility_off
        .iter()
        .filter(|state| state.value == 0)
}

/// The occurrence paths that the active representation hides, or `None` when
/// the document does not name exactly one stored representation as active.
fn active_hidden_paths<'a>(states: &OccurrenceStates<'a>) -> Option<Vec<&'a [u32]>> {
    let name = states.active_design_view?;
    let positions = states.record_ordinals?;
    let mut matched = states
        .representations
        .iter()
        .filter(|representation| representation.name == name);
    let (Some(representation), None) = (matched.next(), matched.next()) else {
        return None;
    };
    let members: HashSet<(String, u32)> = representation
        .member_references
        .iter()
        .filter_map(|reference| {
            positions
                .resolve(&representation.segment_token, *reference)
                .map(|ordinal| (representation.segment_token.clone(), ordinal))
        })
        .collect();
    let paths = stored_hidden(states)
        .filter(|state| members.contains(&(state.segment_token.clone(), state.record_ordinal)))
        .map(|state| state.occurrence_path.as_slice())
        .collect();
    Some(paths)
}

fn linked_state_records<'b>(
    occurrence: &AssemblyOccurrenceRecord,
    groundings: &HashMap<(String, u32), Option<&'b AssemblyGroundingRecord>>,
    positions: &RecordReferenceTargets,
) -> Vec<&'b AssemblyGroundingRecord> {
    occurrence
        .related_references
        .iter()
        .filter_map(|reference| {
            positions
                .resolve(&occurrence.segment_token, *reference)
                .map(|ordinal| (occurrence.segment_token.clone(), ordinal))
        })
        .filter_map(|key| groundings.get(&key).and_then(Option::as_ref).copied())
        .collect()
}

/// Whether the document has segments of `kind`, and the records of each are
/// framed.
fn frames_every_segment(document: &RseInventory<'_>, kind: &SegmentKind) -> bool {
    let mut segments = document
        .segments
        .iter()
        .filter(|segment| segment.kind == *kind)
        .peekable();
    segments.peek().is_some() && segments.all(|segment| segment.record_table().is_some())
}

pub(crate) fn inventory<'a>(
    ctx: &DecodeContext<'a>,
    document: &RseInventory<'a>,
) -> Result<AssemblyInventory<'a>, CodecError> {
    let mut occurrences = Vec::new();
    let mut placements = Vec::new();
    let mut representations = Vec::new();
    let mut visibility_off = Vec::new();
    let mut visibility_unread: usize = 0;
    let mut groundings = Vec::new();
    let mut instances = Vec::new();
    let mut issues = Vec::new();
    let mut every_occurrence_record_read = frames_every_segment(document, &SegmentKind::AmDc)
        && frames_every_segment(document, &SegmentKind::AmGraphics);
    let mut paths = HashMap::new();
    let mut positions = None;
    for (segment, version, table) in document.record_tables(&[
        SegmentKind::AmDc,
        SegmentKind::AmGraphics,
        SegmentKind::DesignView,
        SegmentKind::AmRx,
    ]) {
        if segment.kind == SegmentKind::DesignView {
            paths.clear();
            let mut targets = RecordReferenceTargets::default();
            targets.add_segment(
                segment.pair.token.as_str(),
                version,
                table.records.iter().map(|record| record.ordinal),
            );
            positions = Some(targets);
            for record in &table.records {
                if record.type_id != OCCURRENCE_PATH_TYPE {
                    continue;
                }
                match parse_occurrence_path(record.payload, version) {
                    Ok(entry) => {
                        paths.insert(record.ordinal, entry);
                    }
                    Err(error) => RecordIssue::admit(
                        ctx,
                        &mut issues,
                        RecordIssueFamily::Assembly,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor assembly issue",
                        error,
                    )?,
                }
            }
        }
        if segment.kind == SegmentKind::AmRx {
            if stores_component_instances(version) {
                component_instances(ctx, segment, table, version, &mut instances, &mut issues)?;
            }
            continue;
        }
        for record in &table.records {
            let result = if segment.kind == SegmentKind::AmDc && record.type_id == OCCURRENCE_TYPE {
                parse_occurrence(ctx, record.payload, version).map(|mut occurrence| {
                    occurrence.segment_token = segment.pair.token.as_str().into();
                    occurrence.record_ordinal = record.ordinal;
                    occurrences.push(occurrence);
                })
            } else if segment.kind == SegmentKind::AmDc
                && record.type_id == OCCURRENCE_GROUNDING_TYPE
            {
                parse_grounding(record.payload, version).map(|mut grounding| {
                    grounding.segment_token = segment.pair.token.as_str().into();
                    grounding.record_ordinal = record.ordinal;
                    groundings.push(grounding);
                })
            } else if segment.kind == SegmentKind::AmGraphics
                && matches!(record.type_id, PLACEMENT_TYPE_CA | PLACEMENT_TYPE_B9)
            {
                parse_placement(ctx, record.payload, version).map(|mut placement| {
                    placement.segment_token = segment.pair.token.as_str().into();
                    placement.record_ordinal = record.ordinal;
                    placements.push(placement);
                })
            } else if segment.kind == SegmentKind::DesignView
                && record.type_id == DESIGN_VIEW_REPRESENTATION_TYPE
            {
                parse_design_view_representation(ctx, record.payload, version).map(
                    |mut representation| {
                        representation.segment_token = segment.pair.token.as_str().into();
                        representation.record_ordinal = record.ordinal;
                        representations.push(representation);
                    },
                )
            } else if segment.kind == SegmentKind::DesignView
                && record.type_id == VISIBILITY_OFF_TYPE
            {
                if stores_component_instances(version) {
                    visibility_unread = visibility_unread.checked_add(1).ok_or_else(|| {
                        CodecError::malformed(
                            "Inventor unread design-view visibility count overflows",
                        )
                    })?;
                    continue;
                }
                parse_visibility_off(
                    record.payload,
                    version,
                    &paths,
                    positions.as_ref(),
                    segment.pair.token.as_str(),
                )
                .map(|mut state| {
                    state.segment_token = segment.pair.token.as_str().into();
                    state.record_ordinal = record.ordinal;
                    visibility_off.push(state);
                })
            } else {
                continue;
            };
            if let Err(error) = result {
                every_occurrence_record_read &= match &segment.kind {
                    SegmentKind::AmDc => record.type_id != OCCURRENCE_TYPE,
                    SegmentKind::AmGraphics => false,
                    _ => true,
                };
                RecordIssue::admit(
                    ctx,
                    &mut issues,
                    RecordIssueFamily::Assembly,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor assembly issue",
                    error,
                )?;
            }
        }
    }
    Ok(AssemblyInventory {
        occurrences,
        placements,
        representations,
        visibility_off,
        visibility_unread,
        groundings,
        instances,
        issues,
        every_occurrence_record_read,
    })
}

fn component_instances(
    ctx: &DecodeContext<'_>,
    segment: &SegmentDescriptor<'_>,
    table: &RseRecordTable<'_>,
    version: u8,
    instances: &mut Vec<ComponentInstance>,
    issues: &mut Vec<RecordIssue>,
) -> Result<(), CodecError> {
    let token = segment.pair.token.as_str();
    let mut targets = RecordReferenceTargets::default();
    targets.add_segment(
        token,
        version,
        table.records.iter().map(|record| record.ordinal),
    );
    let mut reference_indexes = HashMap::new();
    let mut parsed = Vec::new();
    for record in &table.records {
        let result = if record.type_id == COMPONENT_REFERENCE_TYPE {
            parse_component_reference(record.payload, version).map(|index| {
                reference_indexes.insert(record.ordinal, index);
            })
        } else if record.type_id == COMPONENT_INSTANCE_TYPE {
            parse_component_instance(record.payload, version).map(|mut instance| {
                instance.segment_token = token.into();
                instance.record_ordinal = record.ordinal;
                parsed.push(instance);
            })
        } else {
            continue;
        };
        if let Err(error) = result {
            RecordIssue::admit(
                ctx,
                issues,
                RecordIssueFamily::Assembly,
                segment.pair.token.key(),
                record.ordinal,
                "admit Inventor assembly issue",
                error,
            )?;
        }
    }
    for mut instance in parsed {
        instance.reference_index = targets
            .resolve(token, instance.component_reference)
            .and_then(|ordinal| reference_indexes.get(&ordinal).copied());
        instances.push(instance);
    }
    Ok(())
}

fn parse_component_reference(payload: View<'_>, version: u8) -> Result<u32, CodecError> {
    let mut cursor = Cursor::scoped("Inventor", payload);
    cursor.u32("component reference header value")?;
    cursor.u16("component reference header id")?;
    cursor.version_word(
        stores_version_words(version),
        "component reference version word",
    )?;
    let index = cursor.u32("component reference index")?;
    cursor.u8("component reference state")?;
    cursor.u32("component reference value")?;
    if !cursor
        .rest("component reference suffix")?
        .window()
        .is_empty()
    {
        return Err(CodecError::Malformed(
            "Inventor component reference record has trailing bytes".into(),
        ));
    }
    Ok(index)
}

fn parse_component_instance(
    payload: View<'_>,
    version: u8,
) -> Result<ComponentInstance, CodecError> {
    let mut cursor = Cursor::scoped("Inventor", payload);
    cursor.u32("component instance header value")?;
    let header_id = cursor.u16("component instance header id")?;
    cursor.version_word(
        stores_version_words(version),
        "component instance version word",
    )?;
    let component_reference = cursor.u32("component instance component reference")?;
    cursor.u32("component instance state")?;
    let (_, transform) = cursor.prefixed_matrix()?;
    cursor.skip(
        COMPONENT_INSTANCE_STATE_LEN,
        "component instance state bytes",
    )?;
    cursor.u32("component instance value")?;
    let occurrence_id = cursor.u32("component instance occurrence id")?;
    let occurrence_key = cursor.u32("component instance occurrence key")?;
    cursor.u32("component instance state word")?;
    let instance_number = cursor.u32("component instance number")?;
    cursor.u32("component instance state word")?;
    cursor.u32("component instance state word")?;
    if !cursor
        .rest("component instance suffix")?
        .window()
        .is_empty()
    {
        return Err(CodecError::Malformed(
            "Inventor component instance record has trailing bytes".into(),
        ));
    }
    Ok(ComponentInstance {
        segment_token: String::new(),
        record_ordinal: 0,
        header_id,
        component_reference,
        reference_index: None,
        transform,
        occurrence_id,
        occurrence_key,
        instance_number,
    })
}

fn parse_occurrence<'a>(
    ctx: &DecodeContext<'a>,
    payload: View<'a>,
    version: u8,
) -> Result<AssemblyOccurrence, CodecError> {
    let words = stores_version_words(version);
    let mut cursor = Cursor::scoped("Inventor", payload);
    let header_value = cursor.u32("occurrence header value")?;
    let header_id = cursor.u16("occurrence header id")?;
    cursor.version_word(words, "occurrence header version word")?;
    let next_reference = cursor.u32("occurrence next reference")?;
    let flags = cursor.u32("occurrence flags")?;
    cursor.version_word(words, "occurrence flags version word")?;
    if version >= 28 {
        require(
            cursor.u32("occurrence flags extension")?,
            0,
            "occurrence flags extension",
        )?;
    }
    let owner_reference = cursor.u32("occurrence owner reference")?;
    let node_index = cursor.u32("occurrence node index")?;
    cursor.version_word(words, "occurrence node version word")?;
    let first_state = cursor.i32("occurrence state")?;
    cursor.version_word(words, "occurrence state version word")?;
    cursor.version_word(words, "occurrence state version word")?;
    let state = [first_state, cursor.i32("occurrence state")?];
    if !cursor.words("occurrence relation list")?.is_empty() {
        return Err(CodecError::malformed(
            "Inventor occurrence relation list has entries",
        ));
    }
    cursor.version_word(words, "occurrence ordinal-key version word")?;
    let ordinal_key = cursor.u32("occurrence ordinal key")?;
    let related_references = cursor.words("occurrence related list")?;
    let child_reference = cursor.u32("occurrence child reference")?;
    let identity_mode = cursor.u16("occurrence identity mode")?;
    let occurrence_id = cursor.u32("occurrence id")?;
    if identity_mode == IDENTITY_MODE_REFERENCE {
        let reference = cursor.u32("occurrence identity reference")?;
        if reference & 0x8000_0000 == 0 {
            return Err(CodecError::malformed(format_args!(
                "Inventor occurrence identity reference is {reference:#010x}, expected a record reference"
            )));
        }
    } else {
        require(
            u32::from(identity_mode),
            u32::from(IDENTITY_MODE_LABEL),
            "occurrence identity mode",
        )?;
        let label = cursor.utf16_max(ctx, "occurrence record label", 256)?;
        if label != "DCx" {
            return Err(CodecError::malformed(format_args!(
                "Inventor occurrence record label is {label:?}, expected \"DCx\""
            )));
        }
        require(
            u32::from(cursor.u16("occurrence trailer")?),
            1,
            "occurrence trailer",
        )?;
        cursor.version_word(words, "occurrence trailer version word")?;
    }
    if !cursor.rest("occurrence suffix")?.window().is_empty() {
        return Err(CodecError::Malformed(
            "Inventor occurrence record has trailing bytes".into(),
        ));
    }
    Ok(AssemblyOccurrence {
        segment_token: String::new(),
        record_ordinal: 0,
        header_value,
        header_id,
        next_reference,
        flags,
        owner_reference,
        node_index,
        state,
        ordinal_key,
        related_references,
        child_reference,
        occurrence_id,
    })
}

fn parse_placement<'a>(
    ctx: &DecodeContext<'a>,
    payload: View<'a>,
    version: u8,
) -> Result<AssemblyPlacement<'a>, CodecError> {
    let words = stores_version_words(version);
    let mut cursor = Cursor::scoped("Inventor", payload);
    let _header_value = cursor.u32("placement header value")?;
    let header_id = cursor.u16("placement header id")?;
    cursor.version_word(words, "placement header version word")?;
    let owner_reference = cursor.u32("placement owner reference")?;
    let attribute_reference = cursor.u32("placement attribute reference")?;
    let state = cursor.u8("placement state")?;
    cursor.version_word(words, "placement transform version word")?;
    let (transform_prefix, transform) = cursor.prefixed_matrix()?;
    if stores_component_instances(version) {
        let graphics_index = cursor.u32("placement graphics index")?;
        cursor.u32("placement graphics value")?;
        cursor.u32("placement graphics value")?;
        let object_reference = cursor.u32("placement object reference")?;
        let occurrence_id = cursor.u32("placement occurrence id")?;
        let suffix = cursor.rest("placement suffix")?;
        return Ok(AssemblyPlacement {
            segment_token: String::new(),
            record_ordinal: 0,
            header_id,
            owner_reference,
            attribute_reference,
            state,
            transform_prefix,
            transform,
            branch: 0,
            graphics_state: 0,
            occurrence_id,
            graphics_index,
            object_reference,
            suffix,
        });
    }
    let branch = cursor.u8("placement branch")?;
    let graphics_state = cursor.u8("placement graphics state")?;
    let occurrence_id = cursor.u32("placement occurrence id")?;
    let reference_form = {
        let mut peek = cursor.view;
        matches!(peek.u32_le(), Some(word) if word & 0x8000_0000 != 0)
    };
    if reference_form {
        cursor.u32("placement identity reference")?;
    } else {
        let label = cursor.utf16_max(ctx, "placement record label", 256)?;
        if label != "GRx" {
            return Err(CodecError::malformed(format_args!(
                "Inventor placement record label is {label:?}, expected \"GRx\""
            )));
        }
        require(
            u32::from(cursor.u16("placement invariant")?),
            1,
            "placement invariant",
        )?;
        if words {
            cursor.version_word(words, "placement graphics version word")?;
            let offset = u32::try_from(cursor.position()).map_err(|_| {
                CodecError::malformed("Inventor placement graphics offset is above 32 bits")
            })?;
            require(
                cursor.u32("placement graphics offset")?,
                offset,
                "placement graphics offset",
            )?;
        }
    }
    let graphics_index = cursor.u32("placement graphics index")?;
    let object_reference = cursor.u32("placement object reference")?;
    let repeated_occurrence_id = cursor.u32("placement repeated occurrence id")?;
    require(
        repeated_occurrence_id,
        occurrence_id,
        "placement repeated occurrence id",
    )?;
    let suffix = cursor.rest("placement suffix")?;
    Ok(AssemblyPlacement {
        segment_token: String::new(),
        record_ordinal: 0,
        header_id,
        owner_reference,
        attribute_reference,
        state,
        transform_prefix,
        transform,
        branch,
        graphics_state,
        occurrence_id,
        graphics_index,
        object_reference,
        suffix,
    })
}

fn require(actual: u32, expected: u32, field: &str) -> Result<(), CodecError> {
    if actual != expected {
        return Err(CodecError::malformed(format_args!(
            "Inventor {field} is {actual:#010x}, expected {expected:#010x}"
        )));
    }
    Ok(())
}

fn parse_design_view_representation<'a>(
    ctx: &DecodeContext<'_>,
    payload: View<'a>,
    version: u8,
) -> Result<DesignViewRepresentation<'a>, CodecError> {
    let mut cursor = Cursor::scoped("Inventor", payload);
    let _header_value = cursor.u32("design-view representation header value")?;
    let _kind = cursor.u16("design-view representation kind")?;
    cursor.version_word(
        stores_version_words(version),
        "design-view representation version word",
    )?;
    let name = cursor.utf16_max(ctx, "design-view representation name", 65_536)?;
    let member_references = cursor.words("design-view representation member list")?;
    let suffix = cursor.rest("design-view representation suffix")?;
    Ok(DesignViewRepresentation {
        segment_token: String::new(),
        record_ordinal: 0,
        name,
        member_references,
        suffix,
    })
}

fn parse_visibility_off<'a>(
    payload: View<'a>,
    version: u8,
    paths: &HashMap<u32, (Vec<u32>, View<'a>)>,
    positions: Option<&RecordReferenceTargets>,
    token: &str,
) -> Result<DesignViewVisibilityOff<'a>, CodecError> {
    let mut cursor = Cursor::scoped("Inventor", payload);
    let _header_value = cursor.u32("design-view visibility header value")?;
    let _kind = cursor.u16("design-view visibility kind")?;
    cursor.version_word(
        stores_version_words(version),
        "design-view visibility version word",
    )?;
    let mut marker = cursor;
    if marker.u16("design-view visibility member-list marker")? != 2 {
        let reference = cursor.u32("design-view visibility path reference")?;
        let value = u8::from(cursor.boolean("design-view visibility value")?);
        let ordinal = positions
            .and_then(|positions| positions.resolve(token, reference))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "Inventor design-view visibility path reference {reference:#010x} selects no record"
                ))
            })?;
        let (occurrence_path, path_tail) = paths.get(&ordinal).cloned().ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Inventor design-view visibility path reference {reference:#010x} selects no occurrence path"
            ))
        })?;
        let suffix = cursor.rest("design-view visibility suffix")?;
        return Ok(DesignViewVisibilityOff {
            segment_token: String::new(),
            record_ordinal: 0,
            occurrence_path,
            value,
            path_tail,
            suffix,
        });
    }
    let occurrence_path = cursor.words("design-view visibility member list")?;
    if occurrence_path.is_empty() {
        return Err(CodecError::malformed(
            "Inventor design-view visibility record names no occurrence",
        ));
    }
    let value = u8::from(cursor.boolean("design-view visibility value")?);
    let suffix = cursor.rest("design-view visibility suffix")?;
    Ok(DesignViewVisibilityOff {
        segment_token: String::new(),
        record_ordinal: 0,
        occurrence_path,
        value,
        path_tail: View::over_retained(&[]),
        suffix,
    })
}

fn parse_occurrence_path(
    payload: View<'_>,
    version: u8,
) -> Result<(Vec<u32>, View<'_>), CodecError> {
    let mut cursor = Cursor::scoped("Inventor", payload);
    cursor.u32("occurrence path header value")?;
    cursor.u16("occurrence path header id")?;
    cursor.version_word(
        stores_version_words(version),
        "occurrence path version word",
    )?;
    let keys = cursor.words("occurrence path list")?;
    if keys.is_empty() {
        return Err(CodecError::malformed(
            "Inventor occurrence path record names no occurrence",
        ));
    }
    let tail = cursor.rest("occurrence path tail")?;
    Ok((keys, tail))
}

fn parse_grounding(payload: View<'_>, version: u8) -> Result<OccurrenceGrounding<'_>, CodecError> {
    let words = stores_version_words(version);
    let mut cursor = Cursor::scoped("Inventor", payload);
    let header_value = cursor.u32("occurrence grounding header value")?;
    let header_id = cursor.u16("occurrence grounding header id")?;
    cursor.version_word(words, "occurrence grounding header version word")?;
    let next_reference = cursor.u32("occurrence grounding next reference")?;
    let flags = cursor.u32("occurrence grounding flags")?;
    cursor.version_word(words, "occurrence grounding flags version word")?;
    let suffix = cursor.rest("occurrence grounding suffix")?;
    let placement_key = if version == 10 && suffix.remaining() >= std::mem::size_of::<[u32; 2]>() {
        let mut fields = Cursor::scoped("Inventor", suffix);
        fields.u32("component state value")?;
        Some(fields.u32("component placement key")?)
    } else {
        None
    };
    Ok(OccurrenceGrounding {
        placement_key,
        segment_token: String::new(),
        record_ordinal: 0,
        header_value,
        header_id,
        next_reference,
        flags,
        suffix,
    })
}

impl Cursor<'_> {
    fn version_word(&mut self, stored: bool, field: &'static str) -> Result<(), CodecError> {
        if stored {
            self.u32(field)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::rse::{RecordReferenceTargets, SegmentKind};
    use crate::test_support::test_fixtures::assert_issue_refused_before_push;
    use crate::test_support::test_fixtures::primary_envelope_fixture;
    use crate::test_support::test_fixtures::with_first_record;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::products::{Occurrence, Storage};
    use cadmpeg_ir::ExternalDocument;

    use super::{inventory, OCCURRENCE_TYPE};
    use crate::compact_matrix::CompactMatrix;
    use crate::native::ufrx::{ExternalReferenceRecord, UfrxOccurrenceRecord};
    use crate::native::{
        AssemblyGroundingRecord, AssemblyOccurrenceRecord, AssemblyPlacementRecord,
        ComponentInstanceRecord, DatabaseReferenceRecord, DesignViewRepresentationRecord,
        DesignViewVisibilityOffRecord,
    };
    use cadmpeg_core::decode::DecodeContext;
    use cadmpeg_ir::transform::Transform;
    use std::collections::BTreeMap;
    use std::num::NonZeroUsize;

    mod visibility;

    fn prototype_document<'p>(
        projection: &'p super::AssemblyProjection,
        occurrence: &Occurrence,
    ) -> &'p ExternalDocument {
        let definition = projection
            .definitions
            .iter()
            .find(|definition| definition.id == occurrence.prototype)
            .expect("the prototype definition");
        let Storage::External(document) = &definition.storage else {
            panic!("the persisted document reference must remain external");
        };
        document
    }

    fn project_under_service(
        ufrx_occurrences: &[UfrxOccurrenceRecord],
        external_references: &[ExternalReferenceRecord],
        assembly_occurrences: &[AssemblyOccurrenceRecord],
        assembly_placements: &[AssemblyPlacementRecord],
    ) -> super::AssemblyProjection {
        project_under_service_full(
            ufrx_occurrences,
            external_references,
            assembly_occurrences,
            assembly_placements,
            super::OccurrenceStates::default(),
        )
    }

    fn project_under_service_full(
        ufrx_occurrences: &[UfrxOccurrenceRecord],
        external_references: &[ExternalReferenceRecord],
        assembly_occurrences: &[AssemblyOccurrenceRecord],
        assembly_placements: &[AssemblyPlacementRecord],
        states: super::OccurrenceStates<'_>,
    ) -> super::AssemblyProjection {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        super::project_occurrences(
            &ctx,
            ufrx_occurrences,
            external_references,
            assembly_occurrences,
            assembly_placements,
            states,
        )
        .expect("projection fits service policy")
    }

    fn project_part(
        ufrx_occurrences: &[UfrxOccurrenceRecord],
        assembly_occurrences: &[AssemblyOccurrenceRecord],
        assembly_placements: &[AssemblyPlacementRecord],
        states: super::OccurrenceStates<'_>,
    ) -> super::AssemblyProjection {
        let stored = every_record_stored();
        project_under_service_full(
            ufrx_occurrences,
            &[external_reference(4, "part.ipt", [0, 0])],
            assembly_occurrences,
            assembly_placements,
            super::OccurrenceStates {
                record_ordinals: Some(&stored),
                ..states
            },
        )
    }

    fn project_one(
        occurrence: AssemblyOccurrenceRecord,
        states: super::OccurrenceStates<'_>,
    ) -> super::AssemblyProjection {
        project_part(
            &[ufrx_occurrence(4, 7, 0)],
            &[occurrence],
            &[assembly_placement(7)],
            states,
        )
    }

    fn project_two_in_view(
        active_design_view: Option<&str>,
        representations: &[DesignViewRepresentationRecord],
        visibility_off: &[DesignViewVisibilityOffRecord],
    ) -> super::AssemblyProjection {
        project_part(
            &[ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)],
            &[assembly_occurrence(7), assembly_occurrence(8)],
            &[assembly_placement(7), assembly_placement(8)],
            super::OccurrenceStates {
                active_design_view,
                representations,
                visibility_off,
                ..Default::default()
            },
        )
    }

    #[test]
    fn an_unbuilt_occurrence_names_its_own_instance_once_and_never_a_built_one() {
        let projection = project_under_service(
            &[
                ufrx_occurrence(4, 7, 0),
                ufrx_occurrence(5, 7, 1),
                ufrx_occurrence(5, 8, 2),
                ufrx_occurrence(4, 8, 3),
            ],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7)],
            &[assembly_placement(7)],
        );
        assert_eq!(projection.occurrences.len(), 1);
        assert_eq!(
            projection.unbuilt_placements,
            [(
                "inventor:assembly:instance#8".to_owned(),
                super::DropCause::ExternalReference
            )]
        );
    }

    #[test]
    fn an_occurrence_whose_placements_were_all_given_up_goes_with_the_first() {
        let stub = |name: &str| cadmpeg_ir::ids::Identity::new(name).expect("stub id");
        let losses = super::unbuilt_losses(
            &[
                (
                    "inventor:assembly:instance#7".to_owned(),
                    super::DropCause::Placement,
                ),
                (
                    "inventor:assembly:instance#8".to_owned(),
                    super::DropCause::Placement,
                ),
                (
                    "inventor:assembly:instance#9".to_owned(),
                    super::DropCause::OccurrenceRecord,
                ),
            ],
            &[
                (7, stub("inventor:source:part#first")),
                (7, stub("inventor:source:part#second")),
                (9, stub("inventor:source:part#third")),
            ],
        )
        .expect("losses");
        let [seven, eight, nine] = losses.as_slice() else {
            panic!("one loss per occurrence: {losses:#?}");
        };
        assert_eq!(
            cadmpeg_ir::unknown::part::needs(seven)
                .map(|(record, needs)| (record.as_str(), needs.as_str())),
            Some(("inventor:assembly:instance#7", "inventor:source:part#first"))
        );
        for (loss, id) in [
            (eight, "inventor:assembly:instance#8"),
            (nine, "inventor:assembly:instance#9"),
        ] {
            assert_eq!(
                loss.code,
                cadmpeg_ir::unknown::part::record_undecoded_kind()
            );
            assert!(
                loss.message.starts_with(&format!("record {id} given up: ")),
                "{}",
                loss.message
            );
        }
    }

    #[test]
    fn occurrence_projection_refuses_entity_limit_before_creation() {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        assert!(matches!(
            super::project_occurrences(
                &ctx,
                &[ufrx_occurrence(4, 7, 0)],
                &[external_reference(4, "part.ipt", [0, 0])],
                &[assembly_occurrence(7)],
                &[assembly_placement(7)],
                super::OccurrenceStates::default(),
            ),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "project Inventor occurrence"
        ));
        assert_eq!(
            project_under_service(
                &[ufrx_occurrence(4, 7, 0)],
                &[external_reference(4, "part.ipt", [0, 0])],
                &[assembly_occurrence(7)],
                &[assembly_placement(7)],
            )
            .occurrences
            .len(),
            1
        );
    }

    struct InventoryCounts {
        issues: Vec<crate::record_issue::RecordIssue>,
    }

    fn inventory_with_record(
        kind: SegmentKind,
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
    ) -> Result<InventoryCounts, CodecError> {
        with_first_record(
            &primary_envelope_fixture(),
            type_id,
            payload,
            policy,
            |segment| segment.kind = kind,
            |ctx, rse| {
                let result = inventory(ctx, rse)?;
                Ok(InventoryCounts {
                    issues: result.issues,
                })
            },
        )
    }

    #[test]
    fn assembly_parse_issue_refuses_entity_limit_before_push() {
        assert_issue_refused_before_push("admit Inventor assembly issue", |policy| {
            inventory_with_record(SegmentKind::AmDc, OCCURRENCE_TYPE, &[], policy)
                .map(|found| found.issues.len())
        });
    }

    #[test]
    fn a_record_that_stands_for_a_document_is_no_component() {
        // A record of the assembly makes it an occurrence like another, and
        // disagrees with its kind.
        for (records, placed, components, given_up) in [
            (vec![], vec![], 0, 0),
            (vec![assembly_occurrence(8)], vec![], 0, 1),
            (
                vec![assembly_occurrence(8)],
                vec![assembly_placement(8)],
                1,
                0,
            ),
        ] {
            let mut factory = ufrx_occurrence(5, 8, 1);
            factory.set_document("bracket-02");
            let projection = project_under_service_full(
                &[factory],
                &[external_reference(5, "factory.iam", [0x2000, 0])],
                &records,
                &placed,
                super::OccurrenceStates {
                    every_record_read: true,
                    ..Default::default()
                },
            );
            assert_eq!(projection.kind_conflicts, records.len());
            assert_eq!(projection.occurrences.len(), components);
            assert_eq!(projection.unbuilt_placements.len(), given_up);
        }
    }

    #[test]
    fn an_occurrence_without_a_reference_is_counted_beside_others_or_with_a_record() {
        // Whether the table has another occurrence, the entries that were not
        // read, whether the record is that of the document, and whether it has an
        // occurrence record.
        for (others, unread_entries, document, recorded, expected) in [
            (false, 0, false, false, 0),
            (false, 0, false, true, 1),
            (false, 7, false, false, 1),
            (false, 7, true, false, 0),
            (true, 0, false, false, 1),
            (true, 0, false, true, 1),
            (true, 0, true, false, 0),
            (true, 0, true, true, 1),
        ] {
            let mut unreferenced = ufrx_occurrence(0, 8, 0);
            unreferenced.prototype_document_id = None;
            if document {
                unreferenced.set_document("");
            }
            let mut table = vec![unreferenced];
            table.extend(others.then(|| ufrx_occurrence(4, 9, 1)));
            let ids = table.iter().map(|occurrence| occurrence.occurrence_id);
            let records = ids
                .filter(|id| *id == 9 || recorded)
                .map(assembly_occurrence)
                .collect::<Vec<_>>();
            let projection = project_under_service_full(
                &table,
                &[external_reference(4, "part.ipt", [0, 0])],
                &records,
                &[assembly_placement(8), assembly_placement(9)],
                super::OccurrenceStates {
                    unread_entries,
                    ..Default::default()
                },
            );
            assert_eq!(projection.unreferenced, expected);
            assert_eq!(projection.occurrences.len(), usize::from(others));
        }
    }

    #[test]
    fn an_occurrence_that_no_record_places_or_states_is_told_apart() {
        use super::DropCause;
        let plain = assembly_occurrence(8);
        let mut stated = assembly_occurrence(8);
        stated.related_references = vec![0x8000_0009];
        for (records, state, every_record_read, expected) in [
            (vec![], 0x2000, true, DropCause::NoStoredPlacement),
            (
                vec![plain.clone()],
                0x2000,
                true,
                DropCause::NoStoredPlacement,
            ),
            // The reference state, a record that did not parse, a linked state
            // and an ambiguous record each keep the cause of the record.
            (vec![], 0, true, DropCause::OccurrenceRecord),
            (vec![plain.clone()], 0, true, DropCause::Placement),
            (vec![], 0x2000, false, DropCause::OccurrenceRecord),
            (vec![plain.clone()], 0x2000, false, DropCause::Placement),
            (vec![stated], 0x2000, true, DropCause::Placement),
            (
                vec![plain.clone(), plain],
                0x2000,
                true,
                DropCause::OccurrenceRecord,
            ),
        ] {
            let projection = project_under_service_full(
                &[ufrx_occurrence(4, 7, 0), ufrx_occurrence(5, 8, 1)],
                &[
                    external_reference(4, "part.ipt", [0, 0]),
                    external_reference(5, "parameters.ipt", [state, 0]),
                ],
                &[vec![assembly_occurrence(7)], records].concat(),
                &[assembly_placement(7)],
                super::OccurrenceStates {
                    every_record_read,
                    ..Default::default()
                },
            );
            assert_eq!(projection.occurrences.len(), 1);
            assert_eq!(
                projection.unbuilt_placements,
                [("inventor:assembly:instance#8".into(), expected)]
            );
            assert_eq!(
                projection.unresolved_placements,
                BTreeMap::from([(expected.unresolved(), NonZeroUsize::MIN)])
            );
        }
        // The factory of a member that the document lists, without the state bit.
        let mut member = external_reference(6, "part-02.ipt", [0, 0]);
        member.set_member(5);
        let projection = project_under_service_full(
            &[ufrx_occurrence(5, 8, 0), ufrx_occurrence(6, 7, 1)],
            &[external_reference(5, "part.ipt", [0, 0]), member],
            &[assembly_occurrence(7)],
            &[assembly_placement(7)],
            super::OccurrenceStates {
                every_record_read: true,
                ..Default::default()
            },
        );
        assert_eq!(projection.occurrences.len(), 1);
        assert_eq!(
            projection.unbuilt_placements,
            [(
                "inventor:assembly:instance#8".into(),
                DropCause::NoStoredPlacement
            )]
        );
        // Two placements of one id are ambiguous, not absent.
        let twice = [assembly_placement(8), assembly_placement(8)];
        let projection = project_under_service_full(
            &[ufrx_occurrence(5, 8, 0)],
            &[external_reference(5, "parameters.ipt", [0x2000, 0])],
            &[assembly_occurrence(8)],
            &twice,
            super::OccurrenceStates {
                every_record_read: true,
                ..Default::default()
            },
        );
        assert_eq!(projection.unbuilt_placements[0].1, DropCause::Placement);
    }

    #[test]
    fn projects_external_occurrence_and_converts_translation_to_millimetres() {
        let ufrx = ufrx_occurrence(4, 7, 2);
        let reference = external_reference(4, "components/part.ipt", [0, 0]);
        let occurrence = assembly_occurrence(7);
        let mut placement = assembly_placement(7);
        let mut rows = placement.transform.rows();
        rows[0][3] = 1.25;
        rows[1][3] = -2.0;
        placement.transform =
            CompactMatrix::try_from_rows(0, 0, rows).expect("finite explicit matrix fixture");

        let projection = project_under_service(&[ufrx], &[reference], &[occurrence], &[placement]);

        assert!(projection.unresolved_placements.is_empty());
        let [projected] = projection.occurrences.as_slice() else {
            panic!("one occurrence must be projected");
        };
        let rows = projected.transform.expect("a placed occurrence").rows();
        assert_eq!(rows[0][3], 12.5);
        assert_eq!(rows[1][3], -20.0);
        let document = prototype_document(&projection, projected);
        assert_eq!(
            document.path.as_ref().map(NonBlankString::as_str),
            Some("components/part.ipt")
        );
        assert_eq!(document.object, None);
    }

    #[test]
    fn projects_repeated_occurrences_with_distinct_stable_identity() {
        let ufrx = [ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)];
        let reference = external_reference(4, "components/part.ipt", [0, 0]);
        let occurrences = [assembly_occurrence(7), assembly_occurrence(8)];
        let mut first = assembly_placement(7);
        let mut rows = first.transform.rows();
        rows[0][3] = 1.0;
        first.transform =
            CompactMatrix::try_from_rows(0, 0, rows).expect("finite explicit matrix fixture");
        let mut second = assembly_placement(8);
        let mut rows = second.transform.rows();
        rows[0][3] = 2.0;
        second.transform =
            CompactMatrix::try_from_rows(0, 0, rows).expect("finite explicit matrix fixture");

        let projection = project_under_service(&ufrx, &[reference], &occurrences, &[first, second]);

        assert!(projection.unresolved_placements.is_empty());
        assert_eq!(projection.occurrences.len(), 2);
        assert_ne!(projection.occurrences[0].id, projection.occurrences[1].id);
        assert_ne!(
            projection.occurrences[0].transform,
            projection.occurrences[1].transform
        );
    }

    #[test]
    fn an_occurrence_joins_its_prototype_by_reference_id_and_document_id() {
        let copies = [
            external_reference_with_document_id(5, "b/other.ipt", [0, 0], &fixture_document_id(4)),
            external_reference_with_document_id(4, "a\\Part.ipt", [0, 0], &fixture_document_id(4)),
        ];
        let projection = project_under_service(
            &[ufrx_occurrence(4, 7, 0)],
            &copies,
            &[assembly_occurrence(7)],
            &[assembly_placement(7)],
        );
        let [projected] = projection.occurrences.as_slice() else {
            panic!("the referenced copy must be projected");
        };
        assert_eq!(
            prototype_document(&projection, projected)
                .path
                .as_ref()
                .map(NonBlankString::as_str),
            Some("a\\Part.ipt")
        );

        for references in [
            vec![external_reference_with_document_id(
                4,
                "a/part.ipt",
                [0, 0],
                &fixture_document_id(5),
            )],
            vec![external_reference_with_document_id(
                5,
                "b/other.ipt",
                [0, 0],
                &fixture_document_id(4),
            )],
        ] {
            let projection = project_under_service(
                &[ufrx_occurrence(4, 7, 0)],
                &references,
                &[assembly_occurrence(7)],
                &[assembly_placement(7)],
            );
            assert!(projection.occurrences.is_empty());
            assert_eq!(
                projection.unresolved_placements,
                BTreeMap::from([(super::UnresolvedCause::ExternalReference, NonZeroUsize::MIN)])
            );
        }
    }

    #[test]
    fn projects_suppressed_occurrence_without_graphics_placement() {
        let ufrx = ufrx_occurrence(4, 7, 0);
        let expected_document_id = fixture_document_id(4);
        let reference = external_reference_with_document_id(4, "", [0, 0], &expected_document_id);
        let mut occurrence = assembly_occurrence(7);
        occurrence.related_references = vec![0x8000_0009];

        let projection = project_under_service_full(
            &[ufrx],
            &[reference],
            &[occurrence],
            &[],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                groundings: &[grounding_record(8, 0x0000_0300)],
                ..Default::default()
            },
        );

        assert!(projection.unresolved_placements.is_empty());
        let [projected] = projection.occurrences.as_slice() else {
            panic!("one suppressed occurrence must be projected");
        };
        assert_eq!(projected.transform, None);
        assert_eq!(projected.suppressed, Some(true));
        assert_eq!(projected.visible, None);
        let document = prototype_document(&projection, projected);
        assert_eq!(document.path, None);
        assert_eq!(
            document.document_id.as_ref().map(NonBlankString::as_str),
            Some(expected_document_id.as_str())
        );
    }

    #[test]
    fn suppressed_occurrence_keeps_placement_and_independent_visibility() {
        for (hidden, expected_visibility) in [(false, None), (true, Some(false))] {
            let representation = design_view_representation_record("Default", 1, &[0x8000_0003]);
            let visibility = visibility_off_record(2, &[7]);
            let mut occurrence = assembly_occurrence(7);
            occurrence.related_references = vec![0x8000_0009];
            let projection = project_one(
                occurrence,
                super::OccurrenceStates {
                    active_design_view: Some("Default"),
                    representations: std::slice::from_ref(&representation),
                    visibility_off: if hidden {
                        std::slice::from_ref(&visibility)
                    } else {
                        &[]
                    },
                    groundings: &[grounding_record(8, 0x0000_0300)],
                    ..Default::default()
                },
            );
            let [occurrence] = projection.occurrences.as_slice() else {
                panic!("one occurrence must be projected");
            };
            assert_eq!(occurrence.suppressed, Some(true));
            assert_eq!(occurrence.visible, expected_visibility);
            assert_eq!(occurrence.transform, Some(Transform::identity()));
        }
    }

    #[test]
    fn duplicated_occurrence_records_do_not_prove_an_occurrence() {
        let projection = project_under_service(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7), assembly_occurrence(7)],
            &[assembly_placement(7)],
        );

        assert!(projection.occurrences.is_empty());
        assert_eq!(
            projection.unresolved_placements,
            BTreeMap::from([(super::UnresolvedCause::OccurrenceRecord, NonZeroUsize::MIN)])
        );
    }

    fn fixture_document_id(reference_id: u32) -> String {
        cadmpeg_ir::native::bytes::NativeBytes::from(fixture_document(reference_id)).to_string()
    }

    fn fixture_document(reference_id: u32) -> [u8; 16] {
        let mut id = [
            0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0,
            0,
        ];
        id[14..].copy_from_slice(&u16::try_from(reference_id).expect("small id").to_be_bytes());
        id
    }

    fn ufrx_occurrence(
        reference_id: u32,
        occurrence_id: u32,
        ordinal: u32,
    ) -> UfrxOccurrenceRecord {
        UfrxOccurrenceRecord::try_from(crate::native::ufrx::UfrxOccurrenceRecordWire {
            id: format!("inventor:ufrx:occurrence#{ordinal}"),
            ordinal,
            reference_id,
            occurrence_id,
            occurrence_key: ordinal + 1,
            header_value: 0,
            title: Some("placed part".into()),
            header_padding_words: 0,
            prototype_document_id: Some(fixture_document(reference_id).into()),
            component_name: Some("part".into()),
            document: None,
            record_len: 1,
            record_sha256: "0".repeat(64),
        })
        .expect("valid native record fixture")
    }

    fn external_reference(
        reference_id: u32,
        path: &str,
        state: [u16; 2],
    ) -> ExternalReferenceRecord {
        external_reference_with_document_id(
            reference_id,
            path,
            state,
            &fixture_document_id(reference_id),
        )
    }

    fn external_reference_with_document_id(
        reference_id: u32,
        path: &str,
        state: [u16; 2],
        document_id: &str,
    ) -> ExternalReferenceRecord {
        ExternalReferenceRecord::try_from(crate::native::ufrx::ExternalReferenceRecordWire {
            id: format!("inventor:ufrx:external-reference#{reference_id}"),
            ordinal: reference_id,
            path: path.into(),
            library_id: 0,
            library_name: String::new(),
            display_name: String::new(),
            state_groups: Vec::new(),
            state,
            document_id: Some(document_id.into()),
            database_id: "0".repeat(32),
            reference_id,
            occurrence_count: 1,
            version: 0,
            flags: 0,
            member_row: None,
            member_value: None,
        })
        .expect("valid reference fixture")
    }

    fn assembly_occurrence(occurrence_id: u32) -> AssemblyOccurrenceRecord {
        AssemblyOccurrenceRecord {
            id: format!("inventor:assembly:occurrence#{occurrence_id}"),
            occurrence: crate::native::AssemblyOccurrence {
                segment_token: "synthetic".into(),
                record_ordinal: occurrence_id,
                header_value: 0,
                header_id: 0,
                next_reference: 0,
                flags: 0,
                owner_reference: 0,
                node_index: 0,
                state: [0, 0],
                ordinal_key: occurrence_id,
                related_references: Vec::new(),
                child_reference: 0,
                occurrence_id,
            },
        }
    }

    fn assembly_placement(occurrence_id: u32) -> AssemblyPlacementRecord {
        AssemblyPlacementRecord::try_from(crate::native::AssemblyPlacementRecordWire {
            id: format!("inventor:assembly:placement#{occurrence_id}"),
            segment_token: "synthetic".into(),
            record_ordinal: occurrence_id,
            header_id: 0,
            owner_reference: 0,
            attribute_reference: 0,
            state: 0,
            transform_prefix: false,
            transform: CompactMatrix::try_from_rows(0, 0, Transform::identity().rows())
                .expect("finite explicit matrix fixture"),
            branch: 0,
            graphics_state: 0,
            occurrence_id,
            graphics_index: 0,
            object_reference: 0,
            suffix_len: 48,
            suffix_sha256: "0".repeat(64),
        })
        .expect("valid placement fixture")
    }

    fn design_view_representation_record(
        name: &str,
        record_ordinal: u32,
        members: &[u32],
    ) -> DesignViewRepresentationRecord {
        DesignViewRepresentationRecord {
            id: format!("inventor:design-view:representation#synthetic-{record_ordinal}"),
            segment_token: "synthetic".into(),
            record_ordinal,
            name: name.into(),
            member_references: members.to_vec(),
            suffix_len: 0,
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
        }
    }

    fn visibility_off_record(
        record_ordinal: u32,
        occurrence_path: &[u32],
    ) -> DesignViewVisibilityOffRecord {
        DesignViewVisibilityOffRecord {
            id: format!("inventor:design-view:visibility#synthetic-{record_ordinal}"),
            segment_token: "synthetic".into(),
            record_ordinal,
            occurrence_path: occurrence_path.to_vec(),
            value: 0,
            path_tail_len: 0,
            path_tail_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
            suffix_len: 0,
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
        }
    }

    fn grounding_record(record_ordinal: u32, flags: u32) -> AssemblyGroundingRecord {
        AssemblyGroundingRecord {
            id: format!("inventor:assembly:grounding#synthetic-{record_ordinal}"),
            segment_token: "synthetic".into(),
            record_ordinal,
            header_value: 0,
            header_id: 0x24,
            next_reference: 0x8000_001c,
            flags,
            placement_key: None,
            suffix_len: 0,
            suffix_sha256: cadmpeg_ir::hash::digest::Sha256Digest::digest(&[]),
        }
    }

    #[test]
    fn hidden_occurrence_in_active_design_view_is_not_visible() {
        let representations = [design_view_representation_record(
            "Default",
            1,
            &[0x8000_0003],
        )];
        let visibility = [visibility_off_record(2, &[8])];

        let projection = project_two_in_view(Some("Default"), &representations, &visibility);

        assert!(projection.unresolved_placements.is_empty());
        assert!(projection.grounded.is_empty());
        assert_eq!(projection.occurrences.len(), 2);
        assert_eq!(projection.occurrences[0].visible, None);
        assert_eq!(projection.occurrences[1].visible, Some(false));
    }

    #[test]
    fn grounded_occurrence_is_recorded_as_grounded() {
        let mut occurrence = assembly_occurrence(7);
        occurrence.related_references = vec![0x8000_0009];
        let grounding = grounding_record(8, 0x0200_0200);

        let projection = project_one(
            occurrence,
            super::OccurrenceStates {
                groundings: &[grounding],
                ..Default::default()
            },
        );

        assert!(projection.unresolved_placements.is_empty());
        assert_eq!(projection.occurrences.len(), 1);
        assert_eq!(projection.occurrences[0].visible, None);
        assert_eq!(
            projection
                .grounded
                .iter()
                .map(cadmpeg_ir::ids::OccurrenceId::as_str)
                .collect::<Vec<_>>(),
            vec![projection.occurrences[0].id.as_str()]
        );
    }

    #[test]
    fn a_nested_key_path_hides_no_root_occurrence() {
        let projection = project_two_in_view(
            Some("Default"),
            &[design_view_representation_record(
                "Default",
                1,
                &[0x8000_0003],
            )],
            &[visibility_off_record(2, &[2, 9])],
        );
        assert_eq!(projection.occurrences.len(), 2);
        assert!(projection.occurrences.iter().all(|o| o.visible.is_none()));
        assert_eq!(projection.nested_hidden, 1);
    }

    #[test]
    fn the_hide_applies_only_in_the_view_that_lists_it() {
        let representations = [
            design_view_representation_record("Default", 1, &[0x8000_0004, 0x8000_0005]),
            design_view_representation_record(
                "TestView",
                2,
                &[0x8000_0006, 0x8000_0007, 0x8000_0008],
            ),
        ];
        let visibility = [visibility_off_record(7, &[8])];
        for (active, hidden) in [
            (Some("TestView"), vec![None, Some(false)]),
            (Some("Default"), vec![None, None]),
        ] {
            let projection = project_two_in_view(active, &representations, &visibility);
            let visible: Vec<_> = projection.occurrences.iter().map(|o| o.visible).collect();
            assert_eq!(visible, hidden, "active view {active:?}");
        }
    }

    #[test]
    fn two_representations_with_the_active_name_leave_no_active_view() {
        let projection = project_one(
            assembly_occurrence(7),
            super::OccurrenceStates {
                active_design_view: Some("TestView"),
                representations: &[
                    design_view_representation_record("TestView", 1, &[0x8000_0003]),
                    design_view_representation_record("TestView", 2, &[0x8000_0003]),
                ],
                visibility_off: &[visibility_off_record(2, &[1])],
                ..Default::default()
            },
        );
        assert_eq!(projection.occurrences[0].visible, None);
    }

    /// Every block of the synthetic segments is stored, so a reference index
    /// selects the block ordinal one below it.
    /// Both synthetic segments at segment major version 15, whose references
    /// count stored records.
    fn stored_position_majors() -> std::collections::HashMap<&'static str, u8> {
        [("synthetic", 15), ("other", 15)].into_iter().collect()
    }

    fn every_record_stored() -> RecordReferenceTargets {
        RecordReferenceTargets::from_records(
            ["synthetic", "other"]
                .into_iter()
                .flat_map(|token| (0..64).map(move |ordinal| (token, ordinal))),
            &stored_position_majors(),
        )
    }

    #[test]
    fn a_record_reference_counts_stored_records_only() {
        let records = RecordReferenceTargets::from_records(
            [("synthetic", 11), ("synthetic", 0), ("synthetic", 7)],
            &stored_position_majors(),
        );
        let mut occurrence = assembly_occurrence(7);
        occurrence.related_references = vec![0x8000_0002];
        for (grounding_ordinal, grounded) in [(7, true), (1, false)] {
            let projection = project_under_service_full(
                &[ufrx_occurrence(4, 7, 0)],
                &[external_reference(4, "part.ipt", [0, 0])],
                std::slice::from_ref(&occurrence),
                &[assembly_placement(7)],
                super::OccurrenceStates {
                    groundings: &[grounding_record(grounding_ordinal, 0x0200_0200)],
                    record_ordinals: Some(&records),
                    ..Default::default()
                },
            );
            assert_eq!(projection.grounded.len(), usize::from(grounded));
        }
        assert_eq!(records.resolve("synthetic", 0x8000_0003), Some(11));
        assert_eq!(records.resolve("synthetic", 0x8000_0004), None);
        assert_eq!(records.resolve("synthetic", 0x8000_0000), None);
        assert_eq!(records.resolve("other", 1), None);
    }

    fn component_instance(
        occurrence_id: u32,
        reference_index: Option<u32>,
    ) -> ComponentInstanceRecord {
        ComponentInstanceRecord {
            id: format!("inventor:assembly:component-instance#synthetic-{occurrence_id}"),
            segment_token: "synthetic".into(),
            record_ordinal: occurrence_id,
            header_id: 4,
            component_reference: 0x8000_0001,
            reference_index,
            transform: assembly_placement(occurrence_id).transform,
            occurrence_id,
            occurrence_key: occurrence_id,
            instance_number: 1,
        }
    }

    fn database_reference(index: u32, path: &str) -> DatabaseReferenceRecord {
        DatabaseReferenceRecord {
            id: format!("inventor:rse:database-reference#v1-{index}"),
            band: 1,
            ordinal: index - 1,
            index,
            database_id: "11".repeat(16),
            path: path.into(),
            band_label: "1".into(),
            name: "part.ipt".into(),
            values: [21, 2, 0],
        }
    }

    #[test]
    fn component_grounding_joins_the_placement_suffix() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let mut value = cadmpeg_core::serde_erase::json::to_value(assembly_placement(7))
            .expect("placement JSON");
        value["suffix_len"] = cadmpeg_core::json!(4);
        value["suffix_sha256"] =
            cadmpeg_core::json!(cadmpeg_ir::hash::sha256_hex(&93_u32.to_le_bytes()));
        let placement =
            cadmpeg_core::serde_erase::json::from_value(value).expect("component placement");
        for (key, flags, expected) in [(93, 0x0200_0200, 1), (94, 0x0200_0200, 0), (93, 0x200, 0)] {
            let mut state = grounding_record(12, flags);
            state.placement_key = Some(key);
            let projected = super::project_component_instances(
                &ctx,
                &[component_instance(7, Some(1))],
                &[database_reference(1, "synthetic.ipt")],
                std::slice::from_ref(&placement),
                &[state],
            )
            .expect("component grounding");
            assert_eq!(projected.grounded.len(), expected);
        }
        let mut state = grounding_record(12, 0x0200_0200);
        state.placement_key = Some(93);
        let duplicate_states = super::project_component_instances(
            &ctx,
            &[component_instance(7, Some(1))],
            &[database_reference(1, "synthetic.ipt")],
            std::slice::from_ref(&placement),
            &[state.clone(), state.clone()],
        )
        .expect("duplicate state keys");
        assert!(duplicate_states.grounded.is_empty());
        let mut other = placement.clone();
        other.occurrence_id = 8;
        let duplicate_placements = super::project_component_instances(
            &ctx,
            &[
                component_instance(7, Some(1)),
                component_instance(8, Some(1)),
            ],
            &[database_reference(1, "synthetic.ipt")],
            &[placement, other],
            &[state],
        )
        .expect("duplicate placement keys");
        assert!(duplicate_placements.grounded.is_empty());
    }

    #[test]
    fn component_instances_place_their_database_reference() {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let mut placement = assembly_placement(2);
        let mut rows = placement.transform.rows();
        rows[2][3] = -1.5;
        placement.transform =
            CompactMatrix::try_from_rows(0, 0, rows).expect("finite explicit matrix fixture");
        let projection = super::project_component_instances(
            &ctx,
            &[
                component_instance(1, Some(1)),
                component_instance(2, Some(1)),
                component_instance(3, Some(2)),
                component_instance(4, Some(9)),
                component_instance(5, None),
                component_instance(6, Some(2)),
            ],
            &[
                database_reference(1, "synthetic/first.ipt"),
                database_reference(2, "synthetic/second.ipt"),
            ],
            &[
                assembly_placement(1),
                placement,
                assembly_placement(3),
                assembly_placement(4),
                assembly_placement(5),
            ],
            &[],
        )
        .expect("projection fits service policy");
        assert_eq!(projection.occurrences.len(), 4);
        assert_eq!(projection.state_unlinked, 1);
        assert_eq!(projection.definitions.len(), 2);
        let second = &projection.occurrences[1];
        let rows = second.transform.expect("a placed occurrence").rows();
        assert_eq!(rows[2][3], -15.0);
        assert_eq!(
            prototype_document(&projection, second)
                .path
                .as_ref()
                .map(NonBlankString::as_str),
            Some("synthetic/first.ipt")
        );
        assert_eq!(
            projection.occurrences[0].prototype,
            projection.occurrences[1].prototype
        );
        assert_eq!(
            projection
                .unresolved_placements
                .get(&super::UnresolvedCause::ExternalReference)
                .copied()
                .map(NonZeroUsize::get),
            Some(2)
        );
        assert_eq!(
            projection
                .unresolved_placements
                .get(&super::UnresolvedCause::Placement),
            None
        );
        assert_eq!(projection.unbuilt_placements.len(), 2);
        assert!(projection.grounded.is_empty());
    }

    fn component_instance_payload(occurrence_id: u32, x: f64) -> Vec<u8> {
        let mut payload = Vec::new();
        payload.extend(0_u32.to_le_bytes());
        payload.extend(4_u16.to_le_bytes());
        for word in [6, 0x8000_0001, 0] {
            payload.extend(u32::to_le_bytes(word));
        }
        payload.extend(0x8421_u16.to_le_bytes());
        payload.extend(0x7bd6_u16.to_le_bytes());
        payload.extend(x.to_le_bytes());
        payload.extend([0; 101]);
        for word in [0, occurrence_id, 1, 0, 1, 0, 0] {
            payload.extend(u32::to_le_bytes(word));
        }
        payload
    }

    #[test]
    fn an_instance_without_a_graphics_placement_stands_at_its_own_transform() {
        with_first_record(
            &primary_envelope_fixture(),
            super::COMPONENT_INSTANCE_TYPE,
            &component_instance_payload(7, 1.25),
            DecodePolicy::service(),
            |segment| {
                segment.kind = SegmentKind::AmRx;
                segment.registry = Some(crate::rse::RegistryJoin { version_major: 10 });
            },
            |ctx, rse| {
                let found = inventory(ctx, rse)?;
                let [instance] = found.instances.as_slice() else {
                    panic!("one component instance must be read");
                };
                let mut instance = ComponentInstanceRecord::from_instance(ctx, instance)?;
                instance.reference_index = Some(1);
                let projection = super::project_component_instances(
                    ctx,
                    &[instance],
                    &[database_reference(1, "synthetic/first.ipt")],
                    &[],
                    &[],
                )?;
                let [occurrence] = projection.occurrences.as_slice() else {
                    panic!("the instance must be placed by its own transform");
                };
                let rows = occurrence.transform.expect("a placed occurrence").rows();
                assert_eq!(rows[0], [1.0, 0.0, 0.0, 12.5]);
                assert_eq!(occurrence.suppressed, None);
                assert!(projection.unbuilt_placements.is_empty());
                assert_eq!(
                    crate::decode::instance_state_loss(projection.state_unlinked)
                        .map(|loss| loss.code),
                    Some(crate::loss::InventorLossCode::AssemblyInstanceStateUnlinked.kind())
                );
                Ok(())
            },
        )
        .expect("a component instance record");
    }
}
