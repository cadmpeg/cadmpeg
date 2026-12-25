//! Tests for the `operands` module.

use super::{
    resolve_operand_marker, resolve_operand_marker_excluding, resolve_scalar_operand_markers,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputOperand, FeatureInputOperandKind, SketchInputEntity, SketchInputKind,
    SketchInputLink, SketchRelationKind,
};
use crate::test_support::sketch_records::marker_links;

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
