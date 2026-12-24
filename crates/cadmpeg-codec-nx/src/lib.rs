// SPDX-License-Identifier: Apache-2.0
//! Read-only decoder for Siemens NX `.prt` files (`SPLMSSTR` containers) into
//! [`cadmpeg_ir::document::CadIr`].
//!
//! [`NxCodec`] detects the `SPLMSSTR` signature (distinguishing NX `.prt` files
//! from PTC Creo `.prt` files), extracts compressed Parasolid neutral-binary
//! streams, and decodes supported B-rep geometry, JT tessellation, object-model
//! records, and part metadata.
//!
//! <!-- generated: capability nx -->
//! Support: L3 ([ladder](https://github.com/cadmpeg/cadmpeg/blob/main/docs/format-support.md#siemens-nx-prt)).
//! <!-- /generated: capability nx -->
//!
//! # Decode
//!
//! ```no_run
//! use std::fs::File;
//!
//! use cadmpeg_codec_nx::NxCodec;
//! use cadmpeg_ir::codec::{Codec, CodecBackend, DecodeOptions};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let mut input = File::open("part.prt")?;
//! let result = NxCodec.decode(&mut input, &DecodeOptions::default())?;
//!
//! println!("{} bodies", result.ir().geometry.bodies.len());
//! for loss in &result.report().losses {
//!     println!("{:?}: {}", loss.severity, loss.message);
//! }
//! # Ok(())
//! # }
//! ```
//!
//! [`Codec::inspect`](cadmpeg_ir::codec::Codec::inspect) returns the `SPLMSSTR`
//! directory and stream classifications without decoding entities. Setting
//! `DecodeOptions::depth` to `DecodeDepth::Container` emits metadata IR only.
//!
//! # Format and transfer
//!
//! Parasolid metre coordinates convert to millimetres in `CadIr`, and each
//! inflated Parasolid stream stays attached as an unknown record. `RMFastLoad`
//! body selection retains bodies whose full nonempty topology node-ID set lies
//! inside the active object-ID set, falling back to terminal partition lineage
//! when complete. Paired and unpaired Deltas streams retain physical events
//! without applying aggregate semantic bytes.
//!
//! Decode transfers analytic and NURBS carriers, connected B-rep topology where
//! references close, embedded JT display meshes, JPEG previews, TIFF textures,
//! ordered feature-operation records, body dependencies, Boolean operations,
//! sketch record lanes, numeric expressions, part attributes, and raw native
//! assembly placement frames. Inspect
//! [`cadmpeg_ir::report::decode::DecodeReport`] before consuming decoded data.

macro_rules! propagate_resource {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => return Some(Err(error)),
        }
    };
}

mod canonical_uuid;
mod container;
mod decode;
mod dialect;
mod formula;
mod inspect;
mod jt;
mod jt_topology;
/// Byte-offset constants generated from `docs/layouts/nx.toml`.
mod layout;
mod loss;
mod native;
mod om;
mod om_tokens;
mod parasolid;
mod payload_text;
mod scan_notes;

const RETAINED_PARASOLID_STREAM_ID_PREFIX: &str = "nx:container:parasolid#";

#[doc(hidden)]
pub mod fuzz;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{CodecBackend, Confidence, Decoded, FormatId};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::ContainerSummary;

/// Decoder and inspector for Siemens NX `.prt` files.
#[derive(Debug, Default, Clone, Copy)]
pub struct NxCodec;

impl CodecBackend for NxCodec {
    const FORMAT: FormatId = cadmpeg_ir::format_id!(dialect::registry_ids::FORMAT);

    fn validate_native(
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        ir: &cadmpeg_ir::CadIr,
        source: Option<&cadmpeg_ir::SourceFidelity>,
    ) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
        let Some(namespace) = ir.native.own(token) else {
            return Ok(Vec::new());
        };
        let admitted =
            native::display_jt::admission::DisplayJtGraph::from_namespace(ctx, namespace)
                .and_then(|_| {
                    native::structure::occurrences::FastLoadOccurrences::from_namespace(
                        ctx, namespace,
                    )
                })
                .and_then(|_| native::admit_construction_records(ctx, namespace))
                .and_then(|()| native::rmfastload_storage::admit(ctx, namespace))
                .and_then(|()| native::assembly_placement::admit_object_records(ctx, namespace))
                .and_then(|()| native::admit_deltas_records(ctx, namespace, source));
        Ok(match admitted {
            Ok(findings) => findings,
            Err(error) => {
                let message = error.to_string();
                let codec_error = CodecError::from(error);
                if matches!(codec_error, CodecError::ResourceLimit(_)) {
                    return Err(codec_error);
                }
                vec![cadmpeg_ir::report::check::Finding {
                    related: Vec::new(),
                    check: cadmpeg_ir::report::check::Check::NativeLinks,
                    rule: cadmpeg_ir::rule_name!("nx/lib.native-namespace"),
                    severity: cadmpeg_ir::report::Severity::Error,
                    message,
                    entity: None,
                }]
            }
        })
    }
    fn detect_impl(
        &self,
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        prefix: cadmpeg_core::decode::View<'_>,
    ) -> Result<Confidence, cadmpeg_core::CodecError> {
        let prefix = prefix.window();

        if container::looks_like_nx(prefix) || container::looks_like_legacy_nx(ctx, prefix)? {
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
        let scan = decode::scan(ctx, root)?;
        inspect::summarize(&scan)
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
