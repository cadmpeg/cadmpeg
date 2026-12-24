// SPDX-License-Identifier: Apache-2.0
//! Giving up one part a decoder cannot read.
//!
//! A part is a unit the format frames by itself: an archive entry, a
//! compressed stream, a record with its own length or terminator, a section,
//! an XML element. A decoder that cannot read a part gives up that part only:
//! one `unknowns` stub stands for it, linked to the innermost record that
//! contains it, its bytes are retained, and one loss names it:
//! `record.unreadable` where its bytes break its format's rules, and
//! `record.undecoded` where they conform and the decoder does not decode
//! them. Nothing else in the document describes the failure.

pub mod at_offset;
pub mod outcome;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::CodecId;
use cadmpeg_core::CodecError;

use crate::codec::member::Moved;
use crate::document::CadIr;
use crate::hash::digest::Sha256Digest;
use crate::ids::{Identity, UnknownId};
use crate::native::NativeRecord;
use crate::provenance::{SourceOwner, SourceProvenance, StreamName};
use crate::report::loss::{LossKind, LossNote, LossTaxonomy, NamespacedLossKind};
use crate::report::Severity;
use crate::source_fidelity::{RetainedBytes, RetainedSourceRecord, SourceFidelity};
use crate::unknown::NativeUnknownRecord;

/// The `record.unreadable` loss: one per given-up part whose bytes break
/// its format's rules.
#[must_use]
pub fn record_unreadable_kind() -> LossKind {
    Cause::Unreadable.kind()
}

/// The `record.undecoded` loss: one per given-up part that conforms to its
/// format and that the decoder does not decode.
#[must_use]
pub fn record_undecoded_kind() -> LossKind {
    Cause::Undecoded.kind()
}

/// Why a decoder gives up a part or a record (CADIR §3.3). It selects the
/// shared code of the give-up's one loss.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// The bytes break the format's own rules: the framing, the grammar, a
    /// reference to a record that does not exist, or a value that the type
    /// forbids. The loss is `record.unreadable` (Error, strict floor Error).
    Unreadable,
    /// The bytes conform to the format, and the decoder does not decode
    /// them: it has no reading for the form, or a bound of §2.5 or of the
    /// caller's limits cuts the content. The loss is `record.undecoded`
    /// (Warning). A decoder that cannot tell which cause applies, where the
    /// framing holds and the record is of a kind that the format allows,
    /// states this cause.
    Undecoded,
}

impl Cause {
    /// The cause of a give-up that `error` ends: [`Cause::Undecoded`] for a
    /// form the decoder has no reading for, a dialect it does not decode, or
    /// a resource refusal, which is a bound, and `self` otherwise.
    #[must_use]
    pub const fn of(self, error: &CodecError) -> Self {
        match error {
            CodecError::NotImplemented(_)
            | CodecError::UnsupportedDialect { .. }
            | CodecError::ResourceLimit(_) => Self::Undecoded,
            _ => self,
        }
    }

    /// The error of a give-up of this cause with the text `why`: `Malformed`
    /// for bytes that break the format, `NotImplemented` for a form without
    /// a reading.
    #[must_use]
    pub fn error(self, why: impl Into<String>) -> CodecError {
        match self {
            Self::Unreadable => CodecError::Malformed(why.into()),
            Self::Undecoded => CodecError::NotImplemented(why.into()),
        }
    }

    /// The shared code of the give-up's loss.
    #[must_use]
    pub fn kind(self) -> LossKind {
        let code = match self {
            Self::Unreadable => "record.unreadable",
            Self::Undecoded => "record.undecoded",
        };
        NamespacedLossKind::new(
            crate::loss_namespace!("decode"),
            code,
            LossTaxonomy::DecodeDiagnostic,
        )
        .into()
    }

    /// The severity of the give-up's loss.
    #[must_use]
    pub const fn severity(self) -> Severity {
        match self {
            Self::Unreadable => Severity::Error,
            Self::Undecoded => Severity::Warning,
        }
    }

    /// The loss of a give-up of this cause, with `message`, outside the
    /// give-up records of the part helper, as when a decoder states a
    /// partial form for content past a bound.
    #[must_use]
    pub fn note(self, message: impl Into<String>) -> LossNote {
        LossNote::new(self.kind(), message).with_severity(self.severity())
    }
}

/// Whether `kind` is the code of a give-up: `record.unreadable` or
/// `record.undecoded`.
#[must_use]
pub fn gives_up(kind: &LossKind) -> bool {
    [Cause::Unreadable, Cause::Undecoded]
        .into_iter()
        .any(|cause| *kind == cause.kind())
}

/// A record a decoder drops after reading it, for a reason of its content,
/// with no framed bytes of it in hand (CADIR §3.3). Its give-up has no
/// `unknowns` stub: its one loss, of the code its [`Cause`] selects, names
/// the record's id, its span where the decoder holds one, the error text,
/// and the sorted ids of the records dropped with it.
#[derive(Debug, Clone)]
#[must_use]
pub struct GivenUpRecord {
    record: Identity,
    cause: Cause,
    error: String,
    provenance: Option<SourceProvenance>,
    length: Option<u64>,
    dropped: Vec<String>,
    marked: Option<Vec<String>>,
}

impl GivenUpRecord {
    /// The record whose id is `record`, dropped for `cause` with the text
    /// `error`.
    pub fn new(record: impl Into<Identity>, cause: Cause, error: impl std::fmt::Display) -> Self {
        Self {
            record: record.into(),
            cause,
            error: error.to_string(),
            provenance: None,
            length: None,
            dropped: Vec::new(),
            marked: None,
        }
    }

    /// The record whose id is `record`, dropped for `cause` as the codec
    /// loss `why` states: the error text is `why`'s code and message, at
    /// `why`'s provenance.
    pub fn caused_by(record: impl Into<Identity>, cause: Cause, why: &LossNote) -> Self {
        Self::new(record, cause, format_args!("{}: {}", why.code, why.message))
            .at(why.provenance.clone())
    }

    /// The record's position in its source.
    pub fn at(mut self, provenance: impl Into<Option<SourceProvenance>>) -> Self {
        self.provenance = provenance.into();
        self
    }

    /// The record's length in bytes from its position.
    pub const fn spanning(mut self, length: u64) -> Self {
        self.length = Some(length);
        self
    }

    /// The records dropped because they need this record.
    pub fn dropping<I>(mut self, records: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<Identity>,
    {
        join_sorted(
            &mut self.dropped,
            records
                .into_iter()
                .map(|record| record.into().as_str().to_owned()),
        );
        self
    }

    /// States what else the document lacks because the record was given up,
    /// such as the transforms its value would have composed, as
    /// [`Part::costing`] does for a part.
    pub fn costing(mut self, consequence: impl std::fmt::Display) -> Self {
        self.error = format!("{}; {consequence}", self.error);
        self
    }

    /// The records that state their unstated children marked because this
    /// record is dropped (§5.6).
    pub fn marking<I>(mut self, records: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<Identity>,
    {
        join_sorted(
            self.marked.get_or_insert_with(Vec::new),
            records
                .into_iter()
                .map(|record| record.into().as_str().to_owned()),
        );
        self
    }

    /// The one loss of the give-up.
    #[must_use]
    pub fn loss(self) -> LossNote {
        let span = self
            .provenance
            .as_ref()
            .map(|provenance| {
                let stream = provenance.source_stream().map_or("", StreamName::as_str);
                let length = self
                    .length
                    .map(|length| format!(" length={length}"))
                    .unwrap_or_default();
                format!(" stream={stream:?} offset={}{length}", provenance.offset)
            })
            .unwrap_or_default();
        let head = format!("record {}{span} given up: {}", self.record, self.error);
        let tail = Tail {
            dropped: self.dropped,
            marked: self.marked.filter(|marked| !marked.is_empty()),
            ..Tail::default()
        };
        let loss = charge(self.cause, &head, self.record, tail);
        match self.provenance {
            Some(provenance) => loss.with_provenance(provenance),
            None => loss,
        }
    }
}

/// The loss of `cause` that names `named` given up: `head`, then the lists
/// of `tail`, with the ids it carries for the decode wrapper.
fn charge(cause: Cause, head: &str, named: Identity, tail: Tail) -> LossNote {
    let mut loss = cause.note(message(head, Some(&tail)));
    loss.give_up = Some(Box::new(GiveUpIds::Charge { named, tail }));
    loss
}

/// The ids of a give-up that its loss carries, from which the decode
/// wrapper names the records dropped with each give-up (§3.3). The report's
/// wire form leaves them out: its text states them.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum GiveUpIds {
    /// A give-up's loss: the given-up record or stub, and the lists the
    /// text names after its head.
    Charge { named: Identity, tail: Tail },
    /// A `record.dropped-with` note: `record` is dropped only because it
    /// needs `needs`.
    Needs { record: Identity, needs: Identity },
}

/// The one loss of a record a decoder drops whole for `cause` as the codec
/// loss `why` states: the loss of [`GivenUpRecord::caused_by`], which names
/// the record by its id `record` and carries `why`'s code and message.
#[must_use]
pub fn record_given_up(record: impl Into<Identity>, cause: Cause, why: &LossNote) -> LossNote {
    GivenUpRecord::caused_by(record, cause, why).loss()
}

/// The note that a decoder drops `record` only because it needs `needs`,
/// a record whose give-up a loss names, or a record that one names as
/// dropped. The decode wrapper names `record` among the records
/// that give-up drops, and removes the note (CADIR §3.3).
#[must_use]
pub fn dropped_with(record: impl Into<Identity>, needs: impl Into<Identity>) -> LossNote {
    let (record, needs) = (record.into(), needs.into());
    let mut note = crate::codec::loss::DecodeLossCode::RecordDroppedWith
        .note(format!("record {record} needs {needs}"));
    note.give_up = Some(Box::new(GiveUpIds::Needs { record, needs }));
    note
}

/// Maps each id the give-up `loss` carries through `map`, and restates its
/// text to match, as when a decoder composing several documents rescopes one
/// document's records before the decode wrapper names what each give-up
/// drops. A loss that carries no ids is unchanged.
///
/// # Errors
///
/// [`CodecError::Malformed`] when `map` returns text that is no id, or the
/// error `map` returns.
pub fn rescope_give_up(
    loss: &mut LossNote,
    map: impl FnMut(&str) -> Result<String, CodecError>,
) -> Result<(), CodecError> {
    let Some((old_head, old_tail)) = loss.give_up.as_deref().map(give_up_text) else {
        return Ok(());
    };
    map_give_up(loss, map)?;
    if let Some((head, tail)) = loss.give_up.as_deref().map(give_up_text) {
        loss.message = loss
            .message
            .strip_suffix(&old_tail)
            .unwrap_or(&loss.message)
            .replacen(&old_head, &head, 1)
            + &tail;
    }
    Ok(())
}

/// Maps each id the give-up `loss` carries through `map`, and leaves its
/// text as it is, as when a decoder restates the whole text with the same
/// map.
///
/// # Errors
///
/// [`CodecError::Malformed`] when `map` returns text that is no id, or the
/// error `map` returns.
pub fn map_give_up(
    loss: &mut LossNote,
    mut map: impl FnMut(&str) -> Result<String, CodecError>,
) -> Result<(), CodecError> {
    let mut id = |id: &str| {
        Identity::new(map(id)?).map_err(|error| CodecError::malformed(format_args!("{error}")))
    };
    match loss.give_up.as_deref_mut() {
        None => {}
        Some(GiveUpIds::Needs { record, needs }) => {
            *record = id(record.as_str())?;
            *needs = id(needs.as_str())?;
        }
        Some(GiveUpIds::Charge { named, tail }) => {
            *named = id(named.as_str())?;
            for list in [&mut tail.dropped].into_iter().chain(tail.marked.as_mut()) {
                let mapped = list
                    .iter()
                    .map(|entry| id(entry).map(|id| id.as_str().to_owned()))
                    .collect::<Result<Vec<_>, _>>()?;
                list.clear();
                join_sorted(list, mapped);
            }
        }
    }
    Ok(())
}

/// Gives the source stream that `loss` names, in its provenance and in the
/// text of a give-up, the name that `stream` states for it, as when a decoder
/// moves the records of a component file into the document that places the
/// file. The root stream has the empty name, as it has for a retained record.
///
/// # Errors
///
/// [`CodecError::Malformed`] where `stream` states an empty name.
pub fn rescope_stream(loss: &mut LossNote, stream: Moved<'_>) -> Result<(), CodecError> {
    let Some(provenance) = &mut loss.provenance else {
        return Ok(());
    };
    let old = provenance.source_stream().map_or("", StreamName::as_str);
    let Some(new) = stream(old) else {
        return Ok(());
    };
    let new = StreamName::try_from(new).map_err(CodecError::malformed)?;
    if loss.give_up.is_some() {
        restate_stream(&mut loss.message, old, &new);
    }
    provenance.set_stream(new);
    Ok(())
}

/// Restates the `stream=` field of the give-up text `text` from `old` to
/// `new`.
fn restate_stream(text: &mut String, old: &str, new: &StreamName) {
    let field = |stream: &str| format!(" stream={stream:?} offset=");
    let old = field(old);
    if let Some(at) = text.find(&old) {
        text.replace_range(at..at + old.len(), &field(new.as_str()));
    }
}

/// The text that names the ids of `ids` at the head of its message, and
/// the text of the list that ends it.
fn give_up_text(ids: &GiveUpIds) -> (String, String) {
    match ids {
        GiveUpIds::Needs { record, needs } => {
            (format!("record {record} needs {needs}"), String::new())
        }
        GiveUpIds::Charge { named, tail } => (named.as_str().to_owned(), tail_text(tail)),
    }
}

/// The given-up record or stub the give-up loss `loss` names, and the
/// records it names dropped, where `loss` carries them.
pub(crate) fn charged(loss: &LossNote) -> Option<(&Identity, &[String])> {
    match loss.give_up.as_deref() {
        Some(GiveUpIds::Charge { named, tail }) => Some((named, &tail.dropped)),
        _ => None,
    }
}

/// The record a [`dropped_with`] note drops and the record it needs.
#[must_use]
pub fn needs(loss: &LossNote) -> Option<(&Identity, &Identity)> {
    match loss.give_up.as_deref() {
        Some(GiveUpIds::Needs { record, needs }) => Some((record, needs)),
        _ => None,
    }
}

/// Adds to the give-up loss `loss` the records `dropped` and
/// `marked`, and the `stated` outcome of each stored state, and restates its
/// tail. A loss that carries no give-up is unchanged.
pub(crate) fn name_released(
    loss: &mut LossNote,
    dropped: impl IntoIterator<Item = String>,
    marked: impl IntoIterator<Item = String>,
    stated: impl IntoIterator<Item = String>,
) {
    let Some(GiveUpIds::Charge { tail, .. }) = loss.give_up.as_deref_mut() else {
        return;
    };
    let old = tail_text(tail);
    join_sorted(&mut tail.dropped, dropped);
    let marked = marked.into_iter().collect::<Vec<_>>();
    if !marked.is_empty() {
        join_sorted(tail.marked.get_or_insert_with(Vec::new), marked);
    }
    tail.stated.extend(stated);
    let head_len = loss
        .message
        .strip_suffix(&old)
        .map_or(loss.message.len(), str::len);
    loss.message.truncate(head_len);
    loss.message.push_str(&tail_text(tail));
}

/// One part as its decoder names it before reading it.
#[derive(Debug, Clone)]
pub struct Part<'a> {
    codec: &'static str,
    kind: &'static str,
    name: Option<String>,
    stream: Option<StreamName>,
    offset: u64,
    bytes: PartBytes<'a>,
    holds: BTreeSet<ArenaClass>,
    containing: Vec<Identity>,
    dropped: Vec<Identity>,
    marked: Vec<Identity>,
    lost: Vec<String>,
    consequence: Option<String>,
}

#[derive(Debug, Clone)]
enum PartBytes<'a> {
    Inline(&'a [u8]),
    DigestOnly(&'a [u8]),
    Digest { byte_len: u64, sha256: Sha256Digest },
}

impl PartBytes<'_> {
    fn byte_len(&self) -> u64 {
        match self {
            Self::Inline(bytes) | Self::DigestOnly(bytes) => u64_from_index(bytes.len()),
            Self::Digest { byte_len, .. } => *byte_len,
        }
    }
}

impl<'a> Part<'a> {
    /// A part of `kind` whose bytes are `extent`, in the root stream of
    /// `codec`'s source, holding content of the classes in `holds`.
    #[must_use]
    pub fn new(
        codec: &'static str,
        kind: &'static str,
        extent: View<'a>,
        holds: impl IntoIterator<Item = ArenaClass>,
    ) -> Self {
        Self::at(
            codec,
            kind,
            u64_from_index(extent.start()),
            extent.window(),
            holds,
        )
    }

    /// A part of `kind` whose `bytes` start at `offset` in the root stream
    /// of `codec`'s source, holding content of the classes in `holds`.
    ///
    /// The classes are those the part's bytes can hold. The retained bytes of
    /// a given-up part are marked `untyped` with them.
    #[must_use]
    pub fn at(
        codec: &'static str,
        kind: &'static str,
        offset: u64,
        bytes: &'a [u8],
        holds: impl IntoIterator<Item = ArenaClass>,
    ) -> Self {
        Self {
            codec,
            kind,
            name: None,
            stream: None,
            offset,
            bytes: PartBytes::Inline(bytes),
            holds: holds.into_iter().collect(),
            containing: Vec::new(),
            dropped: Vec::new(),
            marked: Vec::new(),
            lost: Vec::new(),
            consequence: None,
        }
    }

    /// Gives the name the source stores for the part, such as an archive
    /// entry's path, for the loss to report.
    #[must_use]
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// Places the part in a named stream. The part's offset is an offset in
    /// that stream.
    #[must_use]
    pub fn in_stream(mut self, stream: StreamName) -> Self {
        self.stream = Some(stream);
        self
    }

    /// Links the part to the innermost record that contains it.
    #[must_use]
    pub fn contained_in(mut self, record: Identity) -> Self {
        self.containing = vec![record];
        self
    }

    /// Names records the decoder drops because they need this part.
    #[must_use]
    pub fn dropping(mut self, records: impl IntoIterator<Item = Identity>) -> Self {
        self.dropped.extend(records);
        self
    }

    /// Names records the decoder states in a partial form or with a mark
    /// because they lose this part's records (§5.6, Unstated children).
    #[must_use]
    pub fn marking(mut self, records: impl IntoIterator<Item = Identity>) -> Self {
        self.marked.extend(records);
        self
    }

    /// Names entries removed from records the decoder keeps because the
    /// entries need this part. Each text names the record and the entry it
    /// lost.
    #[must_use]
    pub fn losing_entries(mut self, entries: impl IntoIterator<Item = String>) -> Self {
        self.lost.extend(entries);
        self
    }

    /// States what else the document lacks because the part was given up,
    /// such as content the part would have placed.
    #[must_use]
    pub fn costing(mut self, consequence: impl Into<String>) -> Self {
        self.consequence = Some(consequence.into());
        self
    }

    /// Keeps only the length and digest of the part's bytes, for a decoder
    /// that already retains them in a record holding the whole stream.
    #[must_use]
    pub fn digest_only(mut self) -> Self {
        if let PartBytes::Inline(bytes) = self.bytes {
            self.bytes = PartBytes::DigestOnly(bytes);
        }
        self
    }

    /// Describes a part whose stored bytes occupy multiple borrowed extents.
    #[must_use]
    pub fn digest_chunks(mut self, chunks: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let (byte_len, sha256) = Sha256Digest::digest_chunks(chunks);
        self.bytes = PartBytes::Digest { byte_len, sha256 };
        self
    }

    /// Adds to the part what `other`, a reading of the part with the same id,
    /// states: the longer bytes, all of its lists, and a consequence that the
    /// part does not state.
    fn join(&mut self, other: Self) {
        if other.bytes.byte_len() > self.bytes.byte_len() {
            self.bytes = other.bytes;
        }
        self.name = self.name.take().or(other.name);
        self.containing.extend(other.containing);
        self.holds.extend(other.holds);
        self.dropped.extend(other.dropped);
        self.marked.extend(other.marked);
        self.lost.extend(other.lost);
        self.consequence = match (self.consequence.take(), other.consequence) {
            (Some(stated), Some(added)) if stated.split("; ").any(|one| one == added) => {
                Some(stated)
            }
            (Some(stated), Some(added)) => Some(format!("{stated}; {added}")),
            (stated, added) => stated.or(added),
        };
    }

    /// The id of the part's stub, minted from codec, part kind, stream, and
    /// offset.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when the codec name cannot open an id.
    pub fn id(&self) -> Result<UnknownId, CodecError> {
        part_id(
            self.codec,
            &part_address(self.kind, self.stream.as_ref(), self.offset),
        )
    }

    fn offset(&self) -> u64 {
        self.offset
    }
}

/// The address a part's stub id is minted from: its kind, stream, and
/// offset, each length-prefixed.
fn part_address(kind: &str, stream: Option<&StreamName>, offset: u64) -> Vec<u8> {
    let stream = stream.map_or("", StreamName::as_str);
    let mut address = Vec::new();
    for field in [kind.as_bytes(), stream.as_bytes()] {
        address.extend_from_slice(&u64_from_index(field.len()).to_be_bytes());
        address.extend_from_slice(field);
    }
    address.extend_from_slice(&offset.to_be_bytes());
    address
}

/// The address the stub id of a record given up after the decode is minted
/// from: its kind and its path in the document, each length-prefixed, after
/// a tag no length of a part's kind takes.
fn record_address(kind: &str, path: &str) -> Vec<u8> {
    let mut address = (u64::MAX - 1).to_be_bytes().to_vec();
    for field in [kind.as_bytes(), path.as_bytes()] {
        address.extend_from_slice(&u64_from_index(field.len()).to_be_bytes());
        address.extend_from_slice(field);
    }
    address
}

fn part_id(codec: &str, address: &[u8]) -> Result<UnknownId, CodecError> {
    UnknownId::mint(format!(
        "{codec}:source:part#{}",
        crate::hash::sha256_hex(address)
    ))
    .map_err(CodecError::malformed)
}

/// A part its decoder gave up: the stub, the retained bytes, and the loss.
#[derive(Debug, Clone)]
pub struct GivenUpPart {
    codec: &'static str,
    kind: &'static str,
    name: Option<String>,
    stream: Option<StreamName>,
    offset: u64,
    stub: NativeUnknownRecord,
    retained: RetainedSourceRecord,
    loss: LossNote,
    /// The loss message before the records the give-up drops.
    head: String,
    tail: Option<Tail>,
}

/// The records a give-up drops and marks and the entries it loses, which
/// its loss names after the head.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Tail {
    dropped: Vec<String>,
    marked: Option<Vec<String>>,
    /// The outcome of each stored state that the release changed.
    stated: Vec<String>,
    lost: Vec<String>,
}

/// The loss message of a part: `head`, then the lists of `tail`.
fn message(head: &str, tail: Option<&Tail>) -> String {
    let mut message = head.to_owned();
    if let Some(tail) = tail {
        message.push_str(&tail_text(tail));
    }
    message
}

/// The lists of `tail` as a loss message states them after its head.
fn tail_text(tail: &Tail) -> String {
    let mut text = format!("; dropped=[{}]", tail.dropped.join(", "));
    if let Some(marked) = &tail.marked {
        text.push_str("; marked=[");
        text.push_str(&marked.join(", "));
        text.push(']');
    }
    for stated in &tail.stated {
        text.push_str("; ");
        text.push_str(stated);
    }
    if !tail.lost.is_empty() {
        text.push_str("; lost=[");
        text.push_str(&tail.lost.join(", "));
        text.push(']');
    }
    text
}

/// Puts the ids of `more` into the sorted set `ids`.
fn join_sorted(ids: &mut Vec<String>, more: impl IntoIterator<Item = String>) {
    ids.extend(more);
    ids.sort_unstable();
    ids.dedup();
}

impl GivenUpPart {
    /// The stub id of a record the decode wrapper gives up after the decode,
    /// minted from codec, the record's kind, and its path in the document,
    /// which stand for the part's kind, stream, and offset.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when the codec name cannot open an id.
    pub(crate) fn record_id(codec: &str, kind: &str, path: &str) -> Result<UnknownId, CodecError> {
        part_id(codec, &record_address(kind, path))
    }

    /// A record the decode wrapper gives up after the decode, as a part: its
    /// kind is the record's, its stream is the record's path in the
    /// document, its bytes are the record's canonical JSON `text`, kept
    /// `untyped` with `classes`, and `loss` names it. It sits in no record,
    /// so its stub links to the document.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when `path` is empty or the codec name
    /// cannot open an id.
    pub(crate) fn of_record(
        codec: &'static str,
        kind: &'static str,
        path: &str,
        text: Vec<u8>,
        classes: impl IntoIterator<Item = ArenaClass>,
        loss: LossNote,
    ) -> Result<Self, CodecError> {
        let stream = StreamName::try_from(path.to_owned())
            .map_err(|_| CodecError::malformed("a given-up record has an empty path"))?;
        let retained = RetainedSourceRecord::from_bytes(
            SourceOwner::from(stream.clone()),
            0,
            RetainedBytes::Inline { data: text.into() },
        )?
        .with_untyped(classes);
        Ok(Self {
            codec,
            kind,
            name: None,
            stream: Some(stream),
            offset: 0,
            stub: NativeUnknownRecord {
                id: Self::record_id(codec, kind, path)?,
                links: Vec::new(),
            },
            retained,
            head: loss.message.clone(),
            tail: None,
            loss,
        })
    }

    #[doc = "Coalesce repeated readings of the same source part, retaining every containing link."]
    #[doc = "Returns a malformed error when equal part identities carry different source images or losses."]
    pub fn coalesce(mut parts: Vec<Self>) -> Result<Vec<Self>, CodecError> {
        parts.sort_by(|left, right| left.id().cmp(right.id()));
        let mut conflict = false;
        parts.dedup_by(|next, previous| {
            if next.id() != previous.id() {
                return false;
            }
            if next.codec != previous.codec
                || next.kind != previous.kind
                || next.stream != previous.stream
                || next.offset != previous.offset
                || next.retained != previous.retained
                || next.loss != previous.loss
            {
                conflict = true;
                return false;
            }
            previous.stub.links.append(&mut next.stub.links);
            true
        });
        if conflict {
            Err(CodecError::malformed(
                "repeated given-up part has contradictory source images or losses",
            ))
        } else {
            for part in &mut parts {
                part.stub.links.sort();
                part.stub.links.dedup();
            }
            Ok(parts)
        }
    }

    /// The stub's id.
    #[must_use]
    pub fn id(&self) -> &UnknownId {
        &self.stub.id
    }

    /// The part's kind, as its decoder named it.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        self.kind
    }

    /// The name the source stores for the part, where its decoder read one.
    #[must_use]
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The stream that holds the part, where its decoder named one.
    #[must_use]
    pub const fn stream(&self) -> Option<&StreamName> {
        self.stream.as_ref()
    }

    /// Restates a part of a document that the stream `container` of an
    /// outer document holds, for a decoder that reads the nested document
    /// into the outer one. The part's stream becomes `container`, followed
    /// by `/` and the part's own stream where it has one; its offset stays
    /// an offset in that stream. The stub id is minted from `container` and
    /// the part's own address, so it equals no id a part of the outer
    /// document takes. The loss is restated with the new stream and id.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] when the stream name or the id cannot be
    /// formed, or a resource refusal for the restated loss text.
    pub fn nested_in(
        self,
        ctx: &DecodeContext<'_>,
        container: &StreamName,
    ) -> Result<Self, CodecError> {
        let Self {
            codec,
            kind,
            name,
            stream,
            offset,
            mut stub,
            retained,
            mut loss,
            mut head,
            tail,
        } = self;
        let nested = match &stream {
            Some(inner) => {
                StreamName::try_from(format!("{}/{}", container.as_str(), inner.as_str()))
                    .map_err(CodecError::malformed)?
            }
            None => container.clone(),
        };
        let mut address = u64::MAX.to_be_bytes().to_vec();
        address.extend_from_slice(&u64_from_index(container.as_str().len()).to_be_bytes());
        address.extend_from_slice(container.as_str().as_bytes());
        address.extend_from_slice(&part_address(kind, stream.as_ref(), offset));
        let id = part_id(codec, &address)?;
        if gives_up(&loss.code) {
            restate_record(&mut head, stub.id.as_str(), id.as_str());
        }
        restate_stream(
            &mut head,
            stream.as_ref().map_or("", StreamName::as_str),
            &nested,
        );
        loss.message = message(&head, tail.as_ref());
        if let Some(GiveUpIds::Charge { named, .. }) = loss.give_up.as_deref_mut() {
            *named = Identity::from(id.clone());
        }
        ctx.retain_bytes(
            u64_from_index(loss.message.len()),
            "nested given-up part loss",
        )?;
        loss.provenance =
            Some(SourceProvenance::in_stream(codec, nested.clone(), offset).with_tag(kind));
        stub.id = id;
        Ok(Self {
            codec,
            kind,
            name,
            stream: Some(nested.clone()),
            offset,
            stub,
            retained: retained.with_owner(nested),
            loss,
            head,
            tail,
        })
    }

    /// A copy of the loss that names the part, for a report that does not
    /// commit it.
    #[must_use]
    pub fn loss(&self) -> LossNote {
        self.loss.clone()
    }

    /// Names in the loss the records that a release drops and marks because
    /// they need the part's record, and the `stated` outcome of each stored
    /// state it changed, for a decoder that releases them after it gave the
    /// part up (§3.3).
    ///
    /// # Errors
    ///
    /// A resource refusal for the restated loss text.
    pub(crate) fn name_released(
        &mut self,
        ctx: &DecodeContext<'_>,
        dropped: impl IntoIterator<Item = String>,
        marked: impl IntoIterator<Item = String>,
        stated: impl IntoIterator<Item = String>,
    ) -> Result<(), CodecError> {
        let tail = self.tail.get_or_insert_with(Tail::default);
        join_sorted(&mut tail.dropped, dropped);
        join_sorted(tail.marked.get_or_insert_with(Vec::new), marked);
        tail.stated.extend(stated);
        let restated = message(&self.head, Some(tail));
        ctx.retain_bytes(u64_from_index(restated.len()), "given-up part loss")?;
        self.loss.message = restated;
        self.loss.give_up = Some(Box::new(GiveUpIds::Charge {
            named: Identity::from(self.stub.id.clone()),
            tail: tail.clone(),
        }));
        Ok(())
    }

    /// Renames the records the loss names as dropped and marked through
    /// `rename`, for a decoder that rewrites the ids of the records it
    /// decoded after it gave the part up.
    ///
    /// # Errors
    ///
    /// A resource refusal for the restated loss text.
    pub fn rename_released(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut rename: impl FnMut(&str) -> String,
    ) -> Result<(), CodecError> {
        let Some(tail) = self.tail.as_mut() else {
            return Ok(());
        };
        let mut renamed = |ids: &mut Vec<String>| {
            for id in ids.iter_mut() {
                *id = rename(id);
            }
            ids.sort_unstable();
            ids.dedup();
        };
        renamed(&mut tail.dropped);
        if let Some(marked) = tail.marked.as_mut() {
            renamed(marked);
        }
        let restated = message(&self.head, Some(tail));
        ctx.retain_bytes(u64_from_index(restated.len()), "given-up part loss")?;
        self.loss.message = restated;
        if self.loss.give_up.is_some() {
            self.loss.give_up = Some(Box::new(GiveUpIds::Charge {
                named: Identity::from(self.stub.id.clone()),
                tail: tail.clone(),
            }));
        }
        Ok(())
    }

    /// The part's retained record: its bytes, or their length and digest.
    #[must_use]
    pub const fn retained(&self) -> &RetainedSourceRecord {
        &self.retained
    }

    /// Keeps `bytes`, the part's own bytes, in place of their length and
    /// digest, for a decoder that gave the part up digest-only and then finds
    /// that no other retained record keeps them.
    ///
    /// # Errors
    ///
    /// A resource refusal for the retained bytes, or
    /// [`CodecError::Malformed`] when `bytes` are not the part's bytes.
    pub fn keep_bytes(&mut self, ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<(), CodecError> {
        if self.retained.data().is_some() {
            return Ok(());
        }
        let length = u64_from_index(bytes.len());
        let digest = RetainedBytes::Digest {
            byte_len: length,
            sha256: Sha256Digest::digest(bytes),
        };
        if length != self.retained.byte_len() || digest.sha256() != self.retained.sha256() {
            return Err(CodecError::malformed(format_args!(
                "the bytes kept for given-up part {} are not its bytes",
                self.stub.id
            )));
        }
        ctx.retain_bytes(length, "given-up part source bytes")?;
        let mut data = ctx.alloc_filled(bytes.len(), 0_u8, "given-up part source bytes")?;
        data.copy_from_slice(bytes);
        let owner = self
            .stream
            .clone()
            .map_or(SourceOwner::Root, SourceOwner::from);
        self.retained = RetainedSourceRecord::from_bytes(
            owner,
            self.retained.offset(),
            RetainedBytes::Inline { data: data.into() },
        )?
        .with_untyped(self.retained.untyped().iter().copied());
        Ok(())
    }

    /// States `consequence` in the loss, as [`Part::costing`] does, for a
    /// decoder that learns it after it gave the part up.
    ///
    /// # Errors
    ///
    /// A resource refusal for the restated loss text.
    pub fn costing(
        &mut self,
        ctx: &DecodeContext<'_>,
        consequence: &str,
    ) -> Result<(), CodecError> {
        self.head.push_str("; ");
        self.head.push_str(consequence);
        let restated = message(&self.head, self.tail.as_ref());
        ctx.retain_bytes(u64_from_index(restated.len()), "given-up part loss")?;
        self.loss.message = restated;
        Ok(())
    }

    /// Links the stub to the innermost record that contains the part, for a
    /// decoder that creates that record after it gave the part up.
    #[must_use]
    pub fn contained_in(mut self, record: Identity) -> Self {
        self.stub.links = vec![record];
        self
    }

    /// Adds the stub to the codec's native `unknowns` arena of `ir` and the
    /// part's bytes to `fidelity`, and returns the loss for the decoder's
    /// report. On failure `ir` and `fidelity` are unchanged.
    ///
    /// # Errors
    ///
    /// A resource refusal for the stub's text, or [`CodecError::Malformed`]
    /// when a stub or a retained record already holds the stub's id.
    pub fn commit(
        self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        fidelity: &mut SourceFidelity,
    ) -> Result<LossNote, CodecError> {
        let Self {
            codec,
            stub,
            retained,
            loss,
            ..
        } = self;
        let codec = crate::native::namespace_codec(codec)?;
        let record = NativeRecord::from(&stub);
        if unknowns_contain(ir, record.id()) || fidelity.retained_record(stub.id.as_str()).is_some()
        {
            return Err(already_present(&stub.id));
        }
        ctx.retain_bytes(u64_from_index(record.text_len()), "given-up part stub")?;
        fidelity.insert_retained_record(stub.id, retained)?;
        let arena = ir
            .native
            .namespace_any_mut(codec)
            .arenas_mut()
            .entry(cadmpeg_core::nonblank_literal!("unknowns"))
            .or_default();
        let at = arena.partition_point(|existing| existing.id() < record.id());
        arena.insert(at, record);
        Ok(loss)
    }

    /// Commits every part, in order: one piece, one stub, each of its
    /// distinct losses.
    ///
    /// A part whose id an earlier part of `parts` has is that piece given up
    /// again: it adds its links to the stub, and its loss where that differs
    /// from the losses of the piece so far. A part whose record the document
    /// held before the call adds no stub, and a loss only where the held record
    /// spans other source bytes: the call that added the record gave the
    /// caller a loss for the piece. Losses stay in input order. Stubs of one
    /// codec enter its `unknowns` arena in one merge, in the id order
    /// committing each part would leave. On failure `ir` and `fidelity` are
    /// unchanged.
    ///
    /// # Errors
    ///
    /// A resource refusal for a stub's text, or [`CodecError::Malformed`] when
    /// a stub holds one of the ids and no retained record does.
    pub fn commit_all(
        parts: impl IntoIterator<Item = Self>,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        fidelity: &mut SourceFidelity,
    ) -> Result<Vec<LossNote>, CodecError> {
        let mut losses = Vec::new();
        let mut admitted = BTreeMap::<UnknownId, Admitted>::new();
        for part in parts {
            let Self {
                codec,
                stub,
                retained,
                loss,
                ..
            } = part;
            if let Some(piece) = admitted.get_mut(&stub.id) {
                piece.links.extend(stub.links);
                if piece.losses.iter().all(|&at| losses[at] != loss) {
                    piece.losses.push(losses.len());
                    losses.push(loss);
                }
                continue;
            }
            if let Some(held) = fidelity.retained_record(stub.id.as_str()) {
                if !same_bytes(held, &retained) {
                    losses.push(loss);
                }
                continue;
            }
            if unknowns_contain(ir, stub.id.as_str()) {
                return Err(already_present(&stub.id));
            }
            let piece = Admitted {
                codec: crate::native::namespace_codec(codec)?,
                links: stub.links,
                retained,
                losses: vec![losses.len()],
            };
            admitted.insert(stub.id, piece);
            losses.push(loss);
        }
        let mut by_codec = BTreeMap::<CodecId, Vec<NativeRecord>>::new();
        let mut kept = Vec::new();
        for (id, mut piece) in admitted {
            piece.links.sort();
            piece.links.dedup();
            let stub = NativeUnknownRecord {
                id,
                links: piece.links,
            };
            let record = NativeRecord::from(&stub);
            ctx.retain_bytes(u64_from_index(record.text_len()), "given-up part stub")?;
            by_codec.entry(piece.codec).or_default().push(record);
            kept.push((stub.id, piece.retained));
        }
        for (id, retained) in kept {
            fidelity.insert_retained_record(id, retained)?;
        }
        for (codec, incoming) in by_codec {
            let arena = ir
                .native
                .namespace_any_mut(codec)
                .arenas_mut()
                .entry(cadmpeg_core::nonblank_literal!("unknowns"))
                .or_default();
            merge_sorted_records(arena, incoming);
        }
        Ok(losses)
    }
}

/// A piece that [`GivenUpPart::commit_all`] adds to the document.
struct Admitted {
    codec: CodecId,
    links: Vec<Identity>,
    retained: RetainedSourceRecord,
    /// The places of its losses among those of the call.
    losses: Vec<usize>,
}

/// Whether two retained records span the same source bytes, kept or digested.
fn same_bytes(held: &RetainedSourceRecord, given_up: &RetainedSourceRecord) -> bool {
    held.offset() == given_up.offset()
        && held.byte_len() == given_up.byte_len()
        && held.sha256() == given_up.sha256()
}

fn already_present(id: &UnknownId) -> CodecError {
    CodecError::malformed(format_args!("given-up part {id} is already present"))
}

fn unknowns_contain(ir: &CadIr, id: &str) -> bool {
    ir.native.iter_any().any(|(_, namespace)| {
        namespace.arenas().get("unknowns").is_some_and(|arena| {
            let at = arena.partition_point(|existing| existing.id() < id);
            arena.get(at).is_some_and(|existing| existing.id() == id)
        })
    })
}

fn merge_sorted_records(arena: &mut Vec<NativeRecord>, mut incoming: Vec<NativeRecord>) {
    if incoming.is_empty() {
        return;
    }
    incoming.sort_by(|left, right| left.id().cmp(right.id()));
    if arena.is_empty() {
        *arena = incoming;
        return;
    }
    let existing = std::mem::take(arena);
    let mut merged = Vec::with_capacity(existing.len() + incoming.len());
    let mut left = existing.into_iter().peekable();
    let mut right = incoming.into_iter().peekable();
    loop {
        match (left.peek(), right.peek()) {
            (Some(left_record), Some(right_record)) if left_record.id() <= right_record.id() => {
                if let Some(record) = left.next() {
                    merged.push(record);
                }
            }
            (Some(_), Some(_)) => {
                if let Some(record) = right.next() {
                    merged.push(record);
                }
            }
            (Some(_), None) => {
                merged.extend(left);
                break;
            }
            (None, Some(_)) => {
                merged.extend(right);
                break;
            }
            (None, None) => break,
        }
    }
    *arena = merged;
}

/// Restates the give-up loss of the part whose stub id changed
/// from `from` to `to`, as when a decoder composing several documents
/// rescopes one document's records. Returns whether `loss` names `from`.
#[cfg(test)]
pub(crate) fn restate_loss(loss: &mut LossNote, from: &str, to: &str) -> bool {
    charged(loss).is_some_and(|(named, _)| named.as_str() == from)
        && rescope_give_up(loss, |id| Ok(if id == from { to } else { id }.to_owned())).is_ok()
}

/// Restates the `record=` field of the loss text `text` from `from` to
/// `to`. Returns whether `text` names `from`.
fn restate_record(text: &mut String, from: &str, to: &str) -> bool {
    let field = format!(" record={from}: ");
    let Some(at) = text.find(&field) else {
        return false;
    };
    text.replace_range(at..at + field.len(), &format!(" record={to}: "));
    true
}

/// Links the committed stub `id` in `codec`'s `unknowns` arena to the
/// innermost record that contains its part, replacing any link it had, for a
/// decoder that defines that record after the commit, as when a decoder
/// composing several documents defines the member that holds the part.
/// Returns whether `ir` holds the stub.
///
/// # Errors
///
/// [`CodecError::Malformed`] when `id` cannot name a stub.
pub fn link_committed(
    ir: &mut CadIr,
    codec: &str,
    id: &str,
    record: Identity,
) -> Result<bool, CodecError> {
    let Some(arena) = ir
        .native
        .0
        .get_mut(codec)
        .and_then(|namespace| namespace.arenas_mut().get_mut("unknowns"))
    else {
        return Ok(false);
    };
    // The arena is in identity order only once the document is finalized.
    let found = match arena.binary_search_by(|stub| stub.id().cmp(id)) {
        Ok(at) => Some(at),
        Err(_) => arena.iter().position(|stub| stub.id() == id),
    };
    let Some(at) = found else {
        return Ok(false);
    };
    arena[at] = NativeRecord::from(&NativeUnknownRecord {
        id: UnknownId::mint(id.to_owned()).map_err(CodecError::malformed)?,
        links: vec![record],
    });
    Ok(true)
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for cadmpeg_core::decode::DecodeContext<'_> {}
}

/// Gives up the parts a decoder cannot read.
pub trait DecodeParts: sealed::Sealed {
    /// Gives up `part` after its decode, run inside
    /// [`DecodeContext::run_part`], failed with `error`, for `cause`. A
    /// resource refusal of the part's scope is a bound, so its give-up
    /// states [`Cause::Undecoded`] whatever `cause` is.
    ///
    /// # Errors
    ///
    /// `error` itself when it is fatal to the session, a refusal in force,
    /// or a resource refusal for the retained bytes.
    fn give_up_part(
        &self,
        part: Part<'_>,
        cause: Cause,
        error: CodecError,
    ) -> Result<GivenUpPart, CodecError>;

    /// Runs `read`, the decode of `part`, inside [`DecodeContext::run_part`].
    /// A part that does not decode goes to `given_up` for `cause`, as
    /// [`DecodeParts::give_up_part`] gives it up, and has no value.
    ///
    /// # Errors
    ///
    /// An error that is fatal to the session, or a resource refusal for the
    /// retained bytes.
    fn decode_part<T>(
        &self,
        part: Part<'_>,
        cause: Cause,
        given_up: &mut Vec<GivenUpPart>,
        read: impl FnOnce() -> Result<T, CodecError>,
    ) -> Result<Option<T>, CodecError>;
}

impl DecodeParts for DecodeContext<'_> {
    fn decode_part<T>(
        &self,
        part: Part<'_>,
        cause: Cause,
        given_up: &mut Vec<GivenUpPart>,
        read: impl FnOnce() -> Result<T, CodecError>,
    ) -> Result<Option<T>, CodecError> {
        match self.run_part(read)? {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                given_up.push(self.give_up_part(part, cause, error)?);
                Ok(None)
            }
        }
    }

    fn give_up_part(
        &self,
        part: Part<'_>,
        cause: Cause,
        error: CodecError,
    ) -> Result<GivenUpPart, CodecError> {
        if let Some(limit) = self.resource_refusal() {
            return Err(limit.into());
        }
        if let CodecError::Io(_)
        | CodecError::ResourceLimit(cadmpeg_core::decode::ResourceLimit {
            scope: cadmpeg_core::decode::LimitScope::Session,
            ..
        }) = error
        {
            return Err(error);
        }
        let cause = cause.of(&error);
        let id = part.id()?;
        let offset = part.offset();
        let retained_bytes = match part.bytes {
            PartBytes::Digest { byte_len, sha256 } => RetainedBytes::Digest { byte_len, sha256 },
            PartBytes::DigestOnly(bytes) => RetainedBytes::Digest {
                byte_len: u64_from_index(bytes.len()),
                sha256: Sha256Digest::digest(bytes),
            },
            PartBytes::Inline(bytes) => {
                self.retain_bytes(u64_from_index(bytes.len()), "given-up part source bytes")?;
                let mut data =
                    self.alloc_filled(bytes.len(), 0_u8, "given-up part source bytes")?;
                data.copy_from_slice(bytes);
                RetainedBytes::Inline { data: data.into() }
            }
        };
        let length = retained_bytes.byte_len();
        let owner = part
            .stream
            .clone()
            .map_or(SourceOwner::Root, SourceOwner::from);
        let retained = RetainedSourceRecord::from_bytes(owner, offset, retained_bytes)?
            .with_untyped(part.holds.iter().copied());
        let mut dropped: Vec<&str> = part.dropped.iter().map(Identity::as_str).collect();
        dropped.sort_unstable();
        dropped.dedup();
        let stream = part.stream.as_ref().map_or("", StreamName::as_str);
        let name = part
            .name
            .as_ref()
            .map(|name| format!(" {name:?}"))
            .unwrap_or_default();
        let consequence = part
            .consequence
            .as_ref()
            .map(|consequence| format!("; {consequence}"))
            .unwrap_or_default();
        let head = format!(
            "part {}{name} stream={stream:?} offset={} length={length} record={id}: {error}{consequence}",
            part.kind,
            offset,
        );
        let mut marked: Vec<String> = part
            .marked
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect();
        marked.sort_unstable();
        marked.dedup();
        let tail = Tail {
            dropped: dropped.into_iter().map(str::to_owned).collect(),
            marked: (!marked.is_empty()).then_some(marked),
            stated: Vec::new(),
            lost: part.lost.clone(),
        };
        let mut links = part.containing;
        links.sort();
        links.dedup();
        let loss = charge(cause, &head, Identity::from(id.clone()), tail.clone());
        self.retain_bytes(u64_from_index(loss.message.len()), "given-up part loss")?;
        let provenance = match part.stream.clone() {
            Some(stream) => SourceProvenance::in_stream(part.codec, stream, offset),
            None => SourceProvenance::root(part.codec, offset),
        }
        .with_tag(part.kind);
        let loss = loss.with_provenance(provenance);
        Ok(GivenUpPart {
            codec: part.codec,
            kind: part.kind,
            name: part.name,
            stream: part.stream,
            offset: part.offset,
            stub: NativeUnknownRecord { id, links },
            retained,
            loss,
            head,
            tail: Some(tail),
        })
    }
}

#[cfg(test)]
mod tests;
