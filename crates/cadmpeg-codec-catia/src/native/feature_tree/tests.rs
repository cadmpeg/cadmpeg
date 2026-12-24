use super::CatiaFieldToken::{Tag, Wide};
use super::{
    CatiaFeatureContainer, CatiaFeatureMember, CatiaFeatureReference, CatiaSegmentValue,
    NamedFields,
};
use crate::native::CatiaNative;
use crate::test_support::test_feature_tree::{
    compact, escaped, part, stream, stream_with_catalog, wide, CATALOG, CURRENT_FEATURE, FTR_LIST,
    GSM_PLANE, HYBRID_BODY, MAIN_TOOL, MECHANICAL_PART, MECHANICAL_TOOL, PAD, REFERENCE_PLANES,
};

fn container(native: &CatiaNative, entity_id: u32) -> &CatiaFeatureContainer {
    native
        .feature_containers
        .iter()
        .find(|container| container.entity_id == entity_id)
        .expect("container is read")
}

/// The stored `_FtrList`: the segment's list, an empty list when a complete
/// walk has no such segment, or `None` when it is unread.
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
fn compact_definition_tag_selects_the_class_entry() {
    let native = CatiaNative::decode(&stream(&part()));
    let classes = native
        .entity_records
        .iter()
        .map(|entity| {
            let class = entity.compact_class.as_ref().expect("compact class");
            (
                entity.entity_id,
                class.token,
                class.ordinal,
                class.name.as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        classes,
        [
            (2, Tag(MECHANICAL_PART), 4, "MechanicalPart"),
            (3, Tag(HYBRID_BODY), 11, "HybridBody"),
            (4, Tag(GSM_PLANE), 13, "GSMPlane"),
            (5, Tag(PAD), 12, "Pad"),
            (6, Wide(13), 12, "Pad"),
            (7, Tag(MECHANICAL_TOOL), 10, "MechanicalTool"),
        ]
    );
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
fn compact_definition_admits_each_lead_and_each_field_form() {
    let records = vec![
        (
            2,
            vec![0x08, 0x08, MECHANICAL_TOOL, MECHANICAL_TOOL],
            vec![0xfe],
        ),
        (3, vec![0x10, 0x0c, PAD, PAD], vec![0xfe]),
        (4, vec![0x01, 0x04, HYBRID_BODY, HYBRID_BODY], vec![0xfe]),
        (
            5,
            vec![0x00, 0x00, PAD, 0x32, 0x0d, 0x00, 0x00, 0x00],
            vec![0xfe],
        ),
        (
            6,
            vec![0x00, 0x0c, 0x32, 0x0e, 0x00, 0x00, 0x00, GSM_PLANE],
            vec![0xfe],
        ),
        (7, wide_lead(0x08, 11), vec![0xfe]),
    ];
    let native = CatiaNative::decode(&stream(&records));
    let classes = native
        .entity_records
        .iter()
        .map(|entity| {
            let class = entity.compact_class.as_ref().expect("compact class");
            (entity.entity_id, class.token, class.name.as_str())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        classes,
        [
            (2, Tag(MECHANICAL_TOOL), "MechanicalTool"),
            (3, Tag(PAD), "Pad"),
            (4, Tag(HYBRID_BODY), "HybridBody"),
            (5, Tag(PAD), "Pad"),
            (6, Wide(14), "GSMPlane"),
            (7, Wide(11), "MechanicalTool"),
        ]
    );
}

/// A prefix that is not the compact form names its class by the first token.
/// The bytes after that token are not a second field.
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

fn wide_lead(lead: u8, ordinal: u32) -> Vec<u8> {
    let mut prefix = wide(0x08, ordinal);
    prefix[0] = lead;
    prefix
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
fn part_root_stores_its_in_work_object_and_main_body() {
    let native = CatiaNative::decode(&stream(&part()));
    let root = container(&native, 2);
    let current = token(root, "CurrentFeature").expect("in-work object");
    assert_eq!((current.payload_offset, current.entity_id), (19, 5));
    assert_eq!(
        current
            .target
            .as_ref()
            .and_then(|target| target.class.as_ref())
            .map(|class| class.name.as_str()),
        Some("Pad")
    );
    let main = token(root, "MainTool").expect("main body");
    assert_eq!((main.payload_offset, main.entity_id), (21, 3));
}

#[test]
fn part_root_lists_its_reference_planes_outside_its_sets() {
    let native = CatiaNative::decode(&stream(&part()));
    let root = container(&native, 2);
    let planes = root
        .segments
        .iter()
        .find_map(|segment| match &segment.value {
            CatiaSegmentValue::List(items) if segment.name == "_ReferencePlanes" => Some(items),
            _ => None,
        })
        .expect("reference planes");
    assert_eq!(
        planes
            .iter()
            .map(|plane| (plane.payload_offset, plane.entity_id, plane.persistent_id))
            .collect::<Vec<_>>(),
        [(25, 4, 0)]
    );
    assert_eq!(member_classes(planes), [(4, Some("GSMPlane"))]);
}

#[test]
fn bodies_list_their_features_and_an_empty_body_lists_none() {
    let native = CatiaNative::decode(&stream(&part()));
    let body = container(&native, 3);
    assert_eq!(body.class.name, "HybridBody");
    assert_eq!(
        member_classes(members(body).expect("body members")),
        [(5, Some("Pad")), (6, Some("Pad"))]
    );
    let empty = container(&native, 7);
    assert_eq!(empty.segments, []);
    assert_eq!(empty.unsegmented_payload_offset, None);
    assert_eq!(members(empty), Some(&[][..]));
    assert_eq!(
        native
            .feature_containers
            .iter()
            .map(|container| container.entity_id)
            .collect::<Vec<_>>(),
        [2, 3, 7]
    );
}

#[test]
fn escaped_count_and_entity_tokens_store_the_value_itself() {
    let mut records = part();
    let mut body = vec![FTR_LIST];
    body.extend(escaped(2));
    body.push(0x81);
    body.extend(escaped(5));
    body.extend(escaped(0x2000));
    body.push(0x87);
    body.extend(escaped(0x2001));
    body.push(0xfe);
    records[1].2 = body;
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    let members = members(body).expect("body members");
    assert_eq!(
        member_classes(members),
        [(5, Some("Pad")), (6, Some("Pad"))]
    );
    assert_eq!(members[0].payload_offset, 7);
}

#[test]
fn unresolved_member_keeps_its_stored_identity() {
    let mut records = part();
    let mut body = vec![FTR_LIST, 0x82, 0x81, 0xa0];
    body.extend(escaped(0x2000));
    body.push(0xfe);
    records[1].2 = body;
    let native = CatiaNative::decode(&stream(&records));
    let members = members(container(&native, 3)).expect("body members");
    assert_eq!(members.len(), 1);
    assert_eq!(
        (members[0].entity_id, members[0].persistent_id),
        (31, 0x2000)
    );
    assert_eq!(members[0].target, None);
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
fn a_short_list_is_a_single_token_and_not_members() {
    let mut records = part();
    records[1].2 = vec![FTR_LIST, 0x84, 0x81, 0x86, 0xfe];
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    assert_eq!(members(body), None);
    assert_eq!(body.unsegmented_payload_offset, Some(2));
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

/// A payload that starts with a wide field is segmented from its first byte.
#[test]
fn a_payload_that_starts_with_a_wide_field_is_segmented() {
    let mut records = part();
    let mut body = wide_field(u32::from(FTR_LIST - 0x34) + 1);
    body.extend([0x83, 0x81, 0x86]);
    body.extend(escaped(0x2000));
    body.push(0x87);
    body.extend(escaped(0x2001));
    body.push(0xfe);
    records[1].2 = body;
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    assert_eq!(body.unsegmented_payload_offset, None);
    assert_eq!(body.segments[0].tag, Wide(7));
    assert_eq!(
        member_classes(members(body).expect("body members")),
        [(5, Some("Pad")), (6, Some("Pad"))]
    );
}

/// `FD <entity> <field>` is one field of the record the entity selects, and
/// the walk goes on after it (`catia.md` §7.3.2).
#[test]
fn a_field_of_a_record_is_one_segment_value() {
    let mut records = part();
    let mut body = vec![CURRENT_FEATURE, 0xfd, 0x86, MAIN_TOOL];
    body.extend([FTR_LIST, 0x83, 0x81, 0x86]);
    body.extend(escaped(0x2000));
    body.push(0x87);
    body.extend(escaped(0x2001));
    body.push(0xfe);
    records[1].2 = body;
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    assert_eq!(body.unsegmented_payload_offset, None);
    let CatiaSegmentValue::FieldOf {
        record, tag, name, ..
    } = &body.segments[0].value
    else {
        panic!("a field of a record");
    };
    assert_eq!(
        (record.payload_offset, record.entity_id, *tag, name.as_str()),
        (2, 5, Tag(MAIN_TOOL), "MainTool")
    );
    assert_eq!(
        record
            .target
            .as_ref()
            .and_then(|target| target.class.as_ref())
            .map(|class| class.name.as_str()),
        Some("Pad")
    );
    assert_eq!(body.segments[1].payload_offset, 4);
    assert_eq!(
        member_classes(members(body).expect("body members")),
        [(5, Some("Pad")), (6, Some("Pad"))]
    );
}

/// A persistent identity `E5 <length> <bytes> <token>` is one field value
/// (`catia.md` §7.3).
#[test]
fn a_persistent_identity_is_one_named_field() {
    let native = CatiaNative::decode(&stream(&part()));
    let catalog = &native.catalogs[0];
    let mut payload = vec![CURRENT_FEATURE, 0xe5, 3, 0, 0, 0, 7, 8, 9, 0x85];
    payload.extend([FTR_LIST, 0x83, 0x81, 0x86, 0x81, 0xd1, 0x90, 0x81]);
    payload.extend([MAIN_TOOL, 0x84, 0xfe]);
    for complete in [true, false] {
        let fields = NamedFields::of(&payload, catalog);
        assert_eq!(fields.identity("CurrentFeature"), Some(&[7, 8, 9][..]));
        assert_eq!(fields.list("_FtrList"), Some(&[5, 144][..]));
        assert_eq!(fields.entity("MainTool"), Some(3));
        assert_eq!(fields.is_complete(), complete);
        payload.insert(payload.len() - 1, 0x10);
    }
}

/// A member of a counted list that selects a field of an entity, or no entity,
/// keeps its place (`catia.md` §7.3.2).
#[test]
fn a_member_that_selects_no_entity_keeps_its_place() {
    let native = CatiaNative::decode(&stream(&part()));
    let catalog = &native.catalogs[0];
    let mut payload = vec![CURRENT_FEATURE, 0x84, 0x81, 0x05, 0x86, 0x81];
    payload.extend([0x09, 0x86, MAIN_TOOL, 0x81, 0x05, 0x87, 0x81]);
    payload.extend([FTR_LIST, 0x83, 0x81, 0x05, 0x81, 0x81, 0x05, 0x86, 0x81]);
    payload.extend([MAIN_TOOL, 0x84, 0xfe]);
    let fields = NamedFields::of(&payload, catalog);
    assert_eq!(fields.members("CurrentFeature"), [Some(5), None, Some(6)]);
    assert_eq!(fields.list("CurrentFeature"), None);
    assert_eq!(fields.members("_FtrList"), [None, Some(5)]);
    assert_eq!(fields.members("MainTool"), [Some(3)]);
    assert!(fields.members("Absent").is_empty());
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

/// A member that selects a field of an entity selects no record.
#[test]
fn a_list_member_can_select_a_field_of_its_entity() {
    let mut records = part();
    records[1].2 = vec![
        FTR_LIST, 0x83, 0x81, 0x86, 0x81, 0x09, 0x87, MAIN_TOOL, 0x81, 0xfe,
    ];
    let native = CatiaNative::decode(&stream(&records));
    let body = container(&native, 3);
    assert_eq!(body.unsegmented_payload_offset, None);
    assert_eq!(
        member_classes(members(body).expect("body members")),
        [(5, Some("Pad")), (6, None)]
    );
}

#[test]
fn the_feature_list_is_one_list_field() {
    let native = CatiaNative::decode(&stream(&part()));
    let catalog = &native.catalogs[0];
    let list = [FTR_LIST, 0x83, 0x81, 0x86, 0x81, 0x87, 0xd1, 0x90];
    let read = |parts: &[&[u8]]| {
        NamedFields::of(&parts.concat(), catalog)
            .list("_FtrList")
            .map(<[u32]>::to_vec)
    };
    assert_eq!(read(&[&list, &[0xfe]]), Some(vec![5, 6]));
    assert_eq!(
        read(&[&[REFERENCE_PLANES, 0x82, 0x81, 0x85, 0x81], &list, &[0xfe]]),
        Some(vec![5, 6])
    );
    assert_eq!(read(&[&list, &list, &[0xfe]]), None);
    assert_eq!(read(&[&[FTR_LIST, 0x86, 0xfe]]), None);
    assert_eq!(read(&[&[REFERENCE_PLANES, 0x86, 0xfe]]), None);
}

const RELATION: u8 = 0x43;
const EXPRESSION: u8 = 0x44;
const PARAMIN: u8 = 0x45;
const PARAMOUT: u8 = 0x46;

/// The input and output identities of a relation whose payload lists `input`
/// and entity 5 as inputs and drives `output`.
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
