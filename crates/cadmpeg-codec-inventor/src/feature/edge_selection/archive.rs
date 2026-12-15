// SPDX-License-Identifier: Apache-2.0
//! Framed entity revisions from the active carrier and its history archive.

use crate::kernel::{ActiveCarrier, KernelFamily};
use cadmpeg_asm::{acis_header, asm_header, kernel_header::RefWidth, sab};
use cadmpeg_core::{
    decode::{DecodeContext, View},
    CodecError,
};

const DELTA_NAME: &[u8] = b"\x0d\x0bdelta_state";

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

fn tagged(view: &mut View<'_>, tag: u8, width: RefWidth) -> Result<i64, CodecError> {
    if view.req_u8()? != tag {
        return Err(CodecError::malformed("Inventor ASM history tag"));
    }
    Ok(match width {
        RefWidth::Four => i64::from(view.req_i32_le()?),
        RefWidth::Eight => view.req_i64_le()?,
    })
}

fn snapshot_start(mut view: View<'_>, width: RefWidth) -> Result<usize, CodecError> {
    loop {
        if view.req_take(DELTA_NAME.len())? != DELTA_NAME {
            return Err(CodecError::malformed("Inventor ASM delta name"));
        }
        tagged(&mut view, 4, width)?;
        if tagged(&mut view, 4, width)? != 1 || tagged(&mut view, 4, width)? != 0 {
            return Err(CodecError::malformed("Inventor ASM delta form"));
        }
        let previous = tagged(&mut view, 12, width)?;
        let next = tagged(&mut view, 12, width)?;
        let index = tagged(&mut view, 12, width)?;
        if previous < -1
            || next < -1
            || index < 0
            || tagged(&mut view, 12, width)? != -1
            || tagged(&mut view, 12, width)? != 0
            || view.req_u8()? != 11
        {
            return Err(CodecError::malformed("Inventor ASM delta links"));
        }
        while tagged(&mut view, 4, width)? != 0 {
            tagged(&mut view, 12, width)?;
            tagged(&mut view, 4, width)?;
            while tagged(&mut view, 4, width)? != 0 {
                let old = tagged(&mut view, 12, width)?;
                let new = tagged(&mut view, 12, width)?;
                if old < 0 && new < 0 {
                    return Err(CodecError::malformed("Inventor ASM empty change"));
                }
            }
        }
        if tagged(&mut view, 4, width)? != 0 || view.req_u8()? != 17 {
            return Err(CodecError::malformed("Inventor ASM delta end"));
        }
        if !view.unread().starts_with(DELTA_NAME) {
            return Ok(view.read_len());
        }
    }
}

pub(super) fn records(
    ctx: &DecodeContext<'_>,
    carrier: &ActiveCarrier<'_>,
) -> Result<(Vec<sab::Record>, bool), CodecError> {
    let header = carrier.header.as_deref().map_err(CodecError::malformed)?;
    let bytes = carrier.bytes.window();
    let start = match carrier.family {
        KernelFamily::Asm => asm_header::record_stream_start_with_header(bytes, header),
        KernelFamily::Acis => acis_header::record_stream_start_with_header(bytes, header),
    };
    let start = start.ok_or_else(|| CodecError::malformed("Inventor kernel record start"))?;
    branch_records(
        ctx,
        carrier.bytes,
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
    carrier: View<'_>,
    start: usize,
    width: RefWidth,
    has_history: bool,
) -> Result<(Vec<sab::Record>, bool), CodecError> {
    let bytes = carrier.window();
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
    let mut view = carrier;
    view.seek(view.start() + preamble.offset + preamble.len)
        .ok_or_else(|| CodecError::malformed("Inventor kernel history start"))?;
    let start = snapshot_start(view, width)?;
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
                branch_records(&ctx, View::over_retained(&bytes), 0, RefWidth::Four, true)
                    .expect("archive");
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
            assert!(
                branch_records(&ctx, View::over_retained(&bytes), 0, RefWidth::Four, true).is_err()
            );
        }
    }

    #[test]
    fn archive_starts_after_the_structured_tail_state() {
        let bytes = empty_state();
        assert_eq!(
            snapshot_start(View::over_retained(&bytes), RefWidth::Four)
                .expect("well-framed history fixture"),
            bytes.len()
        );
    }

    #[test]
    fn archive_positions_are_relative_to_the_carrier_window() {
        let state = empty_state();
        let mut bytes = vec![0; 5];
        bytes.extend_from_slice(&state);
        let mut root = View::over_retained(&bytes);
        root.req_take(5).expect("carrier prefix");
        let child = root.req_take_child(state.len()).expect("carrier window");
        assert_eq!(
            snapshot_start(child, RefWidth::Four).expect("well-framed history fixture"),
            state.len()
        );
    }

    #[test]
    fn truncated_and_unframed_history_cannot_supply_edge_names() {
        let bytes = empty_state();
        assert!(snapshot_start(
            View::over_retained(&bytes[..bytes.len() - 1]),
            RefWidth::Four
        )
        .is_err());
        assert!(snapshot_start(
            View::over_retained(b"INV_NMX_MATCHED_ATTRIB"),
            RefWidth::Four
        )
        .is_err());
    }
}
