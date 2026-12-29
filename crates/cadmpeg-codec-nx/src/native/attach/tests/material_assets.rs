// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::{AnnotationBuilder, CadIr};

#[test]
fn material_asset_attachment_retains_the_tiff_copy() {
    let texture = [b'I', b'I', 42, 0, 8, 0, 0, 0, 0, 0];
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[(
        "/Root/materialsTif/Material",
        texture.to_vec(),
    )]);
    let container = crate::container::scan_bytes(file.as_slice()).unwrap();
    let textures =
        crate::native::om::material_texture::material_texture_assets(&container).unwrap();
    let scan = crate::scan::Scan {
        container,
        streams: Vec::new(),
        losses: Vec::new(),
    };
    let copy = cadmpeg_core::decode::u64_from_index(texture.len());
    for (limit, admitted) in [(copy, true), (copy - 1, false)] {
        cadmpeg_core::decode::test_support::with_decode_context_over(
            &[],
            |policy| policy.limits.max_retained_bytes = limit,
            |ctx| {
                let result = super::super::attach_material_texture_assets(
                    ctx,
                    &mut CadIr::empty(),
                    &textures,
                    &scan,
                    &mut AnnotationBuilder::new(),
                    &mut Vec::new(),
                    &mut Vec::new(),
                );
                if admitted {
                    result.unwrap();
                } else {
                    assert!(matches!(result.unwrap_err(),
                        cadmpeg_core::CodecError::ResourceLimit(limit)
                            if limit.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
                                && limit.operation == "retain NX TIFF material asset"));
                }
            },
        );
    }
}

#[test]
fn malformed_preview_jpeg_charges_a_loss() {
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            crate::test_support::test_bytes::zlib_compress(
                &crate::test_support::test_streams::partition_stream(),
            ),
        ),
        (
            "/Root/images/preview",
            vec![0xff, 0xd8, 0xff, 0xc0, 0x00, 0x01],
        ),
    ]);
    let result = crate::test_support::decode_prt(file);
    assert!(result.ir().model.assets.is_empty());
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.message.to_ascii_lowercase().contains("jpeg")
                || loss.message.to_ascii_lowercase().contains("preview")
        }),
        "expected a loss for malformed preview JPEG, got: {:?}",
        result.report().losses
    );
}

#[test]
fn invalid_material_texture_tiff_retains_unknown_and_charges_loss() {
    let big_tiff = vec![b'I', b'I', 43, 0, 8, 0, 0, 0, 0, 0];
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        (
            "/Root/UG_PART/UG_PART",
            crate::test_support::test_bytes::zlib_compress(
                &crate::test_support::test_streams::partition_stream(),
            ),
        ),
        ("/Root/materialsTif/a", big_tiff.clone()),
    ]);
    let result = crate::test_support::decode_prt(file);
    assert!(result.ir().model.assets.is_empty());
    let unknowns = result.ir().native_unknowns("nx").unwrap_or_default();
    assert!(
        unknowns.iter().any(|unknown| {
            unknown
                .id
                .as_str()
                .starts_with("nx:container:unreadable-material-texture#")
        }),
        "expected invalid TIFF retained as unknown record, got: {unknowns:?}"
    );
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
                && loss.message.contains("/Root/materialsTif/a")
        }),
        "expected ContainerNoncanonical loss naming /Root/materialsTif/a, got: {:?}",
        result.report().losses
    );
}
#[test]
fn material_texture_directory_entry_emits_no_loss() {
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[]);
    let mut container = crate::container::scan_bytes(file.as_slice()).unwrap();
    container.entries.push(crate::container::DirEntry {
        name: "/Root/materialsTif/".to_owned(),
        region: crate::container::Region::Header,
        body: crate::container::DirEntryBody::Directory,
    });
    let file_folder = crate::container::DirEntry {
        name: "/Root/materialsTif/".to_owned(),
        region: crate::container::Region::Header,
        body: crate::container::DirEntryBody::File { offset: 0, len: 0 },
    };
    assert!(
        !crate::native::om::material_texture::is_material_texture_entry(
            &container.entries.last().unwrap()
        )
    );
    assert!(!crate::native::om::material_texture::is_material_texture_entry(&file_folder));
    let textures =
        crate::native::om::material_texture::material_texture_assets(&container).unwrap();
    assert!(textures.is_empty());
    let scan = crate::scan::Scan {
        container,
        streams: Vec::new(),
        losses: Vec::new(),
    };
    let mut unknowns = Vec::new();
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::attach_material_texture_assets(
            ctx,
            &mut CadIr::empty(),
            &textures,
            &scan,
            &mut AnnotationBuilder::new(),
            &mut unknowns,
            &mut losses,
        )
    })
    .unwrap();
    assert!(unknowns.is_empty(), "unexpected unknowns: {unknowns:?}");
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
}

#[test]
fn unreadable_jpeg_preview_payload_charges_a_loss() {
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[]);
    let mut container = crate::container::scan_bytes(file.as_slice()).unwrap();
    let oob_offset = cadmpeg_core::decode::u64_from_index(container.data.len()) + 1024;
    container.entries.push(crate::container::DirEntry {
        name: "/Root/images/preview".to_owned(),
        region: crate::container::Region::Header,
        body: crate::container::DirEntryBody::File {
            offset: oob_offset,
            len: 16,
        },
    });
    let scan = crate::scan::Scan {
        container,
        streams: Vec::new(),
        losses: Vec::new(),
    };
    let mut unknowns = Vec::new();
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::attach_jpeg_family(
            ctx,
            &mut CadIr::empty(),
            &scan,
            &mut AnnotationBuilder::new(),
            &mut unknowns,
            &mut losses,
            super::super::JpegFamily::Preview,
        )
    })
    .unwrap();
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::NxLossCode::ContainerNoncanonical.kind()
                && loss.message.contains("/Root/images/preview")
        }),
        "expected ContainerNoncanonical loss for unreadable JPEG payload, got: {losses:?}"
    );
}

#[test]
fn material_texture_mismatch_reports_loss_retains_bytes_and_continues() {
    let tex_a = [b'I', b'I', 42, 0, 8, 0, 0, 0, 0, 0];
    let tex_b = [b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0];
    let file = crate::test_support::test_prt::prt_with_named_payloads(&[
        ("/Root/materialsTif/First", tex_a.to_vec()),
        ("/Root/materialsTif/Second", tex_b.to_vec()),
    ]);
    let container = crate::container::scan_bytes(file.as_slice()).unwrap();
    let mut textures =
        crate::native::om::material_texture::material_texture_assets(&container).unwrap();
    assert_eq!(textures.len(), 2);
    // Corrupt the digest of the first texture so it mismatches while the second stays valid.
    textures[0] = textures[0]
        .clone()
        .with_sha256(cadmpeg_ir::hash::digest::Sha256Digest::digest(&tex_b));
    let oob_tex = textures[1].clone().with_source(
        "nx:container:material-texture#9".to_owned(),
        "/Root/materialsTif/OutOfBounds".to_owned(),
        cadmpeg_core::decode::u64_from_index(container.data.len()) + 512,
    );
    let ordered = vec![oob_tex, textures[0].clone(), textures[1].clone()];
    let scan = crate::scan::Scan {
        container,
        streams: Vec::new(),
        losses: Vec::new(),
    };
    let mut ir = CadIr::empty();
    let mut unknowns = Vec::new();
    let mut losses = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::attach_material_texture_assets(
            ctx,
            &mut ir,
            &ordered,
            &scan,
            &mut AnnotationBuilder::new(),
            &mut unknowns,
            &mut losses,
        )
    })
    .unwrap();
    assert_eq!(
        ir.model.assets.len(),
        1,
        "valid texture after mismatch must still attach"
    );
    assert_eq!(
        ir.model.assets[0]
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("Second")
    );
    assert!(
        unknowns.iter().any(|unknown| {
            unknown
                .id()
                .as_str()
                .starts_with("nx:container:mismatched-material-texture#")
        }),
        "expected raw bytes retained for mismatched texture, got: {unknowns:?}"
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.message.contains("/Root/materialsTif/OutOfBounds")),
        "expected loss for out-of-bounds texture, got: {losses:?}"
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.message.contains("/Root/materialsTif/First")),
        "expected loss for digest-mismatched texture, got: {losses:?}"
    );
}
