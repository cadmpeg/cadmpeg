// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::math::Point3;

use crate::feature::history::{History, HistoryNodeKind, HistoryPlacement, WorkGeometryHolder};
use crate::feature::mirror::{instance_map, native_losses, seed_feature_id};
use crate::feature::node::Nodes;
use crate::feature::operation::{Operation, PatternLaw, Seed};
use crate::feature::tests::segment;
use crate::record_identity::history_feature_id;
use crate::record_identity::{Located, RecordTypeId};
use crate::test_support::mirror::{plane_map_form, PlaneMapForm, PLANE_SOURCE_INDEX};
use crate::test_support::test_fixtures::{content_at, parse};

const MAP_RECORD: u32 = 113;

fn map_words(source: u32) -> [u32; 14] {
    [
        u32::MAX,
        0x3000_0006,
        1,
        0,
        0x3000_0002,
        source,
        0x3000_0002,
        1,
        1,
        0,
        0x8000_0079,
        2,
        1,
        0x8000_0015,
    ]
}

fn stored_map(version: u8, source: u32) -> Option<crate::feature::PmDcFeaturePropertyPayload> {
    let mut bytes = content_at(MAP_RECORD, version, &[]);
    for word in map_words(source) {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    parse(&bytes, |ctx, view| instance_map::parse(ctx, view, version)).expect("map bytes")
}

fn with_stored_map(mut form: PlaneMapForm, source: u32) -> PlaneMapForm {
    form.fixture.properties.push(Located::new(
        stored_map(25, source).expect("plane map"),
        RecordTypeId::from_bytes(instance_map::TYPE),
        segment(),
        MAP_RECORD,
    ));
    form
}

#[test]
fn an_instance_map_names_its_source_by_reference_or_by_source_index() {
    assert!(stored_map(19, 0x8000_006a).is_some());
    assert!(stored_map(25, PLANE_SOURCE_INDEX).is_some());
    assert!(stored_map(19, PLANE_SOURCE_INDEX).is_none());
    assert!(stored_map(25, 0x8000_006a).is_none());
    assert!(stored_map(25, 0).is_none());
    assert!(stored_map(23, PLANE_SOURCE_INDEX).is_none());
}

#[test]
fn a_mirrored_work_plane_is_a_seed_beside_the_features() {
    let form = with_stored_map(
        plane_map_form([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        PLANE_SOURCE_INDEX,
    );
    let resolved = form
        .fixture
        .index()
        .resolve(&form.source, &form.fixture.label, |ordinal| {
            history_feature_id(&crate::feature::tests::test_feature(ordinal, 0, &[]).identity).ok()
        })
        .expect("mirror");
    let Operation::Pattern {
        seeds,
        law: PatternLaw::Mirror(plane),
    } = resolved.operation
    else {
        panic!("reflection")
    };
    let feature = |ordinal| {
        history_feature_id(&crate::feature::tests::test_feature(ordinal, 0, &[]).identity)
            .expect("feature id")
    };
    assert!(
        matches!(&seeds[..], [Seed::Feature(hole), Seed::Feature(plane)]
        if *hole == feature(2) && *plane == feature(form.source_plane))
    );
    assert_eq!(plane.origin.get(), Point3::new(20.0, 0.0, 0.0));
}

#[test]
fn an_unproved_plane_map_keeps_the_mirror_native() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let elsewhere = with_stored_map(
        plane_map_form([5.0, 0.0, 0.0], [-1.5, 0.0, 0.0]),
        PLANE_SOURCE_INDEX,
    );
    let another_source = with_stored_map(
        plane_map_form([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        PLANE_SOURCE_INDEX + 1,
    );
    let mut another_result = with_stored_map(
        plane_map_form([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        PLANE_SOURCE_INDEX,
    );
    another_result.fixture.label =
        crate::feature::tests::test_label(20, 2, another_result.fixture.label.class_id(), &[104]);
    for (name, form) in [
        ("result plane is not the reflection", elsewhere),
        ("no participant has the source index", another_source),
        ("label names another result", another_result),
    ] {
        let mut refusal = None;
        assert!(
            form.fixture
                .index()
                .project(
                    &ctx,
                    &form.source,
                    &form.fixture.label,
                    |ordinal| history_feature_id(
                        &crate::feature::tests::test_feature(ordinal, 0, &[]).identity
                    )
                    .ok(),
                    |value| refusal = Some(value),
                    |_| {}
                )
                .is_none(),
            "{name}"
        );
        let losses = native_losses(&[form.source], Nodes::EMPTY, &[refusal]);
        assert_eq!(losses.len(), 1, "{name}");
        assert_eq!(
            losses[0].code.local_code(),
            "feature.mirror-instance-map-native",
            "{name}"
        );
    }
}

#[test]
fn a_mirrored_work_plane_precedes_the_mirror() {
    let form = plane_map_form([5.0, 0.0, 0.0], [-1.0, 0.0, 0.0]);
    let plane = form
        .fixture
        .planes
        .iter()
        .find(|plane| plane.identity.record_ordinal == form.source_plane)
        .expect("plane");
    let placed = |plane_ordinal, mirror_ordinal| {
        let placement = |ordinal, kind| HistoryPlacement {
            ordinal,
            kind,
            below_end_of_part: false,
            model_history: true,
            model_root: 30,
            holder: WorkGeometryHolder::User,
        };
        let mut history = History::default();
        history.placements.insert(
            form.source_plane,
            placement(plane_ordinal, HistoryNodeKind::WorkPlane),
        );
        history
            .placements
            .insert(20, placement(mirror_ordinal, HistoryNodeKind::Pattern));
        seed_feature_id(&history, 20, &plane.identity)
    };
    assert_eq!(placed(1, 2), history_feature_id(&plane.identity).ok());
    assert_eq!(placed(2, 1), None);
}
