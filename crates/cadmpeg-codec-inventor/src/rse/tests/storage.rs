// SPDX-License-Identifier: Apache-2.0

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::database::RseSchema;
use crate::rse::{SegmentPrefix, SegmentStorage, SegmentStreams, SegmentToken, StorageBand};

fn token(name: &str) -> (SegmentPrefix, SegmentToken) {
    SegmentToken::parse(name).expect("synthetic segment stream name")
}

#[test]
fn only_schema_26_keeps_segment_streams_in_its_band() {
    for (schema, in_band) in [
        (26, true),
        (27, false),
        (30, false),
        (31, false),
        (12, false),
    ] {
        assert_eq!(
            RseSchema::from_declared(schema).keeps_segments_in_band(),
            in_band,
            "{schema}"
        );
    }
    let band = SegmentStorage::Band(StorageBand(1));
    assert!(SegmentStorage::Root.holds_segments(&[]));
    assert!(!band.holds_segments(&[]));
    assert!(!band.holds_segments(&[StorageBand(2)]));
    assert!(band.holds_segments(&[StorageBand(1)]));
}

#[test]
fn band_streams_are_segments_only_in_segment_bands_and_a_repeat_is_kept_out() {
    let bytes = crate::test_support::test_fixtures::primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic container fits policy");
    let snapshot = CompoundSnapshot::new(&ctx, root).expect("synthetic container");
    let ids = snapshot
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            CompoundEntry::Stream(stream) => Some(stream.id()),
            CompoundEntry::Storage(_) => None,
        })
        .collect::<Vec<_>>();
    let band = SegmentStorage::Band(StorageBand(1));
    let candidates = || {
        let (meta, seg) = token("Mseg");
        let (bulk, bulk_seg) = token("Bseg");
        let (band_meta, band_seg) = token("Mseg");
        let (only_meta, only_band) = token("Mband");
        [
            (SegmentStorage::Root, meta, seg, ids[0]),
            (SegmentStorage::Root, bulk, bulk_seg, ids[1]),
            (band, band_meta, band_seg, ids[2]),
            (band, only_meta, only_band, ids[3]),
        ]
    };
    // A schema-31 file: the band streams are not segment streams.
    let streams = SegmentStreams::admit(candidates(), &[]);
    assert_eq!(streams.metadata.len(), 1);
    assert_eq!(streams.bulk.len(), 1);
    assert!(streams.repeated.is_empty());
    // A schema-26 band: the band streams are segment streams, and the second
    // `Mseg` stays out with its first stream kept.
    let streams = SegmentStreams::admit(candidates(), &[StorageBand(1)]);
    assert_eq!(streams.metadata.len(), 2);
    let (_, seg) = token("Mseg");
    assert_eq!(
        streams.metadata.get(&seg),
        Some(&(SegmentStorage::Root, ids[0]))
    );
    assert_eq!(streams.repeated.len(), 1);
    assert_eq!(streams.repeated[0].1, "rse-metadata");
    assert_eq!(streams.repeated[0].2, ids[2]);
}

#[test]
fn an_extension_failure_gives_up_the_extension_bytes() {
    let bytes = crate::test_support::test_fixtures::primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic container fits policy");
    let snapshot = CompoundSnapshot::new(&ctx, root).expect("synthetic container");
    let entry = snapshot
        .stream("RSeStorage/V1/RSeDb")
        .expect("synthetic database stream");
    let window = [0_u8; 12];
    let failure = crate::database::ExtensionFailure {
        offset: 4,
        detail: "truncated extension first value".to_owned(),
    };
    let outcome = crate::rse::extension_give_up(entry, &window, &failure);
    let (cause, detail) = outcome.failure().expect("the extension is given up");
    assert_eq!(cause, cadmpeg_ir::unknown::part::Cause::Unreadable);
    assert!(detail.contains("band extension"), "{detail}");
    assert!(outcome
        .give_up(&ctx, false)
        .expect("the give-up fits policy")
        .is_some());
}
