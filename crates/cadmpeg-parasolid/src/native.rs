// SPDX-License-Identifier: Apache-2.0
//! Native binary transmits (`parasolid.md` §9) read into the neutral-binary
//! stream of §1 and §2.

use cadmpeg_core::CodecError;

use crate::records::transcode::little_endian::{self, LittleEndianForm};
use crate::records::transcode::TransmitStop;

/// One native binary transmit stream read into its neutral-binary encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeStream {
    /// The neutral-binary stream: the header and every node read before the
    /// terminator or the stop, and the bytes after the terminator.
    pub binary: Vec<u8>,
    /// Where reading stopped before the terminator.
    pub stop: Option<TransmitStop>,
    /// Declared count of 4-byte user-field words skipped after each node.
    pub user_field_words: u32,
    /// Whether any skipped user-field byte was nonzero.
    pub nonzero_user_fields: bool,
}

/// Reads a native binary transmit (`parasolid.md` §9) into the neutral-binary
/// encoding of §1, keeping the nodes read before a stop.
///
/// # Errors
///
/// Returns an error when an embedded field name is outside printable ASCII.
pub fn read(bytes: &[u8]) -> Result<NativeStream, CodecError> {
    let (binary, transcoded) = little_endian::transcode_to_vec(bytes, LittleEndianForm::Native)?;
    Ok(NativeStream {
        binary,
        stop: transcoded.stop,
        user_field_words: transcoded.user_field_words,
        nonzero_user_fields: transcoded.nonzero_user_fields,
    })
}

/// Rewrites a native binary transmit as the neutral-binary encoding of §1.
///
/// # Errors
///
/// Returns [`CodecError::Malformed`] when the transmit header, a first-use
/// declaration, or a node does not follow the native grammar, when the
/// header states user fields, or when a node index exceeds the neutral
/// pointer range.
pub fn to_neutral(bytes: &[u8]) -> Result<Vec<u8>, CodecError> {
    let stream = read(bytes)?;
    if let Some(stop) = stream.stop {
        return Err(CodecError::malformed(format_args!(
            "Parasolid native transmit at byte {}: {}",
            stop.offset, stop.reason
        )));
    }
    Ok(stream.binary)
}

#[cfg(test)]
mod tests;
