// SPDX-License-Identifier: Apache-2.0
//! Reading CADIR (§3.3, Reading CADIR).
//!
//! A read is a decode whose parts are the root's members and each record of
//! an arena or of a native namespace. Each part is read on its own: a
//! spelling or a value with one reading is stated in its canonical form and
//! reported, a member the reader does not know is reported and left out, and
//! every other part that breaks its type is given up with an `unknowns`
//! stub, and stated in its stand-in where its type has one. The read refuses
//! only what §3.3 lists.

pub(crate) mod loss;
mod repair;
mod text;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use cadmpeg_core::decode::{
    ArenaClass, ContentScope, DecodeArena, DecodeContext, DecodePolicy, LimitScope, ResourceLimit,
    ResourceLimits,
};
use cadmpeg_core::read_session::{self, Repair, Repaired};
use cadmpeg_core::text::{CodecId, NonBlankString};
use cadmpeg_core::CodecError;
use serde::de::DeserializeOwned;
use serde_json::Value;

use self::loss::ReadLossCode;
use self::text::{Found, Member, Scanner, Span};
use super::{one_zero, CadIr, Design, Model, Process, Topology};
use crate::annotations::Removed;
use crate::bounds::MAX_DOCUMENT_DEPTH;
use crate::design::names::{NameEntry, NameTable};
use crate::design::refs::EntityRef;
use crate::design::state_chain::Cycles;
use crate::give_up::stand_in::{self, Stated};
use crate::native::{Native, NativeConvertError, NativeRecord};
use crate::report::loss::LossNote;
use crate::report::strictness::Strictness;
use crate::source_fidelity::SourceFidelity;
use crate::units::{CanonicalUnitsWire, Tolerances};
use crate::unknown::part::{gives_up, Cause, DecodeParts, GivenUpPart, Part};

/// The refusals one record's repairs may take before the record is given up.
// resource-cap: MAX_REPAIRS = 2
const MAX_REPAIRS: usize = 64;

/// The objects of a record tried as the home of one omitted collection.
// resource-cap: MAX_COLLECTION_SITES = 2
const MAX_COLLECTION_SITES: usize = 16;

/// The root's members.
const ROOT_MEMBERS: &[&str] = &[
    "ir_version",
    "fragment",
    "scope",
    "omitted",
    "source",
    "units",
    "tolerances",
    "up_axis",
    "geometry",
    "model",
    "design",
    "process",
    "native",
];

/// The caller's ceilings and strictness for one read. Build them with
/// `..ReadOptions::default()`: a release can add a field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadOptions {
    /// The ceilings of the read (§2.5).
    pub limits: ResourceLimits,
    /// The report entries on which the caller refuses the read.
    pub strictness: Strictness,
}

/// A document read from CADIR text, with its report. The caller takes the
/// document with [`CadirRead::with_sidecar`], which reconciles a decode
/// sidecar with the read, or with [`CadirRead::without_sidecar`] where no
/// sidecar matches the text.
#[derive(Debug, Clone, PartialEq)]
pub struct CadirRead {
    /// The document.
    document: CadIr,
    /// What the read repaired, left out, and gave up.
    report: Vec<LossNote>,
    /// The text of each part the read gave up, retained `untyped` under the
    /// id of its `unknowns` stub (§3.3).
    fidelity: SourceFidelity,
    /// Each record the read gave up, and each record it dropped with one.
    removed: Removed,
}

impl CadirRead {
    /// The document, the read's report, and the source fidelity of the read:
    /// the text of each part the read gave up, retained `untyped` under the
    /// id of its `unknowns` stub (§3.3).
    #[must_use]
    pub fn without_sidecar(self) -> (CadIr, Vec<LossNote>, SourceFidelity) {
        (self.document, self.report, self.fidelity)
    }

    /// The document, the read's report, and `sidecar`, the source fidelity
    /// of a decode sidecar that matches the text read, reconciled with the
    /// read (§3.3): without the annotations of each record the read gave up
    /// and of each record it dropped with one, and with the retained text of
    /// each part the read gave up under the id of its stub, where `sidecar`
    /// retains no text under that id.
    ///
    /// # Errors
    ///
    /// A retained text the sidecar refuses.
    pub fn with_sidecar(
        self,
        mut sidecar: SourceFidelity,
    ) -> Result<(CadIr, Vec<LossNote>, SourceFidelity), NativeConvertError> {
        let Self {
            document,
            report,
            mut fidelity,
            removed,
        } = self;
        if !sidecar.annotations.is_empty() {
            sidecar.annotations.remove(&removed.after(&document));
        }
        sidecar.cadir_stubs.append(&mut fidelity.cadir_stubs);
        sidecar.cadir_dropped.append(&mut fidelity.cadir_dropped);
        sidecar.cadir_parts.append(&mut fidelity.cadir_parts);
        let (_, retained) = fidelity.into_parts();
        for (id, record) in retained {
            if sidecar.retained_record(id.as_str()).is_none() {
                sidecar.insert_retained_record(id, record)?;
            }
        }
        Ok((document, report, sidecar))
    }
}

/// Why a read states no document.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReadFailure {
    /// The input holds no JSON object.
    #[error("the input holds no JSON object: {0}")]
    Malformed(String),
    /// `ir_version` is not `"11"` (§3.6).
    #[error("{0}")]
    Version(String),
    /// `units` is not the canonical record (§2).
    #[error("units is not the canonical units record: {0}")]
    Units(String),
    /// A session ceiling of the read's limits ran out.
    #[error("{}", CodecError::ResourceLimit(*.0))]
    ResourceLimit(ResourceLimit),
    /// The input cannot be read.
    #[error("the input cannot be read: {0}")]
    Io(#[from] std::io::Error),
    /// The completed report holds an entry the caller's strictness refuses.
    #[error("the read report entry {entry} is refused by the caller's strictness")]
    StrictRejected {
        /// The completed report.
        report: Vec<LossNote>,
        /// The index of the first entry the strictness refuses.
        entry: usize,
        /// The depth delivered by the read.
        depth: cadmpeg_core::decode::DecodeDepth,
    },
}

impl CadIr {
    /// Reads a document from its CADIR text (§3.3, Reading CADIR).
    ///
    /// # Errors
    ///
    /// Returns a [`ReadFailure`] for another `ir_version`, another `units`
    /// record, input that holds no JSON object, a session ceiling of
    /// `options.limits`, or a report entry `options.strictness` refuses.
    pub fn read(bytes: &[u8], options: &ReadOptions) -> Result<CadirRead, ReadFailure> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy {
            limits: options.limits,
        };
        let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy)
            .map_err(|error| session_failure(&error))?;
        let mut reader = Reader {
            bytes,
            ctx: &ctx,
            limits: options.limits,
            report: Vec::new(),
            parts: Vec::new(),
            part_entries: BTreeMap::new(),
            lost: Vec::new(),
            stood_in: BTreeSet::new(),
            removed: Removed::default(),
            read_dropped: BTreeSet::new(),
            stop: None,
            refusal: None,
        };
        let (document, fidelity) = crate::ids::sharing_read_text(|| reader.document())?;
        let Reader {
            report, removed, ..
        } = reader;
        match options.strictness.first_refused(&report, false) {
            Some(entry) => Err(ReadFailure::StrictRejected {
                report,
                entry,
                depth: document.scope().depth(),
            }),
            None => Ok(CadirRead {
                document,
                report,
                fidelity,
                removed,
            }),
        }
    }
}

/// The loss a given-up part charges, with the index in the reader's parts
/// of the part where the read keeps one.
struct GivenUp {
    loss: LossNote,
    part: Option<usize>,
}

/// A record of an arena that the read gave up.
struct Lost {
    /// Its id, where it states one that reads.
    id: Option<String>,
    /// The path of its arena.
    path: String,
    /// The text of each copy of it.
    spans: Vec<Span>,
    /// The report entry that names it.
    entry: usize,
}

fn session_failure(error: &CodecError) -> ReadFailure {
    match error {
        CodecError::ResourceLimit(limit) => {
            ReadFailure::ResourceLimit((*limit).with_scope(LimitScope::Session))
        }
        other => ReadFailure::Malformed(other.to_string()),
    }
}

/// One read in progress.
struct Reader<'r, 'a> {
    bytes: &'r [u8],
    ctx: &'r DecodeContext<'a>,
    limits: ResourceLimits,
    report: Vec<LossNote>,
    parts: Vec<GivenUpPart>,
    /// The index in `parts` of the part each report entry names, by the
    /// entry's index.
    part_entries: BTreeMap<usize, usize>,
    /// Each record the read gave up.
    lost: Vec<Lost>,
    /// Each given-up record the read states in its stand-in, by the path of
    /// its arena and its id.
    stood_in: BTreeSet<(String, String)>,
    /// Each record that `lost` names, and each record the release of one
    /// dropped.
    removed: Removed,
    read_dropped: BTreeSet<String>,
    stop: Option<text::Stop>,
    refusal: Option<ResourceLimit>,
}

/// The members of one object, by the name the reader reads each under.
struct Members {
    named: BTreeMap<&'static str, Span>,
    /// Whether the object closes before the text stops being JSON.
    closed: bool,
    /// Whether the object holds a member the reader does not know.
    ignored: bool,
    /// The names given up because the object states them twice with
    /// different values.
    repeated: Vec<String>,
}

impl Members {
    fn take(&mut self, name: &str) -> Option<Span> {
        self.named.remove(name)
    }

    /// The members of an object the reader gave up or never opened.
    fn unread() -> Self {
        Self {
            named: BTreeMap::new(),
            closed: false,
            ignored: false,
            repeated: Vec::new(),
        }
    }
}

/// What a part's reader reads: the part's text, or the value a repair made
/// of it.
#[derive(Clone, Copy)]
enum Source<'s> {
    Text(&'s str),
    Value(&'s Value),
}

/// The reader of one part's type, which keeps the last value it read.
type ReadPart<'r> = dyn FnMut(Source<'_>) -> Result<(), serde_json::Error> + 'r;

impl Reader<'_, '_> {
    fn note(&mut self, code: ReadLossCode, message: String) {
        self.report.push(code.note(message));
    }

    fn halted(&self) -> bool {
        self.refusal.is_some()
    }

    fn refuse(&mut self, limit: ResourceLimit) {
        self.refusal
            .get_or_insert(limit.with_scope(LimitScope::Session));
    }

    fn stopped(&mut self, stop: Option<text::Stop>) {
        if self.stop.is_none() {
            self.stop = stop;
        }
    }

    /// Gives up the text `span` frames as one part for `cause`, and returns
    /// the loss the part charges. The part retains the canonical JSON of the
    /// text where it holds one that keeps each of its values, and the text
    /// as stated otherwise.
    fn give_up_part(
        &mut self,
        span: Span,
        path: &str,
        classes: &[ArenaClass],
        cause: Cause,
        error: impl fmt::Display,
    ) -> Option<GivenUp> {
        let end = span.end.min(self.bytes.len());
        let start = span.start.min(end);
        let mut found = Vec::new();
        let canonical = (span.closed && span.depth <= MAX_DOCUMENT_DEPTH)
            .then(|| text::value(self.bytes, span, &mut found).ok())
            .flatten()
            .filter(|_| {
                found
                    .iter()
                    .all(|found| matches!(found, Found::Restated(_)))
            })
            .and_then(|value| crate::hash::finite_json::to_canonical_json_string(&value).ok());
        let text = canonical
            .as_ref()
            .map_or(&self.bytes[start..end], String::as_bytes);
        let part = Part::at(
            "cadir",
            "record",
            cadmpeg_core::decode::u64_from_index(start),
            text,
            classes.iter().copied(),
        )
        .named(path);
        match self
            .ctx
            .give_up_part(part, cause, CodecError::malformed(error))
        {
            Ok(given) => {
                let loss = given.loss();
                self.parts.push(given);
                Some(GivenUp {
                    loss,
                    part: Some(self.parts.len() - 1),
                })
            }
            Err(CodecError::ResourceLimit(limit)) => {
                self.refuse(limit);
                None
            }
            Err(other) => Some(GivenUp {
                loss: cause.note(format!("{path}: {other}")),
                part: None,
            }),
        }
    }

    /// Adds the loss of `given` to the report.
    fn charge(&mut self, given: GivenUp) {
        if let Some(part) = given.part {
            self.part_entries.insert(self.report.len(), part);
        }
        self.report.push(given.loss);
    }

    /// The value at `path`, keys joined by `.`, of the object that `span`
    /// frames, once for each copy of a key the object restates. The scan
    /// reads no other value, so a record given up for its depth or for its
    /// unclosed text still states its members.
    fn stated_at(&self, span: Span, path: &str) -> Vec<Span> {
        path.split('.').fold(vec![span], |holders, key| {
            let members = |holder: Span| {
                let mut scanner = Scanner::new(self.bytes, holder.start);
                if scanner.next_is(b'{') {
                    scanner.members().0
                } else {
                    Vec::new()
                }
            };
            holders
                .into_iter()
                .flat_map(members)
                .filter(|member| member.key == key && !member.key_invalid)
                .map(|member| member.value)
                .collect()
        })
    }

    /// What the record `span` frames states at `path`.
    fn stated(&self, span: Span, path: &str) -> Stated {
        let copies = self.stated_at(span, path);
        let Some(&first) = copies.first() else {
            return Stated::Absent;
        };
        if first.depth > MAX_DOCUMENT_DEPTH
            || !copies.iter().all(|copy| self.same_value(first, *copy))
        {
            return Stated::Unread;
        }
        let mut found = Vec::new();
        match text::value(self.bytes, first, &mut found) {
            Ok(value)
                if found
                    .iter()
                    .all(|found| matches!(found, Found::Restated(_))) =>
            {
                Stated::Value(value)
            }
            _ => Stated::Unread,
        }
    }

    /// Each id that the record `span` frames, of the arena at `path`, states.
    fn stated_ids(&self, path: &str, span: Span) -> BTreeSet<String> {
        self.stated_at(span, stand_in::id_path(path))
            .into_iter()
            .filter(|id| id.closed)
            .filter_map(|id| {
                let mut scanner = Scanner::new(self.bytes, id.start);
                match scanner.next_is(b'"').then(|| scanner.string()) {
                    Some(Ok((id, false))) => Some(id),
                    _ => None,
                }
            })
            .collect()
    }

    /// Records the record of the arena at `path` whose copies `spans` frame
    /// as given up, named by the last report entry since `from` that gives up
    /// a record.
    fn lost(&mut self, path: &str, spans: &[Span], from: usize) {
        let gives_up = |entry: &LossNote| {
            gives_up(&entry.code) || entry.code == ReadLossCode::RecordRepeated.kind()
        };
        let Some(entry) = (from..self.report.len())
            .rev()
            .find(|at| gives_up(&self.report[*at]))
        else {
            return;
        };
        let ids: BTreeSet<String> = spans
            .iter()
            .flat_map(|span| self.stated_ids(path, *span))
            .collect();
        let ids: Vec<Option<String>> = if ids.is_empty() {
            vec![None]
        } else {
            ids.into_iter().map(Some).collect()
        };
        self.lost.extend(ids.into_iter().map(|id| Lost {
            id,
            path: path.to_owned(),
            spans: spans.to_vec(),
            entry,
        }));
    }

    /// The stand-in of each record of the arena at `path` given up since
    /// `from` whose id no record the arena keeps has (`kept`), with the
    /// record's text: one that each copy of the id agrees on.
    fn stand_ins(
        &self,
        path: &str,
        from: usize,
        kept: &dyn Fn(&str) -> bool,
    ) -> Vec<(String, Value, Span)> {
        let mut copies: BTreeMap<&str, Vec<&Lost>> = BTreeMap::new();
        for lost in &self.lost[from..] {
            if let Some(id) = &lost.id {
                copies.entry(id).or_default().push(lost);
            }
        }
        let form = |span: Span| {
            span.closed
                .then(|| stand_in::stand_in(path, &mut |member| self.stated(span, member)))
                .flatten()
        };
        copies
            .into_iter()
            .filter_map(|(id, copies)| {
                let mut spans = copies.iter().flat_map(|lost| lost.spans.iter().copied());
                let first = spans.next()?;
                let stated = form(first)?;
                let agree = !kept(id) && spans.all(|span| form(span).as_ref() == Some(&stated));
                agree.then(|| (id.to_owned(), stated, first))
            })
            .collect()
    }

    /// The shells or bodies of `document` that a given-up face or region
    /// names by its parent pointer, or each of them where the pointer does
    /// not read.
    fn lost_parents(
        &self,
        document: &mut CadIr,
        lost: &Lost,
        cache: &mut BTreeMap<&'static str, std::rc::Rc<BTreeSet<String>>>,
    ) -> std::rc::Rc<BTreeSet<String>> {
        let member = match lost.path.as_str() {
            "geometry.faces" => "shell",
            "geometry.regions" => "body",
            _ => return std::rc::Rc::default(),
        };
        let mut parents = Vec::new();
        let mut all = false;
        for span in &lost.spans {
            match self.stated(*span, member) {
                Stated::Value(Value::String(parent)) => parents.push(parent),
                _ => all = true,
            }
        }
        let mut marked = std::rc::Rc::default();
        if all {
            marked = cache
                .entry(member)
                .or_insert_with(|| {
                    let ids: Vec<_> = if member == "shell" {
                        document
                            .geometry
                            .shells
                            .iter()
                            .map(|shell| shell.id.as_str().to_owned())
                            .collect()
                    } else {
                        document
                            .geometry
                            .bodies
                            .iter()
                            .map(|body| body.id.as_str().to_owned())
                            .collect()
                    };
                    let mut marked = BTreeSet::new();
                    crate::give_up::mark_parents(document, &ids, &mut marked);
                    std::rc::Rc::new(marked)
                })
                .clone();
        }
        if !parents.is_empty() {
            crate::give_up::mark_parents(document, &parents, std::rc::Rc::make_mut(&mut marked));
        }
        marked
    }

    /// Each text the copies of a given-up neutral record hold.
    fn names(&self, lost: &Lost) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        for span in &lost.spans {
            if lost.path.starts_with("native.") || !span.closed || span.depth > MAX_DOCUMENT_DEPTH {
                continue;
            }
            if let Ok(value) = text::value(self.bytes, *span, &mut Vec::new()) {
                crate::give_up::named(&value, &mut names);
            }
        }
        names
    }

    /// Drops each record of `document` that needs a record the read gave up
    /// and has no stand-in of, transitively, marks each that holds one by a
    /// parent pointer or as a member, and names both in the entry that names
    /// the given-up record (§3.3). An id another record still states needs no
    /// release.
    fn release_lost(&mut self, document: &mut CadIr) -> Result<(), ReadFailure> {
        let lost = std::mem::take(&mut self.lost);
        if lost.is_empty() {
            return Ok(());
        }
        let mut cache = BTreeMap::new();
        let parents: Vec<_> = lost
            .iter()
            .map(|lost| self.lost_parents(document, lost, &mut cache))
            .collect();
        let given_up: Vec<crate::give_up::GivenUp> = lost
            .iter()
            .filter_map(|lost| {
                Some(crate::give_up::GivenUp {
                    id: lost.id.clone()?,
                    named: self.names(lost),
                    state: lost.path.starts_with("design.evaluations"),
                })
            })
            .collect();
        let mut released = Vec::new();
        let outcome = crate::give_up::release_lost(
            self.ctx,
            document,
            &given_up,
            crate::give_up::References::default(),
            &mut released,
        );
        let stood_in: BTreeSet<String> = self.stood_in.iter().map(|(_, id)| id.clone()).collect();
        let mut gone: BTreeSet<String> = lost
            .iter()
            .filter_map(|lost| lost.id.clone())
            .filter(|id| !stood_in.contains(id))
            .collect();
        gone.extend(
            released
                .iter()
                .flat_map(|(_, release)| release.dropped.iter().cloned()),
        );
        let states = || released.iter().flat_map(|(_, release)| &release.states);
        self.read_dropped.extend(gone.iter().cloned());
        self.read_dropped
            .extend(states().flat_map(|(_, delta)| delta.dropped.iter().cloned()));
        self.removed = Removed::of_records(
            gone.iter().cloned(),
            states().flat_map(|((_, state), delta)| {
                delta
                    .dropped
                    .iter()
                    .map(|record| (state.clone(), record.clone()))
            }),
        )
        .and_stood_in(stood_in);
        match outcome {
            Ok(()) => {}
            Err(error @ CodecError::ResourceLimit(_)) => return Err(session_failure(&error)),
            Err(other) => {
                let ids: Vec<&str> = given_up.iter().map(|record| record.id.as_str()).collect();
                self.report.push(Cause::Unreadable.note(format!(
                    "the records that need the given-up records [{}] are not released: {other}",
                    ids.join(", ")
                )));
                return Ok(());
            }
        }
        let mut released = released.into_iter();
        for (lost, parents) in lost.into_iter().zip(parents) {
            let mut release = match &lost.id {
                Some(_) => released.next().map(|(_, release)| release),
                None => None,
            }
            .unwrap_or_default();
            release.marked.extend(
                parents
                    .iter()
                    .filter(|parent| !gone.contains(*parent))
                    .cloned(),
            );
            let id = lost.id.unwrap_or_default();
            if self.stood_in.contains(&(lost.path, id.clone())) && !gone.contains(&id) {
                release.marked.insert(id.clone());
            }
            if release.dropped.is_empty() && release.marked.is_empty() && release.states.is_empty()
            {
                continue;
            }
            match self.part_entries.get(&lost.entry) {
                Some(&part) => {
                    let given = &mut self.parts[part];
                    given
                        .name_released(
                            self.ctx,
                            release.dropped.iter().cloned(),
                            release.marked.iter().cloned(),
                            release.stated(),
                        )
                        .map_err(|error| session_failure(&error))?;
                    self.report[lost.entry] = given.loss();
                }
                None => {
                    let message = &mut self.report[lost.entry].message;
                    message.push_str("; ");
                    message.push_str(&release.tail(&id));
                }
            }
        }
        Ok(())
    }

    /// Gives up `span` for `cause` and charges its loss.
    fn give_up(
        &mut self,
        span: Span,
        path: &str,
        classes: &[ArenaClass],
        cause: Cause,
        error: impl fmt::Display,
    ) {
        if let Some(given) = self.give_up_part(span, path, classes, cause, error) {
            self.charge(given);
        }
    }

    /// Runs `read` in a repair session under the ceilings of the read, and
    /// tells whether it refused an expression past the bound of §2.5.
    fn attempt<T>(
        &self,
        read: impl FnOnce() -> Result<T, serde_json::Error>,
    ) -> (
        Result<T, serde_json::Error>,
        Vec<Repaired>,
        Option<ResourceLimit>,
        bool,
    ) {
        crate::bounds::take_expression_refused();
        let ((result, repairs), ceiling) =
            crate::design::read::with_limits(&self.limits, || read_session::run(read));
        let past = result.is_err() && crate::bounds::take_expression_refused();
        (result, repairs, ceiling, past)
    }

    fn repaired(&mut self, path: &str, repairs: Vec<Repaired>) {
        for repaired in repairs {
            let code = match repaired.repair {
                Repair::Spelling => ReadLossCode::SpellingNormalized,
                Repair::Value => ReadLossCode::ValueNormalized,
            };
            self.note(code, format!("{path}: {}", repaired.what));
        }
    }

    /// Reads one part as a value of `T`, or gives it up.
    fn value<T: DeserializeOwned>(
        &mut self,
        span: Span,
        path: &str,
        enclosing: usize,
        classes: &[ArenaClass],
    ) -> Option<T> {
        let mut read = None;
        let kept = self.read_part(span, path, enclosing, classes, &mut |source| {
            read = Some(match source {
                Source::Text(text) => one_zero::from_str::<T>(text)?,
                Source::Value(value) => one_zero::from_value::<T>(value)?,
            });
            Ok(())
        });
        read.filter(|_| kept)
    }

    /// Reads one part with `read`, or gives it up. Returns whether the part
    /// is kept: `read` then holds the last value it read.
    fn read_part(
        &mut self,
        span: Span,
        path: &str,
        enclosing: usize,
        classes: &[ArenaClass],
        read: &mut ReadPart<'_>,
    ) -> bool {
        if self.halted() {
            return false;
        }
        if !span.closed {
            self.give_up(
                span,
                path,
                classes,
                Cause::Unreadable,
                "the text stops being JSON inside it",
            );
            return false;
        }
        let depth = enclosing + span.depth;
        if depth > MAX_DOCUMENT_DEPTH {
            self.give_up(
                span,
                path,
                classes,
                Cause::Undecoded,
                format_args!("it nests to depth {depth}, past the bound of {MAX_DOCUMENT_DEPTH}"),
            );
            return false;
        }
        if let Ok(text) = std::str::from_utf8(&self.bytes[span.start..span.end]) {
            let (outcome, repairs, ceiling, _) = self.attempt(|| read(Source::Text(text)));
            if let Some(limit) = ceiling {
                self.give_up(
                    span,
                    path,
                    classes,
                    Cause::Undecoded,
                    CodecError::ResourceLimit(limit),
                );
                return false;
            }
            if outcome.is_ok() {
                self.repaired(path, repairs);
                return true;
            }
        }
        self.repair(span, path, classes, read)
    }

    /// Reads one part through its value, repairing each refusal that has one
    /// reading, or gives it up.
    fn repair(
        &mut self,
        span: Span,
        path: &str,
        classes: &[ArenaClass],
        read: &mut ReadPart<'_>,
    ) -> bool {
        let mut found = Vec::new();
        let mut value = match text::value(self.bytes, span, &mut found) {
            Ok(value) => value,
            Err(error) => {
                self.give_up(span, path, classes, Cause::Unreadable, error);
                return false;
            }
        };
        let mut notes = Vec::new();
        let mut repeated = false;
        let mut copies = Vec::new();
        for found in found {
            notes.push(match found {
                Found::Replaced(at) => ReadLossCode::ValueNormalized.note(format!(
                    "{path}: the string at offset {at} holds an invalid UTF-8 sequence, replaced by U+FFFD"
                )),
                Found::Restated(key) => ReadLossCode::SpellingNormalized.note(format!(
                    "{path}: key `{key}` is stated more than once with one value"
                )),
                Found::Conflicting { key, copies: extents } => {
                    repeated = true;
                    let positions: Vec<usize> = extents.iter().map(|(start, _)| *start).collect();
                    copies.extend(extents.into_iter().map(|extent| (key.clone(), extent)));
                    ReadLossCode::RecordRepeated.note(format!(
                        "{path}: key `{key}` is stated at offsets {positions:?} with different values; no copy is kept"
                    ))
                }
            });
        }
        for _ in 0..MAX_REPAIRS {
            let (outcome, repairs, ceiling, past) = self.attempt(|| read(Source::Value(&value)));
            let error = match outcome {
                Ok(()) => {
                    self.report.append(&mut notes);
                    self.repaired(path, repairs);
                    for (key, (start, end)) in &copies {
                        let copy = Span {
                            start: *start,
                            end: *end,
                            closed: true,
                            depth: 0,
                        };
                        // discarded-value: `record.repeated` charges the key.
                        let _ = self.give_up_part(
                            copy,
                            &format!("{path}.{key}"),
                            classes,
                            Cause::Unreadable,
                            "a restated key",
                        );
                    }
                    return true;
                }
                Err(error) => error,
            };
            if let Some(limit) = ceiling {
                self.report.append(&mut notes);
                self.give_up(
                    span,
                    path,
                    classes,
                    Cause::Undecoded,
                    CodecError::ResourceLimit(limit),
                );
                return false;
            }
            let message = error.to_string();
            let mut undecoded = past;
            let repaired = match repair::refusal(&message) {
                Some(repair::Refusal::UnknownField { name, expected }) => {
                    match repair::member(&mut value, &name, &expected) {
                        Some(repair::MemberRepair::Renamed { from, to }) => {
                            notes.push(
                                ReadLossCode::SpellingNormalized
                                    .note(format!("{path}: member `{from}` is read as `{to}`")),
                            );
                            true
                        }
                        Some(repair::MemberRepair::Restated {
                            from,
                            to,
                            one_value: true,
                        }) => {
                            notes.push(ReadLossCode::SpellingNormalized.note(format!(
                                "{path}: member `{from}` restates `{to}` with one value"
                            )));
                            true
                        }
                        Some(repair::MemberRepair::Restated {
                            from,
                            to,
                            one_value: false,
                        }) => {
                            repeated = true;
                            notes.push(ReadLossCode::RecordRepeated.note(format!(
                                "{path}: members `{from}` and `{to}` state one member with different values; no copy is kept"
                            )));
                            true
                        }
                        None => {
                            undecoded = true;
                            false
                        }
                    }
                }
                Some(repair::Refusal::UnknownVariant { name, expected }) => {
                    match repair::case_variant(&name, &expected) {
                        Some(to) if repair::variant(&mut value, &name, to) => {
                            notes.push(
                                ReadLossCode::SpellingNormalized
                                    .note(format!("{path}: variant `{name}` is read as `{to}`")),
                            );
                            true
                        }
                        _ => {
                            undecoded = true;
                            false
                        }
                    }
                }
                Some(repair::Refusal::MissingField(name))
                    if !repeated && self.collection(&mut value, &name, read) =>
                {
                    notes.push(ReadLossCode::SpellingNormalized.note(format!(
                        "{path}: the omitted collection `{name}` is read as empty"
                    )));
                    true
                }
                _ => false,
            };
            if !repaired {
                self.report.append(&mut notes);
                let cause = if undecoded {
                    Cause::Undecoded
                } else {
                    Cause::Unreadable
                };
                let given = self.give_up_part(span, path, classes, cause, &message);
                if let Some(given) = given {
                    if repeated || message.contains("stated twice with different values") {
                        self.note(
                            ReadLossCode::RecordRepeated,
                            format!("{path}: {message}; the record is given up"),
                        );
                    } else {
                        self.charge(given);
                    }
                }
                return false;
            }
        }
        self.report.append(&mut notes);
        self.give_up(
            span,
            path,
            classes,
            Cause::Undecoded,
            "its refusals take more repairs than the reader makes",
        );
        false
    }

    /// States the omitted collection `name` as empty in the object of
    /// `value` that the record's type then reads past it.
    fn collection(&self, value: &mut Value, name: &str, read: &mut ReadPart<'_>) -> bool {
        let missing = format!("missing field `{name}`");
        for site in repair::collection_sites(value, name, MAX_COLLECTION_SITES) {
            for filler in [
                Value::Array(Vec::new()),
                Value::Object(serde_json::Map::new()),
            ] {
                repair::insert(value, &site, name, filler);
                let (outcome, _, _, _) = self.attempt(|| read(Source::Value(value)));
                let message = outcome.err().map(|error| error.to_string());
                let progressed = message.as_deref().is_none_or(|message| {
                    let misplaced = matches!(
                        repair::refusal(message),
                        Some(repair::Refusal::UnknownField { name: unknown, .. }) if unknown == name
                    );
                    !(message.contains(&missing)
                        || message.contains("invalid type")
                        || message.contains("invalid length")
                        || misplaced)
                });
                if progressed {
                    return true;
                }
            }
            repair::remove(value, &site, name);
        }
        false
    }
}

impl<'r, 'a> Reader<'r, 'a> {
    fn document(&mut self) -> Result<(CadIr, SourceFidelity), ReadFailure> {
        let mut scanner = Scanner::new(self.bytes, 0);
        if !scanner.next_is(b'{') {
            return Err(ReadFailure::Malformed(format!(
                "the text at offset {} opens no object",
                scanner.at()
            )));
        }
        let (members, stop) = scanner.members();
        let root_closed = stop.is_none();
        self.stopped(stop);
        if root_closed {
            scanner.whitespace();
            let tail = scanner.at();
            if tail < self.bytes.len() {
                self.stopped(Some(text::Stop {
                    at: tail,
                    expected: "the end of the input after the root object",
                }));
            }
        }
        let mut root = self.members("the root", members, ROOT_MEMBERS, root_closed);
        let version = root
            .take("ir_version")
            .and_then(|span| self.plain::<Value>(span));
        super::check_ir_version::<serde_json::Error>(version.as_ref())
            .map_err(|error| ReadFailure::Version(error.to_string()))?;
        let units = root
            .take("units")
            .ok_or_else(|| ReadFailure::Units("units is missing".to_owned()))?;
        let units_text = std::str::from_utf8(&self.bytes[units.start..units.end])
            .map_err(|error| ReadFailure::Units(error.to_string()))?;
        if !units.closed {
            return Err(ReadFailure::Units(
                "the text stops being JSON inside it".to_owned(),
            ));
        }
        one_zero::from_str::<CanonicalUnitsWire>(units_text)
            .map_err(|error| ReadFailure::Units(error.to_string()))?;

        let fragment = self.required(&mut root, "fragment", false);
        let scope = self.required(&mut root, "scope", ContentScope::full());
        let omitted = self
            .optional::<cadmpeg_core::decode::Omissions>(&mut root, "omitted")
            .unwrap_or_default();
        let tolerances = self.required(&mut root, "tolerances", Tolerances::default());
        let up_axis = self.optional::<crate::up_axis::UpAxis>(&mut root, "up_axis");
        let source = self.optional::<super::SourceMeta>(&mut root, "source");
        let geometry = {
            let mut home = self.home(&mut root, "geometry", Topology::READ_FIELDS);
            Topology::read_from(&mut home)
        };
        let model = {
            let mut home = self.home(&mut root, "model", Model::READ_FIELDS);
            Model::read_from(&mut home)
        };
        let design = {
            let mut home = self.home(&mut root, "design", Design::READ_FIELDS);
            Design::read_from(&mut home)
        };
        let process = {
            let mut home = self.home(&mut root, "process", Process::READ_FIELDS);
            Process::read_from(&mut home)
        };
        let native = self.native(&mut root);
        if let Some(limit) = self.refusal {
            return Err(ReadFailure::ResourceLimit(limit));
        }
        if let Some(stop) = self.stop.clone().filter(|stop| stop.at < self.bytes.len()) {
            let span = Span {
                start: stop.at,
                end: self.bytes.len(),
                closed: false,
                depth: 0,
            };
            self.give_up(
                span,
                "the text after the last record read",
                &[],
                Cause::Unreadable,
                &stop,
            );
        }
        let mut document = CadIr {
            fragment,
            scope,
            omitted,
            source,
            tolerances,
            up_axis,
            geometry,
            model,
            design,
            process,
            native,
        };
        self.release_lost(&mut document)?;
        let (_, ceiling) = crate::design::read::with_limits(&self.limits, || {
            super::admit_state_chains(&document.design, &document.process, Cycles::End)
        });
        if let Some(limit) = ceiling {
            return Err(ReadFailure::ResourceLimit(
                limit.with_scope(LimitScope::Session),
            ));
        }
        let mut fidelity =
            SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(self.bytes));
        for part in std::mem::take(&mut self.parts) {
            fidelity.cadir_parts.insert(part.loss().message);
            if let Err(error) = part.commit(self.ctx, &mut document, &mut fidelity) {
                match error {
                    CodecError::ResourceLimit(limit) => {
                        return Err(ReadFailure::ResourceLimit(
                            limit.with_scope(LimitScope::Session),
                        ));
                    }
                    other => self.report.push(
                        Cause::Unreadable.note(format!("a given-up part keeps no stub: {other}")),
                    ),
                }
            }
        }
        fidelity.cadir_dropped = std::mem::take(&mut self.read_dropped);
        fidelity.cadir_stubs = fidelity
            .retained_records()
            .keys()
            .map(|id| id.as_str().to_owned())
            .collect();
        Ok((document, fidelity))
    }

    /// Reads a part with no repairs, for a member whose refusal refuses the
    /// read.
    fn plain<T: DeserializeOwned>(&self, span: Span) -> Option<T> {
        if !span.closed {
            return None;
        }
        let text = std::str::from_utf8(&self.bytes[span.start..span.end]).ok()?;
        one_zero::from_str(text).ok()
    }

    /// Reads a required root member, or states `default` where it is
    /// missing or given up.
    fn required<T: DeserializeOwned>(&mut self, root: &mut Members, name: &str, default: T) -> T {
        if let Some(span) = root.take(name) {
            if let Some(value) = self.value(span, name, 1, &[]) {
                return value;
            }
        } else if !root.repeated.iter().any(|repeated| repeated == name) {
            self.report.push(Cause::Unreadable.note(format!(
                "the root: the required member `{name}` is missing; its default is stated"
            )));
        }
        default
    }

    /// Reads an optional root member.
    fn optional<T: DeserializeOwned>(&mut self, root: &mut Members, name: &str) -> Option<T> {
        let span = root.take(name)?;
        if span.closed && &self.bytes[span.start..span.end] == b"null" {
            self.note(
                ReadLossCode::SpellingNormalized,
                format!("the root: `{name}` states null for an omitted value"),
            );
            return None;
        }
        self.value(span, name, 1, &[])
    }

    /// Resolves the members of an object to the names of its type: a key that
    /// differs from exactly one name only in letter case is read as that
    /// name; a name stated more than once, in any letter case, is read once
    /// where every copy holds one value and given up otherwise; any other key
    /// is not stated. `closed` states whether the object closes.
    fn members(
        &mut self,
        path: &str,
        members: Vec<Member>,
        known: &[&'static str],
        closed: bool,
    ) -> Members {
        let mut ignored = false;
        let mut read = Vec::with_capacity(members.len());
        for mut member in members {
            if !member.key_invalid && !known.contains(&member.key.as_str()) {
                let mut folded = known
                    .iter()
                    .filter(|name| name.eq_ignore_ascii_case(&member.key));
                if let (Some(name), None) = (folded.next(), folded.next()) {
                    self.note(
                        ReadLossCode::SpellingNormalized,
                        format!("{path}: member `{}` is read as `{name}`", member.key),
                    );
                    (*name).clone_into(&mut member.key);
                } else {
                    ignored = true;
                    self.note(
                        ReadLossCode::MemberIgnored,
                        format!(
                            "{path}: member `{}` is no member of {path} and is not stated{}",
                            member.key,
                            if path == "model" {
                                super::legacy::omitted_arena_hint(&member.key)
                            } else {
                                String::new()
                            }
                        ),
                    );
                    continue;
                }
            }
            read.push(member);
        }
        let (distinct, repeated) = self.distinct(path, read);
        let named = distinct
            .into_iter()
            .filter_map(|(key, span)| {
                known
                    .iter()
                    .find(|name| **name == key)
                    .map(|name| (*name, span))
            })
            .collect();
        Members {
            named,
            closed,
            ignored,
            repeated,
        }
    }

    /// Charges the omitted member `name` of `holder`: read as empty where the
    /// object closes and holds no member the reader does not know, and given
    /// up otherwise (§3.3). A name given up as repeated, or one past the
    /// point where the text stops being JSON, charges nothing more.
    fn omitted(&mut self, holder: &Members, path: &str, name: &str) {
        if holder.repeated.iter().any(|repeated| repeated == name) || !holder.closed {
            return;
        }
        if holder.ignored {
            self.report.push(Cause::Unreadable.note(format!(
                "{path}: the omitted collection `{name}` has no one reading: {path} holds a \
                 member the reader does not know"
            )));
        } else {
            self.note(
                ReadLossCode::SpellingNormalized,
                format!("{path}: the omitted collection `{name}` is read as empty"),
            );
        }
    }

    /// The members of an object, each key once: a restated key is read once
    /// where every copy holds one value, and given up otherwise. A key that
    /// holds an invalid UTF-8 sequence is given up.
    fn distinct(&mut self, path: &str, members: Vec<Member>) -> (Vec<(String, Span)>, Vec<String>) {
        let mut copies: BTreeMap<String, Vec<(usize, Span)>> = BTreeMap::new();
        let mut order = Vec::new();
        for member in members {
            if member.key_invalid {
                self.give_up(
                    member.value,
                    &format!("{path}.{}", member.key),
                    &[],
                    Cause::Unreadable,
                    format_args!(
                        "the key at offset {} holds an invalid UTF-8 sequence",
                        member.at
                    ),
                );
                continue;
            }
            let entry = copies.entry(member.key.clone()).or_default();
            if entry.is_empty() {
                order.push(member.key);
            }
            entry.push((member.at, member.value));
        }
        let mut distinct = Vec::with_capacity(order.len());
        let mut repeated = Vec::new();
        for key in order {
            let copies = copies.remove(&key).unwrap_or_default();
            let Some(&(_, first)) = copies.first() else {
                continue;
            };
            if copies.len() > 1 {
                let holds_one = copies.iter().all(|(_, span)| self.same_value(first, *span));
                let positions: Vec<usize> = copies.iter().map(|(at, _)| *at).collect();
                if !holds_one {
                    for (_, span) in &copies {
                        // discarded-value: `record.repeated` charges the key.
                        let _ = self.give_up_part(
                            *span,
                            &format!("{path}.{key}"),
                            &[],
                            Cause::Unreadable,
                            "a restated key",
                        );
                    }
                    self.note(
                        ReadLossCode::RecordRepeated,
                        format!(
                            "{path}: key `{key}` is stated at offsets {positions:?} with different values; no copy is kept"
                        ),
                    );
                    repeated.push(key);
                    continue;
                }
                self.note(
                    ReadLossCode::SpellingNormalized,
                    format!(
                        "{path}: key `{key}` is stated at offsets {positions:?} with one value"
                    ),
                );
            }
            distinct.push((key, first));
        }
        (distinct, repeated)
    }

    /// Whether two parts hold one value.
    fn same_value(&self, left: Span, right: Span) -> bool {
        if !(left.closed && right.closed) {
            return false;
        }
        if self.bytes[left.start..left.end] == self.bytes[right.start..right.end] {
            return true;
        }
        let value = |span| text::value(self.bytes, span, &mut Vec::new()).ok();
        left.depth <= MAX_DOCUMENT_DEPTH
            && right.depth <= MAX_DOCUMENT_DEPTH
            && value(left).is_some_and(|left| value(right).is_some_and(|right| left == right))
    }

    /// Opens a home of the root.
    fn home<'h>(
        &'h mut self,
        root: &mut Members,
        name: &'static str,
        known: &[&'static str],
    ) -> Home<'h, 'r, 'a> {
        let class = match name {
            "design" => ArenaClass::Design,
            "process" => ArenaClass::Process,
            _ => ArenaClass::Model,
        };
        let members = match root.take(name) {
            None => {
                self.omitted(root, "the root", name);
                Members::unread()
            }
            Some(span) => match self.object(span, name, &[class]) {
                Some((members, closed)) => self.members(name, members, known, closed),
                None => Members::unread(),
            },
        };
        Home {
            reader: self,
            path: name,
            class,
            members,
            spans: BTreeMap::new(),
        }
    }

    /// Frames the members of the object `span` holds, with whether it
    /// closes, or gives up a part that holds no object.
    fn object(
        &mut self,
        span: Span,
        path: &str,
        classes: &[ArenaClass],
    ) -> Option<(Vec<Member>, bool)> {
        let mut scanner = Scanner::new(self.bytes, span.start);
        if !scanner.next_is(b'{') {
            self.give_up(span, path, classes, Cause::Unreadable, "it holds no object");
            return None;
        }
        let (members, stop) = scanner.members();
        let closed = stop.is_none();
        self.stopped(stop);
        Some((members, closed))
    }

    /// Reads the records of one arena, sorted by id, with each id once, and
    /// the span of each.
    fn arena<T: DeserializeOwned, K: Ord + AsRef<str> + ?Sized>(
        &mut self,
        path: &str,
        span: Span,
        enclosing: usize,
        class: ArenaClass,
        id: fn(&T) -> &K,
    ) -> Vec<(T, Span)> {
        let mut scanner = Scanner::new(self.bytes, span.start);
        if !scanner.next_is(b'[') {
            self.give_up(span, path, &[class], Cause::Unreadable, "it holds no array");
            return Vec::new();
        }
        let (elements, stop) = scanner.elements();
        self.stopped(stop);
        let mut records = Vec::with_capacity(elements.len());
        let lost = self.lost.len();
        for (index, element) in elements.into_iter().enumerate() {
            if self.halted() {
                break;
            }
            let at = format!("{path}[{index}]");
            let from = self.report.len();
            let Some(record) = self.value::<T>(element, &at, enclosing + 1, &[class]) else {
                self.lost(path, &[element], from);
                continue;
            };
            if let Err(error) = self.ctx.charge_entities(1, "CADIR record") {
                if let CodecError::ResourceLimit(limit) = error {
                    self.refuse(limit);
                }
                break;
            }
            records.push((record, element));
        }
        if !records
            .windows(2)
            .all(|pair| id(&pair[0].0) <= id(&pair[1].0))
        {
            records.sort_by(|left, right| id(&left.0).cmp(id(&right.0)));
            self.note(
                ReadLossCode::SpellingNormalized,
                format!("{path}: the arena states its records out of id order"),
            );
        }
        let mut records = self.distinct_ids(path, records, class, id);
        let stand_ins = self.stand_ins(path, lost, &|stated| {
            records
                .binary_search_by(|(record, _)| id(record).as_ref().cmp(stated))
                .is_ok()
        });
        for (stated, value, span) in stand_ins {
            let Ok(record) = one_zero::from_value::<T>(&value) else {
                continue;
            };
            if let Err(error) = self.ctx.charge_entities(1, "CADIR record") {
                if let CodecError::ResourceLimit(limit) = error {
                    self.refuse(limit);
                }
                break;
            }
            records.push((record, span));
            self.stood_in.insert((path.to_owned(), stated));
        }
        records.sort_by(|left, right| id(&left.0).cmp(id(&right.0)));
        records
    }

    /// Keeps one record of each id where every copy holds one value, and
    /// gives up every copy of an id stated with different values.
    fn distinct_ids<T, K: Ord + AsRef<str> + ?Sized>(
        &mut self,
        path: &str,
        records: Vec<(T, Span)>,
        class: ArenaClass,
        id: fn(&T) -> &K,
    ) -> Vec<(T, Span)> {
        let stated: Vec<(&K, Span)> = records
            .iter()
            .map(|(record, span)| (id(record), *span))
            .collect();
        let kept = self.distinct_copies(path, &stated, class);
        records
            .into_iter()
            .zip(kept)
            .filter_map(|(record, kept)| kept.then_some(record))
            .collect()
    }

    /// Which of `records`, each an id and its span in id order, are kept:
    /// the one record of an id, the first copy of an id whose copies hold
    /// one value, and no copy of an id stated with different values.
    fn distinct_copies<K: Ord + AsRef<str> + ?Sized>(
        &mut self,
        path: &str,
        records: &[(&K, Span)],
        class: ArenaClass,
    ) -> Vec<bool> {
        let mut kept = Vec::with_capacity(records.len());
        for copies in records.chunk_by(|left, right| left.0 == right.0) {
            if copies.len() == 1 {
                kept.push(true);
                continue;
            }
            let first = copies[0].1;
            let record_id = copies[0].0.as_ref();
            let positions: Vec<usize> = copies.iter().map(|(_, span)| span.start).collect();
            if copies.iter().all(|(_, span)| self.same_value(first, *span)) {
                self.note(
                    ReadLossCode::SpellingNormalized,
                    format!(
                        "{path}: id {record_id} is stated at offsets {positions:?} with one value"
                    ),
                );
                kept.push(true);
                kept.extend(copies[1..].iter().map(|_| false));
                continue;
            }
            for (_, span) in copies {
                // discarded-value: `record.repeated` charges the id.
                let _ = self.give_up_part(
                    *span,
                    &format!("{path} {record_id}"),
                    &[class],
                    Cause::Unreadable,
                    "a restated id",
                );
            }
            self.note(
                ReadLossCode::RecordRepeated,
                format!(
                    "{path}: id {record_id} is stated at offsets {positions:?} with different values; no copy is kept"
                ),
            );
            let spans: Vec<Span> = copies.iter().map(|(_, span)| *span).collect();
            self.lost(path, &spans, self.report.len() - 1);
            kept.extend(copies.iter().map(|_| false));
        }
        kept
    }

    fn native(&mut self, root: &mut Members) -> Native {
        let mut native = Native::default();
        let Some(span) = root.take("native") else {
            self.omitted(root, "the root", "native");
            return native;
        };
        let Some((members, _)) = self.object(span, "native", &[ArenaClass::Model]) else {
            return native;
        };
        for (key, span) in self.distinct("native", members).0 {
            let path = format!("native.{key}");
            let Some(codec) = CodecId::new(key.clone()) else {
                self.give_up(
                    span,
                    &path,
                    &[ArenaClass::Model],
                    Cause::Unreadable,
                    format_args!("{key:?} is no codec id"),
                );
                continue;
            };
            let Some((arenas, _)) = self.object(span, &path, &[ArenaClass::Model]) else {
                continue;
            };
            for (name, span) in self.distinct(&path, arenas).0 {
                let arena_path = format!("{path}.{name}");
                let Some(name) = NonBlankString::new(name) else {
                    self.give_up(
                        span,
                        &arena_path,
                        &[ArenaClass::Model],
                        Cause::Unreadable,
                        "a blank arena name",
                    );
                    continue;
                };
                let records = self
                    .arena(&arena_path, span, 3, ArenaClass::Model, NativeRecord::id)
                    .into_iter()
                    .map(|(record, _)| record)
                    .collect();
                native
                    .namespace_any_mut(codec.clone())
                    .arenas_mut()
                    .insert(name, records);
            }
        }
        native
    }
}

/// One home of the root, read arena by arena.
pub(super) struct Home<'h, 'r, 'a> {
    reader: &'h mut Reader<'r, 'a>,
    path: &'static str,
    class: ArenaClass,
    members: Members,
    spans: BTreeMap<String, Span>,
}

impl Home<'_, '_, '_> {
    /// Reads the name table, whose entries are parts as a record is.
    pub(super) fn names(&mut self) -> NameTable {
        self.arena_spans("names", |entry: &(EntityRef, NameEntry)| &entry.0)
            .into_iter()
            .map(|(entry, _)| entry)
            .collect::<BTreeMap<_, _>>()
            .into()
    }

    /// Reads the arena `name`.
    pub(super) fn arena<T: DeserializeOwned>(&mut self, name: &str, id: fn(&T) -> &str) -> Vec<T> {
        self.arena_spans(name, id)
            .into_iter()
            .map(|(record, _)| record)
            .collect()
    }

    /// Reads the arena `name`, keeping each record's span for a later give-up.
    pub(super) fn arena_keeping_spans<T: DeserializeOwned>(
        &mut self,
        name: &str,
        id: fn(&T) -> &str,
    ) -> Vec<T> {
        let records = self.arena_spans(name, id);
        records
            .into_iter()
            .map(|(record, span)| {
                self.spans.insert(format!("{name}/{}", id(&record)), span);
                record
            })
            .collect()
    }

    fn arena_spans<T: DeserializeOwned, K: Ord + AsRef<str> + ?Sized>(
        &mut self,
        name: &str,
        id: fn(&T) -> &K,
    ) -> Vec<(T, Span)> {
        let Some(span) = self.members.take(name) else {
            self.reader.omitted(&self.members, self.path, name);
            return Vec::new();
        };
        let path = format!("{}.{name}", self.path);
        self.reader.arena(&path, span, 2, self.class, id)
    }

    /// Gives up the record `id` of arena `name` that its type admitted and
    /// the home then cannot hold.
    pub(super) fn give_up_record(&mut self, name: &str, id: &str, error: &str) {
        let arena = format!("{}.{name}", self.path);
        let path = format!("{arena} {id}");
        let span = self.spans.get(&format!("{name}/{id}")).copied();
        let from = self.reader.report.len();
        match span {
            Some(span) => {
                self.reader
                    .give_up(span, &path, &[self.class], Cause::Unreadable, error);
                self.reader.lost(&arena, &[span], from);
            }
            None => self
                .reader
                .report
                .push(Cause::Unreadable.note(format!("{path}: {error}"))),
        }
    }
}

#[cfg(test)]
mod tests;
