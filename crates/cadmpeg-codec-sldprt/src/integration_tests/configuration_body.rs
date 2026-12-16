// SPDX-License-Identifier: Apache-2.0
//! In a part with no partition stream, the decoder reads a `Config-<N>-Body`
//! stream as one imploded transmit in the role of configuration `N`'s
//! partition (spec §1, §3.3).

use crate::container;
use crate::loss::SldprtLossCode;
use crate::test_support::container::{
    cfb_sector_mut, compound_with_stream, imploded_literals, scan, CFB_SECTOR,
};
use crate::test_support::parasolid::{parasolid_with_body, triangle_body};
use crate::SldprtCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::unknown::part::record_unreadable_kind;
use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::EditableDecodeResult;
use std::io::Cursor;

const BODY: &str = "Config-0-Body";

/// A plain transmit: its description names neither partition nor deltas.
fn transmit() -> Vec<u8> {
    parasolid_with_body(
        ": TRANSMIT FILE created by modeller",
        "SCH_SW_33103_11000",
        &triangle_body(),
    )
}

/// A partition transmit: its description names partition.
fn partition() -> Vec<u8> {
    parasolid_with_body(
        ": TRANSMIT FILE (partition) created by modeller",
        "SCH_SW_33103_11000",
        &triangle_body(),
    )
}

/// The member after the u32 LE `count`.
fn counted_as(transmit: &[u8], count: u32) -> Vec<u8> {
    let mut stream = count.to_le_bytes().to_vec();
    stream.extend(imploded_literals(transmit));
    stream
}

/// The member after the u32 LE count of its exploded bytes.
fn counted(transmit: &[u8]) -> Vec<u8> {
    counted_as(transmit, u32::try_from(transmit.len()).unwrap())
}

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("the document decodes"),
    )
}

fn has_loss(decoded: &EditableDecodeResult, code: SldprtLossCode) -> bool {
    decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

#[test]
fn both_stream_forms_explode_to_the_active_site() {
    for stream in [imploded_literals(&transmit()), counted(&transmit())] {
        let file = compound_with_stream(BODY, &stream);
        let scanned = scan(&file);
        let body = scanned
            .compound_streams
            .iter()
            .find(|stream| stream.path.as_str() == BODY)
            .expect("the body stream");
        assert_eq!(body.decoded_payload.as_deref(), Some(transmit().as_slice()));
        let site = container::select_active_parasolid_site(&scanned).expect("the active site");
        assert_eq!(site.name(), BODY);
        assert!(container::has_parasolid_body_stream(&scanned));
    }
}

#[test]
fn a_configuration_body_stream_decodes_as_the_partition() {
    let baseline = decode(compound_with_stream("Config-0-Partition", &partition()));
    assert!(!baseline.ir().geometry.faces.is_empty());

    let decoded = decode(compound_with_stream(BODY, &counted(&transmit())));
    assert_eq!(
        decoded.ir().geometry.faces.len(),
        baseline.ir().geometry.faces.len()
    );
    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        baseline.ir().geometry.bodies.len()
    );
    assert!(!has_loss(
        &decoded,
        SldprtLossCode::ContainerNoParasolidStream
    ));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == record_unreadable_kind()));
}

#[test]
fn a_member_that_does_not_explode_costs_its_stream() {
    let mut stream = imploded_literals(&transmit());
    stream[1] = 9;
    let decoded = decode(compound_with_stream(BODY, &stream));
    assert!(decoded.ir().geometry.faces.is_empty());
    let [loss] = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == record_unreadable_kind())
        .collect::<Vec<_>>()[..]
    else {
        panic!("one loss names the stream");
    };
    assert!(loss
        .message
        .contains(&format!("part compound-stream \"{BODY}\"")));
    assert!(loss.message.contains("dictionary code 9"));
    assert!(!has_loss(
        &decoded,
        SldprtLossCode::ContainerNoParasolidStream
    ));
}

/// A count other than the exploded length keeps the exploded transmit when
/// no member starts at +0, and costs the loss that names the count.
#[test]
fn a_count_other_than_the_exploded_length_is_charged() {
    let decoded = decode(compound_with_stream(BODY, &counted_as(&transmit(), 7)));
    assert!(!decoded.ir().geometry.faces.is_empty());
    let [loss] = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::ContainerBodyCountMismatch.kind())
        .collect::<Vec<_>>()[..]
    else {
        panic!("one loss names the count");
    };
    assert_eq!(
        loss.message,
        format!(
            "{BODY}: the u32 count before the implode member is 7; the member explodes to {} \
             bytes.",
            transmit().len()
        )
    );
}

/// A count whose low bytes form an implode header still keeps the member
/// after the count when that member explodes, and costs the count loss.
#[test]
fn a_count_that_reads_as_an_implode_header_keeps_the_counted_member() {
    let decoded = decode(compound_with_stream(BODY, &counted_as(&transmit(), 1024)));
    assert!(!decoded.ir().geometry.faces.is_empty());
    let losses: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::ContainerBodyCountMismatch.kind())
        .collect();
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("is 1024;"));
}

/// With a partition stream, a `Config-<N>-Body` stream is an ordinary stream:
/// its plain transmit is no site, and the partition is the active site.
#[test]
fn a_partition_stream_takes_precedence_over_a_configuration_body_stream() {
    let mut file = compound_with_stream(BODY, &transmit());
    // The shared fixture's first stream, in sectors 1 to 8, becomes
    // `Config-0-Partition`; the shorter body stream name moves to its left in
    // the sibling tree.
    let partition = partition();
    let mut data = [0; 8 * CFB_SECTOR];
    data[..partition.len()].copy_from_slice(&partition);
    for (sector, bytes) in (1..=8).zip(data.chunks_exact(CFB_SECTOR)) {
        cfb_sector_mut(&mut file, sector).copy_from_slice(bytes);
    }
    let entry = &mut cfb_sector_mut(&mut file, 0)[128..256];
    entry[..64].fill(0);
    put_u32(entry, 68, 2);
    put_u32(entry, 72, 0xffff_ffff);
    let name = "Config-0-Partition".encode_utf16().collect::<Vec<_>>();
    for (index, unit) in name.iter().enumerate() {
        put_u16(entry, index * 2, *unit);
    }
    put_u16(entry, 64, u16::try_from((name.len() + 1) * 2).unwrap());
    let scanned = scan(&file);
    assert!(!scanned.is_configuration_body(BODY));
    let body = scanned
        .compound_streams
        .iter()
        .find(|stream| stream.path.as_str() == BODY)
        .expect("the body stream");
    assert!(body.decoded_payload.is_none());
    assert_eq!(body.ps_streams.len(), 1);
    let site = container::select_active_parasolid_site(&scanned).expect("the active site");
    assert_eq!(site.name(), "Config-0-Partition");

    let baseline = decode(compound_with_stream("Config-0-Partition", &partition));
    let decoded = decode(file);
    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        baseline.ir().geometry.bodies.len()
    );
}
