// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts for BODY nodes whose first use declares the 34-,
//! 35-, or 36-field list.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};

use crate::loss::NxLossCode;
use crate::test_support::test_prt::prt_with_partition;
use crate::test_support::test_streams::primary_terminated_declared_body_stream;
use crate::NxCodec;

fn decode(bytes: &[u8]) -> DecodeResult {
    NxCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn unprojected(result: &DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == NxLossCode::TopologyBodyFieldsUnprojected.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

fn refuses_a_body(result: &DecodeResult) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("Primary Body node"))
}

#[test]
fn a_declared_body_keeps_its_solid_and_states_each_unprojected_field() {
    for form in [34, 35, 36] {
        for (set, expected) in [
            (&[][..], &[][..]),
            (
                &[("child", 12)][..],
                &["parasolid#0 BODY 2 stores child with no projected role; the values are not transferred."][..],
            ),
            (
                &[("lattice", 7), ("lowest_node_id", 5)][..],
                &["parasolid#0 BODY 2 stores lattice, lowest_node_id with no projected role; the values are not transferred."][..],
            ),
        ] {
            if form == 34 && set.iter().any(|(name, _)| *name == "lattice") {
                continue;
            }
            let stream = primary_terminated_declared_body_stream(form, set);
            let result = decode(&prt_with_partition(&stream));
            assert!(!refuses_a_body(&result), "{form} {set:?}");
            assert_eq!(result.ir().geometry.bodies.len(), 1, "{form} {set:?}");
            assert!(!result.ir().geometry.faces.is_empty(), "{form} {set:?}");
            assert_eq!(unprojected(&result), expected, "{form} {set:?}");
        }
    }
}

#[test]
fn ctc_03_reads_every_body_node() {
    let bytes = include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");
    let result = decode(bytes);
    assert!(!refuses_a_body(&result));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
}
