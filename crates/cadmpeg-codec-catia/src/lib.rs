// SPDX-License-Identifier: Apache-2.0
//! CATIA V5 decoder, replay, and dimension edits for retained `.CATPart` files.
//!
//! [`CatiaCodec`] implements [`cadmpeg_ir::codec::Codec`]: it detects the
//! `V5_CFV2` container signature, lists catalogued logical streams, classifies
//! the storage variant, and decodes supported geometry, topology, design
//! records, presentation data, and framed product structure.
//!
//! <!-- generated: capability catia -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#catia-v5-catpart)).
//! <!-- /generated: capability catia -->
//!
//! # Decode
//!
//! ```
//! use std::fs::File;
//!
//! use cadmpeg_codec_catia::CatiaCodec;
//! use cadmpeg_ir::codec::{Codec, CodecBackend, DecodeOptions};
//!
//! # fn run() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("part.CATPart")?;
//! let decoded = CatiaCodec.decode(&mut input, &DecodeOptions::default())?;
//! println!("{} surfaces", decoded.ir().geometry.surfaces.len());
//! # Ok(())
//! # }
//! ```
//!
//! Inspect `decoded.report().losses` before consuming model data. Unresolved
//! native payloads remain attached as unknown records alongside machine-readable
//! losses.
//!
//! Format semantics live in
//! [`docs/formats/catia.md`](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md).

mod admission;
mod analytic;
mod appearance;
mod appearance_binding;
mod assemble;
mod boundary_roles;
mod catalog;
mod cavity_shells;
mod checked;
mod classes;
mod closed_shell;
mod compact_mesh;
mod container;
mod coverage;
mod decode;
mod design_feature;
mod design_v11;
mod dialect;
mod display_mesh;
mod drawing;
mod edge_sections;
mod entity_table;
mod face_carrier;
mod face_check;
mod face_family;
mod face_groups;
mod families;
mod formula;
mod grouped_mesh;
mod ids;
/// Byte-offset constants generated from `docs/layouts/catia.toml`.
mod layout;
mod legacy_entity;
mod loss;
mod math;
mod mesh_boundary;
mod mesh_index;
mod mesh_owner;
mod naming_report;
mod native;
mod nurbs;
mod object_graph;
mod offset_nurbs;
mod operation;
mod places;
mod pmi;
mod presentation;
mod product;
mod relation_signature;
mod resource;
mod sketch;
mod sketch_record;
mod solve;
mod storage_property;
mod summary;
mod support;
mod surface_distance;
mod surfacic_mesh;
mod swept_distance;
mod trim_packet;
mod value_block;
mod variant;
mod visualization_table;
mod wire;
mod writer;

#[doc(hidden)]
pub mod fuzz;

// resource-cap: MAX_EXACT_ARC_SPANS = 2
const MAX_EXACT_ARC_SPANS: f64 = 4_096.0;

// resource-cap: MAX_NURBS_SURFACE_CONTROL_POINTS = 2
const MAX_NURBS_SURFACE_CONTROL_POINTS: usize = 1_000_000;

fn nurbs_surface_control_count(u_count: usize, v_count: usize) -> Option<usize> {
    u_count
        .checked_mul(v_count)
        .filter(|count| *count <= MAX_NURBS_SURFACE_CONTROL_POINTS)
}

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded};
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// The CATIA V5 `.CATPart` codec.
#[derive(Debug, Default, Clone, Copy)]
pub struct CatiaCodec;

pub use container::{classify_v5_document, V5DocumentKind, V5OuterStreamView};

impl CodecBackend for CatiaCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);
    fn detect_impl(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();

        if container::looks_like_catia(prefix) {
            if container::is_standalone_cgr_prefix(prefix) {
                Ok(Confidence::Low)
            } else {
                Ok(Confidence::High)
            }
        } else {
            Ok(Confidence::No)
        }
    }
    fn inspect_impl(
        &self,
        ctx: &DecodeContext<'_>,
        root: View<'_>,
    ) -> Result<ContainerSummary, CodecError> {
        let scan = crate::families::scan::FamilyScan::read(ctx, root.window())?;
        summary::summarize(ctx, &scan)
    }

    fn decode_impl(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        root: View<'_>,
    ) -> Result<Decoded, CodecError> {
        decode::decode(ctx, token, root)
    }
}

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod integration_tests;
#[cfg(test)]
mod test_support;
