// SPDX-License-Identifier: Apache-2.0
//! Entity anchor loss contracts at the decode boundary.

use cadmpeg_ir::report::loss::LossNote;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_source, AP214_SHEET};
use crate::test_support::p21_exchange;

fn sheet(anchors: &str) -> String {
    AP214_SHEET.replace("'2;1'", "'4;2'").replace(
        "ENDSEC;\nDATA;",
        &format!("ENDSEC;\nANCHOR;{anchors}ENDSEC;\nDATA;"),
    )
}

fn anchor_losses(losses: &[LossNote]) -> Vec<&LossNote> {
    losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::AnchorNameNotTransferred.kind())
        .collect()
}

#[test]
fn a_face_anchor_charges_one_name_without_changing_geometry() {
    let source = sheet("<4f0f2f0e-8a8a-5d1e-9f61-3b8f3c0a0001>=#29;");
    let baseline = decode_source(sheet(""));
    let decoded = decode_source(&source);
    assert_eq!(decoded.ir().geometry, baseline.ir().geometry);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    let losses = anchor_losses(&decoded.report().losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].count, Some(1));
    let provenance = losses[0].provenance.as_ref().expect("target record");
    assert_eq!(provenance.tag.as_deref(), Some("ADVANCED_FACE"));
    assert_eq!(
        provenance.offset,
        u64::try_from(source.find("#29=ADVANCED_FACE").unwrap()).unwrap()
    );
}

#[test]
fn aliases_on_one_entity_count_separately_and_group_by_target_kind() {
    let decoded = decode_source(sheet(
        "<first>=#29;<second>=#29;<local-alias>=<#first>;<edge>=#19;<other-edge>=#20;",
    ));
    let losses = anchor_losses(&decoded.report().losses);
    assert_eq!(losses.len(), 2);
    let counts = losses
        .iter()
        .map(|loss| {
            (
                loss.provenance.as_ref().unwrap().tag.as_deref().unwrap(),
                loss.count.unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(counts, [("ADVANCED_FACE", 3), ("EDGE_CURVE", 2)]);
}

#[test]
fn literal_and_resource_forwarding_anchors_have_no_entity_name_loss() {
    let source = p21_exchange(
        "4;3",
        "ANCHOR;<length>=3.;<label>='part';<external>=#100;<forward>=<part.step#root>;\
         ENDSEC;REFERENCE;#100=<part.step#root>;ENDSEC;DATA;\
         #1=CARTESIAN_POINT('',(0.,0.,0.));ENDSEC;",
    );
    let decoded = decode_source(source);
    assert!(anchor_losses(&decoded.report().losses).is_empty());
}

#[test]
fn an_opaque_complex_target_charges_its_anchor_once() {
    let source = p21_exchange(
        "4;2",
        "ANCHOR;<opaque>=#1;ENDSEC;DATA;#1=(OPAQUE_A() OPAQUE_B());ENDSEC;",
    );
    let decoded = decode_source(source);
    let losses = anchor_losses(&decoded.report().losses);
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].count, Some(1));
    assert_eq!(
        losses[0].provenance.as_ref().unwrap().tag.as_deref(),
        Some("OPAQUE_A+OPAQUE_B")
    );
    let opaque = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::OpaqueRecordPreserved.kind())
        .collect::<Vec<_>>();
    assert_eq!(opaque.len(), 1);
    assert_eq!(opaque[0].count, Some(1));
}

#[test]
fn uuid_and_id_attributes_keep_their_opaque_record_losses() {
    let source = p21_exchange(
        "4;2",
        "DATA;#1=UUID_ATTRIBUTE();#2=V4_UUID_ATTRIBUTE();\
         #3=V5_UUID_ATTRIBUTE();#4=ID_ATTRIBUTE();ENDSEC;",
    );
    let decoded = decode_source(source);
    assert!(anchor_losses(&decoded.report().losses).is_empty());
    let mut tags = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == StepLossCode::OpaqueRecordPreserved.kind())
        .map(|loss| {
            assert_eq!(loss.count, Some(1));
            loss.provenance.as_ref().unwrap().tag.as_deref().unwrap()
        })
        .collect::<Vec<_>>();
    tags.sort_unstable();
    assert_eq!(
        tags,
        [
            "ID_ATTRIBUTE",
            "UUID_ATTRIBUTE",
            "V4_UUID_ATTRIBUTE",
            "V5_UUID_ATTRIBUTE"
        ]
    );
}
