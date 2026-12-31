// SPDX-License-Identifier: Apache-2.0
//! Framed entity revisions from the active carrier and its history archive.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::kernel::ActiveCarrier;
use cadmpeg_asm::history::{after_state_separator, read_delta_state, DELTA_STATE_MARKER};
use cadmpeg_asm::kernel_header::{KernelFamily, RefWidth};
use cadmpeg_asm::sab;
use cadmpeg_core::{decode::DecodeContext, CodecError};

const fn section_chain(family: KernelFamily) -> &'static [u8] {
    match family {
        KernelFamily::Asm => b"\x0e\x03End\x0e\x02of\x0e\x03ASM\x0e\x07History\x0d\x07Section",
        KernelFamily::Acis => b"\x0e\x03End\x0e\x02of\x0e\x04ACIS\x0e\x07History\x0d\x07Section",
    }
}

fn wrapped_snapshot(
    bytes: &[u8],
    start: usize,
    first: Option<&sab::Record>,
    wrapper: &[u8],
) -> bool {
    bytes
        .get(start..)
        .is_some_and(|tail| tail.starts_with(wrapper))
        && first.is_some_and(embedded_name)
}

fn embedded_name(record: &sab::Record) -> bool {
    let mut parts = Vec::new();
    for token in record.tokens.iter() {
        match token {
            sab::Token::SubIdent(part) => parts.push(part.as_str()),
            sab::Token::Ident(part) => {
                parts.push(part.as_str());
                return parts.join("-") == record.name;
            }
            _ => return false,
        }
    }
    false
}

fn snapshot_start(bytes: &[u8], mut start: usize, width: RefWidth) -> Result<usize, CodecError> {
    let state_marker = |start: usize| {
        start.checked_sub(1).filter(|&marker| {
            bytes
                .get(marker..)
                .is_some_and(|tail| tail.starts_with(DELTA_STATE_MARKER))
        })
    };
    let mut marker =
        state_marker(start).ok_or_else(|| CodecError::malformed("Inventor ASM delta name"))?;
    loop {
        let Some((header, boards_end)) = read_delta_state(bytes, marker, width, |_| {})
            .map_err(|_| CodecError::malformed("Inventor ASM delta state"))?
        else {
            // A delta_state marker with no byte after it is not a state (docs/formats/asm.md §3.2).
            if marker
                .checked_add(DELTA_STATE_MARKER.len())
                .is_none_or(|end| end >= bytes.len())
            {
                return Ok(bytes.len());
            }
            return Err(CodecError::malformed("Inventor ASM delta state"));
        };
        if header.version_flag != 1 || header.state_flag != 0 {
            return Err(CodecError::malformed("Inventor ASM delta form"));
        }
        if header.previous < -1
            || header.next < -1
            || header.node_index < 0
            || header.partner != -1
            || header.owner_ref != 0
        {
            return Err(CodecError::malformed("Inventor ASM delta links"));
        }
        start = after_state_separator(bytes, boards_end, width)
            .ok_or_else(|| CodecError::malformed("Inventor ASM delta end"))?;
        match state_marker(start) {
            Some(next) => marker = next,
            None => return Ok(start),
        }
    }
}

pub(super) fn records(
    ctx: &DecodeContext<'_>,
    carrier: &ActiveCarrier<'_>,
) -> Result<(Vec<sab::Record>, bool), CodecError> {
    let header = carrier.header.as_deref().map_err(CodecError::malformed)?;
    let bytes = carrier.bytes.window();
    let start = header
        .record_stream_start(bytes)
        .ok_or_else(|| CodecError::malformed("Inventor kernel record start"))?;
    branch_records(
        ctx,
        bytes,
        start,
        header.width,
        header.metadata.has_history_partition(),
    )
}

/// The solved records of a carrier window followed by its archive records.
/// The archive records continue the record indexes of the solved records.
/// The stored history preamble selects the branch: an `ACIS BinaryFile`
/// carrier can store the ASM preamble, and the archive then uses the ASM
/// section and end records. The flag states that the archive frames from the
/// history preamble of the branch to its end record, or that the carrier has
/// no history partition.
fn branch_records(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    start: usize,
    width: RefWidth,
    has_history: bool,
) -> Result<(Vec<sab::Record>, bool), CodecError> {
    let mut records = sab::frame_history(ctx, bytes, start, bytes.len(), width)
        .map_err(|error| error.into_codec_error(ctx, CodecError::malformed))?;
    let Some((preamble, family)) = records.last().and_then(|record| {
        KernelFamily::BOTH
            .into_iter()
            .find(|family| record.name == family.history_preamble())
            .map(|family| (record, family))
    }) else {
        let complete = !has_history
            && records
                .last()
                .is_some_and(|record| record.offset.checked_add(record.len) == Some(bytes.len()));
        return Ok((records, complete));
    };
    let preamble_end = preamble
        .offset
        .checked_add(preamble.len)
        .ok_or_else(|| CodecError::malformed("Inventor kernel archive preamble overflow"))?;
    let start = snapshot_start(bytes, preamble_end, width)?;
    records.pop();
    let base = records.len();
    let mut archive = sab::frame_history(ctx, bytes, start, bytes.len(), width)
        .map_err(|error| error.into_codec_error(ctx, CodecError::malformed))?;
    let starts_with_marker = archive.first().is_some_and(|record| {
        record.name == family.history_section_end()
            || (record.name == "edge"
                && matches!(record.tokens.first(), Some(sab::Token::Ident(name)) if name == "edge"))
    }) || wrapped_snapshot(
        bytes,
        start,
        archive.first(),
        section_chain(family),
    );
    let ends_with_marker = archive
        .last()
        .is_some_and(|record| record.name == family.end_record());
    if !starts_with_marker || !ends_with_marker {
        return Err(CodecError::malformed("Inventor kernel archive bounds"));
    }
    archive.pop();
    for record in &mut archive {
        record.index = record.index.checked_add(base).ok_or_else(|| {
            CodecError::malformed("Inventor kernel archive record index overflow")
        })?;
    }
    records.extend(archive);
    Ok((records, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_test_support::bytes::push_fields;

    fn empty_state() -> Vec<u8> {
        let mut bytes = b"\x0d\x0bdelta_state".to_vec();
        for value in [9_i32, 1, 0] {
            bytes.push(4);
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for reference in [-1_i32, -1, 0, -1, 0] {
            bytes.push(12);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(11);
        for _ in 0..2 {
            bytes.push(4);
            bytes.extend_from_slice(&0_i32.to_le_bytes());
        }
        bytes.push(17);
        bytes
    }

    fn window(preamble: KernelFamily, section: KernelFamily) -> Vec<u8> {
        let mut bytes = b"\x0d\x04body".to_vec();
        for reference in [-1_i32, 1] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);
        let name = preamble.name();
        bytes.extend_from_slice(b"\x0e\x05Begin\x0e\x02of\x0e");
        bytes.push(u8::try_from(name.len()).expect("name length"));
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(b"\x0e\x07History\x0d\x04Data");
        push_fields(&mut bytes, "04 i32:3 11");
        bytes.extend_from_slice(&empty_state());
        bytes.extend_from_slice(section_chain(section));
        bytes.extend_from_slice(b"\x0d\x04edge");
        for reference in [-1_i32, 5, -1, 6] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);
        let name = section.name();
        bytes.extend_from_slice(b"\x0e\x03End\x0e\x02of\x0e");
        bytes.push(u8::try_from(name.len()).expect("name length"));
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(b"\x0d\x04data");
        bytes
    }

    #[test]
    fn the_stored_preamble_selects_the_archive_branch() {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(
            &[],
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("context");
        for family in KernelFamily::BOTH {
            let bytes = window(family, family);
            let (records, complete) =
                branch_records(&ctx, &bytes, 0, RefWidth::Four, true).expect("archive");
            assert!(complete, "{family:?}");
            let named = records
                .iter()
                .map(|record| (record.index, record.name.as_str()))
                .collect::<Vec<_>>();
            assert_eq!(named, [(0, "body"), (1, "edge")]);
            assert_eq!(records[1].ref_at(1), Some(5));
        }
        for (preamble, section) in [
            (KernelFamily::Asm, KernelFamily::Acis),
            (KernelFamily::Acis, KernelFamily::Asm),
        ] {
            let bytes = window(preamble, section);
            assert!(branch_records(&ctx, &bytes, 0, RefWidth::Four, true).is_err());
        }
    }

    fn empty_chain() -> Vec<u8> {
        let mut bytes = vec![17];
        bytes.extend_from_slice(&empty_state());
        bytes
    }

    #[test]
    fn archive_starts_after_the_structured_tail_state() {
        let mut bytes = empty_chain();
        assert_eq!(
            snapshot_start(&bytes, 1, RefWidth::Four).expect("well-framed history fixture"),
            bytes.len()
        );
        bytes.extend_from_slice(&empty_state());
        assert_eq!(
            snapshot_start(&bytes, 1, RefWidth::Four).expect("chain of two states"),
            bytes.len()
        );
    }

    #[test]
    fn a_state_with_another_constant_starts_no_archive() {
        let constant = |field: usize| 1 + 13 + field * 5 + 1;
        for (field, value) in [(1, 2_i32), (2, 1), (5, -1), (6, 3), (7, 1)] {
            let mut bytes = empty_chain();
            let at = constant(field);
            bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
            assert!(
                snapshot_start(&bytes, 1, RefWidth::Four).is_err(),
                "field {field}"
            );
        }
    }

    #[test]
    fn snapshot_start_skips_trailing_bodyless_delta_state_marker() {
        let mut bytes = empty_chain();
        bytes.pop();
        bytes.extend_from_slice(DELTA_STATE_MARKER);
        assert_eq!(
            snapshot_start(&bytes, 1, RefWidth::Four).expect("trailing bodyless marker"),
            bytes.len()
        );
    }
}
