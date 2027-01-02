// SPDX-License-Identifier: Apache-2.0
//! What the first bytes of a ZIP show about one package format.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

use super::records::LocalHeader;
use super::{ArchiveSnapshot, ZipCompression};

const HEAD_BYTES: usize = 64 * 1024;

/// How the first bytes of a file name a package format.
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
        let signed = index == 0
            && !member.encrypted
            && member
                .compression
                .start(ctx, member.payload, HEAD_BYTES)?
                .is_some_and(|head| is_signed(&head));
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
        if ArchiveSnapshot::starts_with_member(prefix) {
            return match local_members(prefix).next() {
                Some(member) if is_member(&member.name) => {
                    Self::read(ctx, prefix, is_member, is_signed)
                }
                _ => Ok(Self::Zip),
            };
        }
        if !ArchiveSnapshot::has_footer(prefix) {
            return Ok(Self::None);
        }
        match ArchiveSnapshot::with_repeated_names(ctx, View::over_retained(prefix)) {
            Err(error @ CodecError::ResourceLimit(_)) => Err(error),
            Ok(archive)
                if archive
                    .first_member()
                    .is_some_and(|entry| is_member(&entry.name)) =>
            {
                Ok(Self::Listed)
            }
            _ => Ok(Self::None),
        }
    }

    /// The confidence of a format whose signed first member proves it, and
    /// whose member name alone does not.
    pub fn confidence(self) -> Confidence {
        match self {
            Self::Signed => Confidence::High,
            Self::Named | Self::Listed => Confidence::Medium,
            Self::Zip => Confidence::Low,
            Self::None => Confidence::No,
        }
    }

    /// Walks the local ZIP headers at the start of `prefix`, up to the first
    /// name cut off by the prefix.
    pub fn local_members(prefix: &[u8]) -> impl Iterator<Item = LocalMember<'_>> {
        local_members(prefix)
    }
}

/// What one package format makes of the members of a ZIP. [`Self::confidence`]
/// is the one ladder that reads them: the local headers when the bytes start
/// with a member, else the directory that ends them.
pub struct PackagePolicy<F, I, P> {
    /// Whether a member name shows that the ZIP belongs to another format.
    pub forbids: F,
    /// Takes each member name, and returns whether the names so far identify
    /// the format.
    pub identifies: I,
    /// Whether a local member proves the format by what it holds.
    pub proves: P,
    /// The most local headers that are read.
    pub member_limit: usize,
    /// The confidence when the local headers identify the format and no member
    /// proves it.
    pub named: Confidence,
    /// The confidence of a ZIP whose local headers do neither.
    pub bare: Confidence,
    /// The confidence of a ZIP whose local headers hold a forbidding name.
    pub forbidden: Confidence,
}

impl<F, I, P> PackagePolicy<F, I, P>
where
    F: Fn(&str) -> bool,
    I: FnMut(&str) -> bool,
    P: FnMut(&LocalMember<'_>) -> Result<bool, CodecError>,
{
    /// The confidence of the format for `prefix`, the first bytes of a file or
    /// its directory image. A forbidding name gives `forbidden`, else a
    /// proving member gives [`Confidence::High`]. A directory that identifies the
    /// format without local headers before it gives [`Confidence::Medium`], and
    /// one with a forbidding name [`Confidence::No`].
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of a read or of `proves`.
    pub fn confidence(
        mut self,
        ctx: &DecodeContext<'_>,
        prefix: &[u8],
    ) -> Result<Confidence, CodecError> {
        if !ArchiveSnapshot::starts_with_member(prefix) {
            let listed = !ArchiveSnapshot::footer_lists(ctx, prefix, &self.forbids)?
                && ArchiveSnapshot::footer_lists(ctx, prefix, &mut self.identifies)?;
            return Ok(if listed {
                Confidence::Medium
            } else {
                Confidence::No
            });
        }
        let mut proved = false;
        let mut identified = false;
        for member in local_members(prefix).take(self.member_limit) {
            if (self.forbids)(&member.name) {
                return Ok(self.forbidden);
            }
            proved = proved || (self.proves)(&member)?;
            identified = (self.identifies)(&member.name) || identified;
        }
        Ok(match (proved, identified) {
            (true, _) => Confidence::High,
            (false, true) => self.named,
            (false, false) => self.bare,
        })
    }
}

/// A member read from a local ZIP header in a file prefix.
pub struct LocalMember<'bytes> {
    name: Cow<'bytes, str>,
    compression: ZipCompression,
    encrypted: bool,
    payload: &'bytes [u8],
}

impl<'bytes> LocalMember<'bytes> {
    /// The member name decoded lossily as UTF-8.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Reads the start of an unencrypted stored or deflated member, capping
    /// deflate input and output at `max_bytes`.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of an inflate probe.
    pub fn probe(
        &self,
        ctx: &DecodeContext<'_>,
        max_bytes: usize,
    ) -> Result<Option<Cow<'bytes, [u8]>>, CodecError> {
        if self.encrypted {
            return Ok(None);
        }
        let stored = match self.compression {
            ZipCompression::Deflate => self.payload.get(..max_bytes).unwrap_or(self.payload),
            ZipCompression::Stored => self.payload,
            ZipCompression::Zstd | ZipCompression::Unsupported(_) => return Ok(None),
        };
        self.compression.start(ctx, stored, max_bytes)
    }
}

/// The member names read from local ZIP headers in `prefix`, without needing
/// the central directory footer.
pub fn local_member_names(prefix: &[u8]) -> impl Iterator<Item = Cow<'_, str>> {
    local_members(prefix).map(|member| member.name)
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
            encrypted: header.is_encrypted(),
            payload,
        })
    })
}

#[cfg(test)]
mod tests;
