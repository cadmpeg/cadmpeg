//! Tests for the `operands` module.

use super::super::selections::operand_accepts_marker;
use super::{
    coordinate_line_endpoints_with_linked_point, resolve_operand_marker,
    resolve_operand_marker_excluding, resolve_scalar_operand_markers,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputOperand, FeatureInputOperandKind, SketchInputEntity, SketchInputKind,
    SketchInputLink, SketchInputLinks, SketchRelationKind,
};
use crate::test_support::sketch_records::marker_links;
use std::collections::HashMap;

/// The marker `id` of the feature `"feature"` whose ordinal and offset are both
/// `position`, with the native `(object_index, local_id)` identity `identity` and
/// no state value.
fn operand_marker(
    id: &str,
    position: u32,
    (object_index, local_id): (Option<u32>, Option<u32>),
    kind: SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    let mut marker = SketchInputEntity::new(id, "lane", position, u64::from(position), kind)
        .with_test_identity(object_index, local_id);
    marker.feature_ref = Some("feature".into());
    marker.coordinates_m = coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
    marker
}

/// The links of selector `selector` to `targets` by their local identifiers.
fn links_to(selector: u16, targets: &[SketchInputEntity]) -> Option<SketchInputLinks> {
    let links = targets
        .iter()
        .map(|target| {
            let local_id = target.local_id().expect("local identity");
            (
                u16::try_from(local_id).expect("u16 local identity"),
                target.id(),
            )
        })
        .collect::<Vec<_>>();
    marker_links(selector, &links)
}

/// A point marker whose local id is its position and that has no object index.
fn point_operand_marker(
    id: &str,
    position: u32,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    operand_marker(
        id,
        position,
        (None, Some(position)),
        SketchInputKind::Point,
        coordinates_m,
    )
}

#[test]
fn qualified_operand_falls_back_to_marker_family_ordinal() {
    let markers = [4, 8, 11]
        .into_iter()
        .enumerate()
        .map(|(ordinal, local_id)| {
            let marker_id: String = format!("marker-{local_id}");
            let marker_parent: String = "lane".into();
            let mut constructed_marker = SketchInputEntity::new(
                marker_id,
                marker_parent,
                u32::try_from(ordinal).expect("ordinal fits u32"),
                cadmpeg_core::decode::u64_from_index(ordinal),
                SketchInputKind::LineOrCircle,
            );
            constructed_marker.feature_ref = Some("feature".into());
            constructed_marker = constructed_marker.with_test_identity(None, Some(local_id));
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m = None;
            constructed_marker.links = None;
            constructed_marker
        })
        .collect::<Vec<_>>();
    let kind = FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386);
    assert_eq!(
        resolve_operand_marker(&markers, kind, 4).map(crate::records::SketchInputEntity::id),
        Some("marker-4")
    );
    assert_eq!(
        resolve_operand_marker(&markers, kind, 2).map(crate::records::SketchInputEntity::id),
        Some("marker-11")
    );
}

#[test]
fn line_distance_operand_selects_a_point_coded_linked_line_handle() {
    let endpoints = [
        point_operand_marker("first", 2, Some([1.0, 0.0])),
        point_operand_marker("second", 3, Some([2.0, 0.0])),
    ];
    let handle = {
        let mut marker = operand_marker(
            "line-handle",
            16,
            (None, Some(16)),
            SketchInputKind::Point,
            Some([9.0, 9.0]),
        );
        marker.links = links_to(0x8386, &endpoints);
        marker
    };
    let markers = [&endpoints[0], &endpoints[1], &handle];

    assert_eq!(
        resolve_operand_marker(
            markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386),
            16,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("line-handle")
    );
    assert!(resolve_operand_marker(
        markers,
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_8DDA),
        16,
    )
    .is_none());
}

#[test]
fn qualified_operand_selects_one_coordinate_marker_in_a_reused_local_id() {
    let marker = |id: &str, coordinates_m: Option<[f64; 2]>| {
        operand_marker(
            id,
            0,
            (None, Some(7)),
            SketchInputKind::Point,
            coordinates_m,
        )
    };
    let markers = [
        marker("reference", None),
        marker("geometry", Some([1.0, 2.0])),
    ];
    assert_eq!(
        resolve_operand_marker(
            &markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_837B),
            7,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("geometry")
    );
}

#[test]
fn qualified_point_operand_selects_a_curve_marker_locus() {
    let marker = operand_marker(
        "line-locus",
        0,
        (None, Some(16)),
        SketchInputKind::LineOrCircle,
        Some([1.0, 2.0]),
    );
    for tag in [0x837b, 0xbc7c] {
        assert_eq!(
            resolve_operand_marker(
                std::slice::from_ref(&marker),
                FeatureInputOperandKind::Native(tag.try_into().unwrap()),
                16,
            )
            .map(crate::records::SketchInputEntity::id),
            Some("line-locus")
        );
    }
    let mut markers = vec![marker];
    markers.extend((0..3).map(|index| {
        let marker_id: String = format!("point-{index}");
        let marker_parent: String = "lane".into();
        let mut constructed_marker = SketchInputEntity::new(
            marker_id,
            marker_parent,
            index,
            u64::from(index + 1),
            SketchInputKind::Point,
        );
        constructed_marker.feature_ref = Some("feature".into());
        constructed_marker = constructed_marker.with_test_identity(None, Some(10 + index));
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m =
            cadmpeg_ir::units::FiniteVector::new([f64::from(index), 0.0]);
        constructed_marker.links = None;
        constructed_marker
    }));
    markers[0] = markers[0].with_test_identity(markers[0].object_index(), Some(1));
    assert_eq!(
        resolve_operand_marker(
            &markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC7C),
            1
        )
        .map(crate::records::SketchInputEntity::id),
        Some("point-1")
    );
}

#[test]
fn object_indexed_bc_operands_precede_local_and_ordinal_fallbacks() {
    let marker = |id: &str, offset, object_index, kind, coordinates_m: Option<[f64; 2]>| {
        operand_marker(
            id,
            u32::try_from(offset).expect("offset fits u32"),
            (
                object_index,
                Some(100 + u32::try_from(offset).expect("offset fits u32")),
            ),
            kind,
            coordinates_m,
        )
    };
    let markers = [
        marker(
            "unrelated-point",
            0,
            Some(3),
            SketchInputKind::Point,
            Some([0.0, 0.0]),
        ),
        marker(
            "indexed-curve-locus",
            1,
            Some(0),
            SketchInputKind::LineOrCircle,
            Some([1.0, 0.0]),
        ),
        marker(
            "indexed-relation",
            2,
            Some(0),
            SketchInputKind::Relation(SketchRelationKind::Distance),
            None,
        ),
        {
            let mut constructed_marker = marker(
                "local-id-curve",
                3,
                Some(2),
                SketchInputKind::LineOrCircle,
                Some([2.0, 0.0]),
            );
            constructed_marker =
                constructed_marker.with_test_identity(constructed_marker.object_index(), Some(0));
            constructed_marker
        },
    ];

    assert_eq!(
        resolve_operand_marker(
            &markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC7C),
            0
        )
        .map(crate::records::SketchInputEntity::id),
        Some("indexed-curve-locus")
    );
    assert_eq!(
        resolve_operand_marker(
            &markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC87),
            0
        )
        .map(crate::records::SketchInputEntity::id),
        Some("indexed-curve-locus")
    );
}

#[test]
fn roster_point_operand_uses_coordinate_point_order() {
    let marker = |id: &str, offset, kind, coordinates_m: Option<[f64; 2]>| {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker =
            SketchInputEntity::new(marker_id, marker_parent, offset, u64::from(offset), kind);
        constructed_marker.feature_ref = Some("feature".into());
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m =
            coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
        constructed_marker.links = None;
        constructed_marker
    };
    let markers = [
        marker("first", 20, SketchInputKind::Point, Some([0.0, 0.0])),
        marker(
            "second",
            30,
            SketchInputKind::ConstrainedPoint,
            Some([1.0, 0.0]),
        ),
        marker("unaddressable", 40, SketchInputKind::LineOrCircle, None),
    ];

    assert_eq!(
        resolve_operand_marker(
            markers.iter(),
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_81DD),
            1,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("second")
    );
    assert!(resolve_operand_marker_excluding(
        &markers.iter().collect::<Vec<_>>(),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_81DD),
        0,
        |id| id == "first"
    )
    .is_none());
    assert!(resolve_operand_marker(
        markers.iter(),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_81E7),
        0,
    )
    .is_none());
    assert!(operand_accepts_marker(
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_81E7),
        SketchInputKind::LineOrCircle,
    ));
}

#[test]
fn object_indexed_point_operands_precede_local_fallbacks() {
    let point = |id: &str, object_index, local_id| {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker =
            SketchInputEntity::new(marker_id, marker_parent, 0, 0, SketchInputKind::Point);
        constructed_marker.feature_ref = Some("feature".into());
        constructed_marker =
            constructed_marker.with_test_identity(Some(object_index), Some(local_id));
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m = cadmpeg_ir::units::FiniteVector::new([1.0, 2.0]);
        constructed_marker.links = None;
        constructed_marker
    };
    let indexed = point("indexed", 7, 100);
    let local = point("local", 8, 7);
    let markers = [&indexed, &local];

    for kind in [
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_814C),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
    ] {
        assert_eq!(
            resolve_operand_marker(markers.iter().copied(), kind, 7)
                .map(crate::records::SketchInputEntity::id),
            Some("indexed")
        );
    }

    let duplicate = point("duplicate", 7, 101);
    for kind in [
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_814C),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_8152),
    ] {
        assert!(resolve_operand_marker([&indexed, &duplicate], kind, 7).is_none());
    }
    assert!(resolve_operand_marker(
        [&local],
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_814C),
        7,
    )
    .is_none());
}

#[test]
fn relation_point_operands_use_object_index_before_local_identifier() {
    let marker = |id: &str, object_index, local_id, kind| {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker = SketchInputEntity::new(marker_id, marker_parent, 0, 0, kind);
        constructed_marker.feature_ref = Some("feature".into());
        constructed_marker = constructed_marker.with_test_identity(object_index, local_id);
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m = matches!(
            kind,
            SketchInputKind::Point | SketchInputKind::ConstrainedPoint
        )
        .then(|| cadmpeg_ir::units::FiniteVector::new([1.0, 2.0]).unwrap());
        constructed_marker.links = None;
        constructed_marker
    };
    let indexed = marker("indexed", Some(7), Some(100), SketchInputKind::Point);
    let local = marker("local", Some(8), Some(7), SketchInputKind::Point);
    let colliding_line = marker(
        "colliding-line",
        Some(7),
        Some(7),
        SketchInputKind::LineOrCircle,
    );
    let relation = marker(
        "relation",
        Some(9),
        Some(9),
        SketchInputKind::Relation(SketchRelationKind::Distance),
    );
    let markers = [&indexed, &local, &colliding_line, &relation];

    for kind in [
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_80AC),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_80D5),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_8138),
    ] {
        assert_eq!(
            resolve_operand_marker(markers.iter().copied(), kind, 7)
                .map(crate::records::SketchInputEntity::id),
            Some("indexed")
        );
        assert_eq!(
            resolve_operand_marker(markers.iter().copied(), kind, 9)
                .map(crate::records::SketchInputEntity::id),
            Some("relation")
        );
    }
}

#[test]
fn relation_point_operand_rejects_ambiguous_indexed_points() {
    let marker = |id: &str| {
        operand_marker(
            id,
            0,
            (Some(7), None),
            SketchInputKind::Point,
            Some([1.0, 2.0]),
        )
    };
    let first = marker("first");
    let second = marker("second");
    for kind in [
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_80AC),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_80D5),
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_8138),
    ] {
        assert!(resolve_operand_marker([&first, &second], kind, 7).is_none());
    }
}

#[test]
fn point_operand_follows_relation_handle_graph_and_excludes_its_sibling() {
    let marker = |id: &str, local_id, kind, links: &[&str]| {
        let mut marker = operand_marker(id, 0, (None, local_id), kind, None);
        marker.links = crate::records::SketchInputLinks::new(
            0,
            links
                .iter()
                .map(|target| SketchInputLink {
                    local_id: 0,
                    entity_ref: (*target).into(),
                })
                .collect(),
        );
        marker
    };
    let markers = [
        marker("first", Some(5), SketchInputKind::Point, &[]),
        marker("second", Some(1), SketchInputKind::Point, &[]),
        marker(
            "relation-2",
            Some(2),
            SketchInputKind::Relation(SketchRelationKind::Distance),
            &["relation-0"],
        ),
        marker(
            "relation-0",
            Some(0),
            SketchInputKind::Relation(SketchRelationKind::Distance),
            &["second"],
        ),
    ];
    let operands = [
        FeatureInputOperand {
            kind: FeatureInputOperandKind::D6,
            entity_index: 0,
            offset: 0,
            reference_ref: "first-ref".into(),
            entity_ref: None,
        },
        FeatureInputOperand {
            kind: FeatureInputOperandKind::D6,
            entity_index: 2,
            offset: 0,
            reference_ref: "second-ref".into(),
            entity_ref: None,
        },
    ];
    let resolved = resolve_scalar_operand_markers(&markers, &operands);
    assert_eq!(
        resolved[0].map(crate::records::SketchInputEntity::id),
        Some("first")
    );
    assert_eq!(
        resolved[1].map(crate::records::SketchInputEntity::id),
        Some("second")
    );

    let duplicate = [
        operands[1].clone(),
        FeatureInputOperand {
            kind: FeatureInputOperandKind::D6,
            entity_index: 1,
            offset: 0,
            reference_ref: "known-second-ref".into(),
            entity_ref: None,
        },
    ];
    let resolved = resolve_scalar_operand_markers(&markers, &duplicate);
    assert_eq!(
        resolved[0].map(crate::records::SketchInputEntity::id),
        Some("first")
    );
    assert_eq!(
        resolved[1].map(crate::records::SketchInputEntity::id),
        Some("second")
    );
}

#[test]
fn curve_operand_selects_an_arc_by_local_identifier() {
    let markers = [
        operand_marker(
            "line-11",
            0,
            (None, Some(11)),
            SketchInputKind::LineOrCircle,
            Some([0.0, 0.0]),
        ),
        operand_marker(
            "arc-3",
            1,
            (None, Some(3)),
            SketchInputKind::Arc,
            Some([1.0, 1.0]),
        ),
    ];
    assert_eq!(
        resolve_operand_marker(
            &markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_8DDA),
            3,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("arc-3")
    );
}

#[test]
fn curve_operand_follows_a_unique_local_reference_handle() {
    let markers = [
        operand_marker(
            "line-11",
            0,
            (None, Some(11)),
            SketchInputKind::LineOrCircle,
            Some([0.0, 0.0]),
        ),
        operand_marker(
            "arc-8",
            1,
            (None, Some(8)),
            SketchInputKind::Arc,
            Some([1.0, 1.0]),
        ),
        {
            let mut marker = operand_marker(
                "reference-3",
                2,
                (None, Some(3)),
                SketchInputKind::Relation(SketchRelationKind::Angle),
                None,
            );
            marker.links = marker_links(0, &[(8, "arc-8")]);
            marker
        },
    ];
    assert_eq!(
        resolve_operand_marker(
            &markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_8DDA),
            3,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("arc-8")
    );
}

#[test]
fn curve_operand_excludes_an_already_resolved_sibling_from_a_reference_handle() {
    let curve = |id: &str, local_id, offset| {
        operand_marker(
            id,
            u32::try_from(offset).expect("offset fits u32"),
            (None, Some(local_id)),
            SketchInputKind::LineOrCircle,
            Some([
                cadmpeg_core::convert::f64_from_u64(offset).expect("offset is exact in f64"),
                0.0,
            ]),
        )
    };
    let markers = [curve("curve-7", 7, 0), curve("curve-5", 5, 1), {
        let mut marker = operand_marker(
            "reference-10",
            2,
            (None, Some(10)),
            SketchInputKind::Relation(SketchRelationKind::Distance),
            None,
        );
        marker.links = marker_links(0, &[(7, "curve-7"), (5, "curve-5")]);
        marker
    }];
    assert!(resolve_operand_marker(
        &markers,
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386),
        10
    )
    .is_none());
    assert_eq!(
        resolve_operand_marker_excluding(
            &markers.iter().collect::<Vec<_>>(),
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386),
            10,
            |id| id == "curve-7"
        )
        .map(crate::records::SketchInputEntity::id),
        Some("curve-5")
    );
}

#[test]
fn exact_local_operand_excludes_an_already_resolved_sibling() {
    let point = |id: &str, offset| {
        operand_marker(
            id,
            u32::try_from(offset).expect("offset fits u32"),
            (None, Some(3)),
            SketchInputKind::Point,
            Some([
                cadmpeg_core::convert::f64_from_u64(offset).expect("offset is exact in f64"),
                0.0,
            ]),
        )
    };
    let markers = [point("first", 0), point("second", 1)];
    assert_eq!(
        resolve_operand_marker_excluding(
            &markers.iter().collect::<Vec<_>>(),
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_BC7C),
            3,
            |id| id == "first"
        )
        .map(crate::records::SketchInputEntity::id),
        Some("second")
    );
}

#[test]
fn e1_operand_uses_unique_native_object_index_when_local_address_is_absent() {
    let curve = operand_marker("curve", 0, (Some(13), None), SketchInputKind::Arc, None);
    assert_eq!(
        resolve_operand_marker(
            std::slice::from_ref(&curve),
            FeatureInputOperandKind::E1,
            13
        )
        .map(crate::records::SketchInputEntity::id),
        Some("curve")
    );
    assert_eq!(
        resolve_operand_marker(
            std::slice::from_ref(&curve),
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386),
            13,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("curve")
    );
}

#[test]
fn line_distance_810f_operand_uses_only_a_unique_line_handle() {
    let marker = |id: &str, object_index, local_id, kind, coordinates_m: Option<[f64; 2]>| {
        operand_marker(id, 0, (object_index, local_id), kind, coordinates_m)
    };
    let line = marker("line", Some(7), None, SketchInputKind::LineOrCircle, None);
    let colliding_point = marker(
        "point",
        Some(7),
        Some(7),
        SketchInputKind::Point,
        Some([1.0, 2.0]),
    );
    let relation = marker(
        "relation",
        Some(8),
        None,
        SketchInputKind::Relation(SketchRelationKind::Vertical),
        None,
    );
    let proxy = marker("proxy", None, Some(9), SketchInputKind::Point, None);
    let markers = [&line, &colliding_point, &relation, &proxy];

    assert_eq!(
        resolve_operand_marker(
            markers.iter().copied(),
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_810F),
            7,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("line")
    );
    assert_eq!(
        resolve_operand_marker(
            markers.iter().copied(),
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_810F),
            8,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("relation")
    );
    assert_eq!(
        resolve_operand_marker(
            markers.iter().copied(),
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_810F),
            9,
        )
        .map(crate::records::SketchInputEntity::id),
        Some("proxy")
    );

    let second_line = marker(
        "second-line",
        Some(7),
        None,
        SketchInputKind::LineOrCircle,
        None,
    );
    assert!(resolve_operand_marker(
        [&line, &second_line],
        FeatureInputOperandKind::Native(NativeOperandTag::TAG_810F),
        7,
    )
    .is_none());
}

#[test]
fn line_distance_operand_uses_an_object_indexed_relation_line_handle() {
    let endpoints = [
        point_operand_marker("first", 1, Some([0.0, 0.0])),
        point_operand_marker("second", 2, Some([1.0, 0.0])),
    ];
    let handle = {
        let mut marker = operand_marker(
            "relation-line-handle",
            16,
            (Some(5), Some(6)),
            SketchInputKind::Relation(SketchRelationKind::Radius),
            None,
        );
        marker.links = links_to(0, &endpoints);
        marker
    };
    let markers = [&endpoints[0], &endpoints[1], &handle];

    assert_eq!(
        resolve_operand_marker(
            markers,
            FeatureInputOperandKind::Native(NativeOperandTag::TAG_8386),
            5
        )
        .map(crate::records::SketchInputEntity::id),
        Some("relation-line-handle")
    );
}

#[test]
fn coordinate_line_handle_uses_its_own_coordinate_and_one_point_link() {
    let point = operand_marker(
        "point",
        1,
        (Some(2), Some(2)),
        SketchInputKind::Point,
        Some([2.0, 0.0]),
    );
    let relation = operand_marker(
        "relation",
        2,
        (Some(3), Some(3)),
        SketchInputKind::Relation(SketchRelationKind::Angle),
        None,
    );
    let marker = {
        let mut marker = operand_marker(
            "line-handle",
            0,
            (Some(1), Some(1)),
            SketchInputKind::Arc,
            Some([1.0, 0.0]),
        );
        marker.links = marker_links(0, &[(3, relation.id()), (2, point.id())]);
        marker
    };
    let markers = HashMap::from([
        (marker.id(), &marker),
        (point.id(), &point),
        (relation.id(), &relation),
    ]);

    assert_eq!(
        coordinate_line_endpoints_with_linked_point(&marker, &markers)
            .map(|endpoints| endpoints.map(crate::records::SketchInputEntity::id)),
        Some(["line-handle", "point"])
    );
}
