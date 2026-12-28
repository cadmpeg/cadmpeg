// SPDX-License-Identifier: Apache-2.0

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::rse::{SegmentPrefix, SegmentStorage, SegmentStreams, SegmentToken, StorageBand};

fn token(name: &str) -> (SegmentPrefix, SegmentToken) {
    SegmentToken::parse(name).expect("synthetic segment stream name")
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
    let streams = SegmentStreams::admit(candidates(), &[]);
    assert_eq!(streams.metadata.len(), 1);
    assert_eq!(streams.bulk.len(), 1);
    assert!(streams.repeated.is_empty());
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
fn segment_version_major_falls_back_to_meta_header_when_registry_is_absent() {
    let mut headers = [0_u16; 8];
    headers[5] = 0x0219;
    assert_eq!(crate::rse::meta_version_major(&headers), 0x19);

    let bytes = crate::test_support::test_fixtures::primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
        .expect("synthetic container fits policy");
    let snapshot = CompoundSnapshot::new(&ctx, root).expect("synthetic container");
    let mut inventory = crate::rse::RseInventory::build(
        &ctx,
        &snapshot,
        &mut cadmpeg_container::compound::ledger::StreamLedger::default(),
    )
    .expect("RSe inventory");
    let segment = inventory
        .segments
        .iter_mut()
        .find(|segment| matches!(segment.meta, crate::rse::SegmentMetaState::Parsed(_)))
        .expect("parsed segment");
    let meta_version = match &segment.meta {
        crate::rse::SegmentMetaState::Parsed(meta) => meta.version_major(),
        _ => unreachable!(),
    };
    segment.registry = Some(crate::rse::RegistryJoin {
        version_major: meta_version.wrapping_add(1),
    });
    assert_eq!(segment.version_major(), Some(meta_version.wrapping_add(1)));
    segment.registry = None;
    assert_eq!(segment.version_major(), Some(meta_version));
}
