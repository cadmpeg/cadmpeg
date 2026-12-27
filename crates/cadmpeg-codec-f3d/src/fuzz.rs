// SPDX-License-Identifier: Apache-2.0
//! Archive builders for the `cadmpeg-fuzz` seed generators.
//!
//! The helpers write the current synthetic Fusion manifests so a seed reaches
//! B-rep decode instead of failing at the top-level manifest.
#![doc(hidden)]

use std::io::{Cursor, Write};

use cadmpeg_core::CodecError;
use zip::CompressionMethod;

/// A stored `.f3d` archive with the current synthetic manifests and one SMBH body.
///
/// # Errors
///
/// Returns [`CodecError`] when a manifest cannot be generated or the ZIP cannot
/// be written.
pub fn archive_with_smbh(smbh: &[u8]) -> Result<Vec<u8>, CodecError> {
    archive_with_members(&[("FusionAssetName[Active]/Breps.BlobParts/Body1.smbh", smbh)])
}

/// A stored `.f3d` archive with the current synthetic manifests and `members`.
///
/// # Errors
///
/// Returns [`CodecError`] when a manifest cannot be generated or the ZIP cannot
/// be written.
pub fn archive_with_members(members: &[(&str, &[u8])]) -> Result<Vec<u8>, CodecError> {
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("Manifest.dat", stored)
        .map_err(|error| CodecError::malformed(format_args!("F3D seed ZIP: {error}")))?;
    zip.write_all(&crate::manifest::generated_top_level()?)
        .map_err(|error| CodecError::malformed(format_args!("F3D seed ZIP: {error}")))?;
    zip.start_file(
        format!(
            "{}/Manifest.dat",
            crate::manifest::GENERATED_DESIGN_ASSET_FOLDER
        ),
        stored,
    )
    .map_err(|error| CodecError::malformed(format_args!("F3D seed ZIP: {error}")))?;
    zip.write_all(&crate::manifest::generated_design_asset()?)
        .map_err(|error| CodecError::malformed(format_args!("F3D seed ZIP: {error}")))?;
    for &(name, bytes) in members {
        zip.start_file(name, stored)
            .map_err(|error| CodecError::malformed(format_args!("F3D seed ZIP: {error}")))?;
        zip.write_all(bytes)
            .map_err(|error| CodecError::malformed(format_args!("F3D seed ZIP: {error}")))?;
    }
    zip.finish()
        .map(std::io::Cursor::into_inner)
        .map_err(|error| CodecError::malformed(format_args!("F3D seed ZIP: {error}")))
}
