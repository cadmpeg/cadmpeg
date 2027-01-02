// SPDX-License-Identifier: Apache-2.0
//! The framing of an archive: its ZIP records and the members that no other
//! record holds. With the records that hold members it gives back the source
//! file.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::RetainedSourceRecord;

use crate::native::ArchiveSpan;

pub(crate) const ARCHIVE_FRAMING_ID: &str = "fcstd:file:archive-framing#0";
const STREAM: &str = "archive-framing";

/// The bytes that other records hold, as the archive stores them, by member
/// name.
pub(crate) type StoredMembers<'a> = HashMap<&'a str, &'a [u8]>;

/// The framing of `archive`, whose spans are `ledger`, beside `members`.
///
/// # Errors
///
/// A session ceiling of `ctx` ran out.
pub(crate) fn record(
    ctx: &DecodeContext<'_>,
    ledger: &[ArchiveSpan],
    archive: &[u8],
    mut members: StoredMembers<'_>,
) -> Result<Option<(UnknownId, RetainedSourceRecord)>, CodecError> {
    let Some(parts) = ledger
        .iter()
        .filter(|span| take_member(span, &mut members).is_none())
        .map(|span| {
            let start = usize::try_from(span.span.start()).ok()?;
            let end = usize::try_from(span.span.end()).ok()?;
            archive.get(start..end)
        })
        .collect::<Option<Vec<_>>>()
        .filter(|parts| !parts.is_empty())
    else {
        return Ok(None);
    };
    let framing = ctx.concat_retained(&parts, "retain FCStd archive framing")?;
    let id = UnknownId::mint(ARCHIVE_FRAMING_ID).map_err(CodecError::malformed)?;
    Ok(Some((id, RetainedSourceRecord::whole(STREAM, framing))))
}

/// The archive whose [`record`] is `framing`, with `ledger` in file order, or
/// `None` where the spans are no partition of a file that `framing` and
/// `members` hold. The caller compares the digest of the archive with that of
/// the source file: the parts do not show that they fit.
///
/// # Errors
///
/// A session ceiling of `ctx` ran out.
pub(crate) fn join(
    ctx: &DecodeContext<'_>,
    ledger: &[ArchiveSpan],
    framing: &[u8],
    members: StoredMembers<'_>,
) -> Result<Option<Vec<u8>>, CodecError> {
    let Some((parts, len)) = partition(ledger, framing, members) else {
        return Ok(None);
    };
    ctx.charge_input(len, "FCStd source file")?;
    ctx.concat_retained(&parts, "join FCStd source file")
        .map(Some)
}

/// The bytes of each span and the length of the file. Each span starts where
/// the one before it ends, and takes its bytes from a member or from `framing`
/// once, so the file is no longer than the two together.
fn partition<'a>(
    ledger: &[ArchiveSpan],
    mut framing: &'a [u8],
    mut members: StoredMembers<'a>,
) -> Option<(Vec<&'a [u8]>, u64)> {
    let mut parts = Vec::new();
    let mut end = 0;
    for span in ledger {
        if span.span.start() != end {
            return None;
        }
        end = span.span.end();
        parts.push(if let Some(bytes) = take_member(span, &mut members) {
            bytes
        } else {
            let (bytes, rest) = framing.split_at_checked(usize::try_from(span_len(span)?).ok()?)?;
            framing = rest;
            bytes
        });
    }
    (framing.is_empty() && !parts.is_empty()).then_some((parts, end))
}

fn take_member<'a>(span: &ArchiveSpan, members: &mut StoredMembers<'a>) -> Option<&'a [u8]> {
    let cadmpeg_container::ZipSpanRole::CompressedPayload(name) = &span.role else {
        return None;
    };
    let len = u64_from_index(members.get(name.as_str())?.len());
    (Some(len) == span_len(span))
        .then(|| members.remove(name.as_str()))
        .flatten()
}

fn span_len(span: &ArchiveSpan) -> Option<u64> {
    span.span.end().checked_sub(span.span.start())
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::test_support::desktop_decode_context;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
    use cadmpeg_core::CodecError;

    use super::{join, StoredMembers};
    use crate::native::{ArchiveSpan, ByteSpan};

    const FRAMING: &[u8] = b"headtail";

    fn span(start: u64, end: u64, member: Option<&str>) -> ArchiveSpan {
        ArchiveSpan {
            id: format!("fcstd:native:archive-span#{start}"),
            span: ByteSpan::try_new(start, end).expect("a nonempty span"),
            role: member.map_or(
                cadmpeg_container::ZipSpanRole::Padding { entry: None },
                |name| cadmpeg_container::ZipSpanRole::CompressedPayload(name.to_owned()),
            ),
        }
    }

    fn members() -> StoredMembers<'static> {
        StoredMembers::from([("a", b"first".as_slice()), ("b", b"second")])
    }

    fn joined(ledger: &[ArchiveSpan]) -> Option<Vec<u8>> {
        join(&desktop_decode_context(), ledger, FRAMING, members()).expect("within the ceilings")
    }

    fn ledger() -> Vec<ArchiveSpan> {
        vec![
            span(0, 4, None),
            span(4, 9, Some("a")),
            span(9, 15, Some("b")),
            span(15, 19, None),
        ]
    }

    #[test]
    fn spans_that_are_no_partition_of_the_held_bytes_join_no_file() {
        assert_eq!(
            joined(&ledger()).as_deref(),
            Some(&b"headfirstsecondtail"[..])
        );

        let member_again_after_the_file = [ledger(), vec![span(19, 24, Some("a"))]].concat();
        let mut member_again_in_place = ledger();
        member_again_in_place.insert(2, span(4, 9, Some("a")));
        let mut gap = ledger();
        gap[3] = span(16, 20, None);
        let mut late_start = ledger();
        late_start.remove(0);
        let framing_left = ledger()[..3].to_vec();
        let framing_short = [ledger(), vec![span(19, 20, None)]].concat();
        for (label, ledger) in [
            ("a member again after the file", member_again_after_the_file),
            ("a member again in its place", member_again_in_place),
            ("a gap", gap),
            ("a late start", late_start),
            ("framing left over", framing_left),
            ("framing too short", framing_short),
            ("no span", Vec::new()),
        ] {
            assert_eq!(joined(&ledger), None, "{label}");
        }
    }

    #[test]
    fn a_join_past_a_ceiling_is_a_resource_limit() {
        let limited = |input, retained| {
            let mut policy = DecodePolicy::desktop();
            policy.limits.max_input_bytes = input;
            policy.limits.max_retained_bytes = retained;
            let arena = DecodeArena::new();
            let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
            join(&ctx, &ledger(), FRAMING, members())
        };
        assert!(matches!(limited(19, 19), Ok(Some(_))));
        assert!(matches!(limited(18, 19), Err(CodecError::ResourceLimit(_))));
        assert!(matches!(limited(19, 18), Err(CodecError::ResourceLimit(_))));
    }
}
