// SPDX-License-Identifier: Apache-2.0
//! The changed solids of an assembly's own features.
//!
//! A feature item of the assembly's browser tree owns a holder node with one
//! feature node per occurrence the feature is applied to. A participant body
//! record names, through a context record, the occurrence-id path of the
//! occurrence the feature changes, and, through a body list, the body nodes
//! of the changed solids. A body node's header index equals the selection
//! source of a body descriptor of the `AmBRep` segment, and the descriptor
//! names the changed solid in the kernel stream by its entity id. The changed
//! solid lies in the coordinates of the occurrence's part.
//!
//! The decoder transfers the changed solids as instance bodies of the assembly
//! definition only when every changed solid of the document joins: each path
//! names one occurrence this document transfers, each body list entry takes
//! the participant entry form, each body descriptor is named, and the kernel
//! stream decodes without withheld records into exactly the named bodies. A
//! face that no shell owns belongs to no body, so it does not count here and
//! is given up on its own. A document that fails any of these keeps its
//! changed solids in the native records under `assembly.changed-solid-native`,
//! because the `AmBRep` stream holds all of them together and no rule
//! separates the joined solids from the rest.
//!
//! A weldment assembly stores its weld beads as one body of the `AmBRep`
//! stream. The weldment record of the `AmDc` segment names, among its record
//! references, the body node of the weld beads (header index 1) and the body
//! node of the cosmetic welds (header index 2). The body descriptor whose
//! selection source is 1 states kind 0 and names the weld bead body, which
//! lies in the coordinates of the weldment; the descriptor whose selection
//! source is 2 states kind 4 and names no solid. The decoder transfers the
//! weld bead body as a body of the root definition under the same gate as the
//! changed solids, and keeps the cosmetic weld geometry in the native records
//! under `assembly.cosmetic-weld-native`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::{InstanceBodies, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{DecodeParts, GivenUpPart};
use cadmpeg_ir::CadIr;

use super::segment_records::SegmentRecords;
use crate::kernel::{decode_kernel_carrier, ActiveCarrierState};
use crate::loss::InventorLossCode;
use crate::reader::Cursor;
use crate::rse::{select_assembly_carrier, withheld_part};
use crate::rse::{RseInventory, SegmentKind};

pub(crate) const PARTICIPANT_BODY_TYPE: [u8; 16] = [
    0x4e, 0xe1, 0x9b, 0x65, 0xd5, 0x11, 0x40, 0xf3, 0x10, 0x00, 0x25, 0x97, 0x99, 0x49, 0x09, 0xb5,
];
pub(crate) const BODY_NODE_TYPE: [u8; 16] = crate::pmdc::inventor_id(0x9087_4d47);
pub(crate) const WELDMENT_RECORD_TYPE: [u8; 16] = [
    0xd0, 0x05, 0xd7, 0x58, 0x5a, 0x45, 0x23, 0x44, 0xf4, 0x1f, 0x58, 0x85, 0x40, 0x4b, 0x6c, 0xe8,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedSolid {
    pub(crate) path: Vec<u32>,
    pub(crate) entity_id: u32,
}

#[derive(Debug, Default)]
pub(crate) struct ChangedSolids {
    pub(crate) solids: Vec<ChangedSolid>,
    pub(crate) beads: Vec<u32>,
    pub(crate) cosmetic: usize,
    pub(crate) descriptors: usize,
    pub(crate) unjoined_descriptors: usize,
    pub(crate) unjoined_bodies: usize,
    pub(crate) unknown_entries: usize,
    pub(crate) issues: Vec<crate::record_issue::RecordIssue>,
}

pub(crate) fn joins(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
) -> Result<ChangedSolids, CodecError> {
    let mut result = ChangedSolids::default();
    let mut descriptors: HashMap<u32, (u32, u8)> = HashMap::new();
    let mut ambiguous: HashSet<u32> = HashSet::new();
    for (_, version, table) in document.record_tables(&[SegmentKind::AmBRep]) {
        for record in &table.records {
            if record.type_id != crate::pmdc::class_offsets::KERNEL_ENTITY_LINK_TYPE {
                continue;
            }
            result.descriptors = result.descriptors.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor changed solid descriptor count overflows")
            })?;
            let Ok(link) = crate::feature::parse_kernel_entity_link(record.payload, version) else {
                continue;
            };
            let existing = descriptors.get(&link.selection_source).copied();
            match existing {
                Some((entity_id, _)) if entity_id != link.entity_id => {
                    descriptors.remove(&link.selection_source);
                    ambiguous.insert(link.selection_source);
                }
                Some(_) => {}
                None => {
                    descriptors.insert(link.selection_source, (link.entity_id, link.state));
                }
            }
        }
    }
    let mut named: HashSet<u32> = HashSet::new();
    let mut beads: HashSet<u32> = HashSet::new();
    for (segment, version, table) in document.readable_tables(&[SegmentKind::AmDc]) {
        let records = SegmentRecords::new(segment.pair.token.as_str(), version, &table.records);
        for record in &table.records {
            if record.type_id == PARTICIPANT_BODY_TYPE {
                match participant_body(ctx, &records, record.payload, version) {
                    Ok(Some(join)) => {
                        result.unknown_entries = result
                            .unknown_entries
                            .checked_add(join.unknown)
                            .ok_or_else(|| {
                            CodecError::malformed(
                                "Inventor changed solid unknown entry count overflows",
                            )
                        })?;
                        for index in join.indices {
                            match descriptors.get(&index) {
                                Some((entity_id, _)) => {
                                    named.insert(index);
                                    result.solids.push(ChangedSolid {
                                        path: join.path.clone(),
                                        entity_id: *entity_id,
                                    });
                                }
                                None => {
                                    result.unjoined_bodies = result
                                        .unjoined_bodies
                                        .checked_add(1)
                                        .ok_or_else(|| {
                                            CodecError::malformed(
                                                "Inventor changed solid unjoined body count overflows",
                                            )
                                        })?;
                                }
                            }
                        }
                    }
                    Ok(None) => {
                        result.unjoined_bodies =
                            result.unjoined_bodies.checked_add(1).ok_or_else(|| {
                                CodecError::malformed(
                                    "Inventor changed solid unjoined body count overflows",
                                )
                            })?;
                    }
                    Err(error) => {
                        result.unjoined_bodies =
                            result.unjoined_bodies.checked_add(1).ok_or_else(|| {
                                CodecError::malformed(
                                    "Inventor changed solid unjoined body count overflows",
                                )
                            })?;
                        crate::record_issue::RecordIssue::admit(
                            ctx,
                            &mut result.issues,
                            crate::record_issue::RecordIssueFamily::Assembly,
                            segment.pair.token.key(),
                            record.ordinal,
                            "admit Inventor changed solid issue",
                            error,
                        )?;
                    }
                }
            } else if record.type_id == WELDMENT_RECORD_TYPE {
                for index in weldment_body_indices(&records, record.payload, version) {
                    if named.contains(&index) {
                        continue;
                    }
                    match (index, descriptors.get(&index)) {
                        (1, Some((entity_id, 0))) => {
                            named.insert(index);
                            if beads.insert(*entity_id) {
                                result.beads.push(*entity_id);
                            }
                        }
                        (2, Some((_, 4))) => {
                            named.insert(index);
                            result.cosmetic = result.cosmetic.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("Inventor cosmetic weld count overflows")
                            })?;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    result.unjoined_descriptors = ambiguous
        .len()
        .checked_add(
            descriptors
                .keys()
                .filter(|index| !named.contains(index))
                .count(),
        )
        .ok_or_else(|| {
            CodecError::malformed("Inventor unjoined body descriptor count overflows")
        })?;
    Ok(result)
}

fn weldment_body_indices(records: &SegmentRecords<'_>, payload: View<'_>, version: u8) -> Vec<u32> {
    let mut cursor = Cursor::new(payload);
    let mut indices = Vec::new();
    while cursor.remaining() >= 4 {
        let Ok(word) = cursor.u32("weldment record word") else {
            break;
        };
        if word & 0x8000_0000 == 0 {
            continue;
        }
        let Some(ordinal) = records.resolve(word) else {
            continue;
        };
        let Some(node_record) = records.by_ordinal.get(&ordinal) else {
            continue;
        };
        if node_record.type_id != BODY_NODE_TYPE {
            continue;
        }
        let mut node = Cursor::new(node_record.payload);
        let Ok(header) = crate::pmdc::state_content_header(&mut node, version) else {
            continue;
        };
        indices.push(header.source_index);
    }
    indices
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParticipantBodyJoin {
    pub(crate) participants: Vec<u32>,
    pub(crate) path: Vec<u32>,
    pub(crate) indices: Vec<u32>,
    pub(crate) unknown: usize,
}

pub(crate) fn participant_body(
    ctx: &DecodeContext<'_>,
    records: &SegmentRecords<'_>,
    payload: View<'_>,
    version: u8,
) -> Result<Option<ParticipantBodyJoin>, CodecError> {
    let mut cursor = Cursor::new(payload);
    crate::pmdc::state_content_header(&mut cursor, version)?;
    if cursor.u32("participant body state word")? != 0xffff_ffff {
        return Ok(None);
    }
    cursor.reference("participant body list node")?;
    if cursor.u32("participant body word")? != 0 {
        return Ok(None);
    }
    if cursor.u32("participant body word")? != 1 {
        return Ok(None);
    }
    let participant_list =
        crate::pmdc::reference_list(&mut cursor, 2, "participant body participant list")?;
    let context_reference = cursor.reference("participant body context reference")?;
    // The body list: marker 6, then one entry of a word and a body node
    // reference per changed body. Only the participant entry form, whose
    // leading word is 2, joins.
    if cursor.peek_u32("body list marker")? != 0x3000_0006 {
        return Ok(None);
    }
    let (count, _) = cursor.list_head(6, 8, "body list", Cursor::u32_array::<2>)?;
    let mut references = Vec::new();
    let mut unknown = 0usize;
    for _ in 0..count {
        let word = cursor.u32("body list entry word")?;
        let reference = cursor.reference("body list entry reference")?;
        if word == 2 {
            references.push(reference);
        } else {
            unknown = unknown.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor participant body unknown entry count overflows")
            })?;
        }
    }
    cursor.finish("participant body")?;
    let Some(context_ordinal) = records.resolve(context_reference.index()) else {
        return Ok(None);
    };
    let Some(context_record) = records.by_ordinal.get(&context_ordinal) else {
        return Ok(None);
    };
    if context_record.type_id != crate::assembly::constraints::CONTEXT_TYPE {
        return Ok(None);
    }
    let Ok(path) = crate::assembly::constraints::read_context_path(ctx, context_record.payload)
    else {
        return Ok(None);
    };
    if path.is_empty() {
        return Ok(None);
    }
    let mut indices = Vec::new();
    for reference in references {
        let Some(ordinal) = records.resolve(reference.index()) else {
            return Ok(None);
        };
        let Some(node_record) = records.by_ordinal.get(&ordinal) else {
            return Ok(None);
        };
        if node_record.type_id != BODY_NODE_TYPE {
            return Ok(None);
        }
        let mut node = Cursor::new(node_record.payload);
        let header = crate::pmdc::state_content_header(&mut node, version)?;
        indices.push(header.source_index);
    }
    if indices.is_empty() {
        return Ok(None);
    }
    let participants = participant_list
        .references()
        .iter()
        .filter_map(|reference| records.resolve(reference.index()))
        .collect();
    Ok(Some(ParticipantBodyJoin {
        participants,
        path,
        indices,
        unknown,
    }))
}

fn transferable_bodies(
    body_keys: &[(Option<u64>, BodyId)],
    solids: &[ChangedSolid],
    beads: &[u32],
) -> Option<HashMap<u64, BodyId>> {
    let mut bodies: HashMap<u64, BodyId> = HashMap::new();
    for (key, body) in body_keys {
        let entity = (*key)?;
        if bodies.insert(entity, body.clone()).is_some() {
            return None;
        }
    }
    let mut named = solids
        .iter()
        .map(|solid| u64::from(solid.entity_id))
        .collect::<HashSet<_>>();
    for bead in beads {
        if !named.insert(u64::from(*bead)) {
            return None;
        }
    }
    (bodies.keys().copied().collect::<HashSet<_>>() == named).then_some(bodies)
}

pub(crate) fn emit(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    document: &RseInventory<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<Option<cadmpeg_asm::brep::transfer::AsmTransferRemainder>, CodecError> {
    let joined = joins(ctx, document)?;
    let expected = joined
        .solids
        .len()
        .checked_add(joined.beads.len())
        .ok_or_else(|| CodecError::malformed("Inventor changed solid count overflows"))?;
    if expected == 0 && joined.descriptors == 0 {
        return Ok(None);
    }
    let root_index = ir
        .model
        .product_definitions
        .iter()
        .position(ProductDefinition::is_root);
    let root_occurrences: HashSet<OccurrenceId> = root_index
        .map(|index| {
            ir.model.product_definitions[index]
                .occurrences
                .iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut unplaced = 0usize;
    for solid in &joined.solids {
        let placed = solid.path.len() == 1 && {
            let id = OccurrenceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
                solid.path[0],
            );
            root_occurrences.contains(&id)
        };
        if !placed {
            unplaced = unplaced.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor unplaced changed solid count overflows")
            })?;
        }
    }
    let retained = |losses: &mut Vec<LossNote>, detail: String| {
        losses.push(InventorLossCode::AssemblyChangedSolidNative.note(detail));
    };
    if joined.unjoined_bodies != 0
        || joined.unknown_entries != 0
        || joined.unjoined_descriptors != 0
        || unplaced != 0
        || expected == 0
    {
        retained(
            losses,
            format!(
                "Retained the changed solids of the assembly's features and the weld bead \
                 bodies of a weldment as native records: {} participant bod(ies) or body list \
                 entries did not join, {} body list entr(ies) take no participant entry form, \
                 {} body descriptor(s) no joined solid names, {} changed solid(s) name no \
                 occurrence this document transfers, {} weld bead bod(ies) joined, and {} \
                 cosmetic weld descriptor(s) joined.",
                joined.unjoined_bodies,
                joined.unknown_entries,
                joined.unjoined_descriptors,
                unplaced,
                joined.beads.len(),
                joined.cosmetic,
            ),
        );
        return Ok(None);
    }
    let carrier = match select_assembly_carrier(&document.segments) {
        ActiveCarrierState::Selected(carrier) => carrier,
        ActiveCarrierState::Unavailable(detail) => {
            retained(
                losses,
                format!(
                    "Retained the {expected} changed solid(s) and weld bead bod(ies) of the \
                     assembly's own features as native records: {detail}.",
                ),
            );
            return Ok(None);
        }
        ActiveCarrierState::Unreadable { detail, .. } => {
            retained(
                losses,
                format!(
                    "Retained the {expected} changed solid(s) and weld bead bod(ies) of the \
                     assembly's own features as native records: {detail}.",
                ),
            );
            return Ok(None);
        }
        ActiveCarrierState::NotApplicable => return Ok(None),
    };
    let header = match &carrier.header {
        Ok(header) => header,
        Err(detail) => {
            retained(
                losses,
                format!(
                    "Retained the {expected} changed solid(s) and weld bead bod(ies) of the \
                     assembly's own features as native records: {detail}.",
                ),
            );
            return Ok(None);
        }
    };
    let decoded = match ctx.run_part(|| {
        decode_kernel_carrier(ctx, &carrier, header).map_err(|failure| failure.error)
    })? {
        Ok(decoded) => decoded,
        Err(error) => {
            retained(
                losses,
                format!(
                    "Retained the {expected} changed solid(s) and weld bead bod(ies) of the \
                     assembly's own features as native records: {error}.",
                ),
            );
            return Ok(None);
        }
    };
    let (loose_faces, withheld): (Vec<_>, Vec<_>) = decoded
        .withheld
        .into_iter()
        .partition(|(_, record)| record.is_face_on_no_shell());
    if !withheld.is_empty()
        || !decoded.brep.withheld.is_empty()
        || !decoded.brep.undecoded_procedural_curve_edges.is_empty()
        || !decoded.brep.approximated_procedural_curve_edges.is_empty()
    {
        let unresolved_records = withheld
            .len()
            .checked_add(decoded.brep.withheld.len())
            .and_then(|count| {
                count.checked_add(decoded.brep.undecoded_procedural_curve_edges.len())
            })
            .and_then(|count| {
                count.checked_add(decoded.brep.approximated_procedural_curve_edges.len())
            })
            .ok_or_else(|| {
                CodecError::malformed("Inventor changed solid residual count overflows")
            })?;
        retained(
            losses,
            format!(
                "Retained the {expected} changed solid(s) and weld bead bod(ies) of the \
                 assembly's own features as native records: the kernel stream decode left \
                 {unresolved_records} record(s) without a disposition."
            ),
        );
        return Ok(None);
    }
    let body_keys = decoded
        .brep
        .body_native_keys
        .iter()
        .map(|key| (key.asm_body_key, key.body.clone()))
        .collect::<Vec<_>>();
    let keyed: HashSet<&BodyId> = body_keys.iter().map(|(_, body)| body).collect();
    let unkeyed = decoded
        .brep
        .bodies
        .iter()
        .filter(|body| !keyed.contains(&body.id))
        .count();
    let transferable = if unkeyed == 0 {
        transferable_bodies(&body_keys, &joined.solids, &joined.beads)
    } else {
        None
    };
    let Some(bodies) = transferable else {
        retained(
            losses,
            format!(
                "Retained the {expected} changed solid(s) and weld bead bod(ies) of the \
                 assembly's own features as native records: the decoded bodies do not carry \
                 exactly the nonnegative keys the joined descriptors and weld beads name, or \
                 {unkeyed} decoded bod(ies) carry no body descriptor."
            ),
        );
        return Ok(None);
    };
    let brep = decoded.brep;
    let (_, remainder) = cadmpeg_asm::brep::transfer::transfer_into_ir(ctx, ir, token, brep)?;
    for (offset, record) in &loose_faces {
        given_up.push(ctx.give_up_part(
            withheld_part(&carrier, *offset, record),
            record.cause,
            record.error(),
        )?);
    }
    let mut entries: Vec<(u32, Vec<BodyId>)> = Vec::new();
    let mut positions = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for solid in &joined.solids {
        let Some(body) = bodies.get(&u64::from(solid.entity_id)) else {
            continue;
        };
        let occurrence = solid.path[0];
        if seen.insert((occurrence, body)) {
            let at = match positions.entry(occurrence) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let at = entries.len();
                    entries.push((occurrence, Vec::new()));
                    *entry.insert(at)
                }
            };
            entries[at].1.push(body.clone());
        }
    }
    let Some(root_index) = root_index else {
        return Ok(Some(remainder));
    };
    let root = &mut ir.model.product_definitions[root_index];
    for (occurrence, bodies) in entries {
        let id = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
            occurrence,
        );
        ctx.charge_entities(1, "project Inventor assembly changed solid")?;
        root.instance_bodies.push(InstanceBodies {
            bodies,
            ..InstanceBodies::new(std::iter::once(id).collect())
        });
    }
    for entity in &joined.beads {
        let Some(body) = bodies.get(&u64::from(*entity)) else {
            continue;
        };
        ctx.charge_entities(1, "project Inventor weld bead body")?;
        root.bodies.push(body.clone());
    }
    losses.extend(
        InventorLossCode::AssemblyCosmeticWeldNative.counted(joined.cosmetic, |count| {
            format!(
                "Retained the cosmetic weld geometry of the weldment as native records: {count} body \
             descriptor(s) at header index 2 state kind 4 and name no solid."
            )
        }),
    );
    Ok(Some(remainder))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(entity_id: u32) -> ChangedSolid {
        ChangedSolid {
            path: vec![7],
            entity_id,
        }
    }

    fn body(key: &str) -> BodyId {
        BodyId::mint(format!("inventor:brep:body#{key}")).expect("body id")
    }

    #[test]
    fn exactly_the_named_bodies_transfer() {
        let keys = [(Some(7), body("7"))];
        let bodies = transferable_bodies(&keys, &[solid(7)], &[]).expect("transfer");
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies.get(&7u64), Some(&body("7")));
    }

    #[test]
    fn a_body_named_as_changed_solid_and_weld_bead_keeps_the_stream_native() {
        let keys = [(Some(7), body("7"))];
        assert!(transferable_bodies(&keys, &[solid(7)], &[7]).is_none());
    }

    #[test]
    fn a_null_key_keeps_the_stream_native() {
        let keys = [(Some(7), body("7")), (None, body("null"))];
        assert!(transferable_bodies(&keys, &[solid(7)], &[]).is_none());
    }

    #[test]
    fn two_bodies_sharing_one_key_keep_the_stream_native() {
        let keys = [(Some(7), body("7a")), (Some(7), body("7b"))];
        assert!(transferable_bodies(&keys, &[solid(7)], &[]).is_none());
    }

    #[test]
    fn malformed_changed_solid_records_issue_with_ordinal_and_detail() {
        use crate::container::InventorContainer;
        use crate::test_support::test_fixtures::primary_envelope_fixture_with_amdc_design_version;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let bytes = primary_envelope_fixture_with_amdc_design_version(
            &[],
            &[(PARTICIPANT_BODY_TYPE, vec![0_u8; 4])],
            22,
        );
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("context");
        let container = InventorContainer::open(&ctx, source).expect("container");
        let joined = joins(&ctx, &container.rse).expect("joins");
        assert_eq!(joined.unjoined_bodies, 1);
        assert_eq!(
            joined.issues.len(),
            1,
            "expected RecordIssue for malformed participant body"
        );
        assert_eq!(joined.issues[0].record_ordinal, 0);
        assert!(!joined.issues[0].detail.is_empty());
    }
}
