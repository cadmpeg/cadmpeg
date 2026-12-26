// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts for BODY nodes whose first use declares the 33-,
//! 34-, 35-, or 36-field list.

use crate::test_support::decode_prt;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::unknown::part::record_undecoded_kind;

use super::current_bodies::ctc_03_without_body_records;
use crate::loss::NxLossCode;
use crate::test_support::test_prt::prt_with_partition;
use crate::test_support::test_streams::primary_terminated_declared_body_stream;

fn decode(bytes: &[u8]) -> DecodeResult {
    decode_prt(bytes.to_vec())
}

fn unprojected(result: &DecodeResult) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(
        &result.report().losses,
        &NxLossCode::TopologyBodyFieldsUnprojected.kind(),
    )
}

fn refused_bodies(result: &DecodeResult) -> Vec<&str> {
    let code = NxLossCode::PrimaryNodeUnresolved.kind().to_string();
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == record_undecoded_kind())
        .filter(|loss| loss.message.contains(&code) && loss.message.contains("Primary Body node"))
        .filter_map(|loss| loss.message.split('"').nth(1))
        .collect()
}

#[test]
fn a_declared_body_keeps_its_solid_and_states_each_unprojected_field() {
    for form in [33, 34, 35, 36] {
        for (set, expected) in [
            (&[][..], &[][..]),
            (
                &[("child", 12)][..],
                &["parasolid#0 BODY 2 stores child with no projected role; the values are not transferred"][..],
            ),
            (
                &[("lattice", 7), ("lowest_node_id", 5)][..],
                &["parasolid#0 BODY 2 stores lattice, lowest_node_id with no projected role; the values are not transferred"][..],
            ),
        ] {
            if form <= 34 && set.iter().any(|(name, _)| *name == "lattice") {
                continue;
            }
            let stream = primary_terminated_declared_body_stream(form, set);
            let result = decode(&prt_with_partition(&stream));
            assert!(refused_bodies(&result).is_empty(), "{form} {set:?}");
            assert_eq!(result.ir().geometry.bodies.len(), 1, "{form} {set:?}");
            assert!(!result.ir().geometry.faces.is_empty(), "{form} {set:?}");
            assert_eq!(unprojected(&result), expected, "{form} {set:?}");
        }
    }
}

#[test]
fn ctc_03_reads_its_partition_body() {
    let bytes = include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");
    let result = decode(bytes);
    let refused = refused_bodies(&result);
    assert!(!refused.iter().any(|stream| stream.ends_with(":partition")));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
}

#[test]
fn ctc_03_reads_its_child_bodies_as_the_parts_of_their_regions() {
    // The body records state that the part does not export these bodies, so
    // the reader projects them only when the records state nothing.
    let result = decode(&ctc_03_without_body_records());
    assert!(refused_bodies(&result).is_empty());
    let assumed: Vec<&str> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == NxLossCode::TopologyBodyChildPartsAssumed.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(
        assumed,
        vec![
            "parasolid#2 BODY 2 lists child BODY 12, 447, 446; each reads as the part of BODY 2 \
             in each REGION that names it as owner, and no child body is projected"
        ]
    );
    let body_2: Vec<&str> = unprojected(&result)
        .into_iter()
        .filter(|message| message.starts_with("parasolid#2 BODY 2 "))
        .collect();
    assert!(body_2.is_empty(), "{body_2:?}");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
}
