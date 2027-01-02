// SPDX-License-Identifier: Apache-2.0
//! Target resolution: what an `FCStd` write is allowed to be.
//!
//! The one gate on this codec's write law. [`Encoder::plan`] resolves here, and
//! [`super::write_seekable`] then carries out what a
//! [`Resolution`] settled without re-deciding any of it.
//!
//! [`Encoder::plan`]: cadmpeg_ir::codec::write::Encoder::plan

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth};
use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::kept_source::new_or_patched;
use cadmpeg_ir::codec::write::{
    edit_unverified,
    kept_source::KeptSource,
    target::{ResolvedWrite, WrittenRow},
    ArenaCoverage, Consumption, EncodeInput, ExportBody, ListedExportLoss, NativeDisposition,
    NativeDispositions, PatchConsumption, WritePath,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_lower::edits::{dropped_edits, dropped_records};

use super::parametric::edits::ParameterEdits;
use super::{recover, write, Omissions, WriteOutcome};
use crate::dialect::FcstdDialect;
use crate::framing::{self, ARCHIVE_FRAMING_ID};
use crate::native::{
    ArchiveSpan, ArchiveSpanRole, DocumentFacts, EntryEncoding, EntryFacts, StoredEntry,
};
use crate::persistence::Vocabulary;

/// What resolving a [`cadmpeg_ir::codec::write::target::TargetRequest`] against the source decided.
///
/// The retained-document path patches the retained `Document.xml` and
/// constructs no other; [`plan`] settles which inputs schema-4 construction
/// writes instead. The only
/// dialect this path can deliver is the one the retained document declares, and a request for another row is
/// written as that dialect (§3.4, Refusals). Only [`resolve`] and
/// [`retained_baseline`] build one: its fields are private, so a `Resolution`
/// in hand proves that the retained archive entries hold a `Document.xml` that
/// reads as the dialect it carries. [`write_seekable`] takes that proof instead
/// of raw options, which is why it needs no target gate of its own.
///
/// [`write_seekable`]: super::write_seekable
#[derive(Debug)]
pub(super) struct Resolution<'a> {
    ir: &'a CadIr,
    namespace: &'a cadmpeg_ir::native::NativeNamespace,
    document: DocumentFacts,
    schema_version: String,
    vocabulary: Vocabulary,
    target: DialectId,
    document_xml: String,
    entries: Vec<Retained>,
    omitted: Omissions,
    omitted_members: HashSet<String>,
}

impl<'a> Resolution<'a> {
    pub(super) const fn ir(&self) -> &'a CadIr {
        self.ir
    }

    pub(super) const fn namespace(&self) -> &'a cadmpeg_ir::native::NativeNamespace {
        self.namespace
    }

    pub(super) const fn document(&self) -> &DocumentFacts {
        &self.document
    }

    pub(super) fn schema_version(&self) -> &str {
        &self.schema_version
    }

    fn declared(&self) -> DialectId {
        FcstdDialect::from_schema_version(&self.schema_version).id()
    }

    pub(super) const fn vocabulary(&self) -> Vocabulary {
        self.vocabulary
    }

    pub(super) const fn target(&self) -> &DialectId {
        &self.target
    }

    pub(super) fn document_xml(&self) -> &str {
        &self.document_xml
    }

    pub(super) fn entries(&self) -> &[Retained] {
        &self.entries
    }

    pub(super) const fn omitted(&self) -> &Omissions {
        &self.omitted
    }

    pub(super) const fn omitted_members(&self) -> &HashSet<String> {
        &self.omitted_members
    }
}

const BASELINE_UNAVAILABLE: &str =
    "the retained FCStd archive entries hold no readable Document.xml, and schema-4 \
     construction needs a neutral model or design, so \
     the target cannot be written";
const PATCH_ONLY: &str =
    "a document with a retained FCStd archive entry is written by patching its Document.xml, \
     not by schema-4 construction, so it is written as the dialect the retained document \
     declares";

const PATCH_DECLINED: &str =
    "the document changed after its decode in records that a patch of the retained Document.xml \
     does not write";

/// Choose the retained graph, the design history, or neutral topology once.
///
/// An input that is its source file unedited is written as that file
/// ([`replay`]). An input without a retained document is constructed. Another
/// retained document is patched, except where a record that the patch does not
/// write is edited and the construction holds the complete document (§3.4,
/// Paths).
pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let ir = input.ir();
    let namespace = ir.native.own(token);
    let geometry_only =
        ir.scope() == DecodeDepth::Geometry.scope() && !ir.geometry.bodies.is_empty();
    let retained = namespace.is_some_and(|ns| {
        ns.arenas()
            .get("entries")
            .is_some_and(|entries| !entries.is_empty())
    });
    if geometry_only || !retained {
        if ir.scope() == DecodeDepth::Container.scope() {
            return Err(resolved.unavailable(BASELINE_UNAVAILABLE));
        }
        if *resolved.target_id() != FcstdDialect::Schema4.id() {
            return Err(resolved.unavailable(
                "FCStd construction writes schema 4. Other rows require a retained document.",
            ));
        }
        if namespace.is_some() && !states_model(ir) {
            return Err(resolved.unavailable(BASELINE_UNAVAILABLE));
        }
        return construct(ctx, input);
    }
    if let Some(body) = replay(ctx, token, input, resolved)? {
        return Ok(body);
    }
    let baseline = admit_unedited(ctx, &input)?;
    let mut patched = None;
    if baseline == Baseline::Edited(None) {
        if let Some(resolution) = retained_baseline(ctx, token, ir, resolved.target_id())? {
            if resolution.declared() == *resolved.target_id() {
                let patch = patch_edits(ctx, token, input, &resolution)?;
                if patch.holds_every_edit {
                    return Ok(patch.body);
                }
                patched = Some(patch.body);
            }
        }
    }
    let constructible = matches!(baseline, Baseline::Edited(_))
        && *resolved.target_id() == FcstdDialect::Schema4.id()
        && states_model(ir);
    let kept = || match patched {
        Some(body) => Ok(body),
        None => {
            let (resolution, written_row) = resolve(ctx, token, input.ir(), resolved)?;
            let mut body = if baseline == Baseline::Edited(None) {
                patch_edits(ctx, token, input, &resolution)?.body
            } else {
                finish(ctx, &resolution, baseline)?
            };
            body.written_row = written_row;
            Ok(body)
        }
    };
    if !constructible {
        return kept();
    }
    new_or_patched(
        PATCH_DECLINED.to_owned(),
        |consumption| {
            let mut body = construct_complete(ctx, input)?;
            body.write_path = WritePath::Synthesized { consumption };
            Ok(body)
        },
        kept,
    )
}

/// The source file, where the target is its dialect, nobody edited the
/// document, and the retained framing and the records that hold the members
/// give back a file with the digest of the source (§3.4, Paths item 1).
fn replay(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
) -> Result<Option<ExportBody>, CodecError> {
    let (Some(namespace), Some(fidelity)) = (input.ir().native.own(token), input.fidelity()) else {
        return Ok(None);
    };
    if !resolved.preserves_source() {
        return Ok(None);
    }
    let KeptSource::Unedited(framing) = input.kept_source(ctx, ARCHIVE_FRAMING_ID)? else {
        return Ok(None);
    };
    let (mut ledger, _) = super::read_arena::<ArchiveSpan>(ctx, namespace, "physical_ledger")?;
    ledger.sort_by_key(|span| span.span.start());
    let (entries, _) = read_entries(ctx, namespace)?;
    let given_up = fidelity
        .retained_records()
        .values()
        .filter(|record| record.stream().is_empty())
        .filter_map(|record| Some((record.offset(), record.data()?)))
        .collect::<HashMap<_, _>>();
    let members = ledger
        .iter()
        .filter_map(|span| {
            let ArchiveSpanRole::CompressedPayload(name) = &span.role else {
                return None;
            };
            Some((name.as_str(), *given_up.get(&span.span.start())?))
        })
        .chain(entries.iter().map(|entry| (entry.name(), entry.data())))
        .collect();
    let Some(archive) = framing::join(ctx, &ledger, framing, members)?
        .filter(|archive| Sha256Digest::digest(archive) == fidelity.decode_digest)
    else {
        return Ok(None);
    };
    let mut body = ExportBody::new(
        archive,
        super::census(input.ir()),
        WritePath::VerbatimReplay,
        ArenaCoverage::Complete,
        native_written(),
    );
    body.notes
        .push("preserved source container replayed verbatim".to_owned());
    Ok(Some(body))
}

fn native_written() -> NativeDispositions {
    let mut native = NativeDispositions::dropped("which the FCStd writer does not write");
    native.namespace("fcstd", NativeDisposition::Written);
    native
}

fn states_model(ir: &CadIr) -> bool {
    super::parametric::has_history(ir) || !ir.geometry.bodies.is_empty()
}

/// Constructs a schema 4 document from the design history. The parametric plan
/// writes a history that it holds completely. The design writer writes one with
/// a revolution, hole, pattern, fillet or chamfer beside the evaluated bodies.
/// Where another feature has no `FreeCAD` form, the document holds the geometry
/// stored behind it and the features that follow, or, where no stored state
/// allows that, the bodies and the product structure.
fn construct(ctx: &DecodeContext<'_>, input: EncodeInput<'_>) -> Result<ExportBody, CodecError> {
    let ir = input.ir();
    if !super::parametric::has_history(ir) {
        return super::synthesis::plan(ctx, input);
    }
    let reason = match super::parametric::plan(ctx, ir) {
        Err(CodecError::NotImplemented(reason)) => reason,
        planned => return planned,
    };
    if super::design::exceeds_parametric(ir) {
        return super::synthesis::plan_with_design(ctx, input, &reason);
    }
    if let Some((at, reason)) = super::parametric::refusal(ctx, ir) {
        if let Some(body) = super::parametric::plan_over_stored(ctx, ir, at, &reason)? {
            return Ok(body);
        }
    }
    super::synthesis::plan_without_history(ctx, input, &reason)
}

/// Constructs a schema 4 document from the complete design history, or from
/// each body of a document without a history.
fn construct_complete(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
) -> Result<ExportBody, CodecError> {
    if super::parametric::has_history(input.ir()) {
        super::parametric::plan(ctx, input.ir())
    } else {
        super::synthesis::plan_every_body(ctx, input)
    }
}

const CARRIED_NATIVE_ARENAS: &[&str] = &["entries", "extensions", "objects", "properties"];

/// The codec digest (§3.1, Rule B) under which a `Full` decode records
/// [`uncarried_digest`] and an `FCStd` write compares it.
pub(crate) const UNCARRIED_DIGEST: &str = "fcstd_uncarried_local_sha256";

pub(crate) fn uncarried_digest(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Sha256Digest, CodecError> {
    let digest = cadmpeg_ir::document_digest::document_local_sha256_without_carried(
        ctx,
        ir,
        ir.source.as_ref(),
        "fcstd",
        "",
        CARRIED_NATIVE_ARENAS,
    )?;
    Sha256Digest::try_from(digest).map_err(|_| {
        CodecError::Malformed("the FCStd uncarried digest is no SHA-256 digest".into())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Baseline {
    Unedited,
    Edited(Option<String>),
    Unrecorded,
}

fn admit_unedited(
    ctx: &DecodeContext<'_>,
    input: &EncodeInput<'_>,
) -> Result<Baseline, CodecError> {
    let expected = input
        .fidelity()
        .and_then(|fidelity| fidelity.codec_digests.get(UNCARRIED_DIGEST));
    if input.is_unedited()
        && (expected.is_some()
            || input
                .ir()
                .source
                .as_ref()
                .map(cadmpeg_ir::SourceMeta::format)
                == Some("fcstd")
                && input.ir().scope().depth() == DecodeDepth::Design)
    {
        return Ok(Baseline::Unedited);
    }
    let Some(expected) = expected else {
        return Ok(Baseline::Unrecorded);
    };
    let current = match uncarried_digest(ctx, input.ir()) {
        Ok(current) => current,
        Err(error) => {
            let reason = error.to_string();
            recover(error)?;
            return Ok(Baseline::Edited(Some(reason)));
        }
    };
    if let Some(limit) = ctx.resource_refusal() {
        return Err(CodecError::ResourceLimit(limit));
    }
    Ok(if current == *expected {
        Baseline::Unedited
    } else {
        Baseline::Edited(None)
    })
}

struct Patch {
    body: ExportBody,
    holds_every_edit: bool,
}

/// Patches the retained document with the parameter edits of `input`, and
/// charges `export:edit.dropped` for each other edit: naming the record where
/// it is of the design, and the document where it is not or the retained
/// document does not read (§3.4, Paths items 2 and 4).
fn patch_edits(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolution: &Resolution<'_>,
) -> Result<Patch, CodecError> {
    let mut archive = Vec::new();
    let edits = super::write_archive(
        ctx,
        &mut std::io::Cursor::new(&mut archive),
        resolution.document_xml(),
        resolution.entries(),
        &[],
    )
    .and_then(|()| ParameterEdits::read(ctx, token, input.ir(), &archive));
    let edits = match edits {
        Ok(edits) => edits,
        Err(error) => {
            recover(error)?;
            return Ok(Patch {
                body: finish(ctx, resolution, Baseline::Edited(None))?,
                holds_every_edit: false,
            });
        }
    };
    let mut bytes = Vec::new();
    let outcome = write(ctx, &mut bytes, resolution, Some(&edits))?;
    let mut elsewhere = input.ir().clone();
    elsewhere.design = edits.stored().design.clone();
    let expected = input
        .fidelity()
        .and_then(|fidelity| fidelity.codec_digests.get(UNCARRIED_DIGEST));
    let mut losses = Vec::new();
    if Some(&uncarried_digest(ctx, &elsewhere)?) != expected {
        // The native records of the two documents also differ in the layout
        // of the archive that states them, so they name no edit.
        let [stored, edited] = [edits.stored(), &elsewhere].map(|document| {
            let mut neutral = document.clone();
            neutral.native = cadmpeg_ir::native::Native::default();
            neutral
        });
        let named = dropped_records(
            "FCStd",
            "holds these records as the source file stores them",
            &stored,
            &edited,
        );
        // A native record edited beside the named ones is named by the
        // document alone, as is an edit that names no record.
        let mut native_only = edits.stored().clone();
        native_only.native = input.ir().native.clone();
        native_only.source.clone_from(&input.ir().source);
        if named.is_empty() || Some(&uncarried_digest(ctx, &native_only)?) != expected {
            losses.extend(document_edit_dropped(resolution));
        }
        losses.extend(named);
    }
    losses.extend(dropped_edits("FCStd", &edits.unwritten(&outcome.kept)?));
    let holds_every_edit = losses.is_empty() && outcome.kept.is_empty();
    Ok(Patch {
        body: patched_body(bytes, outcome, losses),
        holds_every_edit,
    })
}

fn document_edit_dropped(resolution: &Resolution<'_>) -> Option<LossNote> {
    ListedExportLoss::EditDropped(EntityKind::DesignFeature).note(
        "FCStd",
        "patches the retained Document.xml with the carried native records and the parameter \
         edits and holds the other records as the source stores them; the uncarried digest \
         names no record, so the entry names the document",
        [resolution.document().id.clone()],
    )
}

/// Write the resolved export. The sealed encoder stamps the target identity
/// and the fidelity resolution; this writer patches the retained document and
/// consumes no sidecar. A [`Baseline::Unrecorded`] document charges
/// `export:edit.unverified`, and a [`Baseline::Edited`] one charges
/// `export:edit.dropped` naming the document, because the digest does not
/// isolate the edited record, and the record the digest error names (§3.4,
/// Paths item 4).
fn finish(
    ctx: &DecodeContext<'_>,
    resolution: &Resolution<'_>,
    baseline: Baseline,
) -> Result<ExportBody, CodecError> {
    let mut bytes = Vec::new();
    let outcome = write(ctx, &mut bytes, resolution, None)?;
    let mut losses = Vec::new();
    match baseline {
        Baseline::Unedited => {}
        Baseline::Unrecorded => losses.push(edit_unverified(format!(
            "the FCStd decode sidecar records no `{UNCARRIED_DIGEST}` codec digest, so edits \
             since decode are not known; the file patches the retained Document.xml with the \
             carried native records and holds no other edit"
        ))),
        Baseline::Edited(None) => losses.extend(document_edit_dropped(resolution)),
        Baseline::Edited(Some(reason)) => losses.extend(
            ListedExportLoss::EditDropped(EntityKind::DesignFeature).note(
                "FCStd",
                &format!(
                    "patches the retained Document.xml with the carried native records and holds \
                 the other records as the source stores them; the `{UNCARRIED_DIGEST}` codec \
                 digest the sidecar holds does not compute ({reason}), so a record it covers \
                 is edited, and the entry names the document"
                ),
                [resolution.document().id.clone()],
            ),
        ),
    }
    Ok(patched_body(bytes, outcome, losses))
}

fn patched_body(bytes: Vec<u8>, outcome: WriteOutcome, mut losses: Vec<LossNote>) -> ExportBody {
    losses.extend(outcome.losses);
    let mut native = native_written();
    outcome.omitted.declare(&mut native);
    let mut body = ExportBody::new(
        bytes,
        outcome.census,
        WritePath::Patched {
            consumption: PatchConsumption::Independent(Consumption::NotConsumed),
        },
        ArenaCoverage::Complete,
        native,
    );
    body.losses = losses;
    body.notes = outcome.notes;
    body
}

fn resolve<'a>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &'a CadIr,
    resolved: &ResolvedWrite<'_>,
) -> Result<(Resolution<'a>, Option<WrittenRow>), CodecError> {
    let mut resolution = retained_baseline(ctx, token, ir, resolved.target_id())?
        .ok_or_else(|| resolved.unavailable(BASELINE_UNAVAILABLE))?;
    let declared = resolution.declared();
    if declared == *resolved.target_id() {
        return Ok((resolution, None));
    }
    resolution.target = declared.clone();
    Ok((
        resolution,
        Some(WrittenRow {
            target: declared,
            reason: PATCH_ONLY.to_owned(),
        }),
    ))
}

pub(super) fn retained_baseline<'a>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &'a CadIr,
    target: &DialectId,
) -> Result<Option<Resolution<'a>>, CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(None);
    };
    let mut omitted = Omissions::default();
    let (records, unreadable) = read_entries(ctx, namespace)?;
    let omitted_members = entry_names(ctx, namespace, &unreadable)?;
    for id in unreadable {
        omitted.push(super::UNREADABLE_ENTRY, id);
    }
    let mut names = HashSet::new();
    let mut document_xml = None;
    let mut entries = Vec::new();
    for entry in records {
        if !names.insert(entry.name().to_owned()) {
            omitted.push(super::DUPLICATE_ENTRY, entry.id());
        } else if entry.name() == "Document.xml" {
            document_xml = Some(entry);
        } else {
            entries.push(entry);
        }
    }
    let Some(document_xml) = document_xml else {
        return Ok(None);
    };
    let document_xml = document_xml.expanded(ctx)?;
    let Some((document, schema_version, vocabulary)) = read_declaration(ctx, &document_xml)? else {
        return Ok(None);
    };
    let Ok(document_xml) = String::from_utf8(document_xml.into_owned()) else {
        return Ok(None);
    };
    Ok(Some(Resolution {
        ir,
        namespace,
        document,
        schema_version,
        vocabulary,
        target: target.clone(),
        document_xml,
        entries,
        omitted,
        omitted_members,
    }))
}

#[derive(Debug)]
pub(super) struct Retained {
    entry: StoredEntry,
    crc32: u32,
}

impl Retained {
    pub(super) fn data(&self) -> &[u8] {
        self.entry.data()
    }

    pub(super) const fn encoding(&self) -> EntryEncoding {
        self.entry.encoding()
    }

    pub(super) const fn crc32(&self) -> u32 {
        self.crc32
    }

    pub(super) fn expanded(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<std::borrow::Cow<'_, [u8]>, CodecError> {
        match self.entry.encoding() {
            EntryEncoding::Raw => Ok(std::borrow::Cow::Borrowed(self.entry.data())),
            EntryEncoding::Deflate => cadmpeg_container::compression::inflate_deflate_owned(
                ctx,
                cadmpeg_core::decode::View::over_retained(self.entry.data()),
                cadmpeg_core::decode::ExpandSpec::Exact(self.entry.byte_len()),
            )
            .map(std::borrow::Cow::Owned),
        }
    }
}

impl EntryFacts for Retained {
    fn id(&self) -> &str {
        self.entry.id()
    }
    fn name(&self) -> &str {
        self.entry.name()
    }
    fn byte_len(&self) -> u64 {
        self.entry.byte_len()
    }
    fn sha256(&self) -> &str {
        self.entry.sha256()
    }
}

fn read_entries(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::native::NativeNamespace,
) -> Result<(Vec<Retained>, Vec<String>), CodecError> {
    if let Ok(Some(entries)) = crate::native::entry_read::checked_entries(ctx, namespace) {
        return Ok((
            entries
                .into_iter()
                .map(|(entry, crc32)| Retained { entry, crc32 })
                .collect(),
            Vec::new(),
        ));
    }
    let read = super::read_arena_each::<StoredEntry>(ctx, namespace, "entries")?;
    let checked = Schedule::default().map(read.len(), |at| {
        read[at].1.as_ref().and_then(StoredEntry::check)
    });
    Ok(super::partition_readable(
        read.into_iter().zip(checked).map(|((id, entry), crc32)| {
            let retained = entry
                .zip(crc32)
                .map(|(entry, crc32)| Retained { entry, crc32 });
            (id, retained)
        }),
    ))
}

fn entry_names(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::native::NativeNamespace,
    ids: &[String],
) -> Result<HashSet<String>, CodecError> {
    #[derive(serde::Deserialize)]
    struct Named {
        name: String,
    }
    if ids.is_empty() {
        return Ok(HashSet::new());
    }
    let ids = ids.iter().map(String::as_str).collect::<HashSet<_>>();
    Ok(super::read_arena_each::<Named>(ctx, namespace, "entries")?
        .into_iter()
        .filter(|(id, _)| ids.contains(id))
        .filter_map(|(_, named)| named.map(|named| named.name))
        .collect())
}

fn read_declaration(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<(DocumentFacts, String, Vocabulary)>, CodecError> {
    let declared = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::Malformed("Document.xml is not UTF-8".into()))
        .and_then(|text| super::parse_retained(ctx, text, super::DOCUMENT_XML))
        .and_then(|xml| {
            let (document, schema_version) =
                crate::container::parse_document(xml.tree(), &mut Vec::new())?;
            let vocabulary = Vocabulary::from_declaration(&schema_version)?;
            Ok((document, schema_version, vocabulary))
        });
    match declared {
        Ok(declared) => Ok(Some(declared)),
        Err(error) => recover(error).map(|()| None),
    }
}
