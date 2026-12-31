// SPDX-License-Identifier: Apache-2.0
//! Typed IGES entity accessors and neutral projection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{ArenaClass, DecodeContext};
use cadmpeg_core::CodecError;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use cadmpeg_ir::ids::{Identity, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::unknown::part::{
    dropped_with, gives_up, needs, Cause, DecodeParts, GivenUpPart, GivenUpRecord, Part,
};
use cadmpeg_ir::{CadIr, SourceFidelity, StreamName};

use crate::directory::{entry_of, stated_sequence, DirectoryEntry, QuarantinedDirectoryRecord};
use crate::global::GlobalTable;
use crate::ids::DirectoryId;
use crate::loss::IgesLossCode;
use crate::parameter::{ParameterRecord, QuarantinedParameterRecord};
use crate::representation::Representation;

const ENTITY_PART: &str = "entity";
pub(crate) const DIRECTORY_ENTRY_PART: &str = "directory-entry";
pub(crate) const PARAMETER_DATA_PART: &str = "parameter-data";

pub(crate) struct CardImage<'a> {
    bytes: &'a [u8],
    stream: Option<StreamName>,
}

impl<'a> CardImage<'a> {
    pub(crate) fn new(bytes: &'a [u8], representation: Representation) -> Self {
        let stream = (representation != Representation::FixedAscii)
            .then(|| cadmpeg_ir::stream_name!("fixed-card-image"));
        Self { bytes, stream }
    }

    pub(crate) fn part(
        &self,
        kind: &'static str,
        sequence: u32,
        offset: u64,
        length: u64,
    ) -> Result<Part<'a>, CodecError> {
        let bytes = usize::try_from(offset)
            .ok()
            .zip(usize::try_from(length).ok())
            .and_then(|(start, length)| self.bytes.get(start..start.checked_add(length)?))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES record D{sequence} lies outside the card image"
                ))
            })?;
        Ok(self
            .placed(Part::at("iges", kind, offset, bytes, [ArenaClass::Model]))
            .named(format!("D{sequence}")))
    }

    pub(crate) fn part_id(&self, kind: &'static str, offset: u64) -> Result<Identity, CodecError> {
        Ok(self
            .placed(Part::at("iges", kind, offset, &[], []))
            .id()?
            .into())
    }

    fn placed(&self, part: Part<'a>) -> Part<'a> {
        match &self.stream {
            Some(stream) => part.in_stream(stream.clone()),
            None => part,
        }
    }
}

pub(crate) fn give_up_part(
    ctx: &DecodeContext<'_>,
    part: Part<'_>,
    cause: Cause,
    error: impl fmt::Display,
) -> Result<GivenUpPart, CodecError> {
    ctx.give_up_part(part, cause, CodecError::malformed(error))
}

pub(crate) struct GivenUpIds<'a> {
    image: &'a CardImage<'a>,
    quarantined: BTreeMap<u32, Identity>,
}

impl<'a> GivenUpIds<'a> {
    pub(crate) fn new(
        image: &'a CardImage<'a>,
        directory: &[QuarantinedDirectoryRecord],
        parameters: &[QuarantinedParameterRecord],
    ) -> Result<Self, CodecError> {
        let mut quarantined = BTreeMap::new();
        for record in directory {
            quarantined.insert(
                record.sequence,
                image.part_id(DIRECTORY_ENTRY_PART, record.source_offset)?,
            );
        }
        for record in parameters {
            if let std::collections::btree_map::Entry::Vacant(slot) =
                quarantined.entry(record.sequence)
            {
                slot.insert(image.part_id(PARAMETER_DATA_PART, record.source_offset())?);
            }
        }
        Ok(Self { image, quarantined })
    }

    fn entity(&self, entry: &DirectoryEntry) -> Result<Identity, CodecError> {
        self.image.part_id(ENTITY_PART, entry.source_offset)
    }

    fn quarantined(&self, sequence: u32) -> Option<&Identity> {
        self.quarantined.get(&sequence)
    }
}

fn attributed_note(
    entry: &DirectoryEntry,
    code: IgesLossCode,
    message: fmt::Arguments<'_>,
) -> LossNote {
    code.note(message.to_string())
        .with_provenance(entry.loss_provenance())
}

fn push_attributed_loss(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    code: IgesLossCode,
    message: fmt::Arguments<'_>,
) {
    losses.push(attributed_note(entry, code, message));
}

/// The note of an entity that stays in the native records alone.
pub(crate) fn retained_note(entry: &DirectoryEntry) -> LossNote {
    attributed_note(
        entry,
        IgesLossCode::EntityRetainedUnprojected,
        format_args!(
            "IGES entity type {} form {} retained without neutral projection",
            entry.entity_type, entry.form
        ),
    )
}

pub(crate) fn entity_record(sequence: u32) -> Identity {
    Identity::compose(
        &cadmpeg_ir::identity_namespace!("iges", "entity", "directory"),
        sequence,
    )
}

fn give_up(losses: &mut Vec<LossNote>, entry: &DirectoryEntry, cause: Cause, why: LossNote) {
    let given_up = GivenUpRecord::caused_by(entity_record(entry.sequence), cause, &why);
    losses.push(why);
    losses.push(given_up.loss());
}

fn projected_record(entry: &DirectoryEntry) -> Option<Identity> {
    let stem = crate::ids::Stem::directory(entry.sequence);
    Some(match entry.entity_type {
        100 | 102 | 104 | 110 | 112 | 126 | 130 => crate::ids::curve(&stem).into(),
        116 | 125 => crate::ids::point(&stem).into(),
        108 | 114 | 118 | 120 | 122 | 128 | 140 | 190 | 192 | 194 | 196 | 198 => {
            crate::ids::surface(&stem).into()
        }
        143 | 144 => crate::ids::face(&stem).into(),
        186 => crate::ids::body(&stem).into(),
        514 if entry.form == 2 => crate::ids::shell(&stem).into(),
        _ => return None,
    })
}

fn give_up_needing(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    record: Option<Identity>,
    needs: Option<u32>,
    cause: Cause,
    why: LossNote,
) {
    let Some(needs) = needs else {
        give_up(losses, entry, cause, why);
        return;
    };
    losses.push(why);
    losses.push(
        dropped_with(
            record.unwrap_or_else(|| entity_record(entry.sequence)),
            entity_record(needs),
        )
        .with_provenance(entry.loss_provenance())
        .with_severity(cause.severity()),
    );
}

fn give_up_record(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    record: impl Into<Identity>,
    needs: Option<u32>,
    cause: Cause,
    why: LossNote,
) {
    let mut provenance = entry.loss_provenance();
    provenance.tag = None;
    match needs {
        Some(needs) => {
            losses.push(why);
            losses.push(
                dropped_with(record, entity_record(needs))
                    .with_provenance(provenance)
                    .with_severity(cause.severity()),
            );
        }
        None => losses.push(
            GivenUpRecord::caused_by(record, cause, &why)
                .at(provenance)
                .loss(),
        ),
    }
}

fn give_up_marking(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    record: impl Into<Identity>,
    marked: Option<impl Into<Identity>>,
    cause: Cause,
    why: &LossNote,
) {
    let mut provenance = entry.loss_provenance();
    provenance.tag = None;
    losses.push(
        GivenUpRecord::caused_by(record, cause, why)
            .at(provenance)
            .marking(marked)
            .loss(),
    );
}

fn marker_cause(marker: &LossNote) -> Cause {
    if marker.severity == Cause::Unreadable.severity() {
        Cause::Unreadable
    } else {
        Cause::Undecoded
    }
}

fn why_at(losses: &[LossNote], at: usize, sequence: u32) -> Option<usize> {
    let before = at.checked_sub(1)?;
    let why = losses.get(before)?;
    (entry_of(why) == Some(sequence) && !gives_up(&why.code) && needs(why).is_none())
        .then_some(before)
}

fn remove_at(losses: &mut Vec<LossNote>, removed: &BTreeSet<usize>) {
    let mut at = 0_usize;
    losses.retain(|_| {
        let kept = !removed.contains(&at);
        if let Some(next) = at.checked_add(1) {
            at = next;
        }
        kept
    });
}

fn settle_given_up(losses: &mut Vec<LossNote>, decoded: &BTreeSet<u32>) {
    let mut charged = BTreeSet::new();
    let mut removed = BTreeSet::new();
    for (at, loss) in losses.iter().enumerate() {
        let marker = needs(loss).is_some();
        let Some(sequence) = entry_of(loss).filter(|_| marker || gives_up(&loss.code)) else {
            continue;
        };
        if decoded.contains(&sequence) {
            removed.insert(at);
        } else if !marker && !charged.insert(sequence) {
            removed.insert(at);
            removed.extend(why_at(losses, at, sequence));
        }
    }
    remove_at(losses, &removed);
}

fn given_up_entity(loss: &LossNote) -> Option<u32> {
    if !gives_up(&loss.code) {
        return None;
    }
    entry_of(loss)
}

fn marker(loss: &LossNote) -> Option<(&Identity, u32)> {
    let (record, needed) = needs(loss)?;
    Some((record, DirectoryId::sequence(needed.as_str())?))
}

pub(crate) fn give_up_entities(
    losses: &mut Vec<LossNote>,
    directory: &[DirectoryEntry],
    ids: &GivenUpIds<'_>,
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    fidelity: &mut SourceFidelity,
) -> Result<(BTreeSet<u32>, BTreeMap<u32, String>), CodecError> {
    let entries = crate::directory::seq_index(directory);
    let (mut given_up, mut unplaced) = settle_needs(losses, &entries, ids)?;
    given_up.extend(ids.quarantined.keys().copied());
    let mut whys = BTreeSet::new();
    for at in 0..losses.len() {
        let Some(sequence) = given_up_entity(&losses[at]) else {
            continue;
        };
        let (entry, before) = entries
            .get(sequence)
            .zip(why_at(losses, at, sequence))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES give-up of D{sequence} has no Directory Entry or cause"
                ))
            })?;
        let cause = if losses[at].code == Cause::Unreadable.kind() {
            Cause::Unreadable
        } else {
            Cause::Undecoded
        };
        let why = &losses[before];
        let length = entry.source_length.ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES Directory Entry D{sequence} has no card span"
            ))
        })?;
        let mut part = ids
            .image
            .part(ENTITY_PART, sequence, entry.source_offset, length)?
            .digest_only();
        if ids.quarantined(sequence).is_none() {
            if let Some(dependents) = unplaced.remove(&sequence) {
                part = part.costing(unplaced_costing(&dependents));
            }
        }
        let loss = give_up_part(
            ctx,
            part,
            cause,
            format_args!("{}: {}", why.code, why.message),
        )?
        .commit(ctx, ir, fidelity)?;
        losses[at] = loss;
        whys.insert(before);
        given_up.insert(sequence);
    }
    remove_at(losses, &whys);
    let costing = unplaced
        .iter()
        .map(|(sequence, dependents)| (*sequence, unplaced_costing(dependents)))
        .collect();
    Ok((given_up, costing))
}

fn unplaced_costing(dependents: &[String]) -> String {
    let named = dependents.join(", ");
    format!(
        "subfigure and network entities that need it lose their neutral meaning, \
         and their native records stay: {named}"
    )
}

type Unplaced = BTreeMap<u32, Vec<String>>;

/// Settles each [`give_up_needing`] marker of an entity that has no give-up
/// of its own. The entity is dropped with a needed entity that the decode
/// gives up: one with a give-up, a quarantined one, or one that is itself
/// dropped with such an entity. Its marker becomes the `record.dropped-with`
/// note of the entity's projected record, which names the needed entity as
/// the decode's give-ups name it: the stub of its part, or its projected
/// record where it is dropped. The marker's `why` goes. An entity without a
/// projected record keeps no loss, and an entity that needs it names what it
/// is dropped with. Otherwise the entity is given up on its own, once: none
/// of the entities it needs is given up, or it needs itself through a cycle
/// of such entities, of which the walk gives up one. The cause is
/// [`Cause::Unreadable`] where a sequence that the entity needs has no
/// Directory Entry in `entries` and no quarantined record, because the
/// Directory section is read in full; otherwise it is the marker's cause. A
/// marker that settles nothing goes with its `why`. Each [`give_up_record`]
/// marker is settled the same way, as a record that no entity needs.
/// Returns the Directory sequences of the dropped entities, and each dropped
/// Type 308 or Type 320 definition and Type 408 or Type 420 instance by the
/// entity whose give-up drops it: the end of its chain of needed entities,
/// as the decode's give-ups name it.
fn settle_needs(
    losses: &mut Vec<LossNote>,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    ids: &GivenUpIds<'_>,
) -> Result<(BTreeSet<u32>, Unplaced), CodecError> {
    let charged = losses
        .iter()
        .filter_map(given_up_entity)
        .collect::<BTreeSet<_>>();
    let mut markers = Vec::new();
    let mut records = Vec::new();
    let mut heads = BTreeMap::<u32, Identity>::new();
    let mut needs = BTreeMap::<u32, Vec<u32>>::new();
    let mut needed_by = BTreeMap::<u32, Vec<u32>>::new();
    for (at, loss) in losses.iter().enumerate() {
        let Some((record, needed)) = marker(loss) else {
            continue;
        };
        let Some(entity) = entry_of(loss) else {
            records.push((at, record.clone(), needed));
            continue;
        };
        markers.push((at, entity, needed));
        if record.as_str() != entity_record(entity).as_str() {
            heads.entry(entity).or_insert_with(|| record.clone());
        }
        if !charged.contains(&entity) {
            needs.entry(entity).or_default().push(needed);
            needed_by.entry(needed).or_default().push(entity);
        }
    }
    if markers.is_empty() && records.is_empty() {
        return Ok((BTreeSet::new(), BTreeMap::new()));
    }
    let absent =
        |sequence: u32| !entries.contains_key(sequence) && ids.quarantined(sequence).is_none();
    let cause = |marker: &LossNote, needed: &[u32]| {
        if needed.iter().any(|sequence| absent(*sequence)) {
            Cause::Unreadable
        } else {
            marker_cause(marker)
        }
    };
    let mut settled = BTreeMap::<u32, Option<u32>>::new();
    let mut gone = needed_by
        .keys()
        .copied()
        .filter(|needed| charged.contains(needed) || ids.quarantined(*needed).is_some())
        .collect::<VecDeque<_>>();
    drop_dependents(&mut gone, &needed_by, &mut settled);
    for &entity in needs.keys() {
        if settled.contains_key(&entity) {
            continue;
        }
        let mut walked = BTreeSet::new();
        let mut at = entity;
        let own = loop {
            walked.insert(at);
            let next = needs.get(&at).and_then(|targets| {
                targets
                    .iter()
                    .copied()
                    .find(|target| needs.contains_key(target) && !settled.contains_key(target))
            });
            match next {
                None => break at,
                Some(next) if walked.contains(&next) => break next,
                Some(next) => at = next,
            }
        };
        settled.insert(own, None);
        gone.push_back(own);
        drop_dependents(&mut gone, &needed_by, &mut settled);
    }
    let entity_id = |sequence: u32| {
        entries
            .get(sequence)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES entity D{sequence} needed by the projection has no Directory Entry"
                ))
            })
            .and_then(|entry| ids.entity(entry))
    };
    let gone = |sequence: u32| {
        charged.contains(&sequence)
            || ids.quarantined(sequence).is_some()
            || settled.contains_key(&sequence)
    };
    let given_up_id = |mut sequence: u32| -> Result<Identity, CodecError> {
        loop {
            if let Some(stub) = ids.quarantined(sequence) {
                return Ok(stub.clone());
            }
            match settled.get(&sequence) {
                Some(Some(with)) => match heads.get(&sequence) {
                    Some(head) => return Ok(head.clone()),
                    None => sequence = *with,
                },
                _ => return entity_id(sequence),
            }
        }
    };
    let mut written = BTreeSet::new();
    let mut removed = BTreeSet::new();
    for (at, entity, needed) in markers {
        let settlement = settled.get(&entity).copied();
        let why = why_at(losses, at, entity);
        if charged.contains(&entity) || !written.insert(entity) {
            removed.insert(at);
            removed.extend(why);
            continue;
        }
        losses[at] = match settlement {
            Some(Some(with)) if with == needed => {
                let Some(head) = heads.get(&entity) else {
                    removed.insert(at);
                    removed.extend(why);
                    continue;
                };
                let mut note = dropped_with(head.clone(), given_up_id(with)?);
                note.provenance.clone_from(&losses[at].provenance);
                removed.extend(why);
                note
            }
            Some(Some(_)) => {
                written.remove(&entity);
                removed.insert(at);
                removed.extend(why);
                continue;
            }
            _ => {
                let why = why.and_then(|before| losses.get(before)).ok_or_else(|| {
                    CodecError::malformed(format_args!("IGES give-up of D{entity} has no cause"))
                })?;
                let needed = needs.get(&entity).map_or(&[][..], Vec::as_slice);
                GivenUpRecord::caused_by(entity_record(entity), cause(&losses[at], needed), why)
                    .loss()
            }
        };
    }
    for (at, record, needed) in records {
        let provenance = losses[at].provenance.clone();
        let why = at.checked_sub(1).filter(|before| {
            losses.get(*before).is_some_and(|why| {
                !gives_up(&why.code) && cadmpeg_ir::unknown::part::needs(why).is_none()
            })
        });
        losses[at] = if gone(needed) {
            let mut note = dropped_with(record, given_up_id(needed)?);
            note.provenance = provenance;
            note
        } else {
            let cause = cause(&losses[at], &[needed]);
            let why = why.and_then(|before| losses.get(before)).ok_or_else(|| {
                CodecError::malformed(format_args!("IGES give-up of {record} has no cause"))
            })?;
            GivenUpRecord::caused_by(record, cause, why)
                .at(provenance)
                .loss()
        };
        removed.extend(why);
    }
    remove_at(losses, &removed);
    let mut unplaced = Unplaced::new();
    for (&entity, &with) in &settled {
        let (Some(mut at), Some(entry)) = (with, entries.get(entity)) else {
            continue;
        };
        if !matches!(entry.entity_type, 308 | 320 | 408 | 420) {
            continue;
        }
        while ids.quarantined(at).is_none() {
            match settled.get(&at) {
                Some(Some(next)) => at = *next,
                _ => break,
            }
        }
        unplaced.entry(at).or_default().push(format!(
            "{} (Type {})",
            DirectoryId(entity),
            entry.entity_type
        ));
    }
    let dropped = settled
        .into_iter()
        .filter_map(|(entity, with)| with.map(|_| entity))
        .collect();
    Ok((dropped, unplaced))
}

fn drop_dependents(
    gone: &mut VecDeque<u32>,
    needed_by: &BTreeMap<u32, Vec<u32>>,
    settled: &mut BTreeMap<u32, Option<u32>>,
) {
    while let Some(needed) = gone.pop_front() {
        for &entity in needed_by.get(&needed).into_iter().flatten() {
            if let std::collections::btree_map::Entry::Vacant(slot) = settled.entry(entity) {
                slot.insert(Some(needed));
                gone.push_back(entity);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LossDomain {
    Entity,
    Geometry,
    DisplayData,
    CopiousGeometry,
}

impl LossDomain {
    fn note(self, entry: &DirectoryEntry, reason: fmt::Arguments<'_>) -> LossNote {
        let (code, label) = match self {
            Self::Entity => (IgesLossCode::EntityNotProjected, " "),
            Self::Geometry => (IgesLossCode::GeometryNotProjected, " geometry "),
            Self::DisplayData => (IgesLossCode::DisplayDataNotProjected, " display data "),
            Self::CopiousGeometry => (IgesLossCode::GeometryNotProjected, " "),
        };
        attributed_note(
            entry,
            code,
            format_args!(
                "IGES entity type {} form {}{label}was not projected: {reason}",
                entry.entity_type, entry.form
            ),
        )
    }
}

fn entity_note(entry: &DirectoryEntry, reason: fmt::Arguments<'_>) -> LossNote {
    LossDomain::Entity.note(entry, reason)
}

fn geometry_note(entry: &DirectoryEntry, reason: fmt::Arguments<'_>) -> LossNote {
    LossDomain::Geometry.note(entry, reason)
}

fn push_entity_loss(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    cause: Cause,
    reason: fmt::Arguments<'_>,
) {
    push_domain_loss(losses, entry, LossDomain::Entity, cause, reason);
}

fn push_entity_loss_needing(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    needs: Option<u32>,
    cause: Cause,
    reason: fmt::Arguments<'_>,
) {
    push_domain_loss_needing(losses, entry, LossDomain::Entity, needs, cause, reason);
}

fn push_entity_finding(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    reason: fmt::Arguments<'_>,
) {
    losses.push(entity_note(entry, reason));
}

fn push_geometry_loss(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    cause: Cause,
    reason: fmt::Arguments<'_>,
) {
    push_domain_loss(losses, entry, LossDomain::Geometry, cause, reason);
}

fn push_geometry_loss_needing(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    needs: Option<u32>,
    cause: Cause,
    reason: fmt::Arguments<'_>,
) {
    push_domain_loss_needing(losses, entry, LossDomain::Geometry, needs, cause, reason);
}

fn push_domain_loss(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    domain: LossDomain,
    cause: Cause,
    reason: fmt::Arguments<'_>,
) {
    give_up(losses, entry, cause, domain.note(entry, reason));
}

fn push_domain_loss_needing(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    domain: LossDomain,
    needs: Option<u32>,
    cause: Cause,
    reason: fmt::Arguments<'_>,
) {
    give_up_needing(
        losses,
        entry,
        projected_record(entry),
        needs,
        cause,
        domain.note(entry, reason),
    );
}

fn push_surface(
    ir: &mut cadmpeg_ir::CadIr,
    sequences: &mut geometry::SourceSequences,
    ctx: &DecodeContext<'_>,
    entry: &DirectoryEntry,
    geometry: cadmpeg_ir::geometry::SurfaceGeometry,
    charge: &'static str,
) -> Result<cadmpeg_ir::ids::SurfaceId, CodecError> {
    let surface_id = crate::ids::surface(&crate::ids::Stem::directory(entry.sequence));
    sequences.record_surface(&surface_id, entry.sequence);
    ctx.charge_entities(1, charge)?;
    ir.geometry.surfaces.push(cadmpeg_ir::geometry::Surface {
        source_object: Some(geometry::source_object(entry)?),
        ..cadmpeg_ir::geometry::Surface::new(surface_id.clone(), geometry)
    });
    Ok(surface_id)
}

fn admit_value<T>(
    result: Result<T, &str>,
    entry: &DirectoryEntry,
    domain: LossDomain,
    losses: &mut Vec<LossNote>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(message) => {
            push_domain_loss(
                losses,
                entry,
                domain,
                Cause::Undecoded,
                format_args!("{message}"),
            );
            None
        }
    }
}

fn push_retained_geometry_loss(
    losses: &mut Vec<LossNote>,
    entry: &DirectoryEntry,
    reason: fmt::Arguments<'_>,
) {
    losses.push(geometry_note(entry, reason));
}

fn require_geometry_record<'a>(
    records: &BTreeMap<u32, &'a ParameterRecord>,
    entry: &DirectoryEntry,
    losses: &mut Vec<LossNote>,
) -> Option<&'a ParameterRecord> {
    let record = records.get(&entry.sequence).copied();
    if record.is_none() {
        push_geometry_loss(
            losses,
            entry,
            Cause::Unreadable,
            format_args!("Parameter Data record is missing"),
        );
    }
    record
}

fn require_entity_finding_record<'a>(
    records: &BTreeMap<u32, &'a ParameterRecord>,
    entry: &DirectoryEntry,
    losses: &mut Vec<LossNote>,
) -> Option<&'a ParameterRecord> {
    let record = records.get(&entry.sequence).copied();
    if record.is_none() {
        push_entity_finding(
            losses,
            entry,
            format_args!("Parameter Data record is missing"),
        );
    }
    record
}

fn require_retained_geometry_record<'a>(
    records: &BTreeMap<u32, &'a ParameterRecord>,
    entry: &DirectoryEntry,
    losses: &mut Vec<LossNote>,
) -> Option<&'a ParameterRecord> {
    let record = records.get(&entry.sequence).copied();
    if record.is_none() {
        push_retained_geometry_loss(
            losses,
            entry,
            format_args!("Parameter Data record is missing"),
        );
    }
    record
}

fn try_entry_transform(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    matrices: crate::global::MatrixContext,
    ctx: &DecodeContext<'_>,
) -> Result<Option<cadmpeg_ir::transform::Transform>, CodecError> {
    match geometry::entry_transform(entry, entries, records, matrices, ctx) {
        Ok(transform) => Ok(Some(transform)),
        Err(error) => {
            error.non_resource()?;
            Ok(None)
        }
    }
}

fn require_geometry_transform(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    global: &crate::global::ProjectedGlobal,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<cadmpeg_ir::transform::Transform>, CodecError> {
    require_geometry_transform_in(
        entry,
        entries,
        records,
        global.matrix_context(),
        ctx,
        losses,
    )
}

fn require_geometry_transform_in(
    entry: &DirectoryEntry,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    records: &BTreeMap<u32, &ParameterRecord>,
    matrices: crate::global::MatrixContext,
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<cadmpeg_ir::transform::Transform>, CodecError> {
    match geometry::entry_transform(entry, entries, records, matrices, ctx) {
        Ok(transform) => Ok(Some(transform)),
        Err(error) => {
            let message = error.non_resource()?;
            push_geometry_loss_needing(
                losses,
                entry,
                message.needs(),
                message.cause(),
                format_args!("{message}"),
            );
            Ok(None)
        }
    }
}

fn non_resource_error(error: CodecError) -> Result<String, CodecError> {
    match error {
        CodecError::ResourceLimit(_) => Err(error),
        other => Ok(other.to_string()),
    }
}

fn pointer(record: &ParameterRecord, index: usize) -> Option<u32> {
    record.integer(index).and_then(stated_sequence)
}

fn existing_pointer(
    record: &ParameterRecord,
    index: usize,
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
) -> Option<u32> {
    pointer(record, index).filter(|sequence| entries.contains_key(*sequence))
}

fn point_position(index: &ModelIndex<'_>, id: &VertexId) -> Option<FinitePoint3> {
    let vertex = index.vertices(id.as_str(), cadmpeg_ir::index::StandardIndex)?;
    index
        .points(vertex.point.as_str(), cadmpeg_ir::index::StandardIndex)
        .map(cadmpeg_ir::topology::Point::position)
}

fn mirror_flag_valid(value: i64) -> bool {
    matches!(value, 0..=2)
}

fn vertical_text_flag_valid(value: i64) -> bool {
    matches!(value, 0..=1)
}

pub(crate) fn affine_parameter_map(source: [f64; 2], target: [f64; 2]) -> Option<(f64, f64)> {
    let source = cadmpeg_ir::scalar::IncreasingParameterInterval::new(source)?;
    let target = cadmpeg_ir::scalar::IncreasingParameterInterval::new(target)?;
    let (scale, offset) = source.affine_coefficients_to(target)?;
    Some((scale.get(), offset.get()))
}

/// The interval on which a pcurve on a Type 120 or 122 surface states the
/// parameter of the directrix: the unit interval of a line entity, else the
/// interval `stated` of the construction.
pub(crate) fn directrix_file_interval(is_line: bool, stated: Option<[f64; 2]>) -> Option<[f64; 2]> {
    if is_line {
        Some([0.0, 1.0])
    } else {
        stated
    }
}

fn base_curve_type_allowed(entity_type: i64, form: i64, global_table: GlobalTable) -> bool {
    matches!(
        (entity_type, form),
        (100 | 110 | 112, 0) | (104, 0..=3) | (126, 0..=5)
    ) || (!matches!(global_table, GlobalTable::V4_0)
        && matches!((entity_type, form), (130 | 142, 0)))
}

fn record_numbers<const N: usize>(
    record: &ParameterRecord,
    start: usize,
    entry: &DirectoryEntry,
    domain: LossDomain,
    losses: &mut Vec<LossNote>,
    reason: &'static str,
) -> Option<[f64; N]> {
    let mut values = [0.0; N];
    for (offset, slot) in values.iter_mut().enumerate() {
        match start
            .checked_add(offset)
            .and_then(|field| record.number(field))
        {
            Some(value) => *slot = value,
            None => {
                push_domain_loss(
                    losses,
                    entry,
                    domain,
                    Cause::Unreadable,
                    format_args!("{reason}"),
                );
                return None;
            }
        }
    }
    Some(values)
}

/// Admits one record that decoding adds after the model, as entities that the
/// model may have left no budget for. A refusal states `lost` with the reason.
fn admit_last(
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
    entities: u64,
    operation: &'static str,
    lost: impl FnOnce(&str) -> LossNote,
) -> bool {
    let admitted = ctx.admit_optional(0, entities, operation).is_ok();
    if !admitted {
        losses.push(lost(
            "is not stated: the entities budget left by the model cannot hold it",
        ));
    }
    admitted
}

mod analytic_surfaces;
pub(crate) mod annotation;
mod brep;
mod composite;
mod conics;
pub(crate) mod copious;
pub(crate) mod csg;
pub(crate) mod curve_conversion;
mod curve_uses;
pub(crate) mod drawing;
mod free_edge;
pub(crate) mod geometry;
pub(crate) mod implementor_properties;
pub(crate) mod nurbs_controls;
mod offsets;
pub(crate) mod ownership;
pub(crate) mod presentation;
pub(crate) mod properties;
mod spline_extension;
mod splines;
pub(crate) mod structure;
pub(crate) mod surfaces;
mod trimming;

#[cfg(test)]
mod tests;
