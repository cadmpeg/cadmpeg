// SPDX-License-Identifier: Apache-2.0
//! Interfaces for detecting, inspecting, decoding, and encoding CAD formats.
//!
//! [`Codec`] is object-safe for runtime codec registries. Detection consumes a
//! byte prefix, inspection summarizes a seekable container, and decoding
//! produces a finalized [`CadIr`] plus a [`DecodeReport`].
//!
//! A codec implements only the required [`CodecBackend`] methods. The public
//! [`Codec::inspect`] and [`Codec::decode`] entry points are the
//! single enforcement point for root-input limits and session finalize checks;
//! they live on the sealed [`Codec`] trait, blanket-implemented for every
//! [`CodecBackend`], so a codec cannot override an entry point and drop the
//! enforcement.

use crate::ids::FormatId;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use crate::document::CadIr;
use crate::native::NativeToken;
use crate::report::loss::decode::DecodeLossCode;
use crate::report::{
    check::Finding,
    decode::{Coverage, DecodeReport, DecodeTransfer, TransferLedger},
    loss::LossNote as DecodeLoss,
    strictness::Strictness,
};
use crate::source_fidelity::SourceFidelity;
use crate::ContainerSummary;
use cadmpeg_core::decode::tree::{XmlNote, XmlUnread};
use cadmpeg_core::decode::{
    ArenaClass, ContentScope, DecodeArena, DecodeContext, DecodeDemand, DecodeDepth, DecodePolicy,
    InspectOptions, LimitScope, ResourceLimits, View, WholeInput,
};
use cadmpeg_core::dialect::{DialectLayers, FormatIdentity};
use cadmpeg_core::{CodecError, ReadSeek};
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::Serialize;

/// How confident a codec is that it can handle a given byte prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum Confidence {
    /// Definitely not this format.
    No,
    /// Weak signal, such as a generic container signature.
    Low,
    /// Plausible but not conclusive.
    Medium,
    /// Strong, format-specific signal.
    High,
}

impl fmt::Display for Confidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::No => "no",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        })
    }
}

/// Options controlling source decoding. Build them with
/// `..DecodeOptions::default()`: a release can add a field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecodeOptions {
    /// What the caller reads of the source.
    pub demand: DecodeDemand,
    /// Resource limits governing the decode.
    pub policy: DecodePolicy,
    /// The entries of the completed decode report on which the caller
    /// refuses the decode (§3.3). The default refuses none.
    pub strictness: Strictness,
}

/// Whether a decode records the content digest of the document it returns
/// (§3.1, Rule B).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ContentDigest {
    /// Record it: a CADIR write states it, and a write to the source's format
    /// compares the document with it.
    #[default]
    Record,
    /// Record none, for a caller that reads no digest. The decode gives up
    /// the same records past a bound of §2.5 as one that records it.
    Omit,
}

/// A decoded document plus its loss report.
///
/// The [`Codec`] wrapper and archive sessions construct this value after stamping the source
/// classification onto the report and finalizing the IR and source fidelity.
/// `#[non_exhaustive]` blocks external struct literals so callers cannot skip
/// finalization. Read through [`Self::ir`] and [`Self::report`]. Change the
/// document through [`Self::ir_mut`], or consume the value with
/// [`Self::into_parts`].
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct DecodeResult {
    ir: CadIr,
    report: DecodeReport,
    source_fidelity: SourceFidelity,
    /// What the decode found of `ir`, until `ir` changes.
    unchanged: Option<Unchanged>,
}

/// What a decode found of the document it returned. It holds until the
/// document changes, so only the [`DecodeResult`] of that document has it.
#[derive(Debug, Default)]
pub(crate) struct Unchanged {
    /// Whether the document holds no record or value past a bound of §2.5.
    within_bounds: bool,
    /// The CADIR file of the document in the spool of the decode's context
    /// ([`DecodeContext::with_spool`]). It serves one export.
    rendering: Mutex<Option<crate::document_digest::Rendering>>,
}

impl Unchanged {
    pub(crate) const fn within_bounds(&self) -> bool {
        self.within_bounds
    }

    /// Takes the CADIR file that the decode wrote of the document: `None`
    /// without a spool, where an export took it, and where the document holds
    /// a record or value past a bound of §2.5, which a CADIR write does not
    /// write as the decode rendered it.
    pub(crate) fn take_rendering(&self) -> Option<crate::document_digest::Rendering> {
        self.rendering
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// The copy has no rendering, which serves one export.
impl Clone for Unchanged {
    fn clone(&self) -> Self {
        Self {
            within_bounds: self.within_bounds,
            rendering: Mutex::default(),
        }
    }
}

/// Compares the document, its report and its fidelity.
impl PartialEq for DecodeResult {
    fn eq(&self, other: &Self) -> bool {
        self.ir == other.ir
            && self.report == other.report
            && self.source_fidelity == other.source_fidelity
    }
}

/// A decode refused by the caller's [`Strictness`], bound to the loss in its
/// completed decode report (§3.3).
///
/// Only the shared decode finalizer constructs this value. The refusing loss
/// is therefore always an element of [`Self::report`].
#[derive(Debug)]
pub struct StrictDecodeRejection {
    report: Box<DecodeReport>,
    loss_index: usize,
}

impl StrictDecodeRejection {
    /// Returns the loss that caused the strict-policy refusal.
    #[must_use]
    pub fn loss(&self) -> &DecodeLoss {
        &self.report.losses[self.loss_index]
    }

    /// Returns the completed report that contains the refusing loss.
    #[must_use]
    pub fn report(&self) -> &DecodeReport {
        &self.report
    }
}

impl fmt::Display for StrictDecodeRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let loss = self.loss();
        write!(f, "{}: {}", loss.code, loss.message)
    }
}

/// Failure from the policy-enforcing decode entry point.
///
/// Backend and resource failures remain [`CodecError`] values. A strict-policy
/// refusal is separate because decoding completed and produced a report; the
/// caller must be able to serialize that evidence even though no document is
/// admitted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DecodeFailure {
    /// The codec or decode context failed before a result was produced.
    #[error(transparent)]
    Codec(#[from] CodecError),
    /// The caller's strictness refused the first loss it names.
    #[error("the caller's strictness refuses the decode at {rejection}")]
    StrictRejected {
        /// The completed report and its refusing loss.
        rejection: StrictDecodeRejection,
    },
}

/// What a backend returns from [`CodecBackend::decode_impl`].
///
/// Source identity is authored once, in `ir.source`. The sealed wrapper stamps
/// that classification onto the report; a backend cannot describe the document
/// and its report with two different identities.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    /// The decoded document, with its source metadata authored by the backend.
    pub ir: CadIr,
    /// The report without classification.
    pub body: DecodeBody,
    /// Decode-time annotations and retained source records.
    pub source_fidelity: SourceFidelity,
}

/// A [`DecodeReport`] without its classification.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DecodeBody {
    /// The depth the backend delivered and its geometry outcome. The sealed
    /// wrapper records this depth on the document.
    pub transfer: DecodeTransfer,
    /// Coverage measures keyed by their declared name.
    pub coverage: Coverage,
    /// Losses resolved during decoding.
    pub losses: Vec<DecodeLoss>,
    /// Codec-defined informational notes.
    pub notes: Vec<String>,
    /// Complete source-to-result accounting.
    pub transfer_ledger: TransferLedger,
    omitted: std::collections::BTreeSet<cadmpeg_core::decode::Product>,
}

impl DecodeReport {
    #[must_use]
    pub(crate) fn from_body(
        classification: FormatIdentity<DialectLayers>,
        body: crate::codec::DecodeBody,
    ) -> Self {
        Self {
            classification,
            transfer: body.transfer,
            coverage: body.coverage,
            losses: body.losses,
            notes: body.notes,
            transfer_ledger: body.transfer_ledger,
        }
    }

    /// What this report states of its decode, without the classification of
    /// the source.
    #[must_use]
    pub fn into_body(self) -> DecodeBody {
        let mut body = DecodeBody::new(self.transfer);
        body.coverage = self.coverage;
        body.losses = self.losses;
        body.notes = self.notes;
        body.transfer_ledger = self.transfer_ledger;
        body
    }

    /// Adds the report `body` of the component file `name`, whose records
    /// [`Decoded::append_to`] moved to the document of this report. Its
    /// coverage counts are added to those of the same measure. Its losses,
    /// its notes and the sources of its ledger name the file.
    ///
    /// # Errors
    ///
    /// [`CodecError::Malformed`] where a coverage count overflows.
    pub fn append_component(&mut self, name: &str, body: DecodeBody) -> Result<(), CodecError> {
        self.transfer = DecodeTransfer::at(
            self.transfer.depth().max(body.transfer.depth()),
            self.transfer.geometry_transferred() || body.transfer.geometry_transferred(),
        );
        self.coverage.add(body.coverage)?;
        self.losses.extend(body.losses.into_iter().map(|mut loss| {
            loss.message = format!("component {name}: {}", loss.message);
            loss
        }));
        self.notes.extend(
            body.notes
                .into_iter()
                .map(|note| format!("component {name}: {note}")),
        );
        for entry in body.transfer_ledger.entries {
            self.transfer_ledger
                .record(format!("{name}: {}", entry.source), entry.outcome);
        }
        Ok(())
    }
}

impl DecodeBody {
    /// An empty body with the given transfer outcome.
    #[must_use]
    pub fn new(transfer: DecodeTransfer) -> Self {
        Self {
            transfer,
            coverage: Coverage::default(),
            losses: Vec::new(),
            notes: Vec::new(),
            transfer_ledger: TransferLedger::default(),
            omitted: std::collections::BTreeSet::new(),
        }
    }

    /// Records that the decoder skipped `product`, which the source holds,
    /// because the session's demand does not read it. The wrapper lists it
    /// in the document's `omitted` and charges `decode/demand.not-delivered`.
    pub fn omit(&mut self, product: cadmpeg_core::decode::Product) {
        self.omitted.insert(product);
    }

    /// Charges `decode/depth.not-delivered` for `class` where the source
    /// holds records of `class` that the delivered depth leaves out, as the
    /// joints of a `Geometry`-depth decode (§2.1). A class the delivered
    /// depth holds is not charged, and a class is charged once.
    pub fn source_holds(&mut self, class: ArenaClass) {
        let depth = self.transfer.depth();
        if depth.scope().holds(class) {
            return;
        }
        let note = held_beyond_depth(depth, class);
        if !self.losses.contains(&note) {
            self.losses.push(note);
        }
    }
}

fn held_beyond_depth(depth: DecodeDepth, class: ArenaClass) -> DecodeLoss {
    DecodeLossCode::DepthNotDelivered { class }.note(format!(
        "the source holds {class} records that a {depth}-depth decode does not deliver, so they \
         and the references to them are absent"
    ))
}

impl DecodeResult {
    /// Finalizes backend output with classification and depth, then applies
    /// the caller's `strictness` to the completed report. A decode at
    /// `Container` depth exempts [`Strictness::pinned`]. Records the content
    /// digest only where `digest` asks for it.
    /// The caller must close the context with `finish_session`, including on error.
    pub fn from_decoded(
        ctx: &DecodeContext<'_>,
        decoded: Decoded,
        format: FormatId,
        strictness: &Strictness,
        digest: ContentDigest,
    ) -> Result<Self, DecodeFailure> {
        Self::from_decoded_inner(ctx, decoded, format, strictness, Some(digest))
    }

    /// Finalizes backend output with classification, depth, normalization, and
    /// the caller's strict-loss policy without computing canonical JSON
    /// content or omitted-arena digests. The digest walk finds the records
    /// past the CADIR bounds, so this path gives up none of them.
    ///
    /// Intended for internal read-back validation that inspects only `ir()`
    /// and discards `source_fidelity().content_digest`.
    #[doc(hidden)]
    pub fn from_decoded_without_digests(
        ctx: &DecodeContext<'_>,
        decoded: Decoded,
        format: FormatId,
        strictness: &Strictness,
    ) -> Result<Self, DecodeFailure> {
        Self::from_decoded_inner(ctx, decoded, format, strictness, None)
    }

    fn from_decoded_inner(
        ctx: &DecodeContext<'_>,
        decoded: Decoded,
        format: FormatId,
        strictness: &Strictness,
        digest: Option<ContentDigest>,
    ) -> Result<Self, DecodeFailure> {
        crate::document::check_state_chain_limit(&decoded.ir, &ctx.policy().limits)?;
        let mut result = DecodeResult::new(decoded, format, ctx.demand(), ctx.policy())?;
        result.charge_unread_xml(ctx);
        result.name_dropped_records(ctx)?;
        result.give_up_repeated_ids(ctx, format)?;
        if !ctx.container_only() {
            result.widen_vertex_tolerances(ctx.policy());
        }
        if let Some(digest) = digest {
            result.record_content_digest(ctx, format, digest)?;
        }
        if result.report().format() != format.as_str() {
            return Err(CodecError::WrongFormat(format!(
                "codec {:?} decoded a {:?} document",
                format.as_str(),
                result.report().format()
            ))
            .into());
        }
        if let Some(loss_index) =
            strictness.first_refused(&result.report().losses, ctx.container_only())
        {
            let (_, report, _) = result.into_parts();
            let rejection = StrictDecodeRejection {
                report: Box::new(report),
                loss_index,
            };
            return Err(DecodeFailure::StrictRejected { rejection });
        }
        crate::document::one_zero::one_zero_ir(&mut result.ir);
        Ok(result)
    }

    fn charge_unread_xml(&mut self, ctx: &DecodeContext<'_>) {
        for XmlNote {
            operation,
            unread,
            documents,
            references,
        } in ctx.take_xml_notes()
        {
            self.report.losses.push(match unread {
                XmlUnread::ExternalSubset => DecodeLossCode::XmlExternalSubsetUnread.note(format!(
                    "{operation}: {documents} XML text(s) name an external DTD subset; the \
                     decoder does not read it, so its declarations do not apply"
                )),
                XmlUnread::AttributeDefaults => {
                    DecodeLossCode::XmlAttributeDefaultsUnapplied.note(format!(
                        "{operation}: the DTD of {documents} XML text(s) declares attribute \
                         defaults; the decoder does not apply them"
                    ))
                }
                XmlUnread::ExternalEntity => {
                    DecodeLossCode::XmlExternalEntityUnexpanded.note(format!(
                        "{operation}: {references} reference(s) in {documents} XML text(s) \
                         refer to an entity with an unread declaration or replacement. Each expands \
                         to empty text"
                    ))
                }
            });
        }
    }

    /// Builds a result by stamping the document's source classification onto
    /// the report body, then canonicalizing the IR and source fidelity: every
    /// arena sorted by id, then every one-spelling rule in its canonical form
    /// (§3.1).
    ///
    /// A document without source metadata yields an unclassified report for
    /// `format`, the codec's registry format. The document records the scope
    /// of the depth the backend's transfer state reports, less each class
    /// the depth of `demand` excludes that the document leaves empty; each
    /// class that depth names that the document lacks adds an error loss,
    /// unless the body already charges it through [`DecodeBody::source_holds`].
    /// Each product the body omits ([`DecodeBody::omit`]) is listed in the
    /// document's `omitted` and adds an info loss.
    ///
    /// The normalizer runs under `policy`, the decode's own. Only a refusal
    /// that stops the session refuses the decode; where the normalizer gives
    /// records up, or stops for any other reason, the document is kept as it
    /// stands and a `decode/normalize.incomplete` Warning names what it left
    /// (interim, inventory gap 20261119-N1-4).
    pub(crate) fn new(
        decoded: Decoded,
        format: FormatId,
        demand: impl Into<DecodeDemand>,
        policy: &DecodePolicy,
    ) -> Result<Self, CodecError> {
        let demand = demand.into();
        let Decoded {
            mut ir,
            mut body,
            source_fidelity,
        } = decoded;
        let requested = demand.depth();
        for product in std::mem::take(&mut body.omitted) {
            debug_assert!(
                !demand.wants(product),
                "the {format} decoder skipped {product}, which the demand reads"
            );
            ir.omitted_mut().insert(product);
            body.losses
                .push(DecodeLossCode::DemandNotDelivered { product }.note(format!(
                    "the source holds {product}, which the caller does not read, so the \
                     {format} decoder did not decode it"
                )));
        }
        let scope = recorded_scope(&ir, body.transfer.depth().scope(), requested.scope());
        ir.set_scope(scope);
        for class in scope.missing_from(requested.scope()) {
            if body
                .losses
                .contains(&held_beyond_depth(body.transfer.depth(), class))
            {
                continue;
            }
            body.losses
                .push(DecodeLossCode::DepthNotDelivered { class }.note(format!(
                    "requested {requested} depth but the {format} decoder did not deliver \
                     the {class} class, so its records are absent"
                )));
        }
        let classification = match ir.source.as_ref() {
            Some(source) => match source.classification() {
                FormatIdentity::Classified { dialects } => {
                    FormatIdentity::classified(dialects.clone())
                }
                FormatIdentity::Unclassified { format } => {
                    FormatIdentity::unclassified(format.clone())
                }
            },
            None => FormatIdentity::unclassified(format.codec()),
        };
        if !ir.is_finalized() {
            ir.finalize();
        }
        match crate::normalize::normalize(&mut ir, policy) {
            Ok(given_up) if given_up.is_empty() => {}
            Ok(given_up) => body
                .losses
                .push(DecodeLossCode::NormalizeIncomplete.note(format!(
                    "the decode wrapper's normalizer left part of {} in the spelling the decoder \
                 stated: its selections or constructions nest past the recursion ceiling",
                    given_up.join(", ")
                ))),
            Err(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session => {
                return Err(CodecError::ResourceLimit(limit));
            }
            Err(error) => body
                .losses
                .push(DecodeLossCode::NormalizeIncomplete.note(format!(
                    "the decode wrapper's normalizer stopped ({error}), so the document keeps \
                 spellings the decoder stated"
                ))),
        }
        Ok(Self {
            ir,
            report: DecodeReport::from_body(classification, body),
            source_fidelity,
            unchanged: Some(Unchanged::default()),
        })
    }

    /// States one copy of each id a decoder emitted more than once in one
    /// arena where the copies hold one value, and none where they differ
    /// (§2.8): the id is given up as a part (§3.3), and one
    /// `decode/id.repeated` loss names it, the arena, the number of copies,
    /// its stub, and the records its give-up drops and marks.
    fn give_up_repeated_ids(
        &mut self,
        ctx: &DecodeContext<'_>,
        format: FormatId,
    ) -> Result<(), CodecError> {
        let repeated = self.ir.repeated_ids(crate::arenas::DifferingCopies::Keep);
        if repeated.is_empty() {
            return Ok(());
        }
        let copies: std::collections::BTreeMap<crate::arenas::Seed, usize> = repeated
            .into_iter()
            .map(|repeated| {
                (
                    crate::arenas::Seed {
                        arena: repeated.arena,
                        id: repeated.id,
                    },
                    repeated.copies,
                )
            })
            .collect();
        let losses = crate::give_up::give_up(
            ctx,
            &mut self.ir,
            &mut self.source_fidelity,
            format.as_str(),
            copies.keys().cloned().collect(),
            |seed, released, retained| {
                DecodeLossCode::IdRepeated.note(format!(
                    "the decoder emitted {} {} times in arena {}, and the copies differ, so the \
                     document states none of them; record={}; {}",
                    seed.id,
                    copies.get(seed).copied().unwrap_or_default(),
                    seed.arena,
                    retained.stub,
                    released.tail(&seed.id)
                ))
            },
        )?;
        self.report.losses.extend(losses);
        Ok(())
    }

    /// States the tolerance of each vertex the source stores farther from a
    /// position part 10 compares it with than the coincidence allowance
    /// there, and charges the pass's losses (§2.3).
    fn widen_vertex_tolerances(&mut self, policy: &DecodePolicy) {
        let losses =
            vertex_tolerance::widen(&mut self.ir, &mut self.source_fidelity.annotations, policy);
        self.report.losses.extend(losses);
    }

    /// Records the SHA-256 of the canonical JSON of the document the decode
    /// returns as the sidecar's `content_digest` (§3.1, Rule B). The digest
    /// walks the document in a session of its own under the decode's
    /// policy, with a recursion ceiling of at least
    /// [`crate::bounds::DIGEST_WALK_DEPTH`], so a ceiling it meets refuses no
    /// part of the decode. The records it gives up retain their text in
    /// `ctx`, the decode's session.
    ///
    /// The same walk finds each record the decoder stated past a bound of
    /// §2.5, which §2.8 states none of. Each expression past the bound of an
    /// expression is stated `Source` with no tokens, the form §3.3 gives an
    /// expression of which nothing is read, with a `record.undecoded` Warning
    /// that names its record. Each other such record is given up as a part
    /// (§3.3), with a `record.undecoded` Warning that names it and the
    /// records its give-up drops and marks, and the document is digested
    /// again without it. Each value outside every record past a bound is
    /// stated as the value it takes when unstated, with a `record.undecoded`
    /// Warning that names its field. The walk admits
    /// at least [`crate::bounds::DIGEST_WALK_DEPTH`] levels, whatever the policy's
    /// recursion ceiling, so that it digests a document within the bound and
    /// writes the first container past it before it is refused. A refused
    /// walk stops in the record it was refused in, so the wrapper walks again
    /// after each give-up.
    ///
    /// Under [`ContentDigest::Omit`] the walks write no JSON: each finds what
    /// the written walk finds and stops where it stops, and no digest is
    /// recorded.
    pub(crate) fn record_content_digest(
        &mut self,
        ctx: &DecodeContext<'_>,
        format: FormatId,
        content: ContentDigest,
    ) -> Result<(), CodecError> {
        let policy = DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: ctx
                    .policy()
                    .limits
                    .max_recursion_depth
                    .max(crate::bounds::DIGEST_WALK_DEPTH),
                ..ctx.policy().limits
            },
        };
        let spool = ctx.spool();
        let walk = |ir: &CadIr| {
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)?;
            let (digest, mut measured) = match content {
                ContentDigest::Record => {
                    let (digest, measured) =
                        crate::document_digest::measured_content_digest(&ctx, ir, spool);
                    (digest.map(Some), measured)
                }
                ContentDigest::Omit => {
                    let (walked, measured) = crate::document_digest::measured_bounds(&ctx, ir);
                    (walked.map(|()| None), measured)
                }
            };
            if matches!(
                digest,
                Err(crate::document_digest::DigestError::CanonicalJson(
                    crate::hash::finite_json::CanonicalJsonError::Resource(
                        cadmpeg_core::CodecError::ResourceLimit(ref limit)
                    )
                )) if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
            ) {
                let full = match content {
                    ContentDigest::Record => crate::document_digest::measure_document_bounds(ir),
                    ContentDigest::Omit => crate::document_digest::probe_bounds(
                        ir,
                        crate::arena_records::probe::Floats::Null,
                    ),
                };
                if let Ok(full) = full {
                    measured = full;
                }
            }
            Ok::<_, CodecError>((digest, measured))
        };
        let (mut digest, mut measured) = walk(&self.ir)?;
        if self.restate_expressions_past_the_bound(&measured.records) {
            (digest, measured) = walk(&self.ir)?;
        }
        while self.give_up_records_past_the_bounds(ctx, format, &measured.records)? {
            (digest, measured) = walk(&self.ir)?;
        }
        if !measured.outside.is_empty() {
            for unstated in
                crate::give_up::outside::unstate_outside(&mut self.ir, &measured.outside)?
            {
                self.report
                    .losses
                    .push(crate::unknown::part::Cause::Undecoded.note(format!(
                        "the decode wrapper states {} ({})",
                        unstated.what, unstated.field
                    )));
            }
            (digest, measured) = walk(&self.ir)?;
            while self.give_up_records_past_the_bounds(ctx, format, &measured.records)? {
                (digest, measured) = walk(&self.ir)?;
            }
        }
        if let Some(bound) = measured.outside.values().next() {
            let fields: std::collections::BTreeSet<&str> = measured
                .outside
                .keys()
                .map(|outside| outside.field.as_str())
                .collect();
            self.report
                .losses
                .push(crate::unknown::part::Cause::Undecoded.note(format!(
                    "the document {} outside every record ({}), which the decode wrapper keeps",
                    bound.describe(),
                    fields.into_iter().collect::<Vec<_>>().join(", ")
                )));
        }
        let digest = digest.map_err(CodecError::from)?;
        let within_bounds = measured.records.is_empty() && measured.outside.is_empty();
        let rendering = digest.and_then(|(content_digest, rendering)| {
            self.source_fidelity.content_digest = Some(content_digest);
            rendering.filter(|_| within_bounds)
        });
        self.unchanged = Some(Unchanged {
            within_bounds,
            rendering: Mutex::new(rendering),
        });
        Ok(())
    }

    /// States `Source` with no tokens each expression past its bound in the
    /// records of `records` that pass that bound, the partial form §3.3 gives
    /// an expression, so that each such record and each record that needs it
    /// stays, and returns whether it restated one. Each restated record
    /// charges one `record.undecoded` Warning that names it.
    fn restate_expressions_past_the_bound(
        &mut self,
        records: &std::collections::BTreeMap<crate::past_bounds::Place, crate::bounds::Bound>,
    ) -> bool {
        let restated = crate::give_up::restate_expression_records(&mut self.ir, records);
        for seed in &restated {
            self.report
                .losses
                .push(crate::unknown::part::Cause::Undecoded.note(format!(
                    "record {} of arena {} {}, so the decode wrapper states each such \
                     expression Source with no tokens",
                    seed.id,
                    seed.arena,
                    crate::bounds::Bound::Expression.describe()
                )));
        }
        !restated.is_empty()
    }

    /// Gives up each record of `records` as a part (§3.3) and returns
    /// whether it gave up any. The places index the arenas in identity
    /// order, so the arenas are put in that order first.
    fn give_up_records_past_the_bounds(
        &mut self,
        ctx: &DecodeContext<'_>,
        format: FormatId,
        records: &std::collections::BTreeMap<crate::past_bounds::Place, crate::bounds::Bound>,
    ) -> Result<bool, CodecError> {
        let bounds = crate::give_up::seeds_past_bounds(&mut self.ir, records);
        if bounds.is_empty() {
            return Ok(false);
        }
        let losses = crate::give_up::give_up(
            ctx,
            &mut self.ir,
            &mut self.source_fidelity,
            format.as_str(),
            bounds.keys().cloned().collect(),
            |seed, released, retained| {
                crate::unknown::part::Cause::Undecoded.note(format!(
                    "part {} path={:?} length={} record={}: record {} of arena {} {}, so the \
                     decode wrapper gave it up; {}",
                    seed.arena.kind(),
                    released.path,
                    retained.length,
                    retained.stub,
                    seed.id,
                    seed.arena,
                    bounds
                        .get(seed)
                        .map_or_else(String::new, |bound| bound.describe()),
                    released.tail(&seed.id)
                ))
            },
        )?;
        let gave_up = !losses.is_empty();
        self.report.losses.extend(losses);
        Ok(gave_up)
    }

    /// Borrow the finalized IR.
    pub fn ir(&self) -> &CadIr {
        &self.ir
    }

    /// Borrow the finalized IR for a change. The document is then no longer
    /// the one the decode returned: an export of it
    /// ([`write::EncodeInput::of_decode`]) replays no source file and no
    /// rendering of the decode without a comparison.
    pub fn ir_mut(&mut self) -> &mut CadIr {
        self.unchanged = None;
        &mut self.ir
    }

    pub(crate) const fn unchanged(&self) -> Option<&Unchanged> {
        self.unchanged.as_ref()
    }

    /// Borrow the report for an addition of the caller, which leaves the
    /// document as the decode returned it.
    pub fn report_mut(&mut self) -> &mut DecodeReport {
        &mut self.report
    }

    /// Borrow every part for a change, with the effect of [`Self::ir_mut`] on
    /// what the decode found of the document.
    pub fn parts_mut(&mut self) -> (&mut CadIr, &mut DecodeReport, &mut SourceFidelity) {
        self.unchanged = None;
        (&mut self.ir, &mut self.report, &mut self.source_fidelity)
    }

    /// Borrow the transfer report.
    pub fn report(&self) -> &DecodeReport {
        &self.report
    }

    /// Borrow the decode-time source fidelity.
    pub fn source_fidelity(&self) -> &SourceFidelity {
        &self.source_fidelity
    }

    /// Consume into IR, report, and source fidelity.
    pub fn into_parts(self) -> (CadIr, DecodeReport, SourceFidelity) {
        (self.ir, self.report, self.source_fidelity)
    }
}

/// Decoder and container inspector for one source format.
pub trait CodecBackend {
    /// Registry format namespace this codec decodes, e.g. `"f3d"`.
    ///
    /// The sealed wrapper reports it as [`Codec::id`] and refuses any result
    /// whose primary format names another namespace.
    const FORMAT: FormatId;

    /// Findings this codec's own validator reports over its native
    /// namespace on a decoded document.
    ///
    /// The default reports nothing, for a codec that writes no native
    /// namespace or has no validator for it. The sealed wrapper exposes it as
    /// [`Codec::validate_native`], which the application runs after
    /// `validate_neutral`.
    ///
    /// `source` borrows the document's decode fidelity when available. `None`
    /// is supported for CADIR loaded without a sidecar. A present record can
    /// retain only a digest; validators must inspect its `data()` before
    /// comparing native metadata with source bytes and report skipped scopes.
    fn validate_native(
        _ctx: &DecodeContext<'_>,
        _token: NativeToken,
        _ir: &CadIr,
        _source: Option<&SourceFidelity>,
    ) -> Result<Vec<Finding>, CodecError> {
        Ok(Vec::new())
    }

    /// Replace source text while retaining codec-owned lexical constraints.
    fn repro_redactions(
        _token: NativeToken,
        _ir: &CadIr,
    ) -> Result<std::collections::BTreeMap<String, String>, CodecError> {
        Ok(std::collections::BTreeMap::new())
    }

    /// Judge, from a leading byte prefix, whether this codec applies.
    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError>;

    /// Whether the member names of a ZIP tell that it is a package of this
    /// format. The default suits a format that is no ZIP package, or that no
    /// member names tell.
    fn is_package(_members: &[&str]) -> bool {
        false
    }

    /// Whether one member of a ZIP tells that the ZIP is a package of this
    /// format. The registry asks this only where no codec knows the ZIP from
    /// its prefix or its member names. `start` is the first expanded bytes of
    /// the member, or `None` where the member cannot be read. The default
    /// suits a format that is no ZIP package, or that its member names tell.
    fn is_package_member(_name: &str, _start: Option<&[u8]>) -> bool {
        false
    }

    /// Judge the whole source, after the registry proved that the detection
    /// prefix holds every byte of it. The default judges it as a prefix.
    fn detect_whole_impl(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        self.detect_impl(ctx, input.view())
    }

    /// Enumerate the acquired root view's streams/segments without decoding
    /// geometry.
    ///
    /// Implemented by each codec; never called by the CLI or registry. The
    /// [`Codec::inspect`] wrapper acquires the root under the inspection's
    /// input limit and runs this under an internal context.
    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError>;

    /// Classify the acquired root view's dialects without full container
    /// inspection when the codec supports a lightweight header path.
    ///
    /// Defaults to [`Self::inspect_impl`].
    fn classify_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<Option<DialectLayers>, CodecError> {
        Ok(self.inspect_impl(ctx, root)?.dialects().cloned())
    }

    /// Decode the acquired root view, reporting incomplete or approximate
    /// transfer.
    ///
    /// Implemented by each codec; never called by the CLI or registry. The
    /// [`Codec::decode`] wrapper acquires the root and finalizes the
    /// context around this call.
    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError>;

    /// Records into `decoded` the codec digests (§3.1, Rule B) that this
    /// codec's writer compares a document with. The wrapper calls it on the
    /// result of [`Self::decode_impl`] where the decode records its content
    /// digest ([`ContentDigest::Record`]).
    fn record_codec_digests(
        &self,
        _ctx: &DecodeContext<'_>,
        _token: NativeToken,
        _decoded: &mut Decoded,
    ) -> Result<(), CodecError> {
        Ok(())
    }
}

mod sealed {
    /// Private bound for the blanket [`Codec`](super::Codec) implementation.
    pub trait Sealed {}
    impl<C: super::CodecBackend + ?Sized> Sealed for C {}
}

/// Public inspection and decoding entry points.
///
/// ```compile_fail
/// use cadmpeg_ir::codec::{
///     Codec, CodecBackend, Confidence, DecodeOptions, DecodeResult, Decoded, FormatId,
/// };
/// use cadmpeg_core::{CodecError, ReadSeek};
/// use cadmpeg_core::decode::{DecodeContext, View};
/// use cadmpeg_core::decode::InspectOptions;
/// use cadmpeg_ir::native::NativeToken;
/// use cadmpeg_ir::ContainerSummary;
///
/// struct Rogue;
/// impl CodecBackend for Rogue {
///     const FORMAT: FormatId = cadmpeg_ir::format_id!("rogue");
///     fn detect_impl(&self, _: &DecodeContext<'_>, _: View<'_>) -> Result<Confidence, CodecError> { Ok(Confidence::No) }
///     fn inspect_impl(&self, _: &DecodeContext<'_>, _: View<'_>)
///         -> Result<ContainerSummary, CodecError> { panic!("never runs") }
///     fn decode_impl(&self, _: &DecodeContext<'_>, _: NativeToken, _: View<'_>)
///         -> Result<Decoded, CodecError> { panic!("never runs") }
/// }
/// impl Codec for Rogue {
///     fn id(&self) -> FormatId { cadmpeg_ir::format_id!("rogue") }
///     fn native_token(&self) -> NativeToken { panic!("never runs") }
///     fn detect(&self, _: &DecodeContext<'_>, _: View<'_>) -> Result<Confidence, CodecError> { Ok(Confidence::No) }
///     fn is_package(&self, _: &[&str]) -> bool { false }
///     fn validate_native(&self, _: &DecodeContext<'_>, _: &cadmpeg_ir::CadIr, _: Option<&cadmpeg_ir::SourceFidelity>)
///         -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
///         Ok(Vec::new())
///     }
///     fn inspect(&self, _: &mut dyn ReadSeek, _: &InspectOptions)
///         -> Result<ContainerSummary, CodecError> { panic!("never runs") }
///     fn decode(&self, _: &mut dyn ReadSeek, _: &DecodeOptions)
///         -> Result<DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
///         panic!("never runs")
///     }
/// }
/// ```
pub trait Codec: sealed::Sealed {
    /// Registry format namespace, [`CodecBackend::FORMAT`].
    fn id(&self) -> FormatId;

    /// The token of this codec's own native namespace, for an entry point of
    /// the codec outside this trait. A backend method takes the token as an
    /// argument.
    fn native_token(&self) -> NativeToken;

    /// Judge, from a leading byte prefix, whether this codec applies.
    fn detect(&self, ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError>;

    /// Whether the member names of a ZIP tell a package of this format,
    /// [`CodecBackend::is_package`].
    fn is_package(&self, members: &[&str]) -> bool;

    /// Whether one member of a ZIP tells a package of this format,
    /// [`CodecBackend::is_package_member`].
    fn is_package_member(&self, name: &str, start: Option<&[u8]>) -> bool;

    /// Judge the whole source, [`CodecBackend::detect_whole_impl`].
    fn detect_whole(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError>;

    /// Findings this codec reports over its own native namespace,
    /// [`CodecBackend::validate_native`].
    fn validate_native(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        source: Option<&SourceFidelity>,
    ) -> Result<Vec<Finding>, CodecError>;

    /// Codec-owned lexical replacements for private reproduction fragments.
    fn repro_redactions(
        &self,
        ir: &CadIr,
    ) -> Result<std::collections::BTreeMap<String, String>, CodecError>;

    /// Inspects the source under its input and resource limits.
    fn inspect(
        &self,
        reader: &mut dyn ReadSeek,
        options: &InspectOptions,
    ) -> Result<ContainerSummary, CodecError>;

    /// Classifies the source's dialects under inspection options, using a
    /// lightweight header path when the codec provides one.
    fn classify_dialects(
        &self,
        reader: &mut dyn ReadSeek,
        options: &InspectOptions,
    ) -> Result<Option<DialectLayers>, CodecError>;

    /// Decodes the source under its input and resource limits.
    ///
    /// `options.strictness` refuses the completed decode with
    /// [`DecodeFailure::StrictRejected`] at the first loss it refuses. A
    /// decode at `Container` depth exempts [`Strictness::pinned`]. This gate
    /// owns the refusal predicate and the refusal class for every codec. A
    /// backend reports its losses with their strict floors and adds no strict
    /// gate of its own.
    fn decode(
        &self,
        reader: &mut dyn ReadSeek,
        options: &DecodeOptions,
    ) -> Result<DecodeResult, DecodeFailure>;

    /// Decodes an acquired root in the caller's detection session, under the
    /// session's policy and requested depth, and applies `strictness` as
    /// [`Self::decode`] does. `digest` says whether the result records its
    /// content digest.
    /// The caller finishes the session after this method returns.
    fn decode_with_context(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        strictness: &Strictness,
        digest: ContentDigest,
    ) -> Result<DecodeResult, DecodeFailure>;
}

impl<C: CodecBackend + ?Sized> Codec for C {
    fn id(&self) -> FormatId {
        C::FORMAT
    }

    fn native_token(&self) -> NativeToken {
        NativeToken::new(C::FORMAT)
    }

    fn detect(&self, ctx: &DecodeContext<'_>, prefix: View<'_>) -> Result<Confidence, CodecError> {
        self.detect_impl(ctx, prefix)
    }

    fn is_package(&self, members: &[&str]) -> bool {
        C::is_package(members)
    }

    fn is_package_member(&self, name: &str, start: Option<&[u8]>) -> bool {
        C::is_package_member(name, start)
    }

    fn detect_whole(
        &self,
        ctx: &DecodeContext<'_>,
        input: WholeInput<'_>,
    ) -> Result<Confidence, CodecError> {
        self.detect_whole_impl(ctx, input)
    }

    fn validate_native(
        &self,
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        source: Option<&SourceFidelity>,
    ) -> Result<Vec<Finding>, CodecError> {
        C::validate_native(ctx, self.native_token(), ir, source)
    }

    fn repro_redactions(
        &self,
        ir: &CadIr,
    ) -> Result<std::collections::BTreeMap<String, String>, CodecError> {
        C::repro_redactions(self.native_token(), ir)
    }

    fn inspect(
        &self,
        reader: &mut dyn ReadSeek,
        options: &InspectOptions,
    ) -> Result<ContainerSummary, CodecError> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy {
            limits: options.limits,
        };
        let (ctx, root) = DecodeContext::read_root(reader, &arena, &policy, DecodeDepth::Design)?;
        let result = self.inspect_impl(&ctx, root);
        ctx.finish_session()?;
        let result = result?;
        if result.format() != C::FORMAT.as_str() {
            return Err(CodecError::WrongFormat(format!(
                "codec {:?} inspected a {:?} container",
                C::FORMAT.as_str(),
                result.format()
            )));
        }
        Ok(result)
    }

    fn classify_dialects(
        &self,
        reader: &mut dyn ReadSeek,
        options: &InspectOptions,
    ) -> Result<Option<DialectLayers>, CodecError> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy {
            limits: options.limits,
        };
        let (ctx, root) = DecodeContext::read_root(reader, &arena, &policy, DecodeDepth::Design)?;
        let result = self.classify_impl(&ctx, root);
        ctx.finish_session()?;
        result
    }

    fn decode(
        &self,
        reader: &mut dyn ReadSeek,
        options: &DecodeOptions,
    ) -> Result<DecodeResult, DecodeFailure> {
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::read_root(reader, &arena, &options.policy, options.demand)?;
        let result =
            self.decode_with_context(&ctx, root, &options.strictness, ContentDigest::Record);
        ctx.finish_session()?;
        result
    }

    fn decode_with_context(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
        strictness: &Strictness,
        digest: ContentDigest,
    ) -> Result<DecodeResult, DecodeFailure> {
        let token = self.native_token();
        let arena = DecodeArena::new();
        let mut decoded = ctx.with_arena(&arena, |ctx| self.decode_impl(ctx, token, root))?;
        drop(arena);
        if digest == ContentDigest::Record {
            self.record_codec_digests(ctx, token, &mut decoded)?;
        }
        DecodeResult::from_decoded(ctx, decoded, C::FORMAT, strictness, digest)
    }
}

mod dropped;
pub mod member;
#[doc(hidden)]
pub mod taken_names;
#[doc(hidden)]
pub mod vertex_tolerance;
pub mod write;

#[cfg(test)]
mod tests;

fn recorded_scope(ir: &CadIr, delivered: ContentScope, requested: ContentScope) -> ContentScope {
    let with_process = delivered.with(ArenaClass::Process, true);
    let delivered = if with_process.unmet_requirement().is_none() {
        with_process
    } else {
        delivered
    };
    ArenaClass::ALL
        .into_iter()
        .rev()
        .fold(delivered, |scope, class| {
            let withdrawn = scope.with(class, false);
            if scope.holds(class)
                && !requested.holds(class)
                && ir.populated_arena(class).is_none()
                && withdrawn.unmet_requirement().is_none()
            {
                withdrawn
            } else {
                scope
            }
        })
}
