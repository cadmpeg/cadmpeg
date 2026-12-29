// SPDX-License-Identifier: Apache-2.0
//! Native binary transmits (`parasolid.md` §9) read into the neutral-binary
//! stream of §1 and §2.

use cadmpeg_core::CodecError;

use crate::records::transcode::little_endian::{self, LittleEndianForm};

/// Rewrites a native binary transmit as the neutral-binary encoding of §1.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when the transmit header, a first-use
/// declaration, or a node does not follow the native grammar, when the
/// header states user fields, or when a node index exceeds the neutral
/// pointer range.
pub fn to_neutral(bytes: &[u8]) -> Result<Vec<u8>, CodecError> {
    let (out, stop) = little_endian::transcode_to_vec(bytes, LittleEndianForm::Native)?;
    if let Some(stop) = stop {
        return Err(CodecError::malformed(format_args!(
            "Parasolid native transmit at byte {}: {}",
            stop.offset, stop.reason
        )));
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
