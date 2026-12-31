// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `cadmpeg-pdf` covering xref tables/streams/hybrid/chains,
//! object streams, indirect lengths, filters/predictors, empty-password decryption,
//! multi-page 3D/RichMedia/name-tree extraction, views, attachments, and bounds.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::views::ViewProjection;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::crypto::{md5_parts, rc4_apply, rc4_transform, AesKey};
use crate::decrypt::revision6_hash;
use crate::xref::XrefTable;
use crate::{
    detect_pdf, extract_3d_document, Pdf3dView, PdfClipStyle, PdfDiagnosticKind, PdfError,
    PdfFaceColor, PdfLightingScheme, PdfRenderModeKind, PdfScaleBinding, StreamEmbedding,
    StreamLinkStatus, Target3dFormat,
};

const PASSWORD_PADDING: [u8; 32] = [
    0x28, 0xbf, 0x4e, 0x5e, 0x4e, 0x75, 0x8a, 0x41, 0x64, 0x00, 0x4e, 0x56, 0xff, 0xfa, 0x01, 0x08,
    0x2e, 0x2e, 0x00, 0xb6, 0xd0, 0x68, 0x3e, 0x80, 0x2f, 0x0c, 0xa9, 0xfe, 0x64, 0x53, 0x69, 0x7a,
];

fn zlib(data: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(data).unwrap();
    enc.finish().unwrap()
}

fn synthetic_prc(tag: &[u8]) -> Vec<u8> {
    let mut out = b"PRC\x01\x20\x00\x00\x01\x20\x00\x00".to_vec();
    out.extend_from_slice(tag);
    while out.len() < 48 {
        out.push(0);
    }
    out
}

fn is_prc(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PRC")
}

fn is_u3d(bytes: &[u8]) -> bool {
    bytes.starts_with(b"U3D\0")
}

fn hex_upper(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, b| {
        write!(hex, "{b:02X}").unwrap();
        hex
    })
}

fn assemble_with_xref(objects: &[(u32, Vec<u8>)], root_obj: u32, extra_trailer: &str) -> Vec<u8> {
    let mut pdf = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let max_obj = objects.iter().map(|(id, _)| *id).max().unwrap_or(0);
    let mut offsets = vec![0_usize; usize::try_from(max_obj + 1).unwrap()];
    for (id, body) in objects {
        offsets[usize::try_from(*id).unwrap()] = pdf.len();
        pdf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        pdf.extend_from_slice(body);
        if !body.ends_with(b"\n") {
            pdf.push(b'\n');
        }
        pdf.extend_from_slice(b"endobj\n");
    }
    let xref_off = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", max_obj + 1).as_bytes());
    for id in 1..=max_obj {
        let off = offsets[usize::try_from(id).unwrap()];
        if off == 0 {
            pdf.extend_from_slice(b"0000000000 65535 f \n");
        } else {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
    }
    pdf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root {root_obj} 0 R {extra_trailer}>>\nstartxref\n{xref_off}\n%%EOF\n",
            max_obj + 1
        )
        .as_bytes(),
    );
    pdf
}

fn ascii_hex_encode(data: &[u8]) -> Vec<u8> {
    let mut out = hex_upper(data).into_bytes();
    out.push(b'>');
    out
}

fn stream_obj(dict_entries: &str, body: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict_entries} /Length {} >>\nstream\n", body.len()).into_bytes();
    out.extend_from_slice(body);
    out.extend_from_slice(b"\nendstream");
    out
}

#[test]
fn decodes_filter_chain_and_indirect_length_and_reports_unknown_filter() {
    let prc = synthetic_prc(b"chain-test");
    let compressed = zlib(&prc);
    let hex_wrapped = ascii_hex_encode(&compressed);

    let objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            b"<< /Type /Page /Parent 2 0 R /Annots [4 0 R 5 0 R] >>".to_vec(),
        ),
        (4, b"<< /Type /Annot /Subtype /3D /3DD 6 0 R >>".to_vec()),
        (5, b"<< /Type /Annot /Subtype /3D /3DD 7 0 R >>".to_vec()),
        (6, {
            let mut out = b"<< /Type /3D /Subtype /PRC /Filter [/ASCIIHexDecode /FlateDecode] /Length 8 0 R >>\nstream\n".to_vec();
            out.extend_from_slice(&hex_wrapped);
            out.extend_from_slice(b"\nendstream");
            out
        }),
        (
            7,
            stream_obj("/Type /3D /Subtype /PRC /Filter /MysteryCodec", b"junk"),
        ),
        (8, format!("{}", hex_wrapped.len()).into_bytes()),
    ];
    let pdf = assemble_with_xref(&objects, 1, "");
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let ext = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, is_u3d).unwrap();
    assert_eq!(ext.streams.len(), 1);
    assert_eq!(ext.streams[0].payload.window(), prc.as_slice());
    assert_eq!(
        ext.streams[0].filters,
        vec!["ASCIIHexDecode", "FlateDecode"]
    );
    assert!(ext
        .diagnostics
        .iter()
        .any(|d| d.kind == PdfDiagnosticKind::StreamFilterUnsupported
            && d.message.contains("MysteryCodec")));
    ctx.finish_session().unwrap();
}

#[test]
fn decodes_xref_stream_with_png_up_predictor_and_object_stream() {
    let prc = synthetic_prc(b"objstm-xrefstm");
    let compressed_prc = zlib(&prc);

    // Object stream containing objects 1 (Catalog), 2 (Pages), 3 (Page), 4 (Annot).
    let o1 = b"<< /Type /Catalog /Pages 2 0 R >>";
    let o2 = b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
    let o3 = b"<< /Type /Page /Parent 2 0 R /Annots [4 0 R] >>";
    let o4 = b"<< /Type /Annot /Subtype /3D /3DD 5 0 R >>";
    let mut header = String::new();
    let mut body = Vec::new();
    for (id, bytes) in [(1, o1.as_slice()), (2, o2), (3, o3), (4, o4)] {
        write!(header, "{id} {} ", body.len()).unwrap();
        body.extend_from_slice(bytes);
        body.push(b'\n');
    }
    let first = header.len();
    let mut objstm_plain = header.into_bytes();
    objstm_plain.extend_from_slice(&body);
    let objstm_z = zlib(&objstm_plain);

    let mut pdf = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let off5 = pdf.len();
    pdf.extend_from_slice(b"5 0 obj\n");
    pdf.extend_from_slice(&stream_obj(
        "/Type /3D /Subtype /PRC /Filter /FlateDecode",
        &compressed_prc,
    ));
    pdf.extend_from_slice(b"\nendobj\n");

    let off6 = pdf.len();
    pdf.extend_from_slice(b"6 0 obj\n");
    pdf.extend_from_slice(&stream_obj(
        &format!("/Type /ObjStm /N 4 /First {first} /Filter /FlateDecode"),
        &objstm_z,
    ));
    pdf.extend_from_slice(b"\nendobj\n");

    let xref_off = pdf.len();
    // 8 entries: 0=free, 1..4=compressed in obj 6, 5=in-use, 6=in-use, 7=in-use (XRef itself).
    // W = [1, 4, 1], PNG Up predictor (12), Columns = 6.
    let rows: [[u8; 6]; 8] = [
        [0, 0, 0, 0, 0, 255],
        [2, 0, 0, 0, 6, 0],
        [2, 0, 0, 0, 6, 1],
        [2, 0, 0, 0, 6, 2],
        [2, 0, 0, 0, 6, 3],
        [
            1,
            u8::try_from((off5 >> 24) & 0xff).unwrap(),
            u8::try_from((off5 >> 16) & 0xff).unwrap(),
            u8::try_from((off5 >> 8) & 0xff).unwrap(),
            u8::try_from(off5 & 0xff).unwrap(),
            0,
        ],
        [
            1,
            u8::try_from((off6 >> 24) & 0xff).unwrap(),
            u8::try_from((off6 >> 16) & 0xff).unwrap(),
            u8::try_from((off6 >> 8) & 0xff).unwrap(),
            u8::try_from(off6 & 0xff).unwrap(),
            0,
        ],
        [
            1,
            u8::try_from((xref_off >> 24) & 0xff).unwrap(),
            u8::try_from((xref_off >> 16) & 0xff).unwrap(),
            u8::try_from((xref_off >> 8) & 0xff).unwrap(),
            u8::try_from(xref_off & 0xff).unwrap(),
            0,
        ],
    ];
    let mut encoded = Vec::with_capacity(8 * 7);
    let mut prev = [0_u8; 6];
    for row in rows {
        encoded.push(2); // PNG Up
        for i in 0..6 {
            encoded.push(row[i].wrapping_sub(prev[i]));
        }
        prev = row;
    }
    let xref_z = zlib(&encoded);
    pdf.extend_from_slice(b"7 0 obj\n");
    pdf.extend_from_slice(&stream_obj(
        "/Type /XRef /Size 8 /Root 1 0 R /W [1 4 1] /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 6 >>",
        &xref_z,
    ));
    pdf.extend_from_slice(format!("\nendobj\nstartxref\n{xref_off}\n%%EOF\n").as_bytes());

    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    assert_eq!(
        detect_pdf(&ctx, root, Target3dFormat::Prc, is_prc).unwrap(),
        Confidence::High
    );
    let ext = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, is_u3d).unwrap();
    assert_eq!(ext.streams.len(), 1);
    assert_eq!(ext.streams[0].payload.window(), prc.as_slice());
    assert_eq!(ext.annotations.len(), 1);
    assert_eq!(
        ext.annotations[0].stream_status,
        StreamLinkStatus::Readable((5, 0))
    );
    ctx.finish_session().unwrap();
}

#[test]
fn recovers_from_damaged_xref_and_resolves_prev_update_chain() {
    let prc_old = synthetic_prc(b"old-rev");
    let prc_new = synthetic_prc(b"new-rev");

    // Build initial PDF, then append an incremental update overriding obj 4.
    let base_objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            b"<< /Type /Page /Parent 2 0 R /Annots [5 0 R] >>".to_vec(),
        ),
        (4, stream_obj("/Type /3D /Subtype /PRC", &prc_old)),
        (5, b"<< /Type /Annot /Subtype /3D /3DD 4 0 R >>".to_vec()),
    ];
    let mut pdf = assemble_with_xref(&base_objects, 1, "");
    let prev_xref = String::from_utf8_lossy(&pdf)
        .rsplit("startxref\n")
        .next()
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .parse::<usize>()
        .unwrap();

    let new4_off = pdf.len();
    pdf.extend_from_slice(b"4 0 obj\n");
    pdf.extend_from_slice(&stream_obj("/Type /3D /Subtype /PRC", &prc_new));
    pdf.extend_from_slice(b"\nendobj\n");
    let xref2_off = pdf.len();
    pdf.extend_from_slice(
        format!(
            "xref\n4 1\n{new4_off:010} 00000 n \ntrailer\n<< /Size 6 /Root 1 0 R /Prev {prev_xref} >>\nstartxref\n{xref2_off}\n%%EOF\n"
        )
        .as_bytes(),
    );

    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let ext = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, is_u3d).unwrap();
    assert_eq!(ext.streams.len(), 1);
    assert_eq!(ext.streams[0].payload.window(), prc_new.as_slice());

    // Now corrupt startxref to trigger scan rebuild.
    let mut damaged = pdf.clone();
    let marker = damaged.windows(9).rposition(|w| w == b"startxref").unwrap();
    damaged.truncate(marker);
    let arena2 = DecodeArena::new();
    let (ctx2, root2) =
        DecodeContext::from_root_bytes(&damaged, &arena2, &DecodePolicy::default()).unwrap();
    let ext2 = extract_3d_document(&ctx2, root2, Target3dFormat::Prc, is_prc, is_u3d).unwrap();
    assert_eq!(ext2.streams.len(), 1);
    assert_eq!(ext2.streams[0].payload.window(), prc_new.as_slice());
    assert!(ext2
        .diagnostics
        .iter()
        .any(|d| d.kind == PdfDiagnosticKind::XrefRebuilt));
    ctx.finish_session().unwrap();
    ctx2.finish_session().unwrap();
}

#[test]
fn decrypts_rc4_128_and_aes256_r6_empty_password_and_refuses_real_password() {
    let prc = synthetic_prc(b"secret-empty-pw");
    let file_id = b"\x10\x20\x30\x40\x50\x60\x70\x80\x90\xa0\xb0\xc0\xd0\xe0\xf0\x01";

    // RC4-128 V=2 R=3 with empty user password.
    let owner = [0x33_u8; 32];
    let p_bits = u32::MAX;
    let mut fkey = md5_parts(&[&PASSWORD_PADDING, &owner, &p_bits.to_le_bytes(), file_id]);
    for _ in 0..50 {
        fkey = crate::crypto::md5(&fkey);
    }
    let mut u_val = md5_parts(&[&PASSWORD_PADDING, file_id]);
    rc4_apply(&fkey, &mut u_val);
    for i in 1_u8..=19 {
        let mut tk = fkey;
        for b in &mut tk {
            *b ^= i;
        }
        rc4_apply(&tk, &mut u_val);
    }
    let mut u_full = u_val.to_vec();
    u_full.extend_from_slice(&[0_u8; 16]);
    let obj_key = md5_parts(&[&fkey, &4_u32.to_le_bytes()[..3], &0_u32.to_le_bytes()[..2]]);
    let enc_prc = rc4_transform(&obj_key, &zlib(&prc));
    let enc_name_key = md5_parts(&[&fkey, &5_u32.to_le_bytes()[..3], &0_u32.to_le_bytes()[..2]]);
    let enc_title = rc4_transform(&enc_name_key, b"EncryptedPage");
    let enc_dict = format!(
        "<< /Filter /Standard /V 2 /R 3 /Length 128 /P -1 /O <{}> /U <{}> >>",
        hex_upper(&owner),
        hex_upper(&u_full)
    );
    let objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [5 0 R] /Count 1 >>".to_vec()),
        (3, b"<< /Type /Annot /Subtype /3D /3DD 4 0 R >>".to_vec()),
        (
            4,
            stream_obj("/Type /3D /Subtype /PRC /Filter /FlateDecode", &enc_prc),
        ),
        (
            5,
            format!(
                "<< /Type /Page /Parent 2 0 R /Title <{}> /Annots [3 0 R] >>",
                hex_upper(&enc_title)
            )
            .into_bytes(),
        ),
        (6, enc_dict.into_bytes()),
    ];
    let pdf_rc4 = assemble_with_xref(
        &objects,
        1,
        &format!(
            "/Encrypt 6 0 R /ID [<{}> <{}>] ",
            hex_upper(file_id),
            hex_upper(file_id)
        ),
    );
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf_rc4, &arena, &DecodePolicy::default()).unwrap();
    let ext = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, is_u3d).unwrap();
    assert!(ext.encrypted);
    assert_eq!(ext.streams.len(), 1);
    assert_eq!(ext.streams[0].payload.window(), prc.as_slice());
    assert_eq!(ext.streams[0].page_title.as_deref(), Some("EncryptedPage"));
    ctx.finish_session().unwrap();

    // AES-256 V=5 R=6 with a non-empty password must return PasswordRequired.
    let real_pw = b"topsecret";
    let vs = [0xaa_u8; 8];
    let ks = [0xbb_u8; 8];
    let u_hash = revision6_hash(real_pw, &vs, None).unwrap();
    let mut u_r6 = Vec::new();
    u_r6.extend_from_slice(&u_hash);
    u_r6.extend_from_slice(&vs);
    u_r6.extend_from_slice(&ks);
    let inter = revision6_hash(real_pw, &ks, None).unwrap();
    let mut ue = [0x77_u8; 32];
    AesKey::new(&inter)
        .unwrap()
        .encrypt_cbc_nopad(&[0; 16], &mut ue);
    let r6_dict = format!(
        "<< /Filter /Standard /V 5 /R 6 /Length 256 /P -4 /O <{}> /U <{}> /UE <{}> /StmF /StdCF /StrF /StdCF /CF << /StdCF << /CFM /AESV3 /Length 32 >> >> >>",
        hex_upper(&[0; 48]),
        hex_upper(&u_r6),
        hex_upper(&ue)
    );
    let locked_objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec()),
        (3, r6_dict.into_bytes()),
    ];
    let locked_pdf = assemble_with_xref(&locked_objects, 1, "/Encrypt 3 0 R ");
    let arena_l = DecodeArena::new();
    let (ctx_l, root_l) =
        DecodeContext::from_root_bytes(&locked_pdf, &arena_l, &DecodePolicy::default()).unwrap();
    let Err(err) = extract_3d_document(&ctx_l, root_l, Target3dFormat::Prc, is_prc, is_u3d) else {
        panic!("password-protected PDF must refuse");
    };
    assert!(matches!(err, PdfError::PasswordRequired), "{err}");
    ctx_l.finish_session().unwrap();
}

#[test]
fn extracts_shared_3dref_richmedia_attachments_page_labels_and_full_views() {
    let prc_a = synthetic_prc(b"model-page-1");
    let prc_b = synthetic_prc(b"richmedia-page-2");
    let step_body = b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";

    let objects = vec![
        (
            1,
            b"<< /Type /Catalog /Pages 2 0 R /PageLabels << /Nums [0 << /S /r >> 1 << /S /D /P (P-) /St 5 >>] >> /Names << /EmbeddedFiles << /Kids [20 0 R] >> >> >>".to_vec(),
        ),
        (2, b"<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>".to_vec()),
        (
            3,
            b"<< /Type /Page /Parent 2 0 R /Title (Overview) /Annots [10 0 R 11 0 R] >>".to_vec(),
        ),
        (
            4,
            b"<< /Type /Page /Parent 2 0 R /Title (Detail) /Annots [12 0 R] >>".to_vec(),
        ),
        // Annotation 10 points directly to stream 13; annotation 11 shares it via /3DRef 14.
        (
            10,
            b"<< /Type /Annot /Subtype /3D /3DD 13 0 R /3DV 15 0 R /3DA << /A /PO /D /PC /TB true /NP false /Transparent true >> >>".to_vec(),
        ),
        (11, b"<< /Type /Annot /Subtype /3D /3DD 14 0 R >>".to_vec()),
        // RichMedia annotation on page 2.
        (
            12,
            b"<< /Type /Annot /Subtype /RichMedia /RichMediaContent << /Assets << /Names [(sub.prc) 18 0 R] >> >> /RichMediaSettings << /Activation << /Condition /PV /View 15 0 R >> >> >>".to_vec(),
        ),
        (
            13,
            stream_obj(
                "/Type /3D /Subtype /PRC /AN << /Subtype /Oscillating /PC -1 /TM 1.5 >>",
                &prc_a,
            ),
        ),
        (14, b"<< /Type /3DRef /3DD 13 0 R >>".to_vec()),
        (
            15,
            b"<< /Type /3DView /XN (Iso) /IN (ISO_INT) /U3DPath (Root/Cam) /MS /M /C2W [1 0 0 0 1 0 0 0 1 0 0 100] /CO 100 /P << /Subtype /P /FOV 45 /CS /ANF /PS /Min /OB /Max /N 1 /F 500 >> /BG << /Subtype /SC /C [0.9 0.95 1.0] /EA true >> /RM << /Subtype /SolidOutline /AC [0 0 0] /FC /BG /O 0.8 /CV 35 >> /LS << /Subtype /CAD >> /NR true /NA [16 0 R] /SA [17 0 R] >>".to_vec(),
        ),
        (
            16,
            b"<< /Type /3DNode /N (Bracket.1) /V false /O 0.25 /M [1 0 0 0 1 0 0 0 1 10 20 30] >>".to_vec(),
        ),
        (
            17,
            b"<< /Type /3DCrossSection /C [5 0 0] /O [null 90 0] /PO 0.4 /PC [1 0 0] /IV true /IC [0 1 0] >>".to_vec(),
        ),
        (
            18,
            b"<< /Type /Filespec /UF (sub.prc) /EF << /F 19 0 R >> >>".to_vec(),
        ),
        (19, stream_obj("/Type /EmbeddedFile /Subtype /model#2Fprc", &prc_b)),
        (20, b"<< /Names [(assembly.stp) 21 0 R] >>".to_vec()),
        (
            21,
            b"<< /Type /Filespec /UF (assembly.stp) /Desc (Companion export) /EF << /F 22 0 R >> >>".to_vec(),
        ),
        (
            22,
            stream_obj(
                "/Type /EmbeddedFile /Subtype /application#2Fstep /Params << /Size 62 >>",
                step_body,
            ),
        ),
    ];
    let pdf = assemble_with_xref(&objects, 1, "");
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let ext = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, is_u3d).unwrap();

    // Two distinct 3D models: shared stream 13 counted once (linked to both annots 10 and 11), plus RichMedia 19.
    assert_eq!(ext.streams.len(), 2);
    assert_eq!(ext.streams[0].object_id, Some((13, 0)));
    assert_eq!(ext.streams[0].annotation_ids, vec![(10, 0), (11, 0)]);
    assert_eq!(ext.streams[0].page_label.as_deref(), Some("i"));
    assert_eq!(ext.streams[0].page_title.as_deref(), Some("Overview"));
    assert_eq!(ext.streams[0].payload.window(), prc_a.as_slice());

    assert_eq!(ext.streams[1].object_id, Some((19, 0)));
    assert_eq!(ext.streams[1].embedding, StreamEmbedding::RichMedia);
    assert_eq!(ext.streams[1].page_label.as_deref(), Some("P-5"));
    assert_eq!(ext.streams[1].page_title.as_deref(), Some("Detail"));
    assert_eq!(ext.streams[1].payload.window(), prc_b.as_slice());

    // Attachment tagged as CAD companion without decoding.
    assert_eq!(ext.attachments.len(), 1);
    assert_eq!(ext.attachments[0].name, "assembly.stp");
    assert_eq!(ext.attachments[0].size, Some(62));
    assert!(ext.attachments[0].is_cad_companion);
    assert_eq!(
        ext.attachments[0].description.as_deref(),
        Some("Companion export")
    );

    // View details fully decoded.
    assert_eq!(ext.views.len(), 1);
    let view = &ext.views[0];
    assert!(view.is_default);
    assert_eq!(view.u3d_path.as_deref(), Some("Root/Cam"));
    let pd = view.projection_details.as_ref().unwrap();
    assert_eq!(pd.clip_style, Some(PdfClipStyle::AutoNearFar));
    assert_eq!(pd.perspective_scale, Some(PdfScaleBinding::Min));
    assert_eq!(pd.overall_binding, Some(PdfScaleBinding::Max));
    assert_eq!(
        view.background.as_ref().unwrap().color,
        Some([0.9, 0.95, 1.0])
    );
    let rm = view.render_mode.as_ref().unwrap();
    assert_eq!(rm.kind, PdfRenderModeKind::SolidOutline);
    assert_eq!(rm.face_color, Some(PdfFaceColor::Background));
    assert_eq!(view.lighting_scheme, Some(PdfLightingScheme::Cad));
    assert_eq!(
        view.animation_style.as_ref().unwrap().subtype,
        "Oscillating"
    );
    assert!(view.return_node_overrides);
    assert_eq!(view.nodes[0].node_name.as_deref(), Some("Bracket.1"));
    assert_eq!(view.nodes[0].visible, Some(false));
    assert_eq!(view.nodes[0].opacity, Some(0.25));
    assert_eq!(
        view.cross_sections[0].orientation,
        Some([None, Some(90.0), Some(0.0)])
    );
    // Normal X, turned 90 degrees about Y.
    let plane = view.cross_sections[0].to_section_plane().unwrap();
    let normal = plane.normal.as_raw();
    assert!(normal.x.abs() < 1e-12 && normal.y.abs() < 1e-12);
    assert!((normal.z + 1.0).abs() < 1e-12);
    ctx.finish_session().unwrap();
}

#[test]
fn detects_large_2d_pdf_as_no_without_scanning_payload() {
    // 4 MB image payload must be ignored via xref + page tree.
    let big_img = vec![0xab_u8; 4 * 1024 * 1024];
    let objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>".to_vec(),
        ),
        (4, stream_obj("/Subtype /Image /Type /XObject", &big_img)),
    ];
    let pdf = assemble_with_xref(&objects, 1, "");
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    assert_eq!(
        detect_pdf(&ctx, root, Target3dFormat::Prc, is_prc).unwrap(),
        Confidence::No
    );
    ctx.finish_session().unwrap();
}

type Payload = (Target3dFormat, &'static [u8], fn(&[u8]) -> bool);

const PAYLOADS: [Payload; 2] = [
    (Target3dFormat::Prc, b"PRC", is_prc),
    (Target3dFormat::U3d, b"U3D", is_u3d),
];

fn model_payload(target: Target3dFormat) -> Vec<u8> {
    match target {
        Target3dFormat::Prc => synthetic_prc(b"model"),
        Target3dFormat::U3d => b"U3D\0 synthetic model payload".to_vec(),
    }
}

fn page_objects(annots: &str, rest: Vec<(u32, Vec<u8>)>) -> Vec<u8> {
    let mut objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec()),
        (
            3,
            format!("<< /Type /Page /Parent 2 0 R /Annots [{annots}] >>").into_bytes(),
        ),
    ];
    objects.extend(rest);
    assemble_with_xref(&objects, 1, "")
}

fn annotation_pdf(target: Target3dFormat, subtype: &str, flate: bool) -> Vec<u8> {
    let payload = model_payload(target);
    let (filter, body) = if flate {
        (" /Filter /FlateDecode", zlib(&payload))
    } else {
        ("", payload)
    };
    page_objects(
        "4 0 R",
        vec![
            (4, b"<< /Type /Annot /Subtype /3D /3DD 5 0 R >>".to_vec()),
            (
                5,
                stream_obj(&format!("/Type /3D /Subtype /{subtype}{filter}"), &body),
            ),
        ],
    )
}

#[test]
fn extracts_raw_and_flate_annotation_streams_of_either_format() {
    for (target, subtype, matches) in PAYLOADS {
        let subtype = std::str::from_utf8(subtype).unwrap();
        for flate in [false, true] {
            let pdf = annotation_pdf(target, subtype, flate);
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
            assert_eq!(
                detect_pdf(&ctx, root, target, matches).unwrap(),
                Confidence::High
            );
            let doc = extract_3d_document(&ctx, root, target, matches, |_| false).unwrap();
            assert!(doc.diagnostics.is_empty(), "{:?}", doc.diagnostics);
            assert_eq!(doc.header.version, "1.7");
            assert_eq!(doc.streams.len(), 1);
            assert_eq!(doc.streams[0].embedding, StreamEmbedding::Annotation3d);
            assert_eq!(doc.streams[0].compressed, flate);
            assert_eq!(doc.streams[0].payload.window(), model_payload(target));
            ctx.finish_session().unwrap();
        }
    }
}

#[test]
fn rejects_2d_documents_and_documents_with_only_the_other_format() {
    let two_d = page_objects("", vec![(4, stream_obj("", b"BT /F1 12 Tf ET"))]);
    for (target, _, matches) in PAYLOADS {
        let (other, other_subtype) = match target {
            Target3dFormat::Prc => (Target3dFormat::U3d, "U3D"),
            Target3dFormat::U3d => (Target3dFormat::Prc, "PRC"),
        };
        for pdf in [two_d.clone(), annotation_pdf(other, other_subtype, false)] {
            let arena = DecodeArena::new();
            let (ctx, root) =
                DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
            assert_eq!(
                detect_pdf(&ctx, root, target, matches).unwrap(),
                Confidence::No
            );
            ctx.finish_session().unwrap();
        }
    }
}

#[test]
fn a_document_with_both_formats_yields_each_and_lists_the_other() {
    let pdf = page_objects(
        "4 0 R 6 0 R",
        vec![
            (4, b"<< /Type /Annot /Subtype /3D /3DD 5 0 R >>".to_vec()),
            (
                5,
                stream_obj(
                    "/Type /3D /Subtype /PRC",
                    &model_payload(Target3dFormat::Prc),
                ),
            ),
            (6, b"<< /Type /Annot /Subtype /3D /3DD 7 0 R >>".to_vec()),
            (
                7,
                stream_obj(
                    "/Type /3D /Subtype /U3D",
                    &model_payload(Target3dFormat::U3d),
                ),
            ),
        ],
    );
    for (target, _, matches) in PAYLOADS {
        let other_matches = match target {
            Target3dFormat::Prc => is_u3d,
            Target3dFormat::U3d => is_prc,
        };
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        assert_eq!(
            detect_pdf(&ctx, root, target, matches).unwrap(),
            Confidence::High
        );
        let doc = extract_3d_document(&ctx, root, target, matches, other_matches).unwrap();
        assert_eq!(doc.streams.len(), 1);
        assert_eq!(doc.streams[0].payload.window(), model_payload(target));
        assert_eq!(doc.unsupported_streams.len(), 1);
        ctx.finish_session().unwrap();
    }
}

#[test]
fn extracts_an_embedded_file_stream_without_annotation_or_xref() {
    for (target, _, matches) in PAYLOADS {
        let payload = model_payload(target);
        let mut pdf = b"%PDF-1.7\n5 0 obj\n".to_vec();
        pdf.extend(stream_obj(
            "/Type /EmbeddedFile /Filter /FlateDecode",
            &zlib(&payload),
        ));
        pdf.extend_from_slice(b"\nendobj\n%%EOF\n");
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
        assert_eq!(
            detect_pdf(&ctx, root, target, matches).unwrap(),
            Confidence::High
        );
        let doc = extract_3d_document(&ctx, root, target, matches, |_| false).unwrap();
        assert_eq!(doc.streams.len(), 1);
        assert_eq!(doc.streams[0].embedding, StreamEmbedding::EmbeddedFile);
        assert_eq!(doc.streams[0].payload.window(), payload);
        assert!(doc
            .diagnostics
            .iter()
            .all(|d| d.kind == PdfDiagnosticKind::XrefRebuilt));
        ctx.finish_session().unwrap();
    }
}

#[test]
fn more_3d_annotations_than_the_limit_report_a_capped_scan() {
    let limit: u32 = 4_096;
    let annots: Vec<(u32, Vec<u8>)> = (4..=limit + 4)
        .map(|id| (id, b"<< /Type /Annot /Subtype /3D >>".to_vec()))
        .collect();
    let refs: Vec<String> = annots.iter().map(|(id, _)| format!("{id} 0 R")).collect();
    let pdf = page_objects(&refs.join(" "), annots);
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let doc = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, |_| false).unwrap();
    assert!(doc
        .diagnostics
        .iter()
        .any(|d| d.kind == PdfDiagnosticKind::ScanCapped));
    ctx.finish_session().unwrap();
}

fn orthographic_heights(binding: &str) -> Vec<f64> {
    let view = |name: &str| {
        format!(
            "<< /Type /3DView /XN ({name}) /MS /M /C2W [1 0 0 0 1 0 0 0 1 0 0 10] /CO 10 \
             /P << /Subtype /O /OS 0.01 {binding} >> >>"
        )
    };
    let (front, back) = (view("Front"), view("Back"));
    let pdf = page_objects(
        "4 0 R",
        vec![
            (
                4,
                b"<< /Type /Annot /Subtype /3D /Rect [0 0 100 400] /3DD 5 0 R >>".to_vec(),
            ),
            (
                5,
                stream_obj(
                    &format!("/Type /3D /Subtype /PRC /VA [{front} {back}] /DV 1"),
                    &synthetic_prc(b"model"),
                ),
            ),
        ],
    );
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let doc = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, is_u3d).unwrap();
    doc.views
        .iter()
        .filter_map(Pdf3dView::to_view_camera)
        .map(|camera| match camera.projection {
            ViewProjection::Orthographic { height } => height.get(),
            ViewProjection::Perspective { .. } => panic!("orthographic view"),
        })
        .collect()
}

#[test]
fn an_orthographic_height_follows_the_scale_and_its_binding() {
    // The annotation is 100 wide and 400 high; one model unit is 0.01 of the
    // bound dimension.
    for (binding, expected) in [
        ("/OB /H", 100.0),
        ("/OB /Max", 100.0),
        ("/OB /W", 400.0),
        ("/OB /Min", 400.0),
        ("/OB /Absolute", 40_000.0),
        ("", 40_000.0),
    ] {
        let heights = orthographic_heights(binding);
        // The view that is not the default has the same annotation.
        assert_eq!(heights.len(), 2, "{binding}");
        for height in heights {
            assert!((height - expected).abs() < 1e-9 * expected, "{binding}");
        }
    }
}

/// A file whose cross-reference stream places `direct` objects in the file and
/// each `(object, object stream)` of `compressed` inside another object.
fn assemble_with_xref_stream(
    direct: &[(u32, Vec<u8>)],
    compressed: &[(u32, u32)],
    root_obj: u32,
) -> Vec<u8> {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut rows = BTreeMap::new();
    for (id, body) in direct {
        rows.insert(*id, (1_u8, u32::try_from(pdf.len()).unwrap()));
        pdf.extend_from_slice(format!("{id} 0 obj\n").as_bytes());
        pdf.extend_from_slice(body);
        pdf.extend_from_slice(b"\nendobj\n");
    }
    for (id, stream) in compressed {
        rows.insert(*id, (2, *stream));
    }
    let xref_id = rows.keys().next_back().unwrap() + 1;
    let xref_off = pdf.len();
    rows.insert(xref_id, (1, u32::try_from(xref_off).unwrap()));
    let mut table = Vec::new();
    for id in 0..=xref_id {
        let (kind, value) = rows.get(&id).copied().unwrap_or((0, 0));
        table.push(kind);
        table.extend_from_slice(&value.to_be_bytes());
        table.extend_from_slice(&[0, 0]);
    }
    let dict = format!(
        "/Type /XRef /Size {} /W [1 4 2] /Root {root_obj} 0 R",
        xref_id + 1
    );
    pdf.extend_from_slice(format!("{xref_id} 0 obj\n").as_bytes());
    pdf.extend_from_slice(&stream_obj(&dict, &table));
    pdf.extend_from_slice(format!("\nendobj\nstartxref\n{xref_off}\n%%EOF\n").as_bytes());
    pdf
}

fn extract(pdf: &[u8]) -> Result<Vec<PdfDiagnosticKind>, PdfError> {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(pdf, &arena, &DecodePolicy::default()).unwrap();
    let out = extract_3d_document(&ctx, root, Target3dFormat::Prc, is_prc, is_u3d)?;
    Ok(out.diagnostics.iter().map(|d| d.kind.clone()).collect())
}

#[test]
fn an_object_stream_is_not_read_from_inside_an_object_stream() {
    let last = 100_000;
    let chain: Vec<(u32, u32)> = (1..last).map(|id| (id, id + 1)).collect();
    let pdf = assemble_with_xref_stream(
        &[(last, stream_obj("/Type /ObjStm /N 0 /First 0", b""))],
        &chain,
        1,
    );
    // Each link would be one more stack frame.
    extract(&pdf).ok();
}

#[test]
fn a_predictor_row_longer_than_its_data_reserves_only_the_data() {
    let payload = zlib(&synthetic_prc(b"row"));
    let pdf = page_objects(
        "4 0 R",
        vec![
            (4, b"<< /Type /Annot /Subtype /3D /3DD 5 0 R >>".to_vec()),
            (
                5,
                stream_obj(
                    "/Type /3D /Subtype /PRC /Filter /FlateDecode /DecodeParms << /Predictor 2 /Columns 1000000000000 >>",
                    &payload,
                ),
            ),
        ],
    );
    extract(&pdf).unwrap();
}

#[test]
fn a_long_chain_of_small_sections_costs_each_section_once() {
    let entries = 200_000;
    let mut pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec();
    let mut prev = String::new();
    for _ in 0..4_000 {
        let here = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 1\n0000000000 65535 f \ntrailer\n<< /Root 1 0 R {prev}>>\n")
                .as_bytes(),
        );
        prev = format!("/Prev {here} ");
    }
    let newest = pdf.len();
    pdf.extend_from_slice(format!("xref\n0 {entries}\n").as_bytes());
    for _ in 0..entries {
        pdf.extend_from_slice(b"0000000009 00000 n \n");
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Root 1 0 R {prev}>>\nstartxref\n{newest}\n%%EOF\n").as_bytes(),
    );
    extract(&pdf).unwrap();
}

#[test]
fn a_run_of_startxref_keywords_is_lexed_in_bounded_slices() {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.extend_from_slice(&b"startxref".repeat(400_000));
    extract(&pdf).ok();
}

#[test]
fn a_scan_charges_the_bytes_of_objects_that_do_not_parse() {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.extend_from_slice(&b"1 0 obj ( ".repeat(5_000));
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&pdf, &arena, &DecodePolicy::default()).unwrap();
    let budget = WorkBudget::new((1 << 20) + pdf.len());
    XrefTable::load(&ctx, root, 0, &budget);
    assert!(budget.exhausted());
}

#[test]
fn pages_that_share_one_annotation_array_spend_the_work_budget() {
    let pages = 2_000_u32;
    let kids = (0..pages).fold(String::new(), |mut kids, i| {
        write!(kids, "{} 0 R ", 10 + i).unwrap();
        kids
    });
    let mut objects = vec![
        (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
        (2, format!("<< /Type /Pages /Kids [{kids}] >>").into_bytes()),
        (3, format!("[{}]", "1 0 R ".repeat(10_000)).into_bytes()),
    ];
    objects.extend((0..pages).map(|i| (10 + i, b"<< /Type /Page /Annots 3 0 R >>".to_vec())));
    let kinds = extract(&assemble_with_xref(&objects, 1, "")).unwrap();
    assert!(kinds.contains(&PdfDiagnosticKind::ScanCapped));
}

#[test]
fn an_unreadable_object_stream_is_reported() {
    let pdf = assemble_with_xref_stream(
        &[
            (1, b"<< /Type /Catalog /Pages 2 0 R >>".to_vec()),
            (2, b"<< /Type /Pages /Kids [3 0 R] >>".to_vec()),
            (3, b"<< /Type /Page /Annots [4 0 R] >>".to_vec()),
            (
                5,
                stream_obj("/Type /ObjStm /N 1 /First 4 /Filter /Nope", b"4 0 <<>>"),
            ),
        ],
        &[(4, 5)],
        1,
    );
    let kinds = extract(&pdf).unwrap();
    assert!(kinds.contains(&PdfDiagnosticKind::StreamFilterUnsupported));
}
