// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(test, allow(clippy::unwrap_used))]
//! Inspect and decode `SolidCraft` `.sc` and `.solidcraft` designs.
//!
//! A design is a plain JSON document or a ZIP container that holds the
//! document beside content-addressed payload blobs and disposable caches.
//! [`SolidcraftCodec`] implements [`cadmpeg_ir::codec::Codec`]: it detects a
//! design by its content, inspects every container member with its role and
//! checks each blob against the digest in its name, and classifies the
//! encoding and the document format. Decode reads the document header,
//! decodes the final state of the model cache into neutral B-rep, and retains
//! every member as a named native record.
//!
//! <!-- generated: capability solidcraft -->
//! Support: L5 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#solidcraft-sc-and-solidcraft)).
//! <!-- /generated: capability solidcraft -->
//!
//! # Quick start
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_solidcraft::SolidcraftCodec;
//! use cadmpeg_core::decode::InspectOptions;
//! use cadmpeg_ir::codec::Codec;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("bracket.sc")?;
//! let summary = SolidcraftCodec.inspect(&mut input, &InspectOptions::default())?;
//! for entry in &summary.entries {
//!     println!("{} {}", entry.role, entry.name);
//! }
//! # Ok(())
//! # }
//! ```

mod body_counter;
mod cache;
mod canvas;
mod decode;
mod detect;
mod dialect;
mod document;
mod history;
mod inspect;
mod look;
mod loss;
mod materials;
mod migrate;
mod notes;
mod package;
mod points;
mod section;
mod seed_replay;
mod source;
mod spelling;
mod views;
mod writer;

#[doc(hidden)]
pub mod fuzz;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ContainerSummary;

/// Codec for `SolidCraft` designs.
#[derive(Debug, Default, Clone, Copy)]
pub struct SolidcraftCodec;

/// Exports a neutral model as a STEP document.
pub type StepExporter = fn(&cadmpeg_ir::document::CadIr) -> Result<Vec<u8>, CodecError>;

pub use writer::import::export_step_with;

/// Encoder with an optional STEP exporter for imported geometry.
#[derive(Default)]
pub struct SolidcraftEncoder {
    step_exporter: Option<StepExporter>,
}

impl SolidcraftEncoder {
    /// Creates an encoder without STEP export.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an encoder that can embed STEP exports.
    pub fn with_step_exporter(exporter: StepExporter) -> Self {
        Self {
            step_exporter: Some(exporter),
        }
    }
}

impl CodecBackend for SolidcraftCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        detect::confidence(ctx, prefix.window())
    }

    fn is_package(members: &[&str]) -> bool {
        members.contains(&package::MARKER_MEMBER) && members.contains(&package::DOCUMENT_MEMBER)
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        inspect::inspect(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, root)
    }
}

impl EncoderBackend for SolidcraftCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "SolidCraft";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::VerifiedHistory;
    const APPLIES_DEACTIVATION: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(dialect::TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: cadmpeg_ir::native::NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        SolidcraftEncoder::new().plan_resolved(ctx, token, input, target)
    }
}

impl EncoderBackend for SolidcraftEncoder {
    const FORMAT: FormatId = <SolidcraftCodec as CodecBackend>::FORMAT;
    const NAME: &'static str = "SolidCraft";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Design);
    const REUSES_SOURCE: bool = true;
    const EDIT_SUPPORT: EditSupport = EditSupport::VerifiedHistory;
    const APPLIES_DEACTIVATION: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(dialect::TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _token: cadmpeg_ir::native::NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        writer::plan(ctx, input, &target, self.step_exporter)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
pub(crate) mod test_support;
