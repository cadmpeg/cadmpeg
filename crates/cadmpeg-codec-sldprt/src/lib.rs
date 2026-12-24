// SPDX-License-Identifier: Apache-2.0
//! Read and write `SolidWorks` `.sldprt` part documents, and read the component
//! structure of `.sldasm` assembly documents.
//!
//! [`SldprtCodec`] decodes B-rep topology, analytic and NURBS geometry,
//! tessellation, appearances, selected document attributes, feature history,
//! and feature-input records into [`cadmpeg_ir::CadIr`]. Source blocks and
//! provenance are retained so supported edits can patch native records in
//! place.
//!
//! <!-- generated: capability sldprt -->
//! Support: L4 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidworks-sldprt)).
//! <!-- /generated: capability sldprt -->
//!
//! # Decode
//!
//! ```
//! use std::io::Cursor;
//!
//! use cadmpeg_codec_sldprt::SldprtCodec;
//! use cadmpeg_ir::{Codec, DecodeOptions};
//!
//! # fn decode(bytes: Vec<u8>) -> Result<(), cadmpeg_ir::DecodeFailure> {
//! let decoded = SldprtCodec.decode(
//!     &mut Cursor::new(bytes),
//!     &DecodeOptions::default(),
//! )?;
//! println!("{} faces", decoded.ir().geometry.faces.len());
//! for loss in &decoded.report().losses {
//!     eprintln!("{:?}: {}", loss.severity, loss.message);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! Inspect `decoded.report().losses` before consuming geometry. Unsupported
//! carriers retain topology as opaque geometry linked to preserved bytes. Set
//! [`DecodeOptions::depth`] to [`DecodeDepth::Container`] to skip model
//! geometry. [`Codec::inspect`] inventories outer blocks, section directory
//! entries, cache cells, payload families, and Parasolid schemas without
//! decoding geometry.
//!
//! # Format and units
//!
//! `.sldprt` files use either the native block container (8-byte header,
//! CRC-32 raw-DEFLATE blocks, cache-cell grid, tail directory) or a legacy
//! OLE2 compound container. Embedded Parasolid `partition` and `deltas`
//! streams are grouped by site; the active configuration selects the active
//! site and alternate sites become configuration-specific bodies. Parasolid
//! metres convert to millimetres in `CadIr`; directions, normals, and ratios
//! stay dimensionless.
//!
//! # Encode
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_sldprt::SldprtCodec;
//! use cadmpeg_ir::codec::write::Encoder;
//! use cadmpeg_ir::{Codec, DecodeOptions};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("part.sldprt")?;
//! let decoded = SldprtCodec.decode(&mut input, &DecodeOptions::default())?;
//! let (ir, _report, fidelity) = decoded.into_parts();
//! let mut output = File::create("part-edited.sldprt")?;
//! SldprtCodec
//!     .plan(cadmpeg_ir::codec::write::EncodeInput::new(&ir, Some(&fidelity)))?
//!     .write_to(&mut output)?;
//! # Ok(())
//! # }
//! ```
//!
//! [`SldprtCodec`] implements [`cadmpeg_ir::codec::write::Encoder`] via `plan`
//! and `write_to`. Passing `Some(&fidelity)` replays unchanged files byte for
//! byte or patches supported `design` and geometry edits in place. Passing
//! `None` synthesizes a native envelope for solid bodies (up to 5 regions, 6
//! shells per region), sheet bodies (1 shell per region), analytic and
//! non-periodic NURBS geometry, base colors, selected attributes, triangle
//! strips, and right-handed rigid body transforms. Unsupported IR shapes return
//! [`CodecError::NotImplemented`].
//!
//! [`Codec::inspect`]: cadmpeg_ir::Codec::inspect
//! [`CodecError::NotImplemented`]: cadmpeg_core::CodecError::NotImplemented
//! [`DecodeOptions::depth`]: cadmpeg_ir::DecodeOptions::depth
//! [`DecodeDepth::Container`]: cadmpeg_core::decode::DecodeDepth::Container

mod annotations;
mod appearance;
mod archive;
mod assembly;
mod brep;
mod cam;
mod carchive;
mod classification;
mod codec_digests;
mod container;
mod decode;
mod design_read;
mod design_v11;
mod dialect;
mod equation;
mod framed_string;
#[doc(hidden)]
pub mod fuzz;
mod history;
/// Byte-offset constants generated from `docs/layouts/sldprt.toml`.
mod layout;
mod loss;
mod metadata;
mod native;
mod parasolid;
mod pmi;
mod records;
mod resolved_features;
mod rollback;
pub mod scrub;
mod sole;
mod swift;
mod tessellation;
mod writer;
mod writer_patch;
mod writer_transform;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View};
use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;
use std::io::Write;

use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    ArenaCoverage, ArenaDispositions, Consumption, EditSupport, EncodeInput, EncoderBackend,
    ExportBody, NativeDisposition, NativeDispositions, PatchConsumption, WritePath,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::source_fidelity::CodecDigests;
use cadmpeg_ir::{report::check::Finding, Annotations, SourceFidelity};

/// Retained-record id of the whole source part, the byte-replay baseline.
const SOURCE_IMAGE_ID: &str = "sldprt:file:source-image#0";

/// The identity of the retained source image, composed from its literal parts.
fn source_image_id() -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "file", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}

/// Codec for `SolidWorks` `.sldprt` part documents.
#[derive(Debug, Default, Clone, Copy)]
pub struct SldprtCodec;

/// The retained source a semantic write patches: its records and the source
/// image as input of the encode.
#[derive(Clone, Copy)]
struct RetainedRecords<'r, 'f, 'i> {
    records: &'r [SourceRecord<'f>],
    input: Option<&'r writer::SourceInput<'i>>,
}

/// A joined native-record reference whose retained payload stays owned by the
/// source-fidelity sidecar throughout export.
struct SourceRecord<'a> {
    id: UnknownId,
    data: Option<&'a [u8]>,
}

impl SldprtCodec {
    /// Replay the retained source image when the document is the one the
    /// decode returned (not `edited`, §3.1, Rule B), and write it
    /// semantically otherwise.
    ///
    /// The returned [`WritePath`] is the branch this function took, not a
    /// judgement made about its output afterwards. The semantic writer can
    /// reproduce the input byte for byte when nothing it rewrites has moved, so
    /// the output cannot say which branch ran and only this value can. Where
    /// the semantic write refuses, or lands on another dialect than the
    /// source's, [`writer::target`] takes the next path of §3.4.
    fn write_preserved_with_annotations(
        ir: &CadIr,
        fidelity: &SourceFidelity,
        edited: bool,
        retained: RetainedRecords<'_, '_, '_>,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        writer: &mut dyn Write,
    ) -> Result<Written, CodecError> {
        let image = retained
            .records
            .iter()
            .find(|record| record.id.as_str() == SOURCE_IMAGE_ID)
            .and_then(|record| record.data);
        let skipped = if edited {
            ReplaySkipped::DigestMismatch
        } else if let Some(data) = image {
            writer.write_all(data)?;
            return Ok(Written::Replayed);
        } else {
            ReplaySkipped::ImageMissing
        };
        let (written, bytes) = Self::write_semantic(
            ir,
            fidelity,
            retained,
            SemanticFidelity::ReplaySkipped(skipped),
            ctx,
            token,
        )?;
        writer.write_all(&bytes)?;
        Ok(written)
    }

    /// Runs the semantic writer onto the retained source records, or
    /// synthesizes the document where there are none. A part that does not
    /// read back as the edits state it is refused. Where no stored record
    /// carries the document's only edits, the part is the stored one. Returns
    /// the path with the written bytes.
    fn write_semantic(
        ir: &CadIr,
        source: &SourceFidelity,
        retained: RetainedRecords<'_, '_, '_>,
        fidelity: SemanticFidelity,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
    ) -> Result<(Written, Vec<u8>), CodecError> {
        let RetainedRecords { records, input } = retained;
        if records.is_empty() {
            return Self::synthesize(ir, fidelity, ctx, token);
        }
        let image = input.map(|input| input.image(ctx)).transpose()?;
        let patch = match image {
            Some(image) => writer::patch::patch(ctx, token, ir, image)?,
            None => writer::patch::unpatched(ctx, token, ir, false)?,
        };
        if let Some(input) = input.filter(|_| patch.keeps_stored()) {
            let mut stored = ir.clone();
            stored.design = input
                .baseline(ctx, token)?
                .comparison(ctx)?
                .ir()
                .design
                .clone();
            if !source.edited(ctx, &stored)? {
                let losses = patch.losses;
                return Ok((Written::Stored { losses }, input.bytes().to_vec()));
            }
        }
        let mut bytes = Vec::new();
        let output = writer::write_semantic_with_records(
            patch,
            (&source.annotations, &source.codec_digests),
            records,
            ctx,
            token,
            image,
            &mut bytes,
        )?;
        if let Some(expected) = &output.expected {
            // The written part is no input of the caller, whose ceiling the
            // retained source already counts against.
            let mut limits = ctx.policy().limits;
            limits.max_input_bytes = limits
                .max_input_bytes
                .max(cadmpeg_core::decode::u64_from_index(bytes.len()));
            let read = match decode::decode_for_read_back(token, &bytes, limits) {
                Ok(read) => read,
                Err(cadmpeg_ir::codec::DecodeFailure::Codec(
                    error @ CodecError::ResourceLimit(_),
                )) => return Err(error),
                Err(error) => {
                    return Err(CodecError::malformed(format_args!(
                        "the written part does not read back: {error}"
                    )))
                }
            };
            let unmet = expected.unmet(&read.ir().design)?;
            if !unmet.is_empty() {
                return Err(CodecError::NotImplemented(format!(
                    "the written part reads back other values of {}",
                    unmet.join(", ")
                )));
            }
        }
        let written = Written::Semantic {
            path: SemanticPath::Patched,
            dialect: output.dialect,
            fidelity,
            coverage: Box::new(output.coverage),
            history_dropped: None,
            unwritten: output.unwritten,
            losses: output.losses,
        };
        Ok((written, bytes))
    }

    /// Write the part `ir` states, with no record of a source part.
    fn synthesize(
        ir: &CadIr,
        fidelity: SemanticFidelity,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
    ) -> Result<(Written, Vec<u8>), CodecError> {
        let mut bytes = Vec::new();
        let output = writer::write_semantic_with_records(
            writer::patch::unpatched(ctx, token, ir, true)?,
            (&Annotations::default(), &CodecDigests::new()),
            &[],
            ctx,
            token,
            None,
            &mut bytes,
        )?;
        let written = Written::Semantic {
            path: SemanticPath::Synthesized,
            dialect: output.dialect,
            fidelity,
            coverage: Box::new(output.coverage),
            history_dropped: None,
            unwritten: output.unwritten,
            losses: output.losses,
        };
        Ok((written, bytes))
    }
}

/// Why an eligible retained-image replay took the semantic path instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplaySkipped {
    DigestMismatch,
    ImageMissing,
}

impl ReplaySkipped {
    fn consumption(self) -> Consumption {
        Consumption::Degraded {
            reason: match self {
                Self::DigestMismatch => {
                    "decoded model no longer matches the preserved SLDPRT source digest"
                }
                Self::ImageMissing => "preserved SLDPRT source image is unavailable",
            }
            .into(),
        }
    }
}

/// How a semantic write consumed the fidelity it was given. A replay skip
/// carries the sole typed reason from which both the consumption and any
/// applicable loss are derived.
enum SemanticFidelity {
    NotConsumed,
    ReplaySkipped(ReplaySkipped),
}

impl SemanticFidelity {
    fn consumption(&self) -> Consumption {
        match self {
            Self::NotConsumed => Consumption::NotConsumed,
            Self::ReplaySkipped(reason) => reason.consumption(),
        }
    }
}

/// The two ways the semantic writer can produce a document. A verbatim replay
/// is not one of them, so a replay can never carry a semantic skip reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SemanticPath {
    /// Retained source records fed the write.
    Patched,
    /// The document was built from the neutral IR alone.
    Synthesized,
}

impl SemanticPath {
    fn write_path(self, consumption: Consumption) -> WritePath {
        match self {
            Self::Patched => WritePath::Patched {
                consumption: PatchConsumption::Independent(consumption),
            },
            Self::Synthesized => WritePath::Synthesized { consumption },
        }
    }
}

/// A synthesis after the patch path declined the edited document. The
/// report's synthesis cause states why the patch declined.
struct HistoryDropped {
    /// Whether the write was given the sidecar whose image the patch did not
    /// write, so its path is degraded.
    sidecar: bool,
}

impl HistoryDropped {
    fn consumption() -> Consumption {
        Consumption::Degraded {
            reason: "the SLDPRT patch path cannot write the edited document, which is \
                     synthesized without its SolidWorks history"
                .into(),
        }
    }
}

/// One completed write.
enum Written {
    /// The retained source image, byte for byte. The dialect is the source's
    /// own, which this write neither chooses nor needs to name.
    Replayed,
    /// The retained source image, byte for byte, written for an edited
    /// document that neither the patch nor the synthesis path writes in the
    /// source's dialect (§3.4, Paths item 4): `losses` name each edit it keeps as
    /// stored, or the file where no record is isolated.
    Stored {
        losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    },
    /// A semantic write, in the dialect the emitted `swSolidWorks` envelope
    /// declares.
    Semantic {
        path: SemanticPath,
        dialect: DialectId,
        fidelity: SemanticFidelity,
        coverage: Box<ArenaDispositions>,
        /// The declined patch that the write synthesizes the document after.
        history_dropped: Option<Box<HistoryDropped>>,
        /// The metadata attributes the write did not write.
        unwritten: writer::UnwrittenAttributes,
        /// The write's other losses.
        losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    },
}

impl Written {
    /// Which branch ran. The semantic writer can reproduce its input byte for
    /// byte, so the output cannot say and only this value can.
    fn path(&self) -> WritePath {
        match self {
            Self::Replayed | Self::Stored { .. } => WritePath::VerbatimReplay,
            Self::Semantic {
                path,
                history_dropped: Some(dropped),
                ..
            } if dropped.sidecar => path.write_path(HistoryDropped::consumption()),
            Self::Semantic { path, fidelity, .. } => path.write_path(fidelity.consumption()),
        }
    }

    /// Which model arenas the output carries. A replay runs only while the
    /// document digest matches its decode baseline, so it carries every arena.
    fn coverage(&self) -> ArenaCoverage {
        match self {
            Self::Replayed => ArenaCoverage::Complete,
            // The stored part may represent a record of any arena; the loss
            // names the edits it does not carry.
            Self::Stored { .. } => ArenaCoverage::Declared(writer::stored_part_coverage()),
            Self::Semantic { coverage, .. } => ArenaCoverage::Declared(**coverage),
        }
    }

    /// What the output does with each native arena (§3.4, Rule W3). A replay
    /// holds every record of the source; a semantic write states the records
    /// of the arenas it loads from neutral and native content, and a
    /// synthesis states none. No write holds a record of another format.
    fn native(&self) -> NativeDispositions {
        let mut native = NativeDispositions::dropped("which the SLDPRT writer does not write");
        match self {
            Self::Replayed | Self::Stored { .. } => {
                native.namespace("sldprt", NativeDisposition::Written);
            }
            Self::Semantic {
                path: SemanticPath::Synthesized,
                ..
            } => {
                for arena in crate::native::SLDPRT_ARENA_NAMES {
                    native.drop_arena(
                        "sldprt",
                        arena,
                        "because a synthesized SolidWorks part holds no record of its source",
                    );
                }
            }
            Self::Semantic {
                path: SemanticPath::Patched,
                ..
            } => {
                for arena in crate::native::SLDPRT_ARENA_NAMES {
                    native.arena("sldprt", arena, NativeDisposition::Regenerated);
                }
            }
        }
        native
    }

    /// The semantic path that ran instead of an eligible replay, with why.
    fn replay_skipped(&self) -> Option<(SemanticPath, ReplaySkipped)> {
        match self {
            Self::Semantic {
                path,
                fidelity: SemanticFidelity::ReplaySkipped(reason),
                ..
            } => Some((*path, *reason)),
            _ => None,
        }
    }
}

impl CodecBackend for SldprtCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn validate_native(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &CadIr,
        _source: Option<&cadmpeg_ir::SourceFidelity>,
    ) -> Result<Vec<Finding>, CodecError> {
        resolved_features::validate::validate_native(ctx, token, ir)
    }

    fn detect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();
        if container::looks_like_sldprt(ctx, prefix)? {
            Ok(Confidence::High)
        } else {
            Ok(Confidence::No)
        }
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let scan = container::scan(ctx, root)?;
        let classification = dialect::classify_layers(&scan)?;
        let mut summary = container::summarize(&scan, classification.layers().clone());
        classification.append_losses(&mut summary.losses);
        summary.losses.extend(
            scan.given_up
                .iter()
                .map(cadmpeg_ir::unknown::part::GivenUpPart::loss),
        );
        summary.losses.extend(
            scan.noncanonical.iter().map(|deviation| {
                loss::SldprtLossCode::ContainerNoncanonical.note(deviation.clone())
            }),
        );
        Ok(summary)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        let _inverses = cadmpeg_parasolid::xt::emitted::inverse_cache::Scope::new();
        decode::decode_without_digests(ctx, token, root)
    }

    fn record_codec_digests(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        decoded: &mut Decoded,
    ) -> Result<(), CodecError> {
        if ctx.wants_native("sldprt") {
            decode::record_digests(ctx, decoded)?;
        }
        Ok(())
    }
}

impl EncoderBackend for SldprtCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "SLDPRT";
    /// Patches the retained source, so it plans from the design records it
    /// rewrites.
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::UnverifiedHistory;
    const DEFINITION_PER_FILE: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(dialect::TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        writer::target::plan(ctx, token, input, &target)
    }
}

fn source_records<'a>(
    ir: &CadIr,
    source_fidelity: &'a SourceFidelity,
) -> Result<Vec<SourceRecord<'a>>, CodecError> {
    let mut records = ir
        .native_unknowns_iter("sldprt")
        .map(|reference| {
            let reference = reference?;
            let retained = source_fidelity
                .retained_record(reference.id.as_str())
                .ok_or_else(|| {
                    cadmpeg_ir::native::NativeConvertError::MissingRetainedSourceRecord(
                        reference.id.as_str().to_owned(),
                    )
                })?;
            Ok(SourceRecord {
                id: reference.id,
                data: retained.data(),
            })
        })
        .collect::<Result<Vec<_>, cadmpeg_ir::native::NativeConvertError>>()?;
    if let Some(source) = source_fidelity.retained_record(SOURCE_IMAGE_ID) {
        records.push(SourceRecord {
            id: source_image_id(),
            data: source.data(),
        });
    }
    Ok(records)
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests {
    use super::SOURCE_IMAGE_ID;

    #[test]
    fn source_record_join_borrows_the_retained_source_image() {
        let payload: std::sync::Arc<[u8]> = std::sync::Arc::from(vec![0x5a; 4096]);
        let payload_ptr = payload.as_ptr();
        let mut fidelity = cadmpeg_ir::SourceFidelity::new(
            cadmpeg_ir::hash::digest::Sha256Digest::digest(&payload),
        );
        let id: cadmpeg_ir::ids::UnknownId = SOURCE_IMAGE_ID
            .to_owned()
            .try_into()
            .expect("source image identity");
        let record = cadmpeg_ir::source_fidelity::RetainedSourceRecord::from_bytes(
            "source",
            0,
            cadmpeg_ir::source_fidelity::RetainedBytes::Inline { data: payload },
        )
        .expect("source image extent");
        fidelity
            .insert_retained_record(id, record)
            .expect("source image identity is unique");

        let records = crate::source_records(
            &cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted"),
            &fidelity,
        )
        .unwrap();
        let retained = records[0].data.expect("retained source bytes");
        assert_eq!(retained.as_ptr(), payload_ptr);
    }
}
