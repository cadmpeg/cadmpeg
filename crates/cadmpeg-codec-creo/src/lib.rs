// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for PTC Creo Parametric and Pro/ENGINEER `.prt` files
//! stored in the PSB container (`#UGC:1` and `#UGC:2`).
//!
//! [`CreoCodec`] implements [`cadmpeg_ir::codec::Codec`]: it detects the UGC
//! signature (distinguishing Creo `.prt` files from Siemens NX `.prt` files),
//! enumerates named sections, and decodes supported geometry, topology,
//! sketches, and design records into [`cadmpeg_ir::document::CadIr`].
//!
//! <!-- generated: capability creo -->
//! Support: L1 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#creo-parametric-prt)).
//! <!-- /generated: capability creo -->
//!
//! # Inspect and decode
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_creo::CreoCodec;
//! use cadmpeg_core::decode::InspectOptions;
//! use cadmpeg_ir::codec::Codec;
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("part.prt")?;
//! let summary = CreoCodec.inspect(&mut input, &InspectOptions::default())?;
//! println!("{} sections", summary.entries.len());
//! # Ok(())
//! # }
//! ```
//!
//! Call [`cadmpeg_ir::Codec::decode`] to produce a
//! [`cadmpeg_ir::document::CadIr`] document and its
//! [`cadmpeg_ir::report::decode::DecodeReport`].
//!
//! # Format and transfer
//!
//! A PSB file begins with an ASCII `#UGC:1` or `#UGC:2` header. Legacy files
//! store a `P_OBJECT` body with optional named sections; newer files store a
//! table of contents followed by named binary sections.
//!
//! Decode transfers complete model-space planes, selected cylinders, placed
//! cones, tori, and spheres, interpolation and NURBS carriers with complete
//! control bodies, reference lines, circles, and ellipses, connected topology
//! with analytic intersections and pcurves, `SolidPrimdata` triangle strips,
//! a root product identity occurrence, placed section sketches, and typed
//! features, parameters, and expressions. Recognized PSB geometry sections are
//! retained as [`cadmpeg_ir::unknown::UnknownRecord`] values. Unresolved
//! prototype instances, curve families, face bindings, and feature evaluations
//! are recorded in the decode report.

mod assembly;
mod axis;
mod compress;
mod container;
mod coverage;
mod curve;
mod datum;
mod decode;
mod dialect;
mod double_xar;
mod feature;
mod general_tolerance;
mod identity;
mod interpolation_grid;
mod lane_refusal;
/// Byte-offset constants generated from `docs/layouts/creo.toml`.
mod layout;
mod legacy;
mod legacy_family;
mod legacy_feature;
mod legacy_geometry;
mod loop_array;
mod loss;
mod placement;
mod primdata;
mod psb;
mod reference;
mod scalar;
mod surface;
mod topology;
mod vecmath;

#[doc(hidden)]
pub mod fuzz;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Index `value` under `key`; `None` marks a key that two or more values carry.
fn insert_unique<K: Ord, V>(rows: &mut std::collections::BTreeMap<K, Option<V>>, key: K, value: V) {
    match rows.entry(key) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(Some(value));
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            entry.insert(None);
        }
    }
}

/// Keep a refusal that a caller reports after it leaves an `Option` chain.
fn capture_refusal<T>(
    refusal: &mut Option<CodecError>,
    result: Result<T, CodecError>,
) -> Option<T> {
    result.map_err(|error| *refusal = Some(error)).ok()
}

/// Codec for Creo Parametric and Pro/ENGINEER PSB `.prt` files.
#[derive(Debug, Default, Clone, Copy)]
pub struct CreoCodec;

impl CodecBackend for CreoCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn detect_impl(
        &self,
        _ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();
        // UGC signatures identify the Creo/Pro-E PSB container and
        // distinguish it from a Siemens NX `.prt` sharing the extension.
        if container::looks_like_creo(prefix) {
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
        let scan = container::scan_bytes(ctx, root.window())?;
        let classification = dialect::classify(&scan)?;
        Ok(container::summarize(&scan, classification))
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
