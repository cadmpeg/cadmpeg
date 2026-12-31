// SPDX-License-Identifier: Apache-2.0
//! Read and write Rhino `.3dm` archives through [`cadmpeg_ir::document::CadIr`].
//!
//! [`RhinoCodec`] inspects `.3dm` chunk and table layouts, decodes supported
//! geometry, topology, meshes, `SubD`, presentation, product, and history
//! records into millimetre-normalized IR, and writes supported neutral IR to
//! archive versions 50, 60, 70, and 80.
//!
//! <!-- generated: capability rhino -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#rhino-3dm)).
//! <!-- /generated: capability rhino -->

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

use crate::chunks::{parse_header, ArchiveVersion};
use crate::container::{acquire, container_only_result, framing_error, scan};

mod annotations;
mod brep;
mod cage;
mod chunks;
mod class_wrapper;
mod container;
mod coverage;
mod curves;
mod decode;
mod decoded_curve;
mod detail;
mod dialect;
mod dimensions;
mod document_data;
mod extrusion;
mod geometry_error;
mod hatch;
mod history;
mod instances;
/// Byte-offset constants generated from `docs/layouts/rhino.toml`.
mod layout;
mod legacy;
mod loss;
mod mesh;
mod mesh_modifiers;
mod morph;
mod nurbs_join;
mod objects;
mod polyedge;
mod presentation;
mod product;
mod records;
mod retention;
mod rich_text;
mod settings;
mod subd;
mod surfaces;
mod views;
mod wire;
mod writer;

#[doc(hidden)]
pub mod fuzz;

const MAGIC: &[u8] = chunks::MAGIC;

/// Decoder and inspector for Rhino `.3dm` files.
#[derive(Debug, Default, Clone, Copy)]
pub struct RhinoCodec;

/// A supported native 3DM output archive version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RhinoArchiveVersion {
    /// Rhino 5 archive (`50`).
    V5,
    /// Rhino 6 archive (`60`).
    V6,
    /// Rhino 7 archive (`70`).
    V7,
    /// Rhino 8 archive (`80`).
    V8,
}

macro_rules! writer_vocabulary {
    ($(#[$all_meta:meta])* $count:literal; $($variant:ident),+ $(,)?) => {
        $(#[$all_meta])*
        const ALL: [Self; $count] = [$(Self::$variant),+];
        const TARGETS: &'static [TargetDescriptor] = &[
            $(Self::$variant.descriptor()),+
        ];
    };
}

impl RhinoArchiveVersion {
    writer_vocabulary!(
        /// Every archive version this writer can emit, in registry order.
        ///
        /// The same invocation projects the generic encoder catalog, so adding
        /// a typed version cannot omit its target descriptor. Archive words and
        /// Rhino majors are aliases; archive 80 is the cross-format default.
        4;
        V5,
        V6,
        V7,
        V8
    );

    /// The typed write-target catalog row for this archive version.
    #[must_use]
    pub const fn descriptor(self) -> TargetDescriptor {
        let (dialect, aliases) = match self {
            Self::V5 => (chunks::ArchiveVersion::V5, &["50"].as_slice()),
            Self::V6 => (chunks::ArchiveVersion::V6, &["6", "60"].as_slice()),
            Self::V7 => (chunks::ArchiveVersion::V7, &["7", "70"].as_slice()),
            Self::V8 => (chunks::ArchiveVersion::V8, &["8", "80"].as_slice()),
        };
        TargetDescriptor {
            id: dialect.id(),
            aliases,
        }
    }

    const fn value(self) -> u64 {
        match self {
            Self::V5 => 50,
            Self::V6 => 60,
            Self::V7 => 70,
            Self::V8 => 80,
        }
    }

    const fn uses_extended_brep_layout(self) -> bool {
        !matches!(self, Self::V5)
    }

    const fn uses_face_array_v2(self) -> bool {
        matches!(self, Self::V7 | Self::V8)
    }

    const fn stores_mesh_vertices_as_f64(self) -> bool {
        !matches!(self, Self::V5)
    }
}

impl CodecBackend for RhinoCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();

        if prefix.windows(MAGIC.len()).any(|window| window == MAGIC) {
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
        container::inspect(ctx, root)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode(ctx, token, root)
    }
}

fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let data = acquire(root);
    let header = parse_header(data).map_err(framing_error)?;
    if header.archive_version == ArchiveVersion::V1 {
        return crate::legacy::decode_v1(crate::mesh::MeshExpand::new(ctx, root), token);
    }
    let mut scan = scan(ctx, data)?;
    let needs_material_colors = scan.objects.iter().any(|object| {
        object
            .framed()
            .and_then(|descriptor| descriptor.attributes.parsed())
            .is_some_and(|attributes| {
                attributes.color_source == crate::objects::ColorSource::Material
            })
    });
    if needs_material_colors {
        let materials = crate::presentation::material_diffuse_colors(
            ctx,
            data,
            scan.archive,
            scan.metadata.properties.writer_version,
            &scan.tables,
        )?;
        crate::objects::resolve_material_colors(
            &mut scan.objects,
            &scan.metadata,
            &materials,
            &mut scan.warnings,
        );
    }
    if ctx.container_only() && scan.archive.is_chunked() {
        return container_only_result(&scan);
    }
    crate::decode::decode(token, &scan, crate::mesh::MeshExpand::new(ctx, root))
}

impl EncoderBackend for RhinoCodec {
    const FORMAT: FormatId = <Self as CodecBackend>::FORMAT;
    const NAME: &'static str = "Rhino";
    const DEMAND: DecodeDemand = DecodeDemand::at(DecodeDepth::Geometry);
    const REUSES_SOURCE: bool = false;
    const EDIT_SUPPORT: EditSupport = EditSupport::EvaluatedOnly;
    const APPLIES_DEACTIVATION: bool = true;
    type Target = Catalog;
    const TARGET: Catalog = cadmpeg_ir::write_catalog!(RhinoArchiveVersion::TARGETS, Some(3));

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

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
