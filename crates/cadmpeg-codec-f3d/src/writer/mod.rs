// SPDX-License-Identifier: Apache-2.0
//! Encode source-less F3D archives and apply supported edits to retained source
//! archives.

pub(crate) mod generate;
pub(crate) mod patch;
pub(crate) mod primitives;
pub(crate) mod target;

/// Every text field this writer fits to its width (cadir-v11.md §3.4).
#[cfg(test)]
pub(crate) const CAPACITY_FIELDS: &[cadmpeg_ir::codec::write::capacity::TextCapacity] = &[
    generate::configuration_root::TABLE_ID,
    generate::configuration_root::ROW_ID,
];

#[cfg(test)]
mod tests;

use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::kept_source::{admitted, ReadOnce};
use cadmpeg_ir::codec::{CodecBackend, DecodeResult};
use cadmpeg_ir::native::NativeToken;

use crate::container::ContainerScan;

/// The source archive that the fidelity of a document keeps. A write scans it
/// and decodes it at most once.
pub(crate) struct KeptArchive<'a> {
    bytes: &'a [u8],
    /// What the scan and the decode allocate.
    arena: &'a DecodeArena,
    scan: ReadOnce<ContainerScan<'a>>,
    decoded: ReadOnce<DecodeResult>,
}

impl<'a> KeptArchive<'a> {
    pub(crate) fn new(bytes: &'a [u8], arena: &'a DecodeArena) -> Self {
        Self {
            bytes,
            arena,
            scan: ReadOnce::default(),
            decoded: ReadOnce::default(),
        }
    }

    pub(crate) const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub(crate) fn scan<'c: 'a>(
        &self,
        ctx: &DecodeContext<'c>,
    ) -> Result<&ContainerScan<'a>, CodecError> {
        self.scan.get_or_read(|| {
            ctx.with_arena(self.arena, |ctx| {
                let root = ctx.open_input(self.bytes, "F3D retained source archive")?;
                crate::container::scan_for_write(ctx, root)
            })
        })
    }

    pub(crate) fn decoded<'c: 'a>(
        &self,
        ctx: &DecodeContext<'c>,
        token: NativeToken,
    ) -> Result<&DecodeResult, CodecError> {
        self.decoded.get_or_read(|| {
            let scan = self.scan(ctx)?;
            ctx.with_arena(self.arena, |ctx| decoded(ctx, token, scan))
        })
    }
}

/// The document that the decode of the archive of `scan` returns.
fn decoded(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &ContainerScan<'_>,
) -> Result<DecodeResult, CodecError> {
    let decoded = match ctx.run_part(|| crate::f3z::decode_scanned(ctx, token, scan))? {
        Ok(decoded) => decoded,
        Err(error @ CodecError::ResourceLimit(_)) => {
            return Err(CodecError::NotImplemented(format!(
                "retained F3D member: {error}"
            )));
        }
        Err(error) => return Err(error),
    };
    admitted(ctx, decoded, <crate::F3dCodec as CodecBackend>::FORMAT)
}
