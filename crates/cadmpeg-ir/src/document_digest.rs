// SPDX-License-Identifier: Apache-2.0
//! The digests of a document, and the canonical JSON they are taken from.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::hash::digest::Sha256Digest;
use crate::hash::finite_json::admission::CanonicalAdmission;
use crate::hash::finite_json::CanonicalJsonError;
use crate::native::pretty::PrettyRecords;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, Spool};
use cadmpeg_core::CodecError;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::brep::SortedTopology;
use crate::document::{CadIr, SortedDesign, SortedModel, SortedProcess};
use crate::native::{Native, NativeConvertError, NativeRecord};
use crate::provenance::SourceMeta;
use crate::units::{CanonicalUnitsWire, Tolerances};
use crate::up_axis::UpAxis;

/// Hash canonical pretty JSON under the caller's depth limit.
pub fn canonical_json_sha256<T: Serialize + ?Sized>(
    ctx: &DecodeContext<'_>,
    value: &T,
) -> Result<String, DigestError> {
    canonical_json_digest(ctx, value).map(Into::into)
}

/// Returns the SHA-256 of the canonical JSON of `ir` (§2.5): the digest
/// `SourceFidelity::content_digest` records (§3.1, Rule B). `ir` is hashed in
/// the arena order it holds, so a document whose arenas are not sorted by id
/// hashes as one whose canonical JSON differs.
///
/// # Errors
///
/// `ir` has no canonical JSON: it holds a non-finite number, or it nests past
/// the depth `ctx` admits.
pub fn content_digest(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<Sha256Digest, DigestError> {
    canonical_json_digest_erased(ctx, &|serializer| {
        ir.serialize_pretty_erased(
            serializer,
            crate::hash::finite_json::admission::CanonicalAdmission::limited(
                ctx,
                "walk document digest",
            ),
        )
    })
}

/// Returns the [`Rendering`] of [`content_digest`], and the records of `ir`
/// past a bound of §2.5, found in the same walk. The walk restarts `spool`
/// and appends the canonical JSON to it. A refused walk returns what it
/// found before the refusal.
pub(crate) fn measured_content_digest(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    spool: Option<&dyn Spool>,
) -> (Result<Rendering, DigestError>, crate::past_bounds::Measured) {
    let (rendering, measured) = measured_rendering(
        CanonicalAdmission::limited(ctx, "walk document digest"),
        ir,
        spool,
    );
    (rendering.map_err(DigestError::from), measured)
}

pub(crate) fn measured_bounds(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> (Result<(), DigestError>, crate::past_bounds::Measured) {
    let admission = CanonicalAdmission::limited(ctx, "walk document digest");
    let (walked, measured) = crate::past_bounds::probe::probe(
        admission,
        crate::arena_records::probe::Floats::Refused,
        &|serializer| ir.serialize_pretty_erased(serializer, admission),
    );
    (walked.map_err(DigestError::from), measured)
}

pub(crate) fn spooled_canonical_json(
    ir: &CadIr,
    spool: &dyn Spool,
) -> Result<(Rendering, crate::past_bounds::Measured), CanonicalJsonError> {
    let (rendering, measured) =
        measured_rendering(CanonicalAdmission::unlimited(), ir, Some(spool));
    Ok((rendering?, measured))
}

fn measured_rendering(
    admission: CanonicalAdmission<'_, '_>,
    ir: &CadIr,
    spool: Option<&dyn Spool>,
) -> (
    Result<Rendering, CanonicalJsonError>,
    crate::past_bounds::Measured,
) {
    if let Some(spool) = spool {
        spool.restart();
    }
    let mut rendered = Rendered {
        sha: cadmpeg_core::digest_stream::Sha256Stream::new(),
        spool,
        batch: Vec::new(),
        in_flight: std::collections::VecDeque::new(),
    };
    let mut measure = crate::past_bounds::Measure::new(&mut rendered);
    let written = crate::hash::finite_json::write_json_erased(
        admission,
        crate::hash::finite_json::JsonFloats::Canonical,
        None,
        &mut measure,
        &|serializer| ir.serialize_pretty_erased(serializer, admission),
    );
    let measured = measure.finish();
    rendered.flush();
    (
        written.map(|()| Rendering(rendered.sha.finalize())),
        measured,
    )
}

/// The SHA-256 state after the canonical JSON of a document (§2.5).
///
/// A decode with a [`Spool`] returns the rendering it left in the spool
/// ([`crate::DecodeResult::rendering`]); a CADIR plan given both writes the
/// spooled bytes and does not render the document again.
#[derive(Clone)]
pub struct Rendering(Sha256);

impl Rendering {
    pub(crate) fn spooled(bytes: &[u8], spool: &dyn Spool) -> Self {
        spool.restart();
        spool.append(bytes);
        Self(Sha256::new_with_prefix(bytes))
    }

    /// The SHA-256 of the canonical JSON: the document's `content_digest`.
    #[must_use]
    pub fn content_digest(&self) -> Sha256Digest {
        Sha256Digest::from_bytes(self.0.clone().finalize().into())
    }

    /// The SHA-256 of the canonical JSON and the newline that ends a CADIR
    /// file.
    #[must_use]
    pub fn payload_digest(&self) -> Sha256Digest {
        let mut sha = self.0.clone();
        sha.update(b"\n");
        Sha256Digest::from_bytes(sha.finalize().into())
    }
}

impl PartialEq for Rendering {
    fn eq(&self, other: &Self) -> bool {
        self.content_digest() == other.content_digest()
    }
}

impl std::fmt::Debug for Rendering {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Rendering")
            .field(&self.content_digest())
            .finish()
    }
}

const SHARED_BATCH_BYTES: usize = 4 << 20;

/// Pass chunks at or above this size directly to the shared spool/digest
/// queues when the staging batch is empty, avoiding an extra copy.
const ZERO_COPY_PASS_THROUGH_BYTES: usize = 512 << 10;

/// Bounded ring of in-flight shared chunks eligible for zero-fault reuse once
/// both the digest thread and spool writer release their references.
const RENDERED_POOL_CHUNKS: usize = 8;

struct Rendered<'s> {
    sha: cadmpeg_core::digest_stream::Sha256Stream,
    spool: Option<&'s dyn Spool>,
    batch: Vec<u8>,
    in_flight: std::collections::VecDeque<std::sync::Arc<Vec<u8>>>,
}

impl Rendered<'_> {
    fn pop_recycled(&mut self, min_cap: usize) -> Option<Vec<u8>> {
        let pos = self
            .in_flight
            .iter()
            .position(|buf| std::sync::Arc::strong_count(buf) == 1 && buf.capacity() >= min_cap)?;
        let shared = self.in_flight.remove(pos)?;
        let mut buf = std::sync::Arc::try_unwrap(shared).ok()?;
        buf.clear();
        Some(buf)
    }

    fn emit_shared(&mut self, spool: &dyn Spool, buf: Vec<u8>) {
        if buf.is_empty() {
            return;
        }
        let poolable =
            buf.capacity() >= ZERO_COPY_PASS_THROUGH_BYTES && buf.capacity() <= SHARED_BATCH_BYTES;
        let shared = std::sync::Arc::new(buf);
        self.sha.update_shared(std::sync::Arc::clone(&shared));
        if poolable {
            if self.in_flight.len() >= RENDERED_POOL_CHUNKS {
                self.in_flight.pop_front();
            }
            self.in_flight.push_back(std::sync::Arc::clone(&shared));
        }
        spool.append_shared(shared);
    }

    fn flush(&mut self) {
        if let Some(spool) = self.spool {
            let full = std::mem::take(&mut self.batch);
            self.emit_shared(spool, full);
        }
        self.in_flight.clear();
    }
}

impl crate::past_bounds::Sink for Rendered<'_> {
    fn take(&mut self, mut bytes: &[u8]) {
        let Some(spool) = self.spool else {
            self.sha.update(bytes);
            return;
        };
        if bytes.is_empty() {
            return;
        }
        if self.batch.is_empty() && bytes.len() >= ZERO_COPY_PASS_THROUGH_BYTES {
            let buf = if bytes.len() <= SHARED_BATCH_BYTES {
                if let Some(mut recycled) = self.pop_recycled(bytes.len()) {
                    recycled.extend_from_slice(bytes);
                    recycled
                } else {
                    let mut fresh = Vec::with_capacity(SHARED_BATCH_BYTES);
                    fresh.extend_from_slice(bytes);
                    fresh
                }
            } else {
                bytes.to_vec()
            };
            self.emit_shared(spool, buf);
            return;
        }
        while !bytes.is_empty() {
            if self.batch.capacity() == 0 {
                self.batch = self
                    .pop_recycled(SHARED_BATCH_BYTES)
                    .unwrap_or_else(|| Vec::with_capacity(SHARED_BATCH_BYTES));
            }
            let Some(space) = SHARED_BATCH_BYTES.checked_sub(self.batch.len()) else {
                let full = std::mem::take(&mut self.batch);
                self.emit_shared(spool, full);
                continue;
            };
            let take = bytes.len().min(space);
            self.batch.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.batch.len() == SHARED_BATCH_BYTES {
                let full = std::mem::take(&mut self.batch);
                self.emit_shared(spool, full);
            }
        }
    }
}

pub(crate) fn probe_bounds(
    ir: &CadIr,
    floats: crate::arena_records::probe::Floats,
) -> Result<crate::past_bounds::Measured, CanonicalJsonError> {
    let admission = CanonicalAdmission::unlimited();
    let (walked, measured) = crate::past_bounds::probe::probe(admission, floats, &|serializer| {
        ir.serialize_pretty_erased(serializer, admission)
    });
    walked?;
    Ok(measured)
}

pub(crate) fn write_canonical_json_stream(
    ir: &CadIr,
    writer: &mut dyn std::io::Write,
) -> Result<(), CanonicalJsonError> {
    let admission = CanonicalAdmission::unlimited();
    crate::hash::finite_json::write_json_erased(
        admission,
        crate::hash::finite_json::JsonFloats::Canonical,
        None,
        writer,
        &|serializer| ir.serialize_pretty_erased(serializer, admission),
    )
}

/// Measures every record and outside value of `ir` past a bound of §2.5 in a
/// single unlimited-depth pass without computing a SHA-256 digest.
pub(crate) fn measure_document_bounds(
    ir: &CadIr,
) -> Result<crate::past_bounds::Measured, CanonicalJsonError> {
    let mut measure = crate::past_bounds::Measure::new(std::io::sink());
    let admission = CanonicalAdmission::unlimited();
    let written = crate::hash::finite_json::write_json_erased(
        admission,
        crate::hash::finite_json::JsonFloats::SerdeJson,
        None,
        &mut measure,
        &|serializer| ir.serialize_pretty_erased(serializer, admission),
    );
    let measured = measure.finish();
    written?;
    Ok(measured)
}

/// The canonical JSON of `ir`, with each record it holds past a bound of
/// §2.5. The walk admits every depth.
pub(crate) fn measured_canonical_json(
    ir: &CadIr,
) -> Result<(Vec<u8>, crate::past_bounds::Measured), CanonicalJsonError> {
    let mut bytes = Vec::new();
    let mut measure = crate::past_bounds::Measure::new(&mut bytes);
    let written = crate::hash::finite_json::write_json_erased(
        CanonicalAdmission::unlimited(),
        crate::hash::finite_json::JsonFloats::Canonical,
        None,
        &mut measure,
        &|serializer| ir.serialize_pretty_erased(serializer, CanonicalAdmission::unlimited()),
    );
    let measured = measure.finish();
    written?;
    Ok((bytes, measured))
}

impl CadIr {
    /// Serialize a finalized, identity-sorted view as pretty JSON.
    ///
    /// Serializes a [`finalize`](Self::finalize)d copy where an arena is out
    /// of order, so callers need not pre-sort.
    ///
    /// The text is written through the same finite adapter the digest uses, so
    /// a non-finite float is refused rather than written as `null`.
    ///
    /// §2.8 has serialization refuse no value of a checked type. A document
    /// that holds a non-finite float or nests past a bound of §2.5 is outside
    /// the `CadIr` type, so these refusals fall outside that rule. The CADIR
    /// encoder is the writer that drops what CADIR cannot hold (§3.4).
    ///
    /// # Errors
    ///
    /// [`CanonicalJsonError::NonFinite`] for a document holding a non-finite
    /// float, and [`CanonicalJsonError::PastBound`] for a document nesting
    /// past a bound of §2.5.
    pub fn to_canonical_json(&self) -> Result<String, CanonicalJsonError> {
        let canonical = if self.is_finalized() {
            std::borrow::Cow::Borrowed(self)
        } else {
            let mut sorted = self.clone();
            sorted.finalize();
            std::borrow::Cow::Owned(sorted)
        };
        let (bytes, measured) = crate::document_digest::measured_canonical_json(&canonical)?;
        let past = measured
            .records
            .iter()
            .map(|(place, bound)| {
                let at = canonical.record_at(place).map_or_else(
                    || "in a record".to_owned(),
                    |seed| format!("in record {} of arena {}", seed.id, seed.arena),
                );
                (at, *bound)
            })
            .chain(measured.outside.iter().map(|(outside, bound)| {
                (format!("outside every record ({})", outside.field), *bound)
            }))
            .next();
        if let Some((at, bound)) = past {
            return Err(CanonicalJsonError::PastBound { bound, at });
        }
        String::from_utf8(bytes).map_err(|error| {
            CanonicalJsonError::Serialize(<serde_json::Error as serde::ser::Error>::custom(error))
        })
    }
}

fn canonical_json_digest<T: Serialize + ?Sized>(
    ctx: &DecodeContext<'_>,
    value: &T,
) -> Result<Sha256Digest, DigestError> {
    canonical_json_digest_erased(ctx, &|serializer| value.serialize(serializer))
}

fn canonical_json_digest_erased(
    ctx: &DecodeContext<'_>,
    write: crate::hash::finite_json::ErasedSerialize<'_>,
) -> Result<Sha256Digest, DigestError> {
    let bytes = cadmpeg_core::finite_json::canonical_json_sha256_erased(
        Some((ctx, "walk document digest")),
        write,
    )
    .map_err(digest_error_from_finite)?;
    Ok(Sha256Digest::from_bytes(bytes))
}

fn digest_error_from_finite(error: cadmpeg_core::finite_json::FiniteJsonError) -> DigestError {
    match error {
        cadmpeg_core::finite_json::FiniteJsonError::Write(error) => DigestError::Write(error),
        other => DigestError::CanonicalJson(CanonicalJsonError::from(other)),
    }
}

/// A digest could not be computed.
///
/// A digested value can carry a raw `f64`. `serde_json` writes a non-finite one
/// as `null`, so the digest serializes through the same adapter the document
/// write route uses, which refuses it instead: see [`CanonicalJsonError`].
#[derive(Debug, thiserror::Error)]
pub enum DigestError {
    /// A record the unknown arena cannot state.
    #[error(transparent)]
    Record(#[from] NativeConvertError),
    /// The document has no canonical JSON.
    #[error(transparent)]
    CanonicalJson(#[from] CanonicalJsonError),
    /// The digest sink refused a byte.
    #[error("digest sink: {0}")]
    Write(std::io::Error),
}

impl From<DigestError> for cadmpeg_core::CodecError {
    fn from(error: DigestError) -> Self {
        match error {
            DigestError::Record(error) => error.into(),
            DigestError::CanonicalJson(CanonicalJsonError::Resource(error)) => error,
            error => Self::Malformed(error.to_string()),
        }
    }
}

/// Returns the machine-local content digest of `ir` as seen by the `format`
/// codec: the digest a codec compares between two documents it holds, or
/// records among its codec digests (§3.1, Rule B) before the decode wrapper
/// sets `scope`.
///
/// Covers the document in canonical arena order, without `scope` and `repro`,
/// with the `format` unknown arena reduced to identities and links and
/// `source_image_id` excluded. Retained source bytes never reach the digest.
/// `source` states the metadata to include, including metadata not assigned
/// to `ir` yet. Normalization, ordering, serialization and hashing use `ctx`.
///
/// Bitwise SHA-256: not portable across platforms (libm last-place drift) and
/// not tolerance-aware (tolerant equality is not transitive).
pub fn document_local_sha256(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    source: Option<&SourceMeta>,
    format: &str,
    source_image_id: &str,
) -> Result<String, CodecError> {
    document_local_sha256_without_carried(ctx, ir, source, format, source_image_id, &[])
}

/// [`document_local_sha256`] with the `format` native arenas named in
/// `carried` left out.
///
/// An encoder that handles those native arenas itself, writing or refusing
/// each of their edits, records and compares this digest, so every other edit
/// changes the digest.
pub fn document_local_sha256_without_carried(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    source: Option<&SourceMeta>,
    format: &str,
    source_image_id: &str,
    carried: &[&str],
) -> Result<String, CodecError> {
    let unknowns = reduced_unknowns(ctx, ir, format, source_image_id)?;
    let document = NormalizedDocument {
        ir_version: ir.ir_version(),
        fragment: ir.fragment,
        source: source.cloned(),
        units: CanonicalUnitsWire::default(),
        tolerances: &ir.tolerances,
        up_axis: ir.up_axis,
        geometry: ir.geometry.sorted(),
        model: ir.model.sorted(),
        design: ir.design.sorted(),
        process: ir.process.sorted(),
        native: normalized_native(ctx, &ir.native, format, &unknowns, carried),
    };
    match canonical_json_sha256(ctx, &document) {
        Ok(digest) => Ok(digest),
        Err(error) => {
            if let Some(limit) = ctx.resource_refusal() {
                Err(limit.into())
            } else {
                Err(error.into())
            }
        }
    }
}

fn reduced_unknowns(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    format: &str,
    source_image_id: &str,
) -> Result<Vec<NativeRecord>, CodecError> {
    let mut reduced = Vec::new();
    if let Some(namespace) = ir.native.namespace_any(format) {
        if let Some(records) = namespace.arenas().get("unknowns") {
            for record in records {
                let normalized = record.digest_unknown(ctx)?;

                if record.id() == source_image_id {
                    continue;
                }
                reduced.push(normalized);
            }
        }
    }
    reduced.sort_by(|left, right| left.id().cmp(right.id()));
    Ok(reduced)
}

/// A document as the semantic digest sees it.
///
/// Mirrors [`CadIr`]'s serialized shape field for field, borrowing what it can,
/// except `scope`: decoders take this digest before the decode wrapper
/// records the scope. `process` is included, empty or not, because it is part
/// of the document the canonical JSON hashes.
#[derive(Serialize)]
struct NormalizedDocument<'a, 'input> {
    ir_version: &'a str,
    fragment: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<SourceMeta>,
    units: CanonicalUnitsWire,
    tolerances: &'a Tolerances,
    #[serde(skip_serializing_if = "Option::is_none")]
    up_axis: Option<UpAxis>,
    geometry: SortedTopology<'a>,
    model: SortedModel<'a>,
    design: SortedDesign<'a>,
    process: SortedProcess<'a>,
    native: BTreeMap<&'a str, BTreeMap<&'a str, PrettyRecords<'a, 'input>>>,
}

fn normalized_native<'a, 'input>(
    ctx: &'a DecodeContext<'input>,
    native: &'a Native,
    format: &'a str,
    unknowns: &'a [NativeRecord],
    carried: &[&str],
) -> BTreeMap<&'a str, BTreeMap<&'a str, PrettyRecords<'a, 'input>>> {
    let wrap = |records: &'a [NativeRecord]| PrettyRecords {
        ctx: Some(ctx),
        records,
    };
    let mut namespaces = BTreeMap::new();
    for (name, namespace) in &native.0 {
        let mut arenas = BTreeMap::new();
        for (arena, records) in namespace.arenas() {
            if name == format && (arena == "unknowns" || carried.contains(&arena.as_str())) {
                continue;
            }
            arenas.insert(arena.as_str(), wrap(records));
        }
        if name == format {
            arenas.insert("unknowns", wrap(unknowns));
        }
        namespaces.insert(name.as_str(), arenas);
    }
    namespaces
        .entry(format)
        .or_insert_with(|| BTreeMap::from([("unknowns", wrap(unknowns))]));
    namespaces
}

#[cfg(test)]
mod tests {

    use super::{canonical_json_sha256, document_local_sha256, DigestError};
    use crate::document::CadIr;
    use crate::examples::unit_cube;
    use crate::hash::finite_json::CanonicalJsonError;
    use crate::hash::sha256_hex;
    use crate::ids::UnknownId;
    use crate::native::unknown::UnknownRecord;
    use crate::native::{Native, NativeRecord};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;

    #[test]
    fn process_programs_and_publications_change_both_digests() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_core::text::NonBlankString;

        use crate::design::configuration::Publication;
        use crate::design::program::{ParameterProgram, ProgramBody};
        use crate::design::selection::{PickTarget, Picked};
        use crate::test_support::design;

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let local = |ir: &CadIr| {
            document_local_sha256(&ctx, ir, None, "test", "test:file:source#0").unwrap()
        };
        let content = |ir: &CadIr| {
            crate::document_digest::content_digest(&ctx, ir)
                .unwrap()
                .to_string()
        };
        let base = crate::test_support::process::document();
        let base_local = local(&base);
        let base_content = content(&base);

        let mut process = base.clone();
        process.process.setups.clear();
        assert_ne!(local(&process), base_local);
        assert_ne!(content(&process), base_content);

        let mut programs = base.clone();
        programs.design.programs.push(ParameterProgram::new(
            design::id("program", "relations"),
            design::id("definition", "part"),
            ProgramBody::Neutral(Vec::new()),
        ));
        assert_ne!(local(&programs), base_local);
        assert_ne!(content(&programs), base_content);

        let mut publications = base.clone();
        publications.design.publications.push(Publication {
            target: Some(Picked::new(PickTarget::Native { within: None })),
            ..Publication::new(
                design::id("publication", "entry"),
                design::id("definition", "part"),
                NonBlankString::new("entry").unwrap(),
            )
        });
        assert_ne!(local(&publications), base_local);
        assert_ne!(content(&publications), base_content);
        ctx.finish_session().unwrap();
    }

    #[test]
    fn canonical_json_sha256_matches_json_larger_than_the_buffer() {
        let value: Vec<String> = (0..6_000).map(|index| format!("entry-{index}")).collect();
        let json = crate::hash::finite_json::to_canonical_json_string(&value).unwrap();
        assert!(json.len() > cadmpeg_core::finite_json::DIGEST_BUFFER_BYTES);
        assert_eq!(
            canonical_json_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &value
            )
            .unwrap(),
            crate::hash::sha256_hex(json.as_bytes())
        );
    }

    #[test]
    fn a_non_finite_float_has_no_digest() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let Err(DigestError::CanonicalJson(CanonicalJsonError::NonFinite { value: refused })) =
                canonical_json_sha256(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    &value,
                )
            else {
                panic!("a non-finite float must have no canonical JSON");
            };
            assert_eq!(refused.is_nan(), value.is_nan());
            assert_eq!(refused.is_infinite(), value.is_infinite());
        }
    }

    #[test]
    fn a_nested_non_finite_float_has_no_digest() {
        let nested = cadmpeg_core::json!({ "outer": [{ "inner": 1.0 }] });
        assert!(canonical_json_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &nested
        )
        .is_ok());
        let nested = vec![Some(vec![(1.0f64, f64::NAN)])];
        assert!(matches!(
            canonical_json_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &nested
            ),
            Err(DigestError::CanonicalJson(
                CanonicalJsonError::NonFinite { .. }
            ))
        ));
    }

    fn pinned_record() -> NativeRecord {
        let serde_json::Value::Object(fields) = cadmpeg_core::json!({
            "zeta": null,
            "alpha": [-1, 0, 1.5, 2.0, 1e10, 1e-7],
            "beta": {
                "nested": {"deep": [true, false]},
                "empty_array": [],
                "empty_object": {}
            },
            "escaped": "quote\" backslash\\ slash/ newline\n tab\t bell\u{7} accent é",
            "gamma": 9_007_199_254_740_993_u64,
            "delta": -9_007_199_254_740_993_i64
        }) else {
            panic!("the pinned record literal is a JSON object");
        };
        NativeRecord::new(
            crate::ids::Identity::new("pin:test:record#0").expect("valid identity"),
            fields,
        )
        .expect("valid native identity")
    }

    fn pinned_native() -> Native {
        let mut native = Native::default();
        let namespace = native.namespace_any_mut(crate::codec_id!("pin"));
        namespace.arenas_mut().insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![pinned_record()],
        );
        native
    }

    #[test]
    fn pins_pretty_printed_native_arena_bytes() {
        let expected = r#"{
  "pin": {
    "records": [
      {
        "id": "pin:test:record#0",
        "alpha": [
          -1,
          0,
          1.5,
          2.0,
          10000000000.0,
          1e-7
        ],
        "beta": {
          "empty_array": [],
          "empty_object": {},
          "nested": {
            "deep": [
              true,
              false
            ]
          }
        },
        "delta": -9007199254740993,
        "escaped": "quote\" backslash\\ slash/ newline\n tab\t bell\u0007 accent é",
        "gamma": 9007199254740993,
        "zeta": null
      }
    ]
  }
}"#;
        assert_eq!(json::to_string_pretty(&pinned_native()).unwrap(), expected);
    }

    #[test]
    fn pins_native_arena_digest() {
        assert_eq!(
            canonical_json_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &pinned_native()
            )
            .unwrap(),
            "7249c236a39ac27b8614a9ef11d6b1e1c416e1242d909e6d0e94a96c1d6507d4"
        );
    }

    fn pinned_unknown(id: &str, links: &[&str]) -> NativeRecord {
        NativeRecord::from(&crate::NativeUnknownRecord {
            links: links
                .iter()
                .map(|link| crate::ids::Identity::new(*link).expect("valid fixture link"))
                .collect(),
            ..crate::NativeUnknownRecord::new(UnknownId::mint(id).expect("valid fixture identity"))
        })
    }

    fn pinned_document() -> CadIr {
        let mut ir = CadIr::empty();
        ir.native = pinned_native();
        let namespace = ir.native.namespace_any_mut(crate::codec_id!("pin"));
        namespace.arenas_mut().insert(
            cadmpeg_core::nonblank_literal!("unknowns"),
            vec![
                pinned_unknown("pin:test:source-image#0", &[]),
                pinned_unknown(
                    "pin:test:unknown#0",
                    &["pin:test:record#0", "pin:test:unknown#1"],
                ),
            ],
        );
        ir.finalize();
        ir
    }

    fn pinned_document_with_unknown(fields: serde_json::Map<String, serde_json::Value>) -> CadIr {
        let mut ir = pinned_document();
        ir.native
            .namespace_any_mut(crate::codec_id!("pin"))
            .arenas_mut()
            .insert(
                cadmpeg_core::nonblank_literal!("unknowns"),
                vec![NativeRecord::new(
                    crate::ids::Identity::new("pin:model:record#0").expect("valid identity"),
                    fields,
                )
                .expect("valid native identity")],
            );
        ir.finalize();
        ir
    }

    #[test]
    fn an_unreadable_unknown_arena_has_no_digest() {
        let source_image = "pin:test:source-image#0";
        let absent = document_local_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &pinned_document(),
            pinned_document().source.as_ref(),
            "pin",
            source_image,
        )
        .unwrap();

        let mut readable_fields = serde_json::Map::new();
        readable_fields.insert("links".into(), cadmpeg_core::json!([]));
        let readable_ir = pinned_document_with_unknown(readable_fields);
        let readable = document_local_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &readable_ir,
            readable_ir.source.as_ref(),
            "pin",
            source_image,
        )
        .unwrap();
        assert_ne!(readable, absent);

        let mut unreadable_fields = serde_json::Map::new();
        unreadable_fields.insert("links".into(), cadmpeg_core::json!(7));
        let unreadable = pinned_document_with_unknown(unreadable_fields);
        assert!(document_local_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &unreadable,
            unreadable.source.as_ref(),
            "pin",
            source_image
        )
        .is_err());
        assert!(document_local_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &unreadable,
            unreadable.source.as_ref(),
            "pin",
            source_image
        )
        .is_err());

        let serde_json::Value::Object(source_fields) = cadmpeg_core::json!({
            "links": [], "offset": 4096, "byte_len": 12,
            "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
            "data": "AQID"
        }) else {
            panic!("object fixture")
        };
        let raw_source = pinned_document_with_unknown(source_fields);
        assert!(document_local_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &raw_source,
            raw_source.source.as_ref(),
            "pin",
            source_image
        )
        .is_err());
    }

    #[test]
    fn pins_document_digests() {
        let ir = pinned_document();
        assert_eq!(
            canonical_json_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &ir
            )
            .unwrap(),
            "2aa1fabd2539372db7994cc1d5f16179c6019c3dbf27f6417f271f1937719925"
        );
        assert_eq!(
            document_local_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &ir,
                ir.source.as_ref(),
                "pin",
                "pin:test:source-image#0"
            )
            .unwrap(),
            "cd5af94cc6deed731fcc012e554c5baae809f8ea7c821d56b853acdcbe7d121e"
        );
    }

    #[test]
    fn document_digest_retains_only_the_completed_hexadecimal_text() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let ir = pinned_document_with_source();
        let expected = cloned_local_digest(&ir, "pin", "pin:test:source-image#0");
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 64;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let actual = document_local_sha256(
            &ctx,
            &ir,
            ir.source.as_ref(),
            "pin",
            "pin:test:source-image#0",
        )
        .unwrap();
        assert_eq!(actual, expected);
        ctx.finish_session().unwrap();
    }

    fn pinned_document_with_source() -> CadIr {
        let mut ir = pinned_document();
        ir.source = Some(crate::provenance::SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(
                cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                    "pin:test"
                )),
            ),
            [(
                cadmpeg_core::nonblank_literal!("file_size"),
                "4096".to_owned(),
            )]
            .into_iter()
            .collect(),
        ));
        ir
    }

    /// Pins normalization over source metadata: every attribute is kept.
    ///
    /// The pin covers the canonical JSON of the normalized document, in which
    /// the source block reads
    ///
    /// ```text
    ///   "source": {
    ///     "identity": {
    ///       "kind": "classified",
    ///       "dialects": {
    ///         "primary": {
    ///           "dialect": "pin:test",
    ///           "declared": {},
    ///           "admission": {"kind": "admitted"}
    ///         },
    ///         "extra": []
    ///       }
    ///     },
    ///     "attributes": {
    ///       "file_size": "4096"
    ///     }
    ///   },
    /// ```
    ///
    /// The identity states the format once, in the dialect id its classified
    /// payload carries. The other
    /// pinned documents carry no source metadata, so their normalized form still
    /// elides the whole `source` member.
    #[test]
    fn pins_document_digest_over_source_metadata() {
        let ir = pinned_document_with_source();
        let independently_normalized = cloned_local_digest(&ir, "pin", "pin:test:source-image#0");
        assert_eq!(
            independently_normalized,
            "ae9bfe7422301a96c2b048d16c7d4428b191f3e16dddf5b4db4d6b41383e5ee1"
        );
        assert_eq!(
            document_local_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &ir,
                ir.source.as_ref(),
                "pin",
                "pin:test:source-image#0"
            )
            .unwrap(),
            independently_normalized
        );
    }

    #[test]
    fn local_source_digest_matches_an_assigned_source_without_cloning_the_document() {
        let mut ir = pinned_document_with_source();
        let source = ir.source.take().expect("fixture carries source metadata");

        assert_eq!(
            document_local_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &ir,
                Some(&source),
                "pin",
                "pin:test:source-image#0"
            )
            .unwrap(),
            document_local_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &pinned_document_with_source(),
                pinned_document_with_source().source.as_ref(),
                "pin",
                "pin:test:source-image#0"
            )
            .unwrap()
        );
    }

    #[test]
    fn round_tripped_document_hashes_identically() {
        let ir = pinned_document();
        let json = ir.to_canonical_json().unwrap();
        let mut reparsed = CadIr::from_json(&json).unwrap();
        reparsed.finalize();
        assert_eq!(
            canonical_json_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &ir
            )
            .unwrap(),
            canonical_json_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &reparsed
            )
            .unwrap()
        );
        assert_eq!(ir.to_canonical_json().unwrap(), json);
    }

    fn cloned_local_digest(ir: &CadIr, format: &str, source_image_id: &str) -> String {
        let mut normalized = ir.clone();
        normalized.finalize();
        let unknowns = ir
            .native_unknowns(format)
            .expect("the normalization fixture has admitted product unknowns")
            .into_iter()
            .filter(|record| record.id.as_str() != source_image_id)
            .collect::<Vec<_>>();
        normalized
            .set_native_unknowns(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                format,
                &unknowns,
            )
            .unwrap();
        let text = normalized.to_canonical_json().unwrap();
        let start = text
            .find("\n  \"scope\": {")
            .expect("the document records its scope");
        let end = start
            + text[start..]
                .find("\n  },")
                .expect("the scope object closes")
            + 5;
        crate::hash::sha256_hex(format!("{}{}", &text[..start], &text[end..]).as_bytes())
    }

    fn local_digest_fixture_with_source_image(
        source_image: UnknownRecord,
    ) -> (CadIr, crate::SourceFidelity) {
        let mut ir = unit_cube().expect("valid unit cube fixture");
        ir.geometry.faces.reverse();
        ir.geometry.surfaces.reverse();
        ir.source = Some(crate::SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(
                cadmpeg_core::dialect::DialectMatch::admitted(cadmpeg_core::dialect_id!(
                    "synthetic:test"
                )),
            ),
            [(
                cadmpeg_core::nonblank_literal!("active_brep"),
                "body#0".to_owned(),
            )]
            .into_iter()
            .collect(),
        ));
        let body_id = ir.geometry.bodies[0].id.as_str().to_owned();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("test context");
        let mut source_fidelity =
            crate::SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(&[]));
        source_fidelity
            .attach_native_unknown_records(
                &mut ir,
                "synthetic",
                [
                    source_image,
                    UnknownRecord::retained(
                        UnknownId::mint("synthetic:model:record#1").expect("valid identity"),
                        8,
                        vec![4, 5],
                        vec![body_id],
                    ),
                ]
                .into(),
                &ctx,
            )
            .unwrap();
        let namespace = ir.native.namespace_any_mut(crate::codec_id!("other"));
        namespace.arenas_mut().insert(
            cadmpeg_core::nonblank_literal!("records"),
            vec![NativeRecord::new(
                crate::ids::Identity::new("other:test:record#0").expect("valid identity"),
                serde_json::Map::new(),
            )
            .expect("valid native identity")],
        );
        (ir, source_fidelity)
    }

    fn local_digest_fixture() -> (CadIr, crate::SourceFidelity) {
        local_digest_fixture_with_source_image(UnknownRecord::retained(
            UnknownId::mint("synthetic:file:source-image#0").expect("valid identity"),
            0,
            vec![1, 2, 3],
            Vec::new(),
        ))
    }

    #[test]
    fn document_local_sha256_matches_the_cloned_normalization() {
        let (ir, _source_fidelity) = local_digest_fixture();
        let source_image = "synthetic:file:source-image#0";
        assert_eq!(
            document_local_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &ir,
                ir.source.as_ref(),
                "synthetic",
                source_image
            )
            .unwrap(),
            cloned_local_digest(&ir, "synthetic", source_image)
        );
        assert_eq!(
            document_local_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &ir,
                ir.source.as_ref(),
                "absent",
                source_image
            )
            .unwrap(),
            cloned_local_digest(&ir, "absent", source_image)
        );
    }

    #[test]
    fn document_local_sha256_ignores_retained_bytes() {
        let source_image = "synthetic:file:source-image#0";
        let (ir, _source_fidelity) = local_digest_fixture();
        let hash = document_local_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ir,
            ir.source.as_ref(),
            "synthetic",
            source_image,
        )
        .unwrap();

        let (repacked, _source_fidelity) =
            local_digest_fixture_with_source_image(UnknownRecord::retained(
                UnknownId::mint(source_image).expect("valid identity"),
                4,
                vec![9],
                vec![ir.geometry.bodies[0].id.as_str().to_owned()],
            ));
        assert_eq!(
            document_local_sha256(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &repacked,
                repacked.source.as_ref(),
                "synthetic",
                source_image
            )
            .unwrap(),
            hash
        );
    }
    #[test]
    fn procedural_digest_indexes_thousands_of_owners_with_linear_work() {
        use crate::geometry::procedural_curves::ProceduralCurveDefinition;
        use crate::geometry::{Curve, CurveGeometry, ProceduralCurve};
        use crate::ids::{CurveId, ProceduralCurveId};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let mut ir = CadIr::empty();
        for index in 0..4096 {
            let construction =
                ProceduralCurveId::mint(format!("test:model:construction#{index:04}")).unwrap();
            ir.geometry.curves.push(Curve::new(
                CurveId::mint(format!("test:model:curve#{index:04}")).unwrap(),
                CurveGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
            ));
            ir.geometry.procedural_curves.push(ProceduralCurve::new(
                construction,
                ProceduralCurveDefinition::Exact { cache: None },
            ));
        }
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let digest =
            document_local_sha256(&ctx, &ir, None, "test", "test:model:unknown#source").unwrap();
        ctx.finish_session().unwrap();
        ir.geometry.curves.reverse();
        ir.geometry.procedural_curves.reverse();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        assert_eq!(
            digest,
            document_local_sha256(&ctx, &ir, None, "test", "test:model:unknown#source").unwrap()
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn procedural_digest_still_rejects_orphan_and_ambiguous_owners() {
        use crate::geometry::procedural_curves::ProceduralCurveDefinition;
        use crate::geometry::{Curve, CurveGeometry, ProceduralCurve};
        use crate::ids::{CurveId, ProceduralCurveId};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        for count in [0, 2, 3] {
            let mut ir = CadIr::empty();
            let construction = ProceduralCurveId::mint("test:model:construction#one").unwrap();
            ir.geometry.procedural_curves.push(ProceduralCurve::new(
                construction.clone(),
                ProceduralCurveDefinition::Exact { cache: None },
            ));
            for index in 0..count {
                ir.geometry.curves.push(Curve::new(
                    CurveId::mint(format!("test:model:curve#{index}")).unwrap(),
                    CurveGeometry::Procedural {
                        construction: construction.clone(),
                        cache: None,
                    },
                ));
            }
            let arena = DecodeArena::new();
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
            assert!(
                matches!(document_local_sha256(&ctx, &ir, None, "test", "test:model:unknown#source"), Err(CodecError::Malformed(message)) if message.contains("no unique owning curve"))
            );
        }
    }

    #[test]
    fn document_digest_refuses_at_the_depth_limit() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
        let ir = pinned_document_with_source();
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let error = document_local_sha256(
            &ctx,
            &ir,
            ir.source.as_ref(),
            "pin",
            "pin:test:source-image#0",
        )
        .unwrap_err();
        let CodecError::ResourceLimit(original) = error else {
            panic!("digest refusal must stay outside serde");
        };
        assert_eq!(original.dimension, ResourceDimension::RecursionDepth);
        assert!(
            matches!(ctx.finish_session(), Err(CodecError::ResourceLimit(limit)) if limit == original)
        );
    }

    fn native_document() -> CadIr {
        let mut deep = serde_json::Value::from(-0.0);
        for _ in 0..140 {
            deep = serde_json::Value::Array(vec![deep]);
        }
        let serde_json::Value::Object(fields) = cadmpeg_core::json!({
            "deep": deep,
            "zero": -0.0,
            "spelled": "-0.0",
            "text": "\u{e9}\"\\\n",
        }) else {
            panic!("the record literal is a JSON object");
        };
        let deep = NativeRecord::new(
            crate::ids::Identity::new("pin:test:record#1").expect("valid identity"),
            fields,
        )
        .expect("valid native identity");
        let mut ir = unit_cube().expect("the example builds");
        ir.native = pinned_native();
        ir.native
            .namespace_any_mut(crate::codec_id!("pin"))
            .arenas_mut()
            .get_mut("records")
            .expect("pinned arena")
            .push(deep);
        ir.finalize();
        ir
    }

    fn parsed_canonical_json(ir: &CadIr) -> (Vec<u8>, crate::past_bounds::Measured) {
        let mut bytes = Vec::new();
        let mut measure = crate::past_bounds::Measure::new(&mut bytes);
        crate::hash::finite_json::write_json_erased(
            super::CanonicalAdmission::unlimited(),
            crate::hash::finite_json::JsonFloats::Canonical,
            None,
            &mut measure,
            &|serializer| ir.serialize_erased(serializer),
        )
        .expect("the document has canonical JSON");
        let measured = measure.finish();
        (bytes, measured)
    }

    #[test]
    fn stored_native_text_writes_the_bytes_of_its_parse() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
        let ir = native_document();
        let (parsed, parsed_measured) = parsed_canonical_json(&ir);
        let (stored, stored_measured) = crate::document_digest::measured_canonical_json(&ir)
            .expect("the document has canonical JSON");
        assert_eq!(String::from_utf8(stored), String::from_utf8(parsed.clone()));
        assert_eq!(stored_measured.records, parsed_measured.records);
        assert_eq!(stored_measured.outside, parsed_measured.outside);
        assert_eq!(stored_measured.records.len(), 1);

        let arena = DecodeArena::new();
        let policy = DecodePolicy {
            limits: ResourceLimits {
                max_recursion_depth: crate::bounds::DIGEST_WALK_DEPTH,
                ..DecodePolicy::service().limits
            },
        };
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let (digest, measured) = crate::document_digest::measured_content_digest(&ctx, &ir, None);
        assert_eq!(
            digest
                .expect("the walk admits the document")
                .content_digest()
                .to_string(),
            sha256_hex(&parsed)
        );
        assert_eq!(measured.records, parsed_measured.records);
        assert_eq!(
            crate::document_digest::content_digest(&ctx, &ir)
                .unwrap()
                .to_string(),
            sha256_hex(&parsed)
        );
    }

    #[test]
    fn stored_native_text_is_refused_where_its_parse_is_refused() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceLimits};
        let ir = native_document();
        for depth in [16, 64, 128] {
            let arena = DecodeArena::new();
            let policy = DecodePolicy {
                limits: ResourceLimits {
                    max_recursion_depth: depth,
                    ..DecodePolicy::service().limits
                },
            };
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let (digest, measured) =
                crate::document_digest::measured_content_digest(&ctx, &ir, None);
            assert!(digest.is_err(), "depth {depth} admits the document");
            let parsed_arena = DecodeArena::new();
            let (parsed_ctx, _) =
                DecodeContext::from_root_bytes(&[], &parsed_arena, &policy).unwrap();
            let mut bytes = Vec::new();
            let mut measure = crate::past_bounds::Measure::new(&mut bytes);
            let written = crate::hash::finite_json::write_json_erased(
                super::CanonicalAdmission::limited(&parsed_ctx, "walk document digest"),
                crate::hash::finite_json::JsonFloats::Canonical,
                None,
                &mut measure,
                &|serializer| ir.serialize_erased(serializer),
            );
            let parsed_measured = measure.finish();
            assert!(written.is_err());
            assert_eq!(measured.records, parsed_measured.records, "depth {depth}");
            assert_eq!(measured.outside, parsed_measured.outside, "depth {depth}");
        }
    }

    #[test]
    fn parallel_digest_native_arena_matches_canonical_pretty_json() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
        let mut ir = CadIr::empty();
        let mut records = Vec::with_capacity(600);
        for i in 0..600_usize {
            let id = format!("test:scope:item#{i:04}");
            let json = format!("{{\"id\":\"{id}\",\"seq\":{i},\"zero\":-0.0}}");
            records.push(NativeRecord::from_canonical_flat(&ctx, &id, json, 1).unwrap());
        }
        ir.native
            .namespace_any_mut(crate::codec_id!("test"))
            .set_arena_records("items", records)
            .unwrap();
        ir.set_native_unknowns(&ctx, "test", &[]).unwrap();
        ir.finalize();
        let digest_fast =
            document_local_sha256(&ctx, &ir, None, "test", "test:file:source#0").unwrap();
        assert_eq!(
            digest_fast,
            cloned_local_digest(&ir, "test", "test:file:source#0")
        );
    }

    #[test]
    fn a_native_arena_formatted_on_workers_places_its_records_past_the_bound() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 1024;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let deep = crate::bounds::MAX_DOCUMENT_DEPTH - 4;
        let records = (0..1500_usize)
            .map(|at| {
                let id = format!("test:scope:item#{at:04}");
                let value = if at == 1100 {
                    format!("{}{}", "[".repeat(deep), "]".repeat(deep))
                } else {
                    at.to_string()
                };
                let json = format!("{{\"id\":\"{id}\",\"x\":{value}}}");
                let depth = crate::bounds::text_depth(&json);
                NativeRecord::from_canonical_flat(&ctx, &id, json, depth).unwrap()
            })
            .collect();
        let mut ir = CadIr::empty();
        ir.native
            .namespace_any_mut(crate::codec_id!("test"))
            .set_arena_records("items", records)
            .unwrap();
        ir.finalize();
        let (digest, measured) = crate::document_digest::measured_content_digest(&ctx, &ir, None);
        digest.unwrap();
        let (walked, probed) = crate::document_digest::measured_bounds(&ctx, &ir);
        walked.unwrap();
        assert_eq!(measured.records, probed.records);
        assert_eq!(measured.outside, probed.outside);
        assert_eq!(
            measured.records.into_iter().collect::<Vec<_>>(),
            [(
                crate::past_bounds::Place::Native {
                    codec: "test".to_owned(),
                    arena: "items".to_owned(),
                    index: 1100,
                },
                crate::bounds::Bound::Document
            )]
        );
        assert!(measured.outside.is_empty(), "{:?}", measured.outside);
    }

    #[test]
    fn digest_walk_measures_native_record_depth_from_its_text() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 1024;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let id = "test:scope:item#0";
        let stated_depth = crate::bounds::MAX_DOCUMENT_DEPTH;
        let record = NativeRecord::from_canonical_flat(
            &ctx,
            id,
            format!("{{\"id\":\"{id}\",\"seq\":[1]}}"),
            stated_depth,
        )
        .unwrap();
        let mut ir = CadIr::empty();
        ir.native
            .namespace_any_mut(crate::codec_id!("test"))
            .set_arena_records("items", vec![record])
            .unwrap();
        ir.finalize();
        let (digest, measured) = crate::document_digest::measured_content_digest(&ctx, &ir, None);
        digest.unwrap();
        assert!(measured.records.is_empty(), "{:?}", measured.records);
        assert!(measured.outside.is_empty(), "{:?}", measured.outside);
    }

    #[test]
    fn chunked_canonical_json_and_sidecar_byte_identical_to_serial() {
        use crate::annotations::AnnotationBuilder;
        use crate::source_fidelity::{DecodeSidecar, RetainedSourceRecord, SourceFidelity};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, Spool};

        #[derive(Debug, Default)]
        struct Buffer(std::sync::Mutex<Vec<u8>>);
        impl Spool for Buffer {
            fn restart(&self) {
                self.0.lock().unwrap().clear();
            }
            fn append(&self, bytes: &[u8]) {
                self.0.lock().unwrap().extend_from_slice(bytes);
            }
        }

        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 1024;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();

        let mut ir = CadIr::empty();
        for i in 0..1600_usize {
            ir.geometry.points.push(crate::topology::Point::new(
                format!("test:model:pt#{i}").try_into().unwrap(),
                crate::scalar::FinitePoint3::new(crate::math::Point3::new(
                    f64::from(u32::try_from(i).unwrap()) * 0.25,
                    -0.0,
                    1.5,
                ))
                .unwrap(),
                None,
            ));
        }
        let mut records = Vec::with_capacity(1400);
        for i in 0..1400_usize {
            let id = format!("test:scope:item#{i:04}");
            let json = format!("{{\"id\":\"{id}\",\"seq\":{i},\"z\":-0.0}}");
            records.push(NativeRecord::from_canonical_flat(&ctx, &id, json, 1).unwrap());
        }
        ir.native
            .namespace_any_mut(crate::codec_id!("test"))
            .set_arena_records("items", records)
            .unwrap();
        ir.finalize();

        let mut serial_bytes = Vec::new();
        crate::hash::finite_json::write_json_erased(
            super::CanonicalAdmission::limited(&ctx, "serial reference"),
            crate::hash::finite_json::JsonFloats::Canonical,
            None,
            &mut serial_bytes,
            &|serializer| {
                ir.serialize_pretty_erased(
                    serializer,
                    super::CanonicalAdmission::limited(&ctx, "serial reference"),
                )
            },
        )
        .unwrap();
        let serial_digest =
            crate::hash::digest::Sha256Digest::from_bytes(crate::hash::sha256(&serial_bytes));

        let spool = Buffer::default();
        let (res, measured) =
            crate::document_digest::measured_content_digest(&ctx, &ir, Some(&spool));
        let rendering = res.unwrap();
        let content_digest = rendering.content_digest();
        assert_eq!(spool.0.lock().unwrap().as_slice(), serial_bytes.as_slice());
        assert_eq!(content_digest, serial_digest);
        assert!(measured.records.is_empty());

        let deep = crate::bounds::MAX_DOCUMENT_DEPTH - 4;
        let deep_json = format!(
            "{{\"id\":\"test:scope:item#9999\",\"x\":{}{}}}",
            "[".repeat(deep),
            "]".repeat(deep)
        );
        let deep_rec =
            NativeRecord::from_canonical_flat(&ctx, "test:scope:item#9999", deep_json, deep + 1)
                .unwrap();
        let mut deep_ir = ir.clone();
        deep_ir
            .native
            .namespace_any_mut(crate::codec_id!("test"))
            .set_arena_records("items", vec![deep_rec])
            .unwrap();
        deep_ir.finalize();
        let (deep_res, deep_measured) =
            crate::document_digest::measured_content_digest(&ctx, &deep_ir, None);
        deep_res.unwrap();
        assert!(!deep_measured.records.is_empty());

        let mut fidelity = SourceFidelity::new(content_digest.clone());
        let mut builder = AnnotationBuilder::new();
        for i in 0..900_usize {
            let id = format!("test:entity:item#{i:04}");
            fidelity
                .insert_retained_record(
                    id.clone().try_into().unwrap(),
                    RetainedSourceRecord::whole(
                        crate::provenance::SourceOwner::Root,
                        format!("{{\"id\":\"{id}\",\"i\":{i}}}").into_bytes(),
                    ),
                )
                .unwrap();
            builder.exactness(id, crate::Exactness::ByteExact);
        }
        let annotations = builder.build();
        let mut serial_sidecar = Vec::new();
        DecodeSidecar::write_bound_serial(
            &mut serial_sidecar,
            &content_digest,
            &cadmpeg_core::json!({ "ok": true }),
            &fidelity,
            &annotations,
        )
        .unwrap();
        let mut parallel_sidecar = Vec::new();
        DecodeSidecar::write_bound(
            &mut parallel_sidecar,
            &content_digest,
            &cadmpeg_core::json!({ "ok": true }),
            &fidelity,
            &annotations,
        )
        .unwrap();
        assert_eq!(parallel_sidecar, serial_sidecar);
    }

    #[test]
    fn rendered_buffer_pool_recycles_and_preserves_digest() {
        use super::{Rendered, SHARED_BATCH_BYTES};
        use crate::past_bounds::Sink;
        use std::sync::{Arc, Mutex};

        #[derive(Default, Debug)]
        struct CollectSpool(Mutex<Vec<u8>>);
        impl cadmpeg_core::decode::Spool for CollectSpool {
            fn restart(&self) {
                self.0.lock().unwrap().clear();
            }
            fn append(&self, bytes: &[u8]) {
                self.0.lock().unwrap().extend_from_slice(bytes);
            }
            fn append_shared(&self, chunk: Arc<Vec<u8>>) {
                self.0.lock().unwrap().extend_from_slice(&chunk);
            }
        }

        let spool = CollectSpool::default();
        let mut rendered = Rendered {
            sha: cadmpeg_core::digest_stream::Sha256Stream::new(),
            spool: Some(&spool),
            batch: Vec::new(),
            in_flight: std::collections::VecDeque::new(),
        };
        let mut expected = Vec::new();
        let payload = vec![b'x'; 1 << 20];
        for _ in 0..10 {
            rendered.take(&payload);
            expected.extend_from_slice(&payload);
        }
        assert!(rendered.in_flight.len() <= super::RENDERED_POOL_CHUNKS);
        rendered.flush();
        let digest = super::Rendering(rendered.sha.finalize()).content_digest();
        let got = spool.0.into_inner().unwrap();
        assert_eq!(got, expected);
        assert_eq!(digest, super::Sha256Digest::digest(&expected));
        // Direct reuse check when a sole-owner buffer is in the pool.
        let dummy_spool = CollectSpool::default();
        let mut pool_check = Rendered {
            sha: cadmpeg_core::digest_stream::Sha256Stream::new(),
            spool: Some(&dummy_spool),
            batch: Vec::new(),
            in_flight: std::collections::VecDeque::new(),
        };
        let buf = Vec::with_capacity(SHARED_BATCH_BYTES);
        let ptr = buf.as_ptr();
        pool_check.in_flight.push_back(Arc::new(buf));
        let reused = pool_check
            .pop_recycled(SHARED_BATCH_BYTES)
            .expect("recycled");
        assert_eq!(reused.as_ptr(), ptr);
    }
}
