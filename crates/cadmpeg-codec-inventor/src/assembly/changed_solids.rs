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
//! document that fails any of these keeps its changed solids in the native
//! records under `assembly.changed-solid-native`, because the `AmBRep` stream
//! holds all of them together and no rule separates the joined solids from
//! the rest.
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

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::products::{InstanceBodies, ProductDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::kernel::{decode_kernel_carrier, select_assembly_carrier, ActiveCarrierState};
use crate::loss::InventorLossCode;
use crate::pmdc::Cursor;
use crate::records::RseRecordTable;
use crate::rse::{
    RecordFrameState, RecordReferenceTargets, RseInventory, SegmentBulkState, SegmentKind,
};

/// A participant body: the changed solids of one occurrence of one feature.
pub(crate) const PARTICIPANT_BODY_TYPE: [u8; 16] = [
    0x4e, 0xe1, 0x9b, 0x65, 0xd5, 0x11, 0x40, 0xf3, 0x10, 0x00, 0x25, 0x97, 0x99, 0x49, 0x09, 0xb5,
];
/// A body node: its header index is the selection source of a body descriptor
/// of the `AmBRep` segment.
pub(crate) const BODY_NODE_TYPE: [u8; 16] = [
    0x47, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// The weldment record of a weldment assembly. Among its qualified record
/// references it names the body node of the weld beads (header index 1) and
/// the body node of the cosmetic welds (header index 2).
pub(crate) const WELDMENT_RECORD_TYPE: [u8; 16] = [
    0xd0, 0x05, 0xd7, 0x58, 0x5a, 0x45, 0x23, 0x44, 0xf4, 0x1f, 0x58, 0x85, 0x40, 0x4b, 0x6c, 0xe8,
];

/// One changed solid, joined to its occurrence path and its kernel entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChangedSolid {
    /// The occurrence-id path of the changed occurrence, outermost first.
    pub(crate) path: Vec<u32>,
    /// The entity id of the changed solid in the kernel stream.
    pub(crate) entity_id: u32,
}

/// The changed solids of an assembly document, with the counts the emission
/// gate reads.
#[derive(Debug, Default)]
pub(crate) struct ChangedSolids {
    /// The joined changed solids, in record order.
    pub(crate) solids: Vec<ChangedSolid>,
    /// The entity ids of the weld bead bodies the weldment records name, in
    /// record order, without repeats.
    pub(crate) beads: Vec<u32>,
    /// Body descriptors at header index 2 that state kind 4 and name no
    /// solid: the cosmetic welds, whose wire geometry stays native.
    pub(crate) cosmetic: usize,
    /// The body descriptors of the `AmBRep` segment.
    pub(crate) descriptors: usize,
    /// Body descriptors that no joined solid names, or that two descriptors
    /// name with different entity ids.
    pub(crate) unjoined_descriptors: usize,
    /// Participant body records, or body list entries, that did not join.
    pub(crate) unjoined_bodies: usize,
    /// Body list entries whose leading word is not the participant entry
    /// form, which no rule reads.
    pub(crate) unknown_entries: usize,
}

/// The joined records of one segment: its token, its reference targets, and
/// its records by block ordinal.
pub(crate) struct SegmentRecords<'a> {
    pub(crate) token: String,
    pub(crate) targets: RecordReferenceTargets,
    pub(crate) by_ordinal: HashMap<u32, (View<'a>, [u8; 16])>,
}

impl<'a> SegmentRecords<'a> {
    pub(crate) fn new(token: &str, version: u8, table: &RseRecordTable<'a>) -> Self {
        let mut targets = RecordReferenceTargets::default();
        targets.add_segment(
            token,
            version,
            table.records.iter().map(|record| record.ordinal),
        );
        let by_ordinal = table
            .records
            .iter()
            .map(|record| (record.ordinal, (record.payload, record.type_id)))
            .collect();
        Self {
            token: token.to_owned(),
            targets,
            by_ordinal,
        }
    }

    /// The block ordinal that the record reference `reference` selects.
    pub(crate) fn resolve(&self, reference: u32) -> Option<u32> {
        self.targets.resolve(&self.token, reference)
    }
}

/// Reads the changed-solid and weld-bead joins of an assembly document.
///
/// A segment takes part when its registry version is one the record grammars
/// cover and its records are framed; an `AmDc` segment of a class-offset
/// major version keeps its stored bytes and is not read, as in the design
/// record read. A participant body that does not parse, whose context or body
/// node reference selects no record, or whose body node index no descriptor
/// names, counts in `unjoined_bodies` and joins nothing. A body list entry
/// whose leading word is not the participant entry form counts in
/// `unknown_entries` and joins nothing. A weldment record joins the weld
/// beads through the body node at header index 1 whose descriptor states kind
/// 0, and the cosmetic welds through the body node at header index 2 whose
/// descriptor states kind 4.
pub(crate) fn joins(ctx: &DecodeContext<'_>, document: &RseInventory<'_>) -> ChangedSolids {
    let mut result = ChangedSolids::default();
    let mut descriptors: HashMap<u32, (u32, u8)> = HashMap::new();
    let mut ambiguous: HashSet<u32> = HashSet::new();
    for segment in &document.segments {
        if segment.kind != SegmentKind::AmBRep {
            continue;
        }
        let Some(version) = segment.registry.map(|join| join.version_major) else {
            continue;
        };
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        for record in &table.records {
            if record.type_id != crate::feature::KERNEL_ENTITY_LINK_TYPE {
                continue;
            }
            result.descriptors += 1;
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
        let records = SegmentRecords::new(segment.pair.token.as_str(), version, table);
        for record in &table.records {
            if record.type_id == PARTICIPANT_BODY_TYPE {
                match participant_body(ctx, &records, record.payload, version) {
                    Ok(Some(join)) => {
                        result.unknown_entries += join.unknown;
                        for index in join.indices {
                            match descriptors.get(&index) {
                                Some((entity_id, _)) => {
                                    named.insert(index);
                                    result.solids.push(ChangedSolid {
                                        path: join.path.clone(),
                                        entity_id: *entity_id,
                                    });
                                }
                                None => result.unjoined_bodies += 1,
                            }
                        }
                    }
                    Ok(None) => result.unjoined_bodies += 1,
                    Err(_) => result.unjoined_bodies += 1,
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
                            result.cosmetic += 1;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    result.unjoined_descriptors = ambiguous.len()
        + descriptors
            .keys()
            .filter(|index| !named.contains(index))
            .count();
    result
}

/// The header indices of the body nodes a weldment record names among its
/// qualified record references. A word that is no qualified reference, that
/// selects no record, or that selects a record of another type joins nothing.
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
        let Some((node_payload, node_type)) = records.by_ordinal.get(&ordinal) else {
            continue;
        };
        if *node_type != BODY_NODE_TYPE {
            continue;
        }
        let mut node = Cursor::new(*node_payload);
        let Ok(header) = crate::pmdc::state_content_header(&mut node, version) else {
            continue;
        };
        indices.push(header.source_index);
    }
    indices
}

/// The join of one participant body record: the participant records its list
/// names, its occurrence-id path, the header indices of the body nodes its
/// body list names in the participant entry form, and its count of entries in
/// any other form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParticipantBodyJoin {
    /// The block ordinals of the participant records the body's list names.
    pub(crate) participants: Vec<u32>,
    /// The occurrence-id path of the changed occurrence, outermost first.
    pub(crate) path: Vec<u32>,
    /// The header indices of the body nodes in the participant entry form.
    pub(crate) indices: Vec<u32>,
    /// Body list entries whose leading word is not the participant entry form.
    pub(crate) unknown: usize,
}

/// Parses one participant body record.
///
/// Returns `Ok(None)` when the record does not join: a state word or list
/// marker disagrees, a reference selects no record, the context stores no
/// path, a body node record is not a body node, or no entry takes the
/// participant form.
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
    let marker = [
        cursor.u16("body list marker 0")?,
        cursor.u16("body list marker 1")?,
    ];
    if marker != [6, 0x3000] {
        return Ok(None);
    }
    let count = usize::try_from(cursor.u32("body list count")?)
        .map_err(|_| CodecError::malformed("Inventor body list count exceeds target range"))?;
    if count > 0 {
        cursor.u32("body list metadata")?;
        cursor.u32("body list metadata")?;
    }
    let mut references = Vec::new();
    let mut unknown = 0usize;
    for _ in 0..count {
        let word = cursor.u32("body list entry word")?;
        let reference = cursor.reference("body list entry reference")?;
        if word == 2 {
            references.push(reference);
        } else {
            unknown += 1;
        }
    }
    cursor.finish("participant body")?;
    let Some(context_ordinal) = records.resolve(context_reference.index()) else {
        return Ok(None);
    };
    let Some((context_payload, context_type)) = records.by_ordinal.get(&context_ordinal) else {
        return Ok(None);
    };
    if *context_type != crate::assembly::constraints::CONTEXT_TYPE {
        return Ok(None);
    }
    let Ok(path) = crate::assembly::constraints::read_context_path(ctx, *context_payload) else {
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
        let Some((node_payload, node_type)) = records.by_ordinal.get(&ordinal) else {
            return Ok(None);
        };
        if *node_type != BODY_NODE_TYPE {
            return Ok(None);
        }
        let mut node = Cursor::new(*node_payload);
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

/// The decoded bodies the transfer moves, keyed by their native entity id.
///
/// The transfer moves the bodies only when every decoded body carries a
/// nonnegative key, no two bodies share a key, and the set of keys equals the
/// set of entity ids the joined solids and weld beads name. A duplicate descriptor then
/// transfers the one body it names; an extra body, a null key, or an entity
/// id named both as a changed solid and as a weld bead keeps the stream native.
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
    // A body named both as a changed solid and as a weld bead would be placed
    // twice: on its occurrence and on the root definition.
    for bead in beads {
        if !named.insert(u64::from(*bead)) {
            return None;
        }
    }
    (bodies.keys().copied().collect::<HashSet<_>>() == named).then_some(bodies)
}

/// Transfers the changed solids of an assembly document as instance bodies,
/// and the weld bead body of a weldment as a body of the root definition.
///
/// The transfer runs only when every stored solid of the document joins: no
/// participant body or body list entry is unjoined, no body descriptor is
/// unnamed, every path names one occurrence the decode transferred, and the
/// weldment record names the bead body node whose descriptor states kind 0.
/// The kernel carrier must decode without withheld records, every decoded
/// body must carry a body descriptor with a nonnegative key, and the set of
/// keys must equal the set of entity ids the joined descriptors and weld beads
/// name. A document that fails any of these keeps its changed solids and weld
/// bead bodies in the native records under `assembly.changed-solid-native`.
/// The cosmetic weld descriptors that join state kind 4 and name no solid;
/// their wire geometry stays in the native records under
/// `assembly.cosmetic-weld-native`.
///
/// Returns the transfer remainder of the kernel stream when the solids moved
/// into the IR, so the caller folds its unknowns, annotations, and losses into
/// the document's own handling, and `None` when nothing moved.
pub(crate) fn emit(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Option<cadmpeg_asm::brep::transfer::AsmTransferRemainder>, CodecError> {
    let joined = joins(ctx, document);
    let expected = joined.solids.len() + joined.beads.len();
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
            unplaced += 1;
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
    if !decoded.withheld.is_empty()
        || !decoded.brep.withheld.is_empty()
        || !decoded.brep.undecoded_procedural_curve_edges.is_empty()
        || !decoded.brep.approximated_procedural_curve_edges.is_empty()
    {
        retained(
            losses,
            format!(
                "Retained the {expected} changed solid(s) and weld bead bod(ies) of the \
                 assembly's own features as native records: the kernel stream decode left {} \
                 record(s) without a disposition.",
                decoded.withheld.len()
                    + decoded.brep.withheld.len()
                    + decoded.brep.undecoded_procedural_curve_edges.len()
                    + decoded.brep.approximated_procedural_curve_edges.len()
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
    let (_, remainder) = cadmpeg_asm::brep::transfer::transfer_into_ir(
        ctx,
        ir,
        cadmpeg_ir::codec_id!("inventor"),
        brep,
    )?;
    // Group the joined solids by occurrence path; each path shows its bodies
    // in place of its prototype's bodies.
    let mut entries: Vec<(u32, Vec<BodyId>)> = Vec::new();
    let mut positions = std::collections::HashMap::new();
    let mut seen = std::collections::HashSet::new();
    for solid in &joined.solids {
        let Some(body) = bodies.get(&u64::from(solid.entity_id)) else {
            continue;
        };
        let occurrence = solid.path[0];
        if seen.insert((occurrence, body)) {
            let at = *positions.entry(occurrence).or_insert_with(|| {
                entries.push((occurrence, Vec::new()));
                entries.len() - 1
            });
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
            occurrence: OccurrencePath(vec![PathStep {
                occurrence: StepRef::Occurrence(id),
                configuration: None,
            }]),
            bodies,
        });
    }
    // The weld bead body belongs to the assembly itself: no occurrence places
    // it, and it lies in the coordinates of the root definition.
    for entity in &joined.beads {
        let Some(body) = bodies.get(&u64::from(*entity)) else {
            continue;
        };
        ctx.charge_entities(1, "project Inventor weld bead body")?;
        root.bodies.push(body.clone());
    }
    if joined.cosmetic != 0 {
        losses.push(InventorLossCode::AssemblyCosmeticWeldNative.note(format!(
            "Retained the cosmetic weld geometry of the weldment as native records: {} body \
             descriptor(s) at header index 2 state kind 4 and name no solid.",
            joined.cosmetic
        )));
    }
    Ok(Some(remainder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::test_fixtures::{content_at, push_u16, push_u32, push_utf16};
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy};

    /// The reference that selects the record at `position` of the segment.
    fn reference(position: u32) -> u32 {
        0x8000_0000 | (position + 1)
    }

    fn context(path: &str) -> Vec<u8> {
        let mut bytes = vec![0u8; 8];
        push_utf16(&mut bytes, "DCx");
        push_utf16(&mut bytes, path);
        bytes
    }

    /// A participant body record of segment major `version`, whose context
    /// reference selects `context_ordinal` and whose body list holds
    /// `entries` of a leading word and a body node ordinal.
    fn participant_body_record(
        version: u8,
        context_ordinal: u32,
        entries: &[(u32, u32)],
    ) -> Vec<u8> {
        let mut bytes = content_at(0, version, &[]);
        push_u32(&mut bytes, 0xFFFF_FFFF);
        push_u32(&mut bytes, reference(0));
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 1);
        push_u16(&mut bytes, 2);
        push_u16(&mut bytes, 0x3000);
        push_u32(&mut bytes, 1);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, reference(0));
        push_u32(&mut bytes, reference(context_ordinal));
        push_u16(&mut bytes, 6);
        push_u16(&mut bytes, 0x3000);
        push_u32(
            &mut bytes,
            u32::try_from(entries.len()).expect("entry count fits u32"),
        );
        if !entries.is_empty() {
            push_u32(&mut bytes, 0);
            push_u32(&mut bytes, 0);
        }
        for (word, ordinal) in entries {
            push_u32(&mut bytes, *word);
            push_u32(&mut bytes, reference(*ordinal));
        }
        bytes
    }

    /// The records of one segment, by block ordinal, with references that
    /// count stored records.
    fn segment(records: &[([u8; 16], Vec<u8>)]) -> SegmentRecords<'_> {
        let by_ordinal = records
            .iter()
            .enumerate()
            .map(|(ordinal, (type_id, payload))| {
                (
                    u32::try_from(ordinal).expect("record ordinal fits u32"),
                    (View::over_retained(payload), *type_id),
                )
            })
            .collect();
        let mut targets = RecordReferenceTargets::default();
        let count = u32::try_from(records.len()).expect("record count fits u32");
        targets.count_segment("t", (0..count).collect::<Vec<_>>());
        SegmentRecords {
            token: "t".to_owned(),
            targets,
            by_ordinal,
        }
    }

    fn context_and_node(version: u8, index: u32) -> Vec<([u8; 16], Vec<u8>)> {
        vec![
            (crate::assembly::constraints::CONTEXT_TYPE, context("7")),
            (BODY_NODE_TYPE, content_at(index, version, &[])),
        ]
    }

    #[test]
    fn a_participant_body_joins_its_context_path_and_body_nodes() {
        let mut records = context_and_node(25, 42);
        records.push((
            PARTICIPANT_BODY_TYPE,
            participant_body_record(25, 0, &[(2, 1)]),
        ));
        let segment = segment(&records);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let payload = segment.by_ordinal[&2].0;
        let joined = participant_body(&ctx, &segment, payload, 25).expect("participant body");
        assert_eq!(
            joined,
            Some(ParticipantBodyJoin {
                participants: vec![0],
                path: vec![7],
                indices: vec![42],
                unknown: 0,
            })
        );
    }

    #[test]
    fn a_participant_body_of_a_late_segment_reads_the_flags_extension() {
        let mut records = context_and_node(28, 42);
        records.push((
            PARTICIPANT_BODY_TYPE,
            participant_body_record(28, 0, &[(2, 1)]),
        ));
        let segment = segment(&records);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let payload = segment.by_ordinal[&2].0;
        let joined = participant_body(&ctx, &segment, payload, 28).expect("participant body");
        assert_eq!(
            joined,
            Some(ParticipantBodyJoin {
                participants: vec![0],
                path: vec![7],
                indices: vec![42],
                unknown: 0,
            })
        );
    }

    #[test]
    fn a_body_list_entry_without_the_participant_form_joins_nothing() {
        let mut records = context_and_node(25, 42);
        records.push((
            PARTICIPANT_BODY_TYPE,
            participant_body_record(25, 0, &[(1073, 1)]),
        ));
        let segment = segment(&records);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let payload = segment.by_ordinal[&2].0;
        let joined = participant_body(&ctx, &segment, payload, 25).expect("participant body");
        assert_eq!(joined, None);
    }

    #[test]
    fn a_body_list_counts_the_entries_without_the_participant_form() {
        let mut records = context_and_node(25, 42);
        records.push((
            PARTICIPANT_BODY_TYPE,
            participant_body_record(25, 0, &[(2, 1), (1074, 1)]),
        ));
        let segment = segment(&records);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let payload = segment.by_ordinal[&2].0;
        let joined = participant_body(&ctx, &segment, payload, 25).expect("participant body");
        assert_eq!(
            joined,
            Some(ParticipantBodyJoin {
                participants: vec![0],
                path: vec![7],
                indices: vec![42],
                unknown: 1,
            })
        );
    }

    #[test]
    fn a_participant_body_whose_context_selects_no_context_record_joins_nothing() {
        let mut records = context_and_node(25, 42);
        records.push((
            PARTICIPANT_BODY_TYPE,
            participant_body_record(25, 1, &[(2, 1)]),
        ));
        let segment = segment(&records);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let payload = segment.by_ordinal[&2].0;
        let joined = participant_body(&ctx, &segment, payload, 25).expect("participant body");
        assert_eq!(joined, None);
    }

    #[test]
    fn a_participant_body_whose_state_word_disagrees_joins_nothing() {
        let mut records = context_and_node(25, 42);
        let mut payload = participant_body_record(25, 0, &[(2, 1)]);
        let header = content_at(0, 25, &[]).len();
        payload[header..header + 4].copy_from_slice(&0u32.to_le_bytes());
        records.push((PARTICIPANT_BODY_TYPE, payload));
        let segment = segment(&records);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let payload = segment.by_ordinal[&2].0;
        let joined = participant_body(&ctx, &segment, payload, 25).expect("participant body");
        assert_eq!(joined, None);
    }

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
    fn a_weld_bead_key_counts_as_named() {
        let keys = [(Some(7), body("7")), (Some(9), body("9"))];
        let bodies = transferable_bodies(&keys, &[solid(7)], &[9]).expect("transfer");
        assert_eq!(bodies.len(), 2);
        assert!(transferable_bodies(&keys, &[solid(7)], &[]).is_none());
    }

    #[test]
    fn a_body_named_as_changed_solid_and_weld_bead_keeps_the_stream_native() {
        let keys = [(Some(7), body("7"))];
        assert!(transferable_bodies(&keys, &[solid(7)], &[7]).is_none());
    }

    #[test]
    fn duplicate_descriptors_transfer_the_one_named_body() {
        let keys = [(Some(7), body("7"))];
        let bodies = transferable_bodies(&keys, &[solid(7), solid(7)], &[]).expect("transfer");
        assert_eq!(bodies.len(), 1);
        assert_eq!(bodies.get(&7u64), Some(&body("7")));
    }

    #[test]
    fn an_extra_body_keeps_the_stream_native() {
        let keys = [(Some(7), body("7")), (Some(9), body("9"))];
        assert!(transferable_bodies(&keys, &[solid(7), solid(7)], &[]).is_none());
        assert!(transferable_bodies(&keys, &[solid(7)], &[]).is_none());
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

    /// A weldment record payload of the given 4-byte words.
    fn weldment_record(words: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for word in words {
            push_u32(&mut bytes, *word);
        }
        bytes
    }

    #[test]
    fn a_weldment_record_names_the_bead_and_cosmetic_body_nodes() {
        let records = vec![
            (BODY_NODE_TYPE, content_at(1, 25, &[])),
            (BODY_NODE_TYPE, content_at(2, 25, &[])),
            (crate::assembly::features::HOLDER_NODE_TYPE, vec![0u8; 8]),
            (
                WELDMENT_RECORD_TYPE,
                weldment_record(&[0, reference(0), 0x1234_5678, reference(2), reference(1)]),
            ),
        ];
        let segment = segment(&records);
        let payload = segment.by_ordinal[&3].0;
        assert_eq!(weldment_body_indices(&segment, payload, 25), vec![1, 2]);
    }

    #[test]
    fn a_weldment_record_word_that_selects_no_body_node_joins_nothing() {
        let records = vec![
            (BODY_NODE_TYPE, content_at(1, 25, &[])),
            (
                WELDMENT_RECORD_TYPE,
                weldment_record(&[reference(9), u32::MAX, 0x8000_0000]),
            ),
        ];
        let segment = segment(&records);
        let payload = segment.by_ordinal[&1].0;
        assert_eq!(
            weldment_body_indices(&segment, payload, 25),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn the_cosmetic_weld_loss_names_the_retained_wire_geometry() {
        let note = InventorLossCode::AssemblyCosmeticWeldNative.note("x");
        assert_eq!(note.code.local_code(), "assembly.cosmetic-weld-native");
    }
}
