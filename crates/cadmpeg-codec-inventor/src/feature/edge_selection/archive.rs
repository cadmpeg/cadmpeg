// SPDX-License-Identifier: Apache-2.0
//! Framed entity revisions from the active carrier and its history archive.

use crate::kernel::ActiveCarrier;
use cadmpeg_asm::history::{after_state_separator, read_delta_state, DELTA_STATE_MARKER};
use cadmpeg_asm::{kernel_header::RefWidth, sab};
use cadmpeg_core::{decode::DecodeContext, CodecError};

/// The record names that bound the construction-history archive of one
/// kernel branch.
struct Branch {
    /// The history preamble record that ends the solved records.
    preamble: &'static str,
    /// The name of the history-section wrapper record.
    section: &'static str,
    /// The stored name chain of the history-section wrapper, which wraps the
    /// first retained snapshot record.
    wrapper: &'static [u8],
    /// The record that ends the archive.
    end: &'static str,
}

const ASM: Branch = Branch {
    preamble: "Begin-of-ASM-History-Data",
    section: "End-of-ASM-History-Section",
    wrapper: b"\x0e\x03End\x0e\x02of\x0e\x03ASM\x0e\x07History\x0d\x07Section",
    end: "End-of-ASM-data",
};

const ACIS: Branch = Branch {
    preamble: "Begin-of-ACIS-History-Data",
    section: "End-of-ACIS-History-Section",
    wrapper: b"\x0e\x03End\x0e\x02of\x0e\x04ACIS\x0e\x07History\x0d\x07Section",
    end: "End-of-ACIS-data",
};

/// Whether the archive begins with a snapshot record wrapped by the
/// history-section name chain of its branch: the stored bytes carry the chain
/// and the first record carries the embedded name chain that follows it. The
/// embedded record can be any entity, including an attribute.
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

/// Whether the leading identifier tokens of a record spell its name: zero or
/// more subtype identifiers and one terminal identifier, joined by `-`.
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

/// The offset after the `delta_state` records that start at `start`, where the
/// record before them ends. The records of a chain have the constant values
/// that the format states.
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
        let (header, boards_end) = read_delta_state(bytes, marker, width, |_| {})
            .ok()
            .flatten()
            .ok_or_else(|| CodecError::malformed("Inventor ASM delta state"))?;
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
    let mut records = sab::frame_history(ctx, bytes, start, bytes.len(), width, None)
        .map_err(|error| error.into_codec_error(ctx, CodecError::malformed))?;
    let Some((preamble, branch)) = records.last().and_then(|record| {
        [&ASM, &ACIS]
            .into_iter()
            .find(|branch| record.name == branch.preamble)
            .map(|branch| (record, branch))
    }) else {
        let complete = !has_history
            && records
                .last()
                .is_some_and(|record| record.offset.checked_add(record.len) == Some(bytes.len()));
        return Ok((records, complete));
    };
    let start = snapshot_start(bytes, preamble.offset + preamble.len, width)?;
    records.pop();
    let base = records.len();
    let mut archive = sab::frame_history(ctx, bytes, start, bytes.len(), width, None)
        .map_err(|error| error.into_codec_error(ctx, CodecError::malformed))?;
    let starts_with_marker = archive.first().is_some_and(|record| {
        record.name == branch.section
            || (record.name == "edge"
                && matches!(record.tokens.first(), Some(sab::Token::Ident(name)) if name == "edge"))
    }) || wrapped_snapshot(bytes, start, archive.first(), branch.wrapper);
    let ends_with_marker = archive
        .last()
        .is_some_and(|record| record.name == branch.end);
    if !starts_with_marker || !ends_with_marker {
        return Err(CodecError::malformed("Inventor kernel archive bounds"));
    }
    archive.pop();
    for record in &mut archive {
        record.index += base;
    }
    records.extend(archive);
    Ok((records, true))
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn snapshot_record(head: &str) -> sab::Record {
        sab::Record {
            index: 0,
            name: head.into(),
            tokens: vec![sab::Token::Ident(head.into()), sab::Token::Ref(-1)].into(),
            offset: 0,
            len: 0,
        }
    }

    #[test]
    fn a_wrapped_body_edge_or_face_snapshot_starts_the_archive() {
        let mut bytes = ASM.wrapper.to_vec();
        bytes.extend_from_slice(b"\x0d\x04face");
        for head in ["body", "edge", "face"] {
            assert!(wrapped_snapshot(
                &bytes,
                0,
                Some(&snapshot_record(head)),
                ASM.wrapper
            ));
        }
        assert!(!wrapped_snapshot(&bytes, 0, None, ASM.wrapper));
        // The stored bytes carry the wrapper name chain.
        let mut bare = vec![0x0d, 4];
        bare.extend_from_slice(b"face");
        assert!(!wrapped_snapshot(
            &bare,
            0,
            Some(&snapshot_record("face")),
            ASM.wrapper
        ));
        assert!(!wrapped_snapshot(
            &bytes,
            bytes.len() + 1,
            Some(&snapshot_record("face")),
            ASM.wrapper
        ));
    }

    #[test]
    fn an_acis_wrapper_chain_starts_only_an_acis_archive() {
        let mut bytes = ACIS.wrapper.to_vec();
        bytes.extend_from_slice(b"\x0d\x04edge");
        assert!(wrapped_snapshot(
            &bytes,
            0,
            Some(&snapshot_record("edge")),
            ACIS.wrapper
        ));
        assert!(!wrapped_snapshot(
            &bytes,
            0,
            Some(&snapshot_record("edge")),
            ASM.wrapper
        ));
        assert_eq!(ACIS.preamble, "Begin-of-ACIS-History-Data");
        assert_eq!(ACIS.section, "End-of-ACIS-History-Section");
        assert_eq!(ACIS.end, "End-of-ACIS-data");
    }

    #[test]
    fn a_wrapped_attribute_or_other_entity_snapshot_starts_the_archive() {
        let bytes = ASM.wrapper.to_vec();
        for head in ["coedge", "vertex"] {
            assert!(wrapped_snapshot(
                &bytes,
                0,
                Some(&snapshot_record(head)),
                ASM.wrapper
            ));
        }
        let attribute = sab::Record {
            index: 0,
            name: "ATTRIB_CUSTOM-attrib".into(),
            tokens: vec![
                sab::Token::SubIdent("ATTRIB_CUSTOM".into()),
                sab::Token::Ident("attrib".into()),
                sab::Token::Ref(-1),
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        assert!(wrapped_snapshot(&bytes, 0, Some(&attribute), ASM.wrapper));
        // The leading identifiers spell the record name.
        let mismatched = sab::Record {
            name: "ATTRIB_CUSTOM-attrib".into(),
            tokens: vec![sab::Token::Ident("attrib".into()), sab::Token::Ref(-1)].into(),
            ..attribute.clone()
        };
        assert!(!wrapped_snapshot(&bytes, 0, Some(&mismatched), ASM.wrapper));
        let unnamed = sab::Record {
            tokens: vec![sab::Token::Ref(-1)].into(),
            ..attribute
        };
        assert!(!wrapped_snapshot(&bytes, 0, Some(&unnamed), ASM.wrapper));
    }

    /// A synthetic record window: one solved record, the history preamble of
    /// `preamble`, an empty state, an edge snapshot wrapped by the section
    /// chain of `section`, and the end record of `section`.
    fn window(preamble: &Branch, section: &Branch) -> Vec<u8> {
        let kernel = |branch: &Branch| {
            if branch.end == ACIS.end {
                "ACIS"
            } else {
                "ASM"
            }
        };
        let mut bytes = b"\x0d\x04body".to_vec();
        for reference in [-1_i32, 1] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);
        let name = kernel(preamble);
        bytes.extend_from_slice(b"\x0e\x05Begin\x0e\x02of\x0e");
        bytes.push(u8::try_from(name.len()).expect("name length"));
        bytes.extend_from_slice(name.as_bytes());
        bytes.extend_from_slice(b"\x0e\x07History\x0d\x04Data");
        bytes.push(0x04);
        bytes.extend_from_slice(&3_i32.to_le_bytes());
        bytes.push(0x11);
        bytes.extend_from_slice(&empty_state());
        bytes.extend_from_slice(section.wrapper);
        bytes.extend_from_slice(b"\x0d\x04edge");
        for reference in [-1_i32, 5, -1, 6] {
            bytes.push(0x0c);
            bytes.extend_from_slice(&reference.to_le_bytes());
        }
        bytes.push(0x11);
        let name = kernel(section);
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
        for branch in [&ACIS, &ASM] {
            let bytes = window(branch, branch);
            let (records, complete) =
                branch_records(&ctx, &bytes, 0, RefWidth::Four, true).expect("archive");
            assert!(complete, "{}", branch.preamble);
            let named = records
                .iter()
                .map(|record| (record.index, record.name.as_str()))
                .collect::<Vec<_>>();
            assert_eq!(named, [(0, "body"), (1, "edge")]);
            assert_eq!(records[1].ref_at(1), Some(5));
        }
        // The section and end records belong to the branch of the preamble.
        for (preamble, section) in [(&ASM, &ACIS), (&ACIS, &ASM)] {
            let bytes = window(preamble, section);
            assert!(branch_records(&ctx, &bytes, 0, RefWidth::Four, true).is_err());
        }
    }

    /// The terminator of the record before the chain, and one empty state.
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

    /// The archive names edges only for a chain with the constant values of
    /// the format.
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
    fn truncated_and_unframed_history_cannot_supply_edge_names() {
        let bytes = empty_chain();
        assert!(snapshot_start(&bytes[..bytes.len() - 1], 1, RefWidth::Four).is_err());
        assert!(snapshot_start(b"INV_NMX_MATCHED_ATTRIB", 1, RefWidth::Four).is_err());
    }
}
