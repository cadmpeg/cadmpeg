use super::{CatiaFeatureContainer, CatiaFeatureMember, CatiaFeatureReference, CatiaSegmentValue};
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{
    compact, escaped, part, stream, stream_with_catalog, wide, CATALOG, CURRENT_FEATURE, FTR_LIST,
    MAIN_TOOL, MECHANICAL_PART, PAD, REFERENCE_PLANES,
};
use crate::wire::tokens::CatiaFieldToken::{Tag, Wide};

fn container(native: &CatiaNative, entity_id: u32) -> &CatiaFeatureContainer {
    native
        .feature_containers
        .iter()
        .find(|container| container.entity_id == entity_id)
        .expect("container is read")
}

fn members(container: &CatiaFeatureContainer) -> Option<&[CatiaFeatureMember]> {
    let mut lists = container
        .segments
        .iter()
        .filter(|segment| segment.name == "_FtrList");
    match (lists.next(), lists.next()) {
        (Some(segment), None) => match &segment.value {
            CatiaSegmentValue::List(members) => Some(members),
            CatiaSegmentValue::Token(_) | CatiaSegmentValue::FieldOf { .. } => None,
        },
        (None, None) if container.unsegmented_payload_offset.is_none() => Some(&[]),
        _ => None,
    }
}

fn token<'c>(
    container: &'c CatiaFeatureContainer,
    name: &str,
) -> Option<&'c CatiaFeatureReference> {
    container
        .segments
        .iter()
        .find_map(|segment| match &segment.value {
            CatiaSegmentValue::Token(token) if segment.name == name => Some(token),
            _ => None,
        })
}

fn member_classes(members: &[CatiaFeatureMember]) -> Vec<(u32, Option<&str>)> {
    members
        .iter()
        .map(|member| {
            (
                member.entity_id,
                member
                    .target
                    .as_ref()
                    .and_then(|target| target.class.as_ref())
                    .map(|class| class.name.as_str()),
            )
        })
        .collect()
}

#[test]
fn compact_definition_rejects_other_prefix_shapes() {
    let records = vec![
        (2, vec![0x00, 0x02, MECHANICAL_PART, 0x39], vec![0xfe]),
        (3, vec![0x00, 0x00, MECHANICAL_PART], vec![0xfe]),
        (4, vec![0x00, 0x00, MECHANICAL_PART, 0x39, 0x00], vec![0xfe]),
        (5, vec![0x20, 0x00, MECHANICAL_PART, 0x39], vec![0xfe]),
        (6, vec![0x00, 0x00, 0x33, 0x39], vec![0xfe]),
        (7, vec![0x00, 0x00, 0x43, 0x39], vec![0xfe]),
        (8, wide(0x00, 0), vec![0xfe]),
        (9, wide(0x00, 16), vec![0xfe]),
        (
            10,
            vec![0x00, 0x00, PAD, 0x32, 0x0d, 0x00, 0x00, 0x00, 0x00],
            vec![0xfe],
        ),
    ];
    let native = CatiaNative::decode(&stream(&records));
    assert_eq!(native.entity_records.len(), 9);
    assert!(native
        .entity_records
        .iter()
        .all(|entity| entity.compact_class.is_none()));
    assert!(native.feature_containers.is_empty());
}

#[test]
fn a_leading_class_token_names_a_record_the_compact_prefix_does_not() {
    let records = vec![
        (2, vec![PAD, 0x80, 0, 0, 0, 0], vec![0xfe]),
        (3, vec![0x32, 13, 0, 0, 0, 0x80, 0, 0, 0, 1], vec![0xfe]),
        (4, vec![0x00, 0x00, PAD], vec![0xfe]),
    ];
    let native = CatiaNative::decode(&stream(&records));
    let classes = native
        .entity_records
        .iter()
        .map(|entity| {
            (
                entity.entity_id,
                entity
                    .compact_class
                    .as_ref()
                    .map(|class| (class.token, class.name.as_str())),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        classes,
        [
            (2, Some((Tag(PAD), "Pad"))),
            (3, Some((Wide(13), "Pad"))),
            (4, None),
        ]
    );
    assert!(native.feature_containers.is_empty());
}

#[test]
fn part_root_lists_its_members_in_stored_order() {
    let native = CatiaNative::decode(&stream(&part()));
    let root = container(&native, 2);
    assert_eq!(root.class.name, "MechanicalPart");
    assert_eq!(root.unsegmented_payload_offset, None);
    assert_eq!(
        root.segments
            .iter()
            .map(|segment| (segment.payload_offset, segment.tag, segment.name.as_str()))
            .collect::<Vec<_>>(),
        [
            (0, Tag(FTR_LIST), "_FtrList"),
            (18, Tag(CURRENT_FEATURE), "CurrentFeature"),
            (20, Tag(MAIN_TOOL), "MainTool"),
            (22, Tag(REFERENCE_PLANES), "_ReferencePlanes"),
        ]
    );
    let members = members(root).expect("root members");
    assert_eq!(
        member_classes(members),
        [
            (4, Some("GSMPlane")),
            (3, Some("HybridBody")),
            (7, Some("MechanicalTool")),
        ]
    );
    assert_eq!(
        members
            .iter()
            .map(|member| (member.payload_offset, member.persistent_id))
            .collect::<Vec<_>>(),
        [(3, 0x1000), (9, 0x1001), (15, 0x7f)]
    );
}

#[test]
fn an_unsegmented_payload_before_the_list_leaves_members_unread() {
    let mut records = part();
    records[1].2 = vec![CURRENT_FEATURE, 0x86, 0x10, 0x86, 0xfe];
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    assert_eq!(body.segments.len(), 1);
    assert_eq!(body.unsegmented_payload_offset, Some(2));
    assert_eq!(members(body), None);
}

#[test]
fn feature_containers_round_trip_through_the_native_wire() {
    let native = CatiaNative::decode(&stream(&part()));
    let wire = cadmpeg_core::serde_erase::json::to_value(&native.feature_containers)
        .expect("serialize containers");
    let back = cadmpeg_core::serde_erase::json::from_value::<Vec<CatiaFeatureContainer>>(wire)
        .expect("containers read back");
    assert_eq!(back, native.feature_containers);
    let entities = cadmpeg_core::serde_erase::json::to_value(&native.entity_records)
        .expect("serialize entities");
    let back = cadmpeg_core::serde_erase::json::from_value::<
        Vec<crate::native::entity_record::CatiaEntityRecord>,
    >(entities)
    .expect("entities read back");
    assert_eq!(back, native.entity_records);
}

/// A wide field `32 <u32le>` selects its catalog entry by one-based ordinal.
fn wide_field(ordinal: u32) -> Vec<u8> {
    let mut field = vec![0x32];
    field.extend_from_slice(&ordinal.to_le_bytes());
    field
}

/// A list ends where a wide field starts, and the wide field is a segment
/// (`catia.md` §7.3.2).
#[test]
fn a_wide_field_after_a_list_ends_the_list() {
    let mut records = part();
    let mut body = vec![FTR_LIST, 0x83, 0x81, 0x86];
    body.extend(escaped(0x2000));
    body.push(0x87);
    body.extend(escaped(0x2001));
    body.extend(wide_field(u32::from(CURRENT_FEATURE - 0x34) + 1));
    body.extend([0x86, 0xfe]);
    records[1].2 = body;
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    assert_eq!(body.unsegmented_payload_offset, None);
    assert_eq!(
        member_classes(members(body).expect("body members")),
        [(5, Some("Pad")), (6, Some("Pad"))]
    );
    assert_eq!(
        body.segments
            .iter()
            .map(|segment| (segment.payload_offset, segment.tag, segment.name.as_str()))
            .collect::<Vec<_>>(),
        [
            (0, Tag(FTR_LIST), "_FtrList"),
            (15, Wide(8), "CurrentFeature"),
        ]
    );
    assert_eq!(
        token(body, "CurrentFeature").map(|token| token.entity_id),
        Some(5)
    );
}

/// `E5 <length:u32le> <bytes>` before an identity.
const DESCRIPTOR: [u8; 8] = [0xe5, 3, 0, 0, 0, 7, 8, 9];

/// An entity token with a descriptor is the value of its field, and the walk
/// goes on after it (`catia.md` §7.3.2).
/// The number after a descriptor belongs to another document, and the member
/// keeps its place.
#[test]
fn a_descriptor_before_the_feature_list_keeps_the_members() {
    let mut records = part();
    let mut body = vec![CURRENT_FEATURE];
    body.extend(DESCRIPTOR);
    body.extend([0x86, MAIN_TOOL, 0x05]);
    body.extend(DESCRIPTOR);
    body.push(0x81);
    body.extend([FTR_LIST, 0x83, 0x81, 0x05, 0x86, 0x81]);
    body.extend(DESCRIPTOR);
    body.extend([0x87, 0x81, 0xfe]);
    records[1].2 = body;
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    assert_eq!(body.unsegmented_payload_offset, None);
    assert_eq!(
        token(body, "CurrentFeature").map(|token| (token.payload_offset, token.entity_id)),
        Some((9, 0))
    );
    assert_eq!(
        token(body, "MainTool").map(|token| (token.entity_id, token.target.is_none())),
        Some((0, true))
    );
    assert_eq!(
        member_classes(members(body).expect("body members")),
        [(5, Some("Pad")), (0, None)]
    );
}

const RELATION: u8 = 0x43;
const EXPRESSION: u8 = 0x44;
const PARAMIN: u8 = 0x45;
const PARAMOUT: u8 = 0x46;

fn relation(input: &[u8], output: &[u8]) -> Option<(Vec<u32>, u32)> {
    let mut catalog = CATALOG.to_vec();
    catalog.extend(["RelationExpFct", "expression", "paramin", "paramout"]);
    let mut payload = vec![EXPRESSION, 0x85, PARAMIN, 0x83, 0x81];
    payload.extend(input);
    payload.extend([0x81, 0x05, 0x86, 0x81, PARAMOUT, 0x82, 0x81]);
    payload.extend(output);
    payload.extend([0x81, 0xfe]);
    let mut records = part();
    records.push((8, compact(0x08, RELATION), payload));
    let native = CatiaNative::decode(&stream_with_catalog(&records, &catalog));
    let relation = native
        .entity_records
        .iter()
        .find(|entity| entity.entity_id == 8)
        .expect("the relation entity")
        .formula_relation()?;
    Some((
        relation
            .inputs
            .iter()
            .map(|input| input.reference.entity_id())
            .collect(),
        relation.output_entity.reference.entity_id(),
    ))
}

/// A parameter with a descriptor has identity zero. It keeps its position in
/// the list, and the relation keeps its other parameters (`catia.md` §7.2).
#[test]
fn a_relation_reads_parameters_with_descriptors() {
    let plain = [&[0x05][..], &DESCRIPTOR, &[0x81]].concat();
    let after = [&[0x07, 0x81][..], &DESCRIPTOR].concat();
    let field = [&[0x09][..], &DESCRIPTOR, &[0x81, PAD]].concat();
    for external in [plain, after, field] {
        assert_eq!(
            relation(&external, &[0x05, 0x87]),
            Some((vec![0, 5], 6)),
            "{external:02x?}"
        );
        assert_eq!(
            relation(&[0x05, 0x87], &external),
            Some((vec![6, 5], 0)),
            "{external:02x?}"
        );
    }
}

#[test]
fn a_relation_whose_parameter_is_a_field_of_a_record_stays_native() {
    assert_eq!(relation(&[0x09, 0x87, PAD], &[0x05, 0x87]), None);
    assert_eq!(relation(&[0x05, 0x87], &[0x09, 0x87, PAD]), None);
}

#[test]
fn an_unresolvable_field_tag_marks_unsegmented_payload_offset() {
    let mut payload = vec![0x90, 0x85];
    payload.push(0xfe);
    let mut records = part();
    records.push((
        9,
        compact(
            0x08,
            crate::test_support::test_feature_tree::MECHANICAL_TOOL,
        ),
        payload,
    ));
    let native = CatiaNative::decode(&stream(&records));
    let tool = container(&native, 9);
    assert_eq!(tool.unsegmented_payload_offset, Some(0));
}
