// SPDX-License-Identifier: Apache-2.0
//! Content hashing helpers shared by codecs.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::{DecodeContext, Spool};
use cadmpeg_core::CodecError;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::document::{
    CadIr, SortedDesign, SortedModel, SortedProcess, SortedTopology, SourceMeta,
};
use crate::native::{Native, NativeConvertError, NativeRecord, Nesting};
use crate::units::{CanonicalUnitsWire, Tolerances};
use crate::up_axis::UpAxis;

pub mod digest;
#[doc(hidden)]
pub mod finite_json;

use finite_json::CanonicalJsonError;

/// Borrowed unique owners. Repeated construction references have no owner.
pub(crate) struct ProceduralOwners<'a, T>(HashMap<&'a str, Option<&'a T>>);

impl<'a, T> ProceduralOwners<'a, T> {
    pub(crate) fn get(&self, construction: &str) -> Option<&'a T> {
        self.0.get(construction).copied().flatten()
    }
}

/// Index owners by construction; a repeated construction keeps no owner.
pub(crate) fn procedural_owners<'a, T>(
    owners: impl IntoIterator<Item = (&'a str, &'a T)>,
) -> ProceduralOwners<'a, T> {
    let mut table = HashMap::new();
    for (key, owner) in owners {
        table
            .entry(key)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(owner));
    }
    ProceduralOwners(table)
}

/// Returns the SHA-256 digest of `bytes`.
#[must_use]
pub fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// Returns the lowercase hexadecimal SHA-256 digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut text = [0; 64];
    lower_hex(&sha256(bytes), &mut text).to_owned()
}

/// Writes two lowercase hexadecimal digits per byte of `bytes` to the start
/// of `out`, which holds at least twice as many bytes, and returns them.
fn lower_hex<'o>(bytes: &[u8], out: &'o mut [u8]) -> &'o str {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let out = &mut out[..2 * bytes.len()];
    for (pair, &byte) in out.chunks_exact_mut(2).zip(bytes) {
        pair[0] = DIGITS[usize::from(byte >> 4)];
        pair[1] = DIGITS[usize::from(byte & 0xf)];
    }
    std::str::from_utf8(out).unwrap_or_default()
}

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
pub fn content_digest(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<digest::Sha256Digest, DigestError> {
    let bytes = cadmpeg_core::finite_json::canonical_json_sha256_erased(
        Some((ctx, "walk document digest")),
        &|serializer| {
            ir.serialize_pretty_erased(
                serializer,
                finite_json::admission::CanonicalAdmission::limited(ctx, "walk document digest"),
            )
        },
    )
    .map_err(digest_error_from_finite)?;
    Ok(digest::Sha256Digest::from_bytes(bytes))
}

/// Returns the [`Rendering`] of [`content_digest`], and the records of `ir`
/// past a bound of §2.5, found in the same walk. The walk restarts `spool`
/// and appends the canonical JSON to it. A refused walk returns what it
/// found before the refusal.
pub(crate) fn measured_content_digest(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    spool: Option<&dyn Spool>,
) -> (Result<Rendering, DigestError>, crate::bounds::Measured) {
    let (rendering, measured) = measured_rendering(
        finite_json::admission::CanonicalAdmission::limited(ctx, "walk document digest"),
        ir,
        spool,
    );
    (rendering.map_err(DigestError::from), measured)
}

/// What [`measured_content_digest`] finds past a bound, and how its walk
/// ends, without the canonical JSON or its digest.
pub(crate) fn measured_bounds(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> (Result<(), DigestError>, crate::bounds::Measured) {
    let admission =
        finite_json::admission::CanonicalAdmission::limited(ctx, "walk document digest");
    let (walked, measured) = crate::bounds::probe::probe(
        admission,
        crate::bounds::probe::Floats::Refused,
        &|serializer| ir.serialize_pretty_erased(serializer, admission),
    );
    (walked.map_err(DigestError::from), measured)
}

/// [`measured_canonical_json`] appended to `spool` in place of a buffer.
pub(crate) fn spooled_canonical_json(
    ir: &CadIr,
    spool: &dyn Spool,
) -> Result<(Rendering, crate::bounds::Measured), CanonicalJsonError> {
    let (rendering, measured) = measured_rendering(
        finite_json::admission::CanonicalAdmission::unlimited(),
        ir,
        Some(spool),
    );
    Ok((rendering?, measured))
}

/// The walk of [`measured_content_digest`] under `admission`.
fn measured_rendering(
    admission: finite_json::admission::CanonicalAdmission<'_, '_>,
    ir: &CadIr,
    spool: Option<&dyn Spool>,
) -> (
    Result<Rendering, CanonicalJsonError>,
    crate::bounds::Measured,
) {
    if let Some(spool) = spool {
        spool.restart();
    }
    let mut rendered = Rendered {
        sha: cadmpeg_core::digest_stream::Sha256Stream::new(),
        spool,
        batch: Vec::new(),
    };
    let mut measure = crate::bounds::Measure::new(&mut rendered);
    let written =
        finite_json::write_canonical_json_erased(admission, &mut measure, &|serializer| {
            ir.serialize_pretty_erased(serializer, admission)
        });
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
    /// The rendering of `bytes`, appended to `spool` after a restart.
    pub(crate) fn spooled(bytes: &[u8], spool: &dyn Spool) -> Self {
        spool.restart();
        spool.append(bytes);
        Self(Sha256::new_with_prefix(bytes))
    }

    /// The SHA-256 of the canonical JSON: the document's `content_digest`.
    #[must_use]
    pub fn content_digest(&self) -> digest::Sha256Digest {
        digest::Sha256Digest::from_bytes(self.0.clone().finalize().into())
    }

    /// The SHA-256 of the canonical JSON and the newline that ends a CADIR
    /// file.
    #[must_use]
    pub fn payload_digest(&self) -> digest::Sha256Digest {
        let mut sha = self.0.clone();
        sha.update(b"\n");
        digest::Sha256Digest::from_bytes(sha.finalize().into())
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

/// Shared batch size sent once to both the digest thread and the spool writer.
const SHARED_BATCH_BYTES: usize = 4 << 20;

/// Capacity retained by a recycled chunk buffer.
const POOLED_CHUNK_BYTES_LIMIT: usize = 4 << 20;

/// A canonical JSON walk's destination: its SHA-256 and the caller's spool.
struct Rendered<'s> {
    sha: cadmpeg_core::digest_stream::Sha256Stream,
    spool: Option<&'s dyn Spool>,
    batch: Vec<u8>,
}

impl Rendered<'_> {
    fn emit_shared(&mut self, spool: &dyn Spool, buf: Vec<u8>) {
        if buf.is_empty() {
            return;
        }
        let shared = std::sync::Arc::new(buf);
        self.sha.update_shared(std::sync::Arc::clone(&shared));
        spool.append_shared(shared);
    }

    fn flush(&mut self) {
        if let Some(spool) = self.spool {
            let full = std::mem::take(&mut self.batch);
            self.emit_shared(spool, full);
        }
    }
}

impl crate::bounds::Sink for Rendered<'_> {
    fn take(&mut self, mut bytes: &[u8]) {
        let Some(spool) = self.spool else {
            self.sha.update(bytes);
            return;
        };
        if bytes.is_empty() {
            return;
        }
        if self.batch.is_empty() && bytes.len() >= SHARED_BATCH_BYTES {
            self.emit_shared(spool, bytes.to_vec());
            return;
        }
        while !bytes.is_empty() {
            if self.batch.capacity() == 0 {
                self.batch.reserve_exact(SHARED_BATCH_BYTES);
            }
            let take = bytes.len().min(SHARED_BATCH_BYTES - self.batch.len());
            self.batch.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.batch.len() == SHARED_BATCH_BYTES {
                let full = std::mem::take(&mut self.batch);
                self.emit_shared(spool, full);
            }
        }
    }
}

/// What [`measure_document_bounds`] finds, without writing the JSON.
pub(crate) fn probe_document_bounds(
    ir: &CadIr,
) -> Result<crate::bounds::Measured, CanonicalJsonError> {
    let admission = finite_json::admission::CanonicalAdmission::unlimited();
    let (walked, measured) = crate::bounds::probe::probe(
        admission,
        crate::bounds::probe::Floats::Null,
        &|serializer| ir.serialize_pretty_erased(serializer, admission),
    );
    walked?;
    Ok(measured)
}

/// Measures every record and outside value of `ir` past a bound of §2.5 and
/// refuses non-finite floats or serialization errors, without writing JSON.
pub(crate) fn probe_canonical_bounds(
    ir: &CadIr,
) -> Result<crate::bounds::Measured, CanonicalJsonError> {
    let admission = finite_json::admission::CanonicalAdmission::unlimited();
    let (walked, measured) = crate::bounds::probe::probe(
        admission,
        crate::bounds::probe::Floats::Refused,
        &|serializer| ir.serialize_pretty_erased(serializer, admission),
    );
    walked?;
    Ok(measured)
}

/// Streams the canonical JSON of `ir` directly to `writer` without buffering
/// the document in memory.
pub(crate) fn write_canonical_json_stream(
    ir: &CadIr,
    writer: &mut dyn std::io::Write,
) -> Result<(), CanonicalJsonError> {
    let admission = finite_json::admission::CanonicalAdmission::unlimited();
    finite_json::write_canonical_json_erased(admission, writer, &|serializer| {
        ir.serialize_pretty_erased(serializer, admission)
    })
}

/// Measures every record and outside value of `ir` past a bound of §2.5 in a
/// single unlimited-depth pass without computing a SHA-256 digest.
pub(crate) fn measure_document_bounds(
    ir: &CadIr,
) -> Result<crate::bounds::Measured, CanonicalJsonError> {
    let mut measure = crate::bounds::Measure::new(std::io::sink());
    let admission = finite_json::admission::CanonicalAdmission::unlimited();
    let written = finite_json::write_serde_json_erased(admission, &mut measure, &|serializer| {
        ir.serialize_pretty_erased(serializer, admission)
    });
    let measured = measure.finish();
    written?;
    Ok(measured)
}

/// The canonical JSON of `ir`, with each record it holds past a bound of
/// §2.5. The walk admits every depth.
pub(crate) fn measured_canonical_json(
    ir: &CadIr,
) -> Result<(Vec<u8>, crate::bounds::Measured), CanonicalJsonError> {
    let mut bytes = Vec::new();
    let mut measure = crate::bounds::Measure::new(&mut bytes);
    let written = finite_json::write_canonical_json_erased(
        finite_json::admission::CanonicalAdmission::unlimited(),
        &mut measure,
        &|serializer| {
            ir.serialize_pretty_erased(
                serializer,
                finite_json::admission::CanonicalAdmission::unlimited(),
            )
        },
    );
    let measured = measure.finish();
    written?;
    Ok((bytes, measured))
}

/// The refusal of the canonical JSON of `value`, where its walk is refused.
/// The walk notes no bound for a later measured walk.
pub(crate) fn canonical_refusal<T: Serialize + ?Sized>(value: &T) -> Option<CanonicalJsonError> {
    let refusal = finite_json::write_canonical_json(
        finite_json::admission::CanonicalAdmission::unlimited(),
        &mut std::io::sink(),
        value,
    )
    .err();
    crate::bounds::take_expression_past();
    refusal
}

fn canonical_json_digest<T: Serialize + ?Sized>(
    ctx: &DecodeContext<'_>,
    value: &T,
) -> Result<digest::Sha256Digest, DigestError> {
    let bytes = cadmpeg_core::finite_json::canonical_json_sha256_erased(
        Some((ctx, "walk document digest")),
        &|serializer| value.serialize(serializer),
    )
    .map_err(digest_error_from_finite)?;
    Ok(digest::Sha256Digest::from_bytes(bytes))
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

pub(crate) struct RawJsonChunk<'a>(pub(crate) &'a str);

impl Serialize for RawJsonChunk<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("$serde_json::private::RawValue", 1)?;
        state.serialize_field("$serde_json::private::RawValue", self.0)?;
        state.end()
    }
}

impl PrettyRecords<'_, '_> {
    fn serialize_on<R: std::borrow::Borrow<NativeRecord> + Sync, S: serde::Serializer>(
        &self,
        records: &[R],
        serializer: S,
        workers: usize,
    ) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;

        /// The fewest records, or bytes of stored text, of an arena whose
        /// records format on workers.
        const PARALLEL_RECORDS: usize = 512;
        const PARALLEL_BYTES: usize = 256 << 10;
        /// The most records, and bytes of stored text, in one chunk.
        const CHUNK_RECORDS: usize = 512;
        const CHUNK_BYTES: usize = 256 << 10;
        /// The most bytes of formatted text that wait for the walk.
        const WAITING_BYTES: usize = 64 << 20;

        let mut seq = serializer.serialize_seq(Some(records.len()))?;
        let serial = |seq: &mut S::SerializeSeq, records: &[R]| {
            records.iter().try_for_each(|record| {
                seq.serialize_element(&DigestNativeRecord {
                    ctx: self.ctx,
                    record: record.borrow(),
                })
            })
        };
        if crate::bounds::probe::probing() {
            let headroom = crate::bounds::probe::current_headroom();
            let check = |r: &R| {
                let n = r.borrow().nesting();
                n.levels + NATIVE_RECORD_INDENT_LEVEL <= crate::bounds::MAX_DOCUMENT_DEPTH
                    && n.containers + NATIVE_RECORD_INDENT_LEVEL
                        <= crate::bounds::MAX_DOCUMENT_DEPTH
                    && headroom.is_none_or(|limit| {
                        cadmpeg_core::decode::u64_from_index(n.levels.max(2)) <= limit
                    })
            };
            let all_ok = if workers > 1 && records.len() >= 2048 {
                let chunk_len = records.len().div_ceil(workers).max(512);
                let chunks: Vec<&[R]> = records.chunks(chunk_len).collect();
                let next = std::sync::atomic::AtomicUsize::new(0);
                let ok = std::sync::atomic::AtomicBool::new(true);
                let worker = || {
                    while ok.load(std::sync::atomic::Ordering::Relaxed) {
                        let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(chunk) = chunks.get(idx) else {
                            break;
                        };
                        if !chunk.iter().all(check) {
                            ok.store(false, std::sync::atomic::Ordering::Relaxed);
                            break;
                        }
                    }
                };
                cadmpeg_core::parallelism::join_pool(
                    workers.min(chunks.len()) - 1,
                    &worker,
                    worker,
                );
                ok.load(std::sync::atomic::Ordering::Relaxed)
            } else {
                records.iter().all(check)
            };
            if all_ok {
                return seq.end();
            }
            serial(&mut seq, records)?;
            return seq.end();
        }
        if workers <= 1
            || cfg!(target_arch = "wasm32")
            || records.len() < 2
            || (records.len() < PARALLEL_RECORDS
                && records.iter().map(|r| r.borrow().text_len()).sum::<usize>() < PARALLEL_BYTES)
        {
            serial(&mut seq, records)?;
            return seq.end();
        }
        let mut chunks = Vec::new();
        let (mut first, mut bytes) = (0, 0);
        for (at, record) in records.iter().enumerate() {
            let size = record.borrow().text_len();
            if at > first && (at - first == CHUNK_RECORDS || bytes + size > CHUNK_BYTES) {
                chunks.push(first..at);
                (first, bytes) = (at, 0);
            }
            bytes += size;
        }
        chunks.push(first..records.len());
        let workers = workers.min(chunks.len());
        let pool = std::sync::Mutex::new(Vec::<String>::with_capacity(workers));
        let mut written = Ok(());
        cadmpeg_core::parallelism::stream(
            chunks.len(),
            workers,
            cadmpeg_core::parallelism::Window {
                items: 4 * workers,
                weight: WAITING_BYTES,
            },
            |at| {
                let spare = pool
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .pop()
                    .unwrap_or_default();
                NativeChunk::format_into(&records[chunks[at].clone()], spare)
            },
            |chunk| chunk.as_ref().map_or(0, |chunk| chunk.text.len()),
            |at, chunk| {
                let records = &records[chunks[at].clone()];
                written = match chunk {
                    Some(chunk) => {
                        let res = if self.ctx.is_none_or(|ctx| {
                            cadmpeg_core::decode::u64_from_index(chunk.nesting.levels)
                                <= ctx.nesting_headroom()
                        }) {
                            chunk.write(&mut seq, self.ctx, records.len())
                        } else {
                            serial(&mut seq, records)
                        };
                        let mut text = chunk.text;
                        if text.capacity() <= POOLED_CHUNK_BYTES_LIMIT {
                            let mut guard = pool
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if guard.len() < workers {
                                text.clear();
                                guard.push(text);
                            }
                        }
                        res
                    }
                    None => serial(&mut seq, records),
                };
                written.is_ok()
            },
        );
        written?;
        seq.end()
    }
}

/// The most bytes of stored text of a record that formats on a worker.
const LARGEST_CHUNK_RECORD: usize = 64 << 20;

/// The pretty text of consecutive native records, as the elements of their
/// arena, and the deepest nesting of one of them.
struct NativeChunk {
    text: String,
    nesting: Nesting,
}

impl NativeChunk {
    /// The chunk of `records`; `None` where one of them nests too deep for
    /// [`DigestNativeRecord`] to write its stored text.
    fn format_into<R: std::borrow::Borrow<NativeRecord>>(
        records: &[R],
        mut text: String,
    ) -> Option<Self> {
        if records.first()?.borrow().text_len() > LARGEST_CHUNK_RECORD {
            return None;
        }
        let reserve: usize = records
            .iter()
            .map(|record| record.borrow().text_len() * 2 + 12)
            .sum();
        text.clear();
        if text.capacity() < reserve {
            text.reserve(reserve - text.capacity());
        }
        let mut nesting = Nesting {
            levels: 1,
            containers: 0,
        };
        for (at, record) in records.iter().enumerate() {
            if at > 0 {
                text.push_str(",\n");
                text.extend(std::iter::repeat_n(' ', 2 * NATIVE_RECORD_INDENT_LEVEL));
            }
            let record =
                pretty_format_record(record.borrow(), NATIVE_RECORD_INDENT_LEVEL, &mut text);
            if record.levels + NATIVE_RECORD_INDENT_LEVEL > crate::bounds::MAX_DOCUMENT_DEPTH {
                return None;
            }
            nesting.levels = nesting.levels.max(record.levels);
            nesting.containers = nesting.containers.max(record.containers);
        }
        Some(Self { text, nesting })
    }

    /// Writes the chunk of `count` records as one element of `seq`, holding
    /// on `ctx` the levels its deepest record holds as
    /// [`DigestNativeRecord`] writes it.
    fn write<Q: serde::ser::SerializeSeq>(
        &self,
        seq: &mut Q,
        ctx: Option<&DecodeContext<'_>>,
        count: usize,
    ) -> Result<(), Q::Error> {
        let mut held = Vec::new();
        if let Some(ctx) = ctx {
            for _ in 2..self.nesting.levels {
                held.push(ctx.enter_nested("walk document digest").map_err(|_| {
                    serde::ser::Error::custom("canonical JSON resource admission refused")
                })?);
            }
        }
        crate::bounds::note_records(self.text.len(), self.nesting.containers, count);
        let written = seq.serialize_element(&RawJsonChunk(&self.text));
        crate::bounds::clear_balanced();
        written
    }
}

/// Serializes a stored canonical compact [`NativeRecord`] as pretty JSON at
/// indent level 4 (inside `native.<format>.<arena>[i]` of a document),
/// avoiding `serde_json::Deserializer` round-tripping while keeping the exact
/// bytes `serde_json::Serializer::pretty` + `FiniteSerializer` produce.
///
/// A record that nests past [`crate::bounds::MAX_DOCUMENT_DEPTH`] at that
/// position writes through its own `Serialize`, so a refused walk writes the
/// same text up to the refusal and [`crate::bounds::Measure`] finds the same
/// records past the bound.
struct DigestNativeRecord<'a, 'input> {
    ctx: Option<&'a DecodeContext<'input>>,
    record: &'a NativeRecord,
}

/// The native namespaces of a document in the order it holds them, for a
/// pretty canonical JSON writer: each record writes as [`DigestNativeRecord`]
/// writes it. `ctx` admits the depth of each record.
pub(crate) struct PrettyNative<'a, 'input> {
    pub(crate) ctx: Option<&'a DecodeContext<'input>>,
    pub(crate) native: &'a Native,
}

impl Serialize for PrettyNative<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.native.0.iter().map(|(codec, namespace)| {
            (
                codec,
                PrettyArenas {
                    ctx: self.ctx,
                    arenas: namespace.arenas(),
                },
            )
        }))
    }
}

struct PrettyArenas<'a, 'input> {
    ctx: Option<&'a DecodeContext<'input>>,
    arenas: &'a BTreeMap<cadmpeg_core::text::NonBlankString, Vec<NativeRecord>>,
}

impl Serialize for PrettyArenas<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.arenas.iter().map(|(arena, records)| {
            (
                arena,
                PrettyRecords {
                    ctx: self.ctx,
                    records,
                },
            )
        }))
    }
}

struct PrettyRecords<'a, 'input> {
    ctx: Option<&'a DecodeContext<'input>>,
    records: &'a [NativeRecord],
}

impl Serialize for PrettyRecords<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let workers = cadmpeg_core::parallelism();
        if self.records.is_sorted_by(|a, b| a.id() <= b.id()) {
            self.serialize_on(self.records, serializer, workers)
        } else {
            let mut sorted: Vec<_> = self.records.iter().collect();
            sorted.sort_by(|left, right| left.id().cmp(right.id()));
            self.serialize_on(&sorted, serializer, workers)
        }
    }
}

/// Depth of `NormalizedDocument.native.<format>.<arena>[i]` in pretty JSON.
const NATIVE_RECORD_INDENT_LEVEL: usize = 4;

/// Where [`pretty_format_compact_json`] writes its text: a `String`, or
/// nothing where only the nesting is wanted.
trait PrettyText {
    fn push_str(&mut self, text: &str);
    fn push(&mut self, character: char);
    fn push_line(&mut self, comma: bool, level: usize);
}

impl PrettyText for String {
    #[inline]
    fn push_str(&mut self, text: &str) {
        String::push_str(self, text);
    }

    #[inline]
    fn push(&mut self, character: char) {
        String::push(self, character);
    }

    #[inline]
    fn push_line(&mut self, comma: bool, level: usize) {
        push_line(self, comma, level);
    }
}

/// Text that is not kept.
struct Discarded;

impl PrettyText for Discarded {
    #[inline]
    fn push_str(&mut self, _: &str) {}

    #[inline]
    fn push(&mut self, _: char) {}

    #[inline]
    fn push_line(&mut self, _: bool, _: usize) {}
}

/// Pushes a line break at `level`, after a comma where `comma`.
#[inline]
fn push_line(out: &mut String, comma: bool, level: usize) {
    const LINE: &str = ",\n                                                                ";
    const SPACES: usize = LINE.len() - 2;
    let mut remaining = level * 2;
    let first = remaining.min(SPACES);
    out.push_str(&LINE[usize::from(!comma)..2 + first]);
    remaining -= first;
    while remaining > 0 {
        let part = remaining.min(SPACES);
        out.push_str(&LINE[2..2 + part]);
        remaining -= part;
    }
}

/// Preformatted records supply their own read depth. Measure the text
/// independently for the canonical writer.
pub(crate) fn compact_nesting(text: &str) -> Nesting {
    pretty_format_compact_json(text, 0, &mut Discarded)
}

/// Format canonical compact JSON text into `serde_json::ser::PrettyFormatter`
/// text starting at `base_indent`, normalizing `-0.0` outside strings to
/// `0.0`, and return the nesting of the text.
fn pretty_format_compact_json<T: PrettyText>(
    compact: &str,
    base_indent: usize,
    out: &mut T,
) -> Nesting {
    let mut pretty = Pretty {
        depth: 0,
        max_depth: 1,
        containers: 0,
    };
    pretty.feed(compact, base_indent, out);
    pretty.nesting()
}

/// [`pretty_format_compact_json`] of the canonical text of `record`, read
/// from its stored parts.
fn pretty_format_record<T: PrettyText>(
    record: &NativeRecord,
    base_indent: usize,
    out: &mut T,
) -> Nesting {
    let (id, fields) = record.format_parts();
    let Some(id) = id else {
        return pretty_format_compact_json(fields, base_indent, out);
    };
    out.push('{');
    out.push_line(false, base_indent + 1);
    out.push_str("\"id\": \"");
    out.push_str(id);
    out.push('"');
    if fields != "}" {
        out.push_line(true, base_indent + 1);
    }
    let mut pretty = Pretty {
        depth: 1,
        max_depth: 2,
        containers: 1,
    };
    pretty.feed(fields, base_indent, out);
    pretty.nesting()
}

/// The bytes that end an unquoted run of compact JSON.
const STRUCTURAL: [bool; 256] = {
    let mut table = [false; 256];
    let mut at = 0;
    while at < table.len() {
        // `"`, `{`, `}`, `[`, `]`, `,` and `:`.
        table[at] = matches!(at, 0x22 | 0x7B | 0x7D | 0x5B | 0x5D | 0x2C | 0x3A);
        at += 1;
    }
    table
};

/// The nesting that [`pretty_format_compact_json`] has read so far.
struct Pretty {
    depth: usize,
    max_depth: usize,
    containers: usize,
}

impl Pretty {
    const fn nesting(&self) -> Nesting {
        Nesting {
            levels: self.max_depth,
            containers: self.containers,
        }
    }

    /// Formats `compact`, which continues the text read so far at a token
    /// boundary.
    fn feed<T: PrettyText>(&mut self, compact: &str, base_indent: usize, out: &mut T) {
        let bytes = compact.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        let Self {
            depth,
            max_depth,
            containers,
        } = self;
        while i < len {
            match bytes[i] {
                b'"' => {
                    let start = i;
                    i += 1;
                    let mut closed = false;
                    while let Some(offset) = memchr::memchr2(b'"', b'\\', &bytes[i..]) {
                        let hit = i + offset;
                        if bytes[hit] == b'"' {
                            i = hit + 1;
                            closed = true;
                            break;
                        }
                        i = (hit + 2).min(len);
                    }
                    if !closed {
                        i = len;
                    }
                    out.push_str(&compact[start..i]);
                    *max_depth = (*max_depth).max(*depth + 1);
                }
                open @ (b'{' | b'[') => {
                    let close = if open == b'{' { b'}' } else { b']' };
                    if bytes.get(i + 1) == Some(&close) {
                        out.push_str(if open == b'{' { "{}" } else { "[]" });
                        *max_depth = (*max_depth).max(*depth + 1);
                        *containers = (*containers).max(*depth + 1);
                        i += 2;
                    } else {
                        *depth += 1;
                        *max_depth = (*max_depth).max(*depth);
                        *containers = (*containers).max(*depth);
                        out.push(char::from(open));
                        out.push_line(false, base_indent + *depth);
                        i += 1;
                    }
                }
                close @ (b'}' | b']') => {
                    *depth = (*depth).max(1) - 1;
                    out.push_line(false, base_indent + *depth);
                    out.push(char::from(close));
                    i += 1;
                }
                b',' => {
                    out.push_line(true, base_indent + *depth);
                    i += 1;
                }
                b':' => {
                    out.push_str(": ");
                    i += 1;
                }
                b'-' if bytes.get(i..i + 4) == Some(b"-0.0")
                    && matches!(bytes.get(i + 4), None | Some(b',' | b'}' | b']')) =>
                {
                    out.push_str("0.0");
                    *max_depth = (*max_depth).max(*depth + 1);
                    i += 4;
                }
                _ => {
                    let start = i;
                    i += 1;
                    while i < len && !STRUCTURAL[usize::from(bytes[i])] {
                        i += 1;
                    }
                    out.push_str(&compact[start..i]);
                    *max_depth = (*max_depth).max(*depth + 1);
                }
            }
        }
    }
}

impl Serialize for DigestNativeRecord<'_, '_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        use std::cell::RefCell;

        thread_local! {
            static PRETTY_SCRATCH: RefCell<String> = const { RefCell::new(String::new()) };
        }

        let nesting = self.record.nesting();
        let max_depth = nesting.levels;
        let probing = crate::bounds::probe::probing();
        // A deep record needs the full walk only to write its text or to
        // locate a refusal that can interrupt the record.
        let headroom = if probing {
            crate::bounds::probe::current_headroom()
        } else {
            self.ctx.map(DecodeContext::nesting_headroom)
        };
        if (max_depth + NATIVE_RECORD_INDENT_LEVEL > crate::bounds::MAX_DOCUMENT_DEPTH
            && (!probing
                || (self.ctx.is_some()
                    && headroom.is_some_and(|limit| {
                        cadmpeg_core::decode::u64_from_index(max_depth) > limit
                    }))))
            || (probing
                && self.ctx.is_some()
                && max_depth > 2
                && headroom
                    .is_some_and(|limit| cadmpeg_core::decode::u64_from_index(max_depth) > limit))
        {
            return self.record.serialize(serializer);
        }
        // The raw struct and its string each consume a serializer level.
        if !probing {
            if let Some(ctx) = self.ctx.filter(|_| max_depth > 2) {
                let extra = max_depth - 2;
                let enter = || {
                    ctx.enter_nested("walk document digest").map_err(|_| {
                        serde::ser::Error::custom("canonical JSON resource admission refused")
                    })
                };
                match extra {
                    1 => {
                        let _g1 = enter()?;
                    }
                    2 => {
                        let _g1 = enter()?;
                        let _g2 = enter()?;
                    }
                    3 => {
                        let _g1 = enter()?;
                        let _g2 = enter()?;
                        let _g3 = enter()?;
                    }
                    4 => {
                        let _g1 = enter()?;
                        let _g2 = enter()?;
                        let _g3 = enter()?;
                        let _g4 = enter()?;
                    }
                    _ => {
                        let mut guards = Vec::with_capacity(extra);
                        for _ in 0..extra {
                            guards.push(enter()?);
                        }
                    }
                }
            }
        }
        let mut state = serializer.serialize_struct("$serde_json::private::RawValue", 1)?;
        let mut write = |text: &str| {
            crate::bounds::note_balanced(text.len(), nesting.containers);
            let written = state.serialize_field("$serde_json::private::RawValue", text);
            crate::bounds::clear_balanced();
            written
        };
        if probing {
            write("")?;
        } else {
            PRETTY_SCRATCH.with(|scratch| {
                let mut buf = scratch.borrow_mut();
                buf.clear();
                buf.reserve(self.record.text_len() + 128);
                pretty_format_record(self.record, NATIVE_RECORD_INDENT_LEVEL, &mut *buf);
                let result = write(&buf);
                if buf.capacity() > 64 * 1024 {
                    *buf = String::new();
                }
                result
            })?;
        }
        state.end()
    }
}

/// Borrow every native namespace in canonical order, replacing the `format`
/// unknown arena with `unknowns`, leaving out the `format` arenas named in
/// `carried`, and creating that namespace when the document has none.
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

/// Borrowed bytes displayed and serialized as two lowercase hexadecimal digits per byte.
pub struct LowerHex<'a>(pub &'a [u8]);

impl std::fmt::Display for LowerHex<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut text = [0; 128];
        for chunk in self.0.chunks(text.len() / 2) {
            formatter.write_str(lower_hex(chunk, &mut text))?;
        }
        Ok(())
    }
}

impl Serialize for LowerHex<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

#[cfg(test)]
mod tests {

    use super::finite_json::CanonicalJsonError;
    use super::{canonical_json_sha256, document_local_sha256, sha256_hex, DigestError};
    use crate::document::CadIr;
    use crate::examples::unit_cube;
    use crate::ids::UnknownId;
    use crate::native::{Native, NativeRecord};
    use crate::unknown::UnknownRecord;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_core::CodecError;

    /// A change in a process arena, a parameter program, or a publication
    /// changes both the machine-local digest and the document digest.
    #[test]
    fn process_programs_and_publications_change_both_digests() {
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_core::text::NonBlankString;

        use crate::design::configuration::Publication;
        use crate::design::program::{ParameterProgram, ProgramBody};
        use crate::design::selection::{PickTarget, Picked};
        use crate::validate::design::fixture as design;

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let local = |ir: &CadIr| {
            document_local_sha256(&ctx, ir, None, "test", "test:file:source#0").unwrap()
        };
        let content = |ir: &CadIr| super::content_digest(&ctx, ir).unwrap().to_string();
        let base = crate::validate::process::fixture::document();
        let base_local = local(&base);
        let base_content = content(&base);

        let mut process = base.clone();
        process.process.setups.clear();
        assert_ne!(local(&process), base_local);
        assert_ne!(content(&process), base_content);

        let mut programs = base.clone();
        programs.design.programs.push(ParameterProgram {
            id: design::id("program", "relations"),
            scope: design::id("definition", "part"),
            owner: None,
            stage: None,
            name: None,
            body: ProgramBody::Neutral(Vec::new()),
        });
        assert_ne!(local(&programs), base_local);
        assert_ne!(content(&programs), base_content);

        let mut publications = base.clone();
        publications.design.publications.push(Publication {
            id: design::id("publication", "entry"),
            scope: design::id("definition", "part"),
            name: NonBlankString::new("entry").unwrap(),
            target: Some(Picked {
                target: PickTarget::Native { within: None },
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            }),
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
    fn a_finite_float_digests() {
        assert!(canonical_json_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &1.0f64
        )
        .is_ok());
        assert!(canonical_json_sha256(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &vec![1.0f64, -2.5]
        )
        .is_ok());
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
    fn lower_hex_display_and_serialization() {
        for (bytes, expected) in [
            (&[][..], ""),
            (&[0x00, 0x01, 0x0f, 0x10, 0xab, 0xff][..], "00010f10abff"),
        ] {
            let hex = super::LowerHex(bytes);
            assert_eq!(hex.to_string(), expected);
            assert_eq!(json::to_value(&hex).unwrap(), cadmpeg_core::json!(expected));
        }
    }

    #[test]
    fn lower_hex_displays_bytes_past_one_chunk() {
        let bytes: Vec<u8> = (0..=255).collect();
        let expected = bytes.iter().fold(String::new(), |mut text, byte| {
            use std::fmt::Write as _;
            write!(text, "{byte:02x}").unwrap();
            text
        });
        assert_eq!(super::LowerHex(&bytes).to_string(), expected);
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

    #[test]
    fn encodes_sha256_as_lowercase_hexadecimal() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    /// Record covering JSON shapes whose rendering could drift.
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

    /// Pretty-printed `NativeRecord` bytes covered by the document digest.
    #[test]
    fn pins_pretty_printed_native_record_bytes() {
        let expected = r#"{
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
}"#;
        assert_eq!(json::to_string_pretty(&pinned_record()).unwrap(), expected);
    }

    /// Same record indented inside namespace and arena, as hashing sees it.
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

    /// Digest over the arena above; formatting drift under
    /// `canonical_json_sha256` fails here.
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

    /// An admitted product projection of a retained source record.
    fn pinned_unknown(id: &str, links: &[&str]) -> NativeRecord {
        NativeRecord::from(&crate::NativeUnknownRecord {
            id: UnknownId::mint(id).expect("valid fixture identity"),
            links: links
                .iter()
                .map(|link| crate::ids::Identity::new(*link).expect("valid fixture link"))
                .collect(),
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

    /// A document carrying one `pin` unknown record with the given fields.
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

    /// An arena whose records cannot be read has no digest. Reducing it to
    /// empty would make it collide with a document that carries no unknown
    /// records at all, and that digest is the write path's edit oracle.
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

        // Source retention fields belong to the sidecar. They cannot be
        // silently reduced out of a reserved product unknown record.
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

    /// Pins both digest entry points over one fixed, platform-independent
    /// document.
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

    /// The pinned document with the source metadata a decoded document carries:
    /// one ordinary attribute the digest keeps.
    fn pinned_document_with_source() -> CadIr {
        let mut ir = pinned_document();
        ir.source = Some(crate::document::SourceMeta::classified(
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

    /// Nothing about a record's rendering may depend on how it was built: a
    /// record parsed back out of a document must hash exactly as the one that
    /// produced it.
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

    /// Copy the document, finalize order, drop the retained source image, and
    /// hash the serialized string.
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

    /// A document with an unordered model, a recorded digest, two native
    /// namespaces, and a retained source image among the unknown records.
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
            ir.geometry.curves.push(Curve {
                parameter_range: None,
                id: CurveId::mint(format!("test:model:curve#{index:04}")).unwrap(),
                geometry: CurveGeometry::Procedural {
                    construction: construction.clone(),
                    cache: None,
                },
                source_object: None,
            });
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
                ir.geometry.curves.push(Curve {
                    parameter_range: None,
                    id: CurveId::mint(format!("test:model:curve#{index}")).unwrap(),
                    geometry: CurveGeometry::Procedural {
                        construction: construction.clone(),
                        cache: None,
                    },
                    source_object: None,
                });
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

    /// A document whose native records hold every JSON value kind, a negative
    /// zero, and a record that nests past the document bound.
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

    /// The bytes and the measure of `ir` written with each record parsed and
    /// written again.
    fn parsed_canonical_json(ir: &CadIr) -> (Vec<u8>, crate::bounds::Measured) {
        let mut bytes = Vec::new();
        let mut measure = crate::bounds::Measure::new(&mut bytes);
        super::finite_json::write_canonical_json_erased(
            super::finite_json::admission::CanonicalAdmission::unlimited(),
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
        let (stored, stored_measured) =
            super::measured_canonical_json(&ir).expect("the document has canonical JSON");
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
        let (digest, measured) = super::measured_content_digest(&ctx, &ir, None);
        assert_eq!(
            digest
                .expect("the walk admits the document")
                .content_digest()
                .to_string(),
            sha256_hex(&parsed)
        );
        assert_eq!(measured.records, parsed_measured.records);
        assert_eq!(
            super::content_digest(&ctx, &ir).unwrap().to_string(),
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
            let (digest, measured) = super::measured_content_digest(&ctx, &ir, None);
            assert!(digest.is_err(), "depth {depth} admits the document");
            let parsed_arena = DecodeArena::new();
            let (parsed_ctx, _) =
                DecodeContext::from_root_bytes(&[], &parsed_arena, &policy).unwrap();
            let mut bytes = Vec::new();
            let mut measure = crate::bounds::Measure::new(&mut bytes);
            let written = super::finite_json::write_canonical_json_erased(
                super::finite_json::admission::CanonicalAdmission::limited(
                    &parsed_ctx,
                    "walk document digest",
                ),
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
    fn pretty_format_compact_json_matches_canonical_pretty_printer() {
        let samples = [
            cadmpeg_core::json!({
                "id": "test:scope:kind#0",
                "empty_obj": {},
                "empty_arr": [],
                "neg_zero": -0.0,
                "neg_zero_str": "-0.0",
                "neg_zero_arr": [-0.0, -0.05, 0.0, -0.0],
                "escaped": "a\"b\\c\n\t\"{}",
                "nested": { "k": [1, true, null, { "x": -0.0 }] }
            }),
            cadmpeg_core::json!({
                "id": "test:scope:kind#1",
                "payload": [[-0.0], [[[]]], {"a": {"b": {}}}]
            }),
            cadmpeg_core::json!({
                "id": "test:scope:kind#2",
                "deep": (0..40).fold(cadmpeg_core::json!([1, {"k": -0.0}]), |inner, _| {
                    cadmpeg_core::json!([inner, {}])
                })
            }),
        ];
        for sample in &samples {
            let compact = json::to_string(sample).unwrap();
            let mut formatted = String::new();
            let nesting = super::pretty_format_compact_json(&compact, 0, &mut formatted);
            assert!(nesting.levels >= 2);
            assert_eq!(
                nesting.containers,
                crate::bounds::text_depth(&compact),
                "container depth of {compact}"
            );
            let canonical = crate::hash::finite_json::to_canonical_json_string(sample).unwrap();
            assert_eq!(formatted, canonical, "mismatch for {compact}");
        }
    }

    #[test]
    fn pretty_format_parts_matches_full_text_and_handles_large_records() {
        let records = [
            cadmpeg_core::json!({"id": "test:scope:kind#0"}),
            cadmpeg_core::json!({
                "id": "test:scope:kind#1",
                "nested": {"k": [1, -0.0, {"x": []}]},
                "text": "a\"b{}[],:"
            }),
            cadmpeg_core::json!({
                "id": "test:scope:kind#2",
                "large": "x".repeat(3 << 20)
            }),
        ];
        for value in &records {
            let record = crate::native::NativeRecord::from_typed(value).unwrap();
            assert!(record.format_parts().0.is_some());
            for indent in [0, super::NATIVE_RECORD_INDENT_LEVEL] {
                let mut parts = String::new();
                let nesting = super::pretty_format_record(&record, indent, &mut parts);
                let mut full = String::new();
                let expected =
                    super::pretty_format_compact_json(&record.full_text(), indent, &mut full);
                assert_eq!(parts, full);
                assert_eq!(nesting.levels, expected.levels);
                assert_eq!(nesting.containers, expected.containers);
            }
        }
    }

    #[test]
    fn pretty_records_replay_the_exact_depth_refusal() {
        use super::finite_json::admission::CanonicalAdmission;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        struct Arena<'a, 'input>(super::PrettyRecords<'a, 'input>, usize);
        impl serde::Serialize for Arena<'_, '_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                self.0.serialize_on(self.0.records, serializer, self.1)
            }
        }
        let records: Vec<_> = (0..1050)
            .map(|at| {
                let nested = if at == 800 {
                    cadmpeg_core::json!([[[[1]]]])
                } else {
                    cadmpeg_core::json!([])
                };
                let value =
                    cadmpeg_core::json!({"id":format!("test:model:item#{at}"), "nested":nested});
                let record = NativeRecord::from_typed(&value).unwrap();
                assert_eq!(
                    record.nesting(),
                    super::compact_nesting(&record.full_text())
                );
                record
            })
            .collect();
        let run = |workers, depth| {
            let arena = DecodeArena::new();
            let mut policy = DecodePolicy::default();
            policy.limits.max_recursion_depth = depth;
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
            let mut out = Vec::new();
            let records = Arena(
                super::PrettyRecords {
                    ctx: Some(&ctx),
                    records: &records,
                },
                workers,
            );
            let result = super::finite_json::write_canonical_json_erased(
                CanonicalAdmission::limited(&ctx, "walk document digest"),
                &mut out,
                &|serializer| serde::Serialize::serialize(&[[[&records]]], serializer),
            );
            (result.is_ok(), ctx.resource_refusal(), out)
        };
        for depth in [5, 7, 10, 256] {
            let serial = run(1, depth);
            let parallel = run(4, depth);
            assert_eq!((serial.0, &serial.1), (parallel.0, &parallel.1));
            assert!(serial.2 == parallel.2, "different bytes at depth {depth}");
            assert_eq!(serial.1.is_some(), depth < 8);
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
        let (digest, measured) = super::measured_content_digest(&ctx, &ir, None);
        digest.unwrap();
        let (walked, probed) = super::measured_bounds(&ctx, &ir);
        walked.unwrap();
        assert_eq!(measured.records, probed.records);
        assert_eq!(measured.outside, probed.outside);
        assert_eq!(
            measured.records.into_iter().collect::<Vec<_>>(),
            [(
                crate::bounds::Place::Native {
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
        let (digest, measured) = super::measured_content_digest(&ctx, &ir, None);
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
                crate::units::FinitePoint3::new(crate::math::Point3::new(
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
        super::finite_json::write_canonical_json_erased(
            super::finite_json::admission::CanonicalAdmission::limited(&ctx, "serial reference"),
            &mut serial_bytes,
            &|serializer| {
                ir.serialize_pretty_erased(
                    serializer,
                    super::finite_json::admission::CanonicalAdmission::limited(
                        &ctx,
                        "serial reference",
                    ),
                )
            },
        )
        .unwrap();
        let serial_digest = super::digest::Sha256Digest::from_bytes(super::sha256(&serial_bytes));

        let spool = Buffer::default();
        let (res, measured) = super::measured_content_digest(&ctx, &ir, Some(&spool));
        let rendering = res.unwrap();
        let content_digest = rendering.content_digest();
        assert_eq!(spool.0.lock().unwrap().as_slice(), serial_bytes.as_slice());
        assert_eq!(content_digest, serial_digest);
        assert!(measured.records.is_empty());

        // Depth exhaustion refusal falls back cleanly and matches bounded probe.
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
        let (deep_res, deep_measured) = super::measured_content_digest(&ctx, &deep_ir, None);
        deep_res.unwrap();
        assert!(!deep_measured.records.is_empty());

        // DecodeSidecar::write_bound parallel chunk path byte-identical to serial.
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
}

#[cfg(test)]
mod charge_tests;
