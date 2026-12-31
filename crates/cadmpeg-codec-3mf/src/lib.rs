// SPDX-License-Identifier: Apache-2.0
//! Decode and write 3MF mesh files.
//!
//! Core files and files of the production extension are read; core files are written.
//!
//! <!-- generated: capability 3mf -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#3mf-3mf)).
//! <!-- /generated: capability 3mf -->

mod dialect;
mod read;
mod write;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;
use cadmpeg_mesh::Namespaces;

/// 3MF codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct ThreeMfCodec;

const NAMESPACES: Namespaces = Namespaces {
    definition: cadmpeg_ir::identity_namespace!("3mf", "model", "product-definition"),
    mesh: cadmpeg_ir::identity_namespace!("3mf", "model", "mesh"),
};

impl CodecBackend for ThreeMfCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        read::confidence(ctx, prefix.window())
    }

    fn is_package(members: &[&str]) -> bool {
        members.iter().any(|name| read::is_model_name(name))
    }

    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        Ok(cadmpeg_mesh::inspect(read::read(ctx, root)?))
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        cadmpeg_mesh::decode(ctx, root, read::read(ctx, root)?, &NAMESPACES)
    }
}

const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: dialect::registry_ids::ID_3MF_CORE,
    aliases: &[],
}];

impl EncoderBackend for ThreeMfCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "3MF";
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
        cadmpeg_mesh::encode(ctx, input, write::write)
    }
}

#[cfg(test)]
mod integration_tests;
