// SPDX-License-Identifier: Apache-2.0
//! The assembly's own features, read from the browser tree of its `AmDc`
//! segment.
//!
//! A feature item of the browser tree owns a holder node with one feature
//! node per occurrence the feature is applied to. The item's holder reference
//! selects the holder node, and a feature node joins its holder through the
//! context reference of its state content header. The feature node parses
//! with the part feature grammar at the segment's registry major version, and
//! its kind follows from the record types of the property records its
//! property list names. A participant record names one occurrence the
//! features change and is shared by the features that change it; a
//! participant body record joins a participant record to the occurrence-id
//! path of its context record.
//!
//! A feature item joins when its holder reference selects a holder node, its
//! feature nodes parse and classify to one kind, and every participant record
//! joins a participant body whose path is one occurrence id. The projection
//! states what the joins give; an item that fails a gate stays in the native
//! records.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use serde::{Deserialize, Serialize};

use crate::assembly::changed_solids::{participant_body, SegmentRecords, PARTICIPANT_BODY_TYPE};
use crate::design::DesignInventory;
use crate::pmdc::{Cursor, PmDcReference, PmDcReferenceList};
use crate::record_identity::{RecordIdentity, RecordPayload};
use crate::rse::{RecordFrameState, RseInventory, SegmentBulkState, SegmentKind};

/// The holder node of a feature item, which owns the feature nodes of the
/// occurrences the feature is applied to.
pub(crate) const HOLDER_NODE_TYPE: [u8; 16] = [
    0x63, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// A participant record: one occurrence the assembly's features change,
/// shared by the features that change it.
pub(crate) const PARTICIPANT_RECORD_TYPE: [u8; 16] = [
    0x12, 0x47, 0x61, 0x7f, 0xd5, 0x11, 0x27, 0xc7, 0x10, 0x00, 0x17, 0x97, 0x99, 0x49, 0x09, 0xb5,
];

/// The payload of a feature item record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct FeatureItemPayload {
    /// The header flags of the item record.
    pub(crate) flags: u32,
    /// The item's number in the browser.
    pub(crate) number: u32,
    /// The reference to the item's holder node.
    pub(crate) holder: PmDcReference,
    /// The references to the item's participant records.
    pub(crate) participants: PmDcReferenceList,
}

impl RecordPayload for FeatureItemPayload {
    const KIND: &'static str = "assembly-feature-item";
}

/// Parses one feature item record: the state content header, a u32
/// `0xffffffff`, a reference to a list node, a reference to the holder node,
/// a u32 number, and a type-2 reference list of participant records.
pub(crate) fn parse_feature_item(
    source: View<'_>,
    version: u8,
) -> Result<FeatureItemPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = crate::pmdc::state_content_header(&mut cursor, version)?;
    if cursor.u32("feature item state word")? != 0xffff_ffff {
        return Err(CodecError::malformed(
            "Inventor assembly feature item state word is not 0xffffffff",
        ));
    }
    cursor.reference("feature item list node")?;
    let holder = cursor.reference("feature item holder reference")?;
    let number = cursor.u32("feature item number")?;
    let participants = crate::pmdc::reference_list(&mut cursor, 2, "feature item participants")?;
    cursor.finish("feature item")?;
    Ok(FeatureItemPayload {
        flags: header.flags,
        number,
        holder,
        participants,
    })
}

/// The kind of an assembly feature, from the record types of the property
/// records its feature nodes list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureKind {
    /// An extrusion: a part-operation record and a direction record.
    Extrusion,
    /// A revolution: a part-operation record and a work-axis record.
    Revolution,
    /// A hole: a hole record.
    Hole,
    /// A fillet: a fillet edge-sets or fillet record.
    Fillet,
    /// A chamfer: a chamfer record.
    Chamfer,
}

impl FeatureKind {
    /// Classifies the record types of the property records one feature node
    /// lists. A node whose properties name no record of a kind's rule
    /// classifies to no kind.
    pub(crate) fn of(types: &[[u8; 16]]) -> Option<Self> {
        let has = |id: &[u8; 16]| types.iter().any(|stored| stored == id);
        if has(&crate::feature::HOLE_TYPE) {
            return Some(Self::Hole);
        }
        if has(&crate::feature::PART_OPERATION_TYPE) {
            if has(&crate::sketch::DIRECTION_TYPE) {
                return Some(Self::Extrusion);
            }
            if has(&crate::feature::WORK_AXIS_TYPE) {
                return Some(Self::Revolution);
            }
            return None;
        }
        if has(&crate::feature::FILLET_EDGE_SETS_TYPE) || has(&crate::feature::FILLET_TYPE) {
            return Some(Self::Fillet);
        }
        if has(&crate::feature::CHAMFER_TYPE) {
            return Some(Self::Chamfer);
        }
        None
    }
}

/// The reason one feature item does not join.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rejection {
    /// The holder reference selects no holder node record.
    Holder,
    /// No feature node joins the holder, a node does not parse, a property
    /// reference selects no record, or the nodes classify to no one kind.
    Node,
    /// A participant reference selects no participant record, a participant
    /// record joins no participant body, or a path is not one occurrence id.
    Participants,
    /// A participant path names an occurrence the decode does not transfer.
    Occurrence,
}

/// One feature item joined to its kind and its participant occurrence ids.
pub(crate) struct Joined {
    /// The item's identity.
    pub(crate) identity: RecordIdentity,
    /// The header flags of the item record.
    pub(crate) flags: u32,
    /// The item's number in the browser.
    pub(crate) number: u32,
    /// The kind all the item's feature nodes classify to.
    pub(crate) kind: FeatureKind,
    /// The numeric occurrence ids of the participants, deduplicated in the
    /// item's order.
    pub(crate) participants: Vec<u32>,
}

/// The joins of one document's feature items.
#[derive(Default)]
pub(crate) struct FeatureJoins {
    /// The items that join, in record order.
    pub(crate) joined: Vec<Joined>,
    /// The items that stay native, with the reason each fails.
    pub(crate) rejected: Vec<(RecordIdentity, Rejection)>,
    /// The feature item records seen, parsed or not.
    pub(crate) items: usize,
}

/// Joins the feature items of a document to their kinds and their
/// participant occurrence ids.
///
/// A segment takes part under the same rules as the design record read. A
/// feature node joins its holder through the context reference of its state
/// content header; a node whose header does not parse, whose parse fails, or
/// whose property list names a record that selects nothing rejects its
/// holder. A participant body that does not parse joins no path.
pub(crate) fn joins(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
    design: &DesignInventory,
) -> FeatureJoins {
    let mut result = FeatureJoins {
        items: design.assembly.feature_item_records,
        ..FeatureJoins::default()
    };
    for segment in &document.segments {
        if segment.kind != SegmentKind::AmDc {
            continue;
        }
        let Some(version) = segment.registry.map(|join| join.version_major) else {
            continue;
        };
        if !crate::pmdc::record_version_supported(version)
            || crate::pmdc::class_offsets::stores_class_offsets(version)
        {
            continue;
        }
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        let token = segment.pair.token.as_str();
        let records = SegmentRecords::new(token, version, table);
        // The occurrence-id paths of each participant record, through the
        // participant bodies whose participant list names it.
        let mut paths: HashMap<u32, Vec<Vec<u32>>> = HashMap::new();
        for record in &table.records {
            if record.type_id != PARTICIPANT_BODY_TYPE {
                continue;
            }
            let Ok(Some(join)) = participant_body(ctx, &records, record.payload, version) else {
                continue;
            };
            for ordinal in &join.participants {
                paths.entry(*ordinal).or_default().push(join.path.clone());
            }
        }
        // The kinds of the feature nodes of each holder. A holder with a node
        // that does not parse or whose property list selects no record joins
        // no kind.
        let mut kinds: HashMap<u32, Vec<Option<FeatureKind>>> = HashMap::new();
        let mut broken: HashSet<u32> = HashSet::new();
        for record in &table.records {
            if record.type_id != crate::feature::FEATURE_TYPE {
                continue;
            }
            let mut header_cursor = Cursor::new(record.payload);
            let Ok(header) = crate::pmdc::state_content_header(&mut header_cursor, version) else {
                continue;
            };
            let Some(holder) = records.resolve(header.context.index()) else {
                continue;
            };
            let reading = match crate::feature::parse_feature(record.payload, version) {
                Err(_) => None,
                Ok(feature) => {
                    let mut types = Vec::new();
                    let mut unresolved = false;
                    for reference in feature.properties.references() {
                        if reference.index() == 0 {
                            continue;
                        }
                        match records
                            .resolve(reference.index())
                            .and_then(|ordinal| records.by_ordinal.get(&ordinal))
                        {
                            Some((_, type_id)) => types.push(*type_id),
                            None => {
                                unresolved = true;
                                break;
                            }
                        }
                    }
                    if unresolved {
                        None
                    } else {
                        Some(FeatureKind::of(&types))
                    }
                }
            };
            match reading {
                Some(Some(kind)) => kinds.entry(holder).or_default().push(Some(kind)),
                Some(None) => kinds.entry(holder).or_default().push(None),
                None => {
                    broken.insert(holder);
                }
            }
        }
        for item in &design.assembly.feature_items {
            if item.identity.segment_token.as_str() != token {
                continue;
            }
            let identity = item.identity.clone();
            let Some(holder) = records.resolve(item.holder.index()) else {
                result.rejected.push((identity, Rejection::Holder));
                continue;
            };
            let holder_type = records.by_ordinal.get(&holder).map(|(_, type_id)| *type_id);
            if holder_type != Some(HOLDER_NODE_TYPE) {
                result.rejected.push((identity, Rejection::Holder));
                continue;
            }
            if broken.contains(&holder) {
                result.rejected.push((identity, Rejection::Node));
                continue;
            }
            let Some(node_kinds) = kinds.get(&holder) else {
                result.rejected.push((identity, Rejection::Node));
                continue;
            };
            let mut iter = node_kinds.iter();
            let Some(Some(first)) = iter.next() else {
                result.rejected.push((identity, Rejection::Node));
                continue;
            };
            if iter.any(|kind| kind != &Some(*first)) {
                result.rejected.push((identity, Rejection::Node));
                continue;
            }
            let kind = *first;
            let references = item.participants.references();
            if references.is_empty() {
                result.rejected.push((identity, Rejection::Participants));
                continue;
            }
            let mut participants: Vec<u32> = Vec::new();
            let mut rejected = false;
            for reference in references {
                let Some(ordinal) = records.resolve(reference.index()) else {
                    rejected = true;
                    break;
                };
                let participant_type = records
                    .by_ordinal
                    .get(&ordinal)
                    .map(|(_, type_id)| *type_id);
                if participant_type != Some(PARTICIPANT_RECORD_TYPE) {
                    rejected = true;
                    break;
                }
                let Some(record_paths) = paths.get(&ordinal) else {
                    rejected = true;
                    break;
                };
                for path in record_paths {
                    let [step] = path.as_slice() else {
                        rejected = true;
                        break;
                    };
                    if !participants.contains(step) {
                        participants.push(*step);
                    }
                }
                if rejected {
                    break;
                }
            }
            if rejected || participants.is_empty() {
                result.rejected.push((identity, Rejection::Participants));
                continue;
            }
            result.joined.push(Joined {
                identity,
                flags: item.flags,
                number: item.number,
                kind,
                participants,
            });
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_fixtures::{content_at, push_u16, push_u32};

    /// The reference that selects the record at `position` of the segment.
    fn reference(position: u32) -> u32 {
        0x8000_0000 | (position + 1)
    }

    /// A feature item record of segment major `version` whose holder reference
    /// selects `holder_ordinal` and whose participant list names
    /// `participant_ordinals`.
    fn feature_item(version: u8, holder_ordinal: u32, participant_ordinals: &[u32]) -> Vec<u8> {
        let mut bytes = content_at(0, version, &[]);
        push_u32(&mut bytes, 0xFFFF_FFFF);
        push_u32(&mut bytes, reference(0));
        push_u32(&mut bytes, reference(holder_ordinal));
        push_u32(&mut bytes, 7);
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 0x3000);
        push_u32(
            &mut bytes,
            u32::try_from(participant_ordinals.len()).expect("participant count fits u32"),
        );
        if !participant_ordinals.is_empty() {
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
        }
        for ordinal in participant_ordinals {
            push_u32(&mut bytes, reference(*ordinal));
        }
        bytes
    }

    #[test]
    fn a_feature_item_parses_its_holder_number_and_participants() {
        let payload = feature_item(25, 3, &[5, 6]);
        let parsed = parse_feature_item(View::over_retained(&payload), 25).expect("feature item");
        assert_eq!(parsed.number, 7);
        assert_eq!(parsed.holder.index(), reference(3) & 0x7fff_ffff);
        assert_eq!(parsed.participants.references().len(), 2);
    }

    #[test]
    fn a_feature_item_of_a_late_segment_reads_the_flags_extension() {
        let payload = feature_item(28, 3, &[5]);
        let parsed = parse_feature_item(View::over_retained(&payload), 28).expect("feature item");
        assert_eq!(parsed.number, 7);
        assert_eq!(parsed.participants.references().len(), 1);
    }

    #[test]
    fn a_feature_item_whose_state_word_disagrees_is_malformed() {
        let mut payload = feature_item(25, 3, &[5]);
        let header = content_at(0, 25, &[]).len();
        payload[header..header + 4].copy_from_slice(&0u32.to_le_bytes());
        assert!(parse_feature_item(View::over_retained(&payload), 25).is_err());
    }

    #[test]
    fn a_feature_item_with_trailing_bytes_is_malformed() {
        let mut payload = feature_item(25, 3, &[5]);
        push_u32(&mut payload, 0);
        assert!(parse_feature_item(View::over_retained(&payload), 25).is_err());
    }

    #[test]
    fn the_kind_follows_the_property_record_types() {
        assert_eq!(
            FeatureKind::of(&[crate::feature::HOLE_TYPE]),
            Some(FeatureKind::Hole)
        );
        assert_eq!(
            FeatureKind::of(&[
                crate::feature::PART_OPERATION_TYPE,
                crate::sketch::DIRECTION_TYPE,
            ]),
            Some(FeatureKind::Extrusion)
        );
        assert_eq!(
            FeatureKind::of(&[
                crate::feature::PART_OPERATION_TYPE,
                crate::feature::WORK_AXIS_TYPE,
            ]),
            Some(FeatureKind::Revolution)
        );
        assert_eq!(
            FeatureKind::of(&[crate::feature::PART_OPERATION_TYPE]),
            None
        );
        assert_eq!(
            FeatureKind::of(&[crate::feature::FILLET_EDGE_SETS_TYPE]),
            Some(FeatureKind::Fillet)
        );
        assert_eq!(
            FeatureKind::of(&[crate::feature::CHAMFER_TYPE]),
            Some(FeatureKind::Chamfer)
        );
        assert_eq!(
            FeatureKind::of(&[crate::feature::FACE_COLLECTION_TYPE]),
            None
        );
        assert_eq!(FeatureKind::of(&[]), None);
    }
}
