//! The pin of a compound-file stream's opening count (`compound_count`).

use super::super::{compound_count, CompoundCount, Unpinned};
use crate::archive::ClassIndexMap;
use crate::test_support::carchive::{compound_parameters, declaration, Written};
use crate::test_support::cstring;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;

/// A `swVersion` of a compound-file part.
const VERSION: u32 = 7000;

/// The class map of a `Config-0` stream whose last class index is 7, so the
/// earliest opening count is 9.
fn config_map() -> BTreeMap<u32, String> {
    BTreeMap::from([
        (2, "moPart_c".to_owned()),
        (4, "moNodeName_c".to_owned()),
        (7, "moLengthParameter_c".to_owned()),
    ])
}

/// A class-index scan of `Config-0` that ends at each of `counts` with `map`.
fn scan_ending_at(
    counts: &'static [u32],
    map: fn() -> BTreeMap<u32, String>,
) -> impl Fn(&DecodeContext<'_>, u32) -> Result<Option<ClassIndexMap>, CodecError> {
    move |_: &DecodeContext<'_>, count: u32| {
        Ok(counts
            .contains(&count)
            .then(|| ClassIndexMap::stated(map())))
    }
}

/// The pin of `stream` on `map` under `policy`, with `scan`, and
/// whether it left the retained bytes of its context unchanged.
fn counted(
    stream: &[u8],
    map: &BTreeMap<u32, String>,
    policy: &DecodePolicy,
    scan: impl Fn(&DecodeContext<'_>, u32) -> Result<Option<ClassIndexMap>, CodecError>,
) -> (CompoundCount, bool) {
    let arena = DecodeArena::new();
    let (ctx, _root) = DecodeContext::from_root_bytes(stream, &arena, policy).expect("context");
    let before = ctx.retained_bytes_available();
    let count = compound_count(&ctx, map, stream, Some(VERSION), scan).expect("no refusal");
    (count, ctx.retained_bytes_available() == before)
}

/// The pin of `stream` where no scan of `Config-0` ends at a candidate.
fn pinned(stream: &[u8]) -> CompoundCount {
    counted(
        stream,
        &config_map(),
        &DecodePolicy::desktop(),
        scan_ending_at(&[], config_map),
    )
    .0
}

const ANGLE: Written = Written::Declared("moAngleParameter_c");
const INTEGER: Written = Written::Declared("moIntegerParameter_c");

#[test]
fn the_walks_and_scans_of_the_pin_charge_nothing_to_the_decode() {
    let head = compound_parameters(&[(ANGLE, false)]);
    let stream = compound_parameters(&[(ANGLE, false), (Written::Tagged(9), false)]);
    let (count, unchanged) = counted(
        &stream,
        &config_map(),
        &DecodePolicy::desktop(),
        |ctx: &DecodeContext<'_>, count| {
            ctx.retain_bytes(64, "test scan")?;
            Ok((count == 9).then(|| ClassIndexMap::stated(config_map())))
        },
    );
    assert!(
        matches!(count, CompoundCount::Reconciled { count: 9, tag_at, .. } if tag_at == head.len()),
        "{count:?}"
    );
    assert!(unchanged);
}

#[test]
fn a_budget_that_refuses_the_walks_pins_none() {
    let stream = compound_parameters(&[(ANGLE, false), (Written::Tagged(9), false)]);
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_entities = 2;
    let (count, _) = counted(
        &stream,
        &config_map(),
        &policy,
        scan_ending_at(&[9], config_map),
    );
    assert!(
        matches!(count, CompoundCount::Unpinned(Unpinned::Refused)),
        "{count:?}"
    );
}

#[test]
fn a_map_that_reaches_the_probe_counter_pins_none() {
    let stream = compound_parameters(&[(ANGLE, false), (Written::Tagged(9), false)]);
    let map = BTreeMap::from([(0x4000, "moPart_c".to_owned())]);
    let (count, _) = counted(
        &stream,
        &map,
        &DecodePolicy::desktop(),
        scan_ending_at(&[], config_map),
    );
    assert!(
        matches!(count, CompoundCount::Unpinned(Unpinned::MapPastProbe)),
        "{count:?}"
    );
}

/// The tag `0x4000` names the angle class from the probe counter only, so
/// the walk from the candidate 9 stops there, before the pinning tag 9.
#[test]
fn a_candidate_whose_walk_stops_before_the_tag_pins_none() {
    let stream = compound_parameters(&[
        (ANGLE, false),
        (Written::Tagged(0x4000), false),
        (Written::Tagged(9), false),
    ]);
    assert!(
        matches!(
            pinned(&stream),
            CompoundCount::Unpinned(Unpinned::NoneReadsPast)
        ),
        "{:?}",
        pinned(&stream)
    );
}

/// The tag 11 gives candidates 11 and 8; 8 lies below the last class index 7
/// plus the two indices of its declaration. Were 8 walked, its scan would
/// also end at its count, and 11 would not reconcile.
#[test]
fn a_candidate_below_the_last_class_index_plus_two_is_no_candidate() {
    let stream = compound_parameters(&[
        (ANGLE, false),
        (INTEGER, true),
        (Written::Tagged(11), false),
    ]);
    let (count, _) = counted(
        &stream,
        &config_map(),
        &DecodePolicy::desktop(),
        scan_ending_at(&[8, 11], config_map),
    );
    assert!(
        matches!(count, CompoundCount::Reconciled { count: 11, .. }),
        "{count:?}"
    );
}

/// The tag 12 gives candidates 12 and 9, and both walks read past it; the
/// walk from 9 reads furthest.
#[test]
fn a_pinned_count_does_not_reconcile_where_another_candidate_does() {
    let stream = compound_parameters(&[
        (INTEGER, true),
        (ANGLE, false),
        (Written::Tagged(12), false),
    ]);
    let alone = counted(
        &stream,
        &config_map(),
        &DecodePolicy::desktop(),
        scan_ending_at(&[9], config_map),
    )
    .0;
    assert!(
        matches!(alone, CompoundCount::Reconciled { count: 9, .. }),
        "{alone:?}"
    );
    let both = counted(
        &stream,
        &config_map(),
        &DecodePolicy::desktop(),
        scan_ending_at(&[9, 12], config_map),
    )
    .0;
    assert!(matches!(both, CompoundCount::Pinned(9)), "{both:?}");
}

#[test]
fn a_pinned_count_does_not_reconcile_where_the_scan_map_pins_another() {
    let stream = compound_parameters(&[(ANGLE, false), (Written::Tagged(9), false)]);
    let (count, _) = counted(
        &stream,
        &config_map(),
        &DecodePolicy::desktop(),
        scan_ending_at(&[9], || BTreeMap::from([(0x4000, "moPart_c".to_owned())])),
    );
    assert!(matches!(count, CompoundCount::Pinned(9)), "{count:?}");
}

/// The tag 11 names `gcCurvatureObject_c` from count 9, whose walk reads five
/// f64 and moves past the end of the stream, and `moNodeName_c` from count
/// 11, whose walk reads the name to the end of the stream. Were the first walk
/// scored as reading to the end, the two would tie.
#[test]
fn a_walk_that_moves_past_the_end_of_the_stream_does_not_count() {
    let mut stream = vec![0, 0];
    stream.extend(declaration("moNodeName_c"));
    stream.extend(cstring("A"));
    stream.extend(declaration("gcCurvatureObject_c"));
    stream.extend_from_slice(&[0; 48]);
    stream.extend_from_slice(&(0x8000_u16 | 0xb).to_le_bytes());
    // A name of 44 bytes, fewer than the 48 bytes of a curvature body.
    stream.extend(cstring(&"N".repeat(20)));
    assert!(
        matches!(pinned(&stream), CompoundCount::Pinned(11)),
        "{:?}",
        pinned(&stream)
    );
}

/// `candidates` declared angle parameters, three indices apart, and a tag
/// that names the last of them from count 9, so every candidate is at least
/// 9.
fn declared_angles(candidates: u16) -> Vec<u8> {
    let objects = std::iter::repeat_n((ANGLE, false), usize::from(candidates))
        .chain([(Written::Tagged(9 + 3 * (candidates - 1)), false)])
        .collect::<Vec<_>>();
    compound_parameters(&objects)
}

/// With 64 candidates every walk runs; each reads to the end of the stream,
/// so the two highest tie. With 65 none runs.
#[test]
fn a_tag_that_gives_more_than_64_candidates_pins_none() {
    let walked = pinned(&declared_angles(64));
    assert!(
        matches!(walked, CompoundCount::Unpinned(Unpinned::Tie(195, 198))),
        "{walked:?}"
    );
    let capped = pinned(&declared_angles(65));
    assert!(
        matches!(capped, CompoundCount::Unpinned(Unpinned::Candidates(65))),
        "{capped:?}"
    );
}
