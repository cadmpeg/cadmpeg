// SPDX-License-Identifier: Apache-2.0
//! Source annotations and retained native records produced during decode.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::annotations::Annotations;
use crate::document::{CadIr, IrVersion};
use crate::hash::digest::Sha256Digest;
use crate::ids::{ProductDefinitionId, UnknownId};
use crate::native::unknown::UnknownRecord;
use crate::native::NativeConvertError;
use crate::provenance::SourceOwner;
use crate::report::decode::DecodeReport;
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;

mod member;

const ATTACH_UNKNOWN_RECORD: &str = "attach native unknown record";

/// The `sidecar.stale` loss: a reader ignored a decode sidecar that does not
/// describe the CADIR bytes beside it or that it cannot read.
#[must_use]
#[doc(hidden)]
pub fn sidecar_stale_kind() -> crate::report::loss::LossKind {
    crate::report::loss::NamespacedLossKind::new(
        crate::loss_namespace!("decode"),
        "sidecar.stale",
        crate::report::loss::LossTaxonomy::DecodeDiagnostic,
    )
    .into()
}

/// A decode report and source fidelity bound to exact CADIR bytes.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(extend("additionalProperties" = true)))]
pub struct DecodeSidecar {
    /// Exact IR wire version shared with the CADIR document.
    ir_version: IrVersion,
    /// SHA-256 of the exact CADIR bytes this sidecar describes.
    pub ir_sha256: Sha256Digest,
    /// Native decode transfer report.
    #[cfg_attr(
        feature = "schema",
        schemars(with = "BTreeMap<String, serde_json::Value>")
    )]
    pub report: SidecarReport,
    /// Decode-time annotations and retained source records.
    #[cfg_attr(feature = "schema", schemars(with = "SourceFidelity"))]
    pub fidelity: Option<SourceFidelity>,
}

impl Serialize for DecodeSidecar {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let fidelity = self
            .fidelity
            .as_ref()
            .ok_or_else(|| serde::ser::Error::custom("unread fidelity cannot be written"))?;
        BoundSidecar {
            ir_sha256: &self.ir_sha256,
            report: &self.report,
            fidelity: FidelityWrite::of(fidelity),
        }
        .serialize(serializer)
    }
}

struct BoundSidecar<'a, R: ?Sized> {
    ir_sha256: &'a Sha256Digest,
    report: &'a R,
    fidelity: FidelityWrite<'a>,
}

impl<R: Serialize + ?Sized> Serialize for BoundSidecar<'_, R> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct;
        let mut sidecar = serializer.serialize_struct("DecodeSidecar", 4)?;
        sidecar.serialize_field("ir_version", &IrVersion)?;
        sidecar.serialize_field("ir_sha256", self.ir_sha256)?;
        sidecar.serialize_field("report", self.report)?;
        sidecar.serialize_field("fidelity", &self.fidelity)?;
        sidecar.end()
    }
}

/// A decode report understood by this reader, or its original JSON object.
#[derive(Debug, Clone, PartialEq)]
pub enum SidecarReport {
    /// A report understood by this reader.
    Read(Box<DecodeReport>),
    /// A report retained for a later reader.
    Unread(serde_json::Map<String, serde_json::Value>),
}

impl Serialize for SidecarReport {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Read(report) => report.serialize(serializer),
            Self::Unread(report) => report.serialize(serializer),
        }
    }
}

impl From<DecodeReport> for SidecarReport {
    fn from(report: DecodeReport) -> Self {
        Self::Read(Box::new(report))
    }
}

impl SidecarReport {
    /// Returns the report when this reader understands it.
    #[must_use]
    pub fn typed(&self) -> Option<&DecodeReport> {
        match self {
            Self::Read(report) => Some(report),
            Self::Unread(_) => None,
        }
    }
}

/// The diagnostic for a report retained without interpreting it.
#[must_use]
#[doc(hidden)]
pub fn sidecar_report_unread_kind() -> crate::report::loss::LossKind {
    crate::report::loss::NamespacedLossKind::new(
        crate::loss_namespace!("decode"),
        "sidecar.report-unread",
        crate::report::loss::LossTaxonomy::DecodeDiagnostic,
    )
    .into()
}

/// The diagnostic for fidelity this reader cannot interpret.
#[must_use]
#[doc(hidden)]
pub fn sidecar_fidelity_unread_kind() -> crate::report::loss::LossKind {
    crate::report::loss::NamespacedLossKind::new(
        crate::loss_namespace!("decode"),
        "sidecar.fidelity-unread",
        crate::report::loss::LossTaxonomy::DecodeDiagnostic,
    )
    .into()
}

impl DecodeSidecar {
    /// Binds decode metadata to a previously computed CADIR SHA-256 digest.
    pub fn bind_sha256(
        ir_sha256: Sha256Digest,
        report: impl Into<SidecarReport>,
        fidelity: SourceFidelity,
    ) -> Self {
        Self {
            ir_version: IrVersion,
            ir_sha256,
            report: report.into(),
            fidelity: Some(fidelity),
        }
    }

    /// Writes as canonical JSON the sidecar that [`Self::bind_sha256`] binds
    /// of `report` and of `fidelity`, with `annotations` in place of the
    /// annotations of `fidelity` and without the records `fidelity` retains
    /// only for a CADIR read. `fidelity` is not copied.
    ///
    /// # Errors
    ///
    /// Refuses a non-finite float, as [`Self::to_canonical_json`] does, and
    /// fails where `writer` fails.
    pub fn write_bound<R: Serialize + ?Sized>(
        writer: &mut dyn std::io::Write,
        ir_sha256: &Sha256Digest,
        report: &R,
        fidelity: &SourceFidelity,
        annotations: &Annotations,
    ) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
        let workers = cadmpeg_core::parallelism();
        let map_entries = annotations
            .provenance
            .len()
            .checked_add(annotations.exactness().len())
            .and_then(|n| n.checked_add(fidelity.retained_records.len()));
        let has_large_inline = fidelity.retained_records.values().any(|record| {
            record.bytes.data().is_some() && record.bytes.byte_len() > STREAM_RETAINED_THRESHOLD
        });
        if (workers > 1 && map_entries.is_none_or(|n| n >= 512)) || has_large_inline {
            return write_bound_parallel(writer, ir_sha256, report, fidelity, annotations, workers);
        }
        Self::write_bound_serial(writer, ir_sha256, report, fidelity, annotations)
    }

    pub(crate) fn write_bound_serial<R: Serialize + ?Sized>(
        writer: &mut dyn std::io::Write,
        ir_sha256: &Sha256Digest,
        report: &R,
        fidelity: &SourceFidelity,
        annotations: &Annotations,
    ) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
        let sidecar = BoundSidecar {
            ir_sha256,
            report,
            fidelity: FidelityWrite {
                fidelity,
                annotations,
                left_out: Some(&fidelity.cadir_stubs),
            },
        };
        crate::hash::finite_json::write_json_erased(
            crate::hash::finite_json::admission::CanonicalAdmission::unlimited(),
            crate::hash::finite_json::JsonFloats::Canonical,
            None,
            writer,
            &|serializer| sidecar.serialize(serializer),
        )
    }

    /// Returns whether this sidecar is bound to the supplied CADIR bytes.
    pub fn matches(&self, ir_bytes: &[u8]) -> bool {
        self.ir_sha256 == Sha256Digest::digest(ir_bytes)
    }

    /// Serializes this sidecar as canonical JSON.
    ///
    /// # Errors
    ///
    /// Refuses a non-finite float: the sidecar is an IR document and takes
    /// the same write route as every other.
    pub fn to_canonical_json(
        &self,
    ) -> Result<String, crate::hash::finite_json::CanonicalJsonError> {
        crate::hash::finite_json::to_canonical_json_string(self)
    }

    /// Parses a decode sidecar.
    pub fn read(
        text: &str,
    ) -> Result<(Self, Vec<crate::report::loss::LossNote>), DecodeSidecarParseError> {
        use crate::report::{loss::LossNote, Severity};
        use serde::de::Error as _;
        let parse = || -> Result<_, serde_json::Error> {
            let mut deserializer = crate::bounds::deserializer(text)?;
            let mut fields =
                cadmpeg_core::distinct_keys::btree_map::<_, String, &serde_json::value::RawValue>(
                    &mut deserializer,
                )?;
            deserializer.end()?;
            let mut take = |name: &'static str| {
                fields
                    .remove(name)
                    .ok_or_else(|| serde_json::Error::custom(format!("missing field `{name}`")))
            };
            let ir_version = crate::bounds::read_json::<IrVersion>(take("ir_version")?.get())
                .map_err(|error| serde_json::Error::custom(format!("ir_version: {error}")))?;
            let ir_sha256 = crate::bounds::read_json(take("ir_sha256")?.get())?;
            let raw_fidelity = take("fidelity")?.get();
            let mut notes = Vec::new();
            let fidelity = match crate::bounds::read_json(raw_fidelity) {
                Ok(fidelity) => Some(fidelity),
                Err(error) => {
                    let mut fidelity_parser = crate::bounds::deserializer(raw_fidelity)?;
                    cadmpeg_core::distinct_keys::json_object(&mut fidelity_parser)?;
                    fidelity_parser.end()?;
                    notes.push(
                        LossNote::new(
                            sidecar_fidelity_unread_kind(),
                            format!("decode sidecar fidelity is unread: {error}"),
                        )
                        .with_severity(Severity::Warning),
                    );
                    None
                }
            };
            let raw_report = take("report")?.get();
            let report = match crate::bounds::read_json::<DecodeReport>(raw_report) {
                Ok(report) => SidecarReport::Read(Box::new(report)),
                Err(error) => {
                    let mut deserializer = crate::bounds::deserializer(raw_report)?;
                    let object = cadmpeg_core::distinct_keys::json_object(&mut deserializer)?;
                    deserializer.end()?;
                    notes.push(
                        LossNote::new(
                            sidecar_report_unread_kind(),
                            format!("decode sidecar report is unread: {error}"),
                        )
                        .with_severity(Severity::Warning),
                    );
                    SidecarReport::Unread(object)
                }
            };
            for name in fields.keys() {
                notes.push(
                    crate::report::loss::read::ReadLossCode::MemberIgnored
                        .note(format!("decode sidecar member `{name}` is ignored")),
                );
            }
            Ok((
                Self {
                    ir_version,
                    ir_sha256,
                    report,
                    fidelity,
                },
                notes,
            ))
        };
        parse().map_err(DecodeSidecarParseError)
    }
}

/// Returns the sidecar path for a CADIR path.
///
/// The sidecar is named after the CADIR file, so a path that names no file has
/// no sidecar path and answers `None`. `Path::file_name` answers `None` for the
/// empty path, for a path that is a root, and for a path whose last component
/// is `..`. The remaining paths all have a name, so `with_file_name` replaces
/// it.
pub fn decode_sidecar_path(path: &Path) -> Option<PathBuf> {
    let file_name = path.file_name()?;
    let stem = match (path.extension(), path.file_stem()) {
        (Some(extension), Some(stem)) if extension == "json" => stem,
        _ if file_name == ".json" => std::ffi::OsStr::new(""),
        _ => file_name,
    };
    let mut sidecar_name = stem.to_os_string();
    sidecar_name.push(".fidelity.json");
    Some(path.with_file_name(sidecar_name))
}

/// Failure parsing a decode sidecar.
#[derive(Debug, thiserror::Error)]
#[error("invalid decode-sidecar JSON: {0}")]
pub struct DecodeSidecarParseError(serde_json::Error);

/// The identity or the stream name that a text of a component has in the
/// document that places the component. `None` keeps the text.
pub type Moved<'m> = &'m dyn Fn(&str) -> Option<String>;

/// The retained image of a source record: its bytes, or the length and digest
/// of bytes that are not retained.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RetainedBytes {
    /// The source bytes themselves. Their length and digest are functions of
    /// them, so neither is stored.
    Inline {
        /// Retained source bytes.
        #[serde(with = "crate::bytes::arc_bytes")]
        #[cfg_attr(feature = "schema", schemars(with = "String"))]
        data: Arc<[u8]>,
    },
    /// Unavailable source bytes, described by their length and digest.
    Digest {
        /// Number of source bytes.
        byte_len: u64,
        /// Lowercase hexadecimal SHA-256 of the source bytes.
        sha256: Sha256Digest,
    },
}

impl RetainedBytes {
    /// Returns the number of source bytes.
    #[must_use]
    pub fn byte_len(&self) -> u64 {
        match self {
            Self::Inline { data } => cadmpeg_core::decode::u64_from_index(data.len()),
            Self::Digest { byte_len, .. } => *byte_len,
        }
    }

    /// Returns the lowercase hexadecimal SHA-256 of the source bytes.
    #[must_use]
    pub fn sha256(&self) -> String {
        match self {
            Self::Inline { data } => crate::hash::sha256_hex(data),
            Self::Digest { sha256, .. } => sha256.as_str().to_owned(),
        }
    }

    /// Returns the source bytes when they are retained.
    #[must_use]
    pub fn data(&self) -> Option<&[u8]> {
        match self {
            Self::Inline { data } => Some(data),
            Self::Digest { .. } => None,
        }
    }
}

/// Source bytes retained for native recovery or replay.
///
/// The record is addressed by its id in
/// [`SourceFidelity::retained_records`], so it carries no id of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(try_from = "RetainedSourceRecordWire")]
pub struct RetainedSourceRecord {
    /// Source stream containing the record.
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    stream: SourceOwner,
    /// First byte offset in the source stream.
    offset: u64,
    /// Retained image of the source bytes.
    bytes: RetainedBytes,
    /// Content classes the bytes can hold where the decoder keeps the record
    /// without decoding it.
    #[serde(serialize_with = "cadmpeg_core::distinct_keys::set::serialize")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<ArenaClass>"))]
    untyped: BTreeSet<ArenaClass>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct RetainedSourceRecordWire {
    /// Source stream containing the record.
    #[cfg_attr(feature = "schema", schemars(with = "String"))]
    stream: SourceOwner,
    /// First byte offset in the source stream.
    offset: u64,
    /// Retained image of the source bytes.
    bytes: RetainedBytes,
    /// Content classes the bytes can hold where the decoder keeps the record
    /// without decoding it.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::set::deserialize")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<ArenaClass>"))]
    untyped: BTreeSet<ArenaClass>,
}

/// A source record's exclusive end offset exceeds the offset domain.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("source record {record}: offset {offset} + {byte_len} bytes exceeds u64")]
pub struct SourceExtentError {
    /// Identity or stream spelling of the affected record.
    pub record: String,
    /// First byte offset.
    pub offset: u64,
    /// Byte length.
    pub byte_len: u64,
}

impl From<SourceExtentError> for cadmpeg_core::CodecError {
    fn from(error: SourceExtentError) -> Self {
        Self::Malformed(error.to_string())
    }
}

fn require_extent(record: &str, offset: u64, byte_len: u64) -> Result<(), SourceExtentError> {
    offset
        .checked_add(byte_len)
        .map(|_| ())
        .ok_or_else(|| SourceExtentError {
            record: record.to_owned(),
            offset,
            byte_len,
        })
}

impl TryFrom<RetainedSourceRecordWire> for RetainedSourceRecord {
    type Error = SourceExtentError;

    fn try_from(wire: RetainedSourceRecordWire) -> Result<Self, Self::Error> {
        Ok(Self::from_bytes(wire.stream, wire.offset, wire.bytes)?.with_untyped(wire.untyped))
    }
}

impl RetainedSourceRecord {
    /// Retain a whole source stream. Its start is zero, so its extent fits.
    #[must_use]
    pub fn whole(stream: impl Into<SourceOwner>, data: Vec<u8>) -> Self {
        Self {
            stream: stream.into(),
            offset: 0,
            bytes: RetainedBytes::Inline { data: data.into() },
            untyped: BTreeSet::new(),
        }
    }

    /// Records a source record from a retained image already in hand.
    pub fn from_bytes(
        stream: impl Into<SourceOwner>,
        offset: u64,
        bytes: RetainedBytes,
    ) -> Result<Self, SourceExtentError> {
        let stream = stream.into();
        require_extent(stream.as_str(), offset, bytes.byte_len())?;
        Ok(Self {
            stream,
            offset,
            bytes,
            untyped: BTreeSet::new(),
        })
    }

    /// Marks the record as kept without decoding: an unknown record type, a
    /// skipped region, or a given-up part, with the content classes its bytes
    /// can hold. The classes join any already marked.
    #[must_use]
    pub fn with_untyped(mut self, classes: impl IntoIterator<Item = ArenaClass>) -> Self {
        self.untyped.extend(classes);
        self
    }

    /// Returns the content classes the record's bytes can hold where the
    /// decoder kept it without decoding it. Empty for a decoded record.
    #[must_use]
    pub fn untyped(&self) -> &BTreeSet<ArenaClass> {
        &self.untyped
    }

    /// Returns the source stream containing the record.
    #[must_use]
    pub fn stream(&self) -> &str {
        self.stream.as_str()
    }

    /// Assign a containing source owner without changing the admitted byte extent.
    #[must_use]
    pub fn with_owner(mut self, stream: impl Into<SourceOwner>) -> Self {
        self.stream = stream.into();
        self
    }

    /// Returns the first byte offset in the source stream.
    #[must_use]
    pub const fn offset(&self) -> u64 {
        self.offset
    }

    /// Returns the number of source bytes.
    #[must_use]
    pub fn byte_len(&self) -> u64 {
        self.bytes.byte_len()
    }

    /// Returns the exclusive end offset admitted by construction.
    #[must_use]
    pub fn end_offset(&self) -> u64 {
        let mut end = self.offset;
        if let Some(sum) = self.offset.checked_add(self.bytes.byte_len()) {
            end = sum;
        }
        end
    }

    /// Returns the lowercase hexadecimal SHA-256 of the source bytes.
    #[must_use]
    pub fn sha256(&self) -> String {
        self.bytes.sha256()
    }

    /// Returns the retained bytes when available.
    #[must_use]
    pub fn data(&self) -> Option<&[u8]> {
        self.bytes.data()
    }

    fn from_unknown(
        stream: SourceOwner,
        record: UnknownRecord,
    ) -> Result<(UnknownId, Self), NativeConvertError> {
        let (id, offset, raw, untyped) = record.into_parts();
        let bytes = match raw {
            crate::native::unknown::RawRetainedBytes::Inline { data } => {
                RetainedBytes::Inline { data }
            }
            crate::native::unknown::RawRetainedBytes::Digest { byte_len, sha256 } => {
                RetainedBytes::Digest {
                    byte_len,
                    sha256: Sha256Digest::try_from(sha256).map_err(|error| {
                        NativeConvertError::InvalidCollection(format!(
                            "retained record {id}: {error}"
                        ))
                    })?,
                }
            }
        };
        let retained = Self::from_bytes(stream, offset, bytes)
            .map_err(|error| {
                NativeConvertError::InvalidCollection(format!("retained record {id}: {error}"))
            })?
            .with_untyped(untyped);
        Ok((id, retained))
    }
}

/// The narrower digests a codec's patch path compares to find what changed,
/// under the keys its format specification lists (§3.1, Rule B).
pub type CodecDigests = BTreeMap<NonBlankString, Sha256Digest>;

/// Decode-time source digests, annotations, and retained native records.
///
/// Retained identities are admitted only through checked insertion.
///
/// ```compile_fail
/// use cadmpeg_ir::hash::digest::Sha256Digest;
/// let mut fidelity = cadmpeg_ir::SourceFidelity::new(Sha256Digest::digest(b"source"));
/// fidelity.retained_records().clear();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[cfg_attr(feature = "schema", schemars(with = "SourceFidelityWire"))]
#[serde(try_from = "SourceFidelityWire")]
pub struct SourceFidelity {
    /// SHA-256 of the decode's root file.
    pub decode_digest: Sha256Digest,
    /// SHA-256 of each component file of the decode, keyed by its `File`
    /// product definition. The root definition, whose file `decode_digest`
    /// covers, has no entry.
    pub file_digests: BTreeMap<ProductDefinitionId, Sha256Digest>,
    /// SHA-256 of the canonical JSON of the document the decode returned,
    /// which the decode wrapper takes after it sets `scope` and normalizes;
    /// `None` where that document has no canonical JSON.
    pub content_digest: Option<Sha256Digest>,
    /// The digests by which the decoding codec's patch path finds what
    /// changed; only that codec reads them.
    pub codec_digests: CodecDigests,
    /// Sparse source locations and conversion exactness.
    pub annotations: Annotations,
    /// Native records retained for recovery or replay, keyed by record id.
    retained_records: BTreeMap<UnknownId, RetainedSourceRecord>,
    pub(crate) cadir_stubs: BTreeSet<String>,
    pub(crate) cadir_dropped: BTreeSet<String>,
    pub(crate) cadir_parts: BTreeSet<String>,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
struct SourceFidelityWire {
    /// SHA-256 of the decode's root file.
    decode_digest: Sha256Digest,
    /// SHA-256 of each component file, keyed by its `File` definition.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    file_digests: BTreeMap<ProductDefinitionId, Sha256Digest>,
    /// SHA-256 of the canonical JSON of the document the decode returned,
    /// absent where that document has no canonical JSON.
    #[serde(default, deserialize_with = "deserialize_content_digest")]
    content_digest: Option<Sha256Digest>,
    /// The decoding codec's narrower digests, keyed as its format
    /// specification lists.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    codec_digests: CodecDigests,
    /// Union of the retained records' untyped classes.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::set::deserialize")]
    #[cfg_attr(feature = "schema", schemars(with = "BTreeSet<ArenaClass>"))]
    unrepresented: BTreeSet<ArenaClass>,
    /// Sparse source locations and conversion exactness.
    annotations: Annotations,
    /// Native records retained for recovery or replay, keyed by record id.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    retained_records: BTreeMap<UnknownId, RetainedSourceRecord>,
}

cadmpeg_core::named_optional_field!(deserialize_content_digest, Sha256Digest, "content_digest");

impl TryFrom<SourceFidelityWire> for SourceFidelity {
    type Error = String;

    fn try_from(wire: SourceFidelityWire) -> Result<Self, Self::Error> {
        let fidelity = Self {
            decode_digest: wire.decode_digest,
            file_digests: wire.file_digests,
            content_digest: wire.content_digest,
            codec_digests: wire.codec_digests,
            annotations: wire.annotations,
            retained_records: wire.retained_records,
            cadir_stubs: BTreeSet::new(),
            cadir_dropped: BTreeSet::new(),
            cadir_parts: BTreeSet::new(),
        };
        let derived = fidelity.unrepresented();
        if wire.unrepresented != derived {
            return Err(format!(
                "unrepresented classes [{}] differ from the union of the retained records' \
                 untyped classes [{}]",
                class_list(&wire.unrepresented),
                class_list(&derived),
            ));
        }
        Ok(fidelity)
    }
}

/// Returns the sidecar wire name of an arena class (`model`, `design`, or
/// `process`).
#[must_use]
#[doc(hidden)]
pub const fn arena_class_name(class: ArenaClass) -> &'static str {
    match class {
        ArenaClass::Model => "model",
        ArenaClass::Design => "design",
        ArenaClass::Process => "process",
    }
}

pub(crate) fn class_list(classes: &BTreeSet<ArenaClass>) -> String {
    classes
        .iter()
        .map(|class| arena_class_name(*class))
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Serialize)]
struct SourceFidelityWriteWire<'a> {
    decode_digest: &'a Sha256Digest,
    file_digests: &'a BTreeMap<ProductDefinitionId, Sha256Digest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    content_digest: Option<&'a Sha256Digest>,
    codec_digests: &'a CodecDigests,
    #[serde(serialize_with = "cadmpeg_core::distinct_keys::set::serialize")]
    unrepresented: BTreeSet<ArenaClass>,
    annotations: &'a Annotations,
    retained_records: RetainedWrite<'a>,
}

#[derive(Clone, Copy)]
struct FidelityWrite<'a> {
    fidelity: &'a SourceFidelity,
    annotations: &'a Annotations,
    left_out: Option<&'a BTreeSet<String>>,
}

impl<'a> FidelityWrite<'a> {
    fn of(fidelity: &'a SourceFidelity) -> Self {
        Self {
            fidelity,
            annotations: &fidelity.annotations,
            left_out: None,
        }
    }

    fn retained_records(self) -> RetainedWrite<'a> {
        RetainedWrite {
            records: &self.fidelity.retained_records,
            left_out: self.left_out.filter(|left_out| !left_out.is_empty()),
        }
    }

    fn serialize_erased(
        self,
        serializer: cadmpeg_core::serde_erase::SerAdapter<'_>,
    ) -> Result<(), cadmpeg_core::serde_erase::SerError> {
        let fidelity = self.fidelity;
        let retained_records = self.retained_records();
        SourceFidelityWriteWire {
            decode_digest: &fidelity.decode_digest,
            file_digests: &fidelity.file_digests,
            content_digest: fidelity.content_digest.as_ref(),
            codec_digests: &fidelity.codec_digests,
            unrepresented: unrepresented(retained_records.kept().map(|(_, record)| record)),
            annotations: self.annotations,
            retained_records,
        }
        .serialize(serializer)
    }
}

impl Serialize for FidelityWrite<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        cadmpeg_core::serde_erase::serialize_with(serializer, |adapter| {
            self.serialize_erased(adapter)
        })
    }
}

fn write_bound_parallel<R: Serialize + ?Sized>(
    writer: &mut dyn std::io::Write,
    ir_sha256: &Sha256Digest,
    report: &R,
    fidelity: &SourceFidelity,
    annotations: &Annotations,
    workers: usize,
) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
    let retained = RetainedWrite {
        records: &fidelity.retained_records,
        left_out: (!fidelity.cadir_stubs.is_empty()).then_some(&fidelity.cadir_stubs),
    };
    let bound = BoundSidecar {
        ir_sha256,
        report,
        fidelity: FidelityWrite {
            fidelity,
            annotations,
            left_out: retained.left_out,
        },
    };
    stream_bound_value(writer, annotations, &retained, workers, &bound)
}

fn stream_bound_value<T: Serialize + ?Sized>(
    writer: &mut dyn std::io::Write,
    annotations: &Annotations,
    retained: &RetainedWrite<'_>,
    workers: usize,
    value: &T,
) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
    use crate::hash::finite_json::CanonicalJsonError;
    use cadmpeg_core::finite_json::{render_pretty_at, JsonFloats};

    #[derive(Clone, Copy)]
    enum StreamMode {
        Root,
        Fidelity,
        Annotations,
    }
    #[derive(Debug)]
    struct StreamErr(CanonicalJsonError);
    impl std::fmt::Display for StreamErr {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            self.0.fmt(f)
        }
    }
    impl std::error::Error for StreamErr {}
    impl serde::ser::Error for StreamErr {
        fn custom<M: std::fmt::Display>(msg: M) -> Self {
            Self(CanonicalJsonError::Serialize(serde::ser::Error::custom(
                msg,
            )))
        }
    }
    fn write_err(e: std::io::Error) -> StreamErr {
        StreamErr(CanonicalJsonError::from(
            cadmpeg_core::finite_json::FiniteJsonError::Write(e),
        ))
    }
    struct StreamCtx<'a, 'w> {
        writer: &'w mut dyn std::io::Write,
        mode: StreamMode,
        level: usize,
        has_field: bool,
        annotations: &'a Annotations,
        retained: &'a RetainedWrite<'a>,
        workers: usize,
    }
    macro_rules! unsupported {
        ($($name:ident($($arg:ty),*) -> $ret:ty;)*) => {
            $(fn $name(self, $(_: $arg),*) -> Result<$ret, StreamErr> {
                Err(serde::ser::Error::custom("unexpected shape in sidecar"))
            })*
        };
    }
    impl serde::Serializer for StreamCtx<'_, '_> {
        type Ok = ();
        type Error = StreamErr;
        type SerializeSeq = serde::ser::Impossible<(), StreamErr>;
        type SerializeTuple = serde::ser::Impossible<(), StreamErr>;
        type SerializeTupleStruct = serde::ser::Impossible<(), StreamErr>;
        type SerializeTupleVariant = serde::ser::Impossible<(), StreamErr>;
        type SerializeMap = serde::ser::Impossible<(), StreamErr>;
        type SerializeStruct = Self;
        type SerializeStructVariant = serde::ser::Impossible<(), StreamErr>;
        unsupported! {
            serialize_bool(bool) -> (); serialize_i8(i8) -> (); serialize_i16(i16) -> ();
            serialize_i32(i32) -> (); serialize_i64(i64) -> (); serialize_u8(u8) -> ();
            serialize_u16(u16) -> (); serialize_u32(u32) -> (); serialize_u64(u64) -> ();
            serialize_f32(f32) -> (); serialize_f64(f64) -> (); serialize_char(char) -> ();
            serialize_str(&str) -> (); serialize_bytes(&[u8]) -> (); serialize_none() -> ();
            serialize_unit() -> (); serialize_unit_struct(&'static str) -> ();
            serialize_unit_variant(&'static str, u32, &'static str) -> ();
            serialize_seq(Option<usize>) -> Self::SerializeSeq;
            serialize_tuple(usize) -> Self::SerializeTuple;
            serialize_tuple_struct(&'static str, usize) -> Self::SerializeTupleStruct;
            serialize_tuple_variant(&'static str, u32, &'static str, usize) -> Self::SerializeTupleVariant;
            serialize_map(Option<usize>) -> Self::SerializeMap;
            serialize_struct_variant(&'static str, u32, &'static str, usize) -> Self::SerializeStructVariant;
        }
        fn serialize_some<V: Serialize + ?Sized>(self, v: &V) -> Result<(), StreamErr> {
            v.serialize(self)
        }
        fn serialize_newtype_struct<V: Serialize + ?Sized>(
            self,
            _: &'static str,
            v: &V,
        ) -> Result<(), StreamErr> {
            v.serialize(self)
        }
        fn serialize_newtype_variant<V: Serialize + ?Sized>(
            self,
            _: &'static str,
            _: u32,
            _: &'static str,
            _: &V,
        ) -> Result<(), StreamErr> {
            Err(serde::ser::Error::custom("unexpected variant in sidecar"))
        }
        fn serialize_struct(mut self, _: &'static str, _: usize) -> Result<Self, StreamErr> {
            self.writer.write_all(b"{\n").map_err(write_err)?;
            self.has_field = false;
            Ok(self)
        }
    }
    impl serde::ser::SerializeStruct for StreamCtx<'_, '_> {
        type Ok = ();
        type Error = StreamErr;
        fn serialize_field<V: Serialize + ?Sized>(
            &mut self,
            key: &'static str,
            value: &V,
        ) -> Result<(), StreamErr> {
            if self.has_field {
                self.writer.write_all(b",\n").map_err(write_err)?;
            }
            self.has_field = true;
            let field_level = self
                .level
                .checked_add(1_usize)
                .ok_or_else(|| write_err(std::io::Error::other("JSON level overflow")))?;
            let indent_bytes = field_level
                .checked_mul(2_usize)
                .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
            let prefix_cap = indent_bytes
                .checked_add(key.len())
                .and_then(|n| n.checked_add(4_usize))
                .ok_or_else(|| write_err(std::io::Error::other("JSON prefix overflow")))?;
            let mut prefix = Vec::new();
            prefix
                .try_reserve_exact(prefix_cap)
                .map_err(|_| write_err(std::io::Error::other("JSON prefix allocation failed")))?;
            prefix.extend(std::iter::repeat(b' ').take(indent_bytes));
            prefix.push(b'"');
            prefix.extend_from_slice(key.as_bytes());
            prefix.extend_from_slice(b"\": ");
            match (self.mode, key) {
                (StreamMode::Root, "fidelity") => {
                    self.writer.write_all(&prefix).map_err(write_err)?;
                    return value.serialize(StreamCtx {
                        writer: &mut *self.writer,
                        mode: StreamMode::Fidelity,
                        level: field_level,
                        has_field: false,
                        annotations: self.annotations,
                        retained: self.retained,
                        workers: self.workers,
                    });
                }
                (StreamMode::Fidelity, "annotations") => {
                    self.writer.write_all(&prefix).map_err(write_err)?;
                    return value.serialize(StreamCtx {
                        writer: &mut *self.writer,
                        mode: StreamMode::Annotations,
                        level: field_level,
                        has_field: false,
                        annotations: self.annotations,
                        retained: self.retained,
                        workers: self.workers,
                    });
                }
                (StreamMode::Fidelity, "retained_records") => {
                    self.writer.write_all(&prefix).map_err(write_err)?;
                    let entries: Vec<(&UnknownId, &RetainedSourceRecord)> =
                        self.retained.kept().collect();
                    return write_retained_records_streaming(
                        self.writer,
                        field_level,
                        &entries,
                        128,
                        self.workers,
                    )
                    .map_err(StreamErr);
                }
                (StreamMode::Annotations, "provenance") => {
                    self.writer.write_all(&prefix).map_err(write_err)?;
                    let prov: Vec<_> = self.annotations.provenance.iter().collect();
                    return write_map_parallel(self.writer, field_level, &prov, 1024, self.workers)
                        .map_err(StreamErr);
                }
                (StreamMode::Annotations, "exactness") => {
                    self.writer.write_all(&prefix).map_err(write_err)?;
                    let exact: Vec<_> = self.annotations.exactness().iter().collect();
                    return write_map_parallel(
                        self.writer,
                        field_level,
                        &exact,
                        1024,
                        self.workers,
                    )
                    .map_err(StreamErr);
                }
                _ => {}
            }
            render_pretty_at(field_level, JsonFloats::Canonical, &mut prefix, &|s| {
                value.serialize(s)
            })
            .map_err(|e| StreamErr(CanonicalJsonError::from(e)))?;
            self.writer.write_all(&prefix).map_err(write_err)
        }
        fn end(self) -> Result<(), StreamErr> {
            let indent = self
                .level
                .checked_mul(2_usize)
                .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
            let cap = indent
                .checked_add(2_usize)
                .ok_or_else(|| write_err(std::io::Error::other("JSON closing buffer overflow")))?;
            let mut close = Vec::new();
            close.try_reserve_exact(cap).map_err(|_| {
                write_err(std::io::Error::other(
                    "JSON closing buffer allocation failed",
                ))
            })?;
            if self.has_field {
                close.push(b'\n');
            }
            // discarded-value: overflow check guards subsequent extend
            let _ = close
                .len()
                .checked_add(indent)
                .ok_or_else(|| write_err(std::io::Error::other("JSON closing buffer overflow")))?;
            close.extend(std::iter::repeat(b' ').take(indent));
            close.push(b'}');
            self.writer.write_all(&close).map_err(write_err)
        }
    }

    value
        .serialize(StreamCtx {
            writer,
            mode: StreamMode::Root,
            level: 0,
            has_field: false,
            annotations,
            retained,
            workers,
        })
        .map_err(|e| e.0)
}

const STREAM_RETAINED_THRESHOLD: u64 = 4 << 20;

fn write_retained_records_streaming(
    writer: &mut dyn std::io::Write,
    level: usize,
    entries: &[(&UnknownId, &RetainedSourceRecord)],
    chunk_size: usize,
    workers: usize,
) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
    use crate::hash::finite_json::CanonicalJsonError;

    let write_err = |e: std::io::Error| {
        CanonicalJsonError::from(cadmpeg_core::finite_json::FiniteJsonError::Write(e))
    };
    if entries.is_empty() {
        return writer.write_all(b"{}").map_err(write_err);
    }
    writer.write_all(b"{\n").map_err(write_err)?;

    let is_streamed = |record: &RetainedSourceRecord| -> bool {
        record.bytes.data().is_some() && record.bytes.byte_len() > STREAM_RETAINED_THRESHOLD
    };
    let entry_level = level
        .checked_add(1_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON nesting depth overflow")))?;
    let mut run_start = 0usize;
    let total = entries.len();
    for idx in 0..total {
        if !is_streamed(entries[idx].1) {
            continue;
        }
        write_entries(
            writer,
            entry_level,
            &entries[run_start..idx],
            false,
            chunk_size,
            workers,
        )?;
        let (key, record) = entries[idx];
        let is_last = idx.checked_add(1_usize) == Some(total);
        write_retained_record_streaming(writer, entry_level, key, record, !is_last, workers)?;
        run_start = idx
            .checked_add(1_usize)
            .ok_or_else(|| write_err(std::io::Error::other("entry index overflow")))?;
    }
    write_entries(
        writer,
        entry_level,
        &entries[run_start..total],
        true,
        chunk_size,
        workers,
    )?;

    let indent_bytes = level
        .checked_mul(2_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
    let suffix_cap = indent_bytes
        .checked_add(1_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON suffix overflow")))?;
    let mut suffix = Vec::new();
    suffix
        .try_reserve_exact(suffix_cap)
        .map_err(|_| write_err(std::io::Error::other("JSON suffix allocation failed")))?;
    suffix.extend(std::iter::repeat(b' ').take(indent_bytes));
    suffix.push(b'}');
    writer.write_all(&suffix).map_err(write_err)?;
    Ok(())
}

fn write_entries<K: Serialize + Sync, V: Serialize + Sync>(
    writer: &mut dyn std::io::Write,
    entry_level: usize,
    entries: &[(&K, &V)],
    is_last: bool,
    chunk_size: usize,
    workers: usize,
) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
    use crate::hash::finite_json::CanonicalJsonError;
    use cadmpeg_core::finite_json::{JsonFloats, PrettyBatch};
    use cadmpeg_core::parallelism::{stream, Window};

    if entries.is_empty() {
        return Ok(());
    }
    let write_err = |e: std::io::Error| {
        CanonicalJsonError::from(cadmpeg_core::finite_json::FiniteJsonError::Write(e))
    };
    let render_chunk_into = |slice: &[(&K, &V)],
                             is_last: bool,
                             out: &mut Vec<u8>,
                             batch: &mut PrettyBatch|
     -> Result<(), CanonicalJsonError> {
        let indent_bytes = 2_usize
            .checked_mul(entry_level)
            .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
        for (idx, (key, value)) in slice.iter().enumerate() {
            // discarded-value: overflow check guards subsequent extend
            let _ = out
                .len()
                .checked_add(indent_bytes)
                .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
            out.try_reserve(indent_bytes)
                .map_err(|_| write_err(std::io::Error::other("JSON indent allocation failed")))?;
            out.extend(std::iter::repeat(b' ').take(indent_bytes));
            batch
                .render_serialize_at(0, out, key)
                .map_err(CanonicalJsonError::from)?;
            out.extend_from_slice(b": ");
            batch
                .render_serialize_at(entry_level, out, value)
                .map_err(CanonicalJsonError::from)?;
            if !(is_last && idx.checked_add(1_usize) == Some(slice.len())) {
                out.push(b',');
            }
            out.push(b'\n');
        }
        Ok(())
    };
    let render_chunk = |slice: &[(&K, &V)],
                        is_last: bool,
                        mut out: Vec<u8>|
     -> Result<Vec<u8>, CanonicalJsonError> {
        out.clear();
        if let Some(extra) = slice
            .len()
            .checked_mul(96_usize)
            .and_then(|need| need.checked_sub(out.capacity()))
            .filter(|&extra| extra > 0)
        {
            // discarded-value: fallible pre-allocation hint; serialization grows as needed
            let _ = out.try_reserve(extra);
        }
        let mut batch = PrettyBatch::new(JsonFloats::Canonical);
        render_chunk_into(slice, is_last, &mut out, &mut batch)?;
        Ok(out)
    };

    let chunks: Vec<&[(&K, &V)]> = entries.chunks(chunk_size).collect();
    let total_chunks = chunks.len();
    if total_chunks < 2 || workers <= 1 {
        let cap = chunk_size
            .checked_mul(96_usize)
            .ok_or_else(|| write_err(std::io::Error::other("chunk buffer size overflow")))?;
        let mut out = Vec::new();
        out.try_reserve_exact(cap)
            .map_err(|_| write_err(std::io::Error::other("chunk buffer allocation failed")))?;
        let mut batch = PrettyBatch::new(JsonFloats::Canonical);
        for (ci, chunk) in chunks.iter().enumerate() {
            out.clear();
            render_chunk_into(
                chunk,
                is_last && ci.checked_add(1_usize) == Some(total_chunks),
                &mut out,
                &mut batch,
            )?;
            writer.write_all(&out).map_err(write_err)?;
        }
        return Ok(());
    }
    let pool_cap = workers.min(total_chunks);
    let pool = std::sync::Mutex::new(Vec::<Vec<u8>>::with_capacity(pool_cap));
    let mut outcome: Result<(), CanonicalJsonError> = Ok(());
    let window_items = workers
        .checked_mul(2_usize)
        .ok_or_else(|| write_err(std::io::Error::other("stream window size overflow")))?;
    stream(
        total_chunks,
        pool_cap,
        Window {
            items: window_items,
            weight: 16 << 20,
        },
        |at| {
            let spare = pool
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop()
                .unwrap_or_default();
            render_chunk(
                chunks[at],
                is_last && at.checked_add(1_usize) == Some(total_chunks),
                spare,
            )
        },
        |res| res.as_ref().map_or(0, Vec::len),
        |_at, res| match res {
            Ok(mut bytes) => {
                let ok = if let Err(err) = writer.write_all(&bytes) {
                    outcome = Err(write_err(err));
                    false
                } else {
                    true
                };
                if bytes.capacity() <= 4 << 20 {
                    let mut guard = pool
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if guard.len() < pool_cap {
                        bytes.clear();
                        guard.push(bytes);
                    }
                }
                ok
            }
            Err(err) => {
                outcome = Err(err);
                false
            }
        },
    );
    outcome
}

fn write_retained_record_streaming(
    writer: &mut dyn std::io::Write,
    entry_level: usize,
    key: &UnknownId,
    record: &RetainedSourceRecord,
    trailing_comma: bool,
    workers: usize,
) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
    use crate::hash::finite_json::CanonicalJsonError;
    use cadmpeg_core::finite_json::{render_pretty_at, JsonFloats};

    let write_err = |e: std::io::Error| {
        CanonicalJsonError::from(cadmpeg_core::finite_json::FiniteJsonError::Write(e))
    };
    let field_level = entry_level
        .checked_add(1_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON level overflow")))?;
    let inner_level = field_level
        .checked_add(1_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON level overflow")))?;
    let Some(data) = record.bytes.data() else {
        return Err(write_err(std::io::Error::other(
            "expected inline retained bytes for streaming write",
        )));
    };
    let indent = |buf: &mut Vec<u8>, indent_level: usize| -> Result<(), CanonicalJsonError> {
        let spaces = indent_level
            .checked_mul(2_usize)
            .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
        // discarded-value: overflow check guards subsequent extend
        let _ = buf
            .len()
            .checked_add(spaces)
            .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
        buf.try_reserve(spaces)
            .map_err(|_| write_err(std::io::Error::other("JSON indent allocation failed")))?;
        buf.extend(std::iter::repeat(b' ').take(spaces));
        Ok(())
    };
    let mut head = Vec::new();
    head.try_reserve_exact(256)
        .map_err(|_| write_err(std::io::Error::other("JSON head allocation failed")))?;
    indent(&mut head, entry_level)?;
    render_pretty_at(0, JsonFloats::Canonical, &mut head, &|s| key.serialize(s))
        .map_err(CanonicalJsonError::from)?;
    head.extend_from_slice(b": {\n");
    indent(&mut head, field_level)?;
    head.extend_from_slice(b"\"stream\": ");
    render_pretty_at(field_level, JsonFloats::Canonical, &mut head, &|s| {
        record.stream.serialize(s)
    })
    .map_err(CanonicalJsonError::from)?;
    head.extend_from_slice(b",\n");
    indent(&mut head, field_level)?;
    head.extend_from_slice(b"\"offset\": ");
    render_pretty_at(field_level, JsonFloats::Canonical, &mut head, &|s| {
        record.offset.serialize(s)
    })
    .map_err(CanonicalJsonError::from)?;
    head.extend_from_slice(b",\n");
    indent(&mut head, field_level)?;
    head.extend_from_slice(b"\"bytes\": {\n");
    indent(&mut head, inner_level)?;
    head.extend_from_slice(b"\"kind\": \"inline\",\n");
    indent(&mut head, inner_level)?;
    head.extend_from_slice(b"\"data\": \"");
    writer.write_all(&head).map_err(write_err)?;

    crate::bytes::write_base64_streaming(data, writer, workers).map_err(write_err)?;

    let mut tail = Vec::new();
    tail.try_reserve_exact(128)
        .map_err(|_| write_err(std::io::Error::other("JSON tail allocation failed")))?;
    tail.extend_from_slice(b"\"\n");
    indent(&mut tail, field_level)?;
    tail.extend_from_slice(b"},\n");
    indent(&mut tail, field_level)?;
    tail.extend_from_slice(b"\"untyped\": ");
    render_pretty_at(field_level, JsonFloats::Canonical, &mut tail, &|s| {
        cadmpeg_core::distinct_keys::set::serialize(&record.untyped, s)
    })
    .map_err(CanonicalJsonError::from)?;
    tail.push(b'\n');
    indent(&mut tail, entry_level)?;
    tail.push(b'}');
    if trailing_comma {
        tail.push(b',');
    }
    tail.push(b'\n');
    writer.write_all(&tail).map_err(write_err)?;
    Ok(())
}

fn write_map_parallel<K: Serialize + Sync, V: Serialize + Sync>(
    writer: &mut dyn std::io::Write,
    level: usize,
    entries: &[(&K, &V)],
    chunk_size: usize,
    workers: usize,
) -> Result<(), crate::hash::finite_json::CanonicalJsonError> {
    use crate::hash::finite_json::CanonicalJsonError;

    let write_err = |e: std::io::Error| {
        CanonicalJsonError::from(cadmpeg_core::finite_json::FiniteJsonError::Write(e))
    };
    if entries.is_empty() {
        return writer.write_all(b"{}").map_err(write_err);
    }
    writer.write_all(b"{\n").map_err(write_err)?;

    let entry_level = level
        .checked_add(1_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON level overflow")))?;
    write_entries(writer, entry_level, entries, true, chunk_size, workers)?;

    let indent_bytes = level
        .checked_mul(2_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON indent overflow")))?;
    let suffix_cap = indent_bytes
        .checked_add(1_usize)
        .ok_or_else(|| write_err(std::io::Error::other("JSON suffix overflow")))?;
    let mut suffix = Vec::new();
    suffix
        .try_reserve_exact(suffix_cap)
        .map_err(|_| write_err(std::io::Error::other("JSON suffix allocation failed")))?;
    suffix.extend(std::iter::repeat(b' ').take(indent_bytes));
    suffix.push(b'}');
    writer.write_all(&suffix).map_err(write_err)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct RetainedWrite<'a> {
    records: &'a BTreeMap<UnknownId, RetainedSourceRecord>,
    left_out: Option<&'a BTreeSet<String>>,
}

impl<'a> RetainedWrite<'a> {
    fn kept(self) -> impl Iterator<Item = (&'a UnknownId, &'a RetainedSourceRecord)> {
        self.records.iter().filter(move |(id, _)| {
            self.left_out
                .is_none_or(|left_out| !left_out.contains(id.as_str()))
        })
    }
}

impl Serialize for RetainedWrite<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        if self.left_out.is_none() {
            return self.records.serialize(serializer);
        }
        let mut map = serializer.serialize_map(Some(self.kept().count()))?;
        for (id, record) in self.kept() {
            map.serialize_entry(id, record)?;
        }
        map.end()
    }
}

fn unrepresented<'a>(
    records: impl Iterator<Item = &'a RetainedSourceRecord>,
) -> BTreeSet<ArenaClass> {
    records
        .flat_map(|record| record.untyped.iter().copied())
        .collect()
}

impl Serialize for SourceFidelity {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        FidelityWrite::of(self).serialize(serializer)
    }
}

impl SourceFidelity {
    /// Fidelity of a decode whose root file has the given digest, with no
    /// annotations and no retained records.
    #[must_use]
    pub fn new(decode_digest: Sha256Digest) -> Self {
        Self::with_annotations(Annotations::default(), decode_digest)
    }

    /// Fidelity of a decode of the acquired root view: its digest is the
    /// SHA-256 of the root file's bytes.
    #[must_use]
    pub fn for_root(root: View<'_>) -> Self {
        Self::new(Sha256Digest::digest(root.window()))
    }

    /// Fidelity carrying the given annotations, for a decode whose root file
    /// has the given digest.
    ///
    /// The decode wrapper sets `content_digest`; until then it is absent,
    /// and a document compared with it reads as edited.
    #[must_use]
    pub fn with_annotations(annotations: Annotations, decode_digest: Sha256Digest) -> Self {
        Self {
            decode_digest,
            file_digests: BTreeMap::new(),
            content_digest: None,
            codec_digests: CodecDigests::new(),
            annotations,
            retained_records: BTreeMap::new(),
            cadir_stubs: BTreeSet::new(),
            cadir_dropped: BTreeSet::new(),
            cadir_parts: BTreeSet::new(),
        }
    }

    /// Whether this CADIR read gave up or released a record.
    #[must_use]
    pub fn has_cadir_read_losses(&self) -> bool {
        !self.cadir_parts.is_empty() || !self.cadir_dropped.is_empty()
    }

    /// Consume the source metadata without copying its retained bytes.
    pub fn into_parts(self) -> (Annotations, BTreeMap<UnknownId, RetainedSourceRecord>) {
        (self.annotations, self.retained_records)
    }

    /// Returns the classes whose source content survives in no typed document
    /// record: the union of the retained records' untyped classes.
    #[must_use]
    pub fn unrepresented(&self) -> BTreeSet<ArenaClass> {
        unrepresented(self.retained_records.values())
    }

    /// Marks a retained record as kept without decoding, with the content
    /// classes its bytes can hold. The classes join any already marked.
    pub fn mark_untyped(
        &mut self,
        id: &str,
        classes: impl IntoIterator<Item = ArenaClass>,
    ) -> Result<(), NativeConvertError> {
        let record = self.retained_records.get_mut(id).ok_or_else(|| {
            NativeConvertError::InvalidCollection(format!("no retained source record {id}"))
        })?;
        record.untyped.extend(classes);
        Ok(())
    }

    /// Whether `ir` is edited: whether `content_digest` is absent or differs
    /// from the SHA-256 of its canonical JSON (§3.1, Rule B). A document that
    /// has no canonical JSON, because it holds a non-finite number or nests
    /// past the depth a default session admits, is edited.
    ///
    /// # Errors
    ///
    /// A session ceiling of `ctx` ran out.
    pub fn edited(&self, ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<bool, CodecError> {
        let Some(stored) = self.content_digest.as_ref() else {
            return Ok(true);
        };
        match crate::document_digest::content_digest(ctx, ir) {
            Ok(digest) => Ok(digest != *stored),
            Err(crate::document_digest::DigestError::CanonicalJson(
                crate::hash::finite_json::CanonicalJsonError::Resource(error),
            )) => Err(error),
            Err(crate::document_digest::DigestError::Record(error))
                if error.resource_limit().is_some() =>
            {
                Err(error.into())
            }
            Err(_) => Ok(true),
        }
    }

    /// Append source metadata after checking every table for collisions.
    /// Both sides must describe the same root file, and a component file
    /// stated on both sides, or a codec digest stated on both sides, must
    /// have one digest. Failure leaves this source metadata unchanged.
    pub fn append(&mut self, mut other: Self) -> Result<(), cadmpeg_core::CodecError> {
        if self.decode_digest != other.decode_digest {
            return Err(cadmpeg_core::CodecError::malformed(format_args!(
                "source fidelity of root file {} cannot take the records of root file {}",
                self.decode_digest, other.decode_digest
            )));
        }
        for (definition, digest) in &other.file_digests {
            if self
                .file_digests
                .get(definition)
                .is_some_and(|existing| existing != digest)
            {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "component file of {definition} has two digests"
                )));
            }
        }
        for (key, digest) in &other.codec_digests {
            if self
                .codec_digests
                .get(key)
                .is_some_and(|existing| existing != digest)
            {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "codec digest {key} has two values"
                )));
            }
        }
        for id in other.retained_records.keys() {
            if self.retained_records.contains_key(id) {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "duplicate retained or native unknown record {id}"
                )));
            }
        }
        self.annotations.append(other.annotations)?;
        self.file_digests.append(&mut other.file_digests);
        self.codec_digests.append(&mut other.codec_digests);
        crate::annotations::merge_disjoint(&mut self.retained_records, &mut other.retained_records);
        self.cadir_stubs.append(&mut other.cadir_stubs);
        self.cadir_dropped.append(&mut other.cadir_dropped);
        self.cadir_parts.append(&mut other.cadir_parts);
        Ok(())
    }

    /// Finds a retained source record by identifier.
    pub fn retained_record(&self, id: &str) -> Option<&RetainedSourceRecord> {
        self.retained_records.get(id)
    }

    /// Borrow retained records in identity order.
    pub fn retained_records(&self) -> &BTreeMap<UnknownId, RetainedSourceRecord> {
        &self.retained_records
    }

    /// Insert one record without replacing an existing identity.
    pub fn insert_retained_record(
        &mut self,
        id: UnknownId,
        record: RetainedSourceRecord,
    ) -> Result<(), NativeConvertError> {
        match self.retained_records.entry(id) {
            Entry::Vacant(entry) => {
                entry.insert(record);
                Ok(())
            }
            Entry::Occupied(entry) => Err(duplicate_record(entry.key())),
        }
    }

    /// Remove a retained image when its source is replaced or ceases to apply.
    pub fn remove_retained_record(&mut self, id: &str) -> Option<RetainedSourceRecord> {
        self.retained_records.remove(id)
    }

    /// Retains source records without adding them to the product model.
    ///
    /// The records are consumed: their retained bytes move into the sidecar
    /// rather than being copied into it.
    pub fn retain_unknown_records(
        &mut self,
        stream: impl Into<SourceOwner>,
        records: impl IntoIterator<Item = UnknownRecord>,
    ) -> Result<(), NativeConvertError> {
        let stream = stream.into();
        let mut incoming = BTreeMap::new();
        for record in records {
            if self.retained_records.contains_key(record.id()) || incoming.contains_key(record.id())
            {
                return Err(duplicate_record(record.id()));
            }
            let (id, record) = RetainedSourceRecord::from_unknown(stream.clone(), record)?;
            incoming.insert(id, record);
        }
        self.retained_records.extend(incoming);
        Ok(())
    }

    /// Stores source bytes and native references.
    /// Both destinations are committed after all admission succeeds.
    pub fn attach_native_unknown_records(
        &mut self,
        ir: &mut CadIr,
        format: &str,
        records: Vec<UnknownRecord>,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        if records.is_empty() {
            return Ok(());
        }
        let codec = crate::native::namespace_codec(format)?;
        let mut products: Vec<crate::NativeUnknownRecord> = match ir.native.namespace_any(format) {
            Some(namespace) => namespace.arena_as_for_decode(ctx, "unknowns")?,
            None => Vec::new(),
        };
        let existing_ids: BTreeSet<&str> = ir
            .native
            .0
            .values()
            .filter_map(|namespace| namespace.arenas().get("unknowns"))
            .flatten()
            .map(crate::native::NativeRecord::id)
            .collect();
        let mut retained = BTreeMap::new();
        for record in records {
            if self.retained_records.contains_key(record.id())
                || existing_ids.contains(record.id().as_str())
                || retained.contains_key(record.id())
            {
                return Err(duplicate_record(record.id()).into());
            }
            let id = record.id().clone();
            let mut links = Vec::new();

            for link in record.links() {
                links
                    .push(crate::ids::Identity::try_from_str(link).map_err(CodecError::malformed)?);
            }

            products.push(crate::NativeUnknownRecord {
                links,
                ..crate::NativeUnknownRecord::new(id)
            });
            let stream =
                if let Some(provenance) = self.annotations.provenance.get(record.id().as_str()) {
                    SourceOwner::from(provenance.stream().to_owned())
                } else {
                    SourceOwner::Root
                };
            let (id, record) = RetainedSourceRecord::from_unknown(stream, record)?;
            retained.insert(id, record);
        }

        let mut native_records = Vec::new();

        for product in &products {
            let id = product.id.clone().into();
            let mut fields = serde_json::Map::new();
            let links = product
                .links
                .iter()
                .map(|link| serde_json::Value::String(link.as_str().to_owned()))
                .collect();
            fields.insert("links".to_owned(), serde_json::Value::Array(links));
            native_records.push(crate::native::NativeRecord::new(id, fields)?);
        }
        native_records.sort_by(|left, right| left.id().cmp(right.id()));
        if let Some(pair) = native_records
            .windows(2)
            .find(|pair| pair[0].id() == pair[1].id())
        {
            let id = pair[0].id();

            return Err(NativeConvertError::InvalidCollection(format!(
                "duplicate native unknown record {id}"
            ))
            .into());
        }

        for record in &native_records {
            if retained.contains_key(record.id()) {
                ctx.retain_bytes(u64_from_index(record.text_len()), ATTACH_UNKNOWN_RECORD)?;
            }
        }

        let arena_name = cadmpeg_core::nonblank_literal!("unknowns");

        ir.native
            .namespace_any_mut(codec)
            .arenas_mut()
            .insert(arena_name, native_records);
        self.retained_records.extend(retained);
        Ok(())
    }
}

fn duplicate_record(id: &UnknownId) -> NativeConvertError {
    NativeConvertError::InvalidCollection(format!(
        "duplicate retained or native unknown record {id}"
    ))
}

#[cfg(test)]
mod tests {
    mod admission;
    mod bound_writes;
    mod digests;
    mod sidecar_reads;
    mod unknown_keys;
    mod unrepresented;

    use cadmpeg_core::serde_erase::json;
    use std::path::{Path, PathBuf};

    use super::{decode_sidecar_path, DecodeSidecar, RetainedSourceRecord, SourceFidelity};
    use crate::document::CadIr;
    use crate::hash::digest::Sha256Digest;
    use crate::ids::UnknownId;
    use crate::native::unknown::UnknownRecord;
    use crate::report::decode::DecodeReport;

    fn record(data: &[u8]) -> RetainedSourceRecord {
        RetainedSourceRecord::whole("source", data.to_vec())
    }

    fn id(key: &str) -> UnknownId {
        UnknownId::mint(format!("synthetic:source:record#{key}")).expect("fixture identity")
    }

    fn root_digest() -> Sha256Digest {
        Sha256Digest::digest(b"test source")
    }

    fn fidelity() -> SourceFidelity {
        SourceFidelity::new(root_digest())
    }

    fn fidelity_text(records: &str) -> String {
        format!(
            r#"{{"decode_digest":"{}","file_digests":{{}},
                "codec_digests":{{}},"unrepresented":[],
                "annotations":{{"provenance":{{}},"exactness":{{}}}},"retained_records":{records}}}"#,
            root_digest()
        )
    }

    fn report() -> DecodeReport {
        DecodeReport::unclassified(
            crate::codec_id!("test"),
            crate::report::decode::DecodeTransfer::at(
                cadmpeg_core::decode::DecodeDepth::Design,
                true,
            ),
            std::collections::BTreeMap::default(),
            Vec::new(),
            Vec::new(),
            crate::report::decode::TransferLedger::default(),
        )
    }

    #[test]
    fn retained_records_are_keyed_by_their_id() {
        let mut sidecar = fidelity();
        sidecar
            .insert_retained_record(id("b"), record(&[2]))
            .unwrap();
        sidecar
            .insert_retained_record(id("a"), record(&[1]))
            .unwrap();
        assert_eq!(
            sidecar.retained_records.keys().cloned().collect::<Vec<_>>(),
            [id("a"), id("b")]
        );
        assert_eq!(
            sidecar.retained_record(id("a").as_str()),
            Some(&record(&[1]))
        );

        let error = serde_json::from_str::<SourceFidelity>(&fidelity_text(
            r#"{
                 "synthetic:source:record#a":{"stream":"source","offset":0,
                      "bytes":{"kind": "inline","data":"AQ=="},"untyped":[]},
                 "synthetic:source:record#a":{"stream":"source","offset":0,
                      "bytes":{"kind": "inline","data":"Ag=="},"untyped":[]}}"#,
        ))
        .expect_err("a repeated record id states two records under one identity")
        .to_string();
        assert!(
            error.contains("duplicate key synthetic:source:record#a"),
            "{error}"
        );

        let single = serde_json::from_str::<SourceFidelity>(&fidelity_text(
            r#"{
                 "synthetic:source:record#a":{"stream":"source","offset":0,
                      "bytes":{"kind": "inline","data":"Ag=="},"untyped":[]}}"#,
        ))
        .expect("one record under one id reads");
        assert_eq!(
            single
                .retained_record("synthetic:source:record#a")
                .and_then(RetainedSourceRecord::data),
            Some([2].as_slice())
        );
    }

    #[test]
    fn a_retained_record_derives_its_length_and_digest_from_inline_bytes() {
        let inline = record(&[1, 2, 3]);
        assert_eq!(inline.byte_len(), 3);
        assert_eq!(inline.sha256(), crate::hash::sha256_hex(&[1, 2, 3]));
        assert_eq!(inline.data(), Some([1, 2, 3].as_slice()));

        let wire = json::to_value(&inline).expect("serializes");
        assert_eq!(wire["bytes"]["kind"], "inline");
        assert!(wire["bytes"].get("byte_len").is_none());
        assert!(wire["bytes"].get("sha256").is_none());
        assert_eq!(
            json::from_value::<RetainedSourceRecord>(wire.clone()).expect("round trip"),
            inline
        );

        let mut restated = wire;
        restated["bytes"]["byte_len"] = cadmpeg_core::json!(3);
        let error = json::from_value::<RetainedSourceRecord>(restated)
            .unwrap_err()
            .to_string();
        assert!(error.contains("byte_len"), "{error}");
    }

    #[test]
    fn unknown_conversion_keeps_the_retained_bytes_as_the_record_image() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::service();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("test context");
        for attach in [false, true] {
            let unknown: UnknownRecord = json::from_value(cadmpeg_core::json!({
                "id": "synthetic:model:unknown#0",
                "offset": 7,
                "retention": {"kind": "inline", "data": "AQID"},
                "links": []
            }))
            .unwrap();
            let mut fidelity = fidelity();
            if attach {
                fidelity
                    .attach_native_unknown_records(
                        &mut CadIr::empty(),
                        "synthetic",
                        [unknown].into(),
                        &ctx,
                    )
                    .unwrap();
            } else {
                fidelity
                    .retain_unknown_records("source", [unknown])
                    .unwrap();
            }
            let retained = fidelity
                .retained_record("synthetic:model:unknown#0")
                .expect("record is keyed by its id");
            assert_eq!(retained.byte_len(), 3);
            assert_eq!(retained.sha256(), crate::hash::sha256_hex(&[1, 2, 3]));
            assert_eq!(retained.data(), Some([1, 2, 3].as_slice()));
        }
    }

    #[test]
    fn decode_sidecar_binds_exact_ir_bytes() {
        let sidecar = DecodeSidecar::bind_sha256(
            crate::hash::digest::Sha256Digest::digest(b"cad-ir"),
            report(),
            fidelity(),
        );
        assert!(sidecar.matches(b"cad-ir"));
        assert!(!sidecar.matches(b"changed"));

        let digest_sidecar = DecodeSidecar::bind_sha256(
            Sha256Digest::digest(b"cad-ir"),
            sidecar.report.clone(),
            sidecar.fidelity.clone().unwrap(),
        );
        assert_eq!(digest_sidecar, sidecar);

        let json = sidecar.to_canonical_json().expect("serialize sidecar");
        assert_eq!(
            DecodeSidecar::read(&json)
                .map(|(sidecar, _)| sidecar)
                .unwrap(),
            sidecar
        );
    }

    #[test]
    fn cadir_and_fidelity_sidecar_round_trip_preserves_annotation_streams() {
        let ir = CadIr::empty();
        let ir_json = ir.to_canonical_json().expect("serialize CADIR");
        assert_eq!(CadIr::from_json(&ir_json).expect("parse CADIR"), ir);

        let mut builder = crate::AnnotationBuilder::new();
        let stream = crate::annotations::StreamHandle::new(crate::stream_name!(" \t"));
        builder.note("synthetic:point#0", &stream, 17, Some("point"));
        let sidecar = DecodeSidecar::bind_sha256(
            crate::hash::digest::Sha256Digest::digest(ir_json.as_bytes()),
            report(),
            SourceFidelity::with_annotations(builder.build(), root_digest()),
        );

        let sidecar_json = sidecar.to_canonical_json().expect("serialize sidecar");
        let parsed = DecodeSidecar::read(&sidecar_json)
            .map(|(sidecar, _)| sidecar)
            .expect("parse sidecar");
        assert_eq!(parsed, sidecar);
        assert_eq!(
            parsed.fidelity.as_ref().unwrap().annotations.provenance["synthetic:point#0"].stream(),
            " \t"
        );
    }

    #[test]
    fn the_sidecar_reader_round_trips_a_key_qualified_by_an_evaluation() {
        let evaluation =
            crate::design::ids::EvaluationId::mint("synthetic:design:evaluation#1").unwrap();
        let key = crate::annotations::AnnotationKey::in_delta(
            &evaluation,
            &crate::ids::FaceId::mint("synthetic:brep:face#2").unwrap(),
        );
        let mut builder = crate::AnnotationBuilder::new();
        let stream = crate::annotations::StreamHandle::new(crate::stream_name!("source"));
        builder.note(&key, &stream, 5, None);
        builder
            .field_exactness(&key, "tolerance", crate::provenance::Exactness::Derived)
            .unwrap();
        let sidecar = DecodeSidecar::bind_sha256(
            crate::hash::digest::Sha256Digest::digest(b"cad-ir"),
            report(),
            SourceFidelity::with_annotations(builder.build(), root_digest()),
        );

        let json = sidecar.to_canonical_json().expect("serialize sidecar");
        assert!(
            json.contains(r#""synthetic:design:evaluation#1 synthetic:brep:face#2""#),
            "{json}"
        );
        let parsed = DecodeSidecar::read(&json)
            .map(|(sidecar, _)| sidecar)
            .expect("parse sidecar");
        assert_eq!(parsed, sidecar);
        let annotations = &parsed.fidelity.as_ref().unwrap().annotations;
        let (read, _) = annotations.provenance.first_key_value().unwrap();
        assert_eq!(
            read.target(),
            crate::annotations::AnnotationTarget::Delta {
                qualifier: "synthetic:design:evaluation#1",
                record: "synthetic:brep:face#2",
            }
        );
        assert_eq!(
            annotations.exactness()[&key].fields()["tolerance"],
            crate::provenance::Exactness::Derived
        );
    }

    #[test]
    fn decode_sidecar_path_replaces_only_a_trailing_json_suffix() {
        assert_eq!(
            decode_sidecar_path(Path::new("part.cadir.json")),
            Some(PathBuf::from("part.cadir.fidelity.json"))
        );
        assert_eq!(
            decode_sidecar_path(Path::new("part.cadir")),
            Some(PathBuf::from("part.cadir.fidelity.json"))
        );
        for (source, sidecar) in [
            ("dir/.json", "dir/.fidelity.json"),
            ("dir/part.JSON", "dir/part.JSON.fidelity.json"),
            ("dir/part.json.cadir", "dir/part.json.cadir.fidelity.json"),
        ] {
            assert_eq!(
                decode_sidecar_path(Path::new(source)),
                Some(PathBuf::from(sidecar))
            );
        }
    }

    #[test]
    fn decode_sidecar_path_is_absent_for_a_path_that_names_no_file() {
        for source in ["..", "/", "", "dir/..", "/.."] {
            assert_eq!(
                decode_sidecar_path(Path::new(source)),
                None,
                "{source} names no file"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn decode_sidecar_path_preserves_distinct_non_utf8_filenames() {
        use std::os::unix::ffi::OsStringExt;

        for byte in [0xfe, 0xff] {
            for suffix in [b".json".as_slice(), b".cadir".as_slice()] {
                let mut name = vec![byte];
                name.extend_from_slice(suffix);
                let path = Path::new("directory").join(std::ffi::OsString::from_vec(name));
                let mut expected = vec![byte];
                if suffix != b".json" {
                    expected.extend_from_slice(suffix);
                }
                expected.extend_from_slice(b".fidelity.json");
                assert_eq!(
                    decode_sidecar_path(&path),
                    Some(Path::new("directory").join(std::ffi::OsString::from_vec(expected))),
                );
            }
        }
    }
    #[test]
    fn streaming_retained_inline_matches_serial_sidecar() {
        use super::RetainedBytes;
        use std::collections::BTreeMap;

        let mut retained = BTreeMap::new();
        let small_before = UnknownId::mint("synthetic:test:stream#0").unwrap();
        let large_id = UnknownId::mint("synthetic:test:stream#1").unwrap();
        let small_after = UnknownId::mint("synthetic:test:stream#2").unwrap();
        let large_data: Vec<u8> = (0..(4 * 1024 * 1024 + 17))
            .map(|i| u8::try_from((i * 37 + 11) % 251).unwrap())
            .collect();
        retained.insert(
            small_before,
            RetainedSourceRecord::from_bytes(
                "stream-a",
                0,
                RetainedBytes::Inline {
                    data: vec![1, 2, 3].into(),
                },
            )
            .unwrap(),
        );
        retained.insert(
            large_id,
            RetainedSourceRecord::from_bytes(
                "stream-b",
                42,
                RetainedBytes::Inline {
                    data: large_data.into(),
                },
            )
            .unwrap(),
        );
        retained.insert(
            small_after,
            RetainedSourceRecord::from_bytes(
                "stream-c",
                99,
                RetainedBytes::Inline {
                    data: vec![9, 8, 7, 6].into(),
                },
            )
            .unwrap(),
        );
        let fid = SourceFidelity {
            retained_records: retained,
            ..fidelity()
        };
        let digest = crate::hash::digest::Sha256Digest::digest(b"cad-ir");
        let rep = report();
        let mut serial = Vec::new();
        DecodeSidecar::write_bound_serial(&mut serial, &digest, &rep, &fid, &fid.annotations)
            .unwrap();
        let mut streamed_1t = Vec::new();
        super::write_bound_parallel(&mut streamed_1t, &digest, &rep, &fid, &fid.annotations, 1)
            .unwrap();
        let mut streamed_4t = Vec::new();
        super::write_bound_parallel(&mut streamed_4t, &digest, &rep, &fid, &fid.annotations, 4)
            .unwrap();
        assert_eq!(streamed_1t, serial, "1T streaming must match serial");
        assert_eq!(streamed_4t, serial, "4T streaming must match serial");
    }

    #[test]
    fn batched_parallel_map_writer_matches_serial_with_many_entries() {
        let mut builder = crate::AnnotationBuilder::new();
        let stream = crate::annotations::StreamHandle::new(crate::stream_name!("test:source"));
        for i in 0..2500_u64 {
            let key = format!("test:geometry:face#{i:04}");
            builder.note(&key, &stream, i, None);
            builder.exactness(&key, crate::provenance::Exactness::ByteExact);
        }
        let fid = SourceFidelity {
            annotations: builder.build(),
            ..fidelity()
        };
        let digest = crate::hash::digest::Sha256Digest::digest(b"cad-ir");
        let rep = report();
        let mut serial = Vec::new();
        DecodeSidecar::write_bound_serial(&mut serial, &digest, &rep, &fid, &fid.annotations)
            .unwrap();
        let mut par_1t = Vec::new();
        super::write_bound_parallel(&mut par_1t, &digest, &rep, &fid, &fid.annotations, 1).unwrap();
        let mut par_4t = Vec::new();
        super::write_bound_parallel(&mut par_4t, &digest, &rep, &fid, &fid.annotations, 4).unwrap();
        assert_eq!(par_1t, serial);
        assert_eq!(par_4t, serial);
    }

    #[test]
    fn edited_propagates_session_resource_limit_instead_of_reporting_edited() {
        let ir = crate::CadIr::empty();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let full_policy = cadmpeg_core::decode::DecodePolicy::default();
        let (full_ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &full_policy)
                .unwrap();
        let digest = crate::document_digest::content_digest(&full_ctx, &ir).unwrap();
        let fid = SourceFidelity {
            content_digest: Some(digest),
            ..fidelity()
        };
        let mut limited_policy = cadmpeg_core::decode::DecodePolicy::default();
        limited_policy.limits.max_recursion_depth = 0;
        let (limited_ctx, _) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &limited_policy)
                .unwrap();
        let err = fid
            .edited(&limited_ctx, &ir)
            .expect_err("exhausted session ceiling must return ResourceLimit");
        assert!(
            matches!(err, cadmpeg_core::CodecError::ResourceLimit(_)),
            "{err}"
        );
    }

    #[test]
    fn stream_writer_matches_plain_serialization_with_extra_annotations_and_trailing_fields() {
        use super::RetainedBytes;
        use cadmpeg_core::finite_json::{render_pretty_at, JsonFloats};
        use serde::Serialize;
        use std::collections::BTreeMap;

        #[derive(Serialize)]
        struct ExtendedAnnotations<'a> {
            provenance: &'a BTreeMap<
                crate::annotations::AnnotationKey,
                crate::provenance::AnnotationProvenance,
            >,
            exactness:
                &'a BTreeMap<crate::annotations::AnnotationKey, crate::annotations::ExactnessNote>,
            extra_annotation: &'static str,
        }
        #[derive(Serialize)]
        struct ExtendedFidelity<'a> {
            annotations: ExtendedAnnotations<'a>,
            retained_records: super::RetainedWrite<'a>,
            after_retained: u32,
        }
        #[derive(Serialize)]
        struct ExtendedSidecar<'a> {
            fidelity: ExtendedFidelity<'a>,
        }

        let mut builder = crate::AnnotationBuilder::new();
        let stream = crate::annotations::StreamHandle::new(crate::stream_name!("test:source"));
        let key = "test:geometry:face#0001";
        builder.note(key, &stream, 1, None);
        builder.exactness(key, crate::provenance::Exactness::ByteExact);
        let annotations = builder.build();
        let mut retained_records = BTreeMap::new();
        retained_records.insert(
            UnknownId::mint("synthetic:test:stream#0").unwrap(),
            RetainedSourceRecord::from_bytes(
                "stream-a",
                0,
                RetainedBytes::Inline {
                    data: vec![1, 2, 3].into(),
                },
            )
            .unwrap(),
        );
        let retained = super::RetainedWrite {
            records: &retained_records,
            left_out: None,
        };
        let sidecar = ExtendedSidecar {
            fidelity: ExtendedFidelity {
                annotations: ExtendedAnnotations {
                    provenance: &annotations.provenance,
                    exactness: annotations.exactness(),
                    extra_annotation: "kept",
                },
                retained_records: retained,
                after_retained: 42,
            },
        };
        let mut plain = Vec::new();
        render_pretty_at(0, JsonFloats::Canonical, &mut plain, &|s| {
            sidecar.serialize(s)
        })
        .unwrap();
        let mut streamed = Vec::new();
        super::stream_bound_value(&mut streamed, &annotations, &retained, 2, &sidecar).unwrap();
        assert_eq!(streamed, plain);
    }
}
