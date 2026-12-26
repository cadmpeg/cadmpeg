// SPDX-License-Identifier: Apache-2.0
//! Decode and write triangle mesh files.
//!
//! STL, Wavefront OBJ, 3MF, PLY and OFF are read and written; glTF 2.0 and
//! COLLADA are read. A decoded mesh is a tessellation of the document's root
//! definition. A writer places every body through the occurrences of the
//! document, tessellates its exact faces, and joins the face meshes at their
//! shared edges. [`faceted`] states the meshes of a document as plane faces.

mod collect;
mod decode;
mod dialect;
mod encode;
mod facet;
mod loss;
mod mesh;
mod read;
mod write;

pub use facet::faceted;

use cadmpeg_core::decode::{DecodeContext, DecodeDemand, DecodeDepth, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::{Catalog, ResolvedWrite},
    EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::ContainerSummary;

use dialect::MeshFormat;

macro_rules! mesh_reader {
    ($(#[$meta:meta])* $codec:ident, $format:expr, $ids:ident) => {
        $(#[$meta])*
        #[derive(Debug, Default, Clone, Copy)]
        pub struct $codec;

        impl CodecBackend for $codec {
            const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::$ids::FORMAT);

            fn detect_impl(
                &self,
                ctx: &DecodeContext<'_>,
                prefix: View<'_>,
            ) -> Result<Confidence, CodecError> {
                read::confidence($format, ctx, prefix.window(), false)
            }

            fn detect_whole_impl(
                &self,
                ctx: &DecodeContext<'_>,
                input: cadmpeg_core::decode::WholeInput<'_>,
            ) -> Result<Confidence, CodecError> {
                read::confidence($format, ctx, input.view().window(), true)
            }

            fn is_package(members: &[&str]) -> bool {
                read::is_package($format, members)
            }

            fn inspect_impl(
                &self,
                ctx: &DecodeContext<'_>,
                root: View<'_>,
            ) -> Result<ContainerSummary, CodecError> {
                decode::inspect($format, ctx, root)
            }

            fn decode_impl(
                &self,
                ctx: &DecodeContext<'_>,
                _token: cadmpeg_ir::native::NativeToken,
                root: View<'_>,
            ) -> Result<Decoded, CodecError> {
                decode::decode($format, ctx, root)
            }
        }
    };
}

macro_rules! mesh_writer {
    ($codec:ident, $format:expr, $name:literal, $targets:expr) => {
        impl EncoderBackend for $codec {
            const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
            const NAME: &'static str = $name;
            const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
            const REUSES_SOURCE: bool = false;
            const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
            type Target = Catalog;
            const TARGET: Catalog = cadmpeg_ir::write_catalog!($targets, Some(0));

            fn plan_resolved(
                &self,
                ctx: &DecodeContext<'_>,
                _token: cadmpeg_ir::native::NativeToken,
                input: EncodeInput<'_>,
                target: ResolvedWrite<'_>,
            ) -> Result<ExportBody, CodecError> {
                encode::encode($format, ctx, input, target.index().unwrap_or(0))
            }
        }
    };
}

mesh_reader!(
    /// STL codec.
    StlCodec,
    MeshFormat::Stl,
    stl_ids
);
mesh_writer!(StlCodec, MeshFormat::Stl, "STL", dialect::STL_TARGETS);
mesh_reader!(
    /// Wavefront OBJ codec.
    ObjCodec,
    MeshFormat::Obj,
    obj_ids
);
mesh_writer!(ObjCodec, MeshFormat::Obj, "OBJ", dialect::OBJ_TARGETS);
mesh_reader!(
    /// 3MF codec.
    ThreeMfCodec,
    MeshFormat::ThreeMf,
    threemf_ids
);
mesh_writer!(
    ThreeMfCodec,
    MeshFormat::ThreeMf,
    "3MF",
    dialect::THREEMF_TARGETS
);
mesh_reader!(
    /// Stanford PLY codec.
    PlyCodec,
    MeshFormat::Ply,
    ply_ids
);
mesh_writer!(PlyCodec, MeshFormat::Ply, "PLY", dialect::PLY_TARGETS);
mesh_reader!(
    /// OFF codec.
    OffCodec,
    MeshFormat::Off,
    off_ids
);
mesh_writer!(OffCodec, MeshFormat::Off, "OFF", dialect::OFF_TARGETS);
mesh_reader!(
    /// Read-only glTF 2.0 codec.
    GltfCodec,
    MeshFormat::Gltf,
    gltf_ids
);
mesh_reader!(
    /// Read-only COLLADA codec.
    ColladaCodec,
    MeshFormat::Collada,
    dae_ids
);

#[cfg(test)]
mod integration_tests;
