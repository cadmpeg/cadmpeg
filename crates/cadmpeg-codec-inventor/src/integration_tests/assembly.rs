// SPDX-License-Identifier: Apache-2.0
//! The assembly's own design records, from the envelope to the checked model.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::Severity;

use crate::design::ASSEMBLY_ROOT_TYPE;
use crate::feature::WORK_PLANE_TYPE;
use crate::label::FEATURE_LABEL_TYPE;
use crate::loss::InventorLossCode;
use crate::sketch::spatial::{WORK_AXIS_TYPE, WORK_POINT_TYPE};
use crate::test_support::base_envelope::{kind, label};
use crate::test_support::reference_list::push_reference_list;
use crate::test_support::test_fixtures::{
    acis_sphere_kernel_stream, assembly_with_design_views, content,
    primary_envelope_fixture_with_amdc_design_version, push_u16, push_u32, push_utf16, with_ufrx,
};
use crate::InventorCodec;

fn push_triples(bytes: &mut Vec<u8>, triples: &[[f64; 3]]) {
    for value in triples.iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
}

fn work_geometry(ordinal: u32) -> Vec<u8> {
    let mut bytes = content(ordinal);
    for _ in 0..3 {
        push_u32(&mut bytes, 0);
    }
    bytes
}

#[test]
fn an_assembly_datum_names_a_retained_work_geometry_record() {
    let mut plane = work_geometry(2);
    push_u32(&mut plane, 0);
    push_triples(
        &mut plane,
        &[[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
    );
    let mut axis = work_geometry(3);
    push_reference_list(&mut axis, &[]);
    push_triples(&mut axis, &[[0.0; 3], [0.0, 0.0, 2.0]]);
    axis.push(0);
    let mut point = work_geometry(4);
    push_triples(&mut point, &[[1.0, 2.0, 3.0]]);
    for _ in 0..2 {
        push_u16(&mut point, 2);
        push_u16(&mut point, 0x3000);
        push_u32(&mut point, 0);
    }
    let records = [
        (ASSEMBLY_ROOT_TYPE, content(0)),
        (FEATURE_LABEL_TYPE, label(1, &[3, 4, 5], false)),
        (WORK_PLANE_TYPE, plane),
        (WORK_AXIS_TYPE, axis),
        (WORK_POINT_TYPE, point),
    ];
    let bytes = primary_envelope_fixture_with_amdc_design_version(
        &acis_sphere_kernel_stream(21_800),
        &records,
        18,
    );
    let decoded = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode");
    let (ir, _report, fidelity) = decoded.into_parts();
    assert_eq!(ir.design.features.len(), 3);
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.native_ref.is_some()));

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let mut check = cadmpeg_check::validate::validate_neutral_with_source_fidelity(&ir, &fidelity)
        .expect("neutral and source-fidelity validation");
    check.findings.extend(
        InventorCodec
            .validate_native(&ctx, &ir, None)
            .expect("native validation"),
    );
    let errors: Vec<_> = check
        .findings
        .iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

const REPRESENTATION_TYPE: &str = "41a2c29dd211cc99a0002aa976d456c9";
const VISIBILITY_OFF_TYPE: &str = "2123c271d21187a9a0002ea976d456c9";

/// The visibility losses of an assembly whose `UFRxDoc` names the active view
/// `Default`.
fn visibility_losses(
    records: &[([u8; 16], Vec<u8>)],
    version: u8,
) -> Vec<(InventorLossCode, usize)> {
    let (ufrx, _) = crate::external_reference::tests::fixture_for_kind(14, true);
    let bytes = with_ufrx(assembly_with_design_views(records, version), &ufrx);
    let (_, report, _) = InventorCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("assembly decode")
        .into_parts();
    let codes = |code: InventorLossCode| {
        report
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert_eq!(codes(InventorLossCode::AssemblyComponentExternal), 1);
    [
        InventorLossCode::AssemblyVisibilityUnread,
        InventorLossCode::AssemblyDesignViewUnmatched,
    ]
    .into_iter()
    .map(|code| (code, codes(code)))
    .filter(|(_, count)| *count != 0)
    .collect()
}

fn representation(name: &str) -> ([u8; 16], Vec<u8>) {
    let mut bytes = vec![0; 6];
    push_utf16(&mut bytes, name);
    push_reference_list(&mut bytes, &[0x8000_0002]);
    (kind(REPRESENTATION_TYPE), bytes)
}

fn hidden_occurrence() -> ([u8; 16], Vec<u8>) {
    let mut bytes = vec![0; 6];
    push_reference_list(&mut bytes, &[7]);
    bytes.push(0);
    (kind(VISIBILITY_OFF_TYPE), bytes)
}

#[test]
fn visibility_records_without_one_active_representation_charge_a_loss() {
    let unmatched = [(InventorLossCode::AssemblyDesignViewUnmatched, 1)];
    assert!(visibility_losses(&[representation("Default"), hidden_occurrence()], 18).is_empty());
    assert!(visibility_losses(&[representation("Other")], 18).is_empty());
    assert_eq!(
        visibility_losses(&[representation("Other"), hidden_occurrence()], 18),
        unmatched
    );
    assert_eq!(
        visibility_losses(
            &[
                representation("Default"),
                hidden_occurrence(),
                representation("Default"),
            ],
            18
        ),
        unmatched
    );
}

#[test]
fn a_schema_26_visibility_record_charges_a_loss() {
    let mut record = vec![0; 6];
    for value in [6, 10, 0x8000_0001, 18] {
        push_u32(&mut record, value);
    }
    record.push(0);
    assert_eq!(
        visibility_losses(&[(kind(VISIBILITY_OFF_TYPE), record)], 10),
        [(InventorLossCode::AssemblyVisibilityUnread, 1)]
    );
}
