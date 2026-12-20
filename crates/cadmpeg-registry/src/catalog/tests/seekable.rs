// SPDX-License-Identifier: Apache-2.0
//! Remote ZIP namespace evidence and bounded source acquisition.

use crate::{InputCatalog, ResolvedSource};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};

#[cfg(any(
    feature = "fcstd",
    feature = "f3d",
    feature = "step",
    feature = "solidcraft"
))]
#[test]
fn zip_members_beyond_the_prefix_resolve_with_or_without_first_frame_damage() {
    let cases = [
        #[cfg(feature = "fcstd")]
        ("Document.xml", "fcstd"),
        #[cfg(feature = "f3d")]
        ("FusionAssetName[Active]/Breps.BlobParts/body.smbh", "f3d"),
        #[cfg(feature = "step")]
        ("ISO-10303.p21", "step"),
        #[cfg(feature = "solidcraft")]
        ("container.json", "solidcraft"),
    ];
    for (member, format) in cases {
        for damaged in [false, true] {
            let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            writer
                .start_file("preview.bin", options)
                .expect("ancillary member");
            writer
                .write_all(&vec![b'p'; 2 * 1024 * 1024])
                .expect("large preview");
            writer
                .start_file(member, options)
                .expect("root namespace member");
            writer
                .write_all(b"authored namespace evidence")
                .expect("member contents");
            let mut bytes = writer.finish().expect("archive").into_inner();
            if damaged {
                bytes[0] ^= 1;
            }
            let prefix = &bytes[..crate::DETECTION_PREFIX_LEN];
            let arena = DecodeArena::new();
            let policy = DecodePolicy::service();
            let (ctx, root) =
                DecodeContext::from_root_bytes(prefix, &arena, &policy).expect("bounded prefix");
            let mut source = Cursor::new(&bytes);
            source
                .seek(SeekFrom::Start(cadmpeg_core::decode::u64_from_index(
                    prefix.len(),
                )))
                .expect("prefix position");
            let catalog = InputCatalog::with_builtins();
            let found = catalog
                .resolve_seekable_source(&ctx, root, &mut source, None)
                .expect("directory evidence resolves");
            let ResolvedSource::Native { codec, selection } = found else {
                panic!("native namespace must resolve");
            };
            assert_eq!(codec.id().as_str(), format);
            assert_eq!(
                selection,
                crate::Selection::Detected {
                    confidence: cadmpeg_ir::Confidence::Medium
                }
            );
            assert_eq!(
                source.position(),
                cadmpeg_core::decode::u64_from_index(prefix.len())
            );
            ctx.finish_session().expect("session");
        }
    }
}

#[cfg(feature = "onshape")]
#[test]
fn an_onshape_bundle_longer_than_the_prefix_resolves_from_its_directory() {
    let resolve = |members: &[&str]| {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer
            .start_file("partstudios/studio/export.step", options)
            .expect("geometry member");
        writer
            .write_all(&vec![b'g'; 2 * crate::DETECTION_PREFIX_LEN])
            .expect("geometry longer than the prefix");
        for member in members {
            writer.start_file(*member, options).expect("member");
            writer.write_all(b"{}").expect("member contents");
        }
        let bytes = writer.finish().expect("archive").into_inner();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&bytes[..crate::DETECTION_PREFIX_LEN], &arena, &policy)
                .expect("bounded prefix");
        let catalog = InputCatalog::with_builtins();
        let found =
            match catalog.resolve_seekable_source(&ctx, root, &mut Cursor::new(&bytes), None) {
                Ok(ResolvedSource::Native {
                    codec,
                    selection: crate::Selection::Detected { confidence },
                }) => Some((codec.id().as_str().to_owned(), confidence)),
                _ => None,
            };
        ctx.finish_session().expect("session");
        found
    };
    let bundle = [
        "partstudios/studio/features.json",
        "partstudios/studio/bodydetails/index.json",
        "manifest.json",
    ];
    assert_eq!(
        resolve(&bundle),
        Some(("onshape".to_owned(), cadmpeg_ir::Confidence::Medium))
    );
    assert_ne!(
        resolve(&bundle[..2]),
        Some(("onshape".to_owned(), cadmpeg_ir::Confidence::Medium))
    );
}

#[test]
fn payload_markers_do_not_become_remote_directory_evidence() {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "notes.txt",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .expect("member");
    writer
        .write_all(&vec![b'x'; 2 * 1024 * 1024])
        .expect("payload");
    writer
        .write_all(b"Document.xml ISO-10303.p21 FusionDocType body.smbh")
        .expect("payload markers");
    let mut bytes = writer.finish().expect("archive").into_inner();
    bytes[0] ^= 1;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes[..crate::DETECTION_PREFIX_LEN], &arena, &policy)
            .expect("prefix");
    let catalog = InputCatalog::with_builtins();
    let mut source = Cursor::new(&bytes);
    assert!(matches!(
        catalog
            .resolve_seekable_source(&ctx, root, &mut source, None)
            .expect("probe"),
        ResolvedSource::Unrecognized
    ));
    ctx.finish_session().expect("session");
}

#[test]
fn directory_probe_reads_metadata_without_scanning_or_copying_a_large_payload() {
    struct ObservedSource {
        inner: Cursor<Vec<u8>>,
        read_bytes: usize,
    }
    impl Read for ObservedSource {
        fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
            let count = self.inner.read(output)?;
            self.read_bytes += count;
            Ok(count)
        }
    }
    impl Seek for ObservedSource {
        fn seek(&mut self, position: SeekFrom) -> std::io::Result<u64> {
            self.inner.seek(position)
        }
    }
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "preview.bin",
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .expect("member");
    writer
        .write_all(&vec![b'x'; 2 * 1024 * 1024])
        .expect("large payload");
    let mut bytes = writer.finish().expect("archive").into_inner();
    bytes[0] ^= 1;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(b"", &arena, &policy).expect("session");
    let mut source = ObservedSource {
        inner: Cursor::new(bytes),
        read_bytes: 0,
    };
    let image = cadmpeg_container::ArchiveSnapshot::detection_image(&ctx, &mut source)
        .expect("probe")
        .expect("metadata");
    assert!(image.len() < 1024);
    assert!(source.read_bytes < 70_000);
    assert_eq!(source.inner.position(), 0);
    assert!(cadmpeg_container::ArchiveSnapshot::contains_matching_name(
        &ctx,
        View::over_retained(&image),
        |name| name == "preview.bin"
    )
    .expect("namespace"));
    ctx.finish_session().expect("session");
}

fn iges_start_card() -> [u8; 80] {
    let mut card = [b' '; 80];
    card[..5].copy_from_slice(b"start");
    card[72] = b'S';
    card[73..].copy_from_slice(b"      1");
    card
}

#[cfg(feature = "iges")]
#[test]
fn a_whole_source_of_one_start_card_gets_a_second_look() {
    let mut bytes = iges_start_card().to_vec();
    bytes.push(b'\n');
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("whole source");
    let catalog = InputCatalog::with_builtins();
    let mut source = Cursor::new(bytes.as_slice());
    let found = catalog
        .resolve_seekable_source(&ctx, root, &mut source, None)
        .expect("second look");
    let ResolvedSource::Native { codec, selection } = found else {
        panic!("native codec");
    };
    assert_eq!(codec.id().as_str(), "iges");
    assert_eq!(
        selection,
        crate::Selection::Detected {
            confidence: cadmpeg_ir::Confidence::Medium
        }
    );
    ctx.finish_session().expect("session");
}

#[test]
fn a_prefix_shorter_than_the_source_gets_no_second_look() {
    let mut bytes = iges_start_card().to_vec();
    bytes.push(b'\n');
    bytes.resize(bytes.len() + 200, b'x');
    let prefix = &bytes[..81];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(prefix, &arena, &policy).expect("prefix");
    let catalog = InputCatalog::with_builtins();
    let mut source = Cursor::new(bytes.as_slice());
    let before = source
        .seek(SeekFrom::Start(cadmpeg_core::decode::u64_from_index(
            prefix.len(),
        )))
        .expect("prefix position");
    let found = catalog
        .resolve_seekable_source(&ctx, root, &mut source, None)
        .expect("resolve");
    assert!(matches!(found, ResolvedSource::Unrecognized));
    assert_eq!(source.position(), before);
    ctx.finish_session().expect("session");
}

#[test]
fn a_whole_source_nothing_recognizes_stays_unrecognized() {
    let bytes = [b'x'; 40];
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("prefix");
    let catalog = InputCatalog::with_builtins();
    let mut source = Cursor::new(bytes.as_slice());
    let before = source
        .seek(SeekFrom::Start(cadmpeg_core::decode::u64_from_index(
            bytes.len(),
        )))
        .expect("source position");
    let found = catalog
        .resolve_seekable_source(&ctx, root, &mut source, None)
        .expect("resolve");
    assert!(matches!(found, ResolvedSource::Unrecognized));
    assert_eq!(source.position(), before);
    ctx.finish_session().expect("session");
}
