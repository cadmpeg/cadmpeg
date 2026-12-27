// SPDX-License-Identifier: Apache-2.0
//! Damage to stream frames, counts and references at the decode boundary.

use std::collections::BTreeSet;
use std::io::Cursor;
use std::panic::{catch_unwind, AssertUnwindSafe};

use cadmpeg_core::decode::{DecodePolicy, View};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::documents::{
    documents, objects, stream, streams, with_objects, written, CLUSTER, MAP,
};
use crate::test_support::Object;
use crate::SolidEdgeCodec;

/// The lengths at which each stream of a document is cut.
const CUTS: usize = 12;
/// The words of a document that take each value of [`VALUES`].
const WORDS: usize = 40;
/// The words of a document that name their own object in turn.
const REFERENCES: usize = 40;
/// The object pairs that swap identifiers, and the objects that are repeated.
const PAIRS: usize = 24;
const REPEATS: usize = 24;
const VALUES: [u32; 4] = [0, 1, 0x7FFF_FFFF, 0xFFFF_FFFF];

type Streams = Vec<(String, Vec<u8>)>;

/// Decodes `damaged` as the service does. Its result can be an error.
fn returns(name: &str, damage: &str, damaged: &[(String, Vec<u8>)]) {
    let options = DecodeOptions {
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    };
    let mut reader = Cursor::new(written(damaged));
    let decoded = catch_unwind(AssertUnwindSafe(|| {
        drop(SolidEdgeCodec.decode(&mut reader, &options));
    }));
    assert!(decoded.is_ok(), "{name}: {damage}");
}

/// At most `count` of `items`, at equal distances, the first one included.
fn spread<T>(items: Vec<T>, count: usize) -> Vec<T> {
    let step = items.len().div_ceil(count).max(1);
    items.into_iter().step_by(step).collect()
}

fn copied(objects: &[Object]) -> Vec<Object> {
    objects
        .iter()
        .map(|object| Object {
            id: object.id,
            form: object.form,
            flags: object.flags,
            body: object.body.clone(),
        })
        .collect()
}

/// The object index and the body offset of each `u32` that `wanted` accepts,
/// at every byte offset, since the fields of an object are not aligned.
fn words(objects: &[Object], wanted: impl Fn(u32) -> bool) -> Vec<(usize, usize)> {
    objects
        .iter()
        .enumerate()
        .flat_map(|(index, object)| (0..object.body.len()).map(move |at| (index, at)))
        .filter(|&(index, at)| View::u32_le_at(&objects[index].body, at).is_some_and(&wanted))
        .collect()
}

fn set(objects: &[Object], (index, at): (usize, usize), value: u32) -> Vec<Object> {
    let mut damaged = copied(objects);
    damaged[index].body[at..at + 4].copy_from_slice(&value.to_le_bytes());
    damaged
}

#[test]
fn an_undamaged_document_is_written_again_from_its_objects() {
    let names: BTreeSet<&str> = documents().iter().map(|(name, _)| *name).collect();
    assert_eq!(names.len(), documents().len());
    for (name, document) in documents() {
        let stored = streams(&document);
        assert_eq!(streams(&written(&stored)), stored, "{name}");
        let read = with_objects(&stored, &objects(&stored));
        assert_eq!(stream(&read, CLUSTER), stream(&stored, CLUSTER), "{name}");
        assert_eq!(stream(&read, MAP), stream(&stored, MAP), "{name}");
        let result = crate::test_support::decode(document);
        let ir = result.ir();
        assert!(
            !ir.design.features.is_empty()
                || !ir.model.occurrences.is_empty()
                || !ir.model.drawings.is_empty(),
            "{name}"
        );
    }
}

#[test]
fn a_document_with_a_cut_stream_returns() {
    for (name, document) in documents() {
        let stored: Streams = streams(&document);
        for index in 0..stored.len() {
            let len = stored[index].1.len();
            for cut in spread((0..len).collect(), CUTS) {
                let mut damaged = stored.clone();
                damaged[index].1.truncate(cut);
                returns(name, &format!("{} cut at {cut}", stored[index].0), &damaged);
            }
        }
    }
}

#[test]
fn a_document_with_a_changed_word_returns() {
    for (name, document) in documents() {
        let stored = streams(&document);
        let read = objects(&stored);
        let small = |word: u32| (1..0x1_0000).contains(&word) && word & 0xFF != 0;
        for at in spread(words(&read, small), WORDS) {
            for value in VALUES {
                let damage = format!("object {:#x} word {}: {value:#x}", read[at.0].id, at.1 + 8);
                let damaged = set(&read, at, value);
                returns(name, &damage, &with_objects(&stored, &damaged));
            }
        }
    }
}

#[test]
fn a_document_with_a_loop_of_references_returns() {
    for (name, document) in documents() {
        let stored = streams(&document);
        let read = objects(&stored);
        let ids: BTreeSet<u32> = read.iter().map(|object| object.id).collect();
        for at in spread(words(&read, |word| ids.contains(&word)), REFERENCES) {
            let own = read[at.0].id;
            let damage = format!("object {own:#x} names itself at {}", at.1 + 8);
            returns(name, &damage, &with_objects(&stored, &set(&read, at, own)));
        }
        let pairs = (0..read.len())
            .flat_map(|first| (first + 1..read.len()).map(move |second| (first, second)))
            .collect();
        for (first, second) in spread(pairs, PAIRS) {
            let mut damaged = copied(&read);
            damaged[first].id = read[second].id;
            damaged[second].id = read[first].id;
            let damage = format!("{:#x} and {:#x} swapped", read[first].id, read[second].id);
            returns(name, &damage, &with_objects(&stored, &damaged));
        }
    }
}

#[test]
fn a_document_with_a_repeated_object_returns() {
    for (name, document) in documents() {
        let stored = streams(&document);
        let read = objects(&stored);
        for index in spread((0..read.len()).collect(), REPEATS) {
            let mut beside = copied(&read);
            beside.extend(copied(&read[index..=index]));
            beside[index + 1..].rotate_right(1);
            let mut at_end = copied(&read);
            at_end.extend(copied(&read[index..=index]));
            for damaged in [beside, at_end] {
                let damage = format!("object {:#x} repeated", read[index].id);
                returns(name, &damage, &with_objects(&stored, &damaged));
            }
        }
        let mut all = copied(&read);
        for _ in 0..3 {
            all.extend(copied(&read));
        }
        returns(name, "every object repeated", &with_objects(&stored, &all));
    }
}

#[test]
fn reverse_storage_keeps_feature_order_and_values() {
    for (name, document) in documents() {
        let stored = streams(&document);
        let mut reordered = objects(&stored);
        reordered.reverse();
        let expected = crate::test_support::decode(document);
        let actual = crate::test_support::decode(written(&with_objects(&stored, &reordered)));
        assert_eq!(
            actual.ir().design.features,
            expected.ir().design.features,
            "{name}"
        );
        assert_eq!(
            actual.ir().design.containers,
            expected.ir().design.containers,
            "{name}"
        );
        assert_eq!(
            actual.ir().design.sketches,
            expected.ir().design.sketches,
            "{name}"
        );
        let losses = |result: &cadmpeg_ir::codec::DecodeResult| {
            let mut losses: Vec<String> = result
                .report()
                .losses
                .iter()
                .map(|loss| format!("{loss:?}"))
                .collect();
            losses.sort();
            losses
        };
        assert_eq!(losses(&actual), losses(&expected), "{name}");
    }
}

#[test]
fn self_and_parent_cycles_keep_independent_geometry() {
    use crate::loss::SolidEdgeLossCode;
    for previous in [[1, 1], [2, 1]] {
        let mut streams = crate::test_support::documents::predecessor_streams(previous, false);
        streams.push((
            "PARASOLID/STREAM0.P_B".to_owned(),
            crate::test_support::sphere_partition(),
        ));
        let result = crate::test_support::decode(written(&streams));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code == SolidEdgeLossCode::FeatureNavigatorAbsent.note("").code)
                .count(),
            1
        );
    }
}

#[test]
fn repeated_navigator_entries_keep_features_and_charge_one_loss() {
    use crate::feature_list::feature_id;
    use crate::loss::SolidEdgeLossCode;
    use crate::test_support::{feature_document, navigator_body, Feature};

    let document = feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Part("JMCutoutFunction"),
    ]);
    let stored = streams(&document);
    let mut read = objects(&stored);
    let mut entries = vec![10; 1024];
    entries.push(11);
    read.iter_mut()
        .find(|object| object.id == 5000)
        .unwrap()
        .body = navigator_body([1, 2, 3], &entries);
    let result = crate::test_support::decode(written(&with_objects(&stored, &read)));
    assert_eq!(
        result
            .ir()
            .design
            .features
            .iter()
            .map(|feature| feature.id.clone())
            .collect::<Vec<_>>(),
        [feature_id(10), feature_id(11)]
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == SolidEdgeLossCode::FeatureStorageUnread.note("").code)
            .count(),
        1
    );
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != SolidEdgeLossCode::ObjectReadsCapped.note("").code));
}

#[test]
fn an_unread_feature_frame_keeps_adjacent_features() {
    use crate::feature_list::feature_id;
    use crate::layout::object_frame;
    use crate::loss::SolidEdgeLossCode;
    use crate::psm::SpaceMap;
    use crate::test_support::{feature_document, Feature};

    let document = feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMHoleFunction"),
    ]);
    let mut stored = streams(&document);
    let map = SpaceMap::parse(stream(&stored, MAP)).unwrap();
    let at = map
        .items()
        .iter()
        .find(|item| item.id == 11)
        .unwrap()
        .offset;
    stored
        .iter_mut()
        .find(|(path, _)| path == CLUSTER)
        .unwrap()
        .1[at + object_frame::TAG] ^= 1;
    let result = crate::test_support::decode(written(&stored));
    assert_eq!(
        result
            .ir()
            .design
            .features
            .iter()
            .map(|feature| feature.id.clone())
            .collect::<Vec<_>>(),
        [feature_id(10), feature_id(12)]
    );
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == SolidEdgeLossCode::FeatureStorageUnread.note("").code)
            .count(),
        1
    );
}
