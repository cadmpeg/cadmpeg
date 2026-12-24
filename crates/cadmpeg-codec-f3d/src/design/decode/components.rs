// SPDX-License-Identifier: Apache-2.0
//! Decode local component-occurrence carriers and their stored placements.

use crate::bytes::lp_utf16_bounded;
use cadmpeg_core::container::ContainerRole;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};

use crate::bytes::lp_ascii_filtered_view;
use crate::container::ContainerScan;
use crate::design::decode::record::{GivenUpFrame, RecordFrame};
use crate::metastream::next_indexed_record_offset;
use crate::records::scene::ROOT_INSTANCE_NAME;

use crate::records::feature::assembly_features::{
    DesignComponentOccurrence, OCCURRENCE_OWNER_TYPE_GUID as OWNER_TYPE_GUID,
    OCCURRENCE_PLACEMENT_TYPE_GUID, SOURCE_REFERENCE_BYTES, SOURCE_REFERENCE_SHIFT,
};

use crate::layout::local_component_occurrence_attributed_prefix as attributed_prefix;
use crate::layout::local_component_occurrence_attributed_source_matrix as attributed_source;
use crate::layout::local_component_occurrence_empty_attributes_prefix as empty_prefix;
use crate::layout::local_component_occurrence_empty_attributes_sourced_prefix as empty_sourced_prefix;
use crate::layout::local_component_occurrence_identity_tail as identity_tail;
use crate::layout::local_component_occurrence_leading_flag_body as leading_body;
use crate::layout::local_component_occurrence_leading_flag_prefix as leading_prefix;
use crate::layout::local_component_occurrence_matrix_tail as matrix_tail;
use crate::layout::local_component_occurrence_prefix as prefix;
use crate::layout::local_component_occurrence_sourced_prefix as sourced_prefix;
use crate::layout::local_component_occurrence_typed_attributed_prefix as typed_attributed_prefix;
use crate::layout::local_component_occurrence_typed_compact_prefix as compact_prefix;
use crate::layout::local_component_occurrence_typed_identity_tail as typed_identity_tail;
use crate::layout::local_component_occurrence_typed_matrix_tail as typed_matrix_tail;
use crate::layout::local_component_occurrence_typed_prefix as typed_prefix;
use crate::layout::local_component_occurrence_unmarked_prefix as unmarked_prefix;
use crate::layout::root_instance_empty_path_frame as empty_root_frame;
use crate::layout::root_instance_empty_path_prefix as empty_root_instance;
use crate::layout::root_instance_empty_path_separated_frame as separated_root_frame;
use crate::layout::root_instance_prefix as root_instance;

const BASE_FRAME_LENGTH: usize = prefix::LEN + identity_tail::LEN;
const PLACED_FRAME_LENGTH: usize = prefix::LEN + matrix_tail::LEN;
/// Width of the row-major 4x4 f64 placement matrix.
const MATRIX_BYTES: usize = 16 * 8;
/// UTF-16 code units of a hyphenated GUID.
const GUID_UNITS: u32 = 36;
/// UTF-16 code units of a hyphenated GUID, as a length.
const GUID_UNITS_USIZE: usize = 36;
/// Width of a marked u64 reference: marker byte and value.
const MARKED_U64: usize = 9;
/// Longest role string of a typed local occurrence, in UTF-16 code units. The
/// frame states the count, and the frame extent bounds it.
const TYPED_ROLE_UNIT_LIMIT: usize = 256;

pub(crate) struct DecodedComponentOccurrences {
    pub(crate) occurrences: Vec<DesignComponentOccurrence>,
    pub(crate) superseded: usize,
    pub(crate) losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Occurrence frames the decode leaves out, for the caller to give up
    /// as parts.
    pub(crate) given_up: Vec<GivenUpFrame>,
    /// Occurrences that two or more component-path carriers name.
    pub(crate) ambiguous_current_poses: usize,
    /// Component-path carriers whose elements are all local records.
    pub(crate) paths: Vec<crate::records::component_path::DesignComponentPath>,
}

/// Decode exact local component-occurrence records from every Design bulk stream.
pub(crate) fn decode_component_occurrences(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
) -> Result<DecodedComponentOccurrences, CodecError> {
    let mut occurrences = Vec::new();
    let mut superseded = 0;
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let mut ambiguous_current_poses = 0;
    let mut paths = Vec::new();
    let mut components = None;
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let bytes = scan.entry_bytes(&entry.name)?;
        let scope = crate::ids::native_scope(&entry.name);
        let (frames, typed_frames, poses, path_carriers, source_entities, unadmitted_paths) =
            if let Some(meta) = super::meta::metadata_for_bulk_stream(scan, &entry.name)? {
                let meta_name = meta_stream_name(&entry.name);
                let magic =
                    crate::metastream::serializer_magic(scan.entry_bytes(&meta_name)?, &meta_name)?;
                (
                    crate::metastream::primary_record_frames(&meta, bytes.len())?,
                    occurrence_frames(bytes, &meta)?,
                    crate::xref::local_component_path_poses(bytes, &meta, Some(magic))?,
                    crate::xref::component_path_carriers(bytes, &meta, Some(magic))?,
                    occurrence_source_entities(&meta),
                    crate::xref::unadmitted_local_component_paths(bytes, &meta, Some(magic))?,
                )
            } else {
                (
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    std::collections::BTreeSet::new(),
                    0,
                )
            };
        let typed_primary: std::collections::BTreeSet<(u64, u64)> = typed_frames
            .iter()
            .map(|frame| {
                (
                    frame.entity_id,
                    cadmpeg_core::decode::u64_from_index(frame.start),
                )
            })
            .collect();
        let primary = frames
            .iter()
            .map(|frame| {
                (
                    frame.entity_id,
                    cadmpeg_core::decode::u64_from_index(frame.start),
                )
            })
            .collect();
        let frame_ends = frames
            .iter()
            .map(|frame| (frame.start, frame.member_end))
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut admitted = admitted_stream_occurrences(
            ctx,
            bytes,
            &entry.name,
            &frame_ends,
            &source_entities,
            &primary,
            &typed_primary,
        )?;
        let mut stream_occurrences = admitted.occurrences;
        if stream_occurrences
            .iter()
            .any(DesignComponentOccurrence::has_fixed_source_record)
        {
            if components.is_none() {
                let spaces = super::meta::decode_component_naming_spaces(scan)?.spaces;
                components = Some(decode_local_components(scan, &spaces)?);
            }
            let frame = |occurrence: &DesignComponentOccurrence| {
                let start = usize::try_from(occurrence.byte_offset()).ok()?;
                Some(RecordFrame::new(
                    &entry.name,
                    start,
                    *frame_ends.get(&start)?,
                ))
            };
            yield_placed_components(
                &mut stream_occurrences,
                components
                    .as_ref()
                    .and_then(|components| components.get(&scope)),
                &mut DroppedFrames {
                    frame: &frame,
                    stream: &entry.name,
                    losses: &mut admitted.losses,
                    given_up: &mut admitted.given_up,
                },
            )?;
        }
        let unread = typed_frames
            .iter()
            .filter(|frame| {
                let header = &bytes[frame.start..frame.member_end];
                let mut reference_end = attributed_prefix::COMPONENT_REFERENCE;
                let is_local = component_reference(header, &mut reference_end).is_some();
                header.get(attributed_prefix::EMPTY_INSTANCE_NAME..attributed_prefix::PATH_MARKER)
                    == Some(&[0; 8])
                    && header.get(attributed_prefix::PATH_MARKER) == Some(&1)
                    && View::u32_le_at(header, attributed_prefix::PATH_COUNT) == Some(1)
                    && is_local
                    && !admitted.recognized.contains(&(
                        frame.entity_id,
                        cadmpeg_core::decode::u64_from_index(frame.start),
                    ))
            })
            .count();
        if unread != 0 {
            losses.push(crate::loss::F3dLossCode::LocalOccurrenceEnvelopeNative.note(format!(
                "{unread} registered local occurrence envelope(s) retain their native records because their complete field grammar is unresolved."
            )));
        }
        if unadmitted_paths != 0 {
            losses.push(crate::loss::F3dLossCode::LocalComponentPathNative.note(format!(
                "{unadmitted_paths} local component-path record(s) in {scope} match no admitted local path form; their poses stay native."
            )));
        }
        losses.extend(admitted.losses);
        given_up.extend(admitted.given_up);
        superseded += admitted.superseded;
        ambiguous_current_poses += bind_current_poses(&mut stream_occurrences, &poses);
        paths.extend(component_paths(&scope, &stream_occurrences, path_carriers));
        occurrences.extend(stream_occurrences);
    }
    occurrences.sort_by(|a, b| a.id.cmp(&b.id));
    occurrences.dedup_by(|left, right| left.id == right.id);
    Ok(DecodedComponentOccurrences {
        occurrences,
        superseded,
        losses,
        given_up,
        ambiguous_current_poses,
        paths,
    })
}

/// The `MetaStream.dat` entry paired with a Design `BulkStream.dat` entry.
fn meta_stream_name(bulk_stream: &str) -> String {
    format!(
        "{}MetaStream.dat",
        bulk_stream
            .strip_suffix("BulkStream.dat")
            .unwrap_or_default()
    )
}

/// The admitted occurrences of one Design stream with their losses.
struct AdmittedOccurrences {
    occurrences: Vec<DesignComponentOccurrence>,
    recognized: std::collections::BTreeSet<(u64, u64)>,
    losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Occurrence frames left out of the document.
    given_up: Vec<GivenUpFrame>,
    /// Frames that the primary index or the type row does not select.
    superseded: usize,
}

/// Discover the occurrence frames of one Design stream and admit them.
fn admitted_stream_occurrences(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    stream: &str,
    frame_ends: &std::collections::BTreeMap<usize, usize>,
    source_entities: &std::collections::BTreeSet<u64>,
    primary: &std::collections::BTreeSet<(u64, u64)>,
    typed_primary: &std::collections::BTreeSet<(u64, u64)>,
) -> Result<AdmittedOccurrences, CodecError> {
    let DiscoveredOccurrences {
        mut occurrences,
        unproven,
        ends,
    } = discover_occurrences(ctx, bytes, &crate::ids::native_scope(stream), frame_ends);
    let frame = |occurrence: &DesignComponentOccurrence| {
        let start = usize::try_from(occurrence.byte_offset()).ok()?;
        Some(RecordFrame::new(stream, start, *ends.get(&start)?))
    };
    let recognized = occurrences
        .iter()
        .chain(&unproven)
        .map(occurrence_key)
        .collect();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let mut dropped = DroppedFrames {
        frame: &frame,
        stream,
        losses: &mut losses,
        given_up: &mut given_up,
    };
    for occurrence in &unproven {
        let Some(why) = unproven_identity(occurrence) else {
            continue;
        };
        dropped.give_up(std::slice::from_ref(occurrence), Cause::Undecoded, |_| why)?;
    }
    let superseded = admit_occurrence_envelopes(&mut occurrences, primary, typed_primary);
    drop_class_256_first_matrices(&mut occurrences, &mut dropped)?;
    let mut sourced = take_where(
        &mut occurrences,
        DesignComponentOccurrence::has_fixed_source_record,
    );
    let read = sourced.len()
        + unproven
            .iter()
            .filter(|occurrence| occurrence.has_fixed_source_record())
            .count();
    yield_to_other_forms(&mut sourced, &occurrences, &mut dropped)?;
    for frames in [&mut occurrences, &mut sourced] {
        yield_to_registered(frames, typed_primary, &mut dropped)?;
        drop_repeated_occurrence_keys(frames, &mut dropped)?;
    }
    if read != 0 {
        losses.push(
            crate::loss::F3dLossCode::LocalOccurrenceSourceFrameAssumed.note(format!(
                "{read} fixed local component-occurrence frame(s) of {stream} are assumed to store a source reference before the repeated component reference, with the other fields of the frame without one (DR-83).",
            )),
        );
    }
    occurrences.append(&mut sourced);
    occurrences.sort_by_key(DesignComponentOccurrence::byte_offset);
    // A readable frame projects even when its source registration
    // disagrees; the loss names that assumption.
    losses.extend(
        occurrences
            .iter()
            .filter_map(|occurrence| unregistered_source_loss(occurrence, stream, source_entities)),
    );
    losses.extend(unregistered_leading_flag_loss(&occurrences, typed_primary));
    Ok(AdmittedOccurrences {
        occurrences,
        recognized,
        losses,
        given_up,
        superseded,
    })
}

/// The occurrence frames of one Design stream.
struct DiscoveredOccurrences {
    /// Frames that state an occurrence.
    occurrences: Vec<DesignComponentOccurrence>,
    /// Identity frames whose later ordinal no matrix states.
    unproven: Vec<DesignComponentOccurrence>,
    /// The end of each frame of `occurrences` and `unproven`, by its start.
    ends: std::collections::BTreeMap<usize, usize>,
}

/// The occurrence frames of one Design stream. A leading-flag frame is read
/// only at a record start that the primary index states.
fn discover_occurrences(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    scope: &str,
    frame_ends: &std::collections::BTreeMap<usize, usize>,
) -> DiscoveredOccurrences {
    let mut occurrences = Vec::new();
    let mut unproven = Vec::new();
    let mut ends = std::collections::BTreeMap::new();
    let mut at = 0;
    while let Some(start) = next_indexed_record_offset(bytes, at) {
        let end = frame_ends
            .get(&start)
            .copied()
            .or_else(|| next_indexed_record_offset(bytes, start.checked_add(1)?));
        // A leading-flag frame is read only where the primary index states
        // its end, which is then `end`.
        if let Some((occurrence, end)) = end.and_then(|end| {
            exact_component_occurrence_frame(bytes, start, end, scope)
                .or_else(|| attributed_component_occurrence_frame(ctx, bytes, start, end, scope))
                .or_else(|| {
                    frame_ends
                        .contains_key(&start)
                        .then(|| leading_flag_component_occurrence(bytes, start, end, scope))
                        .flatten()
                })
                .map(|occurrence| (occurrence, end))
        }) {
            ends.insert(start, end);
            if occurrence.has_unresolved_identity_ordinal() {
                unproven.push(occurrence);
            } else {
                occurrences.push(occurrence);
            }
        }
        let Some(next_at) = start.checked_add(1) else {
            break;
        };
        at = next_at;
    }
    DiscoveredOccurrences {
        occurrences,
        unproven,
        ends,
    }
}

/// The native component paths of one Design stream. An element is an
/// occurrence when a decoded carrier has its record index, a component when a
/// decoded carrier names it as its definition, and otherwise unclassified.
fn component_paths(
    scope: &str,
    occurrences: &[DesignComponentOccurrence],
    carriers: Vec<crate::xref::ComponentPathCarrier>,
) -> Vec<crate::records::component_path::DesignComponentPath> {
    use crate::records::component_path::{
        ComponentPathTransform, DesignComponentPath, DesignComponentPathElement,
        DesignComponentPathElementKind as Kind,
    };
    let occurrence_records = occurrences
        .iter()
        .map(|occurrence| u64::from(occurrence.record_index))
        .collect::<std::collections::BTreeSet<_>>();
    let component_records = occurrences
        .iter()
        .map(|occurrence| occurrence.component_record_index)
        .collect::<std::collections::BTreeSet<_>>();
    carriers
        .into_iter()
        .filter_map(|carrier| {
            let transform = carrier
                .transform
                .map(ComponentPathTransform::try_from)
                .transpose()
                .ok()?;
            Some(DesignComponentPath {
                id: format!(
                    "{scope}:design-component-path#{}",
                    carrier.carrier_record_index
                ),
                carrier_record_index: carrier.carrier_record_index,
                elements: carrier
                    .elements
                    .into_iter()
                    .zip(carrier.inline_types)
                    .map(|((record_index, discriminator), inline_kind)| {
                        DesignComponentPathElement {
                            record_index,
                            kind: {
                                let kind = if occurrence_records.contains(&record_index) {
                                    Kind::Occurrence
                                } else if component_records.contains(&record_index) {
                                    Kind::Component
                                } else {
                                    Kind::Other
                                };
                                // An inline type that names the other kind
                                // leaves the element unclassified.
                                if inline_kind.is_some_and(|inline| inline != kind) {
                                    Kind::Other
                                } else {
                                    kind
                                }
                            },
                            discriminator,
                        }
                    })
                    .collect(),
                transform,
                frame_bytes: carrier.frame_bytes.into(),
            })
        })
        .collect()
}

fn unproven_identity(occurrence: &DesignComponentOccurrence) -> Option<String> {
    occurrence.has_unresolved_identity_ordinal().then(|| {
        format!(
            "local component occurrence {} has identity flag 1 and ordinal {}; its placement remains unresolved (DR-146)",
            occurrence.id,
            occurrence.occurrence_ordinal()
        )
    })
}

/// The records that the Design segment's type table registers to the
/// occurrence source type.
fn occurrence_source_entities(
    meta: &crate::metastream::MetaStream,
) -> std::collections::BTreeSet<u64> {
    meta.types
        .iter()
        .filter(|row| {
            row.type_guid.as_str().eq_ignore_ascii_case(
                crate::records::feature::assembly_features::OCCURRENCE_SOURCE_TYPE_GUID,
            )
        })
        .flat_map(|row| row.entities.values().copied())
        .collect()
}

/// A refusal of an occurrence whose source reference names a record that the
/// Design segment does not register to the occurrence source type.
fn unregistered_source_loss(
    occurrence: &DesignComponentOccurrence,
    stream: &str,
    registered: &std::collections::BTreeSet<u64>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let source = occurrence.source_record_index()?;
    (!registered.contains(&source)).then(|| {
        let note = crate::loss::F3dLossCode::LocalOccurrenceSourceUnregistered.note(format!(
            "local component occurrence {} names source record {source}, which its Design segment does not register to the occurrence source type; the occurrence projects from its frame as if the source were registered",
            occurrence.id
        ));
        match frame_at(stream, occurrence.byte_offset()) {
            Some(frame) if occurrence.has_fixed_source_record() => note.with_provenance(frame),
            _ => note,
        }
    })
}

/// Give each occurrence the pose of the one component-path carrier in its
/// Design stream that names its component and carrier records; return how
/// many occurrences two or more carriers name.
pub(crate) fn bind_current_poses(
    occurrences: &mut [DesignComponentOccurrence],
    poses: &[crate::xref::LocalComponentPathPose],
) -> usize {
    let mut ambiguous = 0;
    for occurrence in occurrences {
        let matching = poses
            .iter()
            .filter(|pose| {
                pose.component_record_index == occurrence.component_record_index
                    && pose.occurrence_record_index == u64::from(occurrence.record_index)
            })
            .collect::<Vec<_>>();
        let pose = match matching.as_slice() {
            [] => continue,
            [pose] => pose,
            _ => {
                ambiguous += 1;
                continue;
            }
        };
        let Ok(transform) = pose
            .transform
            .map(crate::records::xref::XrefPlacementTransform::try_from)
            .transpose()
        else {
            continue;
        };
        occurrence.current_pose = Some(crate::records::xref::XrefCurrentPose {
            carrier_record_index: pose.carrier_record_index,
            frame_bytes: pose.frame_bytes.clone().into(),
            transform,
            superseded: false,
        });
    }
    ambiguous
}

/// The local occurrences that two or more component-path carriers name.
pub(crate) fn ambiguous_current_poses_loss(
    count: usize,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| crate::loss::F3dLossCode::LocalOccurrenceCurrentPoseAmbiguous.note(format!(
        "{count} local component occurrence(s) are named by two or more component-path carriers; they keep their stored placement unless a component-path pose resolves them to one expanded occurrence"
    )))
}

fn occurrence_frames(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<crate::metastream::PrimaryRecordFrame>, CodecError> {
    crate::metastream::typed_record_frames(
        bytes,
        meta,
        "Component",
        OCCURRENCE_PLACEMENT_TYPE_GUID,
        format_args!("local occurrence"),
    )
}

/// The primary-index key of an occurrence frame.
fn occurrence_key(occurrence: &DesignComponentOccurrence) -> (u64, u64) {
    (u64::from(occurrence.record_index), occurrence.byte_offset())
}

fn admit_occurrence_envelopes(
    occurrences: &mut Vec<DesignComponentOccurrence>,
    primary: &std::collections::BTreeSet<(u64, u64)>,
    typed_primary: &std::collections::BTreeSet<(u64, u64)>,
) -> usize {
    let before = occurrences.len();
    occurrences.retain(|occurrence| {
        let admitted = if occurrence.owner_type_guid.is_some() || occurrence.lacks_attribute_run() {
            typed_primary
        } else {
            primary
        };
        admitted.contains(&occurrence_key(occurrence))
    });
    before - occurrences.len()
}

/// The occurrence frames one admission pass leaves out, and where it
/// reports them.
struct DroppedFrames<'a, F> {
    /// The frame of an occurrence, where its end is known.
    frame: &'a F,
    stream: &'a str,
    losses: &'a mut Vec<cadmpeg_ir::report::loss::LossNote>,
    given_up: &'a mut Vec<GivenUpFrame>,
}

impl<'s, F> DroppedFrames<'_, F>
where
    F: Fn(&DesignComponentOccurrence) -> Option<RecordFrame<'s>>,
{
    /// Gives up each occurrence in `dropped` for `cause` with the text
    /// `why` makes from their joined ids: the frame where its end is known,
    /// and otherwise the record at its offset.
    fn give_up(
        &mut self,
        dropped: &[DesignComponentOccurrence],
        cause: Cause,
        why: impl FnOnce(&str) -> String,
    ) -> Result<(), CodecError> {
        if dropped.is_empty() {
            return Ok(());
        }
        let ids = dropped
            .iter()
            .map(|occurrence| occurrence.id.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let why = why(&ids);
        for occurrence in dropped {
            match (self.frame)(occurrence) {
                Some(frame) => frame.give_up(cause, &why, self.given_up),
                None => self.losses.push(
                    GivenUpRecord::new(
                        cadmpeg_ir::ids::Identity::new(&occurrence.id)?,
                        cause,
                        &why,
                    )
                    .at(frame_at(self.stream, occurrence.byte_offset()))
                    .loss(),
                ),
            }
        }
        Ok(())
    }
}

/// The position of the occurrence frame at byte `offset` of the Design
/// stream `stream`.
fn frame_at(stream: &str, offset: u64) -> Option<cadmpeg_ir::SourceProvenance> {
    let stream = cadmpeg_ir::StreamName::try_from(stream.to_owned()).ok()?;
    Some(cadmpeg_ir::SourceProvenance::in_stream(
        "f3d", stream, offset,
    ))
}

/// Moves the occurrences that `drop` selects out of `occurrences`, in
/// order.
fn take_where(
    occurrences: &mut Vec<DesignComponentOccurrence>,
    mut drop: impl FnMut(&DesignComponentOccurrence) -> bool,
) -> Vec<DesignComponentOccurrence> {
    let (dropped, kept) = std::mem::take(occurrences)
        .into_iter()
        .partition(|occurrence| drop(occurrence));
    *occurrences = kept;
    dropped
}

/// Drop every frame that a class-256 carrier stores with a matrix at ordinal
/// one.
fn drop_class_256_first_matrices<'s, F>(
    occurrences: &mut Vec<DesignComponentOccurrence>,
    out: &mut DroppedFrames<'_, F>,
) -> Result<(), CodecError>
where
    F: Fn(&DesignComponentOccurrence) -> Option<RecordFrame<'s>>,
{
    let dropped = take_where(
        occurrences,
        DesignComponentOccurrence::is_class_256_first_matrix,
    );
    out.give_up(&dropped, Cause::Unreadable, |ids| {
        format!(
            "{} class-256 local component-occurrence frame(s) store a matrix at ordinal one, and a class-256 carrier places a matrix only after its first occurrence, so none of them is an occurrence: {ids}.",
            dropped.len(),
        )
    })
}

/// Drop the fixed frames with a source reference that state the occurrence key
/// of a frame of another form. Keys compare without case.
fn yield_to_other_forms<'s, F>(
    sourced: &mut Vec<DesignComponentOccurrence>,
    others: &[DesignComponentOccurrence],
    out: &mut DroppedFrames<'_, F>,
) -> Result<(), CodecError>
where
    F: Fn(&DesignComponentOccurrence) -> Option<RecordFrame<'s>>,
{
    if sourced.is_empty() {
        return Ok(());
    }
    let stated = others
        .iter()
        .map(|occurrence| occurrence.occurrence_guid.identity_key())
        .collect::<std::collections::BTreeSet<_>>();
    let yielded = take_where(sourced, |occurrence| {
        stated.contains(&occurrence.occurrence_guid.identity_key())
    });
    out.give_up(&yielded, Cause::Undecoded, |ids| {
        format!(
            "{} fixed local component-occurrence frame(s) with a source reference yield to a frame of another form that states the same occurrence key; the key is assumed to belong to the other frame: {ids}.",
            yielded.len(),
        )
    })?;
    if !yielded.is_empty() {
        out.losses.push(
            crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                "the occurrence key of {} fixed local component-occurrence frame(s) with a source reference is assumed to belong to the frame of another form that states it in {}.",
                yielded.len(),
                out.stream,
            )),
        );
    }
    Ok(())
}

/// Drop the fixed frames with a source reference that place a component of a
/// frame of another form, or a component that holds one which the root component
/// reaches through frames of other forms. The components that such frames place
/// then have no other instance.
fn yield_placed_components<'s, F>(
    occurrences: &mut Vec<DesignComponentOccurrence>,
    components: Option<&StreamComponents>,
    out: &mut DroppedFrames<'_, F>,
) -> Result<(), CodecError>
where
    F: Fn(&DesignComponentOccurrence) -> Option<RecordFrame<'s>>,
{
    use std::collections::{BTreeMap, BTreeSet};
    let entity = |record: u64| Some(components?.roots.get(&record)?.root_entity);
    let mut records = BTreeSet::new();
    let mut guids = BTreeSet::new();
    let mut entities = BTreeSet::new();
    let mut below = BTreeMap::<u64, Vec<u64>>::new();
    let mut above = BTreeMap::<u64, Vec<u64>>::new();
    for other in occurrences
        .iter()
        .filter(|occurrence| !occurrence.has_fixed_source_record())
    {
        records.insert(other.component_record_index);
        guids.insert(other.component_guid.as_str().to_ascii_lowercase());
        if let Some(target) = entity(other.component_record_index) {
            entities.insert(target);
            below.entry(other.owner_entity).or_default().push(target);
            above.entry(target).or_default().push(other.owner_entity);
        }
    }
    let reach = |links: &BTreeMap<u64, Vec<u64>>, mut pending: Vec<u64>| {
        let mut reached = BTreeSet::new();
        while let Some(entity) = pending.pop() {
            if reached.insert(entity) {
                pending.extend(links.get(&entity).into_iter().flatten());
            }
        }
        reached
    };
    let root = components
        .and_then(|components| components.root_component)
        .and_then(entity);
    let placed = reach(&below, root.into_iter().collect());
    entities.extend(reach(&above, placed.into_iter().collect()));
    let yielded = take_where(occurrences, |occurrence| {
        occurrence.has_fixed_source_record()
            && (records.contains(&occurrence.component_record_index)
                || guids.contains(&occurrence.component_guid.as_str().to_ascii_lowercase())
                || entity(occurrence.component_record_index)
                    .is_some_and(|entity| entities.contains(&entity)))
    });
    out.give_up(&yielded, Cause::Undecoded, |ids| {
        format!(
            "{} fixed local component-occurrence frame(s) with a source reference place a component, or one that holds a component, that frames of other forms place; it is assumed to have only the occurrences of the other frames: {ids}.",
            yielded.len(),
        )
    })?;
    if !yielded.is_empty() {
        out.losses.push(
            crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.note(format!(
                "the components of {} fixed local component-occurrence frame(s) with a source reference in {} are assumed to have no occurrence of these frames, because frames of other forms place them or a component that they hold.",
                yielded.len(),
                out.stream,
            )),
        );
    }
    Ok(())
}

/// Drop the admitted frames that the occurrence-placement type row does not
/// register when a registered admitted frame states the same occurrence.
/// Occurrence GUIDs compare without case.
fn yield_to_registered<'s, F>(
    occurrences: &mut Vec<DesignComponentOccurrence>,
    typed_primary: &std::collections::BTreeSet<(u64, u64)>,
    out: &mut DroppedFrames<'_, F>,
) -> Result<(), CodecError>
where
    F: Fn(&DesignComponentOccurrence) -> Option<RecordFrame<'s>>,
{
    let guid = |occurrence: &DesignComponentOccurrence| {
        occurrence.occurrence_guid.as_str().to_ascii_lowercase()
    };
    let registered = occurrences
        .iter()
        .filter(|occurrence| typed_primary.contains(&occurrence_key(occurrence)))
        .map(guid)
        .collect::<std::collections::BTreeSet<_>>();
    let yielded = take_where(occurrences, |occurrence| {
        !typed_primary.contains(&occurrence_key(occurrence))
            && registered.contains(&guid(occurrence))
    });
    out.give_up(&yielded, Cause::Undecoded, |ids| {
        format!(
            "{} local component-occurrence frame(s) that the occurrence-placement type row does not register yield to a registered frame of the same occurrence: {ids}.",
            yielded.len(),
        )
    })
}

/// Drop every occurrence whose occurrence key another admitted frame of the
/// stream also states. Keys compare without case.
fn drop_repeated_occurrence_keys<'s, F>(
    occurrences: &mut Vec<DesignComponentOccurrence>,
    out: &mut DroppedFrames<'_, F>,
) -> Result<(), CodecError>
where
    F: Fn(&DesignComponentOccurrence) -> Option<RecordFrame<'s>>,
{
    let key = |occurrence: &DesignComponentOccurrence| {
        occurrence.occurrence_guid.as_str().to_ascii_lowercase()
    };
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for occurrence in occurrences.iter() {
        *counts.entry(key(occurrence)).or_default() += 1;
    }
    let dropped = take_where(occurrences, |occurrence| {
        counts.get(&key(occurrence)).is_some_and(|&count| count > 1)
    });
    out.give_up(&dropped, Cause::Undecoded, |ids| {
        format!(
            "{} local component-occurrence frame(s) state an occurrence key that another frame of their Design stream also states, so none of them is an occurrence: {ids}.",
            dropped.len(),
        )
    })
}

/// The loss for admitted leading-flag frames that the occurrence-placement type
/// row does not register: their frame grammar alone states the occurrence.
fn unregistered_leading_flag_loss(
    occurrences: &[DesignComponentOccurrence],
    typed_primary: &std::collections::BTreeSet<(u64, u64)>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let unregistered = occurrences
        .iter()
        .filter(|occurrence| {
            occurrence.is_leading_flag() && !typed_primary.contains(&occurrence_key(occurrence))
        })
        .map(|occurrence| occurrence.id.as_str())
        .collect::<Vec<_>>();
    (!unregistered.is_empty()).then(|| {
        crate::loss::F3dLossCode::LocalOccurrenceTypeUnregistered.note(format!(
            "{} leading-flag local component-occurrence frame(s) are read as occurrences although the occurrence-placement type row does not register their record: {}.",
            unregistered.len(),
            unregistered.join(", ")
        ))
    })
}

pub(crate) fn superseded_occurrences_loss(
    count: usize,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| crate::loss::F3dLossCode::LocalOccurrenceEnvelopeSuperseded.note(format!(
        "{count} local component-occurrence frame(s) were not decoded because their offset and entity were not selected by the primary record index or, for typed references and frames without an attribute run, the occurrence-placement type row."
    )))
}

/// Most attributes an attributed occurrence frame can carry.
// resource-cap: MAX_OCCURRENCE_ATTRIBUTES = 2
const MAX_OCCURRENCE_ATTRIBUTES: u32 = 16;
/// Read stored local occurrence attributes and its occurrence key.
#[cfg(test)]
fn attributed_component_occurrence(
    bytes: &[u8],
    start: usize,
    stream: &str,
) -> Option<DesignComponentOccurrence> {
    let end = next_indexed_record_offset(bytes, start.checked_add(1)?)?;
    crate::test_support::with_decode_context(|ctx| {
        attributed_component_occurrence_frame(ctx, bytes, start, end, stream)
    })
}

fn attributed_component_occurrence_frame(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    end: usize,
    stream: &str,
) -> Option<DesignComponentOccurrence> {
    if leading_flag_component_occurrence(bytes, start, end, stream).is_some() {
        return None;
    }
    parse_attributed_component_occurrence_frame(ctx, bytes, start, end, stream, 2)
        .or_else(|| parse_attributed_component_occurrence_frame(ctx, bytes, start, end, stream, 1))
}

fn parse_attributed_component_occurrence_frame(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    end: usize,
    stream: &str,
    ordinal_prefix_bytes: usize,
) -> Option<DesignComponentOccurrence> {
    use crate::records::feature::assembly_features::{
        DesignAttributedOccurrenceFrame, DesignComponentOccurrenceDraft,
        DesignComponentOccurrencePlacement, DesignOccurrenceAttribute,
        DesignOccurrenceAttributeValue,
    };
    let (class_tag, after_tag) = lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
    let record_index = View::u32_le_at(bytes, after_tag)?;
    let frame = bytes.get(start..end)?;
    if frame.get(attributed_prefix::EMPTY_INSTANCE_NAME..attributed_prefix::PATH_MARKER)? != [0; 8]
        || frame.get(attributed_prefix::PATH_MARKER) != Some(&attributed_prefix::PATH_MARKER_VALUE)
        || View::u32_le_at(frame, attributed_prefix::PATH_COUNT)?
            != attributed_prefix::PATH_COUNT_VALUE
    {
        return None;
    }
    let mut reference_end = attributed_prefix::COMPONENT_REFERENCE;
    let component = component_reference(frame, &mut reference_end)?;
    let (discriminator_at, marker_at, count_at, run_at) = if component.1.is_some() {
        (
            typed_attributed_prefix::PATH_DISCRIMINATOR,
            typed_attributed_prefix::ATTRIBUTES_MARKER,
            typed_attributed_prefix::ATTRIBUTE_COUNT,
            typed_attributed_prefix::LEN,
        )
    } else {
        (
            attributed_prefix::PATH_DISCRIMINATOR,
            attributed_prefix::ATTRIBUTES_MARKER,
            attributed_prefix::ATTRIBUTE_COUNT,
            attributed_prefix::LEN,
        )
    };
    let marker_value = if component.1.is_some() {
        typed_attributed_prefix::ATTRIBUTES_MARKER_VALUE
    } else {
        attributed_prefix::ATTRIBUTES_MARKER_VALUE
    };
    // An untyped frame with a one-byte ordinal prefix can store the path
    // terminator in place of the attribute run.
    let unmarked = ordinal_prefix_bytes == 1
        && component.1.is_none()
        && frame.get(unmarked_prefix::PATH_TERMINATOR)
            == Some(&unmarked_prefix::PATH_TERMINATOR_VALUE);
    if reference_end != discriminator_at
        || (!unmarked && frame.get(marker_at) != Some(&marker_value))
    {
        return None;
    }
    let component_record_index = component.0;
    let (count, mut at) = if unmarked {
        (0, unmarked_prefix::ORDINAL_PREFIX)
    } else {
        (View::u32_le_at(frame, count_at)?, run_at)
    };
    if count > MAX_OCCURRENCE_ATTRIBUTES {
        return None;
    }
    let count =
        cadmpeg_core::decode::bounded_count(u64::from(count), 11, frame.len().checked_sub(at)?)?;
    let mut attributes = ctx
        .alloc_filled_bounded(
            count,
            DesignOccurrenceAttribute {
                name: String::new(),
                value: DesignOccurrenceAttributeValue::Bool(false),
            },
            "F3D occurrence attributes",
        )
        .ok()?;
    for attribute in &mut attributes {
        let (name, after_name) =
            lp_ascii_filtered_view(frame, at, 1..=64, u8::is_ascii_alphanumeric)?;
        let (kind, after_kind) =
            lp_ascii_filtered_view(frame, after_name, 1..=64, u8::is_ascii_alphanumeric)?;
        let (value, after_value) = match kind {
            "IntrinsicMetaTypebool" => match frame.get(after_kind)? {
                0 => (DesignOccurrenceAttributeValue::Bool(false), after_kind + 1),
                1 => (DesignOccurrenceAttributeValue::Bool(true), after_kind + 1),
                _ => return None,
            },
            "IntrinsicMetaTypeHString" => {
                let (text, after_text) =
                    lp_ascii_filtered_view(frame, after_kind, 0..=frame.len(), |byte| {
                        byte.is_ascii_graphic() || *byte == b' '
                    })?;
                (
                    DesignOccurrenceAttributeValue::Text(text.to_owned()),
                    after_text,
                )
            }
            "IntrinsicMetaTypeIString" => {
                let (text, after_text) = lp_utf16_bounded(frame, after_kind, 0..=frame.len() / 2)?;
                (
                    DesignOccurrenceAttributeValue::InternedText(text),
                    after_text,
                )
            }
            _ => return None,
        };
        *attribute = DesignOccurrenceAttribute {
            name: name.to_owned(),
            value,
        };
        at = after_value;
    }
    let (property_names, property_map_record_index, persistent_key) = if let Some(prelude) =
        (!unmarked)
            .then(|| occurrence_property_prelude(ctx, frame, at, record_index, component))
            .flatten()
    {
        at = prelude.end;
        (
            prelude.names,
            prelude.map_record_index,
            Some(prelude.persistent_key),
        )
    } else {
        (Vec::new(), None, None)
    };
    let ordinal_prefix = match ordinal_prefix_bytes {
        1 => match frame.get(at)? {
            0 => 0,
            1 if !unmarked => 1,
            _ => return None,
        },
        2 => View::u16_le_at(frame, at)?,
        _ => return None,
    };
    let ordinal_at = at.checked_add(ordinal_prefix_bytes)?;
    let ordinal = std::num::NonZeroU32::new(View::u32_le_at(frame, ordinal_at)?)?;
    let path_discriminator = View::u32_le_at(frame, discriminator_at)?;
    let after_ordinal = ordinal_at.checked_add(4)?;
    let guid_marker = frame
        .get(after_ordinal + attributed_source::SOURCE_FLAG)
        .copied()
        .filter(|marker| *marker <= 1);
    if ordinal_prefix_bytes == 1 && guid_marker.is_some() {
        return None;
    }
    let source_transform = if guid_marker == Some(attributed_source::SOURCE_FLAG_VALUE) {
        Some(super::scopes::shared_frames::rigid_transform_at(
            frame,
            after_ordinal + attributed_source::SOURCE_MATRIX,
        )?)
    } else {
        None
    };
    let component_guid_at = after_ordinal
        + usize::from(guid_marker.is_some())
        + source_transform.as_ref().map_or(0, |_| MATRIX_BYTES);
    let (component_guid, after_component) = lp_utf16_bounded(frame, component_guid_at, 36..=36)?;
    let occurrence_key_at = after_component;
    let (occurrence_key, after_key) = lp_utf16_bounded(
        frame,
        occurrence_key_at,
        1..=crate::records::mesh::OCCURRENCE_KEY_UNIT_LIMIT,
    )?;
    let mut key_end = after_key;
    let (key_record_index, key_segment_index) =
        match crate::bytes::take_owned_reference(frame, &mut key_end)? {
            crate::bytes::Reference::CrossSegment {
                target,
                inline_type_guid: None,
                segment,
                ..
            } => (target, segment),
            crate::bytes::Reference::Null => (0, 0),
            _ => return None,
        };
    let mut repeat_end = key_end;
    let source_record_index = if key_record_index == 0 && key_segment_index == 0 {
        None
    } else if frame.get(key_end) == Some(&0) {
        repeat_end += 1;
        None
    } else {
        match crate::bytes::take_reference(frame, &mut repeat_end)?.local()? {
            (target, None) if target != 0 => Some(target),
            _ => return None,
        }
    };
    if component_reference(frame, &mut repeat_end)? != component {
        return None;
    }
    let flag_at = repeat_end;
    let (placement, transform_offset, tail_at) = match frame.get(flag_at)? {
        1 if ordinal.get() == 1 => (DesignComponentOccurrencePlacement::Base, None, flag_at + 1),
        1 => (
            DesignComponentOccurrencePlacement::Identity { ordinal },
            None,
            flag_at + 1,
        ),
        0 => {
            let transform = super::scopes::shared_frames::rigid_transform_at(frame, flag_at + 1)?;
            (
                DesignComponentOccurrencePlacement::Explicit { ordinal, transform },
                Some(flag_at + 1),
                flag_at + 1 + MATRIX_BYTES,
            )
        }
        _ => return None,
    };
    let (instance_name, after_name) = lp_utf16_bounded(frame, tail_at, 0..=frame.len() / 2)?;
    if frame.get(after_name..after_name + 5)? != [0; 5] {
        return None;
    }
    let marker_at = after_name + 5;
    let mut owner_end = marker_at;
    let owner_reference = crate::bytes::take_reference(frame, &mut owner_end)?;
    let (owner_entity, owner_type) = owner_reference.local()?;
    if owner_type.is_some() != component.1.is_some()
        || owner_end != frame.len()
        || owner_type.is_some_and(|guid| !guid.eq_ignore_ascii_case(OWNER_TYPE_GUID))
    {
        return None;
    }
    let absolute = |offset: usize| u64::try_from(start.checked_add(offset)?).ok();
    let mut occurrence = DesignComponentOccurrence::try_new_attributed(
        DesignComponentOccurrenceDraft {
            id: format!("{stream}:design-component-occurrence#{start}"),
            class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
            record_index,
            byte_offset: u64::try_from(start).ok()?,
            component_record_index,
            component_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(component_guid)
                .ok()?,
            occurrence_guid: crate::records::mesh::DesignOccurrenceKey::try_from(occurrence_key)
                .ok()?,
            placement,
            owner_entity,
        },
        DesignAttributedOccurrenceFrame {
            attributes,
            property_names,
            persistent_key,
            property_map_record_index,
            guid_marker,
            source_transform,
            ordinal_prefix,
            ordinal_prefix_bytes: u8::try_from(ordinal_prefix_bytes).ok()?,
            path_discriminator,
            key_record_index,
            key_segment_index,
            source_record_index,
            component_guid_offset: absolute(component_guid_at + 4)?,
            occurrence_guid_offset: absolute(occurrence_key_at + 4)?,
            transform_offset: match transform_offset {
                Some(offset) => Some(absolute(offset)?),
                None => None,
            },
            owner_entity_offset: absolute(marker_at + 1)?,
        },
    )
    .ok()?;
    if !instance_name.is_empty() {
        occurrence = occurrence.with_instance_name(instance_name).ok()?;
    }
    occurrence.owner_type_guid = owner_type
        .map(|guid| guid.to_owned().try_into())
        .transpose()
        .ok()?;
    Some(occurrence)
}

/// One leading-flag carrier frame: its identity flag and matrix precede the
/// GUIDs, and a matrix frame stores the matrix a second time after the body.
fn leading_flag_component_occurrence(
    bytes: &[u8],
    start: usize,
    end: usize,
    stream: &str,
) -> Option<DesignComponentOccurrence> {
    use crate::records::feature::assembly_features::{
        DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
        DesignLeadingFlagOccurrenceFrame,
    };
    let frame = bytes.get(start..end)?;
    let (class_tag, after_tag) = lp_ascii_filtered_view(frame, 0, 3..=3, u8::is_ascii_digit)?;
    let record_index = View::u32_le_at(frame, after_tag)?;
    let component_end = leading_prefix::COMPONENT_REFERENCE + MARKED_U64;
    if after_tag + 4 != leading_prefix::EMPTY_INSTANCE_NAME
        || frame.get(leading_prefix::EMPTY_INSTANCE_NAME..leading_prefix::PATH_MARKER)? != [0; 8]
        || frame.get(leading_prefix::PATH_MARKER) != Some(&leading_prefix::PATH_MARKER_VALUE)
        || View::u32_le_at(frame, leading_prefix::PATH_COUNT)? != leading_prefix::PATH_COUNT_VALUE
        || frame.get(leading_prefix::COMPONENT_REFERENCE) != Some(&1)
        || frame.get(component_end..leading_prefix::PATH_DISCRIMINATOR)? != [0; 2]
        || frame.get(leading_prefix::ATTRIBUTES_MARKER)
            != Some(&leading_prefix::ATTRIBUTES_MARKER_VALUE)
        || View::u32_le_at(frame, leading_prefix::ATTRIBUTE_COUNT)?
            != leading_prefix::ATTRIBUTE_COUNT_VALUE
    {
        return None;
    }
    let component_record_index = View::u64_le_at(frame, leading_prefix::COMPONENT_REFERENCE + 1)?;
    let ordinal_prefix = View::u16_le_at(frame, leading_prefix::ORDINAL_PREFIX)?;
    let ordinal =
        std::num::NonZeroU32::new(View::u32_le_at(frame, leading_prefix::OCCURRENCE_ORDINAL)?)?;
    let identity_flag = *frame.get(leading_prefix::IDENTITY_FLAG)?;
    let (source_placement, matrix) = match identity_flag {
        1 if ordinal.get() == 1 => (DesignComponentOccurrencePlacement::Base, None),
        1 => (
            DesignComponentOccurrencePlacement::Identity { ordinal },
            None,
        ),
        0 => {
            let transform =
                super::scopes::shared_frames::rigid_transform_at(frame, leading_prefix::LEN)?;
            let matrix = frame.get(leading_prefix::LEN..leading_prefix::LEN + MATRIX_BYTES)?;
            (
                DesignComponentOccurrencePlacement::Explicit { ordinal, transform },
                Some(matrix),
            )
        }
        _ => return None,
    };
    let body = leading_prefix::LEN + matrix.map_or(0, <[u8]>::len);
    let at = |offset: usize| body + offset;
    let (component_guid, after_component) =
        lp_utf16_bounded(frame, at(leading_body::CARRIER_GUID), 36..=36)?;
    let (occurrence_guid, after_occurrence) =
        lp_utf16_bounded(frame, at(leading_body::OCCURRENCE_GUID), 36..=36)?;
    let reference_end = at(leading_body::RECORD_REFERENCE) + MARKED_U64;
    let repeat_end = at(leading_body::COMPONENT_REFERENCE_REPEAT) + MARKED_U64;
    if after_component != at(leading_body::OCCURRENCE_GUID)
        || after_occurrence != at(leading_body::RECORD_REFERENCE)
        || frame.get(at(leading_body::RECORD_REFERENCE)) != Some(&1)
        || frame.get(reference_end..at(leading_body::PATH_MARKER))? != [0]
        || frame.get(at(leading_body::PATH_MARKER)) != Some(&leading_body::PATH_MARKER_VALUE)
        || View::u32_le_at(frame, at(leading_body::PATH_COUNT))? != leading_body::PATH_COUNT_VALUE
        || frame
            .get(at(leading_body::PATH_COUNT) + 4..at(leading_body::COMPONENT_REFERENCE_REPEAT))?
            != [0]
        || frame.get(at(leading_body::COMPONENT_REFERENCE_REPEAT)) != Some(&1)
        || View::u64_le_at(frame, at(leading_body::COMPONENT_REFERENCE_REPEAT) + 1)?
            != component_record_index
        || frame.get(repeat_end..at(leading_body::IDENTITY_FLAG_REPEAT))? != [0; 2]
    {
        return None;
    }
    let record_reference = View::u64_le_at(frame, at(leading_body::RECORD_REFERENCE) + 1)?;
    let mut tail = at(leading_body::LEN);
    let placement = match *frame.get(at(leading_body::IDENTITY_FLAG_REPEAT))? {
        1 if ordinal.get() == 1 => DesignComponentOccurrencePlacement::Base,
        1 => DesignComponentOccurrencePlacement::Identity { ordinal },
        0 => {
            let transform = super::scopes::shared_frames::rigid_transform_at(frame, tail)?;
            tail += MATRIX_BYTES;
            DesignComponentOccurrencePlacement::Explicit { ordinal, transform }
        }
        _ => return None,
    };
    let source_placement = (source_placement != placement).then_some(
        crate::records::feature::assembly_features::DesignOccurrenceSourcePlacement {
            transform: match source_placement {
                DesignComponentOccurrencePlacement::Explicit { transform, .. } => Some(transform),
                _ => None,
            },
        },
    );
    if frame.get(tail..tail + identity_tail::OWNER_MARKER)? != [0; 9]
        || frame.get(tail + identity_tail::OWNER_MARKER) != Some(&identity_tail::OWNER_MARKER_VALUE)
        || frame.get(tail + identity_tail::OWNER_ENTITY + 8..)? != [0; 2]
    {
        return None;
    }
    let owner_entity = View::u64_le_at(frame, tail + identity_tail::OWNER_ENTITY)?;
    let mut occurrence = DesignComponentOccurrence::try_new_leading_flag(
        DesignComponentOccurrenceDraft {
            id: format!("{stream}:design-component-occurrence#{start}"),
            class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
            record_index,
            byte_offset: u64::try_from(start).ok()?,
            component_record_index,
            component_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(component_guid)
                .ok()?,
            occurrence_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(occurrence_guid)
                .ok()?
                .into(),
            placement,
            owner_entity,
        },
        DesignLeadingFlagOccurrenceFrame {
            ordinal_prefix,
            record_reference,
            source_placement,
        },
    )
    .ok()?;
    occurrence.path_discriminator =
        std::num::NonZeroU32::new(View::u32_le_at(frame, leading_prefix::PATH_DISCRIMINATOR)?);
    Some(occurrence)
}

/// The object prelude of an attributed occurrence frame.
struct PropertyPrelude {
    names: Vec<String>,
    /// The record that maps the names to GUIDs, when the prelude names one.
    map_record_index: Option<u64>,
    persistent_key: String,
    end: usize,
}

fn occurrence_property_prelude(
    ctx: &DecodeContext<'_>,
    frame: &[u8],
    at: usize,
    record_index: u32,
    component: (u64, Option<&str>),
) -> Option<PropertyPrelude> {
    if frame.get(at) != Some(&0) {
        return None;
    }
    let count = View::u32_le_at(frame, at + 1)?;
    let count =
        cadmpeg_core::decode::bounded_len(u64::from(count), 5, frame.len().checked_sub(at + 5)?)?;
    if count == 0 {
        return None;
    }
    let mut at = at + 5;
    let mut names = ctx
        .alloc_filled(count, String::new(), "F3D occurrence property names")
        .ok()?;
    for slot in &mut names {
        let (name, end) = lp_ascii_filtered_view(frame, at, 1..=64, u8::is_ascii_alphanumeric)?;
        name.clone_into(slot);
        at = end;
    }
    if frame.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    if crate::bytes::take_reference(frame, &mut at)?.local()? != (u64::from(record_index), None) {
        return None;
    }
    let map_record_index = match crate::bytes::take_owned_reference(frame, &mut at)? {
        crate::bytes::Reference::Null => None,
        reference => match reference.into_local()? {
            (target, None) if target != 0 => Some(target),
            _ => return None,
        },
    };
    if component_reference(frame, &mut at)? != component {
        return None;
    }
    let (key, end) = lp_utf16_bounded(frame, at, 1..=64)?;
    Some(PropertyPrelude {
        names,
        map_record_index,
        persistent_key: key,
        end,
    })
}

fn has_empty_attributes(frame: &[u8]) -> bool {
    frame.get(empty_prefix::ATTRIBUTES_MARKER) == Some(&empty_prefix::ATTRIBUTES_MARKER_VALUE)
        && View::u32_le_at(frame, empty_prefix::ATTRIBUTE_COUNT)
            == Some(empty_prefix::ATTRIBUTE_COUNT_VALUE)
}

/// The field widths of a fixed untyped frame that move its later fields.
#[derive(Clone, Copy)]
struct FixedFrameShape {
    /// Bytes the empty attribute list adds before the ordinal.
    shift: usize,
    /// UTF-16 code units of the occurrence key.
    key_units: usize,
    /// UTF-16 code units of the instance name.
    name_units: usize,
    /// The record that a source reference in place of the separator names.
    source: Option<std::num::NonZeroU64>,
}

impl FixedFrameShape {
    /// Bytes a key shorter than a GUID removes before the repeated reference.
    fn short_key_bytes(self) -> usize {
        (GUID_UNITS_USIZE - self.key_units) * 2
    }

    /// Bytes a source reference adds in place of the separator byte.
    fn source_bytes(self) -> usize {
        self.source.map_or(0, |_| SOURCE_REFERENCE_SHIFT)
    }

    /// The offset of the field at `at` of the GUID-keyed, unnamed frame
    /// without a source reference.
    fn offset(self, at: usize) -> usize {
        let at_shifted = if at >= prefix::OCCURRENCE_ORDINAL {
            at + self.shift
        } else {
            at
        };
        let at_shifted = if at >= prefix::COMPONENT_REFERENCE_REPEAT {
            at_shifted + self.source_bytes()
        } else {
            at_shifted
        };
        if at >= prefix::COMPONENT_REFERENCE_REPEAT - 1 {
            at_shifted - self.short_key_bytes()
        } else {
            at_shifted
        }
    }

    /// The shape of `frame` when its key and instance-name lengths make the
    /// frame end where an identity or a matrix frame of those lengths ends.
    fn of(frame: &[u8], shift: usize) -> Option<Self> {
        let key_units = usize::try_from(View::u32_le_at(frame, prefix::OCCURRENCE_GUID + shift)?)
            .ok()
            .filter(|units| (1..=GUID_UNITS_USIZE).contains(units))?;
        let mut shape = Self {
            shift,
            key_units,
            name_units: 0,
            source: None,
        };
        let source_at = if shift == 0 {
            sourced_prefix::SOURCE_REFERENCE
        } else {
            empty_sourced_prefix::SOURCE_REFERENCE
        } - shape.short_key_bytes();
        shape.source = match frame.get(source_at)? {
            0 => None,
            1 if frame
                .get(source_at + MARKED_U64..source_at + SOURCE_REFERENCE_BYTES)?
                .iter()
                .all(|byte| *byte == 0) =>
            {
                Some(std::num::NonZeroU64::new(View::u64_le_at(
                    frame,
                    source_at + 1,
                )?)?)
            }
            _ => return None,
        };
        let (name_at, empty_length) = match frame.get(shape.offset(prefix::IDENTITY_FLAG))? {
            1 => (
                prefix::LEN + identity_tail::INSTANCE_NAME_LENGTH,
                BASE_FRAME_LENGTH,
            ),
            0 => (
                prefix::LEN + matrix_tail::INSTANCE_NAME_LENGTH,
                PLACED_FRAME_LENGTH,
            ),
            _ => return None,
        };
        shape.name_units = usize::try_from(View::u32_le_at(frame, shape.offset(name_at))?).ok()?;
        (frame.len().checked_sub(shape.offset(empty_length))? == shape.name_units.checked_mul(2)?)
            .then_some(shape)
    }
}

fn exact_component_occurrence_frame(
    bytes: &[u8],
    start: usize,
    end: usize,
    stream: &str,
) -> Option<DesignComponentOccurrence> {
    let frame = bytes.get(start..end)?;
    let shift = if has_empty_attributes(frame) {
        empty_prefix::LEN - prefix::LEN
    } else {
        0
    };
    match FixedFrameShape::of(frame, shift) {
        Some(shape) if shape.name_units == 0 && shape.key_units == GUID_UNITS_USIZE => {
            fixed_component_occurrence_frame(bytes, start, end, stream, shape)
        }
        Some(shape) => fixed_component_occurrence_frame(bytes, start, end, stream, shape)
            .or_else(|| typed_component_occurrence(frame, start, stream)),
        None => typed_component_occurrence(frame, start, stream),
    }
}

/// One fixed untyped frame, with or without the empty attribute list, with
/// the key and instance-name lengths of `shape`.
fn fixed_component_occurrence_frame(
    bytes: &[u8],
    start: usize,
    end: usize,
    stream: &str,
    shape: FixedFrameShape,
) -> Option<DesignComponentOccurrence> {
    const SUFFIX: &str = ":design-component-occurrence#";

    let FixedFrameShape {
        shift,
        name_units,
        key_units,
        source,
    } = shape;
    let empty_attributes = shift != 0;
    let name_bytes = name_units.checked_mul(2)?;
    let offset = |at: usize| shape.offset(at);
    let parsed = (|| {
        let (class_tag, after_tag) =
            lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
        if after_tag != start.checked_add(7)? {
            return None;
        }
        let record_index = View::u32_le_at(bytes, after_tag)?;
        let frame_length = (end.checked_sub(start)? + shape.short_key_bytes())
            .checked_sub(shift)?
            .checked_sub(shape.source_bytes())?
            .checked_sub(name_bytes)?;
        let at = |relative: usize| start + offset(relative);
        if !matches!(frame_length, BASE_FRAME_LENGTH | PLACED_FRAME_LENGTH)
            || bytes.get(at(prefix::EMPTY_INSTANCE_NAME)..at(prefix::PATH_MARKER))? != [0; 8]
            || bytes.get(at(prefix::PATH_MARKER)) != Some(&prefix::PATH_MARKER_VALUE)
            || View::u32_le_at(bytes, at(prefix::PATH_COUNT))? != prefix::PATH_COUNT_VALUE
            || (!empty_attributes
                && bytes.get(at(prefix::PATH_TERMINATOR)) != Some(&prefix::PATH_TERMINATOR_VALUE))
            || bytes.get(at(prefix::COMPONENT_REFERENCE)) != Some(&1)
            || bytes.get(at(prefix::COMPONENT_REFERENCE_REPEAT)) != Some(&1)
        {
            return None;
        }
        let component_record_index = View::u64_le_at(bytes, at(prefix::COMPONENT_REFERENCE) + 1)?;
        if View::u64_le_at(bytes, at(prefix::COMPONENT_REFERENCE_REPEAT) + 1)?
            != component_record_index
        {
            return None;
        }
        let occurrence_ordinal =
            std::num::NonZeroU32::new(View::u32_le_at(bytes, at(prefix::OCCURRENCE_ORDINAL))?)?;
        if View::u32_le_at(bytes, at(prefix::CARRIER_GUID)) != Some(GUID_UNITS)
            || bytes
                .get(at(prefix::CARRIER_GUID) + 4..at(prefix::OCCURRENCE_GUID))
                .is_none()
            || View::u32_le_at(bytes, at(prefix::OCCURRENCE_GUID)) != u32::try_from(key_units).ok()
            || bytes
                .get(at(prefix::OCCURRENCE_GUID) + 4..at(prefix::COMPONENT_REFERENCE_REPEAT - 1))
                .is_none()
            || bytes.get(
                at(prefix::COMPONENT_REFERENCE_REPEAT) + MARKED_U64..at(prefix::IDENTITY_FLAG),
            )? != [0; 2]
        {
            return None;
        }
        let tail = at(prefix::LEN);
        let name_end = |name_at: usize| name_at + 4 + name_bytes;
        let (placement, owner_entity, name_at) = match frame_length {
            BASE_FRAME_LENGTH => {
                let name_at = tail + identity_tail::INSTANCE_NAME_LENGTH;
                if bytes.get(at(prefix::IDENTITY_FLAG)) != Some(&1)
                    || View::u32_le_at(bytes, name_at)? != u32::try_from(name_units).ok()?
                    || bytes
                        .get(name_end(name_at)..tail + identity_tail::OWNER_MARKER + name_bytes)?
                        != [0; 5]
                    || bytes.get(tail + identity_tail::OWNER_MARKER + name_bytes)
                        != Some(&identity_tail::OWNER_MARKER_VALUE)
                    || bytes.get(
                        tail + identity_tail::OWNER_ENTITY + name_bytes + 8
                            ..at(BASE_FRAME_LENGTH) + name_bytes,
                    )? != [0; 2]
                {
                    return None;
                }
                (
                    if occurrence_ordinal.get() == 1 {
                        crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base
                    } else {
                        crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Identity { ordinal: occurrence_ordinal }
                    },
                    View::u64_le_at(bytes, tail + identity_tail::OWNER_ENTITY + name_bytes)?,
                    name_at,
                )
            }
            PLACED_FRAME_LENGTH => {
                let name_at = tail + matrix_tail::INSTANCE_NAME_LENGTH;
                if (class_tag == "256" && occurrence_ordinal.get() < 2)
                    || bytes.get(at(prefix::IDENTITY_FLAG)) != Some(&0)
                    || View::u32_le_at(bytes, name_at)? != u32::try_from(name_units).ok()?
                    || bytes
                        .get(name_end(name_at)..tail + matrix_tail::OWNER_MARKER + name_bytes)?
                        != [0; 5]
                    || bytes.get(tail + matrix_tail::OWNER_MARKER + name_bytes)
                        != Some(&matrix_tail::OWNER_MARKER_VALUE)
                    || bytes.get(
                        tail + matrix_tail::OWNER_ENTITY + name_bytes + 8
                            ..at(PLACED_FRAME_LENGTH) + name_bytes,
                    )? != [0; 2]
                {
                    return None;
                }
                let transform = super::scopes::shared_frames::rigid_transform_at(bytes, tail)?;
                (
                    crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Explicit {
                        ordinal: occurrence_ordinal,
                        transform,
                    },
                    View::u64_le_at(bytes, tail + matrix_tail::OWNER_ENTITY + name_bytes)?,
                    name_at,
                )
            }
            _ => return None,
        };
        let instance_name = if name_units == 0 {
            None
        } else {
            Some(lp_utf16_bounded(bytes, name_at, name_units..=name_units)?.0)
        };
        let class_tag = crate::design::decode::text::class_tag_from_view(class_tag).ok()?;
        let byte_offset = u64::try_from(start).ok()?;
        Some((
            class_tag,
            record_index,
            byte_offset,
            component_record_index,
            placement,
            owner_entity,
            instance_name,
        ))
    })();
    let (
        class_tag,
        record_index,
        byte_offset,
        component_record_index,
        placement,
        owner_entity,
        instance_name,
    ) = parsed?;
    let (component_guid, after_component) =
        lp_utf16_bounded(bytes, start + offset(prefix::CARRIER_GUID), 36..=36)?;
    let (occurrence_key, after_occurrence) = lp_utf16_bounded(
        bytes,
        start + offset(prefix::OCCURRENCE_GUID),
        key_units..=key_units,
    )?;
    if after_component != start + offset(prefix::OCCURRENCE_GUID)
        || after_occurrence != start + offset(prefix::COMPONENT_REFERENCE_REPEAT - 1)
    {
        return None;
    }
    let Ok(component_guid) = crate::records::mesh::DesignRelaxedGuidText::try_from(component_guid)
    else {
        return None;
    };
    let Ok(occurrence_guid) = crate::records::mesh::DesignOccurrenceKey::try_from(occurrence_key)
    else {
        return None;
    };
    let id = format!("{stream}{SUFFIX}{start}");
    let mut occurrence = DesignComponentOccurrence::try_new(
        crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
            id,
            class_tag,
            record_index,
            byte_offset,
            component_record_index,
            component_guid,
            occurrence_guid,
            placement,
            owner_entity,
        },
    )
    .ok()?;
    if empty_attributes {
        occurrence = occurrence.with_empty_attributes().ok()?;
    }
    if let Some(source) = source {
        occurrence = occurrence.with_source_record(source).ok()?;
    }
    if let Some(name) = instance_name {
        occurrence = occurrence.with_instance_name(name).ok()?;
    }
    occurrence.path_discriminator =
        std::num::NonZeroU32::new(View::u32_le_at(bytes, start + prefix::PATH_DISCRIMINATOR)?);
    Some(occurrence)
}

fn component_reference<'a>(bytes: &'a [u8], at: &mut usize) -> Option<(u64, Option<&'a str>)> {
    let crate::bytes::Reference::Local {
        target,
        inline_type_guid: inline_type,
    } = crate::bytes::take_reference(bytes, at)?
    else {
        return None;
    };
    if inline_type.is_some_and(|guid| {
        !guid.eq_ignore_ascii_case(crate::records::feature::occurrence_transfer::COMPONENT_TYPE)
    }) {
        return None;
    }
    Some((target, inline_type))
}

fn typed_component_occurrence(
    frame: &[u8],
    start: usize,
    stream: &str,
) -> Option<DesignComponentOccurrence> {
    use crate::records::feature::assembly_features::{
        DesignComponentOccurrenceDraft, DesignComponentOccurrencePlacement,
    };
    // A zero byte at the separator offset selects the separated frame. The
    // compact frame stores the presence byte of the repeated reference there.
    let (separated, repeat_at, flag_at) = match *frame.get(typed_prefix::SEPARATOR)? {
        typed_prefix::SEPARATOR_VALUE => (
            true,
            typed_prefix::COMPONENT_REFERENCE_REPEAT,
            typed_prefix::IDENTITY_FLAG,
        ),
        1 => (
            false,
            compact_prefix::COMPONENT_REFERENCE_REPEAT,
            compact_prefix::IDENTITY_FLAG,
        ),
        _ => return None,
    };
    // An instance name or a role only lengthens the tail, so the tail with an
    // empty name and an empty role is the minimum.
    let prefix_len = if separated {
        typed_prefix::LEN
    } else {
        compact_prefix::LEN
    };
    if frame.len() < prefix_len + typed_identity_tail::LEN {
        return None;
    }
    let (class_tag, after_tag) = lp_ascii_filtered_view(frame, 0, 3..=3, u8::is_ascii_digit)?;
    let record_index = View::u32_le_at(frame, after_tag)?;
    if frame.get(typed_prefix::EMPTY_INSTANCE_NAME..typed_prefix::PATH_MARKER)? != [0; 8]
        || frame.get(typed_prefix::PATH_MARKER) != Some(&typed_prefix::PATH_MARKER_VALUE)
        || View::u32_le_at(frame, typed_prefix::PATH_COUNT)? != typed_prefix::PATH_COUNT_VALUE
    {
        return None;
    }
    let mut at = typed_prefix::COMPONENT_REFERENCE;
    let component = component_reference(frame, &mut at)?;
    if component.1.is_none()
        || at != typed_prefix::PATH_DISCRIMINATOR
        || frame.get(typed_prefix::PATH_TERMINATOR) != Some(&typed_prefix::PATH_TERMINATOR_VALUE)
    {
        return None;
    }
    let ordinal =
        std::num::NonZeroU32::new(View::u32_le_at(frame, typed_prefix::OCCURRENCE_ORDINAL)?)?;
    let (component_guid, after_component) =
        lp_utf16_bounded(frame, typed_prefix::CARRIER_GUID, 36..=36)?;
    let (occurrence_guid, after_occurrence) =
        lp_utf16_bounded(frame, typed_prefix::OCCURRENCE_GUID, 36..=36)?;
    if after_component != typed_prefix::OCCURRENCE_GUID
        || after_occurrence != compact_prefix::COMPONENT_REFERENCE_REPEAT
    {
        return None;
    }
    at = repeat_at;
    if component_reference(frame, &mut at)? != component || at != flag_at {
        return None;
    }
    at += 1;
    let placement = match frame.get(flag_at)? {
        1 if ordinal.get() == 1 => DesignComponentOccurrencePlacement::Base,
        0 if class_tag != "256" || ordinal.get() > 1 => {
            if frame.len() < prefix_len + typed_matrix_tail::LEN {
                return None;
            }
            let transform = super::scopes::shared_frames::rigid_transform_at(frame, at)?;
            at += MATRIX_BYTES;
            DesignComponentOccurrencePlacement::Explicit { ordinal, transform }
        }
        _ => return None,
    };
    // The LP-UTF16 instance name, the LP-UTF16 role, one zero byte, then the
    // owner reference.
    let (instance_name, after_name) = lp_utf16_bounded(frame, at, 0..=frame.len() / 2)?;
    at = after_name;
    let (role, after_role) = lp_utf16_bounded(frame, at, 0..=TYPED_ROLE_UNIT_LIMIT)?;
    at = after_role;
    if frame.get(at) != Some(&0) {
        return None;
    }
    at += 1;
    let crate::bytes::Reference::Local {
        target: owner_entity,
        inline_type_guid: Some(owner_type),
    } = crate::bytes::take_reference(frame, &mut at)?
    else {
        return None;
    };
    if at != frame.len() || !owner_type.eq_ignore_ascii_case(OWNER_TYPE_GUID) {
        return None;
    }
    let mut occurrence = DesignComponentOccurrence::try_new_typed(
        DesignComponentOccurrenceDraft {
            id: format!("{stream}:design-component-occurrence#{start}"),
            class_tag: crate::design::decode::text::class_tag_from_view(class_tag).ok()?,
            record_index,
            byte_offset: u64::try_from(start).ok()?,
            component_record_index: component.0,
            component_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(component_guid)
                .ok()?,
            occurrence_guid: crate::records::mesh::DesignRelaxedGuidText::try_from(occurrence_guid)
                .ok()?
                .into(),
            placement,
            owner_entity,
        },
        separated,
        (!role.is_empty()).then_some(role),
    )
    .ok()?;
    if !instance_name.is_empty() {
        occurrence = occurrence.with_instance_name(instance_name).ok()?;
    }
    occurrence.path_discriminator =
        std::num::NonZeroU32::new(View::u32_le_at(frame, typed_prefix::PATH_DISCRIMINATOR)?);
    occurrence.owner_type_guid = Some(owner_type.to_owned().try_into().ok()?);
    Some(occurrence)
}

/// Naming space of one local component definition.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ComponentDefinition {
    /// Root entity of the component naming space.
    pub(crate) root_entity: u64,
    /// UUID that selects the component naming space.
    pub(crate) context_uuid: crate::records::mesh::DesignRelaxedGuidText,
    /// The component's name, when its definition record stores one.
    pub(crate) name: Option<String>,
}

/// Local component definitions of one Design stream.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StreamComponents {
    pub(crate) root_entities: std::collections::BTreeSet<u64>,
    /// Component definition record to the naming space whose binding it stores.
    pub(crate) roots: std::collections::BTreeMap<u64, ComponentDefinition>,
    /// Component definition placed by the root instance, when exactly one names it.
    pub(crate) root_component: Option<u64>,
    pub(crate) root_instances: std::collections::BTreeSet<u64>,
    /// Later revisions of a component definition record whose context binding
    /// is not the one that defines the component.
    pub(crate) revised_definitions: usize,
    /// Named empty-path root records without a decoded definition reference.
    pub(crate) unbound_root_instances: usize,
    /// Component-path records of the stream that no local path form reads,
    /// whatever their path elements are.
    pub(crate) unadmitted_paths: usize,
    /// Component-path records of the stream, whatever their form.
    pub(crate) stored_paths: usize,
    /// Component definition record to the properties it stores, where it
    /// stores any.
    pub(crate) properties:
        std::collections::BTreeMap<u64, super::component_properties::ComponentProperties>,
    /// Component definition records that do not have the specified form up to
    /// the end of their property groups.
    pub(crate) unread_properties: usize,
}

impl StreamComponents {
    pub(crate) fn cluster_owner(&self, entity: u64) -> Option<&ComponentDefinition> {
        let start = self
            .root_entities
            .iter()
            .copied()
            .chain(self.roots.values().map(|root| root.root_entity))
            .filter(|start| *start <= entity)
            .max()?;
        self.roots.values().find(|root| root.root_entity == start)
    }

    fn bind_roots(&mut self, bytes: &[u8], frames: impl IntoIterator<Item = (usize, usize)>) {
        let mut roots = std::collections::BTreeSet::new();
        let mut instances = Vec::new();
        for (start, end) in frames {
            if let Some(root) = root_instance_component(bytes, start, end) {
                roots.insert(root);
                if let Some(record) = View::u32_le_at(
                    bytes,
                    start + crate::layout::indexed_design_record_header::RECORD_INDEX,
                )
                .filter(|record| *record != 0)
                {
                    instances.push((u64::from(record), root));
                }
            } else if root_instance_path_count(bytes, start, end) == Some(0) {
                self.unbound_root_instances += 1;
            }
        }
        self.root_component = if roots.len() == 1 {
            roots.into_iter().next()
        } else {
            None
        };
        self.root_instances = instances
            .into_iter()
            .filter(|(_, component)| Some(*component) == self.root_component)
            .map(|(record, _)| record)
            .collect();
    }

    /// Bind each component definition record to the properties that its
    /// primary member stores.
    fn bind_properties<'a>(
        &mut self,
        members: impl IntoIterator<Item = (u64, u32, Option<&'a [u8]>)>,
    ) {
        for (record, version, member) in members {
            match member.and_then(|member| {
                super::component_properties::component_properties(member, version)
            }) {
                Some(read) => {
                    self.properties.insert(record, read);
                }
                None => self.unread_properties += 1,
            }
        }
    }

    /// Bind each definition frame to the naming space of its earliest
    /// binding. A later revision's binding selects the same naming space and
    /// is counted in `revised_definitions`.
    fn bind_definitions<'a>(
        &mut self,
        definitions: impl IntoIterator<
            Item = (u64, &'a crate::records::recipes::DesignComponentNamingSpace),
        >,
    ) {
        let mut root_offsets = std::collections::BTreeMap::<u64, u64>::new();
        for (frame_entity, space) in definitions {
            if let Some(earlier) = root_offsets.get(&frame_entity) {
                self.revised_definitions += 1;
                if *earlier < space.byte_offset {
                    continue;
                }
            }
            root_offsets.insert(frame_entity, space.byte_offset);
            self.roots.insert(
                frame_entity,
                ComponentDefinition {
                    root_entity: space.component_record_index,
                    context_uuid: space.context_uuid.clone(),
                    name: space.name.clone(),
                },
            );
        }
    }
}

/// The loss note for later component definition revisions across every
/// Design stream, when any stream has one.
pub(crate) fn revised_definitions_loss(
    components: &std::collections::BTreeMap<String, StreamComponents>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let revised = components
        .values()
        .map(|components| components.revised_definitions)
        .sum::<usize>();
    (revised != 0).then(|| {
        crate::loss::F3dLossCode::ComponentDefinitionRevised.note(format!(
            "{revised} later revision(s) of component definition records bind their own context UUID; the earliest record defines each component, and every bound UUID selects its naming space."
        ))
    })
}

/// Registered component entities with no context-UUID binding in this
/// document; the session reports the dropped naming spaces.
pub(crate) fn unbound_naming_spaces_loss(
    count: usize,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| crate::loss::F3dLossCode::ComponentNamingSpaceUnbound.note(format!(
        "{count} registered Design component(s) have no context-UUID binding in this document; their naming spaces were dropped and occurrences naming them stay unplaced."
    )))
}

pub(crate) fn unbound_roots_loss(
    components: &std::collections::BTreeMap<String, StreamComponents>,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let count = components
        .values()
        .map(|components| components.unbound_root_instances)
        .sum::<usize>();
    (count != 0).then(|| crate::loss::F3dLossCode::RootInstanceDefinitionUnbound.note(format!(
        "{count} named root-instance record(s) have empty paths without a decoded component-definition reference; these records do not bind a root definition."
    )))
}

/// Join every Design stream's component definition records to their naming
/// spaces and identify the root component. The map key is the native stream
/// scope of the Design `BulkStream`.
pub(crate) fn decode_local_components(
    scan: &ContainerScan,
    naming_spaces: &[crate::records::recipes::DesignComponentNamingSpace],
) -> Result<std::collections::BTreeMap<String, StreamComponents>, CodecError> {
    let mut out = std::collections::BTreeMap::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let scope = crate::ids::native_scope(&entry.name);
        let spaces = naming_spaces
            .iter()
            .filter(|space| crate::ids::native_stream(&space.id) == Some(scope.as_str()))
            .collect::<Vec<_>>();
        // A stream with no bound naming space contributes no entry: an empty
        // StreamComponents holds no definition and no root, so every lookup
        // misses the same way with or without it. Occurrences that name its
        // dropped components stay unplaced through the existing
        // NoRootComponent and DefinitionUnbound counts.
        if spaces.is_empty() {
            continue;
        }
        let Some(meta) = super::meta::metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let Ok(frames) = super::meta::scan_design_primary_frames(scan, &entry.name, &meta) else {
            continue;
        };
        let mut components = StreamComponents::default();
        let mut definitions = Vec::new();
        for space in spaces {
            components
                .root_entities
                .insert(space.component_record_index);
            let Ok(offset) = usize::try_from(space.byte_offset) else {
                continue;
            };
            let Some(frame) = frames
                .get(frames.partition_point(|frame| frame.end <= offset))
                .filter(|frame| frame.start <= offset)
            else {
                continue;
            };
            definitions.push((frame.entity_id, space));
        }
        components.bind_definitions(definitions);
        components.bind_properties(
            frames
                .iter()
                .filter(|frame| {
                    frame
                        .design_type
                        .type_guid
                        .as_str()
                        .eq_ignore_ascii_case(crate::records::body_ownership::COMPONENT_GUID)
                })
                .map(|frame| {
                    (
                        frame.entity_id,
                        frame.design_type.version,
                        bytes.get(frame.start..frame.member_end),
                    )
                }),
        );
        let root_frames = frames.iter().filter(|frame| {
            frame.design_type.module == "Component"
                && frame
                    .design_type
                    .type_guid
                    .as_str()
                    .eq_ignore_ascii_case(OCCURRENCE_PLACEMENT_TYPE_GUID)
        });
        components.bind_roots(bytes, root_frames.map(|frame| (frame.start, frame.end)));
        let meta_name = meta_stream_name(&entry.name);
        let magic = crate::metastream::serializer_magic(scan.entry_bytes(&meta_name)?, &meta_name)?;
        components.unadmitted_paths =
            crate::xref::unread_component_paths(bytes, &meta, Some(magic))?;
        components.stored_paths = crate::xref::stored_component_paths(bytes, &meta)?;
        out.insert(scope, components);
    }
    Ok(out)
}

fn root_instance_path_count(bytes: &[u8], start: usize, end: usize) -> Option<u32> {
    let frame = bytes.get(start..end)?;
    if frame.len() < empty_root_instance::LEN
        || View::u32_le_at(frame, root_instance::LEADING_ZERO)? != root_instance::LEADING_ZERO_VALUE
        || View::u32_le_at(frame, root_instance::INSTANCE_NAME_LENGTH)?
            != root_instance::INSTANCE_NAME_LENGTH_VALUE
        || frame.get(root_instance::INSTANCE_NAME..root_instance::PATH_MARKER)?
            != ROOT_INSTANCE_NAME
        || frame.get(root_instance::PATH_MARKER) != Some(&root_instance::PATH_MARKER_VALUE)
    {
        return None;
    }
    View::u32_le_at(frame, root_instance::PATH_COUNT)
}

/// Whether `record` is the instance record of the root component.
pub(crate) fn is_root_instance(record: &[u8]) -> bool {
    root_instance_path_count(record, 0, record.len()).is_some()
}

/// The component definition named by a root-instance placement record.
fn root_instance_component(bytes: &[u8], start: usize, end: usize) -> Option<u64> {
    let count = root_instance_path_count(bytes, start, end)?;
    let frame = bytes.get(start..end)?;
    if count == empty_root_frame::PATH_COUNT_VALUE {
        let (reference_at, flag_at, zero_at) = match frame.len() {
            empty_root_frame::LEN => (
                empty_root_frame::COMPONENT_REFERENCE,
                empty_root_frame::IDENTITY_FLAG,
                empty_root_frame::ZERO_TAIL,
            ),
            separated_root_frame::LEN
                if frame.get(separated_root_frame::REFERENCE_SEPARATOR)
                    == Some(&separated_root_frame::REFERENCE_SEPARATOR_VALUE) =>
            {
                (
                    separated_root_frame::COMPONENT_REFERENCE,
                    separated_root_frame::IDENTITY_FLAG,
                    separated_root_frame::ZERO_TAIL,
                )
            }
            _ => return None,
        };
        if frame.get(empty_root_frame::SEPARATOR) != Some(&empty_root_frame::SEPARATOR_VALUE)
            || View::u32_le_at(frame, empty_root_frame::WORD)? != empty_root_frame::WORD_VALUE
            || frame.get(flag_at) != Some(&empty_root_frame::IDENTITY_FLAG_VALUE)
            || frame.get(zero_at..)? != [0; 10]
        {
            return None;
        }
        let (carrier_guid, after_carrier) =
            lp_utf16_bounded(frame, empty_root_frame::CARRIER_GUID, 36..=36)?;
        let (occurrence_guid, after_occurrence) =
            lp_utf16_bounded(frame, empty_root_frame::OCCURRENCE_GUID, 36..=36)?;
        crate::records::mesh::DesignRelaxedGuidText::try_from(carrier_guid).ok()?;
        crate::records::mesh::DesignRelaxedGuidText::try_from(occurrence_guid).ok()?;
        if after_carrier != empty_root_frame::OCCURRENCE_GUID
            || after_occurrence != empty_root_frame::COMPONENT_REFERENCE
        {
            return None;
        }
        let mut at = reference_at;
        let (component, Some(_)) = component_reference(frame, &mut at)? else {
            return None;
        };
        return (at == flag_at).then_some(component);
    }
    if count != root_instance::PATH_COUNT_VALUE {
        return None;
    }
    if frame.len() < root_instance::LEN
        || frame.get(root_instance::COMPONENT_MARKER)
            != Some(&root_instance::COMPONENT_MARKER_VALUE)
    {
        return None;
    }
    View::u64_le_at(frame, root_instance::COMPONENT_REFERENCE)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::trivially_copy_pass_by_ref)]

    mod attributed_v2;
    mod component_path;
    mod current_pose;
    mod instance_names;
    mod leading_flag;
    mod original;
    mod unmarked;

    use super::{attributed_component_occurrence, root_instance_component};
    use crate::test_support::{indexed_header, lp_utf16};
    use cadmpeg_core::serde_erase::json;

    const COMPONENT: &str = "a989beb9-467b-4afa-9e90-a9329a2ca258";
    const OCCURRENCE: &str = "f2371d14-7339-4f5c-82a1-50ec8fca5597";

    fn guid(bytes: &mut [u8], at: usize, value: &str) {
        bytes[at..at + 4].copy_from_slice(&36_u32.to_le_bytes());
        for (ordinal, unit) in value.encode_utf16().enumerate() {
            bytes[at + 4 + ordinal * 2..at + 6 + ordinal * 2].copy_from_slice(&unit.to_le_bytes());
        }
    }

    fn exact_component_occurrence(
        bytes: &[u8],
        start: usize,
        stream: &str,
    ) -> Option<crate::records::feature::assembly_features::DesignComponentOccurrence> {
        let end = super::next_indexed_record_offset(bytes, start.checked_add(1)?)?;
        super::exact_component_occurrence_frame(bytes, start, end, stream)
    }

    fn common(frame_length: usize, ordinal: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"256", 20);
        bytes.resize(frame_length, 0);
        bytes[19] = 1;
        bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
        bytes[24] = 1;
        bytes[25..33].copy_from_slice(&10_u64.to_le_bytes());
        bytes[40..44].copy_from_slice(&ordinal.to_le_bytes());
        guid(&mut bytes, 44, COMPONENT);
        guid(&mut bytes, 120, OCCURRENCE);
        bytes[197] = 1;
        bytes[198..206].copy_from_slice(&10_u64.to_le_bytes());
        bytes
    }

    fn empty_attribute_frame(matrix: bool) -> Vec<u8> {
        let mut frame = common(if matrix { 357 } else { 229 }, if matrix { 2 } else { 1 });
        if matrix {
            for (i, value) in [
                1.0_f64, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0,
            ]
            .into_iter()
            .enumerate()
            {
                frame[209 + i * 8..217 + i * 8].copy_from_slice(&value.to_le_bytes());
            }
            frame[346] = 1;
        } else {
            frame[208] = 1;
            frame[218] = 1;
        }
        frame[39] = 1;
        frame.splice(40..40, [0; 4]);
        indexed_header(&mut frame, *b"333", 21);
        frame
    }

    #[test]
    fn empty_attribute_occurrence_forms_validate_offsets_and_refuse_missing_bytes() {
        for matrix in [false, true] {
            let frame = empty_attribute_frame(matrix);
            let record =
                exact_component_occurrence(&frame, 0, "f3d:Design/BulkStream.dat").unwrap();
            assert_eq!(record.component_guid.as_str(), COMPONENT);
            assert_eq!(record.occurrence_guid.as_str(), OCCURRENCE);
            assert_eq!(record.occurrence_ordinal(), if matrix { 2 } else { 1 });
            assert_eq!(record.transform().map(|v| v.offset), matrix.then_some(213));
            if let Some(transform) = record.transform() {
                let expected: crate::records::sketch_placement::SketchPlacementMatrix = [
                    [1.0, 0.0, 0.0, 2.0],
                    [0.0, 1.0, 0.0, 3.0],
                    [0.0, 0.0, 1.0, 4.0],
                    [0.0, 0.0, 0.0, 1.0],
                ]
                .try_into()
                .unwrap();
                assert_eq!(transform.value, expected);
            }
            let wire = json::to_value(&record).unwrap();
            assert_eq!(wire["component_guid_offset"], 52);
            assert_eq!(wire["occurrence_guid_offset"], 128);
            assert_eq!(wire["owner_entity_offset"], if matrix { 351 } else { 223 });
            let decoded: super::DesignComponentOccurrence = json::from_value(wire.clone()).unwrap();
            assert_eq!(decoded, record);
            for field in [
                "component_guid_offset",
                "occurrence_guid_offset",
                "owner_entity_offset",
            ] {
                let mut changed = wire.clone();
                changed[field] = cadmpeg_core::json!(wire[field].as_u64().unwrap() + 1);
                assert!(json::from_value::<super::DesignComponentOccurrence>(changed).is_err());
            }
            if matrix {
                let mut changed = wire.clone();
                changed["transform_offset"] = cadmpeg_core::json!(214);
                assert!(json::from_value::<super::DesignComponentOccurrence>(changed).is_err());
            }
            let mut nonzero = frame.clone();
            nonzero[40..44].copy_from_slice(&1_u32.to_le_bytes());
            assert!(exact_component_occurrence(&nonzero, 0, "f3d:Design/BulkStream.dat").is_none());
            assert!(
                attributed_component_occurrence(&nonzero, 0, "f3d:Design/BulkStream.dat").is_none()
            );
            let mut truncated = frame;
            truncated.remove(truncated.len() - 12);
            assert!(
                exact_component_occurrence(&truncated, 0, "f3d:Design/BulkStream.dat").is_none()
            );
        }
    }

    #[test]
    fn fixed_identity_later_ordinal_has_an_exact_loss() {
        let mut frame = common(229, 2);
        frame[208] = 1;
        frame[218] = 1;
        indexed_header(&mut frame, *b"333", 21);
        let record = exact_component_occurrence(&frame, 0, "f3d:Design/BulkStream.dat").unwrap();
        let why = super::unproven_identity(&record).unwrap();
        assert!(why.contains("ordinal 2"));
        assert!(why.contains(&record.id));
        let wire = json::to_value(&record).unwrap();
        assert!(json::from_value::<super::DesignComponentOccurrence>(wire).is_err());
    }

    #[test]
    fn fixed_component_occurrence_frames_distinguish_seed_and_generated_placements() {
        let mut seed = common(229, 1);
        seed[208] = 1;
        seed[218] = 1;
        indexed_header(&mut seed, *b"333", 21);
        let seed = exact_component_occurrence(&seed, 0, "f3d:Design/BulkStream.dat")
            .expect("seed occurrence");
        assert_eq!(seed.component_guid.as_str(), COMPONENT);
        assert_eq!(seed.occurrence_guid.as_str(), OCCURRENCE);
        assert_eq!(seed.occurrence_ordinal(), 1);
        assert_eq!(seed.transform(), None);

        let mut generated = common(357, 2);
        let transform: [[f64; 4]; 4] = [
            [1.0, 0.0, 0.0, 2.0],
            [0.0, 1.0, 0.0, 3.0],
            [0.0, 0.0, 1.0, 4.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for (ordinal, value) in transform.into_iter().flatten().enumerate() {
            generated[209 + ordinal * 8..217 + ordinal * 8].copy_from_slice(&value.to_le_bytes());
        }
        generated[346] = 1;
        indexed_header(&mut generated, *b"325", 21);
        let generated = exact_component_occurrence(&generated, 0, "f3d:Design/BulkStream.dat")
            .expect("generated occurrence");
        assert_eq!(generated.occurrence_ordinal(), 2);
        assert_eq!(
            generated.transform().map(|frame| frame.value),
            Some(transform.try_into().unwrap())
        );
        assert_eq!(generated.transform().map(|frame| frame.offset), Some(209));

        let mut legacy = common(229, 1);
        legacy[4..7].copy_from_slice(b"327");
        legacy[208] = 1;
        legacy[218] = 1;
        indexed_header(&mut legacy, *b"333", 21);
        let legacy = exact_component_occurrence(&legacy, 0, "f3d:Design/BulkStream.dat")
            .expect("legacy occurrence");
        assert_eq!(legacy.component_guid.as_str(), COMPONENT);
        assert_eq!(legacy.occurrence_guid.as_str(), OCCURRENCE);

        let mut legacy_placed = common(357, 1);
        legacy_placed[4..7].copy_from_slice(b"327");
        for (ordinal, value) in transform.into_iter().flatten().enumerate() {
            legacy_placed[209 + ordinal * 8..217 + ordinal * 8]
                .copy_from_slice(&value.to_le_bytes());
        }
        legacy_placed[346] = 1;
        indexed_header(&mut legacy_placed, *b"325", 21);
        let legacy_placed =
            exact_component_occurrence(&legacy_placed, 0, "f3d:Design/BulkStream.dat")
                .expect("legacy placed occurrence");
        assert_eq!(legacy_placed.occurrence_ordinal(), 1);
        assert_eq!(
            legacy_placed.transform().map(|frame| frame.value),
            Some(transform.try_into().unwrap())
        );

        // The carrier class tag is a per-file dynamic value, so the fixed frame
        // alone identifies the carrier and a third tag reads the same members.
        let mut dynamic_tag = common(357, 1);
        dynamic_tag[4..7].copy_from_slice(b"336");
        for (ordinal, value) in transform.into_iter().flatten().enumerate() {
            dynamic_tag[209 + ordinal * 8..217 + ordinal * 8].copy_from_slice(&value.to_le_bytes());
        }
        dynamic_tag[346] = 1;
        indexed_header(&mut dynamic_tag, *b"325", 21);
        let dynamic_tag = exact_component_occurrence(&dynamic_tag, 0, "f3d:Design/BulkStream.dat")
            .expect("dynamic-tag placed occurrence");
        assert_eq!(dynamic_tag.class_tag.as_str(), "336");
        assert_eq!(dynamic_tag.occurrence_ordinal(), 1);
        assert_eq!(
            dynamic_tag.transform().map(|frame| frame.value),
            Some(transform.try_into().unwrap())
        );

        // A class-256 carrier still cannot use a placed frame for ordinal one.
        let mut placed_seed = common(357, 1);
        for (ordinal, value) in transform.into_iter().flatten().enumerate() {
            placed_seed[209 + ordinal * 8..217 + ordinal * 8].copy_from_slice(&value.to_le_bytes());
        }
        placed_seed[346] = 1;
        indexed_header(&mut placed_seed, *b"325", 21);
        assert!(exact_component_occurrence(&placed_seed, 0, "f3d:Design/BulkStream.dat").is_none());
    }

    #[test]
    fn component_occurrence_frames_store_their_containing_component_root() {
        let mut identity = common(229, 1);
        identity[208] = 1;
        identity[218] = 1;
        identity[219..227].copy_from_slice(&277_u64.to_le_bytes());
        indexed_header(&mut identity, *b"333", 21);
        let identity = exact_component_occurrence(&identity, 0, "f3d:Design/BulkStream.dat")
            .expect("identity occurrence");
        assert_eq!(identity.owner_entity, 277);

        let mut placed = common(357, 2);
        for (ordinal, value) in [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ]
        .into_iter()
        .enumerate()
        {
            placed[209 + ordinal * 8..217 + ordinal * 8].copy_from_slice(&f64::to_le_bytes(value));
        }
        placed[346] = 1;
        placed[347..355].copy_from_slice(&277_u64.to_le_bytes());
        indexed_header(&mut placed, *b"325", 21);
        let placed = exact_component_occurrence(&placed, 0, "f3d:Design/BulkStream.dat")
            .expect("placed occurrence");
        assert_eq!(placed.owner_entity, 277);
    }

    #[test]
    fn root_instance_record_names_the_root_component_definition() {
        let mut record = Vec::new();
        indexed_header(&mut record, *b"339", 548);
        record.extend_from_slice(&0_u32.to_le_bytes());
        record.extend_from_slice(&12_u32.to_le_bytes());
        record.extend_from_slice(b"rootInstance");
        record.push(1);
        record.extend_from_slice(&1_u32.to_le_bytes());
        record.push(1);
        record.extend_from_slice(&276_u64.to_le_bytes());
        record.extend_from_slice(&[0; 7]);
        assert_eq!(root_instance_component(&record, 0, record.len()), Some(276));

        let mut components = super::StreamComponents::default();
        components.bind_roots(&record, [(0, record.len())]);
        assert_eq!(components.root_component, Some(276));
        assert_eq!(
            components.root_instances,
            std::collections::BTreeSet::from([548])
        );

        let mut empty_attributes = record.clone();
        *empty_attributes.last_mut().unwrap() = 1;
        empty_attributes.extend_from_slice(&0_u32.to_le_bytes());
        assert_eq!(
            root_instance_component(&empty_attributes, 0, empty_attributes.len()),
            Some(276)
        );
        let mut renamed = record.clone();
        renamed[19..31].copy_from_slice(b"rootInstancf");
        assert_eq!(root_instance_component(&renamed, 0, renamed.len()), None);
        let mut two_elements = record;
        two_elements[32..36].copy_from_slice(&2_u32.to_le_bytes());
        assert_eq!(
            root_instance_component(&two_elements, 0, two_elements.len()),
            None
        );
    }

    fn push_ascii(bytes: &mut Vec<u8>, value: &str) {
        bytes.extend_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(value.as_bytes());
    }

    /// An attributed occurrence frame with a decimal occurrence key, its
    /// second occurrence (index 1), and a matrix.
    fn attributed(key: &str, index: u32, ordinal: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"373", 20);
        bytes.extend_from_slice(&[0; 8]);
        bytes.push(1);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&187_u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        bytes.extend_from_slice(&index.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        push_ascii(&mut bytes, "GatedByParent");
        push_ascii(&mut bytes, "IntrinsicMetaTypebool");
        bytes.push(0);
        push_ascii(&mut bytes, "ResolutionTime");
        push_ascii(&mut bytes, "IntrinsicMetaTypeHString");
        lp_utf16(&mut bytes, "");
        bytes.extend_from_slice(&[0; 2]);
        bytes.extend_from_slice(&ordinal.to_le_bytes());
        lp_utf16(&mut bytes, COMPONENT);
        lp_utf16(&mut bytes, key);
        bytes.push(1);
        bytes.extend_from_slice(&139_u64.to_le_bytes());
        bytes.extend_from_slice(&[0, 1, 1, 0, 0, 0, 0]);
        bytes.push(1);
        bytes.extend_from_slice(&187_u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        bytes.push(0);
        let transform: [[f64; 4]; 4] = [
            [1.0, 0.0, 0.0, 2.0],
            [0.0, 1.0, 0.0, 3.0],
            [0.0, 0.0, 1.0, 4.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for value in transform.into_iter().flatten() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&6_u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        indexed_header(&mut bytes, *b"262", 20);
        bytes
    }

    #[test]
    fn attributed_occurrence_retains_a_source_design_reference() {
        let plain = attributed("34", 1, 2);
        let marker = plain
            .windows(9)
            .position(|window| window[0] == 1 && window[1..] == 187_u64.to_le_bytes())
            .expect("first component reference");
        let repeat = plain[marker + 1..]
            .windows(9)
            .position(|window| window[0] == 1 && window[1..] == 187_u64.to_le_bytes())
            .expect("repeated component reference")
            + marker
            + 1;
        assert_eq!(plain[repeat - 1], 0);
        let mut bytes = plain[..repeat - 1].to_vec();
        bytes.push(1);
        bytes.extend_from_slice(&90_u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        bytes.extend_from_slice(&plain[repeat..]);

        let occurrence = attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat")
            .expect("occurrence with a source reference");
        assert_eq!(occurrence.component_record_index, 187);
        assert_eq!(
            occurrence.transform().expect("matrix").value.rows()[2][3],
            4.0
        );
        let wire = json::to_value(&occurrence).unwrap();
        assert_eq!(wire["attributed"]["source_record_index"], 90);
        let round_trip: crate::records::feature::assembly_features::DesignComponentOccurrence =
            json::from_value(wire).unwrap();
        assert_eq!(round_trip, occurrence);

        let plain_wire = json::to_value(
            attributed_component_occurrence(&plain, 0, "f3d:Design/BulkStream.dat")
                .expect("occurrence without a source reference"),
        )
        .unwrap();
        assert!(plain_wire["attributed"]
            .get("source_record_index")
            .is_none());

        // A serialized zero source target is not a reference.
        let mut zero = json::to_value(&occurrence).unwrap();
        zero["attributed"]["source_record_index"] = cadmpeg_core::json!(0);
        assert!(json::from_value::<
            crate::records::feature::assembly_features::DesignComponentOccurrence,
        >(zero)
        .is_err());

        // A zero target is not a reference.
        let target = repeat;
        bytes[target..target + 8].fill(0);
        assert!(attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").is_none());
    }

    /// An attributed frame whose source reference names record 90.
    fn attributed_with_source_record() -> Vec<u8> {
        let plain = attributed("34", 1, 2);
        let marker = plain
            .windows(9)
            .position(|window| window[0] == 1 && window[1..] == 187_u64.to_le_bytes())
            .expect("first component reference");
        let repeat = plain[marker + 1..]
            .windows(9)
            .position(|window| window[0] == 1 && window[1..] == 187_u64.to_le_bytes())
            .expect("repeated component reference")
            + marker
            + 1;
        let mut bytes = plain[..repeat - 1].to_vec();
        bytes.push(1);
        bytes.extend_from_slice(&90_u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 2]);
        bytes.extend_from_slice(&plain[repeat..]);
        bytes
    }

    /// `frame` with a reference to record 90 in place of the separator byte
    /// before the repeated component reference.
    fn with_source_reference(mut frame: Vec<u8>, separator: usize) -> Vec<u8> {
        assert_eq!(frame[separator..separator + 2], [0, 1]);
        let mut reference = vec![1];
        reference.extend_from_slice(&90_u64.to_le_bytes());
        reference.extend_from_slice(&[0; 2]);
        frame.splice(separator..=separator, reference);
        frame
    }

    /// An untyped fixed frame without attributes.
    fn plain_fixed_frame(matrix: bool) -> Vec<u8> {
        let mut frame = empty_attribute_frame(matrix);
        frame[39] = 0;
        frame.drain(40..44);
        frame
    }

    #[test]
    fn a_fixed_occurrence_reads_the_source_reference_before_its_repeated_component() {
        const STREAM: &str = "f3d:Design/BulkStream.dat";
        for empty_attributes in [false, true] {
            for matrix in [false, true] {
                let (frame, separator) = if empty_attributes {
                    (empty_attribute_frame(matrix), 200)
                } else {
                    (plain_fixed_frame(matrix), 196)
                };
                let without = exact_component_occurrence(&frame, 0, STREAM).unwrap();
                assert_eq!(without.source_record_index(), None);
                let sourced = with_source_reference(frame, separator);
                let length = match (empty_attributes, matrix) {
                    (false, false) => 239,
                    (false, true) => 367,
                    (true, false) => 243,
                    (true, true) => 371,
                };
                let mut paired_header = Vec::new();
                indexed_header(&mut paired_header, *b"333", 21);
                assert!(sourced.ends_with(&paired_header));
                assert_eq!(sourced.len(), length + paired_header.len());
                let record = exact_component_occurrence(&sourced, 0, STREAM).unwrap();
                assert_eq!(record.source_record_index(), Some(90));
                assert_eq!(
                    record.component_record_index,
                    without.component_record_index
                );
                assert_eq!(record.component_guid, without.component_guid);
                assert_eq!(record.occurrence_guid, without.occurrence_guid);
                assert_eq!(record.placement(), without.placement());
                assert_eq!(record.owner_entity, without.owner_entity);

                let (wire, plain) = (
                    json::to_value(&record).unwrap(),
                    json::to_value(&without).unwrap(),
                );
                assert_eq!(wire["source_record_index"], 90);
                assert!(plain.get("source_record_index").is_none());
                for (field, moved) in [
                    ("component_guid_offset", 0),
                    ("occurrence_guid_offset", 0),
                    ("owner_entity_offset", 10),
                ] {
                    assert_eq!(
                        wire[field].as_u64().unwrap(),
                        plain[field].as_u64().unwrap() + moved,
                        "{field}"
                    );
                }
                assert_eq!(
                    record.transform().map(|transform| transform.offset),
                    without.transform().map(|transform| transform.offset + 10)
                );
                assert_eq!(
                    json::from_value::<super::DesignComponentOccurrence>(wire.clone()).unwrap(),
                    record
                );
                let mut unsourced = wire;
                unsourced
                    .as_object_mut()
                    .unwrap()
                    .remove("source_record_index");
                assert!(json::from_value::<super::DesignComponentOccurrence>(unsourced).is_err());

                let mut null = sourced.clone();
                null[separator + 1..separator + 9].fill(0);
                assert!(exact_component_occurrence(&null, 0, STREAM).is_none());
                for (at, value) in [(0, 2), (9, 7), (10, 7)] {
                    let mut refused = sourced.clone();
                    refused[separator + at] = value;
                    assert!(exact_component_occurrence(&refused, 0, STREAM).is_none());
                }
            }
        }
    }

    #[test]
    fn a_sourced_frame_with_another_key_or_a_name_is_unread() {
        const STREAM: &str = "f3d:Design/BulkStream.dat";
        let library = format!("board|sheet|{}|x|R12", "f".repeat(18));
        assert_eq!(library.len(), 36);
        for (key, name) in [("7", ""), (&library, ""), (OCCURRENCE, "Bracket:Left")] {
            let units = |text: &str| u32::try_from(text.len()).unwrap().to_le_bytes();
            let utf16 = |text: &str| {
                text.encode_utf16()
                    .flat_map(u16::to_le_bytes)
                    .collect::<Vec<_>>()
            };
            let mut frame = plain_fixed_frame(true);
            frame[337..341].copy_from_slice(&units(name));
            frame.splice(341..341, utf16(name));
            frame.splice(124..196, utf16(key));
            frame[120..124].copy_from_slice(&units(key));
            let without = exact_component_occurrence(&frame, 0, STREAM).unwrap();
            assert_eq!(without.occurrence_guid.as_str(), key);
            assert_eq!(without.instance_name().unwrap_or_default(), name);
            let sourced = with_source_reference(frame, 124 + 2 * key.len());
            assert!(exact_component_occurrence(&sourced, 0, STREAM).is_none());

            let source = std::num::NonZeroU64::new(90).unwrap();
            let wire = json::to_value(&without).unwrap();
            assert!(without.with_source_record(source).is_err());
            let sourced = with_source_reference(plain_fixed_frame(true), 196);
            let sourced = exact_component_occurrence(&sourced, 0, STREAM).unwrap();
            let mut refused = json::to_value(&sourced).unwrap();
            for field in ["occurrence_guid", "instance_name", "owner_entity_offset"] {
                if let Some(value) = wire.get(field) {
                    refused[field] = value.clone();
                }
            }
            refused["owner_entity_offset"] =
                cadmpeg_core::json!(refused["owner_entity_offset"].as_u64().unwrap() + 10);
            assert!(json::from_value::<super::DesignComponentOccurrence>(refused).is_err());
            assert!(name.is_empty() || sourced.with_instance_name(name.to_owned()).is_err());
        }
    }

    /// The admitted offsets and the give-up texts of `frames`, in this order
    /// with records 20, 21 and so on. The type row registers the records of
    /// `registered`.
    fn admitted(frames: &[&[u8]], registered: &[u64]) -> (Vec<u64>, Vec<String>) {
        let admitted = admitted_frames(frames, registered);
        (
            admitted
                .occurrences
                .iter()
                .map(super::DesignComponentOccurrence::byte_offset)
                .collect(),
            admitted
                .given_up
                .iter()
                .map(|frame| frame.reason().1.to_owned())
                .collect(),
        )
    }

    fn admitted_frames(frames: &[&[u8]], registered: &[u64]) -> super::AdmittedOccurrences {
        let mut bytes = Vec::new();
        let mut primary = std::collections::BTreeSet::new();
        for (record, frame) in (20_u32..).zip(frames) {
            let start = bytes.len();
            primary.insert((
                u64::from(record),
                cadmpeg_core::decode::u64_from_index(start),
            ));
            bytes.extend_from_slice(frame);
            bytes[start + 7..start + 11].copy_from_slice(&record.to_le_bytes());
        }
        let typed = primary
            .iter()
            .copied()
            .filter(|(record, _)| registered.contains(record))
            .collect();
        crate::test_support::with_decode_context(|ctx| {
            super::admitted_stream_occurrences(
                ctx,
                &bytes,
                "Design/BulkStream.dat",
                &std::collections::BTreeMap::new(),
                &std::collections::BTreeSet::from([90]),
                &primary,
                &typed,
            )
            .unwrap()
        })
    }

    #[test]
    fn a_sourced_frame_names_its_assumed_layout_and_the_key_that_it_yields() {
        use crate::loss::F3dLossCode;
        let plain = plain_fixed_frame(false);
        let sourced = with_source_reference(plain_fixed_frame(true), 196);
        let codes = |frames: &[&[u8]]| {
            admitted_frames(frames, &[])
                .losses
                .into_iter()
                .map(|loss| loss.code)
                .collect::<Vec<_>>()
        };
        assert!(codes(&[&plain]).is_empty());
        assert_eq!(
            codes(&[&sourced]),
            [F3dLossCode::LocalOccurrenceSourceFrameAssumed.kind()]
        );
        assert_eq!(
            codes(&[&sourced, &plain]),
            [
                F3dLossCode::LocalOccurrenceCarrierAssumed.kind(),
                F3dLossCode::LocalOccurrenceSourceFrameAssumed.kind()
            ]
        );
    }

    /// An occurrence `record` of the component `target` in the component with
    /// the root entity `owner`; `sourced` gives it a source reference.
    fn link(
        record: u32,
        target: u64,
        owner: u64,
        sourced: bool,
    ) -> super::DesignComponentOccurrence {
        let link = super::DesignComponentOccurrence::try_new(
            crate::records::feature::assembly_features::DesignComponentOccurrenceDraft {
                id: format!("f3d:Design/BulkStream.dat:design-component-occurrence#{record}"),
                class_tag: "256".to_owned().try_into().unwrap(),
                record_index: record,
                byte_offset: u64::from(record),
                component_record_index: target,
                component_guid: format!("00000000-0000-4000-8000-{target:012}")
                    .try_into()
                    .unwrap(),
                occurrence_guid: format!("00000000-0000-4000-9000-{record:012}")
                    .try_into()
                    .unwrap(),
                placement: crate::records::feature::assembly_features::DesignComponentOccurrencePlacement::Base,
                owner_entity: owner,
            },
        )
        .unwrap();
        if sourced {
            link.with_source_record(std::num::NonZeroU64::new(90).unwrap())
                .unwrap()
        } else {
            link
        }
    }

    fn no_frame(_: &super::DesignComponentOccurrence) -> Option<super::RecordFrame<'static>> {
        None
    }

    /// The records left of `links` in a stream whose component definition
    /// records 10, 20, 30 and so on have the root entities 11, 21, 31 and so
    /// on. The root component is 10, and record 25 is another definition record
    /// of the entity 21.
    fn left_of(links: &[super::DesignComponentOccurrence], known: bool) -> Vec<u32> {
        let mut components = super::StreamComponents {
            root_component: Some(10),
            ..Default::default()
        };
        for (record, root_entity) in [(10, 11), (20, 21), (25, 21), (30, 31), (40, 41), (50, 51)] {
            components.roots.insert(
                record,
                super::ComponentDefinition {
                    root_entity,
                    context_uuid: COMPONENT.to_owned().try_into().unwrap(),
                    name: None,
                },
            );
        }
        let mut left = links.to_vec();
        let (mut losses, mut given_up) = (Vec::new(), Vec::new());
        super::yield_placed_components(
            &mut left,
            known.then_some(&components),
            &mut super::DroppedFrames {
                frame: &no_frame,
                stream: "Design/BulkStream.dat",
                losses: &mut losses,
                given_up: &mut given_up,
            },
        )
        .unwrap();
        let dropped = links.len() - left.len();
        assert_eq!(losses.len(), if dropped == 0 { 0 } else { dropped + 1 });
        assert_eq!(
            losses.last().map(|loss| loss.code.clone()),
            (dropped != 0).then(|| crate::loss::F3dLossCode::LocalOccurrenceCarrierAssumed.kind())
        );
        left.iter().map(|link| link.record_index).collect()
    }

    #[test]
    fn a_sourced_frame_yields_a_component_that_another_frame_form_places() {
        let sourced = |record, target, owner| link(record, target, owner, true);
        let plain = |record, target, owner| link(record, target, owner, false);
        for known in [false, true] {
            // The other frame places the component, also where the root
            // component does not reach that frame.
            for owner in [11, 999] {
                assert_eq!(
                    left_of(&[sourced(1, 20, 11), plain(2, 20, owner)], known),
                    [2]
                );
            }
            // Other components, and several frames with a source reference.
            assert_eq!(
                left_of(
                    &[sourced(1, 20, 11), sourced(2, 20, 11), plain(3, 30, 11)],
                    known
                ),
                [1, 2, 3]
            );
        }
        // Two definition records of one component.
        let revised = [sourced(1, 25, 11), plain(2, 20, 11)];
        assert_eq!(left_of(&revised, true), [2]);
        assert_eq!(left_of(&revised, false), [1, 2]);
        // One component GUID under two records without a definition.
        let mut named = sourced(1, 60, 11);
        named.component_guid = "ABCDEF00-0000-4000-8000-000000000070"
            .to_owned()
            .try_into()
            .unwrap();
        let mut other = plain(2, 70, 11);
        other.component_guid = "abcdef00-0000-4000-8000-000000000070"
            .to_owned()
            .try_into()
            .unwrap();
        assert_eq!(left_of(&[named, other], true), [2]);
        // The root component itself has its root instance.
        assert_eq!(left_of(&[sourced(1, 10, 31)], true), Vec::<u32>::new());
    }

    #[test]
    fn a_sourced_frame_yields_a_component_that_holds_a_placed_one() {
        let sourced = |record, target, owner| link(record, target, owner, true);
        let plain = |record, target, owner| link(record, target, owner, false);
        // Component 30 holds 40, and 40 holds 50, which the root component
        // holds too.
        let nested = [plain(1, 40, 31), plain(2, 50, 41)];
        let with = |more: &[super::DesignComponentOccurrence]| {
            left_of(&[&nested[..], more].concat(), true)
        };
        assert_eq!(with(&[sourced(3, 30, 11)]), [1, 2, 3]);
        assert_eq!(with(&[sourced(3, 30, 11), plain(4, 50, 11)]), [1, 2, 4]);
        // The second place of component 50 is one that nothing reaches.
        assert_eq!(with(&[sourced(3, 30, 11), plain(4, 50, 999)]), [1, 2, 3, 4]);
        // A frame inside the component yields alone.
        assert_eq!(
            left_of(
                &[sourced(1, 30, 11), sourced(2, 40, 31), plain(3, 40, 11)],
                true
            ),
            [1, 3]
        );
        // Links that form a cycle end.
        assert_eq!(
            left_of(
                &[plain(1, 40, 31), plain(2, 30, 41), sourced(3, 50, 11)],
                true
            ),
            [1, 2, 3]
        );
    }

    #[test]
    fn a_sourced_frame_takes_no_occurrence_from_another_frame_form() {
        let plain = plain_fixed_frame(false);
        let sourced = with_source_reference(plain_fixed_frame(true), 196);
        let after_plain = cadmpeg_core::decode::u64_from_index(plain.len());
        let after_sourced = cadmpeg_core::decode::u64_from_index(sourced.len());
        for registered in [&[][..], &[20], &[21], &[20, 21]] {
            for (frames, kept) in [
                ([&plain[..], &sourced], 0),
                ([&sourced, &plain], after_sourced),
            ] {
                let (offsets, texts) = admitted(&frames, registered);
                assert_eq!(offsets, [kept], "{registered:?}");
                let [text] = &texts[..] else {
                    panic!("one given-up frame: {texts:?}")
                };
                assert!(text.contains("with a source reference yield"), "{text}");
            }
        }
        // Keys compare without case.
        let mut upper = sourced.clone();
        for unit in upper[124..196].chunks_exact_mut(2) {
            unit[0] = unit[0].to_ascii_uppercase();
        }
        assert_ne!(upper, sourced);
        let (offsets, _) = admitted(&[&upper, &plain], &[]);
        assert_eq!(offsets, [after_sourced]);
        // Two frames of the other form still refuse each other.
        let (offsets, texts) = admitted(&[&plain, &sourced, &plain], &[]);
        assert!(offsets.is_empty());
        assert_eq!(texts.len(), 3);
        // Sourced frames follow the key rules among themselves.
        let (offsets, _) = admitted(&[&sourced, &sourced], &[]);
        assert!(offsets.is_empty());
        let (offsets, _) = admitted(&[&sourced, &sourced], &[21]);
        assert_eq!(offsets, [after_sourced]);
        // Another key leaves both frames, in the order of the stream.
        let mut other = sourced;
        other[124] ^= 1;
        let (offsets, texts) = admitted(&[&other, &plain], &[]);
        assert_eq!((offsets, texts.len()), (vec![0, after_sourced], 0));
        let (offsets, _) = admitted(&[&plain, &other], &[]);
        assert_eq!(offsets, [0, after_plain]);
    }

    #[test]
    fn a_fixed_source_record_is_a_nonzero_index_inside_the_address_range() {
        let frame = with_source_reference(plain_fixed_frame(true), 196);
        let record = exact_component_occurrence(&frame, 0, "f3d:Design/BulkStream.dat").unwrap();
        let wire = json::to_value(&record).unwrap();
        for value in [cadmpeg_core::json!(0), cadmpeg_core::json!(null)] {
            let mut refused = wire.clone();
            refused["source_record_index"] = value;
            assert!(json::from_value::<super::DesignComponentOccurrence>(refused).is_err());
        }

        let mut plain = json::to_value(
            exact_component_occurrence(&plain_fixed_frame(true), 0, "f3d:Design/BulkStream.dat")
                .unwrap(),
        )
        .unwrap();
        let moved = u64::MAX - 355;
        for field in [
            "byte_offset",
            "component_guid_offset",
            "occurrence_guid_offset",
            "transform_offset",
            "owner_entity_offset",
        ] {
            plain[field] = cadmpeg_core::json!(plain[field].as_u64().unwrap() + moved);
        }
        let plain = json::from_value::<super::DesignComponentOccurrence>(plain).unwrap();
        let source = std::num::NonZeroU64::new(90).unwrap();
        assert!(plain.with_source_record(source).is_err());
    }

    #[test]
    fn only_a_fixed_untyped_frame_states_a_source_beside_its_attributes() {
        let record = attributed_component_occurrence(
            &attributed_with_source_record(),
            0,
            "f3d:Design/BulkStream.dat",
        )
        .unwrap();
        let mut wire = json::to_value(&record).unwrap();
        assert!(wire.get("source_record_index").is_none());
        wire["source_record_index"] = cadmpeg_core::json!(90);
        assert!(json::from_value::<super::DesignComponentOccurrence>(wire).is_err());

        let mut typed = typed_fixed(false, false);
        typed[4..7].copy_from_slice(b"256");
        let typed = exact_component_occurrence(&typed, 0, "f3d:Design/BulkStream.dat").unwrap();
        let mut wire = json::to_value(&typed).unwrap();
        wire["source_record_index"] = cadmpeg_core::json!(90);
        assert!(json::from_value::<super::DesignComponentOccurrence>(wire).is_err());
    }

    #[test]
    fn an_occurrence_with_an_unregistered_source_projects_with_a_loss() {
        for (bytes, located) in [
            (attributed_with_source_record(), false),
            (with_source_reference(plain_fixed_frame(true), 196), true),
        ] {
            check_source_registration(&bytes, located);
        }
    }

    fn check_source_registration(bytes: &[u8], located: bool) {
        use crate::metastream::MetaStream;
        let row = |guid: &str, entities: &[u64]| crate::records::entity_header::SegmentTypeData {
            byte_offset: 0,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: 0,
            base_type_guid: crate::records::entity_header::BaseTypeGuid::Absent,
            version: 0,
            version_offset: 0,
            module: "Component".to_owned(),
            entities: crate::records::identity::ReferenceRun::unlocated(entities.to_vec()),
        };
        let meta_with = |source: &[u64], other: &[u64]| MetaStream {
            types: vec![
                row(
                    crate::records::feature::assembly_features::OCCURRENCE_SOURCE_TYPE_GUID,
                    source,
                ),
                row("00112233-4455-4677-8899-AABBCCDDEEFF", other),
            ],
            records: Vec::new(),
            secondary_records: Vec::new(),
        };
        let scan = |meta: &MetaStream| {
            let admitted = crate::test_support::with_decode_context(|ctx| {
                super::admitted_stream_occurrences(
                    ctx,
                    bytes,
                    "Design/BulkStream.dat",
                    &std::collections::BTreeMap::new(),
                    &super::occurrence_source_entities(meta),
                    &std::collections::BTreeSet::from([(20, 0)]),
                    &std::collections::BTreeSet::new(),
                )
                .unwrap()
            });
            let (frame, losses) = admitted.losses.into_iter().partition::<Vec<_>, _>(|loss| {
                loss.code == crate::loss::F3dLossCode::LocalOccurrenceSourceFrameAssumed.kind()
            });
            assert_eq!(frame.len(), usize::from(located));
            (admitted.occurrences, losses)
        };

        // The source type row lists the target: the occurrence projects.
        let (kept, losses) = scan(&meta_with(&[90], &[]));
        assert_eq!(kept.len(), 1);
        assert!(losses.is_empty());

        // Another type lists the target, or no row lists it: the readable
        // occurrence still projects, with a loss naming the assumption.
        for meta in [
            meta_with(&[], &[90]),
            meta_with(&[91], &[90]),
            meta_with(&[], &[]),
        ] {
            let (kept, losses) = scan(&meta);
            assert_eq!(kept.len(), 1);
            assert_eq!(kept[0].source_record_index(), Some(90));
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code,
                crate::loss::F3dLossCode::LocalOccurrenceSourceUnregistered.kind()
            );
            assert!(losses[0].message.contains("source record 90"));
            let frame = super::frame_at("Design/BulkStream.dat", 0).unwrap();
            assert_eq!(losses[0].provenance, located.then_some(frame));
        }
    }

    #[test]
    fn an_attributed_frame_that_yields_states_no_source_loss() {
        let mut bytes = attributed_with_source_record();
        let second = cadmpeg_core::decode::u64_from_index(bytes.len());
        let mut registered = attributed("34", 1, 2);
        registered[7..11].copy_from_slice(&21_u32.to_le_bytes());
        bytes.extend_from_slice(&registered);
        let admitted = crate::test_support::with_decode_context(|ctx| {
            super::admitted_stream_occurrences(
                ctx,
                &bytes,
                "Design/BulkStream.dat",
                &std::collections::BTreeMap::new(),
                &std::collections::BTreeSet::new(),
                &std::collections::BTreeSet::from([(20, 0), (21, second)]),
                &std::collections::BTreeSet::from([(21, second)]),
            )
            .unwrap()
        });
        assert_eq!(admitted.occurrences.len(), 1);
        assert_eq!(admitted.occurrences[0].byte_offset(), second);
        // The yielded frame is given up whole, and its give-up is its one
        // loss.
        assert!(admitted.losses.is_empty(), "{:#?}", admitted.losses);
        let [frame] = admitted.given_up.as_slice() else {
            panic!("one given-up frame: {:#?}", admitted.given_up);
        };
        // The frame runs to the next indexed record header.
        let end = crate::metastream::next_indexed_record_offset(&bytes, 1).unwrap();
        assert_eq!(frame.span(), ("Design/BulkStream.dat", 0..end));
        let (cause, text) = frame.reason();
        assert_eq!(cause, cadmpeg_ir::unknown::part::Cause::Undecoded);
        assert!(
            text.contains("yield to a registered frame of the same occurrence"),
            "{text}"
        );
    }

    #[test]
    fn attributed_component_occurrence_frame_reads_a_decimal_occurrence_key() {
        let bytes = attributed("34", 1, 2);
        let occurrence = attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat")
            .expect("attributed occurrence");
        assert_eq!(occurrence.occurrence_guid.as_str(), "34");
        assert_eq!(occurrence.component_guid.as_str(), COMPONENT);
        assert_eq!(occurrence.component_record_index, 187);
        assert_eq!(occurrence.occurrence_ordinal(), 2);
        assert_eq!(occurrence.owner_entity, 6);
        let transform = occurrence.transform().expect("matrix");
        assert_eq!(transform.value.rows()[2][3], 4.0);
        let wire = json::to_value(&occurrence).unwrap();
        assert_eq!(wire["attributed"]["key_record_index"], 139);
        assert_eq!(wire["attributed"]["key_segment_index"], 1);
        assert_eq!(wire["attributed"]["attributes"][0]["name"], "GatedByParent");
        let round_trip: crate::records::feature::assembly_features::DesignComponentOccurrence =
            json::from_value(wire).unwrap();
        assert_eq!(round_trip, occurrence);

        // A path discriminator is independent of the occurrence ordinal.
        let bytes = attributed(OCCURRENCE, 1, 2);
        assert!(attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").is_some());
        let bytes = attributed("34", 0, 2);
        let occurrence = attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat")
            .expect("independent path discriminator");
        let wire = json::to_value(&occurrence).unwrap();
        assert_eq!(wire["attributed"]["path_discriminator"], 0);
        assert_eq!(wire["occurrence_ordinal"], 2);
    }

    #[test]
    fn fixture_attributed_occurrence_retains_all_three_typed_properties() {
        let bytes = crate::test_support::verification::bytes(
            "xref/attributed-occurrence.bin",
            include_bytes!("../../test_support/xref/attributed-occurrence.bin"),
        );
        let occurrence = attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat")
            .expect("original attributed occurrence");
        let wire = json::to_value(&occurrence).unwrap();
        assert_eq!(wire["attributed"]["key_segment_index"], 10);
        assert_eq!(
            wire["attributed"]["attributes"],
            cadmpeg_core::json!([
                {"name":"GatedByParent","value":{"type":"bool","value":false}},
                {"name":"ResolutionTime","value":{"type":"text","value":""}},
                {"name":"SelfGated","value":{"type":"bool","value":false}}
            ])
        );
        let decoded: crate::records::feature::assembly_features::DesignComponentOccurrence =
            json::from_value(wire).unwrap();
        assert_eq!(decoded, occurrence);
    }

    #[test]
    fn fixture_named_root_instance_uses_the_root_component_reader() {
        let bytes = crate::test_support::verification::bytes(
            "xref/root-instance.bin",
            include_bytes!("../../test_support/xref/root-instance.bin"),
        );
        assert_eq!(root_instance_component(&bytes, 0, bytes.len()), Some(3));
        assert!(attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").is_none());
    }

    #[test]
    fn earliest_definition_binding_defines_the_component() {
        let space = |byte_offset: u64, context_uuid: &str| {
            crate::records::recipes::DesignComponentNamingSpace {
                id: format!(
                    "f3d:Design/BulkStream.dat:design-component-naming-space#{byte_offset}"
                ),
                byte_offset,
                component_record_index: 17,
                context_uuid: crate::records::mesh::DesignRelaxedGuidText::try_from(
                    context_uuid.to_owned(),
                )
                .unwrap(),
                context_uuid_offset: byte_offset + 12,
                name: Some("Feet".to_owned()),
                name_offset: Some(byte_offset + 88),
                body_context: None,
            }
        };
        let later = space(400, OCCURRENCE);
        let earlier = space(100, COMPONENT);
        let mut components = super::StreamComponents::default();
        components.bind_definitions([(16, &later), (16, &earlier)]);
        assert_eq!(components.roots[&16].context_uuid.as_str(), COMPONENT);
        assert_eq!(components.revised_definitions, 1);

        let streams = std::collections::BTreeMap::from([("f3d:Design".to_owned(), components)]);
        let loss = super::revised_definitions_loss(&streams).expect("revision loss");
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::ComponentDefinitionRevised.kind()
        );
        let unrevised = std::collections::BTreeMap::from([(
            "f3d:Design".to_owned(),
            super::StreamComponents::default(),
        )]);
        assert!(super::revised_definitions_loss(&unrevised).is_none());
    }

    /// A component definition record that stores `part_number`, or no property
    /// group.
    fn aggregate(part_number: Option<&str>) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"259", 22);
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 1]);
        bytes.extend_from_slice(&1.0_f32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&u32::from(part_number.is_some()).to_le_bytes());
        if let Some(part_number) = part_number {
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&1_u32.to_le_bytes());
            for text in ["Part Number", part_number] {
                bytes.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
                bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
            }
        }
        bytes.extend_from_slice(&301_u64.to_le_bytes());
        bytes
    }

    #[test]
    fn each_definition_record_states_its_own_properties() {
        let (first, other, plain) = (
            aggregate(Some("W-1")),
            aggregate(Some("W-2")),
            aggregate(None),
        );
        let mut components = super::StreamComponents::default();
        components.bind_properties([
            (22, 23, Some(first.as_slice())),
            (23, 23, Some(other.as_slice())),
            (24, 23, Some(plain.as_slice())),
            (25, 23, Some(&first[..40])),
            (26, 23, None),
        ]);
        let part_numbers = components
            .properties
            .iter()
            .map(|(record, properties)| (*record, properties.part_number.as_deref()))
            .collect::<Vec<_>>();
        assert_eq!(
            part_numbers,
            [(22, Some("W-1")), (23, Some("W-2")), (24, None)]
        );
        assert_eq!(components.unread_properties, 2);
    }

    fn typed_reference(bytes: &mut Vec<u8>, target: u64, kind: &str) {
        bytes.push(1);
        bytes.extend_from_slice(&target.to_le_bytes());
        push_ascii(bytes, kind);
        bytes.extend_from_slice(&[0; 2]);
    }

    fn typed_fixed(separated: bool, matrix: bool) -> Vec<u8> {
        typed_fixed_with_role(separated, matrix, "")
    }

    fn typed_fixed_with_role(separated: bool, matrix: bool, role: &str) -> Vec<u8> {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"311", 20);
        bytes.extend_from_slice(&[0; 8]);
        bytes.push(1);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        let kind = crate::records::feature::occurrence_transfer::COMPONENT_TYPE;
        typed_reference(&mut bytes, 10, kind);
        bytes.extend_from_slice(&[0; 5]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        lp_utf16(&mut bytes, COMPONENT);
        lp_utf16(&mut bytes, OCCURRENCE);
        if separated {
            bytes.push(0);
        }
        typed_reference(&mut bytes, 10, kind);
        bytes.push(u8::from(!matrix));
        if matrix {
            for value in [
                1.0_f64, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0,
            ] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&[0; 4]);
        lp_utf16(&mut bytes, role);
        bytes.push(0);
        typed_reference(&mut bytes, 277, super::OWNER_TYPE_GUID);
        indexed_header(&mut bytes, *b"333", 21);
        bytes
    }

    #[test]
    fn typed_component_occurrence_reads_a_nonempty_role_and_shifts_its_owner_offset() {
        let role = "00000000-aaaa-bbbb-cccc-dddddddddddd_urn:example:role?version=1";
        let units = u64::try_from(role.encode_utf16().count()).unwrap();
        for (separated, matrix, owner_offset) in [
            (true, false, 299),
            (true, true, 427),
            (false, false, 298),
            (false, true, 426),
        ] {
            let frame = typed_fixed_with_role(separated, matrix, role);
            let mut bytes = vec![0; 17];
            bytes.extend_from_slice(&frame);
            let occurrence = exact_component_occurrence(&bytes, 17, "f3d:Design/BulkStream.dat")
                .expect("typed occurrence with a role");
            assert_eq!(occurrence.typed_role(), Some(role));
            assert_eq!(occurrence.owner_entity, 277);
            assert_eq!(occurrence.component_record_index, 10);
            let wire = json::to_value(&occurrence).unwrap();
            assert_eq!(wire["role"], role);
            assert_eq!(wire["owner_entity_offset"], 17 + owner_offset + 2 * units);
            let restored: crate::records::feature::assembly_features::DesignComponentOccurrence =
                json::from_value(wire.clone()).unwrap();
            assert_eq!(restored, occurrence);
            let mut shifted = wire;
            shifted["owner_entity_offset"] = (17 + owner_offset).into();
            assert!(json::from_value::<
                crate::records::feature::assembly_features::DesignComponentOccurrence,
            >(shifted)
            .is_err());
            let mut truncated = frame.clone();
            truncated.remove(truncated.len() - 12);
            assert!(
                exact_component_occurrence(&truncated, 0, "f3d:Design/BulkStream.dat").is_none()
            );
        }
        let empty =
            exact_component_occurrence(&typed_fixed(false, false), 0, "f3d:Design/BulkStream.dat")
                .unwrap();
        assert_eq!(empty.typed_role(), None);
        assert!(json::to_value(&empty).unwrap().get("role").is_none());
    }

    #[test]
    fn typed_component_occurrence_frames_read_both_separator_forms() {
        for (separated, matrix, length, owner_offset) in [
            (true, false, 349, 299),
            (true, true, 477, 427),
            (false, false, 348, 298),
            (false, true, 476, 426),
        ] {
            let frame = typed_fixed(separated, matrix);
            assert_eq!(frame.len(), length + 11);
            let mut bytes = vec![0; 17];
            bytes.extend_from_slice(&frame);
            let occurrence = exact_component_occurrence(&bytes, 17, "f3d:Design/BulkStream.dat")
                .expect("typed occurrence");
            assert_eq!(occurrence.component_record_index, 10);
            assert_eq!(occurrence.owner_entity, 277);
            assert_eq!(occurrence.component_guid.as_str(), COMPONENT);
            assert_eq!(occurrence.occurrence_guid.as_str(), OCCURRENCE);
            assert_eq!(occurrence.occurrence_ordinal(), 1);
            let wire = json::to_value(&occurrence).unwrap();
            assert_eq!(wire["component_guid_offset"], 17 + 88);
            assert_eq!(wire["occurrence_guid_offset"], 17 + 164);
            assert_eq!(wire["owner_entity_offset"], 17 + owner_offset);
            assert_eq!(wire["owner_type_guid"], super::OWNER_TYPE_GUID);
            let restored: crate::records::feature::assembly_features::DesignComponentOccurrence =
                json::from_value(wire).unwrap();
            assert_eq!(restored, occurrence);
            if matrix {
                let transform = occurrence.transform().expect("matrix");
                assert_eq!(transform.offset, 17 + 288 + u64::from(separated));
                assert_eq!(transform.value.rows()[0][3], 2.0);
                assert_eq!(transform.value.rows()[1][3], 3.0);
                assert_eq!(transform.value.rows()[2][3], 4.0);
            } else {
                assert!(occurrence.transform().is_none());
            }
        }
    }

    #[test]
    fn separated_typed_matrix_occurrence_passes_native_validation() {
        let frame = typed_fixed(true, true);
        let occurrence = exact_component_occurrence(&frame, 0, "f3d:Design/BulkStream.dat")
            .expect("separated matrix occurrence");
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
        crate::test_support::native_fixture::f3d_native_mut(&mut ir)
            .design_component_occurrences
            .push(occurrence);
        let findings = crate::test_support::with_decode_context(|ctx| {
            crate::validate::validate_native(ctx, &ir).expect("native validation")
        });
        assert!(findings.iter().all(|finding| {
            !finding.message.contains("component occurrence")
                && !finding.message.contains("occurrence definition pose")
        }));
    }

    #[test]
    fn typed_component_occurrence_requires_equal_local_references_and_exact_closure() {
        for (separated, matrix, repeat_at, flag_at, owner_at) in [
            (true, false, 237, 288, 298),
            (true, true, 237, 288, 426),
            (false, false, 236, 287, 297),
            (false, true, 236, 287, 425),
        ] {
            let frame = typed_fixed(separated, matrix);
            for changed_at in [
                repeat_at + 1,
                repeat_at + 13,
                flag_at + 1 + usize::from(matrix) * 128,
                owner_at + 13,
                owner_at + 49,
                79,
            ] {
                let mut changed = frame.clone();
                changed[changed_at] ^= 1;
                assert!(
                    exact_component_occurrence(&changed, 0, "f3d:Design/BulkStream.dat").is_none(),
                    "changed {changed_at}"
                );
            }
            let owner_guid = owner_at + 13..owner_at + 49;
            assert_eq!(
                &frame[owner_guid.clone()],
                super::OWNER_TYPE_GUID.as_bytes()
            );
            let mut other_owner = frame.clone();
            other_owner[owner_guid].copy_from_slice(
                crate::records::feature::occurrence_transfer::COMPONENT_TYPE.as_bytes(),
            );
            assert!(
                exact_component_occurrence(&other_owner, 0, "f3d:Design/BulkStream.dat").is_none()
            );
            let mut truncated = frame.clone();
            truncated.remove(truncated.len() - 12);
            assert!(
                exact_component_occurrence(&truncated, 0, "f3d:Design/BulkStream.dat").is_none()
            );
            let mut extended = frame;
            extended.insert(extended.len() - 11, 0);
            assert!(
                exact_component_occurrence(&extended, 0, "f3d:Design/BulkStream.dat").is_none()
            );
        }
        let mut bad_separator = typed_fixed(true, false);
        bad_separator[236] = 1;
        assert!(
            exact_component_occurrence(&bad_separator, 0, "f3d:Design/BulkStream.dat").is_none()
        );
        let mut bad_matrix = typed_fixed(false, true);
        bad_matrix[288..296].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(exact_component_occurrence(&bad_matrix, 0, "f3d:Design/BulkStream.dat").is_none());
    }

    #[test]
    fn attributed_occurrence_accepts_a_typed_prefix_and_closing_owner() {
        let mut bytes = attributed("34", 0, 2);
        let owner_at = bytes.len() - 22;
        let repeat_at = owner_at - 9 - 128 - 1 - 11;
        for (at, kind) in [
            (owner_at + 9, super::OWNER_TYPE_GUID),
            (
                repeat_at + 9,
                crate::records::feature::occurrence_transfer::COMPONENT_TYPE,
            ),
            (
                33,
                crate::records::feature::occurrence_transfer::COMPONENT_TYPE,
            ),
        ] {
            let mut inline = Vec::new();
            push_ascii(&mut inline, kind);
            bytes.splice(at..at, inline);
        }
        let occurrence = attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat")
            .expect("typed attributed occurrence");
        assert_eq!(occurrence.component_record_index, 187);
        assert_eq!(occurrence.owner_entity, 6);
        assert_eq!(occurrence.occurrence_guid.as_str(), "34");
        let wire = json::to_value(&occurrence).unwrap();
        assert_eq!(
            wire["attributed"]["attributes"].as_array().unwrap().len(),
            2
        );
        assert_eq!(wire["attributed"]["path_discriminator"], 0);
        assert_eq!(wire["attributed"]["key_record_index"], 139);
        assert_eq!(wire["attributed"]["key_segment_index"], 1);
        let matrix_at = usize::try_from(occurrence.transform().unwrap().offset).unwrap();
        let mut unequal = bytes.clone();
        unequal[matrix_at - 51] ^= 1;
        assert!(
            attributed_component_occurrence(&unequal, 0, "f3d:Design/BulkStream.dat").is_none()
        );
        bytes[matrix_at - 1] = 1;
        bytes.drain(matrix_at..matrix_at + 128);
        let identity = attributed_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat")
            .expect("typed attributed identity");
        assert_eq!(identity.occurrence_ordinal(), 2);
        assert!(identity.transform().is_none());
    }

    #[test]
    fn empty_root_path_uses_its_separate_typed_definition_reference() {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"311", 20);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        push_ascii(&mut bytes, "rootInstance");
        bytes.push(1);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.push(0);
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        lp_utf16(&mut bytes, COMPONENT);
        lp_utf16(&mut bytes, OCCURRENCE);
        typed_reference(
            &mut bytes,
            10,
            crate::records::feature::occurrence_transfer::COMPONENT_TYPE,
        );
        bytes.push(1);
        bytes.extend_from_slice(&[0; 10]);
        assert_eq!(bytes.len(), 255);
        assert_eq!(root_instance_component(&bytes, 0, bytes.len()), Some(10));
        let mut components = super::StreamComponents::default();
        components.bind_roots(&bytes, [(0, bytes.len())]);
        assert_eq!(components.root_component, Some(10));
        assert_eq!(components.unbound_root_instances, 0);
        for at in [36, 37, 202, 244, 245] {
            let mut changed = bytes.clone();
            changed[at] ^= 1;
            assert_eq!(root_instance_component(&changed, 0, changed.len()), None);
        }
        let mut separated = bytes.clone();
        separated.insert(193, 0);
        assert_eq!(separated.len(), 256);
        assert_eq!(
            root_instance_component(&separated, 0, separated.len()),
            Some(10)
        );
        separated[193] = 1;
        assert_eq!(
            root_instance_component(&separated, 0, separated.len()),
            None
        );
        bytes.push(0);
        assert_eq!(root_instance_component(&bytes, 0, bytes.len()), None);
    }

    #[test]
    fn empty_root_path_does_not_bind_a_definition_and_has_a_loss() {
        let mut bytes = Vec::new();
        indexed_header(&mut bytes, *b"311", 20);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        push_ascii(&mut bytes, "rootInstance");
        bytes.push(1);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        typed_reference(&mut bytes, 10, COMPONENT);
        assert_eq!(
            super::root_instance_path_count(&bytes, 0, bytes.len()),
            Some(0)
        );
        assert_eq!(root_instance_component(&bytes, 0, bytes.len()), None);
        assert_eq!(super::root_instance_path_count(&bytes, 0, 35), None);
        let mut components = super::StreamComponents::default();
        let unbound_end = bytes.len();
        indexed_header(&mut bytes, *b"311", 21);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        push_ascii(&mut bytes, "rootInstance");
        bytes.push(1);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&10_u64.to_le_bytes());
        components.bind_roots(&bytes, [(0, unbound_end), (unbound_end, bytes.len())]);
        assert_eq!(components.root_component, Some(10));
        assert_eq!(components.unbound_root_instances, 1);
        let streams = std::collections::BTreeMap::from([("f3d:Design".to_owned(), components)]);
        let loss = super::unbound_roots_loss(&streams).expect("empty root path loss");
        assert_eq!(
            loss.code,
            crate::loss::F3dLossCode::RootInstanceDefinitionUnbound.kind()
        );
        assert!(!loss.message.contains("their root definitions are unbound"));
        assert!(loss
            .message
            .contains("these records do not bind a root definition"));
        assert!(super::unbound_roots_loss(&std::collections::BTreeMap::default()).is_none());
    }
    #[test]
    fn primary_index_selects_one_occurrence_envelope_and_reports_the_other() {
        let mut bytes = typed_fixed(false, false);
        let second = bytes.len();
        bytes.extend_from_slice(&typed_fixed(false, true));
        let parse = || {
            vec![
                exact_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").unwrap(),
                exact_component_occurrence(&bytes, second, "f3d:Design/BulkStream.dat").unwrap(),
            ]
        };
        for selected in [0, u64::try_from(second).unwrap()] {
            let mut occurrences = parse();
            let count = super::admit_occurrence_envelopes(
                &mut occurrences,
                &std::collections::BTreeSet::from([(20, selected)]),
                &std::collections::BTreeSet::from([(20, selected)]),
            );
            assert_eq!(count, 1);
            assert_eq!(occurrences.len(), 1);
            assert_eq!(occurrences[0].byte_offset(), selected);
            let loss = super::superseded_occurrences_loss(count).unwrap();
            assert_eq!(
                loss.code,
                crate::loss::F3dLossCode::LocalOccurrenceEnvelopeSuperseded.kind()
            );
        }
        let mut occurrences = parse();
        assert_eq!(
            super::admit_occurrence_envelopes(
                &mut occurrences,
                &std::collections::BTreeSet::default(),
                &std::collections::BTreeSet::default()
            ),
            2
        );
        assert!(occurrences.is_empty());
        let mut unique = vec![parse().remove(0)];
        assert_eq!(
            super::admit_occurrence_envelopes(
                &mut unique,
                &std::collections::BTreeSet::from([(20, 17)]),
                &std::collections::BTreeSet::from([(20, 17)])
            ),
            1
        );
        assert!(unique.is_empty());
        assert!(super::superseded_occurrences_loss(0).is_none());
    }

    #[test]
    fn only_typed_occurrences_require_the_placement_type_row() {
        let mut bytes = common(229, 1);
        bytes[208] = 1;
        bytes[218] = 1;
        indexed_header(&mut bytes, *b"269", 21);
        let legacy = exact_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").unwrap();
        let typed =
            exact_component_occurrence(&typed_fixed(false, false), 0, "f3d:Design/BulkStream.dat")
                .unwrap();
        let mut occurrences = vec![legacy, typed];
        let primary = std::collections::BTreeSet::from([(20, 0)]);
        assert_eq!(
            super::admit_occurrence_envelopes(
                &mut occurrences,
                &primary,
                &std::collections::BTreeSet::default(),
            ),
            1
        );
        assert_eq!(occurrences.len(), 1);
        assert!(occurrences[0].owner_type_guid.is_none());
        assert_eq!(
            super::admit_occurrence_envelopes(
                &mut occurrences,
                &std::collections::BTreeSet::default(),
                &primary,
            ),
            1
        );
        assert!(occurrences.is_empty());
    }

    #[test]
    fn fixed_occurrences_retain_path_discriminators_natively() {
        for discriminator in [0_u32, 1, 2, 3, 0x0102_0304] {
            for (typed, matrix) in [(false, false), (false, true), (true, false), (true, true)] {
                let mut bytes = if typed {
                    typed_fixed(false, matrix)
                } else {
                    let mut bytes =
                        common(if matrix { 357 } else { 229 }, if matrix { 2 } else { 1 });
                    if matrix {
                        for (index, value) in crate::design::test_support::identity_matrix()
                            .into_iter()
                            .flatten()
                            .enumerate()
                        {
                            bytes[209 + index * 8..217 + index * 8]
                                .copy_from_slice(&value.to_le_bytes());
                        }
                        bytes[346] = 1;
                    } else {
                        bytes[208] = 1;
                        bytes[218] = 1;
                    }
                    indexed_header(&mut bytes, *b"333", 21);
                    bytes
                };
                let at = if typed { 75 } else { 35 };
                bytes[at..at + 4].copy_from_slice(&discriminator.to_le_bytes());
                let occurrence =
                    exact_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").unwrap();
                assert_eq!(
                    occurrence
                        .path_discriminator
                        .map_or(0, std::num::NonZeroU32::get),
                    discriminator
                );
                let wire = json::to_value(&occurrence).unwrap();
                let restored: crate::records::feature::assembly_features::DesignComponentOccurrence = json::from_value(wire).unwrap();
                assert_eq!(restored, occurrence);
            }
        }
    }

    #[test]
    fn fixed_occurrence_admission_requires_the_registered_primary_frame() {
        use crate::metastream::{MetaStream, RecordIndexEntry};
        use crate::records::entity_header::{BaseTypeGuid, SegmentTypeData};
        use crate::records::identity::ReferenceRun;
        let mut bytes = typed_fixed(false, false);
        bytes[4..7].copy_from_slice(b"256");
        let occurrence =
            exact_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").unwrap();
        bytes[355..359].copy_from_slice(&20_u32.to_le_bytes());
        let mut meta = MetaStream {
            types: vec![SegmentTypeData {
                byte_offset: 0,
                type_guid: super::OCCURRENCE_PLACEMENT_TYPE_GUID
                    .to_owned()
                    .try_into()
                    .unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Absent,
                version: 0,
                version_offset: 0,
                module: "Component".to_owned(),
                entities: ReferenceRun::unlocated(vec![20]),
            }],
            records: vec![RecordIndexEntry {
                entity_id: 20,
                bulk_offset: 0,
            }],
            secondary_records: vec![RecordIndexEntry {
                entity_id: 20,
                bulk_offset: 348,
            }],
        };
        let frames = super::occurrence_frames(&bytes, &meta).unwrap();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].member_end, 348);
        meta.types[0].module = "Geometry".to_owned();
        assert!(super::occurrence_frames(&bytes, &meta).unwrap().is_empty());
        meta.types[0].module = "Component".to_owned();
        meta.types[0].entities = ReferenceRun::unlocated(vec![21]);
        assert!(super::occurrence_frames(&bytes, &meta).unwrap().is_empty());
        meta.types[0].entities = ReferenceRun::unlocated(vec![20]);
        meta.records[0].bulk_offset = 17;
        assert!(super::occurrence_frames(&bytes, &meta).is_err());
        bytes[352..355].copy_from_slice(b"256");
        meta.records[0].bulk_offset = 348;
        meta.secondary_records.clear();
        let frames = super::occurrence_frames(&bytes, &meta).unwrap();
        assert_eq!(frames[0].start, 348);
        let primary = frames
            .iter()
            .map(|frame| {
                (
                    frame.entity_id,
                    cadmpeg_core::decode::u64_from_index(frame.start),
                )
            })
            .collect();
        let mut occurrences = vec![occurrence];
        assert_eq!(
            super::admit_occurrence_envelopes(&mut occurrences, &primary, &primary),
            1
        );
        assert!(occurrences.is_empty());
        assert_eq!(
            super::superseded_occurrences_loss(1).unwrap().code,
            crate::loss::F3dLossCode::LocalOccurrenceEnvelopeSuperseded.kind()
        );
    }

    #[test]
    fn typed_class_256_matrix_requires_a_generated_ordinal() {
        let mut bytes = typed_fixed(false, true);
        bytes[4..7].copy_from_slice(b"256");
        assert!(exact_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").is_none());
        bytes[80..84].copy_from_slice(&2_u32.to_le_bytes());
        assert!(exact_component_occurrence(&bytes, 0, "f3d:Design/BulkStream.dat").is_some());
    }
}
