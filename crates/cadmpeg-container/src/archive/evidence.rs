// SPDX-License-Identifier: Apache-2.0
//! What the first bytes of a ZIP show about one package format.

use std::borrow::Cow;

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::CodecError;

use super::records::LocalHeader;
use super::{
    central_header_at, directory_admission, index, locate, Admission, ArchiveSnapshot,
    ZipCompression,
};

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
        if !ArchiveSnapshot::starts_with_member(prefix) {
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
        let signed = index == 0 && member.is_signed(ctx, &is_signed)?;
        Ok(if signed { Self::Signed } else { Self::Named })
    }

    /// Like [`Self::read`], but only the first member in physical archive order
    /// counts as a format marker.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of a read. Bytes that are not a readable
    /// ZIP are no error.
    pub fn read_first(
        ctx: &DecodeContext<'_>,
        prefix: &[u8],
        is_member: impl Fn(&str) -> bool,
        is_signed: impl Fn(&[u8]) -> bool,
    ) -> Result<Self, CodecError> {
        if !ArchiveSnapshot::starts_with_member(prefix) {
            return Ok(if footer_first_matches(ctx, prefix, is_member)? {
                Self::Listed
            } else {
                Self::None
            });
        }
        let Some(member) = local_members(prefix).next() else {
            return Ok(Self::Zip);
        };
        if !is_member(&member.name) {
            return Ok(Self::Zip);
        }
        Ok(if member.is_signed(ctx, &is_signed)? {
            Self::Signed
        } else {
            Self::Named
        })
    }
}

struct LocalMember<'bytes> {
    name: Cow<'bytes, str>,
    compression: ZipCompression,
    encrypted: bool,
    payload: &'bytes [u8],
}

impl LocalMember<'_> {
    fn is_signed(
        &self,
        ctx: &DecodeContext<'_>,
        is_signed: &impl Fn(&[u8]) -> bool,
    ) -> Result<bool, CodecError> {
        if self.encrypted {
            return Ok(false);
        }
        Ok(self
            .compression
            .start(ctx, self.payload, HEAD_BYTES)?
            .is_some_and(|head| is_signed(&head)))
    }
}

fn footer_first_matches(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    is_member: impl Fn(&str) -> bool,
) -> Result<bool, CodecError> {
    if !ArchiveSnapshot::has_footer(bytes) {
        return Ok(false);
    }
    let admitted = match directory_admission(ctx, bytes) {
        Ok(Admission::Indexed(admitted)) => admitted,
        Ok(Admission::Unreadable(_)) => return Ok(false),
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(false),
    };
    let mut earliest: Option<(u64, u64)> = None;
    let mut central = admitted.central_start;
    for _ in 0..admitted.entry_count {
        let Some((header, next)) = central_header_at(bytes, central) else {
            return Ok(false);
        };
        let Some(record) = locate::bytes_at(bytes, central).get(..header.len()) else {
            return Ok(false);
        };
        let Ok(extent) = header.extent(record.get(header.extra()).unwrap_or_default()) else {
            return Ok(false);
        };
        if earliest.is_none_or(|(best_local, _)| extent.local < best_local) {
            earliest = Some((extent.local, central));
        }
        central = next;
    }
    let Some((_, first_central)) = earliest else {
        return Ok(false);
    };
    let Ok((name, _)) = index::declaration_name(bytes, first_central, admitted.entries_end) else {
        return Ok(false);
    };
    Ok(is_member(&name))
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
            !(header.has_wide_sizes() || header.has_descriptor() && header.compressed == 0);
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
            encrypted: header.flags & 1 != 0,
            payload,
        })
    })
}

#[cfg(test)]
mod tests;
