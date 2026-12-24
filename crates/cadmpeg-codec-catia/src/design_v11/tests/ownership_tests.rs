// SPDX-License-Identifier: Apache-2.0
//! The members that no list holds, and the class of an inline member
//! (`catia.md` §7.3.2, §7.3.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::container::Container;
use cadmpeg_test_support::EditableDecodeResult;

use super::{container, decode, design_findings, entity, has_loss, member, operation};
use crate::loss::CatiaLossCode;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{
    named_stream, part_records, part_with_inline_member, NamedEntity, ANNOTATION_SET,
};

/// The feature that the body lists.
const PAD: u8 = 5;
const AXIS: u8 = 16;
const CURVE: u8 = 17;
const POINT: u8 = 18;
const SET: u8 = 20;

fn admit(stream: &[u8]) -> EditableDecodeResult {
    let result = decode(outer_container_catpart(stream).0, &DecodeOptions::default());
    assert_eq!(design_findings(&result), Vec::<String>::new());
    result
}

/// The features that the container of the set `entity_id` states.
fn members(result: &EditableDecodeResult, kind: &str, entity_id: u32) -> Vec<u32> {
    let members = match container(result.ir(), kind, entity_id) {
        Container::Ordered { members, .. } => members.iter().map(member).collect::<Vec<_>>(),
        Container::Unordered { members, .. } => members.iter().map(member).collect(),
        Container::Unstated { .. } => panic!("a stated container"),
    };
    members.into_iter().map(|(_, entity)| entity).collect()
}

const BODY: &str = "catia:outer:container";
const GROUP: &str = "catia:outer:feature-group";

fn ungrouped(result: &EditableDecodeResult) -> bool {
    has_loss(result, CatiaLossCode::DesignFeaturesUngrouped, "")
}

/// A pad whose direction is the curve [`CURVE`], which goes through [`POINT`].
/// The two owners are those of the curve and of the point.
fn directed_pad([curve, point]: [u8; 2]) -> Vec<NamedEntity> {
    vec![
        NamedEntity::new(PAD, "Pad").one("Direction", AXIS),
        NamedEntity::new(AXIS, "Axis1")
            .one("Direction", CURVE)
            .owned_by(PAD),
        NamedEntity::new(CURVE, "GSMIntersect")
            .one("Element1", POINT)
            .owned_by(curve),
        NamedEntity::new(POINT, "GSMPoint").owned_by(point),
    ]
}

/// A feature that no list holds is in the body of the listed feature on its
/// owner chain, right before that feature and after the features that it
/// selects. The chain goes through operand records.
#[test]
fn an_owned_feature_is_right_before_the_listed_feature_that_owns_it() {
    let mut records = part_records(&[6, PAD], directed_pad([AXIS, CURVE]));
    records.push(NamedEntity::new(6, "GSMPlane"));
    let result = admit(&named_stream(&records));
    assert_eq!(members(&result, BODY, 3), [6, 18, 17, 5]);
    assert_eq!(members(&result, GROUP, 2), [4]);
    assert!(!ungrouped(&result));
}

/// A feature that no list holds and that no feature selects has the same
/// place. The copies of a pattern own such sketches.
#[test]
fn a_sketch_of_a_pattern_copy_is_right_before_the_pattern() {
    let result = admit(&named_stream(&part_records(
        &[PAD, 6],
        vec![
            NamedEntity::new(PAD, "Pad"),
            NamedEntity::new(6, "RectPattern").one("GenerTool", 10),
            NamedEntity::new(10, "GenerativeTool").owned_by(6),
            NamedEntity::new(11, "Pad").owned_by(10),
            NamedEntity::new(12, "PRTSketch")
                .named("Sketch")
                .owned_by(11),
        ],
    )));
    assert_eq!(members(&result, BODY, 3), [5, 12, 6]);
    assert!(!ungrouped(&result));
}

/// A member of a set and a member of the root's own list hold the features
/// that they own in their containers.
#[test]
fn an_owned_feature_is_in_the_unordered_container_of_its_owner() {
    for (listed, kind, id, expected) in [
        (vec![4, 3, SET], BODY, u32::from(SET), vec![17, 18, 30]),
        (vec![4, 3, 30], GROUP, 2, vec![4, 17, 18, 30]),
    ] {
        let mut records = part_records(&[], Vec::new());
        records[0] = NamedEntity::new(2, "MechanicalPart")
            .named("Part1")
            .list("_FtrList", &listed)
            .one("CurrentFeature", 3)
            .one("MainTool", 3)
            .list("_ReferencePlanes", &[4]);
        if listed.contains(&SET) {
            records.push(NamedEntity::new(SET, "GSMTool").list("_FtrList", &[30]));
        }
        records.extend([
            NamedEntity::new(30, "AxisSystem").one("_Origin", POINT),
            NamedEntity::new(POINT, "GSMPoint")
                .one("TypeObject", 31)
                .owned_by(30),
            NamedEntity::new(31, "GSMPointOnCurve")
                .one("Support", CURVE)
                .owned_by(POINT),
            NamedEntity::new(CURVE, "GSMIntersect").owned_by(31),
        ]);
        let result = admit(&named_stream(&records));
        assert_eq!(members(&result, kind, id), expected);
        assert!(!ungrouped(&result));
        assert!(!result
            .ir()
            .design
            .features
            .iter()
            .any(|feature| entity(feature.id.as_str()) == 31));
    }
}

/// The feature that a member of a user feature owns is before the instance,
/// whose members stay contiguous.
#[test]
fn an_owned_feature_does_not_divide_a_user_feature() {
    let mut records = part_records(&[30], directed_pad([AXIS, CURVE]));
    records.push(NamedEntity::new(30, "UdfFeature").list("UdfComponents", &[PAD]));
    let result = admit(&named_stream(&records));
    assert_eq!(members(&result, BODY, 3), [18, 17, 30, 5]);
    assert!(!ungrouped(&result));
}

/// An owner chain that reaches the root or a set before a listed feature, that
/// returns to one of its links, or that ends gives no container.
#[test]
fn a_feature_without_a_listed_owner_is_ungrouped() {
    for owners in [[2, 2], [3, 3], [POINT, CURVE], [40, 40]] {
        let result = admit(&named_stream(&part_records(&[PAD], directed_pad(owners))));
        assert_eq!(members(&result, BODY, 3), [5], "{owners:?}");
        assert_eq!(members(&result, GROUP, 2), [4, 17, 18], "{owners:?}");
        assert!(ungrouped(&result), "{owners:?}");
    }
}

fn inline(lead: u8, tags: [u8; 2], identity: u32) -> Vec<u8> {
    let [name, class] = tags;
    let mut body = vec![lead, name, class, 0xea];
    body.extend(identity.to_le_bytes());
    body.extend([0x82, 0x81, 0x00]);
    body
}

/// A member with an inline body has the class that the second field of the
/// body selects.
#[test]
fn an_inline_member_has_the_class_of_its_body() {
    let body = inline(0x03, [0x39, ANNOTATION_SET], 8);
    let result = admit(&part_with_inline_member(&body));
    assert_eq!(members(&result, GROUP, 2), [4, 8]);
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| entity(feature.id.as_str()) == 8)
        .unwrap();
    assert_eq!(operation(&feature.definition.operation), "catia:CATTPSSet");
    assert!(!has_loss(&result, CatiaLossCode::DesignMembersUnread, ""));
}

/// A body whose class field is outside the catalog states no class.
#[test]
fn an_inline_member_without_a_catalog_class_is_unread() {
    let result = admit(&part_with_inline_member(&inline(0x03, [0x39, 0x70], 8)));
    assert_eq!(members(&result, GROUP, 2), [4, 8]);
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignMembersUnread,
        "has no compact class"
    ));
}
