// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::work_charged;

use super::super::{
    brep_stream, parse_outer_stream_directory, reconstruct_logical_stream, scan_bytes, InnerDir,
    DIR_MAGIC, OUTER_MAGIC,
};
use crate::test_support::test_container::{descriptor, fragmented_catpart};
use crate::test_support::test_e5::append_e5_record;
use crate::test_support::with_service_context;
use crate::variant::Variant;

fn fits(value: usize) -> u32 {
    u32::try_from(value).expect("fixture value fits u32")
}

/// A nested store of `streams` with the entry-0 value `entry0`.
fn store(streams: &[(&str, &[u8])], entry0: u32) -> Vec<u8> {
    let mut body = Vec::new();
    let mut directory = DIR_MAGIC.to_vec();
    let mut entry = vec![0u8; 174 - DIR_MAGIC.len()];
    entry[165 - DIR_MAGIC.len()] = 0x01;
    entry[166 - DIR_MAGIC.len()..170 - DIR_MAGIC.len()].copy_from_slice(&entry0.to_be_bytes());
    directory.extend(entry);
    for (name, bytes) in streams {
        directory.extend(descriptor(name, fits(32 + body.len()), fits(bytes.len())));
        body.extend_from_slice(bytes);
    }
    directory.extend_from_slice(b"CB__END");
    let mut file = OUTER_MAGIC.to_vec();
    file.extend_from_slice(&fits(32 + body.len()).to_be_bytes());
    file.extend_from_slice(&fits(directory.len()).to_be_bytes());
    file.extend_from_slice(&[0xff; 8]);
    file.extend_from_slice(&[0; 8]);
    file.extend(body);
    file.extend(directory);
    file
}

/// An outer file with one stream for each of `contents`.
fn outer(contents: &[&[u8]]) -> Vec<u8> {
    let mut body = Vec::new();
    let mut directory = DIR_MAGIC.to_vec();
    for content in contents {
        directory.extend(descriptor(
            "Cont",
            fits(16 + body.len()),
            fits(content.len()),
        ));
        body.extend_from_slice(content);
    }
    directory.extend_from_slice(b"CB__END");
    let mut file = OUTER_MAGIC.to_vec();
    file.extend_from_slice(&fits(16 + body.len()).to_be_bytes());
    file.extend_from_slice(&fits(directory.len()).to_be_bytes());
    file.extend(body);
    file.extend(directory);
    file
}

fn select(file: &[u8]) -> Option<InnerDir> {
    super::select(file, parse_outer_stream_directory(file).as_ref())
}

fn stream(file: &[u8], directory: &InnerDir, name: &str) -> Vec<u8> {
    let descriptor = directory
        .descriptors
        .iter()
        .find(|descriptor| descriptor.name == name)
        .expect("catalogued stream");
    reconstruct_logical_stream(file, descriptor, directory.inner)
}

#[test]
fn an_outer_stream_in_several_extents_holds_the_store() {
    let main: Vec<u8> = (0..90).collect();
    let surfaces: Vec<u8> = (90..170).collect();
    let image = store(
        &[("MainDataStream", &main), ("SurfacicReps", &surfaces)],
        132,
    );
    for cuts in [[40, 100], [27, 210], [90, 240]] {
        let parts = [
            &image[..cuts[0]],
            &image[cuts[0]..cuts[1]],
            &image[cuts[1]..],
        ];
        let (file, starts) = fragmented_catpart(&parts);
        let directory = select(&file).expect("nested store");
        assert_eq!(directory.header_offset, starts[0]);
        assert_eq!(stream(&file, &directory, "MainDataStream"), main);
        assert_eq!(stream(&file, &directory, "SurfacicReps"), surfaces);
        let (brep, _) =
            with_service_context(|ctx| brep_stream(ctx, &file, &directory)).expect("B-rep stream");
        assert_eq!(brep, Some([main.as_slice(), &surfaces].concat()));
    }
}

#[test]
fn the_store_that_catalogs_both_brep_streams_is_selected() {
    let first = store(&[("MainDataStream", b"first")], 132);
    let both = store(
        &[("MainDataStream", b"second"), ("SurfacicReps", b"faces")],
        132,
    );
    let file = outer(&[&first, &both]);
    let directory = select(&file).expect("nested store");
    assert_eq!(stream(&file, &directory, "MainDataStream"), b"second");
    let file = outer(&[&first]);
    let directory = select(&file).expect("nested store");
    assert_eq!(stream(&file, &directory, "MainDataStream"), b"first");
}

/// Streams of one file do not overlap, so their catalogs are together not
/// longer than the file.
#[test]
fn descriptors_over_one_catalog_do_not_multiply_the_work() {
    let image = store(&[("MainDataStream", b"body")], 132);
    let file = |lengths: &[usize]| {
        let mut directory = DIR_MAGIC.to_vec();
        for length in lengths {
            directory.extend(descriptor("Cont", 16, fits(*length)));
        }
        directory.extend_from_slice(b"CB__END");
        let mut file = OUTER_MAGIC.to_vec();
        file.extend_from_slice(&fits(16 + image.len() + 60).to_be_bytes());
        file.extend_from_slice(&fits(directory.len()).to_be_bytes());
        file.extend_from_slice(&image);
        file.extend([0; 60]);
        file.extend(directory);
        file
    };
    let stores = |lengths: &[usize]| {
        let file = file(lengths);
        let outer = parse_outer_stream_directory(&file).expect("outer directory");
        assert_eq!(outer.descriptors.len(), lengths.len());
        let (stores, work) = work_charged(|| super::stores(&file, &outer).count());
        assert!(work <= u64::try_from(file.len()).expect("fixture length fits u64"));
        stores
    };
    assert_eq!(stores(&[image.len(); 60]), 1);
    let aliases = (0..60).map(|more| image.len() + more).collect::<Vec<_>>();
    assert!((1..30).contains(&stores(&aliases)));
}

#[test]
fn an_embedded_document_is_not_the_store() {
    let embedded = store(
        &[("MainDataStream", b"embedded"), ("SurfacicReps", b"faces")],
        94,
    );
    let own = store(&[("MainDataStream", b"own body")], 132);
    let file = outer(&[&embedded, &own]);
    let directory = select(&file).expect("nested store");
    assert_eq!(stream(&file, &directory, "MainDataStream"), b"own body");
}

#[test]
fn an_unadmitted_face_run_leaves_the_e5_route() {
    // The preamble starts at the byte count of the directory.
    let mut records = vec![0; 512];
    for id in 0..10 {
        append_e5_record(&mut records, 0xfe, id, &[]);
    }
    let main = [0x30, 0x04, 0x04, 0xff, 0, 0, 0, 0];
    let nested = store(
        &[("MainDataStream", &main), ("SurfacicReps", b"faces")],
        132,
    );
    let file = outer(&[&records, &nested]);
    let scan = with_service_context(|ctx| scan_bytes(ctx, file)).expect("scan the container");
    assert!(scan.inner.is_some());
    assert_eq!(scan.variant, Variant::E5Stream);
}
