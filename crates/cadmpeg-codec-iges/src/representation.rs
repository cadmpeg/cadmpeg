// SPDX-License-Identifier: Apache-2.0
//! IGES representation dispatch and physical-envelope classification.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use crate::card;
use crate::layout::binary_flag;
use cadmpeg_core::{CodecError, ReadSeek};
use cadmpeg_ir::codec::Confidence;
use std::io::{Cursor, ErrorKind, SeekFrom};

const DETECTION_PREFIX_BYTES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Representation {
    FixedAscii,
    CompressedAscii,
    Binary,
}

impl Representation {
    pub(crate) const fn container_kind(self) -> cadmpeg_ir::ContainerKind {
        match self {
            Self::FixedAscii => cadmpeg_ir::ContainerKind::FixedAscii,
            Self::CompressedAscii => cadmpeg_ir::ContainerKind::CompressedAscii,
            Self::Binary => cadmpeg_ir::ContainerKind::Binary,
        }
    }

    /// The discriminant value `crates/cadmpeg-registry/docs/dialects.toml` states for this
    /// representation, and the value the `representation` source attribute and
    /// the non-Fixed-ASCII container kind carry.
    pub(crate) const fn as_str(self) -> &'static str {
        self.container_kind().as_str()
    }
}

fn compressed_ascii(prefix: &[u8]) -> bool {
    let Some(flag) = prefix.get(..80) else {
        return false;
    };
    flag.get(72) == Some(&b'C') && flag.iter().all(|byte| (b' '..=b'~').contains(byte))
}

fn binary(prefix: &[u8]) -> bool {
    let Some(flag) = prefix.get(..binary_flag::LEN) else {
        return false;
    };
    flag.get(binary_flag::IDENTIFIER) == Some(&b'B')
        && flag.get(binary_flag::REMAINING_BYTE_COUNT..binary_flag::PRIMITIVE_BIT_LENGTHS)
            == Some(
                binary_flag::REMAINING_BYTE_COUNT_VALUE
                    .to_be_bytes()
                    .as_slice(),
            )
        && flag.get(binary_flag::SECTION_DISPLACEMENTS) == Some(&b'B')
        && flag.get(16) == Some(&b'S')
        && flag.get(21) == Some(&b'G')
        && flag.get(26) == Some(&b'D')
        && flag.get(31) == Some(&b'P')
        && flag.get(36) == Some(&b'T')
        && flag.get(binary_flag::SECTION_MARKER) == Some(&b'B')
        && flag
            .get(binary_flag::SEQUENCE_PADDING..binary_flag::SEQUENCE)
            .is_some_and(|pad| pad.iter().all(|byte| matches!(byte, b' ' | b'0')))
        && flag.get(binary_flag::SEQUENCE) == Some(&b'1')
}

fn classify_prefix(prefix: &[u8]) -> Option<Representation> {
    if compressed_ascii(prefix) {
        Some(Representation::CompressedAscii)
    } else if binary(prefix) {
        Some(Representation::Binary)
    } else if card::detect_fixed_ascii(prefix) == Confidence::High {
        Some(Representation::FixedAscii)
    } else {
        None
    }
}

pub(crate) fn confidence(prefix: &[u8]) -> Confidence {
    match classify_prefix(prefix) {
        Some(_) => Confidence::High,
        None => Confidence::No,
    }
}

pub(crate) fn classify(reader: &mut dyn ReadSeek) -> Result<Option<Representation>, CodecError> {
    let position = reader.stream_position()?;
    let mut prefix = [0; DETECTION_PREFIX_BYTES];
    let mut count = 0;
    while let Some(buf) = prefix.get_mut(count..) {
        if buf.is_empty() {
            break;
        }
        match reader.read(buf) {
            Ok(0) => break,
            Ok(read) => count = count.checked_add(read).unwrap_or(prefix.len()),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(CodecError::Io(error)),
        }
    }
    reader.seek(SeekFrom::Start(position))?;
    Ok(classify_prefix(prefix.get(..count).unwrap_or(&prefix)))
}

pub(crate) fn classify_whole(bytes: &[u8]) -> Result<Option<Representation>, CodecError> {
    if let Some(representation) = classify(&mut Cursor::new(bytes))? {
        return Ok(Some(representation));
    }
    Ok(card::whole_file_fixed_ascii(bytes).then_some(Representation::FixedAscii))
}

#[cfg(test)]
mod tests;
