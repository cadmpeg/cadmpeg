// SPDX-License-Identifier: Apache-2.0
//! Wrappers over internal parsers for the `cadmpeg-fuzz` targets.
//!
//! Each wrapper runs one internal parser over arbitrary bytes. The fuzz target
//! checks that no input panics. Resource-aware scanners can return a refusal.
#![doc(hidden)]

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// Exercise outer-container scanning.
pub fn container(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::service())?;
    drop(crate::container::scan(&ctx, root)?);
    Ok(())
}

/// Exercise embedded Parasolid stream extraction.
pub fn parasolid(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::service())?;
    drop(crate::parasolid::extract_streams_with_offsets(data, &ctx)?);
    Ok(())
}

/// Exercise the SLDPRT host of the shared XT driver over one inflated
/// Parasolid stream.
pub fn xt_stream(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::service())?;
    let Some(header) = crate::parasolid::stream_header(data)? else {
        return Ok(());
    };
    let section = cadmpeg_ir::stream_name!("parasolid");
    drop(crate::brep::xt_host::decode_bodies(
        &ctx,
        &[crate::brep::xt_host::BodyStream::new(
            data,
            &header,
            section.clone(),
        )],
        &section,
    )?);
    Ok(())
}

/// Exercise framed counted-`CString` reading.
///
/// Invariant: malformed input never panics; a failed read leaves the view at
/// the entry position, and an accepted read starts there.
pub fn framed_string(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, mut view) = DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::service())?;
    let start = view.position();
    match crate::framed_string::read_framed_string(&ctx, &mut view)? {
        Some(framed) => {
            assert_eq!(framed.offset, start);
            assert!(view.position() > start);
        }
        None => assert_eq!(view.position(), start),
    }
    Ok(())
}

/// Exercise the attribute facts of one stream.
pub fn entity(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let attributes = cadmpeg_parasolid::xt::attribute::attribute_facts(data)?;
    let records = cadmpeg_parasolid::xt::attribute::entity_51_records(data);
    drop(crate::brep::entity::metadata(data, &records, &attributes));
    Ok(())
}

/// Exercise `PMISemanticDataDB` `MessagePack` parse/patch/reparse.
///
/// Invariant: malformed input never panics; successful records keep patch
/// offsets consistent across an in-place value edit and reparse.
pub fn pmi(data: &[u8]) -> Result<(), cadmpeg_core::CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(data, &arena, &DecodePolicy::service())?;
    let mut losses = Vec::new();
    let records = crate::pmi::parse_payload(&ctx, data, &mut losses)?;
    for record in records {
        if record.item_count.get() != 1 {
            continue;
        }
        let Ok(start) = usize::try_from(record.value_offset) else {
            continue;
        };
        let Some(end) = start.checked_add(8) else {
            continue;
        };
        if data.get(start..end).is_none() {
            continue;
        }
        let mut patched = data.to_vec();
        let edited = f64::from_bits(record.value.get().to_bits() ^ 1);
        patched[start..end].copy_from_slice(&edited.to_be_bytes());
        let mut again_losses = Vec::new();
        let again = crate::pmi::parse_payload(&ctx, &patched, &mut again_losses)?;
        if let Some(parsed) = again.iter().find(|candidate| candidate.guid == record.guid) {
            assert_eq!(parsed.value.get().to_bits(), edited.to_bits());
            assert_eq!(parsed.value_offset, record.value_offset);
            assert_eq!(parsed.precision_offset, record.precision_offset);
            assert_eq!(parsed.basic_offset, record.basic_offset);
            assert_eq!(parsed.inspection_offset, record.inspection_offset);
            assert_eq!(parsed.reference_only_offset, record.reference_only_offset);
            assert_eq!(parsed.display_text_offset(), record.display_text_offset());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn parasolid_fuzz_wrapper_skips_frame_above_local_cap() {
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder
            .write_all(&crate::test_support::parasolid::parasolid_payload(
                "partition body",
                "SCH_SW_33103_11000",
            ))
            .expect("compressed frame fixture");
        let member = encoder.finish().expect("finish compressed frame fixture");
        let mut payload = vec![
            0x23, 0x1d, 0xd5, 0x71, 0xda, 0x81, 0x48, 0xa2, 0xa8, 0x58, 0x98, 0xb2, 0x1b, 0x89,
            0xef, 0x99,
        ];
        payload.extend_from_slice(&(512_u32 * 1024 * 1024 + 1).to_le_bytes());
        payload.extend_from_slice(
            &u32::try_from(member.len())
                .expect("small compressed fixture")
                .to_le_bytes(),
        );
        payload.extend_from_slice(&member);
        super::parasolid(&payload).expect("a frame above the local cap is skipped");
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&payload, &arena, &DecodePolicy::service())
            .expect("root");
        let streams = crate::parasolid::extract_streams_with_offsets(&payload, &ctx)
            .expect("a frame above the local cap is skipped");
        assert!(streams.streams.is_empty());
        assert!(!streams.probe_capped);
    }

    #[test]
    fn framed_string_fuzz_wrapper_accepts_and_rejects() {
        super::framed_string(&[0xff, 0xfe, 0xff, 1, b'k', 0]).expect("valid frame");
        super::framed_string(&[0xff, 0xfe, 0xff, 1, b'k', 0, 0x41]).expect("trailing bytes");
        super::framed_string(&[0xff, 0xfe]).expect("short marker");
        assert!(super::framed_string(&[0xff, 0xfe, 0xff, 9]).is_err());
    }
}
