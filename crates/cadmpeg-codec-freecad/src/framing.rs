// SPDX-License-Identifier: Apache-2.0
//! The framing of an archive: its ZIP records and the members that no entry
//! record holds. With the entry records it gives back the source file.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::RetainedSourceRecord;

use crate::native::{ArchiveSpan, ArchiveSpanRole};

pub(crate) const ARCHIVE_FRAMING_ID: &str = "fcstd:file:archive-framing#0";

/// The bytes that the entry records hold, as the archive stores them, by
/// member name.
pub(crate) type StoredMembers<'a> = HashMap<&'a str, &'a [u8]>;

/// The framing of `archive`, whose spans are `ledger`, beside `members`.
pub(crate) fn record(
    ledger: &[ArchiveSpan],
    archive: &[u8],
    members: &StoredMembers<'_>,
) -> Option<(UnknownId, RetainedSourceRecord)> {
    let mut framing = Vec::new();
    for span in ledger {
        if member_bytes(span, members).is_none() {
            let start = usize::try_from(span.span.start()).ok()?;
            let end = usize::try_from(span.span.end()).ok()?;
            framing.extend_from_slice(archive.get(start..end)?);
        }
    }
    let id = UnknownId::try_from(ARCHIVE_FRAMING_ID.to_owned()).ok()?;
    Some((id, RetainedSourceRecord::whole("fcstd", framing)))
}

/// The archive whose [`record`] is `framing`, with `ledger` in file order. The
/// caller compares its digest
/// with that of the source file: the parts do not show that they fit.
pub(crate) fn join(
    ledger: &[ArchiveSpan],
    mut framing: &[u8],
    members: &StoredMembers<'_>,
) -> Option<Vec<u8>> {
    let mut archive = Vec::new();
    for span in ledger {
        let bytes = if let Some(bytes) = member_bytes(span, members) {
            bytes
        } else {
            let len = usize::try_from(span_len(span)?).ok()?;
            let (bytes, rest) = framing.split_at_checked(len)?;
            framing = rest;
            bytes
        };
        archive.extend_from_slice(bytes);
    }
    framing.is_empty().then_some(archive)
}

fn member_bytes<'a>(span: &ArchiveSpan, members: &StoredMembers<'a>) -> Option<&'a [u8]> {
    let ArchiveSpanRole::CompressedPayload(name) = &span.role else {
        return None;
    };
    let bytes = *members.get(name.as_str())?;
    (Some(u64_from_index(bytes.len())) == span_len(span)).then_some(bytes)
}

fn span_len(span: &ArchiveSpan) -> Option<u64> {
    span.span.end().checked_sub(span.span.start())
}
