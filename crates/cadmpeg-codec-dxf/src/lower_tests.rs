// SPDX-License-Identifier: Apache-2.0
//! Clean-room unit and integration tests for DXF entity, OCS, block, layer,
//! color, unit, and legacy codepage lowering.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::pmi::{PmiDefinition, PresentationForm};
use cadmpeg_ir::CadIr;

use crate::codepage::DxfCodepage;
use crate::loss::DxfLossCode;
use crate::space::{arbitrary_axis_frame, bulge_arc_to_wcs_mm, ocs_to_wcs};
use crate::stream::BINARY_SENTINEL;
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

fn push_bin_code(out: &mut Vec<u8>, two_byte: bool, code: i16) {
    if two_byte {
        out.extend_from_slice(&code.to_le_bytes());
    } else if let Ok(b) = u8::try_from(code) {
        if b < 0xFF {
            out.push(b);
        } else {
            out.push(0xFF);
            out.extend_from_slice(&code.to_le_bytes());
        }
    } else {
        out.push(0xFF);
        out.extend_from_slice(&code.to_le_bytes());
    }
}

fn push_bin_bytes(out: &mut Vec<u8>, raw: &[u8]) {
    out.extend_from_slice(raw);
    out.push(0);
}

#[test]
fn arbitrary_axis_algorithm_covers_both_branches_and_degenerate_normal() {
    // Near-Z branch: |Nx| < 1/64 && |Ny| < 1/64
    let (ax, ay, az) = arbitrary_axis_frame([0.0, 0.0, 1.0]).unwrap();
    assert_eq!(ax, [1.0, 0.0, 0.0]);
    assert_eq!(ay, [0.0, 1.0, 0.0]);
    assert_eq!(az, [0.0, 0.0, 1.0]);

    let (nx, ny, nz) = arbitrary_axis_frame([0.0, 0.0, -1.0]).unwrap();
    assert!((nx[0] + 1.0).abs() < 1e-12);
    assert!((ny[1] - 1.0).abs() < 1e-12);
    assert!((nz[2] + 1.0).abs() < 1e-12);

    // Non-near-Z branch: |Nx| >= 1/64 || |Ny| >= 1/64
    let (tx, ty, tz) = arbitrary_axis_frame([1.0, 0.0, 0.0]).unwrap();
    assert!((tx[1] - 1.0).abs() < 1e-12);
    assert!((ty[2] - 1.0).abs() < 1e-12);
    assert!((tz[0] - 1.0).abs() < 1e-12);

    let pt = ocs_to_wcs([1.0, 2.0, 3.0], [1.0, 0.0, 0.0]).unwrap();
    assert!((pt[0] - 3.0).abs() < 1e-12);
    assert!((pt[1] - 1.0).abs() < 1e-12);
    assert!((pt[2] - 2.0).abs() < 1e-12);

    // Guard against zero-length / non-finite normals.
    assert!(arbitrary_axis_frame([0.0, 0.0, 0.0]).is_none());
    assert!(arbitrary_axis_frame([f64::NAN, 0.0, 1.0]).is_none());
    assert!(arbitrary_axis_frame([f64::INFINITY, 0.0, 0.0]).is_none());
}

#[test]
fn bulge_arc_handles_positive_negative_and_semicircle() {
    let semi_pos = bulge_arc_to_wcs_mm([0.0, 0.0], [10.0, 0.0], 0.0, [0.0, 0.0, 1.0], 1.0, 1.0)
        .expect("positive semicircle");
    assert!((semi_pos.circle.radius().get() - 5.0).abs() < 1e-9);
    assert!((semi_pos.end_param - std::f64::consts::PI).abs() < 1e-9);
    assert!((semi_pos.circle.center().get().x - 5.0).abs() < 1e-9);
    assert!((semi_pos.circle.center().get().y - 0.0).abs() < 1e-9);

    let semi_neg = bulge_arc_to_wcs_mm([0.0, 0.0], [10.0, 0.0], 2.0, [0.0, 0.0, 1.0], -1.0, 25.4)
        .expect("negative semicircle in inches");
    assert!((semi_neg.circle.radius().get() - 127.0).abs() < 1e-9);
    assert!((semi_neg.circle.center().get().z - 50.8).abs() < 1e-9);
    assert!(semi_neg.circle.frame().axis().as_raw().z < 0.0);
}

#[test]
fn lowers_all_core_entities_across_versions_with_zero_pending_loss() {
    for ver in ["AC1009", "AC1015", "AC1032"] {
        let header = format!("9\n$ACADVER\n1\n{ver}\n9\n$INSUNITS\n70\n4\n");
        let tables = "\
0\nTABLE\n2\nLAYER\n\
0\nLAYER\n2\n0\n70\n0\n62\n7\n\
0\nLAYER\n2\nWALLS\n70\n0\n62\n1\n\
0\nLAYER\n2\nTRUECOL\n70\n0\n420\n16744192\n\
0\nLAYER\n2\nHIDDEN_OFF\n70\n0\n62\n-3\n\
0\nLAYER\n2\nFROZEN\n70\n1\n62\n5\n\
0\nENDTAB\n\
0\nTABLE\n2\nLTYPE\n\
0\nLTYPE\n2\nDASHED\n3\nDashed __ __\n70\n0\n40\n1.5\n49\n1.0\n49\n-0.5\n\
0\nENDTAB\n";

        let entities = "\
0\nLINE\n8\nWALLS\n10\n0\n20\n0\n30\n0\n11\n10\n21\n0\n31\n0\n\
0\nPOINT\n8\n0\n10\n2\n20\n3\n30\n4\n\
0\nCIRCLE\n8\nTRUECOL\n10\n0\n20\n0\n30\n5\n40\n2.5\n210\n0\n220\n0\n230\n1\n\
0\nARC\n8\n0\n62\n5\n10\n1\n20\n2\n30\n0\n40\n3\n50\n300\n51\n60\n210\n1\n220\n0\n230\n0\n\
0\nELLIPSE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n5\n21\n0\n31\n0\n40\n0.5\n41\n0\n42\n3.141592653589793\n210\n0\n220\n0\n230\n1\n\
0\nLWPOLYLINE\n8\nWALLS\n70\n1\n38\n1.5\n10\n0\n20\n0\n42\n1.0\n10\n10\n20\n0\n10\n10\n20\n5\n10\n0\n20\n5\n\
0\nPOLYLINE\n8\n0\n66\n1\n70\n1\n30\n2.0\n\
0\nVERTEX\n10\n0\n20\n0\n42\n-0.5\n\
0\nVERTEX\n10\n4\n20\n0\n\
0\nVERTEX\n10\n4\n20\n4\n\
0\nSEQEND\n\
0\nPOLYLINE\n8\n0\n66\n1\n70\n8\n\
0\nVERTEX\n10\n0\n20\n0\n30\n0\n\
0\nVERTEX\n10\n1\n20\n2\n30\n3\n\
0\nSEQEND\n\
0\nPOLYLINE\n8\n0\n66\n1\n70\n64\n\
0\nVERTEX\n70\n192\n10\n0\n20\n0\n30\n0\n\
0\nVERTEX\n70\n192\n10\n10\n20\n0\n30\n0\n\
0\nVERTEX\n70\n192\n10\n10\n20\n10\n30\n0\n\
0\nVERTEX\n70\n192\n10\n0\n20\n10\n30\n0\n\
0\nVERTEX\n70\n128\n71\n1\n72\n2\n73\n3\n74\n-4\n\
0\nSEQEND\n\
0\nPOLYLINE\n8\n0\n66\n1\n70\n16\n71\n2\n72\n2\n\
0\nVERTEX\n10\n0\n20\n0\n30\n0\n\
0\nVERTEX\n10\n1\n20\n0\n30\n0\n\
0\nVERTEX\n10\n0\n20\n1\n30\n0\n\
0\nVERTEX\n10\n1\n20\n1\n30\n1\n\
0\nSEQEND\n\
0\nSPLINE\n8\n0\n70\n8\n71\n2\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n10\n0\n20\n0\n30\n0\n10\n5\n20\n10\n30\n0\n10\n10\n20\n0\n30\n0\n\
0\nSPLINE\n8\n0\n70\n4\n71\n2\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n41\n1\n41\n0.70710678\n41\n1\n10\n0\n20\n0\n30\n0\n10\n5\n20\n5\n30\n0\n10\n5\n20\n0\n30\n0\n\
0\nSPLINE\n8\n0\n70\n8\n71\n3\n11\n0\n21\n0\n31\n0\n11\n3\n21\n4\n31\n0\n11\n6\n21\n2\n31\n0\n11\n10\n21\n5\n31\n0\n\
0\n3DFACE\n8\n0\n70\n4\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n12\n1\n22\n1\n32\n0\n13\n0\n23\n1\n33\n1\n\
0\n3DFACE\n8\n0\n70\n0\n10\n0\n20\n0\n30\n0\n11\n2\n21\n0\n31\n0\n12\n2\n22\n2\n32\n0\n\
0\nSOLID\n8\n0\n30\n1.0\n10\n0\n20\n0\n11\n2\n21\n0\n12\n0\n22\n2\n13\n2\n23\n2\n\
0\nTRACE\n8\n0\n30\n0.0\n10\n0\n20\n0\n11\n1\n21\n0\n12\n0\n22\n1\n13\n1\n23\n1\n\
0\nTEXT\n8\n0\n10\n1\n20\n2\n30\n0\n40\n2.5\n50\n30\n1\nAngle 45%%d %%p0.1 %%c10\n\
0\nMTEXT\n8\n0\n10\n5\n20\n6\n30\n0\n40\n3.0\n41\n20.0\n71\n1\n3\nLine1\\P\n1\nLine2\n11\n0\n21\n1\n31\n0\n\
";
        let data = wrap_ascii(&header, tables, "", entities);
        let decoded = decode_dxf(&data);
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|l| DxfLossCode::EntitiesPending.matches(l)),
            "{ver} had unexpected EntitiesPending: {:?}",
            decoded.report().losses
        );
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|l| DxfLossCode::EntityDegenerate.matches(l)),
            "{ver} had unexpected EntityDegenerate: {:?}",
            decoded.report().losses
        );
        let ir = decoded.ir();
        assert_valid_ir(ir);

        // Verify curve geometry variety.
        assert!(ir.geometry.curves.iter().any(|c| matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        )));
        assert!(ir.geometry.curves.iter().any(|c| matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
        )));
        assert!(ir.geometry.curves.iter().any(|c| matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
        )));
        assert!(ir.geometry.curves.iter().any(|c| matches!(
            c.geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
        )));

        // Verify meshes (polyface, polygon, 2x 3DFACE, SOLID, TRACE = 6 tessellations).
        assert_eq!(ir.model.tessellations.len(), 6, "{ver} tessellations");
        for tess in &ir.model.tessellations {
            assert!(!tess.triangles().is_empty());
        }

        // Verify SOLID bowtie vertex order: perimeter 0->1->3->2 should yield 2 tris on unit square.
        let solid = ir
            .model
            .tessellations
            .iter()
            .find(|t| match &t.of {
                cadmpeg_ir::tessellation::Meshed::Definition { name, .. } => {
                    name.as_ref()
                        .map(cadmpeg_core::text::NonBlankString::as_str)
                        == Some("SOLID")
                }
                _ => false,
            })
            .expect("SOLID tessellation");
        let vertices = solid.vertices();
        let triangles = solid.triangles();
        assert_eq!(vertices.len(), 4);
        assert_eq!(triangles.len(), 2);
        // Diagonal check: vertices in perimeter order (0,0),(2,0),(2,2),(0,2)
        assert!((vertices[2].get().x - 2.0).abs() < 1e-9);
        assert!((vertices[2].get().y - 2.0).abs() < 1e-9);

        // Verify layers visibility (off and frozen layers hidden).
        let find_vis = |name: &str| {
            ir.model
                .presentation_layers
                .iter()
                .find(|l| l.name == name)
                .and_then(|l| l.visible)
        };
        assert_eq!(find_vis("WALLS"), Some(true));
        assert_eq!(find_vis("HIDDEN_OFF"), Some(false));
        assert_eq!(find_vis("FROZEN"), Some(false));

        // Verify true color appearance #ff7f00 (16744192 = 0xFF7F00) resolved.
        assert!(ir
            .model
            .appearances
            .iter()
            .any(|a| a.name.as_deref() == Some("#ff7f00")));

        // Verify TEXT and MTEXT PMI annotations.
        assert_eq!(ir.model.pmi.len(), 2);
        let texts: Vec<_> = ir
            .model
            .pmi
            .iter()
            .filter_map(|p| match &p.definition {
                PmiDefinition::Presentation(pres) => {
                    assert_eq!(pres.form, Some(PresentationForm::Note));
                    pres.text.as_deref()
                }
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"Angle 45\u{00B0} \u{00B1}0.1 \u{2205}10"));
        assert!(texts.contains(&"Line1\nLine2"));
    }
}

#[test]
fn fit_point_spline_interpolates_every_fit_point() {
    let pts = [
        [0.0, 0.0, 0.0],
        [3.0, 4.0, 0.0],
        [6.0, 2.0, 0.0],
        [10.0, 5.0, 0.0],
    ];
    let nurbs = crate::spline::interpolate_fit_points(&pts).expect("cubic fit spline");
    let start = crate::spline::evaluate_nurbs_point(&nurbs, 0.0).expect("start point");
    let end = crate::spline::evaluate_nurbs_point(&nurbs, 1.0).expect("end point");
    assert!((start[0] - 0.0).abs() < 1e-9 && (start[1] - 0.0).abs() < 1e-9);
    assert!((end[0] - 10.0).abs() < 1e-9 && (end[1] - 5.0).abs() < 1e-9);
    assert_eq!(nurbs.pole_rows().count(), 6);
}

#[test]
fn lowers_blocks_nested_inserts_arrays_reflections_and_guards_cycles() {
    let header = "9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n1\n";
    let blocks = "\
0\nBLOCK\n8\n0\n2\nLEAF\n70\n0\n10\n1\n20\n2\n30\n0\n\
0\nLINE\n8\n0\n10\n1\n20\n2\n30\n0\n11\n3\n21\n2\n31\n0\n\
0\nENDBLK\n\
0\nBLOCK\n8\n0\n2\nPARENT\n70\n0\n10\n0\n20\n0\n30\n0\n\
0\nINSERT\n8\n0\n2\nLEAF\n10\n5\n20\n0\n30\n0\n41\n-1\n42\n2\n43\n1\n50\n90\n\
0\nENDBLK\n\
0\nBLOCK\n8\n0\n2\nCYC_A\n70\n0\n10\n0\n20\n0\n30\n0\n\
0\nINSERT\n8\n0\n2\nCYC_B\n10\n0\n20\n0\n30\n0\n\
0\nENDBLK\n\
0\nBLOCK\n8\n0\n2\nCYC_B\n70\n0\n10\n0\n20\n0\n30\n0\n\
0\nINSERT\n8\n0\n2\nCYC_A\n10\n0\n20\n0\n30\n0\n\
0\nENDBLK\n";
    let entities = "\
0\nINSERT\n8\n0\n2\nPARENT\n10\n10\n20\n20\n30\n0\n70\n2\n71\n3\n44\n10\n45\n5\n\
0\nINSERT\n8\n0\n2\nMISSING_BLK\n10\n0\n20\n0\n30\n0\n\
0\nINSERT\n8\n0\n2\nCYC_A\n10\n0\n20\n0\n30\n0\n";
    let data = wrap_ascii(header, "", blocks, entities);
    let decoded = decode_dxf(&data);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::BlockReferenceInvalid.matches(l)));
    // 1 (LEAF in PARENT) + 6 (2x3 array of PARENT) + 1 (root->CYC_A) = 8;
    // both cyclic edges (CYC_A->CYC_B and CYC_B->CYC_A) are skipped by reachability guard.
    assert_eq!(ir.model.occurrences.len(), 8);
    // Inches ($INSUNITS=1) => 25.4 mm/unit.
    let source = ir.source.as_ref().unwrap();
    assert_eq!(
        source
            .attributes
            .get("dxf.canonical_unit")
            .map(String::as_str),
        Some("in")
    );
}

#[test]
fn decodes_legacy_codepages_and_preserves_utf8_for_ac1021_plus() {
    // Direct table check across aliases.
    assert_eq!(
        DxfCodepage::resolve(false, Some("cp1252"))
            .decode(b"Caf\xE9")
            .0,
        "Caf\u{00E9}"
    );
    assert_eq!(
        DxfCodepage::resolve(false, Some("ANSI_1251"))
            .decode(b"\xCF\xF0\xE8\xE2\xE5\xF2")
            .0,
        "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}"
    );
    assert_eq!(
        DxfCodepage::resolve(false, Some("DOS866"))
            .decode(b"\x8F\xE0\xA8\xA2\xA5\xE2")
            .0,
        "\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}"
    );
    assert_eq!(
        DxfCodepage::resolve(false, Some("ISO8859-15"))
            .decode(b"\xA4")
            .0,
        "\u{20AC}"
    );

    // Full AC1015 ASCII DXF with ANSI_1251 non-ASCII layer and TEXT string.
    let mut raw = Vec::new();
    raw.extend_from_slice(
        b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$DWGCODEPAGE\n3\nANSI_1251\n0\nENDSEC\n",
    );
    raw.extend_from_slice(b"0\nSECTION\n2\nTABLES\n0\nTABLE\n2\nLAYER\n0\nLAYER\n2\n");
    raw.extend_from_slice(b"\xD1\xEB\xEE\xE91"); // "Слой1" in Windows-1251
    raw.extend_from_slice(b"\n70\n0\n62\n7\n0\nENDTAB\n0\nENDSEC\n");
    raw.extend_from_slice(b"0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n");
    raw.extend_from_slice(b"\xD1\xEB\xEE\xE91");
    raw.extend_from_slice(b"\n10\n0\n20\n0\n40\n2\n1\n");
    raw.extend_from_slice(b"\xCF\xF0\xE8\xE2\xE5\xF2"); // "Привет" in Windows-1251
    raw.extend_from_slice(b"\n0\nENDSEC\n0\nEOF\n");

    let decoded = decode_dxf(&raw);
    assert_valid_ir(decoded.ir());
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|l| DxfLossCode::MetadataUnreadable.matches(l)),
        "legacy codepage should not emit MetadataUnreadable: {:?}",
        decoded.report().losses
    );
    assert!(decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .any(|l| l.name == "\u{0421}\u{043B}\u{043E}\u{0439}1"));
    assert!(decoded.ir().model.pmi.iter().any(|p| match &p.definition {
        PmiDefinition::Presentation(pres) => {
            pres.text.as_deref() == Some("\u{041F}\u{0440}\u{0438}\u{0432}\u{0435}\u{0442}")
        }
        _ => false,
    }));

    // Binary AC1012 DXF with ANSI_1252 string ("Café").
    let mut bin = Vec::from(*BINARY_SENTINEL);
    for (c, s) in [
        (0, b"SECTION".as_slice()),
        (2, b"HEADER".as_slice()),
        (9, b"$ACADVER".as_slice()),
        (1, b"AC1012".as_slice()),
        (9, b"$DWGCODEPAGE".as_slice()),
        (3, b"ANSI_1252".as_slice()),
        (0, b"ENDSEC".as_slice()),
        (0, b"SECTION".as_slice()),
        (2, b"ENTITIES".as_slice()),
        (0, b"TEXT".as_slice()),
        (8, b"0".as_slice()),
        (1, b"Caf\xE9".as_slice()),
        (0, b"ENDSEC".as_slice()),
        (0, b"EOF".as_slice()),
    ] {
        push_bin_code(&mut bin, true, c);
        push_bin_bytes(&mut bin, s);
    }
    let decoded_bin = decode_dxf(&bin);
    assert_valid_ir(decoded_bin.ir());
    assert!(decoded_bin
        .ir()
        .model
        .pmi
        .iter()
        .any(|p| match &p.definition {
            PmiDefinition::Presentation(pres) => pres.text.as_deref() == Some("Caf\u{00E9}"),
            _ => false,
        }));

    // AC1021+ preserves UTF-8 verbatim.
    let utf8_dxf = wrap_ascii(
        "9\n$ACADVER\n1\nAC1021\n9\n$DWGCODEPAGE\n3\nANSI_1252\n",
        "",
        "",
        "0\nTEXT\n8\n0\n10\n0\n20\n0\n40\n2\n1\nCaf\u{00E9} \u{03B1}\n",
    );
    let decoded_utf8 = decode_dxf(&utf8_dxf);
    assert_valid_ir(decoded_utf8.ir());
    assert!(decoded_utf8
        .ir()
        .model
        .pmi
        .iter()
        .any(|p| match &p.definition {
            PmiDefinition::Presentation(pres) =>
                pres.text.as_deref() == Some("Caf\u{00E9} \u{03B1}"),
            _ => false,
        }));

    // Unsupported multi-byte codepage with non-ASCII bytes emits CodepageUnsupported.
    let mut unsup = Vec::new();
    unsup.extend_from_slice(
        b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$DWGCODEPAGE\n3\nDOS932\n0\nENDSEC\n\
          0\nSECTION\n2\nENTITIES\n0\nTEXT\n8\n0\n10\n0\n20\n0\n40\n2\n1\n\x82\xA0\n0\nENDSEC\n0\nEOF\n",
    );
    let decoded_unsup = decode_dxf(&unsup);
    assert!(decoded_unsup
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::CodepageUnsupported.matches(l)));
}

#[test]
fn reports_degenerate_normal_and_unlowered_entities_honestly() {
    let data = wrap_ascii(
        "9\n$ACADVER\n1\nAC1032\n",
        "",
        "",
        "0\nCIRCLE\n8\n0\n10\n0\n20\n0\n30\n0\n40\n5\n210\n0\n220\n0\n230\n0\n\
         0\nWIPEOUT\n8\n0\n\
         0\nACAD_TABLE\n8\n0\n",
    );
    let decoded = decode_dxf(&data);
    assert_valid_ir(decoded.ir());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntityDegenerate.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| DxfLossCode::EntitiesPending.matches(l)));
}

#[test]
fn insunits_and_measurement_fallback_scale_coordinates() {
    let data = wrap_ascii(
        "9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n0\n9\n$MEASUREMENT\n70\n0\n",
        "",
        "",
        "0\nLINE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n1\n21\n0\n31\n0\n",
    );
    let decoded = decode_dxf(&data);
    let ir = decoded.ir();
    assert_valid_ir(ir);
    let max_x = ir
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().x)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((max_x - 25.4).abs() < 1e-9, "expected 25.4 mm, got {max_x}");
}

#[test]
fn a_concave_face_quad_is_cut_inside_its_outline() {
    let entities = "0\n3DFACE\n8\n0\n10\n0\n20\n0\n30\n0\n11\n1\n21\n1\n31\n0\n\
                    12\n2\n22\n0\n32\n0\n13\n1\n23\n3\n33\n0\n";
    let decoded = decode_dxf(&wrap_ascii("", "", "", entities));
    let [face] = decoded.ir().model.tessellations.as_slice() else {
        panic!("one mesh: {:?}", decoded.ir().model.tessellations);
    };

    let triangles = face.triangles();

    assert_eq!(triangles.len(), 2);
    assert!(
        triangles.iter().all(|triangle| triangle.contains(&1)),
        "{triangles:?}"
    );
}
