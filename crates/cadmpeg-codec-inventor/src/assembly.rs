// SPDX-License-Identifier: Apache-2.0
//! Typed assembly occurrence and placement records.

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

use crate::compact_matrix::CompactMatrix;
use crate::native::ufrx::{ExternalReferenceRecord, UfrxOccurrenceRecord};
use crate::native::{
    AssemblyGroundingRecord, AssemblyOccurrenceRecord, AssemblyPlacementRecord,
    ComponentInstanceRecord, DatabaseReferenceRecord, DesignViewRepresentationRecord,
    DesignViewVisibilityOffRecord,
};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::records::RseRecordTable;
use crate::rse::{
    RecordFrameState, RecordReferenceTargets, RseInventory, SegmentBulkState, SegmentDescriptor,
    SegmentKind,
};

const SUPPRESSED_OCCURRENCE_FLAG: u32 = 0x0000_0100;
const INVENTOR_LENGTH_TO_MILLIMETRES: f64 = 10.0;

const OCCURRENCE_TYPE: [u8; 16] = [
    0x60, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
const PLACEMENT_TYPE_CA: [u8; 16] = [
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
const OCCURRENCE_GROUNDING_TYPE: [u8; 16] = [
    0x61, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
const COMPONENT_INSTANCE_TYPE: [u8; 16] = [
    0xbc, 0x92, 0x27, 0x23, 0xb0, 0x44, 0x80, 0xc8, 0x2c, 0x6d, 0x52, 0x8f, 0xa1, 0x17, 0xde, 0x79,
];
const COMPONENT_REFERENCE_TYPE: [u8; 16] = [
    0xb7, 0x12, 0x78, 0x3b, 0x6e, 0x48, 0x9f, 0x62, 0x1f, 0x97, 0x88, 0x92, 0x91, 0xc2, 0x22, 0x43,
];
/// The state bytes between the transform and the trailing words of a
/// component instance record.
const COMPONENT_INSTANCE_STATE_LEN: usize = 101;
const GROUNDED_FLAGS_BIT: u32 = 0x0200_0000;
/// The last segment major version whose `AmRx` segment stores component
/// instance records and whose placement records store no graphics label.
const LAST_COMPONENT_INSTANCE_MAJOR: u8 = 10;
/// The first segment major version whose assembly records store no version words.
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
const fn stores_component_instances(version: u8) -> bool {
    version != 0 && version <= LAST_COMPONENT_INSTANCE_MAJOR
}

pub(crate) mod constraints;
pub(crate) mod work_geometry;

#[derive(Debug)]
pub(crate) struct AssemblyInventory<'a> {
    pub(crate) occurrences: Vec<AssemblyOccurrence>,
    pub(crate) placements: Vec<AssemblyPlacement<'a>>,
    pub(crate) representations: Vec<DesignViewRepresentation<'a>>,
    pub(crate) visibility_off: Vec<DesignViewVisibilityOff<'a>>,
    pub(crate) groundings: Vec<OccurrenceGrounding<'a>>,
    pub(crate) instances: Vec<ComponentInstance>,
    pub(crate) issues: Vec<RecordIssue>,
}

/// An `AmRx` component instance record: one occurrence of a component.
#[derive(Debug)]
pub(crate) struct ComponentInstance {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_id: u16,
    /// The record reference to the component reference record.
    pub(crate) component_reference: u32,
    /// The database-reference index that the selected component reference
    /// record stores.
    pub(crate) reference_index: Option<u32>,
    pub(crate) occurrence_id: u32,
    pub(crate) occurrence_key: u32,
    pub(crate) instance_number: u32,
}

#[derive(Debug)]
pub(crate) struct AssemblyOccurrence {
    pub(crate) segment_token: String,
    pub(crate) record_ordinal: u32,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) next_reference: u32,
    pub(crate) flags: u32,
    pub(crate) owner_reference: u32,
    pub(crate) node_index: u32,
    pub(crate) state: [i32; 2],
    pub(crate) ordinal_key: u32,
    pub(crate) related_references: Vec<u32>,
    pub(crate) child_reference: u32,
    pub(crate) occurrence_id: u32,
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
    /// The state byte that follows the path: 0 hides the occurrence in the
    /// view, 1 shows it.
    pub(crate) value: u8,
    /// The bytes after the key list of the path node that the record selects.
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

/// Records one more occurrence of `cause` in a non-zero tally.
pub(crate) fn count_unresolved<C: Ord>(
    counts: &mut BTreeMap<C, NonZeroUsize>,
    cause: C,
) -> Result<(), CodecError> {
    match counts.entry(cause) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(NonZeroUsize::MIN);
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            let count = entry.get().checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor unresolved projection count overflows")
            })?;
            entry.insert(count);
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UnresolvedCause {
    ExternalReference,
    OccurrenceRecord,
    DuplicateOccurrence,
    InvalidTransform,
    Placement,
}

impl UnresolvedCause {
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::ExternalReference => "external reference is missing or ambiguous",
            Self::OccurrenceRecord => "AmDc occurrence is missing or ambiguous",
            Self::DuplicateOccurrence => "occurrence ID is duplicated",
            Self::InvalidTransform => "placement transform is not affine after unit conversion",
            Self::Placement => "AmGraphics placement is missing or ambiguous",
        }
    }
}

/// Why the projection drops an occurrence whose id no other record builds.
/// A repeated occurrence id drops nothing: the first record builds the id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DropCause {
    ExternalReference,
    OccurrenceRecord,
    InvalidTransform,
    Placement,
}

impl DropCause {
    /// The count that the dropped occurrence is part of.
    pub(crate) const fn unresolved(self) -> UnresolvedCause {
        match self {
            Self::ExternalReference => UnresolvedCause::ExternalReference,
            Self::OccurrenceRecord => UnresolvedCause::OccurrenceRecord,
            Self::InvalidTransform => UnresolvedCause::InvalidTransform,
            Self::Placement => UnresolvedCause::Placement,
        }
    }

    /// The cause of the give-up of the occurrence: a placement that is not
    /// affine breaks the format, and a missing or ambiguous join is one the
    /// decoder does not resolve.
    pub(crate) const fn give_up_cause(self) -> cadmpeg_ir::unknown::part::Cause {
        match self {
            Self::InvalidTransform => cadmpeg_ir::unknown::part::Cause::Unreadable,
            Self::ExternalReference | Self::OccurrenceRecord | Self::Placement => {
                cadmpeg_ir::unknown::part::Cause::Undecoded
            }
        }
    }
}

/// The design-view and occurrence state records that qualify an occurrence.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct OccurrenceStates<'a> {
    pub(crate) active_design_view: Option<&'a str>,
    pub(crate) representations: &'a [DesignViewRepresentationRecord],
    pub(crate) visibility_off: &'a [DesignViewVisibilityOffRecord],
    pub(crate) groundings: &'a [AssemblyGroundingRecord],
    /// The stored-record positions that same-segment references select.
    /// Without them, no record reference resolves.
    pub(crate) record_ordinals: Option<&'a RecordReferenceTargets>,
}

#[derive(Debug)]
pub(crate) struct AssemblyProjection {
    /// One definition of external storage per document the occurrences place.
    pub(crate) definitions: Vec<ProductDefinition>,
    pub(crate) occurrences: Vec<Occurrence>,
    /// Occurrences whose assembly record grounds them.
    pub(crate) grounded: BTreeSet<OccurrenceId>,
    /// Hidden occurrences below a root occurrence; they stay in native records.
    pub(crate) nested_hidden: usize,
    /// Occurrences whose state record carries the suppressed flag.
    pub(crate) suppressed_flagged: usize,
    /// Occurrence identity records that no `UFRxDoc` occurrence names.
    pub(crate) unblocked: usize,
    pub(crate) unresolved_placements: BTreeMap<UnresolvedCause, NonZeroUsize>,
    /// The ids of the occurrences the projection drops, each with the
    /// first cause that drops it. An id that another `UFRx` record builds
    /// is not dropped.
    pub(crate) unbuilt_placements: Vec<(String, DropCause)>,
}

/// Projects the current document's occurrence table without loading prototypes.
///
/// `UFRx` supplies document order and the external prototype join. `AmDc` proves
/// the occurrence identity, while `AmGraphics` supplies the placement. Referenced
/// assemblies remain one unresolved external prototype, so their internal trees
/// are not invented as children of this document.
///
/// The active design-view representation selects hidden occurrences through its
/// member visibility-off records. An occurrence grounding record flags a
/// grounded occurrence through the owning occurrence's references.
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
    let hidden_paths = active_hidden_paths(&states);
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
    let mut emitted_ids = HashSet::new();
    let mut definitions = BTreeMap::<u32, ProductDefinition>::new();
    let mut occurrences = Vec::new();
    let mut grounded = BTreeSet::new();
    let mut unresolved_placements = BTreeMap::new();
    let mut unbuilt_placements = Vec::new();
    let mut suppressed_flagged = 0;

    for source in ufrx_occurrences {
        if source.is_document_entry() {
            continue;
        }
        let Some(reference) =
            crate::native::ufrx::resolve_occurrence_reference(source, external_references)
        else {
            count_unresolved(
                &mut unresolved_placements,
                UnresolvedCause::ExternalReference,
            )?;
            unbuilt_placements.push((source.occurrence_id, DropCause::ExternalReference));
            continue;
        };
        let Some(occurrence_record) = occurrence_records
            .get(&source.occurrence_id)
            .and_then(Option::as_ref)
        else {
            count_unresolved(
                &mut unresolved_placements,
                UnresolvedCause::OccurrenceRecord,
            )?;
            unbuilt_placements.push((source.occurrence_id, DropCause::OccurrenceRecord));
            continue;
        };
        if emitted_ids.contains(&source.occurrence_id) {
            count_unresolved(
                &mut unresolved_placements,
                UnresolvedCause::DuplicateOccurrence,
            )?;
            continue;
        }
        emitted_ids.insert(source.occurrence_id);

        let state_records = states
            .record_ordinals
            .map(|positions| linked_state_records(occurrence_record, &grounding_records, positions))
            .unwrap_or_default();
        let suppressed = state_records
            .iter()
            .any(|record| record.flags & SUPPRESSED_OCCURRENCE_FLAG != 0);
        if suppressed {
            suppressed_flagged += 1;
        }
        let grounded_state = state_records
            .iter()
            .any(|record| record.flags & GROUNDED_FLAGS_BIT != 0);
        let hidden = hidden_ids.contains(&source.occurrence_id);
        let occurrence_id = source.occurrence_id;
        let transform = match placements.get(&source.occurrence_id) {
            Some(Some(placement)) => {
                let Some(transform) = neutral_transform(placement) else {
                    count_unresolved(
                        &mut unresolved_placements,
                        UnresolvedCause::InvalidTransform,
                    )?;
                    unbuilt_placements.push((occurrence_id, DropCause::InvalidTransform));
                    continue;
                };
                Some(transform)
            }
            None if suppressed => None,
            Some(None) | None => {
                count_unresolved(&mut unresolved_placements, UnresolvedCause::Placement)?;
                unbuilt_placements.push((occurrence_id, DropCause::Placement));
                continue;
            }
        };

        ctx.charge_entities(1, "project Inventor occurrence")?;
        let id = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
            source.occurrence_id,
        );
        let prototype = match definitions.entry(reference.ordinal()) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.get().id.clone(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                ctx.charge_entities(1, "project Inventor referenced document")?;
                let definition = ProductDefinition::new(
                    ProductDefinitionId::compose(
                        &cadmpeg_ir::identity_namespace!("inventor", "assembly", "document"),
                        reference.ordinal(),
                    ),
                    Storage::External(reference.document()),
                );
                entry.insert(definition).id.clone()
            }
        };
        let mut occurrence = Occurrence::new(id.clone(), prototype, transform);
        occurrence.name = source.title.clone().filter(|title| !title.is_empty());
        occurrence.suppressed = suppressed.then_some(true);
        occurrence.visible = hidden.then_some(false);
        occurrence.native_ref = native_record_id(source.id.clone());
        occurrences.push(occurrence);
        if grounded_state {
            ctx.charge_entities(1, "project Inventor occurrence grounding")?;
            grounded.insert(id);
        }
    }

    let built = occurrences
        .iter()
        .map(|occurrence| occurrence.id.clone())
        .collect::<HashSet<_>>();
    let mut dropped = HashSet::new();
    let unbuilt_placements = unbuilt_placements
        .into_iter()
        .filter_map(|(occurrence_id, cause)| {
            let id = OccurrenceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
                occurrence_id,
            );
            (!built.contains(&id) && dropped.insert(occurrence_id))
                .then(|| (id.as_str().to_owned(), cause))
        })
        .collect();
    let blocked: HashSet<u32> = ufrx_occurrences
        .iter()
        .map(|occurrence| occurrence.occurrence_id)
        .collect();
    let unblocked = occurrence_records
        .keys()
        .filter(|id| !blocked.contains(*id))
        .count();
    Ok(AssemblyProjection {
        definitions: definitions.into_values().collect(),
        occurrences,
        grounded,
        nested_hidden,
        suppressed_flagged,
        unblocked,
        unresolved_placements,
        unbuilt_placements,
    })
}

/// The neutral transform of a placement: the affine placement matrix with
/// its translation converted from centimetres to millimetres. A matrix whose
/// bottom row is not `0 0 0 1`, or whose converted translation is not
/// finite, has no neutral transform.
fn neutral_transform(placement: &AssemblyPlacementRecord) -> Option<Transform> {
    let source = placement.transform.checked_rows();
    if source[3].map(cadmpeg_ir::scalar::FiniteReal::get) != [0.0, 0.0, 0.0, 1.0] {
        return None;
    }
    let mut rows = [source[0], source[1], source[2]];
    for row in &mut rows {
        row[3] =
            cadmpeg_ir::scalar::FiniteReal::new(row[3].get() * INVENTOR_LENGTH_TO_MILLIMETRES)?;
    }
    Some(Transform::from_finite_rows(rows))
}

/// Projects the occurrences of a document that stores its external
/// references in the `RSeDb` band extension and its occurrences as `AmRx`
/// component instance records.
///
/// The reference index of an instance selects the one database reference
/// with that index, which is the external prototype. The `AmGraphics`
/// placement with the instance's occurrence id supplies the transform. No
/// `UFRxDoc` header names an active design view, so no occurrence is hidden.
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
    let mut grounded = BTreeSet::new();
    let grounding_keys = unique_index(
        groundings
            .iter()
            .filter_map(|state| state.placement_key.map(|key| (key, state))),
    );
    let mut emitted_ids = HashSet::new();
    let mut definitions = BTreeMap::<u32, ProductDefinition>::new();
    let mut occurrences = Vec::new();
    let mut unresolved_placements = BTreeMap::new();
    let mut unbuilt_placements = Vec::new();
    for source in instances {
        let Some(reference) = source
            .reference_index
            .and_then(|index| references.get(&index))
            .and_then(Option::as_ref)
        else {
            count_unresolved(
                &mut unresolved_placements,
                UnresolvedCause::ExternalReference,
            )?;
            unbuilt_placements.push((source.occurrence_id, DropCause::ExternalReference));
            continue;
        };
        if !emitted_ids.insert(source.occurrence_id) {
            count_unresolved(
                &mut unresolved_placements,
                UnresolvedCause::DuplicateOccurrence,
            )?;
            continue;
        }
        let transform = match placements.get(&source.occurrence_id) {
            Some(Some(placement)) => {
                let Some(transform) = neutral_transform(placement) else {
                    count_unresolved(
                        &mut unresolved_placements,
                        UnresolvedCause::InvalidTransform,
                    )?;
                    unbuilt_placements.push((source.occurrence_id, DropCause::InvalidTransform));
                    continue;
                };
                transform
            }
            Some(None) | None => {
                count_unresolved(&mut unresolved_placements, UnresolvedCause::Placement)?;
                unbuilt_placements.push((source.occurrence_id, DropCause::Placement));
                continue;
            }
        };
        ctx.charge_entities(1, "project Inventor occurrence")?;
        let id = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
            source.occurrence_id,
        );
        let prototype = match definitions.entry(reference.index) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.get().id.clone(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                ctx.charge_entities(1, "project Inventor referenced document")?;
                let definition = ProductDefinition::new(
                    ProductDefinitionId::compose(
                        &cadmpeg_ir::identity_namespace!("inventor", "assembly", "document"),
                        reference.index,
                    ),
                    Storage::External(cadmpeg_ir::products::ExternalDocument {
                        path: cadmpeg_core::text::NonBlankString::new(reference.path.as_str()),
                        ..cadmpeg_ir::products::ExternalDocument::default()
                    }),
                );
                entry.insert(definition).id.clone()
            }
        };
        if let Some(Some(placement)) = placements.get(&source.occurrence_id) {
            if grounding_keys.iter().any(|(key, state)| {
                state.as_ref().is_some_and(|state| {
                    state.flags & GROUNDED_FLAGS_BIT != 0
                        && placement.matches_component_key(*key)
                        && placements
                            .values()
                            .filter_map(Option::as_ref)
                            .filter(|candidate| candidate.matches_component_key(*key))
                            .count()
                            == 1
                })
            }) {
                ctx.charge_entities(1, "project Inventor component grounding")?;
                grounded.insert(id.clone());
            }
        }
        let mut occurrence = Occurrence::new(id, prototype, Some(transform));
        occurrence.native_ref = native_record_id(source.id.clone());
        occurrences.push(occurrence);
    }
    let built = occurrences
        .iter()
        .map(|occurrence| occurrence.id.clone())
        .collect::<HashSet<_>>();
    let mut dropped = HashSet::new();
    let unbuilt_placements = unbuilt_placements
        .into_iter()
        .filter_map(|(occurrence_id, cause)| {
            let id = OccurrenceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
                occurrence_id,
            );
            (!built.contains(&id) && dropped.insert(occurrence_id))
                .then(|| (id.as_str().to_owned(), cause))
        })
        .collect();
    Ok(AssemblyProjection {
        definitions: definitions.into_values().collect(),
        occurrences,
        grounded,
        nested_hidden: 0,
        suppressed_flagged: 0,
        unblocked: 0,
        unresolved_placements,
        unbuilt_placements,
    })
}

/// The charge of each occurrence that `unbuilt` names. An occurrence that has
/// no placement because each of its placement records was given up goes with
/// the give-up of the first of them: `rejected` holds the occurrence id and
/// the stub of each given-up placement record, in record order. Every other
/// occurrence is given up itself.
pub(crate) fn unbuilt_losses(
    unbuilt: &[(String, DropCause)],
    rejected: &[(u32, Identity)],
) -> Result<Vec<LossNote>, CodecError> {
    let mut held = HashMap::new();
    for (occurrence_id, stub) in rejected {
        let id = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
            *occurrence_id,
        );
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

/// Collects the occurrence keys the active design-view representation hides.
///
/// Only the representation the `UFRxDoc` header names as the active design
/// view contributes. Member references that do not
/// select a visibility-off state record in the same segment hide nothing.
fn active_hidden_paths<'a>(states: &OccurrenceStates<'a>) -> Vec<&'a [u32]> {
    let (Some(name), Some(positions)) = (states.active_design_view, states.record_ordinals) else {
        return Vec::new();
    };
    let matched: Vec<&DesignViewRepresentationRecord> = states
        .representations
        .iter()
        .filter(|representation| representation.name == name)
        .collect();
    let [representation] = matched.as_slice() else {
        return Vec::new();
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
    states
        .visibility_off
        .iter()
        .filter(|state| {
            state.value == 0
                && members.contains(&(state.segment_token.clone(), state.record_ordinal))
        })
        .map(|state| state.occurrence_path.as_slice())
        .collect()
}

/// The state records that an occurrence's related references select in its
/// segment.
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

pub(crate) fn inventory<'a>(
    ctx: &DecodeContext<'a>,
    document: &RseInventory<'a>,
) -> Result<AssemblyInventory<'a>, CodecError> {
    let mut occurrences = Vec::new();
    let mut placements = Vec::new();
    let mut representations = Vec::new();
    let mut visibility_off = Vec::new();
    let mut groundings = Vec::new();
    let mut instances = Vec::new();
    let mut issues = Vec::new();
    let mut paths = HashMap::new();
    let mut positions = None;
    for segment in &document.segments {
        let relevant = matches!(
            segment.kind,
            SegmentKind::AmDc
                | SegmentKind::AmGraphics
                | SegmentKind::DesignView
                | SegmentKind::AmRx
        );
        if !relevant {
            continue;
        }
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        let version = segment.registry.map_or(0, |join| join.version_major);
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
                if let Ok(entry) = parse_occurrence_path(record.payload, version) {
                    paths.insert(record.ordinal, entry);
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
                && !stores_component_instances(version)
            {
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
                if matches!(error, CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
                ctx.charge_entities(1, "admit Inventor assembly issue")?;
                issues.push(RecordIssue {
                    family: RecordIssueFamily::Assembly,
                    segment_token: segment.pair.token.key().clone(),
                    record_ordinal: record.ordinal,
                    detail: crate::issue_detail(error)?,
                });
            }
        }
    }
    Ok(AssemblyInventory {
        occurrences,
        placements,
        representations,
        visibility_off,
        groundings,
        instances,
        issues,
    })
}

/// Reads the component reference and component instance records of an `AmRx`
/// segment, and joins each instance to the database-reference index of the
/// component reference record that its record reference selects.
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
            if matches!(error, CodecError::ResourceLimit(_)) {
                return Err(error);
            }
            ctx.charge_entities(1, "admit Inventor assembly issue")?;
            issues.push(RecordIssue {
                family: RecordIssueFamily::Assembly,
                segment_token: segment.pair.token.key().clone(),
                record_ordinal: record.ordinal,
                detail: crate::issue_detail(error)?,
            });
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

/// Reads a component reference record and returns its database-reference
/// index.
fn parse_component_reference(payload: View<'_>, version: u8) -> Result<u32, CodecError> {
    let mut cursor = Cursor::new(payload);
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
        .remaining("component reference suffix")?
        .window()
        .is_empty()
    {
        return Err(CodecError::Malformed(
            "Inventor component reference record has trailing bytes".into(),
        ));
    }
    Ok(index)
}

/// Reads a component instance record. The reference index stays unresolved.
fn parse_component_instance(
    payload: View<'_>,
    version: u8,
) -> Result<ComponentInstance, CodecError> {
    let mut cursor = Cursor::new(payload);
    cursor.u32("component instance header value")?;
    let header_id = cursor.u16("component instance header id")?;
    cursor.version_word(
        stores_version_words(version),
        "component instance version word",
    )?;
    let component_reference = cursor.u32("component instance component reference")?;
    cursor.u32("component instance state")?;
    cursor.transform()?;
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
        .remaining("component instance suffix")?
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
    let mut cursor = Cursor::new(payload);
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
    require(
        cursor.u32("occurrence relation-list marker")?,
        0x3000_0002,
        "occurrence relation-list marker",
    )?;
    require(
        cursor.u32("occurrence relation-list count")?,
        0,
        "occurrence relation-list count",
    )?;
    cursor.version_word(words, "occurrence ordinal-key version word")?;
    let ordinal_key = cursor.u32("occurrence ordinal key")?;
    require(
        cursor.u32("occurrence related-list marker")?,
        0x3000_0002,
        "occurrence related-list marker",
    )?;
    let related_count = cursor.count32("occurrence related-list count", 65_536)?;
    let mut related_references = Vec::new();
    if related_count != 0 {
        cursor.u32("occurrence related-list metadata")?;
        cursor.u32("occurrence related-list metadata")?;
        for _ in 0..related_count {
            related_references.push(cursor.u32("occurrence related reference")?);
        }
    }
    let child_reference = cursor.u32("occurrence child reference")?;
    require(
        u32::from(cursor.u16("occurrence identity mode")?),
        0x0200,
        "occurrence identity mode",
    )?;
    let occurrence_id = cursor.u32("occurrence id")?;
    let label = cursor.utf16(ctx, "occurrence record label", 256)?;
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
    if !cursor.remaining("occurrence suffix")?.window().is_empty() {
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
    let mut cursor = Cursor::new(payload);
    let _header_value = cursor.u32("placement header value")?;
    let header_id = cursor.u16("placement header id")?;
    cursor.version_word(words, "placement header version word")?;
    let owner_reference = cursor.u32("placement owner reference")?;
    let attribute_reference = cursor.u32("placement attribute reference")?;
    let state = cursor.u8("placement state")?;
    cursor.version_word(words, "placement transform version word")?;
    let (transform_prefix, transform) = cursor.transform()?;
    if stores_component_instances(version) {
        let graphics_index = cursor.u32("placement graphics index")?;
        cursor.u32("placement graphics value")?;
        cursor.u32("placement graphics value")?;
        let object_reference = cursor.u32("placement object reference")?;
        let occurrence_id = cursor.u32("placement occurrence id")?;
        let suffix = cursor.remaining("placement suffix")?;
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
    let label = cursor.utf16(ctx, "placement record label", 256)?;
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
        let offset = cursor.payload_offset("placement graphics offset")?;
        require(
            cursor.u32("placement graphics offset")?,
            offset,
            "placement graphics offset",
        )?;
    }
    let graphics_index = cursor.u32("placement graphics index")?;
    let object_reference = cursor.u32("placement object reference")?;
    let repeated_occurrence_id = cursor.u32("placement repeated occurrence id")?;
    require(
        repeated_occurrence_id,
        occurrence_id,
        "placement repeated occurrence id",
    )?;
    let suffix = cursor.remaining("placement suffix")?;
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
    let mut cursor = Cursor::new(payload);
    let _header_value = cursor.u32("design-view representation header value")?;
    let _kind = cursor.u16("design-view representation kind")?;
    cursor.version_word(
        stores_version_words(version),
        "design-view representation version word",
    )?;
    let name = cursor.utf16(ctx, "design-view representation name", 65_536)?;
    require(
        u32::from(cursor.u16("design-view representation member-list marker")?),
        2,
        "design-view representation member-list marker",
    )?;
    require(
        u32::from(cursor.u16("design-view representation member-list signature")?),
        0x3000,
        "design-view representation member-list signature",
    )?;
    let member_count = cursor.count32("design-view representation member count", 65_536)?;
    let mut member_references = Vec::new();
    if member_count != 0 {
        cursor.u32("design-view representation member-list metadata")?;
        cursor.u32("design-view representation member-list metadata")?;
        cursor.require_words(member_count, "design-view representation members")?;
        for _ in 0..member_count {
            member_references.push(cursor.u32("design-view representation member reference")?);
        }
    }
    let suffix = cursor.remaining("design-view representation suffix")?;
    Ok(DesignViewRepresentation {
        segment_token: String::new(),
        record_ordinal: 0,
        name,
        member_references,
        suffix,
    })
}

/// Reads a visibility-off record. The record stores its occurrence path as a
/// reference to an occurrence-path node when the segment does not store the key
/// list inline.
fn parse_visibility_off<'a>(
    payload: View<'a>,
    version: u8,
    paths: &HashMap<u32, (Vec<u32>, View<'a>)>,
    positions: Option<&RecordReferenceTargets>,
    token: &str,
) -> Result<DesignViewVisibilityOff<'a>, CodecError> {
    let mut cursor = Cursor::new(payload);
    let _header_value = cursor.u32("design-view visibility header value")?;
    let _kind = cursor.u16("design-view visibility kind")?;
    cursor.version_word(
        stores_version_words(version),
        "design-view visibility version word",
    )?;
    let after_header = cursor.source;
    let marker = cursor.u16("design-view visibility member-list marker")?;
    if marker != 2 {
        let mut cursor = Cursor::new(after_header);
        let reference = cursor.u32("design-view visibility path reference")?;
        let value = cursor.state_byte("design-view visibility value")?;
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
        let suffix = cursor.remaining("design-view visibility suffix")?;
        return Ok(DesignViewVisibilityOff {
            segment_token: String::new(),
            record_ordinal: 0,
            occurrence_path,
            value,
            path_tail,
            suffix,
        });
    }
    require(
        u32::from(cursor.u16("design-view visibility member-list signature")?),
        0x3000,
        "design-view visibility member-list signature",
    )?;
    let member_count = cursor.count32("design-view visibility member count", 65_536)?;
    if member_count == 0 {
        return Err(CodecError::malformed(
            "Inventor design-view visibility record names no occurrence",
        ));
    }
    cursor.u32("design-view visibility member-list metadata")?;
    cursor.u32("design-view visibility member-list metadata")?;
    cursor.require_words(member_count, "design-view visibility occurrence path")?;
    let mut occurrence_path = Vec::new();
    for _ in 0..member_count {
        occurrence_path.push(cursor.u32("design-view visibility occurrence key")?);
    }
    let value = cursor.state_byte("design-view visibility value")?;
    let suffix = cursor.remaining("design-view visibility suffix")?;
    Ok(DesignViewVisibilityOff {
        segment_token: String::new(),
        record_ordinal: 0,
        occurrence_path,
        value,
        path_tail: View::over_retained(&[]),
        suffix,
    })
}

/// Reads the key list and the trailing bytes of an occurrence-path record.
fn parse_occurrence_path(
    payload: View<'_>,
    version: u8,
) -> Result<(Vec<u32>, View<'_>), CodecError> {
    let mut cursor = Cursor::new(payload);
    cursor.u32("occurrence path header value")?;
    cursor.u16("occurrence path header id")?;
    cursor.version_word(
        stores_version_words(version),
        "occurrence path version word",
    )?;
    require(
        u32::from(cursor.u16("occurrence path list marker")?),
        2,
        "occurrence path list marker",
    )?;
    require(
        u32::from(cursor.u16("occurrence path list signature")?),
        0x3000,
        "occurrence path list signature",
    )?;
    let key_count = cursor.count32("occurrence path key count", 65_536)?;
    if key_count == 0 {
        return Err(CodecError::malformed(
            "Inventor occurrence path record names no occurrence",
        ));
    }
    cursor.u32("occurrence path list metadata")?;
    cursor.u32("occurrence path list metadata")?;
    cursor.require_words(key_count, "occurrence path keys")?;
    let mut keys = Vec::new();
    for _ in 0..key_count {
        keys.push(cursor.u32("occurrence path key")?);
    }
    let tail = cursor.remaining("occurrence path tail")?;
    Ok((keys, tail))
}

fn parse_grounding(payload: View<'_>, version: u8) -> Result<OccurrenceGrounding<'_>, CodecError> {
    let words = stores_version_words(version);
    let mut cursor = Cursor::new(payload);
    let header_value = cursor.u32("occurrence grounding header value")?;
    let header_id = cursor.u16("occurrence grounding header id")?;
    cursor.version_word(words, "occurrence grounding header version word")?;
    let next_reference = cursor.u32("occurrence grounding next reference")?;
    let flags = cursor.u32("occurrence grounding flags")?;
    cursor.version_word(words, "occurrence grounding flags version word")?;
    let suffix = cursor.remaining("occurrence grounding suffix")?;
    let placement_key = if version == 10 && suffix.remaining() >= 2 * std::mem::size_of::<u32>() {
        let mut fields = Cursor::new(suffix);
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

struct Cursor<'a> {
    source: View<'a>,
}

impl<'a> Cursor<'a> {
    const fn new(source: View<'a>) -> Self {
        Self { source }
    }

    fn u8(&mut self, field: &'static str) -> Result<u8, CodecError> {
        crate::reader::u8(&mut self.source, field)
    }

    fn u16(&mut self, field: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.source, field)
    }

    fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.source, field)
    }

    fn i32(&mut self, field: &'static str) -> Result<i32, CodecError> {
        crate::reader::i32(&mut self.source, field)
    }

    /// Reads one u32 version word when the segment version stores it.
    fn version_word(&mut self, stored: bool, field: &'static str) -> Result<(), CodecError> {
        if stored {
            self.u32(field)?;
        }
        Ok(())
    }

    /// Skips `len` bytes.
    fn skip(&mut self, len: usize, field: &'static str) -> Result<(), CodecError> {
        self.source
            .skip(len)
            .ok_or_else(|| CodecError::malformed(format_args!("truncated Inventor {field}")))
    }

    /// The offset of the next unread byte from the start of the record payload.
    fn payload_offset(&self, field: &'static str) -> Result<u32, CodecError> {
        self.source
            .position()
            .checked_sub(self.source.start())
            .and_then(|offset| u32::try_from(offset).ok())
            .ok_or_else(|| CodecError::malformed(format_args!("Inventor {field} is out of range")))
    }

    /// Reads the state byte that a design-view record stores for an item.
    fn state_byte(&mut self, field: &'static str) -> Result<u8, CodecError> {
        let value = self.u8(field)?;
        if value > 1 {
            return Err(CodecError::malformed(format_args!(
                "Inventor {field} is {value}, expected 0 or 1"
            )));
        }
        Ok(value)
    }

    fn count32(&mut self, field: &'static str, maximum: usize) -> Result<usize, CodecError> {
        let value = usize::try_from(self.u32(field)?)
            .map_err(|_| CodecError::malformed(format_args!("Inventor {field} is too large")))?;
        if value > maximum {
            return Err(CodecError::malformed(format_args!(
                "Inventor {field} value {value} exceeds {maximum}"
            )));
        }
        Ok(value)
    }

    fn require_words(&self, count: usize, field: &'static str) -> Result<(), CodecError> {
        self.source
            .counted(cadmpeg_core::decode::u64_from_index(count), 4)
            .ok_or_else(|| CodecError::malformed(format_args!("truncated Inventor {field}")))?;
        Ok(())
    }

    fn utf16(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
        maximum: usize,
    ) -> Result<String, CodecError> {
        let count = self.count32(field, maximum)?;
        crate::reader::utf16_text(
            ctx,
            &mut self.source,
            count,
            field,
            "retain Inventor assembly string",
        )
    }

    fn transform(&mut self) -> Result<(bool, CompactMatrix), CodecError> {
        let mut peek = self.source;
        let prefixed = peek.u32_le() == Some(0x0000_0203);
        if prefixed {
            self.source.skip(4).ok_or_else(|| {
                CodecError::Malformed("truncated Inventor placement transform prefix".into())
            })?;
        }
        let set = self.u16("placement transform set mask")?;
        let zero = self.u16("placement transform zero mask")?;
        let matrix = CompactMatrix::try_new(set, zero, |index| {
            let value = self.source.req_f64_le()?;
            cadmpeg_ir::scalar::FiniteReal::new(value).ok_or_else(|| {
                CodecError::malformed(format_args!("compact matrix[{index}] is not finite"))
            })
        })?;
        Ok((prefixed, matrix))
    }

    fn remaining(&mut self, field: &'static str) -> Result<View<'a>, CodecError> {
        let view = self
            .source
            .child(self.source.position(), self.source.end())
            .ok_or_else(|| {
                CodecError::malformed(format_args!("Inventor {field} range is invalid"))
            })?;
        self.source.seek(self.source.end()).ok_or_else(|| {
            CodecError::malformed(format_args!("Inventor {field} range is invalid"))
        })?;
        Ok(view)
    }
}

#[cfg(test)]
mod tests {
    use crate::container::InventorContainer;
    use crate::rse::{RecordFrameState, RecordReferenceTargets, SegmentBulkState, SegmentKind};
    use crate::test_support::test_fixtures::primary_envelope_fixture;
    use crate::test_support::test_fixtures::push_u16;
    use crate::test_support::test_fixtures::push_u32;
    use crate::test_support::test_fixtures::push_utf16;
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension, View};
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::products::{ExternalDocument, Occurrence, Storage};

    use super::{
        inventory, parse_design_view_representation, parse_grounding, parse_occurrence,
        parse_occurrence_path, parse_placement, parse_visibility_off,
        DESIGN_VIEW_REPRESENTATION_TYPE, OCCURRENCE_GROUNDING_TYPE, OCCURRENCE_TYPE,
        PLACEMENT_TYPE_CA, VISIBILITY_OFF_TYPE,
    };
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
    use std::collections::HashMap;
    use std::num::NonZeroUsize;

    mod visibility;

    #[test]
    fn assembly_utf16_text_decodes_and_advances() {
        let bytes = [1, 0, 0, 0, 0, 8];
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("test root fits input admission");
        let mut cursor = super::Cursor::new(root);
        assert_eq!(
            cursor.utf16(&ctx, "label", 256).expect("one UTF-16 unit"),
            "ࠀ"
        );
        assert_eq!(cursor.source.position(), bytes.len());
    }

    /// The document that the definition an occurrence places names.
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

    #[test]
    fn occurrence_projection_emits_the_resolved_occurrence() {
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
        occurrences: usize,
        placements: usize,
        representations: usize,
        visibility_off: usize,
        groundings: usize,
        issues: Vec<crate::record_issue::RecordIssue>,
    }

    fn inventory_with_record(
        kind: SegmentKind,
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
    ) -> Result<InventoryCounts, CodecError> {
        let bytes = primary_envelope_fixture();
        let payload = payload.to_vec();
        let arena = DecodeArena::new();
        let (setup_ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let mut container = InventorContainer::open(&setup_ctx, source).expect("framed envelope");
        let segment = &mut container.rse.segments[0];
        segment.kind = kind;
        let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
            panic!("framed bulk fixture");
        };
        let RecordFrameState::Framed(table) = &mut bulk.records else {
            panic!("framed record fixture");
        };
        table.records[0].type_id = type_id;
        table.records[0].payload = View::over_retained(&payload);
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("input view");
        let result = inventory(&ctx, &container.rse)?;
        Ok(InventoryCounts {
            occurrences: result.occurrences.len(),
            placements: result.placements.len(),
            representations: result.representations.len(),
            visibility_off: result.visibility_off.len(),
            groundings: result.groundings.len(),
            issues: result.issues,
        })
    }

    #[test]
    fn assembly_record_forms_are_admitted() {
        for (kind, type_id, payload, _) in [
            (
                SegmentKind::AmDc,
                OCCURRENCE_TYPE,
                occurrence_fixture(7, &[]),
                "admit Inventor assembly occurrence record",
            ),
            (
                SegmentKind::AmGraphics,
                PLACEMENT_TYPE_CA,
                placement_fixture(7, false, 0x8421, 0x7bde, &[]),
                "admit Inventor assembly placement record",
            ),
            (
                SegmentKind::DesignView,
                DESIGN_VIEW_REPRESENTATION_TYPE,
                design_view_representation_fixture("Default", &[0x8000_0003]),
                "admit Inventor design-view representation record",
            ),
            (
                SegmentKind::DesignView,
                VISIBILITY_OFF_TYPE,
                visibility_off_fixture(2),
                "admit Inventor design-view visibility record",
            ),
            (
                SegmentKind::AmDc,
                OCCURRENCE_GROUNDING_TYPE,
                grounding_fixture(0x0200_0000),
                "admit Inventor occurrence grounding record",
            ),
        ] {
            let admitted =
                inventory_with_record(kind.clone(), type_id, &payload, DecodePolicy::service())
                    .expect("assembly record is admitted");
            assert_eq!(
                admitted.occurrences
                    + admitted.placements
                    + admitted.representations
                    + admitted.visibility_off
                    + admitted.groundings,
                1
            );
            assert!(admitted.issues.is_empty());
        }
    }

    #[test]
    fn assembly_related_references_are_admitted() {
        let payload = occurrence_fixture(7, &[8]);
        assert_eq!(
            inventory_with_record(
                SegmentKind::AmDc,
                OCCURRENCE_TYPE,
                &payload,
                DecodePolicy::service()
            )
            .expect("related reference is admitted")
            .occurrences,
            1
        );
    }

    #[test]
    fn assembly_parse_issue_is_recorded() {
        assert_eq!(
            inventory_with_record(
                SegmentKind::AmDc,
                OCCURRENCE_TYPE,
                &[],
                DecodePolicy::service()
            )
            .expect("truncated occurrence becomes an issue")
            .issues
            .len(),
            1
        );
    }

    #[test]
    fn assembly_parse_issue_refuses_entity_limit_before_push() {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        assert!(matches!(
            inventory_with_record(SegmentKind::AmDc, OCCURRENCE_TYPE, &[], policy),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "admit Inventor assembly issue"
        ));
        assert_eq!(
            inventory_with_record(
                SegmentKind::AmDc,
                OCCURRENCE_TYPE,
                &[],
                DecodePolicy::service()
            )
            .expect("build the record inventory")
            .issues
            .len(),
            1
        );
    }

    #[test]
    fn frames_occurrence_identity_and_variable_related_references() {
        for related in [Vec::new(), vec![0x8000_0008]] {
            let bytes = occurrence_fixture(42, &related);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic occurrence fits policy");
            let occurrence = parse_occurrence(&ctx, root, 22).expect("synthetic occurrence parses");
            assert_eq!(occurrence.occurrence_id, 42);
            assert_eq!(occurrence.related_references, related);
            assert_eq!(occurrence.header_value, 6);
        }
    }

    #[test]
    fn a_segment_version_28_occurrence_stores_a_zero_after_its_flags() {
        let mut bytes = occurrence_fixture(42, &[]);
        bytes.splice(14..14, 0u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        let occurrence = parse_occurrence(&ctx, root, 28).expect("version 28 occurrence parses");
        assert_eq!(occurrence.occurrence_id, 42);
        bytes[14] = 1;
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence fits policy");
        assert!(parse_occurrence(&ctx, root, 28).is_err());
    }

    #[test]
    fn expands_compact_identity_and_translation_placements() {
        let identity = placement_fixture(7, false, 0x8421, 0x7bde, &[]);
        let translated = placement_fixture(8, true, 0x8124, 0x7657, &[1.0, 2.0, 3.0]);
        for (bytes, expected, prefixed) in [
            (identity, [0.0; 3], false),
            (translated, [1.0, 2.0, 3.0], true),
        ] {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic placement fits policy");
            let placement = parse_placement(&ctx, root, 22).expect("synthetic placement parses");
            assert_eq!(placement.transform_prefix, prefixed);
            assert_eq!(placement.transform.rows()[0][3], expected[0]);
            assert_eq!(placement.transform.rows()[1][3], expected[1]);
            assert_eq!(placement.transform.rows()[2][3], expected[2]);
            assert_eq!(placement.transform.rows()[3][3], 1.0);
        }

        let rotation = placement_fixture(9, false, 0x8412, 0x7bef, &[]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&rotation, &arena, &DecodePolicy::default())
                .expect("synthetic rotation fits policy");
        let placement = parse_placement(&ctx, root, 22).expect("synthetic rotation parses");
        assert_eq!(placement.transform.rows()[0][1], -1.0);
        assert_eq!(placement.transform.rows()[1][0], 1.0);
    }

    #[test]
    fn placement_accepts_nonzero_header_value() {
        for header_value in [1_u32, 2, 3] {
            let mut bytes = placement_fixture(11, true, 0x8124, 0x7657, &[1.0, 2.0, 3.0]);
            bytes[0..4].copy_from_slice(&header_value.to_le_bytes());
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic placement fits policy");
            let placement =
                parse_placement(&ctx, root, 22).expect("placement with nonzero header value");
            assert_eq!(placement.header_id, 0xa2);
            assert_eq!(placement.occurrence_id, 11);
            assert_eq!(placement.transform.rows()[0][3], 1.0);
            assert_eq!(placement.transform.rows()[1][3], 2.0);
            assert_eq!(placement.transform.rows()[2][3], 3.0);
        }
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

        // A reference whose document identifier differs from the occurrence's
        // first-section identifier, or no reference with the `reference_id`,
        // leaves the occurrence unresolved.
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
    fn an_external_prototype_keeps_its_path_and_document_id() {
        let reference = external_reference_with_document_id(
            4,
            "components/part.ipt",
            [0, 0],
            &fixture_document_id(4),
        );
        let projection = project_under_service(
            &[ufrx_occurrence(4, 7, 0)],
            &[reference],
            &[assembly_occurrence(7)],
            &[assembly_placement(7)],
        );

        let [projected] = projection.occurrences.as_slice() else {
            panic!("one occurrence must be projected");
        };
        // The document keeps every identity the reference records (§8.1).
        let document = prototype_document(&projection, projected);
        assert_eq!(
            document.path.as_ref().map(NonBlankString::as_str),
            Some("components/part.ipt")
        );
        assert_eq!(
            document.document_id.as_ref().map(NonBlankString::as_str),
            Some(fixture_document_id(4).as_str())
        );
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
            let projection = project_under_service_full(
                &[ufrx_occurrence(4, 7, 0)],
                &[external_reference(4, "part.ipt", [0, 0])],
                &[occurrence],
                &[assembly_placement(7)],
                super::OccurrenceStates {
                    record_ordinals: Some(&every_record_stored()),
                    active_design_view: Some("Default"),
                    representations: std::slice::from_ref(&representation),
                    visibility_off: if hidden {
                        std::slice::from_ref(&visibility)
                    } else {
                        &[]
                    },
                    groundings: &[grounding_record(8, 0x0000_0300)],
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
    fn suppressed_grounded_occurrence_without_placement_is_grounded() {
        let mut occurrence = assembly_occurrence(7);
        occurrence.related_references = vec![0x8000_0009];
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[occurrence],
            &[],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                groundings: &[grounding_record(8, 0x0200_0300)],
                ..Default::default()
            },
        );
        assert_eq!(projection.occurrences[0].suppressed, Some(true));
        assert_eq!(projection.occurrences[0].transform, None);
        assert_eq!(
            projection.grounded,
            std::collections::BTreeSet::from([projection.occurrences[0].id.clone()])
        );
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

    #[test]
    fn reports_active_occurrence_without_placement() {
        let projection = project_under_service(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7)],
            &[],
        );

        assert!(projection.occurrences.is_empty());
        assert_eq!(
            projection.unresolved_placements,
            BTreeMap::from([(super::UnresolvedCause::Placement, NonZeroUsize::MIN)])
        );
    }

    /// The synthetic document identifier of external reference `reference_id`.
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

    /// A `UFRxDoc` occurrence of external reference `reference_id` whose
    /// `AmDc`/`AmGraphics` key is `occurrence_id`.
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
            header_name: None,
            prototype_document_id: Some(fixture_document(reference_id).into()),
            component_name: Some("part".into()),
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

    fn occurrence_fixture(occurrence_id: u32, related: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 6);
        push_u16(&mut bytes, 31);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0x0200);
        push_u32(&mut bytes, 0x8000_0003);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, u32::MAX);
        push_u32(&mut bytes, u32::MAX);
        push_u32(&mut bytes, 0x3000_0002);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 5);
        push_u32(&mut bytes, 0x3000_0002);
        push_u32(
            &mut bytes,
            u32::try_from(related.len()).expect("fixture value fits u32"),
        );
        if !related.is_empty() {
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            for reference in related {
                push_u32(&mut bytes, *reference);
            }
        }
        push_u32(&mut bytes, 0x8000_004c);
        push_u16(&mut bytes, 0x0200);
        push_u32(&mut bytes, occurrence_id);
        push_utf16(&mut bytes, "DCx");
        push_u16(&mut bytes, 1);
        bytes
    }

    fn placement_fixture(
        occurrence_id: u32,
        prefixed: bool,
        set: u16,
        zero: u16,
        values: &[f64],
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0xa2);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        bytes.push(1);
        if prefixed {
            push_u32(&mut bytes, 0x0000_0203);
        }
        push_u16(&mut bytes, set);
        push_u16(&mut bytes, zero);
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0);
        bytes.push(7);
        push_u32(&mut bytes, occurrence_id);
        push_utf16(&mut bytes, "GRx");
        push_u16(&mut bytes, 1);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 0x8000_000b);
        push_u32(&mut bytes, occurrence_id);
        bytes.extend_from_slice(&[0; 48]);
        bytes
    }

    fn design_view_representation_fixture(name: &str, members: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 2);
        push_utf16(&mut bytes, name);
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 0x3000);
        push_u32(
            &mut bytes,
            u32::try_from(members.len()).expect("fixture value fits u32"),
        );
        if !members.is_empty() {
            push_u32(
                &mut bytes,
                u32::try_from(members.len()).expect("fixture value fits u32"),
            );
            push_u32(&mut bytes, 0x10);
            for member in members {
                push_u32(&mut bytes, *member);
            }
        }
        bytes
    }

    fn visibility_off_fixture(occurrence_key: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 5);
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 0x3000);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 7);
        push_u32(&mut bytes, 8);
        push_u32(&mut bytes, occurrence_key);
        bytes.push(0);
        bytes
    }

    fn grounding_fixture(flags: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0x24);
        push_u32(&mut bytes, 0x8000_001c);
        push_u32(&mut bytes, flags);
        bytes.extend_from_slice(&[0; 28]);
        bytes
    }

    #[test]
    fn design_view_representation_names_its_members() {
        let bytes = design_view_representation_fixture("Default", &[0x8000_0003, 0x8000_0004]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic representation fits policy");
        let representation =
            parse_design_view_representation(&ctx, root, 22).expect("representation parses");
        assert_eq!(representation.name, "Default");
        assert_eq!(
            representation.member_references,
            vec![0x8000_0003, 0x8000_0004]
        );
    }

    #[test]
    fn design_view_representation_without_members_has_no_suffix() {
        let bytes = design_view_representation_fixture("Master", &[]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic representation fits policy");
        let representation =
            parse_design_view_representation(&ctx, root, 22).expect("representation parses");
        assert_eq!(representation.name, "Master");
        assert!(representation.member_references.is_empty());
        assert!(representation.suffix.window().is_empty());
    }

    #[test]
    fn visibility_off_state_names_an_occurrence_key_path() {
        let bytes = visibility_off_fixture(2);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic visibility state fits policy");
        let state = parse_visibility_off(root, 22, &HashMap::new(), None, "synthetic")
            .expect("visibility state parses");
        assert_eq!(state.occurrence_path, vec![2]);

        let mut truncated = visibility_off_fixture(2);
        truncated.truncate(14);
        let (_, root) =
            DecodeContext::from_root_bytes(&truncated, &arena, &DecodePolicy::default())
                .expect("truncated visibility state fits policy");
        assert!(parse_visibility_off(root, 22, &HashMap::new(), None, "synthetic").is_err());
    }

    #[test]
    fn a_segment_version_15_visibility_off_references_an_occurrence_path() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0x0c);
        push_u32(&mut bytes, 0x8000_0005);
        bytes.push(0);
        let arena = DecodeArena::new();
        let mut paths = HashMap::new();
        paths.insert(4u32, (vec![87u32], View::over_retained(&[])));
        let mut positions = RecordReferenceTargets::default();
        positions.count_segment("synthetic", [0u32, 1, 2, 3, 4]);
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic visibility state fits policy");
        let state = parse_visibility_off(root, 15, &paths, Some(&positions), "synthetic")
            .expect("version 15 visibility state parses");
        assert_eq!(state.occurrence_path, vec![87]);
        assert_eq!(state.value, 0);
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic visibility state fits policy");
        assert!(parse_visibility_off(root, 14, &paths, Some(&positions), "synthetic").is_err());
    }

    #[test]
    fn a_segment_version_15_occurrence_path_stores_no_version_word() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0x0d);
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 0x3000);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 87);
        bytes.extend_from_slice(&[0x03, 0x02, 0x00, 0x00]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence path fits policy");
        let (keys, tail) = parse_occurrence_path(root, 15).expect("version 15 path parses");
        assert_eq!(keys, vec![87]);
        assert_eq!(tail.window(), &[0x03, 0x02, 0x00, 0x00]);
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic occurrence path fits policy");
        assert!(parse_occurrence_path(root, 14).is_err());
    }

    #[test]
    fn visibility_off_state_without_a_key_is_refused() {
        let mut bytes = visibility_off_fixture(2);
        bytes[10..14].copy_from_slice(&0u32.to_le_bytes());
        bytes.truncate(15);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("empty visibility state fits policy");
        assert!(parse_visibility_off(root, 22, &HashMap::new(), None, "synthetic").is_err());
    }

    #[test]
    fn visibility_off_state_keeps_a_nested_key_path() {
        let mut bytes = visibility_off_fixture(2);
        bytes[10..14].copy_from_slice(&2u32.to_le_bytes());
        bytes.splice(26..26, 9u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("nested visibility state fits policy");
        let state = parse_visibility_off(root, 22, &HashMap::new(), None, "synthetic")
            .expect("nested path parses");
        assert_eq!(state.occurrence_path, vec![2, 9]);
    }

    #[test]
    fn visibility_path_preserves_order_and_opaque_suffix() {
        let mut bytes = visibility_off_fixture(17);
        bytes[10..14].copy_from_slice(&3u32.to_le_bytes());
        bytes.splice(26..26, [4u32.to_le_bytes(), 29u32.to_le_bytes()].concat());
        bytes.extend_from_slice(&[0xa5, 0x5a, 0x71]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic visibility state fits policy");
        let state = parse_visibility_off(root, 22, &HashMap::new(), None, "synthetic")
            .expect("path and suffix parse");
        assert_eq!(state.occurrence_path, vec![17, 4, 29]);
        assert_eq!(state.suffix.window(), &[0xa5, 0x5a, 0x71]);
        for end in 22..35 {
            let (_, root) =
                DecodeContext::from_root_bytes(&bytes[..end], &arena, &DecodePolicy::default())
                    .expect("truncated state fits policy");
            assert!(parse_visibility_off(root, 22, &HashMap::new(), None, "synthetic").is_err());
        }
    }

    #[test]
    fn representation_preserves_opaque_suffix_after_members() {
        let mut bytes = design_view_representation_fixture("Synthetic", &[0x8000_0007]);
        bytes.extend_from_slice(&[0xa5, 0x5a, 0x71]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic representation fits policy");
        let state =
            parse_design_view_representation(&ctx, root, 22).expect("members and suffix parse");
        assert_eq!(state.member_references, vec![0x8000_0007]);
        assert_eq!(state.suffix.window(), &[0xa5, 0x5a, 0x71]);
    }

    #[test]
    fn grounding_flags_carry_the_grounded_bit() {
        for (flags, grounded) in [
            (0x0200_0000, true),
            (0x0200_0200, true),
            (0x0000_0200, false),
            (0, false),
        ] {
            let bytes = grounding_fixture(flags);
            let arena = DecodeArena::new();
            let (_, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic grounding fits policy");
            let grounding = parse_grounding(root, 22).expect("grounding parses");
            assert_eq!(grounding.flags & super::GROUNDED_FLAGS_BIT != 0, grounded);
            assert_eq!(grounding.suffix.window().len(), 28);
        }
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
        let ufrx = [ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)];
        let reference = external_reference(4, "part.ipt", [0, 0]);
        let occurrences = [assembly_occurrence(7), assembly_occurrence(8)];
        let placements = [assembly_placement(7), assembly_placement(8)];
        let representations = [design_view_representation_record(
            "Default",
            1,
            &[0x8000_0003],
        )];
        let visibility = [visibility_off_record(2, &[8])];

        let projection = project_under_service_full(
            &ufrx,
            &[reference],
            &occurrences,
            &placements,
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                active_design_view: Some("Default"),
                representations: &representations,
                visibility_off: &visibility,
                ..Default::default()
            },
        );

        assert!(projection.unresolved_placements.is_empty());
        assert!(projection.grounded.is_empty());
        assert_eq!(projection.occurrences.len(), 2);
        assert_eq!(projection.occurrences[0].visible, None);
        assert_eq!(projection.occurrences[1].visible, Some(false));
    }

    #[test]
    fn visibility_needs_the_active_design_view() {
        let ufrx = [ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)];
        let reference = external_reference(4, "part.ipt", [0, 0]);
        let occurrences = [assembly_occurrence(7), assembly_occurrence(8)];
        let placements = [assembly_placement(7), assembly_placement(8)];
        let representations = [design_view_representation_record(
            "Default",
            1,
            &[0x8000_0003],
        )];
        let visibility = [visibility_off_record(2, &[8])];

        for active in [None, Some("Other")] {
            let projection = project_under_service_full(
                &ufrx,
                std::slice::from_ref(&reference),
                &occurrences,
                &placements,
                super::OccurrenceStates {
                    record_ordinals: Some(&every_record_stored()),
                    active_design_view: active,
                    representations: &representations,
                    visibility_off: &visibility,
                    ..Default::default()
                },
            );
            assert!(projection.unresolved_placements.is_empty());
            assert_eq!(projection.occurrences.len(), 2);
            assert_eq!(projection.occurrences[0].visible, None);
            assert_eq!(projection.occurrences[1].visible, None);
        }
    }

    #[test]
    fn grounded_occurrence_is_recorded_as_grounded() {
        let mut occurrence = assembly_occurrence(7);
        occurrence.related_references = vec![0x8000_0009];
        let grounding = grounding_record(8, 0x0200_0200);

        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[occurrence],
            &[assembly_placement(7)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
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
    fn ungrounded_occurrence_is_not_grounded() {
        let mut occurrence = assembly_occurrence(7);
        occurrence.related_references = vec![0x8000_0009];

        for flags in [0x0000_0200, 0] {
            let projection = project_under_service_full(
                &[ufrx_occurrence(4, 7, 0)],
                &[external_reference(4, "part.ipt", [0, 0])],
                std::slice::from_ref(&occurrence),
                &[assembly_placement(7)],
                super::OccurrenceStates {
                    record_ordinals: Some(&every_record_stored()),
                    groundings: &[grounding_record(8, flags)],
                    ..Default::default()
                },
            );
            assert!(projection.unresolved_placements.is_empty());
            assert_eq!(projection.occurrences.len(), 1);
            assert!(projection.grounded.is_empty());
        }
    }

    #[test]
    fn grounding_without_occurrence_join_emits_no_joint() {
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7)],
            &[assembly_placement(7)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                groundings: &[grounding_record(9, 0x0200_0200)],
                ..Default::default()
            },
        );
        assert!(projection.unresolved_placements.is_empty());
        assert_eq!(projection.occurrences.len(), 1);
        assert!(projection.grounded.is_empty());
    }

    #[test]
    fn a_nested_key_path_hides_no_root_occurrence() {
        let ufrx = [ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)];
        let projection = project_under_service_full(
            &ufrx,
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7), assembly_occurrence(8)],
            &[assembly_placement(7), assembly_placement(8)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                active_design_view: Some("Default"),
                representations: &[design_view_representation_record(
                    "Default",
                    1,
                    &[0x8000_0003],
                )],
                visibility_off: &[visibility_off_record(2, &[2, 9])],
                ..Default::default()
            },
        );
        assert_eq!(projection.occurrences.len(), 2);
        assert!(projection.occurrences.iter().all(|o| o.visible.is_none()));
        assert_eq!(projection.nested_hidden, 1);
    }

    #[test]
    fn a_state_record_outside_the_active_member_list_hides_nothing() {
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7), assembly_occurrence(8)],
            &[assembly_placement(7), assembly_placement(8)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                active_design_view: Some("Default"),
                representations: &[design_view_representation_record(
                    "Default",
                    1,
                    &[0x8000_0003],
                )],
                visibility_off: &[visibility_off_record(4, &[2])],
                ..Default::default()
            },
        );
        assert!(projection.occurrences.iter().all(|o| o.visible.is_none()));
    }

    #[test]
    fn two_representations_with_the_active_name_hide_nothing() {
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7), assembly_occurrence(8)],
            &[assembly_placement(7), assembly_placement(8)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                active_design_view: Some("Default"),
                representations: &[
                    design_view_representation_record("Default", 1, &[0x8000_0003]),
                    design_view_representation_record("Default", 2, &[0x8000_0003]),
                ],
                visibility_off: &[visibility_off_record(2, &[2])],
                ..Default::default()
            },
        );
        assert!(projection.occurrences.iter().all(|o| o.visible.is_none()));
    }

    #[test]
    fn a_hidden_occurrence_without_a_placement_stays_unresolved() {
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7)],
            &[],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                active_design_view: Some("Default"),
                representations: &[design_view_representation_record(
                    "Default",
                    1,
                    &[0x8000_0003],
                )],
                visibility_off: &[visibility_off_record(2, &[7])],
                ..Default::default()
            },
        );
        assert!(projection.occurrences.is_empty());
        assert_eq!(
            projection.unresolved_placements,
            BTreeMap::from([(super::UnresolvedCause::Placement, NonZeroUsize::MIN)])
        );
    }

    #[test]
    fn grounding_joins_only_through_related_references() {
        let mut occurrence = assembly_occurrence(7);
        occurrence.child_reference = 0x8000_0009;
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[occurrence],
            &[assembly_placement(7)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                groundings: &[grounding_record(8, 0x0200_0200)],
                ..Default::default()
            },
        );
        assert!(projection.grounded.is_empty());
    }

    #[test]
    fn the_hide_applies_only_in_the_view_that_lists_it() {
        let ufrx = [ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)];
        let occurrences = [assembly_occurrence(7), assembly_occurrence(8)];
        let placements = [assembly_placement(7), assembly_placement(8)];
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
            let projection = project_under_service_full(
                &ufrx,
                &[external_reference(4, "part.ipt", [0, 0])],
                &occurrences,
                &placements,
                super::OccurrenceStates {
                    record_ordinals: Some(&every_record_stored()),
                    active_design_view: active,
                    representations: &representations,
                    visibility_off: &visibility,
                    ..Default::default()
                },
            );
            let visible: Vec<_> = projection.occurrences.iter().map(|o| o.visible).collect();
            assert_eq!(visible, hidden, "active view {active:?}");
        }
    }

    #[test]
    fn visibility_off_state_retains_bytes_after_its_trailer() {
        let mut bytes = visibility_off_fixture(2);
        bytes.extend_from_slice(&[7, 8, 9]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("extended visibility state fits policy");
        let state = parse_visibility_off(root, 22, &HashMap::new(), None, "synthetic")
            .expect("extended visibility state parses");
        assert_eq!(state.occurrence_path, vec![2]);
        assert_eq!(state.suffix.window(), &[7, 8, 9]);
    }

    #[test]
    fn a_state_record_in_another_segment_is_not_a_member() {
        let mut other_segment = visibility_off_record(2, &[2]);
        other_segment.segment_token = "other".into();
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0), ufrx_occurrence(4, 8, 1)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7), assembly_occurrence(8)],
            &[assembly_placement(7), assembly_placement(8)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                active_design_view: Some("Default"),
                representations: &[design_view_representation_record(
                    "Default",
                    1,
                    &[0x8000_0003],
                )],
                visibility_off: &[other_segment],
                ..Default::default()
            },
        );
        assert!(projection.occurrences.iter().all(|o| o.visible.is_none()));
    }

    #[test]
    fn a_grounding_record_in_another_segment_grounds_nothing() {
        let mut occurrence = assembly_occurrence(7);
        occurrence.related_references = vec![0x8000_0009];
        let mut grounding = grounding_record(8, 0x0200_0200);
        grounding.segment_token = "other".into();
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[occurrence],
            &[assembly_placement(7)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
                groundings: &[grounding],
                ..Default::default()
            },
        );
        assert!(projection.grounded.is_empty());
    }

    #[test]
    fn two_representations_with_the_active_name_leave_no_active_view() {
        // Mirrors the specification: a name that selects no single record
        // hides no occurrence, including when the hide is a member of both.
        let projection = project_under_service_full(
            &[ufrx_occurrence(4, 7, 0)],
            &[external_reference(4, "part.ipt", [0, 0])],
            &[assembly_occurrence(7)],
            &[assembly_placement(7)],
            super::OccurrenceStates {
                record_ordinals: Some(&every_record_stored()),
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

    /// An occurrence record with the version words of segment major versions
    /// before 15.
    fn version_word_occurrence_fixture(occurrence_id: u32, related: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 6);
        push_u16(&mut bytes, 31);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0x0200);
        push_u32(&mut bytes, 18);
        push_u32(&mut bytes, 0x8000_0003);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 30);
        push_u32(&mut bytes, u32::MAX);
        push_u32(&mut bytes, 38);
        push_u32(&mut bytes, 42);
        push_u32(&mut bytes, u32::MAX);
        push_u32(&mut bytes, 0x3000_0002);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 58);
        push_u32(&mut bytes, 5);
        push_u32(&mut bytes, 0x3000_0002);
        push_u32(
            &mut bytes,
            u32::try_from(related.len()).expect("fixture value fits u32"),
        );
        if !related.is_empty() {
            push_u32(&mut bytes, 1);
            push_u32(&mut bytes, 0);
            for reference in related {
                push_u32(&mut bytes, *reference);
            }
        }
        push_u32(&mut bytes, 0x8000_004c);
        push_u16(&mut bytes, 0x0200);
        push_u32(&mut bytes, occurrence_id);
        push_utf16(&mut bytes, "DCx");
        push_u16(&mut bytes, 1);
        push_u32(&mut bytes, 18);
        bytes
    }

    /// A placement record with the version words and the graphics offset of
    /// segment major versions before 15.
    fn version_word_placement_fixture(occurrence_id: u32, translation: [f64; 3]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0xa2);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0x2b);
        bytes.push(1);
        push_u32(&mut bytes, 19);
        push_u16(&mut bytes, 0x8124);
        push_u16(&mut bytes, 0x7657);
        for value in translation {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0);
        bytes.push(7);
        push_u32(&mut bytes, occurrence_id);
        push_utf16(&mut bytes, "GRx");
        push_u16(&mut bytes, 1);
        push_u32(&mut bytes, 18);
        let offset = u32::try_from(bytes.len()).expect("fixture offset fits u32");
        push_u32(&mut bytes, offset);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 0x8000_000b);
        push_u32(&mut bytes, occurrence_id);
        bytes.extend_from_slice(&[0; 52]);
        bytes
    }

    #[test]
    fn a_segment_version_13_occurrence_stores_version_words() {
        let arena = DecodeArena::new();
        for related in [Vec::new(), vec![0x8000_000a]] {
            let bytes = version_word_occurrence_fixture(42, &related);
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic occurrence fits policy");
            let occurrence = parse_occurrence(&ctx, root, 13).expect("version 13 occurrence");
            assert_eq!(occurrence.occurrence_id, 42);
            assert_eq!(occurrence.header_id, 31);
            assert_eq!(occurrence.flags, 0x0200);
            assert_eq!(occurrence.owner_reference, 0x8000_0003);
            assert_eq!(occurrence.node_index, 9);
            assert_eq!(occurrence.state, [-1, -1]);
            assert_eq!(occurrence.ordinal_key, 5);
            assert_eq!(occurrence.related_references, related);
            assert_eq!(occurrence.child_reference, 0x8000_004c);
            let (ctx, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic occurrence fits policy");
            assert!(parse_occurrence(&ctx, root, 15).is_err());
            assert!(parse_occurrence(&ctx, root, 16).is_err());
        }
        let current = occurrence_fixture(42, &[]);
        let (ctx, root) =
            DecodeContext::from_root_bytes(&current, &arena, &DecodePolicy::default())
                .expect("synthetic occurrence fits policy");
        assert!(parse_occurrence(&ctx, root, 13).is_err());
        let (ctx, root) =
            DecodeContext::from_root_bytes(&current, &arena, &DecodePolicy::default())
                .expect("synthetic occurrence fits policy");
        let occurrence = parse_occurrence(&ctx, root, 15).expect("version 15 occurrence");
        assert_eq!(occurrence.occurrence_id, 42);
    }

    #[test]
    fn a_segment_version_13_placement_stores_its_graphics_offset() {
        let bytes = version_word_placement_fixture(8, [1.0, 2.0, 3.0]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic placement fits policy");
        let placement = parse_placement(&ctx, root, 13).expect("version 13 placement");
        assert_eq!(placement.occurrence_id, 8);
        assert_eq!(placement.attribute_reference, 0x2b);
        assert_eq!(placement.state, 1);
        assert_eq!(placement.graphics_index, 9);
        assert_eq!(placement.object_reference, 0x8000_000b);
        assert_eq!(placement.transform.rows()[0][3], 1.0);
        assert_eq!(placement.transform.rows()[1][3], 2.0);
        assert_eq!(placement.transform.rows()[2][3], 3.0);
        assert_eq!(placement.suffix.window().len(), 52);

        let mut moved = bytes.clone();
        let offset_at = moved.len() - 52 - 16;
        moved[offset_at] ^= 1;
        let (ctx, root) = DecodeContext::from_root_bytes(&moved, &arena, &DecodePolicy::default())
            .expect("synthetic placement fits policy");
        assert!(parse_placement(&ctx, root, 13).is_err());
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic placement fits policy");
        assert!(parse_placement(&ctx, root, 15).is_err());
        assert!(parse_placement(&ctx, root, 16).is_err());
    }

    #[test]
    fn a_segment_version_15_placement_stores_no_version_words() {
        let bytes = placement_fixture(8, true, 0x8124, 0x7657, &[1.0, 2.0, 3.0]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic placement fits policy");
        let placement = parse_placement(&ctx, root, 15).expect("version 15 placement");
        assert_eq!(placement.occurrence_id, 8);
        assert_eq!(placement.graphics_index, 9);
        assert_eq!(placement.object_reference, 0x8000_000b);
        assert_eq!(placement.transform.rows()[0][3], 1.0);
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic placement fits policy");
        assert!(parse_placement(&ctx, root, 14).is_err());
    }

    #[test]
    fn a_segment_version_13_grounding_reads_its_flags_after_a_version_word() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0x20);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, 0x8000_0078);
        push_u32(&mut bytes, 0x0200_0200);
        push_u32(&mut bytes, 18);
        bytes.extend_from_slice(&[0; 24]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic grounding fits policy");
        let grounding = parse_grounding(root, 13).expect("version 13 grounding");
        assert_eq!(grounding.next_reference, 0x8000_0078);
        assert_eq!(grounding.flags, 0x0200_0200);
        assert_eq!(grounding.suffix.window().len(), 24);
    }

    #[test]
    fn a_segment_version_15_grounding_reads_its_flags_without_version_words() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0x20);
        push_u32(&mut bytes, 0x8000_0078);
        push_u32(&mut bytes, 0x0200_0200);
        bytes.extend_from_slice(&[0; 24]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic grounding fits policy");
        let grounding = parse_grounding(root, 15).expect("version 15 grounding");
        assert_eq!(grounding.next_reference, 0x8000_0078);
        assert_eq!(grounding.flags, 0x0200_0200);
        assert_eq!(grounding.suffix.window().len(), 24);
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic grounding fits policy");
        let earlier = parse_grounding(root, 14).expect("version 14 grounding");
        assert_ne!(earlier.flags, 0x0200_0200);
    }

    #[test]
    fn a_segment_version_13_representation_stores_a_version_word_after_its_kind() {
        let mut bytes = design_view_representation_fixture("Default", &[0x8000_0002]);
        bytes.splice(6..6, 6u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic representation fits policy");
        let representation =
            parse_design_view_representation(&ctx, root, 13).expect("version 13 representation");
        assert_eq!(representation.name, "Default");
        assert_eq!(representation.member_references, vec![0x8000_0002]);
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic representation fits policy");
        assert!(parse_design_view_representation(&ctx, root, 15).is_err());
    }

    #[test]
    fn a_segment_version_15_representation_stores_no_version_word_after_its_kind() {
        let bytes = design_view_representation_fixture("Default", &[0x8000_0002]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic representation fits policy");
        let representation =
            parse_design_view_representation(&ctx, root, 15).expect("version 15 representation");
        assert_eq!(representation.name, "Default");
        assert_eq!(representation.member_references, vec![0x8000_0002]);
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic representation fits policy");
        assert!(parse_design_view_representation(&ctx, root, 14).is_err());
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
    /// A segment-version-10 placement: version words 6 and 19, an identity
    /// rotation with a translation, and the unlabelled graphics fields.
    fn compact_placement_fixture(occurrence_id: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 0x73);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        bytes.push(1);
        push_u32(&mut bytes, 19);
        push_u16(&mut bytes, 0x8421);
        push_u16(&mut bytes, 0x7356);
        for value in [1.0_f64, 2.0, 3.0] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        push_u32(&mut bytes, 10);
        push_u32(&mut bytes, 31);
        push_u32(&mut bytes, 9);
        push_u32(&mut bytes, 0x8000_000b);
        push_u32(&mut bytes, occurrence_id);
        push_u32(&mut bytes, 12);
        bytes
    }

    #[test]
    fn a_segment_version_10_placement_stores_no_graphics_label() {
        let bytes = compact_placement_fixture(3);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic placement fits policy");
        let placement = parse_placement(&ctx, root, 10).expect("version 10 placement");
        assert_eq!(placement.header_id, 0x73);
        assert_eq!(placement.state, 1);
        assert!(!placement.transform_prefix);
        let rows = placement.transform.rows();
        assert_eq!([rows[0][3], rows[1][3], rows[2][3]], [1.0, 2.0, 3.0]);
        assert_eq!(rows[0][0], 1.0);
        assert_eq!(placement.graphics_index, 10);
        assert_eq!(placement.object_reference, 0x8000_000b);
        assert_eq!(placement.occurrence_id, 3);
        assert_eq!(placement.suffix.window(), 12_u32.to_le_bytes());
        // The labelled form of version 13 does not frame these bytes.
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic placement fits policy");
        assert!(parse_placement(&ctx, root, 13).is_err());
    }

    fn component_reference_fixture(index: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 3);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, index);
        bytes.push(0);
        push_u32(&mut bytes, 15);
        bytes
    }

    fn component_instance_fixture(reference: u32, occurrence_id: u32, key: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 4);
        push_u32(&mut bytes, 6);
        push_u32(&mut bytes, reference);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0x0000_0203);
        push_u16(&mut bytes, 0x8421);
        push_u16(&mut bytes, 0x7bde);
        bytes.extend_from_slice(&[0; super::COMPONENT_INSTANCE_STATE_LEN]);
        push_u32(&mut bytes, 0x71);
        push_u32(&mut bytes, occurrence_id);
        push_u32(&mut bytes, key);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 2);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        bytes
    }

    #[test]
    fn component_records_name_the_reference_index_and_the_occurrence() {
        let reference = component_reference_fixture(5);
        let arena = DecodeArena::new();
        let (_, root) =
            DecodeContext::from_root_bytes(&reference, &arena, &DecodePolicy::default())
                .expect("synthetic reference fits policy");
        assert_eq!(
            super::parse_component_reference(root, 10).expect("reference"),
            5
        );

        let instance = component_instance_fixture(0x8000_0009, 7, 3);
        let (_, root) = DecodeContext::from_root_bytes(&instance, &arena, &DecodePolicy::default())
            .expect("synthetic instance fits policy");
        let parsed = super::parse_component_instance(root, 10).expect("instance");
        assert_eq!(parsed.header_id, 4);
        assert_eq!(parsed.component_reference, 0x8000_0009);
        assert_eq!(parsed.occurrence_id, 7);
        assert_eq!(parsed.occurrence_key, 3);
        assert_eq!(parsed.instance_number, 2);
        assert_eq!(parsed.reference_index, None);

        let mut longer = instance;
        longer.push(0);
        let (_, root) = DecodeContext::from_root_bytes(&longer, &arena, &DecodePolicy::default())
            .expect("synthetic instance fits policy");
        assert!(super::parse_component_instance(root, 10).is_err());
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
    fn component_grounding_key_is_gated_on_major_ten() {
        let mut bytes = Vec::new();
        push_u32(&mut bytes, 0);
        push_u16(&mut bytes, 9);
        for word in [6, 0x8000_0002, 0x0200_0200, 18, 0x8000_0004, 93] {
            push_u32(&mut bytes, word);
        }
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("component state bytes");
        assert_eq!(
            parse_grounding(root, 10)
                .expect("major ten state")
                .placement_key,
            Some(93)
        );
        assert_eq!(
            parse_grounding(root, 13)
                .expect("major thirteen state")
                .placement_key,
            None
        );
        let short = root
            .child(root.start(), root.end() - 1)
            .expect("short state");
        let state = parse_grounding(short, 10).expect("retain short state suffix");
        assert_eq!(state.placement_key, None);
        assert_eq!(state.flags, 0x0200_0200);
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
        assert_eq!(projection.occurrences.len(), 3);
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
                .get(&super::UnresolvedCause::Placement)
                .copied()
                .map(NonZeroUsize::get),
            Some(1)
        );
        assert_eq!(projection.unbuilt_placements.len(), 3);
        assert!(projection.grounded.is_empty());
    }
}
