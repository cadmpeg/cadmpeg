// SPDX-License-Identifier: Apache-2.0
//! Clean-room Wave 3 synthetic tests for DXF `TOLERANCE`, `MULTILEADER`,
//! `DIMSTYLE`/`DSTYLE` overrides, `VIEWPORT`, and `MTEXT` formatting cleanup.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::ToleranceZoneForm;
use cadmpeg_ir::pmi::{GeometricToleranceKind, PmiDefinition, PresentationForm};
use cadmpeg_ir::views::ViewProjection;
use cadmpeg_ir::CadIr;

use crate::loss::DxfLossCode;
use crate::mtext;
use crate::DxfCodec;

fn decode_dxf(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    DxfCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("DXF decode should succeed")
}

fn assert_valid_ir(ir: &CadIr) {
    let report = validate_neutral(ir).expect("validator should run");
    let errors: Vec<_> = report
        .findings
        .iter()
        .filter(|f| matches!(f.severity, cadmpeg_ir::report::Severity::Error))
        .collect();
    assert!(errors.is_empty(), "expected 0 IR errors, got: {errors:#?}");
}

fn wrap_ascii(header: &str, tables: &str, blocks: &str, entities: &str) -> Vec<u8> {
    let mut s = String::new();
    s.push_str("0\nSECTION\n2\nHEADER\n");
    s.push_str(header);
    s.push_str("0\nENDSEC\n");
    if !tables.is_empty() {
        s.push_str("0\nSECTION\n2\nTABLES\n");
        s.push_str(tables);
        s.push_str("0\nENDSEC\n");
    }
    if !blocks.is_empty() {
        s.push_str("0\nSECTION\n2\nBLOCKS\n");
        s.push_str(blocks);
        s.push_str("0\nENDSEC\n");
    }
    s.push_str("0\nSECTION\n2\nENTITIES\n");
    s.push_str(entities);
    s.push_str("0\nENDSEC\n0\nEOF\n");
    s.into_bytes()
}

#[test]
fn lowers_tolerance_single_row_and_composite_gdt_frames() {
    let entities = "\
0\nTOLERANCE\n5\nT1\n8\nGDT\n3\nSTANDARD\n\
10\n2.0\n20\n4.0\n30\n0.0\n\
11\n1.0\n21\n0.0\n31\n0.0\n\
1\n{\\Fgdt;j}%%v{\\Fgdt;n}0.05{\\Fgdt;m}%%vA{\\Fgdt;m}%%vB%%vC\\P{\\Fgdt;j}%%v{\\Fgdt;n}0.02{\\Fgdt;m}%%vA\n\
0\nTOLERANCE\n5\nT2\n8\nGDT\n\
10\n6.0\n20\n4.0\n30\n0.0\n\
1\n{\\Fgdt;c}%%v0.01\n\
0\nTOLERANCE\n5\nT3\n8\nGDT\n\
10\n8.0\n20\n4.0\n30\n0.0\n\
1\n{\\Fgdt;b}%%v0.03%%vA\n";

    let dxf = wrap_ascii(
        "9\n$ACADVER\n1\nAC1032\n9\n$INSUNITS\n70\n5\n", // cm => 10 mm/unit
        "0\nTABLE\n2\nLAYER\n0\nLAYER\n2\nGDT\n0\nENDTAB\n",
        "",
        entities,
    );
    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::MetadataUnreadable.matches(l)));

    let gts: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter(|a| matches!(a.definition, PmiDefinition::GeometricTolerance { .. }))
        .collect();
    assert_eq!(gts.len(), 4, "expected 2 composite + flatness + perp");

    // Row 0: Position ∅0.05(M) [A(M)|B|C] scaled from cm to mm => 0.5 mm.
    let pos_parent = gts
        .iter()
        .find(|a| {
            matches!(
                &a.definition,
                PmiDefinition::GeometricTolerance {
                    tolerance: GeometricToleranceKind::Position,
                    composite_of: None,
                    ..
                }
            )
        })
        .expect("position parent row should exist");
    let PmiDefinition::GeometricTolerance {
        tolerance,
        magnitude,
        datum_system,
        modifiers,
        zones,
        composite_of,
        ..
    } = &pos_parent.definition
    else {
        panic!("expected GeometricTolerance");
    };
    assert_eq!(*tolerance, GeometricToleranceKind::Position);
    assert!((magnitude.unwrap().get().value.get() - 0.5).abs() < 1e-9);
    assert!(modifiers.contains(&ToleranceModifier::MaximumMaterialRequirement));
    assert_eq!(zones.len(), 1);
    assert_eq!(zones[0].form, ToleranceZoneForm::CylindricalOrCircular);
    assert!(composite_of.is_none());

    let ds_id = datum_system
        .as_ref()
        .expect("position should reference DRF");
    let ds = ir
        .model
        .pmi
        .iter()
        .find(|a| &a.id == ds_id)
        .expect("datum system exists");
    let PmiDefinition::DatumSystem { references } = &ds.definition else {
        panic!("expected DatumSystem");
    };
    assert_eq!(references.len(), 3);
    assert_eq!(references[0].precedence.get(), 1);
    assert_eq!(
        references[0].modifiers,
        vec![DatumModifier::MaximumMaterialRequirement]
    );
    assert_eq!(references[1].precedence.get(), 2);
    assert_eq!(references[2].precedence.get(), 3);

    // Row 1: Composite child linked to row 0.
    let pos_child = gts
        .iter()
        .find(|a| {
            matches!(
                &a.definition,
                PmiDefinition::GeometricTolerance {
                    tolerance: GeometricToleranceKind::Position,
                    composite_of: Some(_),
                    ..
                }
            )
        })
        .expect("composite position child row should exist");
    let PmiDefinition::GeometricTolerance {
        tolerance: child_tol,
        magnitude: child_mag,
        composite_of: child_parent,
        ..
    } = &pos_child.definition
    else {
        panic!("expected composite child");
    };
    assert_eq!(*child_tol, GeometricToleranceKind::Position);
    assert!((child_mag.unwrap().get().value.get() - 0.2).abs() < 1e-9);
    assert_eq!(child_parent.as_ref(), Some(&pos_parent.id));

    // Flatness & Perpendicularity.
    assert!(gts.iter().any(|a| matches!(
        a.definition,
        PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Flatness,
            ..
        }
    )));
    assert!(gts.iter().any(|a| matches!(
        a.definition,
        PmiDefinition::GeometricTolerance {
            tolerance: GeometricToleranceKind::Perpendicularity,
            ..
        }
    )));

    // Presentation placement for T1 scaled from cm (2, 4, 0) => (20, 40, 0) mm.
    let pres = ir
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::Presentation(p)
                if a.name.as_deref() == Some("TOLERANCE_FRAME")
                    && p.semantics.contains(&pos_parent.id) =>
            {
                Some(p)
            }
            _ => None,
        })
        .expect("TOLERANCE should emit frame presentation");
    assert_eq!(pres.form, Some(PresentationForm::Symbol));
    let xform = pres.at_transform().expect("should have plane transform");
    let rows = xform.rows();
    let tx = rows[0][3];
    let ty = rows[1][3];
    assert!(
        (tx - 20.0).abs() < 1e-9 && (ty - 40.0).abs() < 1e-9,
        "expected (20, 40), got ({tx}, {ty})"
    );
}

#[test]
fn reports_malformed_and_unrecognized_tolerance_frames_honestly() {
    let entities = "\
0\nTOLERANCE\n5\nTBAD1\n8\n0\n10\n0\n20\n0\n30\n0\n1\n{\\Fgdt;z}%%v0.05\n\
0\nTOLERANCE\n5\nTBAD2\n8\n0\n10\n1\n20\n0\n30\n0\n1\n\n";
    let dxf = wrap_ascii("9\n$ACADVER\n1\nAC1032\n", "", "", entities);
    let decoded = decode_dxf(&dxf);
    assert_valid_ir(decoded.ir());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::MetadataUnreadable.matches(l)));
}

#[test]
fn lowers_multileader_mtext_multi_branch_and_block_content() {
    let tables = "\
0\nTABLE\n2\nBLOCK_RECORD\n\
0\nBLOCK_RECORD\n5\nAA1\n2\nCALLOUT_TAG\n\
0\nENDTAB\n";
    let blocks = "\
0\nBLOCK\n5\nB1\n2\nCALLOUT_TAG\n10\n0.0\n20\n0.0\n30\n0.0\n\
0\nCIRCLE\n8\n0\n10\n0.0\n20\n0.0\n30\n0.0\n40\n2.5\n\
0\nENDBLK\n";
    let entities = "\
0\nMULTILEADER\n5\nML1\n8\n0\n90\n1\n170\n1\n172\n2\n\
300\nCONTEXT_DATA{\n\
40\n1.0\n10\n10.0\n20\n10.0\n30\n0.0\n41\n3.5\n\
290\n1\n304\n{\\fArial;Drill %%c10}\\P\\S+0.1^-0.05; \\U+00B0\n\
12\n12.0\n22\n10.0\n32\n0.0\n\
302\nLEADER{\n\
10\n8.0\n20\n8.0\n30\n0.0\n11\n1.0\n21\n0.0\n31\n0.0\n40\n2.0\n\
304\nLEADER_LINE{\n\
10\n0.0\n20\n0.0\n30\n0.0\n10\n4.0\n20\n4.0\n30\n0.0\n\
305\n}\n\
304\nLEADER_LINE{\n\
10\n2.0\n20\n10.0\n30\n0.0\n10\n6.0\n20\n9.0\n30\n0.0\n\
305\n}\n\
303\n}\n\
301\n}\n\
0\nMULTILEADER\n5\nML2\n8\n0\n170\n1\n172\n1\n344\nAA1\n\
300\nCONTEXT_DATA{\n\
40\n1.0\n296\n1\n15\n20.0\n25\n5.0\n35\n0.0\n16\n2.0\n26\n2.0\n36\n1.0\n46\n0.0\n\
302\nLEADER{\n\
10\n18.0\n20\n5.0\n30\n0.0\n\
304\nLEADER_LINE{\n\
10\n10.0\n20\n0.0\n30\n0.0\n\
305\n}\n\
303\n}\n\
301\n}\n";

    let dxf = wrap_ascii(
        "9\n$ACADVER\n1\nAC1032\n9\n$INSUNITS\n70\n4\n",
        tables,
        blocks,
        entities,
    );
    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::BlockReferenceInvalid.matches(l)));

    let leader_count = ir
        .model
        .pmi
        .iter()
        .filter(|a| {
            matches!(
                &a.definition,
                PmiDefinition::Presentation(p) if matches!(p.form, Some(PresentationForm::Leader { .. }))
            )
        })
        .count();
    assert_eq!(leader_count, 3, "expected 2 lines in ML1 + 1 line in ML2");

    let note = ir
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::Presentation(p) if a.name.as_deref() == Some("MULTILEADER_TEXT") => {
                p.text.as_deref()
            }
            _ => None,
        })
        .expect("MTEXT callout should be emitted");
    assert_eq!(note, "Drill \u{2205}10\n+0.1/-0.05 \u{00B0}");

    assert!(ir
        .model
        .occurrences
        .iter()
        .any(|o| o.name.as_deref() == Some("callout_tag")));
}

#[test]
fn reports_unsupported_mleader_tolerance_and_unresolved_block() {
    let entities = "\
0\nMULTILEADER\n5\nMT1\n8\n0\n172\n3\n\
0\nMULTILEADER\n5\nMB1\n8\n0\n172\n1\n344\nDEAD\n";
    let dxf = wrap_ascii("9\n$ACADVER\n1\nAC1032\n", "", "", entities);
    let decoded = decode_dxf(&dxf);
    assert_valid_ir(decoded.ir());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::BlockReferenceInvalid.matches(l)));
}

#[test]
fn applies_dimstyle_table_and_dstyle_xdata_overrides_on_dimension() {
    let tables = "\
0\nTABLE\n2\nDIMSTYLE\n\
0\nDIMSTYLE\n2\nMECH\n40\n2.0\n41\n2.5\n140\n3.0\n144\n0.5\n\
271\n2\n275\n0\n3\n<> mm\n71\n1\n47\n0.25\n48\n0.10\n72\n0\n\
0\nENDTAB\n";
    let entities = "\
0\nDIMENSION\n5\nD1\n8\n0\n3\nMECH\n\
10\n20.0\n20\n10.0\n30\n0.0\n\
11\n10.0\n21\n12.0\n31\n0.0\n\
13\n0.0\n23\n0.0\n33\n0.0\n\
14\n20.0\n24\n0.0\n34\n0.0\n\
70\n0\n42\n20.0\n\
0\nDIMENSION\n5\nD2\n8\n0\n3\nMECH\n\
10\n20.0\n20\n25.0\n30\n0.0\n\
11\n10.0\n21\n27.0\n31\n0.0\n\
13\n0.0\n23\n15.0\n33\n0.0\n\
14\n20.0\n24\n15.0\n34\n0.0\n\
70\n0\n42\n20.0\n\
1001\nACAD\n1000\nDSTYLE\n1002\n{\n\
1070\n144\n1040\n2.0\n\
1070\n47\n1040\n0.50\n\
1070\n48\n1040\n0.20\n\
1070\n140\n1040\n4.0\n\
1070\n271\n1070\n3\n\
1002\n}\n";

    let dxf = wrap_ascii(
        "9\n$ACADVER\n1\nAC1032\n9\n$INSUNITS\n70\n4\n",
        tables,
        "",
        entities,
    );
    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);

    let dims: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter_map(|a| match &a.definition {
            PmiDefinition::Dimension(d) => Some(d),
            _ => None,
        })
        .collect();
    assert_eq!(dims.len(), 2);

    // D1 uses MECH table directly: 20.0 * DIMLFAC(0.5) = 10.0, tol [-0.10, +0.25], dec 2.
    assert!((dims[0].literal_nominal().unwrap().value.get() - 10.0).abs() < 1e-9);
    assert_eq!(dims[0].decimals, Some(2));
    match dims[0].tolerance.as_ref().expect("D1 tolerance") {
        Tolerance::Deviations(d) => {
            assert!((d.lower.get() + 0.10).abs() < 1e-9);
            assert!((d.upper.get() - 0.25).abs() < 1e-9);
        }
        other => panic!("unexpected tolerance {other:?}"),
    }

    // D2 applies XDATA overrides: 20.0 * DIMLFAC(2.0) = 40.0, tol [-0.20, +0.50], dec 3.
    assert!((dims[1].literal_nominal().unwrap().value.get() - 40.0).abs() < 1e-9);
    assert_eq!(dims[1].decimals, Some(3));
    match dims[1].tolerance.as_ref().expect("D2 tolerance") {
        Tolerance::Deviations(d) => {
            assert!((d.lower.get() + 0.20).abs() < 1e-9);
            assert!((d.upper.get() - 0.50).abs() < 1e-9);
        }
        other => panic!("unexpected tolerance {other:?}"),
    }

    let texts: Vec<_> = ir
        .model
        .pmi
        .iter()
        .filter_map(|a| match &a.definition {
            PmiDefinition::Presentation(p)
                if matches!(p.form, Some(PresentationForm::Dimension(_))) =>
            {
                Some((
                    p.text.as_deref().unwrap_or(""),
                    p.text_style
                        .as_ref()
                        .and_then(|s| s.height)
                        .map(cadmpeg_ir::scalar::PositiveLength::get),
                ))
            }
            _ => None,
        })
        .collect();
    assert_eq!(texts[0].0, "10.00 mm");
    assert!((texts[0].1.unwrap() - 6.0).abs() < 1e-9, "3.0 * 2.0 = 6.0");
    assert_eq!(texts[1].0, "40.000 mm");
    assert!((texts[1].1.unwrap() - 8.0).abs() < 1e-9, "4.0 * 2.0 = 8.0");
}

#[test]
fn lowers_paper_space_viewports_and_cleans_mtext_formatting() {
    let entities = "\
0\nVIEWPORT\n5\nVP1\n8\n0\n67\n1\n69\n1\n10\n5.0\n20\n4.0\n30\n0.0\n40\n10.0\n41\n8.0\n\
0\nVIEWPORT\n5\nVP2\n8\n0\n67\n1\n69\n2\n10\n5.0\n20\n4.0\n30\n0.0\n40\n6.0\n41\n4.0\n\
12\n1.0\n22\n2.0\n16\n1.0\n26\n-1.0\n36\n1.0\n17\n0.0\n27\n0.0\n37\n0.0\n\
42\n35.0\n45\n50.0\n51\n15.0\n90\n1\n331\nL1\n341\nL2\n\
0\nVIEWPORT\n5\nVP3\n8\n0\n67\n1\n69\n3\n10\n2.0\n20\n2.0\n30\n0.0\n40\n4.0\n41\n3.0\n\
16\n0.0\n26\n0.0\n36\n1.0\n45\n40.0\n90\n0\n";

    let dxf = wrap_ascii(
        "9\n$ACADVER\n1\nAC1032\n9\n$INSUNITS\n70\n4\n",
        "",
        "",
        entities,
    );
    let decoded = decode_dxf(&dxf);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::MetadataUnreadable.matches(l)));

    assert_eq!(
        ir.model.saved_views.len(),
        2,
        "overall viewport id=1 must be omitted"
    );
    let iso = &ir.model.saved_views[0];
    assert_eq!(iso.name.as_deref(), Some("VIEWPORT_2"));
    assert!(matches!(
        iso.camera.as_ref().unwrap().projection,
        ViewProjection::Perspective { .. }
    ));
    let ortho = &ir.model.saved_views[1];
    assert_eq!(ortho.name.as_deref(), Some("VIEWPORT_3"));
    assert!(matches!(
        ortho.camera.as_ref().unwrap().projection,
        ViewProjection::Orthographic { .. }
    ));

    // Comprehensive MTEXT escape & formatting cleanup.
    let raw = "{\\pxqc;\\fArial|b0|i0;\\H2.5x;\\C1;\\W0.8;\\Q15;\\A1;\\LHole\\l \\O%%c10\\o \\Kref\\k\\P\\S+0.1^-0.05; \\S1/2; \\S3#4;\\N\\~90%%d\\U+00B10.5 %%%}";
    assert_eq!(
        mtext::clean_dxf_text(raw, true),
        "Hole \u{2205}10 ref\n+0.1/-0.05 1/2 3/4\n 90\u{00B0}\u{00B1}0.5 %"
    );
}
