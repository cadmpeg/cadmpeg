// SPDX-License-Identifier: Apache-2.0
//! A `Config-<N>-Body` stream holds configuration `N`'s bodies as one
//! imploded transmit in a part with no partition stream (spec §1, §3.3).

use crate::container;
use crate::loss::SldprtLossCode;
use crate::test_support::container::{compound_with_stream, imploded_literals, scan};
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

/// The member after the u32 LE count of its exploded bytes.
fn counted(transmit: &[u8]) -> Vec<u8> {
    let mut stream = u32::try_from(transmit.len())
        .unwrap()
        .to_le_bytes()
        .to_vec();
    stream.extend(imploded_literals(transmit));
    stream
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
    let partition = parasolid_with_body(
        ": TRANSMIT FILE (partition) created by modeller",
        "SCH_SW_33103_11000",
        &triangle_body(),
    );
    let baseline = decode(compound_with_stream("Config-0-Partition", &partition));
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
    stream[crate::layout::imploded_member_header::DICTIONARY_CODE] = 9;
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

#[test]
fn a_partition_stream_takes_precedence_over_a_configuration_body_stream() {
    let mut file = compound_with_stream(BODY, &counted(&transmit()));
    // The shared fixture's first stream becomes `Config-0-Partition`; the
    // shorter body stream name moves to its left in the sibling tree.
    let entry = 512 + 128;
    file[entry..entry + 64].fill(0);
    put_u32(&mut file[entry..], 68, 2);
    put_u32(&mut file[entry..], 72, 0xffff_ffff);
    let name = "Config-0-Partition".encode_utf16().collect::<Vec<_>>();
    for (index, unit) in name.iter().enumerate() {
        put_u16(&mut file[entry..], index * 2, *unit);
    }
    put_u16(
        &mut file[entry..],
        64,
        u16::try_from((name.len() + 1) * 2).unwrap(),
    );
    let scanned = scan(&file);
    let body = scanned
        .compound_streams
        .iter()
        .find(|stream| stream.path.as_str() == BODY)
        .expect("the body stream");
    assert!(body.decoded_payload.is_none());
    assert!(body.ps_streams.is_empty());
    assert!(container::select_active_parasolid_site(&scanned).is_none());
}
