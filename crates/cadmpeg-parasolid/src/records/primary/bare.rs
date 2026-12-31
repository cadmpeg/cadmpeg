// SPDX-License-Identifier: Apache-2.0
//! The bare-binary transmit form (`parasolid.md` §1.1) read into the
//! neutral-binary stream of §1 and §2.

use cadmpeg_core::CodecError;

use crate::records::transcode::little_endian::{self, LittleEndian, LittleEndianForm};
use crate::records::transcode::{self, TransmitStop};

/// One bare-binary stream read into its neutral-binary encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BareStream {
    /// The neutral-binary stream: the header and every node read before the
    /// terminator or the stop, and the bytes after the terminator.
    ///
    /// Its signature `PS` replaces the bare signature `B`, so that every
    /// other byte offset is one greater than in the bare stream.
    pub binary: Vec<u8>,
    /// Where reading stopped before the terminator.
    pub stop: Option<TransmitStop>,
    /// Declared count of 4-byte user-field words skipped after each node.
    pub user_field_words: u32,
    /// Whether any skipped user-field byte was nonzero.
    pub nonzero_user_fields: bool,
}

/// Reads the bare-binary transmit stream `stream` into its neutral-binary
/// encoding.
///
/// # Errors
///
/// Returns an error when an embedded field name is outside printable ASCII.
pub fn read(stream: &[u8]) -> Result<BareStream, CodecError> {
    let (binary, transcoded) = little_endian::transcode_to_vec(stream, LittleEndianForm::Bare)?;
    Ok(BareStream {
        binary,
        stop: transcoded.stop,
        user_field_words: transcoded.user_field_words,
        nonzero_user_fields: transcoded.nonzero_user_fields,
    })
}

/// The neutral-binary transmit header that the bare-binary stream `stream`
/// opens with.
///
/// Returns `None` when the stream opens with no bare-binary header.
#[must_use]
pub fn binary_header(stream: &[u8]) -> Option<Vec<u8>> {
    transcode::binary_header(&mut LittleEndian::new(stream, LittleEndianForm::Bare))
}

#[cfg(test)]
mod tests;
