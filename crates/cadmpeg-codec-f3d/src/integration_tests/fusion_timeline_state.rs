// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of suppressed and rolled-back timeline items.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::F3dCodec;

/// The suppression state of each named feature, the name of the timeline
/// item the rollback marker precedes, and the decode loss codes.
fn timeline_state(bytes: &[u8]) -> (BTreeMap<String, bool>, Option<String>, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect();
    let ir = result.ir();
    let suppressed = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match feature.suppressed {
            Some(Dimension::Literal(state)) => Some((feature.name.clone()?, state)),
            _ => None,
        })
        .collect();
    let [Container::Ordered { rollback, .. }] = ir.design.containers.as_slice() else {
        panic!("one ordered timeline")
    };
    let marker = match rollback {
        None | Some(Rollback::End) => None,
        Some(Rollback::Before(Member::Feature(id))) => Some(
            ir.design
                .features
                .iter()
                .find(|feature| &feature.id == id)
                .and_then(|feature| feature.name.clone())
                .expect("named marker feature"),
        ),
        Some(Rollback::Before(member)) => panic!("marker before {member:?}"),
    };
    (suppressed, marker, codes)
}

fn expect(suppressed: &BTreeMap<String, bool>, expected: &[(&str, bool)]) {
    for (name, state) in expected {
        assert_eq!(suppressed.get(*name), Some(state), "{name}: {suppressed:?}");
    }
}

/// The rolled-back Combine and Fillet store the no-result flag and no
/// suppression state byte: f3d.md §3.1 states them active with no current
/// result.
#[test]
fn rolled_back_features_after_an_edit_are_active() {
    let (suppressed, marker, codes) = timeline_state(include_bytes!(
        "../../../../corpus/f3d/timeline_rolled_after_edit.f3d"
    ));
    expect(&suppressed, &[("Combine1", false), ("Fillet1", false)]);
    assert_eq!(marker.as_deref(), Some("Combine1"));
    assert!(
        !codes
            .iter()
            .any(|code| code == "feature.no-result-active-assumed"),
        "{codes:?}"
    );
}

#[test]
fn a_suppressed_feature_after_the_marker_stays_suppressed() {
    let (suppressed, marker, _) = timeline_state(include_bytes!(
        "../../../../corpus/f3d/timeline_suppressed_rolled.f3d"
    ));
    expect(&suppressed, &[("Combine1", false), ("Fillet1", true)]);
    assert_eq!(marker.as_deref(), Some("Combine1"));
}

#[test]
fn either_suppression_state_byte_marks_a_feature_suppressed() {
    let (suppressed, marker, _) = timeline_state(include_bytes!(
        "../../../../corpus/f3d/timeline_combine_suppressed.f3d"
    ));
    expect(
        &suppressed,
        &[("Combine1", true), ("Fillet1", false), ("Fillet2", true)],
    );
    assert_eq!(marker.as_deref(), Some("Fillet2"));
}

#[test]
fn a_suppressed_timeline_group_suppresses_its_items() {
    let (suppressed, marker, _) = timeline_state(include_bytes!(
        "../../../../corpus/f3d/timeline_group_suppressed.f3d"
    ));
    expect(
        &suppressed,
        &[("Extrude1", false), ("Sketch3", true), ("Extrude3", true)],
    );
    assert_eq!(marker, None);
}

/// The timeline group of the suppressed items is a folder over them and no
/// feature (f3d.md §3.1 "A timeline group has type GUID").
#[test]
fn a_timeline_group_is_a_folder_over_its_items() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/f3d/timeline_group_suppressed.f3d"
            )),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let ir = result.ir();
    let [Container::Ordered {
        members, folders, ..
    }] = ir.design.containers.as_slice()
    else {
        panic!("one ordered timeline")
    };
    let names = members
        .iter()
        .map(|member| {
            let Member::Feature(id) = member else {
                panic!("feature member {member:?}")
            };
            ir.design
                .features
                .iter()
                .find(|feature| &feature.id == id)
                .and_then(|feature| feature.name.as_deref())
                .expect("named member feature")
        })
        .collect::<Vec<_>>();
    let [folder] = folders.as_slice() else {
        panic!("one folder: {folders:?}")
    };
    assert_eq!(folder.name.as_deref(), Some("HoleGroup"));
    let first = usize::try_from(folder.first).unwrap();
    let last = usize::try_from(folder.last).unwrap();
    assert_eq!(names[first..=last], ["Sketch3", "Extrude3"], "{names:?}");
    assert_eq!(names.len(), ir.design.features.len());
}

/// The occurrence item stores a clear rolled-back flag, so the marker stands
/// after it.
#[test]
fn a_marker_after_an_occurrence_item_is_read() {
    let (suppressed, marker, codes) = timeline_state(include_bytes!(
        "../../../../corpus/f3d/timeline_marker_after_occurrence.f3d"
    ));
    expect(&suppressed, &[("Sketch2", false), ("Extrude2", false)]);
    assert_eq!(marker.as_deref(), Some("Sketch2"));
    assert!(
        !codes
            .iter()
            .any(|code| code.starts_with("history.rollback")),
        "{codes:?}"
    );
}

/// A Capture Position item has no parameter scope. Its record states that it
/// is rolled back in one save and suppressed in the other.
#[test]
fn a_captured_position_states_its_rollback_and_suppression() {
    for (bytes, rolled_back) in [
        (
            &include_bytes!("../../../../corpus/f3d/timeline_position_rolled_back.f3d")[..],
            true,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/timeline_position_suppressed.f3d")[..],
            false,
        ),
    ] {
        let result = super::corpus_decode(bytes);
        let ir = result.ir();
        let [Container::Ordered {
            members, rollback, ..
        }] = ir.design.containers.as_slice()
        else {
            panic!("one ordered timeline")
        };
        let last = members.last().expect("timeline items");
        let expected = if rolled_back {
            Rollback::Before(last.clone())
        } else {
            Rollback::End
        };
        assert_eq!(*rollback, Some(expected));
        let position = ir
            .design
            .features
            .iter()
            .find(|feature| &Member::Feature(feature.id.clone()) == last)
            .expect("the captured position");
        assert_eq!(position.suppressed, Some(Dimension::Literal(!rolled_back)));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code().starts_with("history.rollback")));
    }
}
