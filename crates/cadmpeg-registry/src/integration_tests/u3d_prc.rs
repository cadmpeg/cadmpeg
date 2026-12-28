// SPDX-License-Identifier: Apache-2.0
//! Registry-level disambiguation tests verifying that `U3dCodec` and `PrcCodec`
//! never collide on standalone `.u3d`, standalone `.prc`, U3D-only 3D PDF,
//! PRC-only 3D PDF, or ordinary 2D PDF inputs.

use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;

use crate::{
    forced_input, resolve_and_inspect_with, ForcedInput, InputCatalog, InspectError, Inspected,
    ResolveSourceError,
};

fn build_minimal_u3d() -> Vec<u8> {
    let mut out = Vec::with_capacity(36);
    out.extend_from_slice(b"U3D\0");
    out.extend_from_slice(&24_u32.to_le_bytes()); // data_size
    out.extend_from_slice(&0_u32.to_le_bytes()); // meta_size
    out.extend_from_slice(&0_i16.to_le_bytes()); // major
    out.extend_from_slice(&0_i16.to_le_bytes()); // minor
    out.extend_from_slice(&0_u32.to_le_bytes()); // profile
    out.extend_from_slice(&36_u32.to_le_bytes()); // declaration_size
    out.extend_from_slice(&36_u64.to_le_bytes()); // file_size
    out.extend_from_slice(&106_u32.to_le_bytes()); // UTF-8
    out
}

fn build_minimal_prc() -> Vec<u8> {
    // Valid global PRC FileHeader (47 fixed + 1 FileStructure with 6 offsets =
    // 47 + 48 + 12 = 107 bytes header, followed by 47-byte FileStructureHeader
    // and minimal ModelFileData).
    let mut fs_header = Vec::with_capacity(47);
    fs_header.extend_from_slice(b"PRC");
    fs_header.extend_from_slice(&8137_u32.to_le_bytes());
    fs_header.extend_from_slice(&8137_u32.to_le_bytes());
    fs_header.extend_from_slice(&[0_u8; 32]);
    fs_header.extend_from_slice(&0_u32.to_le_bytes()); // 0 uncompressed files

    let header_len: u32 = 47 + 48 + 12;
    let fs_header_off = header_len;
    let after_fs_header = fs_header_off + u32::try_from(fs_header.len()).unwrap();
    let mf_bytes: &[u8] = &[0x78, 0x9c, 0x03, 0x00, 0x00, 0x00, 0x00, 0x01];
    let file_size = after_fs_header + u32::try_from(mf_bytes.len()).unwrap();

    let mut out = Vec::with_capacity(usize::try_from(file_size).unwrap());
    out.extend_from_slice(b"PRC");
    out.extend_from_slice(&8137_u32.to_le_bytes());
    out.extend_from_slice(&8137_u32.to_le_bytes());
    out.extend_from_slice(&[0_u8; 32]);
    out.extend_from_slice(&1_u32.to_le_bytes()); // 1 file structure
    out.extend_from_slice(&[0_u8; 16]); // fs uuid
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    out.extend_from_slice(&6_u32.to_le_bytes()); // 6 offsets
    out.extend_from_slice(&fs_header_off.to_le_bytes());
    for _ in 0..5 {
        out.extend_from_slice(&after_fs_header.to_le_bytes());
    }
    out.extend_from_slice(&after_fs_header.to_le_bytes()); // model_file_offset
    out.extend_from_slice(&file_size.to_le_bytes()); // file_size
    out.extend_from_slice(&0_u32.to_le_bytes()); // 0 uncompressed files
    out.extend_from_slice(&fs_header);
    out.extend_from_slice(mf_bytes);
    out
}

fn wrap_3d_pdf(subtype: &str, payload: &[u8]) -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n");
    pdf.extend_from_slice(
        format!(
            "1 0 obj\n<< /Type /3D /Subtype /{subtype} /Length {} >>\nstream\n",
            payload.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(payload);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}

fn wrap_embedded_file_pdf(payload: &[u8]) -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n");
    pdf.extend_from_slice(
        format!(
            "2 0 obj\n<< /Type /EmbeddedFile /Length {} >>\nstream\n",
            payload.len()
        )
        .as_bytes(),
    );
    pdf.extend_from_slice(payload);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}

fn inspect_bytes(bytes: &[u8], forced: Option<ForcedInput>) -> Result<Inspected, InspectError> {
    let catalog = InputCatalog::with_builtins();
    let mut cursor = Cursor::new(bytes.to_vec());
    resolve_and_inspect_with(&catalog, &mut cursor, forced, &InspectOptions::default())
}

#[test]
fn u3d_and_prc_resolve_unambiguously_for_standalone_and_3d_pdf_inputs() {
    let u3d = build_minimal_u3d();
    let prc = build_minimal_prc();

    let u3d_standalone = inspect_bytes(&u3d, None).expect("standalone U3D resolves");
    assert_eq!(u3d_standalone.format.as_str(), "u3d");
    assert_eq!(
        u3d_standalone
            .summary
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "u3d:stream"
    );

    let prc_standalone = inspect_bytes(&prc, None).expect("standalone PRC resolves");
    assert_eq!(prc_standalone.format.as_str(), "prc");
    assert_eq!(
        prc_standalone
            .summary
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "prc:stream"
    );

    let u3d_pdf = inspect_bytes(&wrap_3d_pdf("U3D", &u3d), None).expect("U3D 3D PDF resolves");
    assert_eq!(u3d_pdf.format.as_str(), "u3d");
    assert_eq!(
        u3d_pdf
            .summary
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "u3d:pdf-3d"
    );

    let prc_pdf = inspect_bytes(&wrap_3d_pdf("PRC", &prc), None).expect("PRC 3D PDF resolves");
    assert_eq!(prc_pdf.format.as_str(), "prc");
    assert_eq!(
        prc_pdf
            .summary
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "prc:pdf-3d"
    );

    let u3d_ef =
        inspect_bytes(&wrap_embedded_file_pdf(&u3d), None).expect("embedded-file U3D PDF resolves");
    assert_eq!(u3d_ef.format.as_str(), "u3d");

    let prc_ef =
        inspect_bytes(&wrap_embedded_file_pdf(&prc), None).expect("embedded-file PRC PDF resolves");
    assert_eq!(prc_ef.format.as_str(), "prc");
}

#[test]
fn ordinary_2d_pdf_is_unrecognized_by_both_u3d_and_prc() {
    let pdf_2d =
        b"%PDF-1.4\n1 0 obj\n<< /Length 14 >>\nstream\nBT /F1 12 Tf ET\nendstream\nendobj\n%%EOF\n";
    let err = inspect_bytes(pdf_2d, None).expect_err("2D PDF must not resolve");
    assert!(matches!(err, InspectError::Unrecognized), "{err:?}");
}

#[test]
fn hybrid_u3d_and_prc_pdf_reports_ambiguity_and_allows_forced_selection() {
    let u3d = build_minimal_u3d();
    let prc = build_minimal_prc();
    let mut hybrid = Vec::new();
    hybrid.extend_from_slice(b"%PDF-1.7\n");
    hybrid.extend_from_slice(
        format!(
            "1 0 obj\n<< /Type /3D /Subtype /PRC /Length {} >>\nstream\n",
            prc.len()
        )
        .as_bytes(),
    );
    hybrid.extend_from_slice(&prc);
    hybrid.extend_from_slice(b"\nendstream\nendobj\n");
    hybrid.extend_from_slice(
        format!(
            "2 0 obj\n<< /Type /3D /Subtype /U3D /Length {} >>\nstream\n",
            u3d.len()
        )
        .as_bytes(),
    );
    hybrid.extend_from_slice(&u3d);
    hybrid.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");

    let err = inspect_bytes(&hybrid, None).expect_err("hybrid PDF must report ambiguity");
    let InspectError::Unresolved(ResolveSourceError::Ambiguous(tie)) = err else {
        panic!("expected Ambiguous, got {err:?}");
    };
    let candidates: Vec<&str> = tie
        .candidates()
        .iter()
        .copied()
        .map(cadmpeg_ir::ids::FormatId::as_str)
        .collect();
    assert!(
        candidates.contains(&"prc") && candidates.contains(&"u3d"),
        "{candidates:?}"
    );

    let u3d_forced = forced_input("u3d")
        .expect("u3d forced lookup")
        .expect("u3d registered");
    let forced_u3d = inspect_bytes(&hybrid, Some(u3d_forced)).expect("forced u3d succeeds");
    assert_eq!(forced_u3d.format.as_str(), "u3d");
    let prc_forced = forced_input("prc")
        .expect("prc forced lookup")
        .expect("prc registered");
    let forced_prc = inspect_bytes(&hybrid, Some(prc_forced)).expect("forced prc succeeds");
    assert_eq!(forced_prc.format.as_str(), "prc");
}
