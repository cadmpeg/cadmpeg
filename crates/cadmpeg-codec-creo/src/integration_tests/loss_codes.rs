// SPDX-License-Identifier: Apache-2.0
//! Loss codes that a decode of synthetic bytes charges, one case per code.

use crate::loss::CreoLossCode;
use crate::test_support::build_prt;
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

/// The record that each loss of `code` names. Each is an annotation of the document.
fn annotations_named(result: &EditableDecodeResult, code: CreoLossCode) -> Vec<Option<&str>> {
    let kind = code.kind();
    let losses = result.report().losses.iter();
    let named: Vec<_> = losses
        .filter(|loss| loss.code == kind)
        .map(|loss| loss.entity.as_deref())
        .collect();
    let pmi = &result.ir().model.pmi;
    for name in named.iter().flatten() {
        assert!(pmi.iter().any(|item| item.id.as_str() == *name), "{name}");
    }
    named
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

const NAMED_CONIC: &[u8] = b"ent_list(conic)\0\
    \xe0\x01id\0\x2a\xe0\x01type\0\x1e\xe0\x01flip\0\x01\
    \xe0\x02end1\0\xf8\x03\xe4\x0f\x0f\xe0\x02end2\0\xf8\x03\x43\xf0\x00\x0f\x0f\
    \xe0\x02t1\0\x11\xe0\x02c1\0\x43\xf0\x00\xe0\x02c2\0\xe4\
    \xe0\x02local_sys\0\xf9\x04\x03\xe4\x0f\x0f\x0f\xe4\x0f\x0f\x0f\xe4\x0f\x0f\x0f\xf2\xf7\x0e\xe3";

#[test]
fn a_driver_table_that_does_not_read_is_reported() {
    let table = |object: &str| {
        let part = format!(
            "#UGC:2 PART 1\n#-END_OF_UGC_HEADER\n#P_OBJECT 6\n\
             @Sld_FamilyInfo 1 0\n@{object} 2 0\n0 1 ->\n1 2 ->\n\
             #END_OF_P_OBJECT\n#Pro/ENGINEER  TM  Version H-01-21\n"
        );
        let result = decode(part.into_bytes());
        charged(&result, CreoLossCode::ConfigurationDriverUnresolved)
    };
    assert_eq!(table("drv_tbl_ptr"), 1);
    assert_eq!(table("other_ptr"), 0);
}

fn reference_section(section: &[u8]) -> EditableDecodeResult {
    decode(build_prt("reference", &[("MdlRefInfo", section.to_vec())]))
}

fn replaced(section: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let at = cadmpeg_core::bytes::find(section, from).expect("the field is in the row");
    [&section[..at], to, &section[at + from.len()..]].concat()
}

#[test]
fn a_reference_row_that_does_not_read_is_reported_and_keeps_its_section() {
    let without_coefficient = replaced(NAMED_CONIC, b"\xe0\x02c1\0\x43\xf0\x00", b"");
    let equal_ends: &[u8] =
        b"ent_list(line)\0\xe0\x00entity(line)\0\xf6\xe2\xe4\x0f\x0f\xe4\x0f\x0f";
    let two_circles: &[u8] =
        b"ent_list(arc_z)\0\x23\xe3\x23\x0d\xe2\xe4\xe4\x0f\x0f\x43\xf0\x00\x0f\x0f\xe4\xe4\x0f\x0f\x43\xf0\x00\x0f\x0f";
    for section in [without_coefficient.as_slice(), equal_ends, two_circles] {
        let result = reference_section(section);
        assert_eq!(charged(&result, CreoLossCode::ReferenceRowUnread), 1);
        assert!(result.ir().geometry.curves.is_empty());
        assert_eq!(charged(&result, CreoLossCode::CarrierReferenceLines), 0);
        assert!(!result
            .ir()
            .native_unknowns("creo")
            .expect("native unknowns")
            .is_empty());
    }
}

#[test]
fn a_named_conic_states_no_opposite_parameter_without_a_first_one() {
    let result = reference_section(NAMED_CONIC);
    assert_eq!(charged(&result, CreoLossCode::ReferenceRowUnread), 0);
    assert_eq!(charged(&result, CreoLossCode::CarrierReferenceEllipses), 1);
}

#[test]
fn a_conic_row_whose_frame_gives_no_ellipse_is_reported() {
    let skewed = replaced(
        NAMED_CONIC,
        b"\xe4\x0f\x0f\x0f\xe4\x0f\x0f\x0f\xe4\x0f\x0f\x0f",
        b"\xe4\x0f\x0f\xe4\x0f\x0f\x0f\x0f\x0f\x0f\x0f\x0f",
    );
    let result = reference_section(&skewed);
    assert_eq!(
        charged(&result, CreoLossCode::ReferenceConicWithoutCurve),
        1
    );
    assert_eq!(charged(&result, CreoLossCode::CarrierReferenceEllipses), 0);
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
fn conflicting_binary_length_units_are_named_for_tolerance_and_dimension_values() {
    let mut neutral = b"\xe0\x00attributes\0\xf4\x05\xf8".to_vec();
    let rows = composite_rows();
    neutral.push(u8::try_from(rows.len() + 1).expect("few rows"));
    neutral.extend_from_slice(b"\xf7\x1b\xfb");
    neutral.extend_from_slice(PROTOTYPE_ROW);
    for row in &rows {
        neutral.extend_from_slice(row);
    }
    let result = decode(build_prt(
        "tolerance",
        &[
            ("AuxiliaryA", b"_principal_sys_units_id\0\x33".to_vec()),
            ("AuxiliaryB", b"_principal_sys_units_id\0\x36".to_vec()),
            ("NeuPrtSld", neutral),
            ("BasFullData", ANNOTATION_ELEMENTS.to_vec()),
        ],
    ));
    let notes: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == CreoLossCode::PmiLengthUnitAssumed.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert!(!notes.is_empty());
    assert!(
        notes.iter().all(|note| note.contains("conflict")),
        "{notes:?}"
    );
}

#[test]
fn a_composite_tolerance_states_each_assumption_it_makes() {
    let result = tolerance_part(&composite_rows());
    assert_eq!(tolerances(&result).len(), 2);
    let first = result
        .ir()
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == "creo:annotation:pmi#3:42")
        .expect("first segment");
    let second = result
        .ir()
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == "creo:annotation:pmi#3:42:segment2")
        .expect("second segment");
    let cadmpeg_ir::pmi::PmiDefinition::GeometricTolerance {
        composite_of,
        zones,
        ..
    } = &second.definition
    else {
        panic!("second segment")
    };
    assert_eq!(composite_of.as_ref(), Some(&first.id));
    assert_eq!(
        zones.first().map(|zone| &zone.form),
        Some(&cadmpeg_ir::pmi::zones::ToleranceZoneForm::CylindricalOrCircular)
    );
    for code in [
        CreoLossCode::PmiAssociationsUnresolved,
        CreoLossCode::PmiLengthUnitAssumed,
        CreoLossCode::PmiTextMagnitudeInferred,
        CreoLossCode::PmiDatumIdentityInferred,
    ] {
        assert_eq!(charged(&result, code), 1, "{code:?}");
    }
    for code in [
        CreoLossCode::PmiModifiersUnresolved,
        CreoLossCode::PmiFirstAttributeAssumed,
        CreoLossCode::PmiDatumLabelUnresolved,
        CreoLossCode::PmiToleranceTargetInferred,
    ] {
        assert_eq!(charged(&result, code), 0, "{code:?}");
    }
}

#[test]
fn a_tolerance_without_modifiers_reports_no_unread_modifier() {
    let result = tolerance_part(&[
        tolerance_type_row("FLATNESS"),
        PRIMARY_TOLERANCE_ROW.to_vec(),
    ]);
    assert_eq!(tolerances(&result).len(), 1);
    assert_eq!(charged(&result, CreoLossCode::PmiModifiersUnresolved), 0);
}

#[test]
fn displayed_lengths_charge_their_unit_assumption_only_when_transferred() {
    for (text, expected) in [("1.5Ⓟ2", 1), ("1.5", 0), ("0.1Ⓟ2", 0)] {
        let result = tolerance_part(&[
            tolerance_type_row("POSITION"),
            PRIMARY_TOLERANCE_ROW.to_vec(),
            text_row("PTC_GTOL_1_TOL_STRING", text.as_bytes()),
        ]);
        assert_eq!(
            charged(&result, CreoLossCode::PmiTextLengthUnitAssumed),
            expected,
            "{text}"
        );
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
fn a_loss_names_an_annotation_only_where_the_document_holds_it() {
    let code = CreoLossCode::PmiFirstAttributeAssumed;
    let mut rows = composite_rows();
    rows.push(tolerance_type_row("FLATNESS"));
    assert!(matches!(
        annotations_named(&tolerance_part(&rows), code)[..],
        [Some(_)]
    ));
    let valueless = [
        tolerance_type_row("POSITION"),
        tolerance_type_row("FLATNESS"),
    ];
    assert_eq!(annotations_named(&tolerance_part(&valueless), code), [None]);

    let second_segment_alone = tolerance_part(&[
        tolerance_type_row("POSITION"),
        text_row("PTC_GTOL_2_TOL_STRING", b"\xe8\xe2\x8c\x800.3"),
        text_row("PTC_GTOL_ALLAROUND_SYMBOL", b"a"),
    ]);
    assert_eq!(tolerances(&second_segment_alone).len(), 1);
    let named = annotations_named(&second_segment_alone, CreoLossCode::PmiRecordUnresolved);
    assert!(matches!(named[..], [Some(_), None]));
}

#[test]
fn a_datum_label_outside_the_label_grammar_is_counted_and_forms_no_datum() {
    let mut rows = composite_rows();
    rows.retain(|row| !row.starts_with(b"\xe3PTC_GTOL_1_DTM_PRIM_STRING"));
    rows.push(text_row("PTC_GTOL_1_DTM_PRIM_STRING", b"a"));
    let result = tolerance_part(&rows);
    assert!(matches!(
        annotations_named(&result, CreoLossCode::PmiDatumLabelUnresolved)[..],
        [Some(_)]
    ));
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

#[test]
fn the_tangent_plane_display_assumption_requires_both_conflicting_fields() {
    for (text, logical, assumed) in [("1.5Ⓣ", 0, true), ("1.5Ⓣ", 1, false), ("1.5", 0, false)] {
        let mut row = b"\xe3PTC_GTOL_TANGENT_PLANE\0\xe2\x35".to_vec();
        row.push(logical);
        row.extend_from_slice(b"\x2a\x03\xe1\xe1\x00");
        let result = tolerance_part(&[
            tolerance_type_row("SURFACE"),
            PRIMARY_TOLERANCE_ROW.to_vec(),
            text_row("PTC_GTOL_1_TOL_STRING", text.as_bytes()),
            row,
        ]);
        assert_eq!(
            charged(&result, CreoLossCode::PmiTangentPlaneDisplayAssumed),
            usize::from(assumed)
        );
    }
}

#[test]
fn frame_side_text_and_known_gtol_defaults_transfer_without_modifier_loss() {
    use cadmpeg_ir::pmi::PmiDefinition;

    let mut share_false = b"\xe3PTC_GTOL_COMP_SHARE_DTM_REFS\0\xe2\x35".to_vec();
    share_false.extend_from_slice(b"\x00\x2a\x03\xe1\xe1\x00");
    let result = tolerance_part(&[
        tolerance_type_row("POSITION"),
        PRIMARY_TOLERANCE_ROW.to_vec(),
        text_row("PTC_GTOL_1_TOL_STRING", b"1.5"),
        share_false,
        text_row("PTC_GTOL_UNITAREA_DISP_TYPE", b"DXD"),
        text_row("PTC_GTOL_TEXT_ON_LEFT", b"3X"),
        text_row("PTC_GTOL_TEXT_ON_RIGHT", b"SIM REQT 2"),
    ]);
    assert_eq!(charged(&result, CreoLossCode::PmiModifiersUnresolved), 0);
    let left = result
        .ir()
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == "creo:annotation:pmi#3:42:text-left");
    let right = result
        .ir()
        .model
        .pmi
        .iter()
        .find(|item| item.id.as_str() == "creo:annotation:pmi#3:42:text-right");
    let Some(PmiDefinition::Presentation(left)) = left.map(|item| &item.definition) else {
        panic!("left frame text presentation")
    };
    let Some(PmiDefinition::Presentation(right)) = right.map(|item| &item.definition) else {
        panic!("right frame text presentation")
    };
    assert_eq!(left.text.as_deref(), Some("3X"));
    assert_eq!(right.text.as_deref(), Some("SIM REQT 2"));
}
