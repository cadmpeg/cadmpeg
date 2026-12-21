// SPDX-License-Identifier: Apache-2.0
//! Read and write Autodesk Fusion `.f3d` archives, and read multi-document
//! `.f3z` archives.
//!
//! [`F3dCodec`] implements [`cadmpeg_ir::codec::Codec`] and
//! [`cadmpeg_ir::codec::write::Encoder`]. Decode transfers ASM B-rep topology,
//! analytic and cached NURBS geometry, body transforms, assembly joints,
//! design and sketch records, construction history, and Protein appearances
//! into [`CadIr`]. Encode replays unchanged archives byte for byte, patches
//! supported edits in place using retained source data, or writes a canonical
//! archive for the source-less profile.
//!
//! <!-- generated: capability f3d -->
//! Support: L5 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#fusion-360-f3d)).
//! <!-- /generated: capability f3d -->
//!
//! # Decode
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_f3d::F3dCodec;
//! use cadmpeg_ir::{Codec, CodecBackend, DecodeOptions};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("part.f3d")?;
//! let result = F3dCodec.decode(&mut input, &DecodeOptions::default())?;
//! for loss in &result.report().losses {
//!     eprintln!("{:?}: {}", loss.severity, loss.message);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! [`Codec::inspect`](cadmpeg_ir::Codec::inspect) classifies ZIP entries and
//! reads ASM B-rep headers without building geometry. `DecodeDepth::Container`
//! returns container metadata without B-rep decoding. For multi-document `.f3z`
//! archives, [`F3dCodec::open_archive`] exposes an [`F3zSession`] for parallel
//! member decoding with deterministic composition.
//!
//! # Encode
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_f3d::F3dCodec;
//! use cadmpeg_ir::codec::write::Encoder;
//! use cadmpeg_ir::{Codec, CodecBackend, DecodeOptions};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("part.f3d")?;
//! let result = F3dCodec.decode(&mut input, &DecodeOptions::default())?;
//! let (ir, _report, fidelity) = result.into_parts();
//! // Modify supported fields in `ir`.
//! let mut output = File::create("part-edited.f3d")?;
//! F3dCodec
//!     .plan(cadmpeg_ir::codec::write::EncodeInput::new(&ir, Some(&fidelity)))?
//!     .write_to(&mut output)?;
//! # Ok(())
//! # }
//! ```
//!
//! Passing `Some(&fidelity)` replays or patches the retained archive; passing
//! `None` writes the source-less profile.
//!
//! # Data flow
//!
//! The Design body map selects every B-rep blob that contributes bodies, and
//! history streams are located via the ASM header flag. Without body-map
//! bindings, binary BREP entries in the active asset act as fallback.
//! `cadmpeg_asm::sab` frames active slices, B-rep decoding builds topology
//! chains, `cadmpeg_asm::nurbs` decodes cached splines, and the design,
//! history, and materials passes populate native records and appearances.
//! Multi-document `.f3z` archives compose into a single model.
//!
//! ASM model-space lengths convert to millimetres; directions, ratios, angles,
//! knots, weights, and UV parameters keep their native scale. Inspect
//! [`cadmpeg_ir::report::decode::DecodeReport::losses`] before consuming
//! decoded data. Unmapped passthrough carrier bytes remain attached as
//! [`cadmpeg_ir::unknown::UnknownRecord`] values.

mod act;
mod brep;
mod bytes;
mod cam;
mod clock;
mod container;
mod decode;
mod design;
mod design_v11;
mod dialect;
mod f3z;
mod f3z_observer;
mod geometry_admission;
mod scoped;
pub use f3z::{F3zDecodedMember, F3zMember, F3zMemberKind, F3zSession};
pub use f3z_observer::{observe_f3z_members, F3zMemberObserver, F3zPhase};
mod history;
mod history_records;
mod ids;
/// Byte-offset constants generated from `docs/layouts/f3d.toml`.
mod layout;
mod loss;
mod manifest;
mod materials;
mod metastream;
mod native;
mod paramesh;
mod record_ids;
mod records;
mod report;
mod repro;
mod scan;
mod scene;
mod tree;
mod tsm;
mod validate;
mod writer;
mod xref;
mod xref_compose;
mod zip_write;

use cadmpeg_core::bytes::contains;
use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ContainerSummary;
use std::io::Write;

#[cfg(test)]
use crate::loss::F3dLossCode;

/// The ZIP local-file-header magic.
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

/// The Autodesk Fusion `.f3d` container codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct F3dCodec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PreservedWritePath {
    Patched,
    VerbatimReplay,
}

impl F3dCodec {
    /// Replay retained source bytes when the document is the one the decode
    /// returned (§3.1, Rule B), which `edited` states; otherwise patch,
    /// adding to `losses` what the patch writes otherwise. Returns which
    /// branch ran, and the design edits that the patch leaves as the archive
    /// stores them.
    fn write_preserved_bytes(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        ir: &CadIr,
        edited: bool,
        data: &[u8],
        writer: &mut dyn Write,
        notes: &mut Vec<String>,
        losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    ) -> Result<(PreservedWritePath, Vec<writer::patch::design::Dropped>), CodecError> {
        if edited {
            let dropped = writer::patch::write_semantic(ctx, ir, data, writer, notes, losses)?;
            return Ok((PreservedWritePath::Patched, dropped));
        }
        writer.write_all(data)?;
        Ok((PreservedWritePath::VerbatimReplay, Vec::new()))
    }
}

impl CodecBackend for F3dCodec {
    fn repro_redactions(
        ir: &CadIr,
    ) -> Result<std::collections::BTreeMap<String, String>, CodecError> {
        repro::redactions(ir)
    }

    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn validate_native(
        ctx: &DecodeContext<'_>,
        ir: &CadIr,
        source: Option<&cadmpeg_ir::SourceFidelity>,
    ) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
        validate::validate_native_with_source(ctx, ir, source)
    }

    fn detect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();
        if !prefix.starts_with(ZIP_MAGIC) {
            if cadmpeg_container::ArchiveSnapshot::has_footer(prefix) {
                match cadmpeg_container::ArchiveSnapshot::contains_matching_name(
                    ctx,
                    cadmpeg_core::decode::View::over_retained(prefix),
                    |name| {
                        container::DETECT_MARKERS
                            .iter()
                            .chain(container::F3Z_DETECT_MARKERS)
                            .any(|marker| contains(name.as_bytes(), marker))
                    },
                ) {
                    Ok(true) => return Ok(Confidence::Medium),
                    Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                    Ok(false) | Err(_) => {}
                }
            }
            return Ok(Confidence::No);
        }
        for marker in container::DETECT_MARKERS
            .iter()
            .chain(container::F3Z_DETECT_MARKERS)
        {
            if contains(prefix, marker) {
                return Ok(Confidence::High);
            }
        }
        Ok(Confidence::Low)
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let scan = container::scan(ctx, root)?;
        match &scan.kind {
            container::F3dContainerKind::MultiDocument { .. } => f3z::inspect(ctx, &scan),
            container::F3dContainerKind::Document { .. } => report::build_inspection_summary(&scan),
        }
    }

    fn decode_impl(&self, ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
        f3z::decode_input(ctx, root)
    }
}

impl EncoderBackend for F3dCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "F3D";
    /// Patches the retained source, so it plans from the history and design
    /// records it rewrites.
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::UnverifiedHistory;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(dialect::TARGETS, Some(0))
        .with_replay_rows(dialect::REPLAY_ROWS);

    fn plan_resolved(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        writer::target::plan(ctx, input, &target)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
