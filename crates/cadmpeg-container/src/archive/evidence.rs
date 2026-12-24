// SPDX-License-Identifier: Apache-2.0
//! What the first bytes of a ZIP show about one package format.

use std::borrow::Cow;

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::records::LocalHeader;
use super::{ArchiveSnapshot, ZipCompression};

/// The most expanded bytes that a signature test gets.
const HEAD_BYTES: usize = 64 * 1024;

/// How the first bytes of a file name a package format. A codec gives each
/// answer its own confidence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageEvidence {
    /// The bytes start with no local header, and end with no directory that
    /// names a member of the format.
    None,
    /// The bytes start a ZIP, and no local header names a member of the format.
    Zip,
    /// The bytes start with no local header, and end with a directory that
    /// names a member of the format.
    Listed,
    /// A local header names a member of the format.
    Named,
    /// The first member is one of the format, and starts with its signature.
    Signed,
}

impl PackageEvidence {
    /// Reads the evidence in `prefix`, the first bytes of a file or its
    /// directory image. `is_member` tests a member name, and `is_signed` the
    /// first expanded bytes of the first member.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of a read. Bytes that are not a readable
    /// ZIP are no error.
    pub fn read(
        ctx: &DecodeContext<'_>,
        prefix: &[u8],
        is_member: impl Fn(&str) -> bool,
        is_signed: impl Fn(&[u8]) -> bool,
    ) -> Result<Self, CodecError> {
        if !prefix.starts_with(&LocalHeader::SIGNATURE) {
            return Ok(if ArchiveSnapshot::footer_lists(ctx, prefix, is_member)? {
                Self::Listed
            } else {
                Self::None
            });
        }
        let Some((index, member)) = local_members(prefix)
            .enumerate()
            .find(|(_, member)| is_member(&member.name))
        else {
            return Ok(Self::Zip);
        };
        let signed = index == 0
            && match member.compression {
                ZipCompression::Stored => is_signed(member.payload),
                ZipCompression::Deflate => ctx
                    .inflate_probe(View::over_retained(member.payload), HEAD_BYTES, false)?
                    .is_some_and(|head| is_signed(&head)),
                ZipCompression::Zstd | ZipCompression::Unsupported(_) => false,
            };
        Ok(if signed { Self::Signed } else { Self::Named })
    }
}

/// A member whose local header stands in the first bytes of a ZIP.
struct LocalMember<'bytes> {
    name: Cow<'bytes, str>,
    compression: ZipCompression,
    /// The stored bytes of the member, or all bytes after its header where the
    /// header states no size or more than there are.
    payload: &'bytes [u8],
}

/// The members of `prefix`, the first bytes of a ZIP, up to the first name that
/// the prefix cuts. The next member starts at the first header signature after
/// the stated data of a member, or after its header where that states no size.
fn local_members(prefix: &[u8]) -> impl Iterator<Item = LocalMember<'_>> {
    let mut rest = prefix;
    std::iter::from_fn(move || {
        let header = LocalHeader::read(rest)?;
        let name = String::from_utf8_lossy(rest.get(header.name())?);
        let data = rest.get(header.len()..).unwrap_or_default();
        let has_size =
            !header.has_wide_sizes() && !(header.has_descriptor() && header.compressed == 0);
        let size = if has_size {
            index_from_u32(header.compressed)
        } else {
            0
        };
        let payload = data.get(..size).filter(|_| has_size).unwrap_or(data);
        let after = data.get(size..).unwrap_or_default();
        rest = cadmpeg_core::bytes::find(after, &LocalHeader::SIGNATURE)
            .and_then(|next| after.get(next..))
            .unwrap_or_default();
        Some(LocalMember {
            name,
            compression: ZipCompression::of(header.method),
            payload,
        })
    })
}

#[cfg(test)]
mod tests;
