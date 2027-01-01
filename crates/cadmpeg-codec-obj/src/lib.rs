// SPDX-License-Identifier: Apache-2.0
//! Decode and write Wavefront OBJ mesh files.
//!
//! Polygon faces in named objects are read and written.
//!
//! <!-- generated: capability obj -->
//! Support: L0 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#wavefront-obj-obj)).
//! <!-- /generated: capability obj -->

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
use cadmpeg_mesh::{probe, Namespaces};

/// Wavefront OBJ codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct ObjCodec;

const NAMESPACES: Namespaces = Namespaces {
    definition: cadmpeg_ir::identity_namespace!("obj", "model", "product-definition"),
    mesh: cadmpeg_ir::identity_namespace!("obj", "model", "mesh"),
};

impl CodecBackend for ObjCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        prefix: View<'_>,
    ) -> Result<Confidence, CodecError> {
        Ok(read::confidence(probe(prefix.window())))
    }

    fn inspect_impl(
        &self,
        _ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        Ok(cadmpeg_mesh::inspect(read::read(root.window())?))
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        _token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        cadmpeg_mesh::decode(ctx, root, read::read(root.window())?, &NAMESPACES)
    }
}

const TARGETS: &[TargetDescriptor] = &[TargetDescriptor {
    id: dialect::registry_ids::OBJ_POLYGONS,
    aliases: &[],
}];

impl EncoderBackend for ObjCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "OBJ";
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
        cadmpeg_mesh::encode(ctx, input, |meshes| Ok(write::write(meshes)))
    }
}

#[cfg(test)]
mod integration_tests;
