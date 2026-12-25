// SPDX-License-Identifier: Apache-2.0
//! Target resolution: what an `FCStd` write is allowed to be.
//!
//! The one gate on this codec's write law. [`Encoder::plan`] resolves here, and
//! [`super::write_seekable`] then carries out what a
//! [`Resolution`] settled without re-deciding any of it.
//!
//! [`Encoder::plan`]: cadmpeg_ir::codec::write::Encoder::plan

use std::collections::HashSet;

use cadmpeg_core::decode::{DecodeContext, DecodeDepth};
use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    carried_source_losses, edit_dropped, edit_unverified,
    target::{ResolvedWrite, WrittenRow},
    ArenaCoverage, Consumption, EncodeInput, ExportBody, NativeDisposition, NativeDispositions,
    PatchConsumption, WritePath,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::schema::EntityKind;

use super::{recover, write, Omissions};
use crate::dialect::FcstdDialect;
use crate::native::{DocumentFacts, EntryEncoding, EntryFacts, StoredEntry};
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
    /// The other retained entries that read, each name once, in arena order.
    entries: Vec<Retained>,
    omitted: Omissions,
    /// Names of the archive members `omitted` already names by their entry
    /// record.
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
/// An input without a retained document is constructed. A retained document
/// is patched, except where a record that the patch does not write is edited
/// and the construction holds the complete document (§3.4, Paths items 3 and 4).
pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    input: EncodeInput<'_>,
    resolved: &ResolvedWrite<'_>,
) -> Result<ExportBody, CodecError> {
    let ir = input.ir;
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
        return construct(input);
    }
    let baseline = admit_unedited(ctx, &input)?;
    let mut unconstructed = None;
    if matches!(baseline, Baseline::Edited(_))
        && *resolved.target_id() == FcstdDialect::Schema4.id()
        && states_model(ir)
    {
        match construct_complete(input) {
            Ok(mut body) => {
                body.write_path = WritePath::Synthesized {
                    consumption: Consumption::Degraded {
                        reason: PATCH_DECLINED.to_owned(),
                    },
                };
                return Ok(body);
            }
            Err(error) => {
                unconstructed = Some(error.to_string());
                recover(error)?;
            }
        }
    }
    let (resolution, written_row) = resolve(ctx, token, input.ir, resolved)?;
    let mut body = finish(ctx, &resolution, input.fidelity, baseline)?;
    body.written_row = written_row;
    body.notes.extend(
        unconstructed
            .map(|reason| format!("schema-4 construction does not write this document: {reason}")),
    );
    Ok(body)
}

/// Whether `ir` states a design history or a body, which schema-4
/// construction writes.
fn states_model(ir: &CadIr) -> bool {
    super::parametric::has_history(ir) || !ir.geometry.bodies.is_empty()
}

/// Constructs a schema 4 document from the design history, or from the
/// bodies of a document whose history has no `FreeCAD` form.
fn construct(input: EncodeInput<'_>) -> Result<ExportBody, CodecError> {
    let ir = input.ir;
    if !super::parametric::has_history(ir) {
        return super::synthesis::plan(input);
    }
    match super::parametric::plan(ir) {
        // Only a design without a FreeCAD form gives way to its bodies: a
        // limit, a cancellation, or a malformed document refuses the write.
        Err(CodecError::NotImplemented(reason)) if !ir.geometry.bodies.is_empty() => {
            super::synthesis::plan_without_history(input, &reason)
        }
        planned => planned,
    }
}

/// Constructs a schema 4 document from the complete design history, or from
/// each body of a document without a history.
fn construct_complete(input: EncodeInput<'_>) -> Result<ExportBody, CodecError> {
    if super::parametric::has_history(input.ir) {
        super::parametric::plan(input.ir)
    } else {
        super::synthesis::plan_every_body(input)
    }
}

/// Native `fcstd` arenas this writer handles itself: property values patch
/// `Document.xml`, entry payloads are repacked, and object and extension
/// declaration edits are reported as dropped.
const CARRIED_NATIVE_ARENAS: &[&str] = &["entries", "extensions", "objects", "properties"];

/// The codec digest (§3.1, Rule B) under which a `Full` decode records
/// [`uncarried_digest`] and an `FCStd` write compares it.
pub(crate) const UNCARRIED_DIGEST: &str = "fcstd_uncarried_local_sha256";

/// The digest an `FCStd` write compares to find edits it cannot write.
///
/// Covers every neutral arena, the source metadata, and every native record
/// except [`CARRIED_NATIVE_ARENAS`]. Outside those arenas the writer reads only
/// the physical ledger, to order the archive, so a change to anything this
/// digest covers does not reach the output.
pub(crate) fn uncarried_digest(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Sha256Digest, CodecError> {
    // FCStd retains no whole-file source image, so no unknown record is
    // excluded as one.
    let digest = cadmpeg_ir::hash::document_local_sha256_without_carried(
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

/// What [`admit_unedited`] could establish about edits since decode.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Baseline {
    /// The digest matches: nothing outside [`CARRIED_NATIVE_ARENAS`] changed.
    Unedited,
    /// The digest differs, or does not compute for the reason held, though
    /// the decode that recorded it computed it: an edit outside
    /// [`CARRIED_NATIVE_ARENAS`] has no serializer here and is left as the
    /// source stores it.
    Edited(Option<String>),
    /// The sidecar records no digest, so the document's edits are not known.
    Unrecorded,
}

/// Compare the document with the digest its decode recorded.
///
/// A document whose sidecar records no digest (no sidecar, or every decode
/// below `Design`) is [`Baseline::Unrecorded`]. A held digest that does not
/// compute, for a reason other than a resource ceiling, shows an edit. A
/// document that the caller states unedited is [`Baseline::Unedited`] where
/// its decode records the digest or would: a `Design` decode of `FCStd`.
fn admit_unedited(
    ctx: &DecodeContext<'_>,
    input: &EncodeInput<'_>,
) -> Result<Baseline, CodecError> {
    let expected = input
        .fidelity
        .and_then(|fidelity| fidelity.codec_digests.get(UNCARRIED_DIGEST));
    if input.unedited
        && (expected.is_some()
            || input.ir.source.as_ref().map(cadmpeg_ir::SourceMeta::format) == Some("fcstd")
                && input.ir.scope().depth() == DecodeDepth::Design)
    {
        return Ok(Baseline::Unedited);
    }
    let Some(expected) = expected else {
        return Ok(Baseline::Unrecorded);
    };
    let current = match uncarried_digest(ctx, input.ir) {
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

/// Write the resolved export. The sealed encoder stamps the target identity
/// and the fidelity resolution; this writer patches the retained document and
/// consumes no sidecar. Every write is a patch, so `untyped` retained records
/// in `fidelity` charge both carried-source codes. A [`Baseline::Unrecorded`]
/// document charges `export:edit.unverified`, and a [`Baseline::Edited`] one
/// charges `export:edit.dropped` naming the document, because the digest does
/// not isolate the edited record, and the record the digest error names
/// (§3.4, Paths item 4).
fn finish(
    ctx: &DecodeContext<'_>,
    resolution: &Resolution<'_>,
    fidelity: Option<&cadmpeg_ir::SourceFidelity>,
    baseline: Baseline,
) -> Result<ExportBody, CodecError> {
    let mut bytes = Vec::new();
    let outcome = write(ctx, &mut bytes, resolution)?;
    let write_path = WritePath::Patched {
        consumption: PatchConsumption::Independent(Consumption::NotConsumed),
    };
    let mut losses = carried_source_losses(fidelity, &write_path);
    match baseline {
        Baseline::Unedited => {}
        Baseline::Unrecorded => losses.push(edit_unverified(format!(
            "the FCStd decode sidecar records no `{UNCARRIED_DIGEST}` codec digest, so edits \
             since decode are not known; the file patches the retained Document.xml with the \
             carried native records and holds no other edit"
        ))),
        Baseline::Edited(None) => losses.extend(edit_dropped(
            EntityKind::DesignFeature,
            "FCStd",
            "patches the retained Document.xml with the carried native records and holds \
             the other records as the source stores them; the uncarried digest names no \
             record, so the entry names the document",
            [resolution.document().id.clone()],
        )),
        Baseline::Edited(Some(reason)) => losses.extend(edit_dropped(
            EntityKind::DesignFeature,
            "FCStd",
            &format!(
                "patches the retained Document.xml with the carried native records and holds \
                 the other records as the source stores them; the `{UNCARRIED_DIGEST}` codec \
                 digest the sidecar holds does not compute ({reason}), so a record it covers \
                 is edited, and the entry names the document"
            ),
            [resolution.document().id.clone()],
        )),
    }
    losses.extend(outcome.losses);
    // The patched archive holds every record of the retained graph; a
    // namespace of another format has no place in it.
    let mut native = NativeDispositions::dropped("which the FCStd writer does not write");
    native.namespace("fcstd", NativeDisposition::Written);
    outcome.omitted.declare(&mut native);
    Ok({
        let mut body = ExportBody::new(
            bytes,
            outcome.census,
            write_path,
            ArenaCoverage::Complete,
            native,
        );
        body.losses = losses;
        body.notes = outcome.notes;
        body
    })
}

/// Decide what to write, from the request and the source: the retained
/// document, and the row it is where the resolution names another.
fn resolve<'a>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &'a CadIr,
    resolved: &ResolvedWrite<'_>,
) -> Result<(Resolution<'a>, Option<WrittenRow>), CodecError> {
    let mut resolution = retained_baseline(ctx, token, ir, resolved.target_id())?
        .ok_or_else(|| resolved.unavailable(BASELINE_UNAVAILABLE))?;
    let declared = FcstdDialect::from_schema_version(resolution.schema_version()).id();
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

/// The retained archive the write repacks, witnessed by its own
/// `Document.xml`.
///
/// The entries are the whole baseline: this path patches the retained
/// `Document.xml` and constructs none, so it writes exactly when the `fcstd` entry records hold a
/// `Document.xml` that the decoder admits. Its `SchemaVersion` and
/// document facts come from those bytes, which are what the output holds. A
/// `Container` decode retains no entry. An entry record that does not read, or
/// whose name an earlier entry already takes, is left out of the archive and
/// reported. `target` is the dialect the resolution names.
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
    let omitted_members = entry_names(ctx, namespace, &unreadable);
    for id in unreadable {
        omitted.push(super::UNREADABLE_ENTRY, id);
    }
    let mut names = HashSet::new();
    let mut document_xml = None;
    let mut entries = Vec::with_capacity(records.len());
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

/// A retained entry whose bytes check, and the CRC-32 of its bytes.
#[derive(Debug)]
pub(super) struct Retained {
    entry: StoredEntry,
    crc32: u32,
}

impl Retained {
    /// The entry's stored `data`, which `encoding` states the bytes by.
    pub(super) fn data(&self) -> &[u8] {
        self.entry.data()
    }

    pub(super) const fn encoding(&self) -> EntryEncoding {
        self.entry.encoding()
    }

    pub(super) const fn crc32(&self) -> u32 {
        self.crc32
    }

    /// The entry's bytes, expanded under the session limits of `ctx` where
    /// the record stores them deflated.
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

/// The entry records of `namespace` whose bytes check, each checked on a
/// worker thread, and the ids of the others, both in arena order.
fn read_entries(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::native::NativeNamespace,
) -> Result<(Vec<Retained>, Vec<String>), CodecError> {
    // A malformed record must still reach the per-member recovery below.
    if let Ok(Some(entries)) = crate::native::entry_read::checked_entries(ctx, namespace) {
        return Ok((
            entries
                .into_iter()
                .map(|(entry, crc32)| Retained { entry, crc32 })
                .collect(),
            Vec::new(),
        ));
    }
    let ids = namespace
        .arenas()
        .get("entries")
        .into_iter()
        .flatten()
        .map(cadmpeg_ir::native::NativeRecord::id);
    let mut read = Vec::new();
    for (id, record) in ids.zip(namespace.arena_iter_as_for_decode::<StoredEntry>(ctx, "entries")) {
        match record {
            Ok(record) => read.push((id, Some(record))),
            Err(error) => {
                super::recover(error.into())?;
                read.push((id, None));
            }
        }
    }
    let checked = Schedule::default().map(read.len(), |at| {
        read[at].1.as_ref().and_then(StoredEntry::check)
    });
    let mut records = Vec::with_capacity(read.len());
    let mut unreadable = Vec::new();
    for ((id, record), crc32) in read.into_iter().zip(checked) {
        match (record, crc32) {
            (Some(entry), Some(crc32)) => records.push(Retained { entry, crc32 }),
            _ => unreadable.push(id.to_owned()),
        }
    }
    Ok((records, unreadable))
}

/// The member names the entry records `ids` state, for each record whose
/// name reads.
fn entry_names(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::native::NativeNamespace,
    ids: &[String],
) -> HashSet<String> {
    #[derive(serde::Deserialize)]
    struct Named {
        name: String,
    }
    let ids = ids.iter().map(String::as_str).collect::<HashSet<_>>();
    namespace
        .arenas()
        .get("entries")
        .into_iter()
        .flatten()
        .map(cadmpeg_ir::native::NativeRecord::id)
        .zip(namespace.arena_iter_as_for_decode::<Named>(ctx, "entries"))
        .filter(|(id, _)| ids.contains(id))
        .filter_map(|(_, named)| named.ok().map(|named| named.name))
        .collect()
}

/// The document facts, `SchemaVersion`, and vocabulary that `bytes` declare,
/// or `None` where they do not read as a `Document.xml` the decoder admits.
fn read_declaration(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<(DocumentFacts, String, Vocabulary)>, CodecError> {
    let declared = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::Malformed("Document.xml is not UTF-8".into()))
        .and_then(|text| super::parse_retained(ctx, text, super::DOCUMENT_XML))
        .and_then(|xml| {
            let (document, schema_version) =
                crate::container::parse_document(&xml, &mut Vec::new())?;
            let vocabulary = Vocabulary::from_declaration(&schema_version)?;
            Ok((document, schema_version, vocabulary))
        });
    match declared {
        Ok(declared) => Ok(Some(declared)),
        Err(error) => recover(error).map(|()| None),
    }
}
