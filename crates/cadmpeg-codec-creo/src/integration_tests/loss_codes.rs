// SPDX-License-Identifier: Apache-2.0
//! Loss codes that a decode of synthetic bytes charges, one case per code.

use crate::loss::CreoLossCode;
use crate::test_support::build_prt;
use crate::test_support::datum_plane_array;
use crate::CreoCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::EditableDecodeResult;
use std::io::Cursor;

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        CreoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthetic part decodes"),
    )
}

fn charged(result: &EditableDecodeResult, code: CreoLossCode) -> usize {
    let kind = code.kind();
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == kind)
        .count()
}

#[test]
fn an_empty_container_states_its_census() {
    let result = decode(build_prt("census", &[]));
    assert_eq!(charged(&result, CreoLossCode::ContainerCensus), 1);
    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(result.ir().geometry.curves.is_empty());
}

#[test]
fn an_unresolved_positional_ellipse_flip_retains_the_section_and_charges_its_prefix() {
    let mut section = b"ent_list(conic)\0\xf2\xf7\x0e\xe2\x2b\xe3\x2b\x1e\xe2".to_vec();
    section.extend_from_slice(&[0x02, 0x48, 0x10, 0x00, 0xeb, 0x10, 0, 0, 0, 0]);
    section.push(0xf7);
    section.extend_from_slice(b"\xe4\x0f\x0f\x43\xf0\x00\x0f\x0f\x0f\x11\x43\xf0\x00\xe4");
    section.extend_from_slice(b"\xe4\x0f\x0f\x0f\xe4\x0f\x0f\x0f\xe4\x43\xf0\x00\x0f\x0f");
    section.extend_from_slice(b"\xe2\x2c\xf7\x10\xe3\xe0\x00ent_list(text)\0");
    let result = decode(build_prt("flip", &[("MdlRefInfo", section)]));
    assert_eq!(
        charged(&result, CreoLossCode::ReferenceConicPrefixUnresolved),
        1
    );
    assert!(result.ir().geometry.curves.is_empty());
    assert_eq!(charged(&result, CreoLossCode::CarrierReferenceEllipses), 0);
    assert!(!result
        .ir()
        .native_unknowns("creo")
        .expect("native unknowns")
        .is_empty());
}

#[test]
fn a_positional_reference_line_charges_its_carrier_summary() {
    let payload = b"ent_list(line)\0\xe0\x02end1\0\xf8\x03\x18\xdf\x1d\x84\xe8\xb0\xed\x7b\x46\x19\x87\x25\xdc\x17\x53\xfa\
            \xe0\x00entity(line)\0\xf1\xe3\xf7\x11\xf6\xe2\x02\x48\x10\x00\xeb\x10\x00\x00\x00\x00\x02\
            \x18\xdf\x1d\x84\xe8\xb0\xed\x7b\x2d\x19\x87\x25\xdc\x17\x53\xfa\
            \x18\x2d\x43\x23\xb0\x9d\x16\x1d\xaf\x2d\x19\x87\x25\xdc\x17\x53\xfa\xe3\
            \xe0\x00entity(text)\0";
    let result = decode(build_prt("line", &[("MdlRefInfo", payload.to_vec())]));
    assert_eq!(charged(&result, CreoLossCode::CarrierReferenceLines), 1);
}

#[test]
fn a_datum_plane_row_charges_its_carrier_summary() {
    let datum = datum_plane_array(4);
    let result = decode(build_prt("datum", &[("ActDatums", datum)]));
    assert_eq!(charged(&result, CreoLossCode::CarrierDatumPlanes), 1);
}

const PROTOTYPE_ROW: &[u8] = b"\xe3\xe0\x0aname\0PART_NUMBER\0\xe0\x00value\0\xe2\xe0\x01type\0\x33\xe0\x0avalue(s_val)\0PART\0\xe0\x01ref_id\0\xf1\xf6\xe0\x01ref_type\0\x02\xe0\x0aref_name\0\xe1\xe0\x0aunit\0\xe1\xe0\x01designated\0\x01\xf1\xf7\x1b";

const ANNOTATION_ELEMENTS: &[u8] = b"\xe0\x00annot_elems\0\xf2\xf8\x02\xf7\x05\xfb\xe3\xe0\x00AE_Header\0\xe2\xe0\x00AE_Item\0\xe2\xe0\x01AE_Id\0\x01\xe0\x01AE_Type\0\x02\xe0\x01AE_Attr\0\xf1\xf8\x02\x00\xe4\xe0\x00AE_Annot\0\xe2\xe0\x01Annot_Id\0\xf6\xe0\x01Annot_Type\0\xf6\xe0\x00AE_Appl\0\xe2\xe0\x01Appl_Id\0\xf6\xe0\x01Appl_Type\0\xf6\xe0\x00AE_Owner\0\xe2\xe0\x01Owner_Type\0\x03\xe0\x01Owner_Id\0\x01\xe0\x01Owner_Sub_Id\0\x01\xe0\x00AE_GenInfo\0\xe2\xe0\x00AE_trf\0\xe1\xf2\xf7\x05\xe3\xe2\xe2\x2a\x03\x00\xe4\xe2\x11\x20\xe2\xf6\xf6\xe2\x03\x01\x01\xe2\xe1";

fn tolerance_type_row(kind: &str) -> Vec<u8> {
    let mut row = b"\xe3PTC_GTOL_TYPE\0\xe2\x33\xf7\x1f".to_vec();
    row.extend_from_slice(kind.as_bytes());
    row.extend_from_slice(b"\0\x2a\x03\xe1\xe1\x00");
    row
}

const PRIMARY_TOLERANCE_ROW: &[u8] = b"\xe3PTC_GTOL_PRIMARY_TOL\0\xe2\x32\xe0\x02value(d_val)\0\x2a\xf8\x00\xf1\xf7\x20\x2a\x03\xe1mm\0\x00";

fn text_row(name: &str, text: &[u8]) -> Vec<u8> {
    let mut row = vec![0xe3];
    row.extend_from_slice(name.as_bytes());
    row.extend_from_slice(b"\0\xe2\x33");
    row.extend_from_slice(text);
    row.extend_from_slice(b"\0\x2a\x03\xe1\xe1\x00");
    row
}

/// A part whose neutral section states the tolerance rows given, owned by
/// the one annotation element of `ANNOTATION_ELEMENTS`.
fn tolerance_part(rows: &[Vec<u8>]) -> EditableDecodeResult {
    let mut neutral = b"\xe0\x00attributes\0\xf4\x05\xf8".to_vec();
    neutral.push(u8::try_from(rows.len() + 1).expect("few rows"));
    neutral.extend_from_slice(b"\xf7\x1b\xfb");
    neutral.extend_from_slice(PROTOTYPE_ROW);
    for row in rows {
        neutral.extend_from_slice(row);
    }
    decode(build_prt(
        "tolerance",
        &[
            ("NeuPrtSld", neutral),
            ("BasFullData", ANNOTATION_ELEMENTS.to_vec()),
        ],
    ))
}

fn composite_rows() -> Vec<Vec<u8>> {
    vec![
        tolerance_type_row("POSITION"),
        PRIMARY_TOLERANCE_ROW.to_vec(),
        text_row("PTC_GTOL_2_TOL_STRING", b"\xe8\xe2\x8c\x800.3"),
        text_row("PTC_GTOL_1_DTM_PRIM_STRING", b"A-B"),
    ]
}

fn tolerances(result: &EditableDecodeResult) -> Vec<&cadmpeg_ir::pmi::GeometricToleranceKind> {
    result
        .ir()
        .model
        .pmi
        .iter()
        .filter_map(|item| match &item.definition {
            cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance { tolerance, .. } => Some(tolerance),
            _ => None,
        })
        .collect()
}

#[test]
fn a_composite_tolerance_states_each_assumption_it_makes() {
    let result = tolerance_part(&composite_rows());
    assert_eq!(tolerances(&result).len(), 2);
    for code in [
        CreoLossCode::PmiAssociationsUnresolved,
        CreoLossCode::PmiModifiersUnresolved,
        CreoLossCode::PmiLengthUnitAssumed,
        CreoLossCode::PmiTextMagnitudeInferred,
        CreoLossCode::PmiDatumIdentityInferred,
    ] {
        assert_eq!(charged(&result, code), 1, "{code:?}");
    }
    for code in [
        CreoLossCode::PmiFirstAttributeAssumed,
        CreoLossCode::PmiDatumLabelUnresolved,
        CreoLossCode::PmiToleranceTargetInferred,
    ] {
        assert_eq!(charged(&result, code), 0, "{code:?}");
    }
}

#[test]
fn a_conflicting_attribute_keeps_the_first_value_and_says_so() {
    let mut rows = composite_rows();
    rows.push(tolerance_type_row("FLATNESS"));
    let result = tolerance_part(&rows);
    assert_eq!(charged(&result, CreoLossCode::PmiFirstAttributeAssumed), 1);
    assert!(tolerances(&result)
        .iter()
        .all(|kind| matches!(kind, cadmpeg_ir::pmi::GeometricToleranceKind::Position)));
}

#[test]
fn a_datum_label_outside_the_label_grammar_is_counted_and_forms_no_datum() {
    let mut rows = composite_rows();
    rows.retain(|row| !row.starts_with(b"\xe3PTC_GTOL_1_DTM_PRIM_STRING"));
    rows.push(text_row("PTC_GTOL_1_DTM_PRIM_STRING", b"a"));
    let result = tolerance_part(&rows);
    assert_eq!(charged(&result, CreoLossCode::PmiDatumLabelUnresolved), 1);
    assert_eq!(charged(&result, CreoLossCode::PmiDatumIdentityInferred), 0);
    assert!(!result.ir().model.pmi.iter().any(|item| matches!(
        item.definition,
        cadmpeg_ir::pmi::PmiDefinition::Datum { .. }
    )));
}

#[test]
fn a_segment_with_one_unread_datum_label_has_no_datum_system_and_is_marked() {
    use cadmpeg_ir::pmi::PmiDefinition;

    let mut rows = composite_rows();
    rows.push(text_row("PTC_GTOL_1_DTM_SEC_STRING", b"c"));
    rows.push(text_row("PTC_GTOL_1_DTM_TERT_STRING", b"D"));
    let result = tolerance_part(&rows);
    assert_eq!(charged(&result, CreoLossCode::PmiDatumLabelUnresolved), 1);
    let pmi = &result.ir().model.pmi;
    assert!(!pmi
        .iter()
        .any(|item| matches!(item.definition, PmiDefinition::DatumSystem { .. })));
    let marks: Vec<_> = pmi
        .iter()
        .filter_map(|item| match &item.definition {
            PmiDefinition::GeometricTolerance { datum_system, .. } => {
                Some((datum_system.is_some(), item.unstated))
            }
            _ => None,
        })
        .collect();
    let marked = Some(cadmpeg_ir::topology::Unstated::Members);
    assert_eq!(marks, [(false, marked), (false, None)]);
}
