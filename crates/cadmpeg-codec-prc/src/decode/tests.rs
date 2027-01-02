// SPDX-License-Identifier: Apache-2.0
//! What the decode of a whole PDF document adds to its streams.

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::views::{SavedView, ViewProjection};

use crate::loss::PrcLossCode;
use crate::test_writer::{build_minimal_prc, build_model_file, PrcFixtureBuilder};
use crate::PrcCodec;

fn decode(bytes: Vec<u8>) -> DecodeResult {
    PrcCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn stream(object: u32, body: &[u8], extra: &str) -> Vec<u8> {
    let mut out = format!(
        "{object} 0 obj\n<< {extra} /Length {} >>\nstream\n",
        body.len()
    )
    .into_bytes();
    out.extend_from_slice(body);
    out.extend_from_slice(b"\nendstream\nendobj\n");
    out
}

fn prc_of_unit(units_in_mm: f64) -> Vec<u8> {
    let mut builder = PrcFixtureBuilder::new(8137, 8137, "Model");
    builder.model_file = build_model_file("Model", units_in_mm, builder.fs_uuid, 1, &[]);
    builder.build()
}

fn assert_point(actual: Point3, expected: [f64; 3]) {
    let found = [actual.x, actual.y, actual.z];
    assert!(
        found
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-9),
        "{found:?} != {expected:?}"
    );
}

/// Two models of different units, each shown by one view with the same numbers.
#[test]
fn a_pdf_view_takes_the_unit_of_the_stream_that_it_shows() {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    for (model, annotation, view, units_in_mm) in [(3, 5, 7, 25.4), (4, 6, 8, 10.0)] {
        pdf.extend(stream(
            model,
            &prc_of_unit(units_in_mm),
            "/Type /3D /Subtype /PRC",
        ));
        pdf.extend(
            format!(
                "{annotation} 0 obj\n<< /Type /Annot /Subtype /3D /3DD {model} 0 R /3DV {view} 0 R >>\nendobj\n\
                 {view} 0 obj\n<< /Type /3DView /XN (v{view}) /MS /M /C2W [1 0 0 0 1 0 0 0 1 1 2 3] /CO 5 \
                 /P << /Subtype /O /OS 0.5 >> \
                 /SA [<< /Type /3DCrossSection /C [1 2 3] /O [null 0 0] >>] >>\nendobj\n"
            )
            .into_bytes(),
        );
    }
    pdf.extend_from_slice(b"%%EOF\n");
    let decoded = decode(pdf);
    for (name, unit) in [("v7", 25.4), ("v8", 10.0)] {
        let view: &SavedView = decoded
            .ir()
            .model
            .saved_views
            .iter()
            .find(|view| view.name.as_deref() == Some(name))
            .expect("view");
        let camera = view.camera.as_ref().expect("camera");
        assert_point(camera.eye.get(), [unit, 2.0 * unit, 3.0 * unit]);
        assert_point(camera.target.get(), [unit, 2.0 * unit, 8.0 * unit]);
        assert!(matches!(
            camera.projection,
            ViewProjection::Orthographic { height } if (height.get() - 2.0 * unit).abs() < 1e-9
        ));
        let section = view.section.as_ref().expect("section");
        assert_point(
            section.planes[0].origin.get(),
            [unit, 2.0 * unit, 3.0 * unit],
        );
    }
}

#[test]
fn each_attached_file_is_named_and_not_decoded() {
    let mut pdf =
        b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog /Names << /EmbeddedFiles << /Names [(part.stp) 5 0 R] >> >> >>\nendobj\n"
            .to_vec();
    pdf.extend(stream(
        3,
        &build_minimal_prc(8137, 8137, "Model"),
        "/Type /3D /Subtype /PRC",
    ));
    pdf.extend_from_slice(
        b"5 0 obj\n<< /Type /Filespec /F (part.stp) /EF << /F 6 0 R >> >>\nendobj\n",
    );
    pdf.extend(stream(6, b"ISO-10303-21;", "/Type /EmbeddedFile"));
    pdf.extend_from_slice(b"%%EOF\n");
    let decoded = decode(pdf);
    let named: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|note| PrcLossCode::PdfAttachmentNotDecoded.matches(note))
        .collect();
    assert_eq!(named.len(), 1);
    assert!(named[0].message.contains("`part.stp` (CAD file)"));
    assert!(decoded.ir().model.assets.is_empty());
}

#[test]
fn corrupt_optional_section_keeps_valid_header_and_other_sections() {
    let mut bytes = build_minimal_prc(8137, 8137, "Survives");
    // Corrupt the compressed payload of the last section (ModelFileData) by flipping its final byte.
    if let Some(last) = bytes.last_mut() {
        *last ^= 0xFF;
    }
    let decoded = PrcCodec
        .decode(&mut std::io::Cursor::new(&bytes), &DecodeOptions::default())
        .expect("corrupt section must degrade instead of aborting");
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("prc.authoring_version")
            .map(String::as_str),
        Some("8137")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| PrcLossCode::SectionUnreadable.matches(note)));
}

#[test]
fn truncated_prc_and_pdf_inputs_never_panic() {
    let prc = build_minimal_prc(8137, 8137, "Trunc");
    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.extend(stream(3, &prc, "/Type /3D /Subtype /PRC"));
    pdf.extend_from_slice(b"%%EOF\n");
    for sample in [&prc[..], &pdf[..]] {
        let len = sample.len();
        for cut in [0, 1, 16, len / 2, len.saturating_sub(1)] {
            let slice = &sample[..cut.min(len)];
            if let Err(err) = PrcCodec.inspect(
                &mut std::io::Cursor::new(slice),
                &cadmpeg_core::decode::InspectOptions::default(),
            ) {
                assert!(!err.to_string().is_empty());
            }
            if let Err(err) =
                PrcCodec.decode(&mut std::io::Cursor::new(slice), &DecodeOptions::default())
            {
                assert!(!err.to_string().is_empty());
            }
        }
    }
}

#[test]
fn part_scoped_expand_refusal_keeps_session_alive_and_records_given_up() {
    let prc = build_minimal_prc(8137, 8137, "PartCap");
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 0;
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let decoded = PrcCodec
        .decode(&mut std::io::Cursor::new(&prc), &options)
        .expect("zero per-expand cap must not abort the PRC file");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .and_then(|s| s.attributes.get("prc.authoring_version"))
            .map(String::as_str),
        Some("8137")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| PrcLossCode::SectionUnreadable.matches(note)));
}

#[test]
fn pdf_with_one_corrupt_and_one_valid_prc_stream_keeps_valid_stream() {
    let good = prc_of_unit(10.0);
    let mut bad = good.clone();
    bad[0] = b'X';
    let mut pdf = b"%PDF-1.7\n".to_vec();
    pdf.extend(stream(3, &bad, "/Type /3D /Subtype /PRC"));
    pdf.extend(stream(4, &good, "/Type /3D /Subtype /PRC"));
    pdf.extend_from_slice(b"%%EOF\n");
    let decoded = decode(pdf);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .and_then(|s| s.attributes.get("prc.pdf_stream_count"))
            .map(String::as_str),
        Some("1")
    );
}
