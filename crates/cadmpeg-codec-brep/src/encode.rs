// SPDX-License-Identifier: Apache-2.0
//! Encoder facade for writing Open CASCADE `BRep` text files.

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::FormatId;
use cadmpeg_ir::native::NativeToken;

use crate::dialect::registry_ids::{BREP_TEXT_V3, FORMAT};

const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: BREP_TEXT_V3,
    aliases: &["ascii", "text"],
}];

type FilePlanner = fn(&DecodeContext<'_>, EncodeInput<'_>) -> Result<ExportBody, CodecError>;

/// Open CASCADE text `BRep` writer over a caller-supplied file planner.
///
/// The writer emits `CASCADE Topology V3` text files (`brep:text-v3`).
/// `cadmpeg-registry` supplies the planner of `cadmpeg-codec-freecad`,
/// keeping `cadmpeg-codec-brep` free of codec-to-codec dependencies.
#[derive(Debug, Clone, Copy)]
pub struct BrepEncoder {
    file_planner: FilePlanner,
}

impl BrepEncoder {
    /// Constructs a writer backed by `file_planner`, which shares the
    /// caller's decode budget.
    #[must_use]
    pub const fn new(file_planner: FilePlanner) -> Self {
        Self { file_planner }
    }
}

impl EncoderBackend for BrepEncoder {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(FORMAT);
    const NAME: &'static str = "BREP";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(TARGETS, Some(0));

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        input: EncodeInput<'_>,
        _target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        (self.file_planner)(ctx, input)
    }
}
