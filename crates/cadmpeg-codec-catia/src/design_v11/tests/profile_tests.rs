// SPDX-License-Identifier: Apache-2.0
//! Profile sketch selection for compact sketch-based features (`catia.md` §7.3.3).

use cadmpeg_ir::codec::DecodeOptions;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::selection::{Anchor, PickTarget};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_test_support::EditableDecodeResult;

use super::{
    assert_design_survives_cadir, decode, design_findings, entity, has_loss, operation, selections,
};
use crate::loss::CatiaLossCode;
use crate::native::CatiaNative;
use crate::test_support::test_container::outer_container_catpart;
use crate::test_support::test_feature_tree::{compact, escaped, part, CATALOG, FTR_LIST, PAD};
use crate::test_support::test_object_graph::{
    catalog_stream, entity_table_record_with_definition_and_value, object_graph_from_records,
    object_graph_record,
};

/// Zero-based ordinals of the classes a profile part appends to [`CATALOG`].
const SKETCH_CLASS: u32 = 15;
const PROFILE_CLASS: u32 = 16;
const PROFILE_LIST_NAME: u32 = 17;
const SKETCH_NAME: u32 = 19;
const PAD_CLASS: u32 = 12;
const POCKET_TAG: u8 = 0x34 + 18;

/// A record of the part, with the definition of its entity.
struct ProfileRecord {
    entity: u32,
    definition: Vec<u8>,
    object: Vec<u8>,
}

/// A record of `class` with declared name `second` that entity `owner` owns.
fn owned_named(entity: u32, owner: u32, class: u32, second: u32, payload: &[u8]) -> ProfileRecord {
    let class_tag = u8::try_from(0x34 + class).expect("compact class tag");
    let second_tag = u8::try_from(0x34 + second).expect("compact second tag");
    let kind = 0xa4;
    let definition_prefix = [0x00, 0x08, class_tag, second_tag];
    let definition_suffix = [0x03, kind];
    let mut definition = vec![0x7c, 0x05, 0, 0, 0, 0, 0x00, 0x7c, 0x06];
    definition.extend_from_slice(
        &u32::try_from(definition_prefix.len() + definition_suffix.len() + 11)
            .expect("generated 7C06 length")
            .to_le_bytes(),
    );
    definition.extend_from_slice(&definition_prefix);
    definition.push(0xea);
    definition.extend_from_slice(&entity.to_le_bytes());
    definition.extend_from_slice(&definition_suffix);
    definition.extend_from_slice(&[0x7c, 0x07]);
    definition.extend_from_slice(&6_u32.to_le_bytes());
    let total_len = u32::try_from(definition.len()).expect("generated 7C05 length");
    definition[2..6].copy_from_slice(&total_len.to_le_bytes());
    let head = [0x14, 0x01, kind, 0x81 + u8::try_from(owner).expect("owner")];
    ProfileRecord {
        entity,
        definition,
        object: object_graph_record(&head, payload),
    }
}

/// A record of `class` that entity `owner` owns.
fn owned(entity: u32, owner: u32, class: u32, payload: &[u8]) -> ProfileRecord {
    owned_named(entity, owner, class, class, payload)
}

fn paired_object_graph(entities: Vec<Vec<u8>>, objects: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = entities.into_iter().flatten().collect::<Vec<_>>();
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(objects));
    bytes
}

/// A feature record of compact class tag `class`.
fn feature(entity: u32, class: u8, payload: &[u8]) -> ProfileRecord {
    ProfileRecord {
        entity,
        definition: entity_table_record_with_definition_and_value(
            entity,
            &compact(0x08, class),
            &[],
        ),
        object: object_graph_record(&[0x12, 0x82, 0x84], payload),
    }
}

/// The field key that selects catalog entry `name`.
fn field_key(name: u32) -> Vec<u8> {
    let mut key = vec![0x32];
    key.extend((name + 1).to_le_bytes());
    key
}

/// A payload of one `Profile` key for each of `profiles`.
fn profile_keys(profiles: &[u8]) -> Vec<u8> {
    let mut payload = Vec::new();
    for profile in profiles {
        payload.extend(field_key(PROFILE_CLASS));
        payload.push(0x81 + profile);
    }
    payload.push(0xfe);
    payload
}

/// The persistent identity that the body of a profile part lists for `member`.
fn listed_identity(member: u8) -> u32 {
    0x2000 + u32::from(member)
}

/// A `ProfileList` key and the reference list of `members`, each with the
/// identity that the body lists for it.
fn profile_list(members: &[u8]) -> Vec<u8> {
    let mut payload = field_key(PROFILE_LIST_NAME);
    payload.extend([0x81 + u8::try_from(members.len()).unwrap(), 0x81]);
    for member in members {
        payload.push(0x81 + member);
        payload.extend(escaped(listed_identity(*member)));
    }
    payload.push(0xfe);
    payload
}

/// [`profile_list`] of `member` with `identity` as its identity token.
fn profile_list_stating(member: u8, identity: &[u8]) -> Vec<u8> {
    let mut payload = field_key(PROFILE_LIST_NAME);
    payload.extend([0x82, 0x81, 0x81 + member]);
    payload.extend(identity);
    payload.push(0xfe);
    payload
}

/// An object list of `members`.
fn object_list(members: &[u8]) -> Vec<u8> {
    let count = u8::try_from(members.len()).unwrap();
    let mut list = vec![0x3b, 0x81 + count];
    if count != 0 {
        list.push(0x81);
        for member in members {
            list.extend([0x81 + member, 0x81]);
        }
    }
    list.push(0xfe);
    list
}

/// A part whose main body lists `members`, among them entity 5 of compact
/// class tag `solid`; entity 9 is a decoded sketch with `roster` as the
/// payload of its owner record. `records` are added to the graph.
fn profile_part(
    members: &[u8],
    solid: u8,
    roster: &[u8],
    records: Vec<ProfileRecord>,
) -> EditableDecodeResult {
    let listed = |member| escaped(listed_identity(member));
    listed_profile_part(members, listed, solid, roster, records)
}

/// [`profile_part`] with `listed` as the identity token that the body stores
/// for each member.
fn listed_profile_part(
    members: &[u8],
    listed: impl Fn(u8) -> Vec<u8>,
    solid: u8,
    roster: &[u8],
    records: Vec<ProfileRecord>,
) -> EditableDecodeResult {
    let result = sketches_part(members, listed, solid, roster, records);
    assert_eq!(result.ir().design.sketches.len(), 1);
    result
}

/// [`listed_profile_part`] whose `records` can hold more sketches.
fn sketches_part(
    members: &[u8],
    listed: impl Fn(u8) -> Vec<u8>,
    solid: u8,
    roster: &[u8],
    records: Vec<ProfileRecord>,
) -> EditableDecodeResult {
    let mut tree = part();
    tree.remove(4);
    let mut body = vec![FTR_LIST, 0x81 + u8::try_from(members.len()).unwrap(), 0x81];
    for member in members {
        body.push(0x81 + member);
        body.extend(listed(*member));
    }
    body.push(0xfe);
    tree[1].2 = body;
    tree[3].1 = compact(0x08, solid);

    let mut all = tree
        .into_iter()
        .map(|(entity, prefix, payload)| ProfileRecord {
            entity,
            definition: entity_table_record_with_definition_and_value(entity, &prefix, &[]),
            object: object_graph_record(&[0x12, 0x82, 0x84], &payload),
        })
        .collect::<Vec<_>>();
    all.push(owned_named(9, 3, SKETCH_CLASS, SKETCH_NAME, roster));
    all.push(owned(10, 9, SKETCH_CLASS, &[0xfe]));
    for record in records {
        all.retain(|held| held.entity != record.entity);
        all.push(record);
    }
    all.sort_by_key(|record| record.entity);
    let (entities, objects): (Vec<_>, Vec<_>) = all
        .into_iter()
        .map(|record| (record.definition, record.object))
        .unzip();
    let mut bytes = paired_object_graph(entities, &objects);
    let mut catalog = CATALOG.to_vec();
    catalog.extend(["PRTSketch", "Profile", "ProfileList", "Pocket", "Sketch"]);
    bytes.extend(catalog_stream(&catalog));
    let result = decode(outer_container_catpart(&bytes).0, &DecodeOptions::default());
    assert_eq!(design_findings(&result), Vec::<String>::new());
    result
}

/// Entity 5 selects entity 11, its `Profile`, which states `members`.
fn profile_of_five(solid: u8, members: &[u8]) -> Vec<ProfileRecord> {
    vec![
        feature(5, solid, &profile_keys(&[11])),
        owned(11, 5, PROFILE_CLASS, &profile_list(members)),
    ]
}

fn extrudes(result: &EditableDecodeResult) -> Vec<(&str, &Extrude)> {
    result
        .ir()
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => Some((
                feature
                    .native_ref
                    .as_ref()
                    .map_or("", |native| native.as_str()),
                &**extrude,
            )),
            _ => None,
        })
        .collect()
}

fn assert_takes_whole_sketch(result: &EditableDecodeResult) {
    let sketch = result.ir().design.sketches[0].id.clone();
    let (object_ref, extrude) = extrudes(result)[0];
    assert_eq!(
        extrude.profile,
        selections::named(
            Anchor::Input,
            vec![selections::picked(PickTarget::Sketch(sketch))]
        )
        .unwrap()
    );
    assert!(has_loss(
        result,
        CatiaLossCode::DesignProfileContoursAssumed,
        object_ref
    ));
    assert_design_survives_cadir(result.ir());
}

fn assert_profiles_unread(result: &EditableDecodeResult, case: &str, expect_loss: bool) {
    for (_, extrude) in extrudes(result) {
        assert_eq!(extrude.profile, selections::unread(Anchor::Input), "{case}");
    }
    assert!(
        !has_loss(result, CatiaLossCode::DesignProfileContoursAssumed, ""),
        "{case}"
    );
    assert_eq!(
        has_loss(result, CatiaLossCode::DesignProfileUnread, ""),
        expect_loss,
        "{case}"
    );
}

#[test]
fn a_pad_and_a_pocket_take_the_sketch_of_their_profile() {
    for (solid, boolean) in [(PAD, "Extrude NewBody"), (POCKET_TAG, "Extrude Cut")] {
        let result = profile_part(&[9, 5], solid, &[0xfe], profile_of_five(solid, &[9]));
        assert_takes_whole_sketch(&result);
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| entity(feature.id.as_str()) == 5)
            .unwrap();
        assert_eq!(operation(&feature.definition.operation), boolean);
        assert_eq!(feature.unstated, Some(Unstated::Members));
    }
}

#[test]
fn a_sketch_of_several_members_is_taken_whole() {
    let result = profile_part(
        &[9, 5],
        PAD,
        &object_list(&[20, 21]),
        profile_of_five(PAD, &[9]),
    );
    assert_takes_whole_sketch(&result);
}

#[test]
fn a_profile_sketch_listed_after_the_feature_is_placed_before_it() {
    let result = profile_part(&[5, 9], PAD, &[0xfe], profile_of_five(PAD, &[9]));
    assert_takes_whole_sketch(&result);
}

#[test]
fn a_sketch_that_two_features_select_gives_both_the_profile() {
    let mut records = profile_of_five(PAD, &[9]);
    records.push(feature(13, PAD, &profile_keys(&[14])));
    records.push(owned(14, 13, PROFILE_CLASS, &profile_list(&[9])));
    let result = profile_part(&[9, 5, 13], PAD, &[0xfe], records);
    let extrudes = extrudes(&result);
    assert_eq!(extrudes.len(), 2);
    let sketch = &result.ir().design.sketches[0];
    let expected = selections::named(
        Anchor::Input,
        vec![selections::picked(PickTarget::Sketch(sketch.id.clone()))],
    )
    .unwrap();
    for (object_ref, extrude) in extrudes {
        assert_eq!(extrude.profile, expected);
        assert!(has_loss(
            &result,
            CatiaLossCode::DesignProfileContoursAssumed,
            object_ref
        ));
    }
}

#[test]
fn a_profile_that_selects_a_part_of_its_sources_is_unread() {
    let mut followed = profile_list(&[9]);
    followed.truncate(followed.len() - 1);
    followed.extend([0x85, 0x85, 0xfe]);
    let mut extra_field = profile_list(&[9]);
    extra_field.truncate(extra_field.len() - 1);
    extra_field.extend(field_key(SKETCH_NAME));
    extra_field.extend([0x81 + 9, 0xfe]);
    let mut extra_and_tail = extra_field.clone();
    extra_and_tail.truncate(extra_and_tail.len() - 1);
    extra_and_tail.extend([0x85, 0x85, 0xfe]);
    let mut bare = field_key(PROFILE_LIST_NAME);
    bare.extend([0x8a, 0xfe]);
    let mut reference = profile_list(&[9]);
    reference.truncate(reference.len() - 6);
    reference.extend([0x81, 0x85, 0xfe]);
    for (case, payload) in [
        ("an extra field alongside ProfileList", extra_field),
        ("an extra field followed by an unread tail", extra_and_tail),
    ] {
        let records = vec![
            feature(5, PAD, &profile_keys(&[11])),
            owned(11, 5, PROFILE_CLASS, &payload),
        ];
        let result = profile_part(&[9, 5], PAD, &[0xfe], records);
        assert_takes_whole_sketch(&result);
        assert!(
            !has_loss(&result, CatiaLossCode::DesignProfileUnread, ""),
            "{case}"
        );
    }
    for (case, payload) in [
        ("a selector after the list", followed),
        ("two members", profile_list(&[9, 4])),
        ("a reference that is no list", bare),
        ("a reference in place of the identity", reference),
    ] {
        let records = vec![
            feature(5, PAD, &profile_keys(&[11])),
            owned(11, 5, PROFILE_CLASS, &payload),
        ];
        let result = profile_part(&[9, 5], PAD, &[0xfe], records);
        assert_profiles_unread(&result, case, true);
    }
}

#[test]
fn a_sketch_that_the_body_does_not_list_is_placed_before_its_user() {
    let result = profile_part(&[5], PAD, &[0xfe], profile_of_five(PAD, &[9]));
    assert_takes_whole_sketch(&result);
}

#[test]
fn an_earlier_sketch_that_no_profile_selects_keeps_the_profile() {
    let orphan = || owned(13, 3, SKETCH_CLASS, &[0xfe]);
    for members in [&[13, 9, 5][..], &[9, 5, 13][..]] {
        let mut records = profile_of_five(PAD, &[9]);
        records.push(orphan());
        let result = profile_part(members, PAD, &[0xfe], records);
        assert_takes_whole_sketch(&result);
    }
}

#[test]
fn an_earlier_unread_member_keeps_the_selected_sketch_profile() {
    let mut records = profile_of_five(PAD, &[9]);
    // Tag 0x37 selects a blank catalog entry.
    records.push(feature(13, 0x37, &[0xfe]));
    records.push(feature(15, PAD, &profile_keys(&[16])));
    records.push(owned(16, 15, PROFILE_CLASS, &profile_list(&[13])));
    let result = profile_part(&[13, 9, 5, 15], PAD, &[0xfe], records);
    let extrudes = extrudes(&result);
    assert_eq!(extrudes.len(), 2);
    assert_takes_whole_sketch(&result);
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignProfileContoursAssumed,
        extrudes[1].0
    ));
}

#[test]
fn a_profile_that_is_not_one_profile_record_with_one_sketch_is_unread() {
    let pad = |profiles: &[u8]| feature(5, PAD, &profile_keys(profiles));
    let profile = |entity, owner| owned(entity, owner, PROFILE_CLASS, &profile_list(&[9]));
    let unread_cases = [
        ("no Profile key", vec![profile(11, 5)], false),
        (
            "two Profile keys",
            vec![pad(&[11, 13]), profile(11, 5), profile(13, 5)],
            true,
        ),
        (
            "a record of another class",
            vec![pad(&[11]), owned(11, 5, SKETCH_CLASS, &profile_list(&[9]))],
            true,
        ),
        (
            "no ProfileList key",
            vec![pad(&[11]), owned(11, 5, PROFILE_CLASS, &[0xfe])],
            true,
        ),
    ];
    for (case, records, expect_loss) in unread_cases {
        let result = profile_part(&[9, 5], PAD, &[0xfe], records);
        assert_profiles_unread(&result, case, expect_loss);
    }
    let non_sketch = profile_part(&[9, 5], PAD, &[0xfe], profile_of_five(PAD, &[4]));
    assert!(!has_loss(
        &non_sketch,
        CatiaLossCode::DesignProfileContoursAssumed,
        ""
    ));
    let other_owner = profile_part(&[9, 5], PAD, &[0xfe], vec![pad(&[11]), profile(11, 3)]);
    assert_takes_whole_sketch(&other_owner);
    let cycle = profile_part(
        &[9, 5],
        PAD,
        &[0xfe],
        vec![
            owned(5, 11, PAD_CLASS, &profile_keys(&[11])),
            profile(11, 5),
        ],
    );
    assert_takes_whole_sketch(&cycle);
}

/// The object record of entity `entity`.
fn object_record(result: &EditableDecodeResult, entity: u32) -> String {
    let namespace = result.ir().native.namespace_any("catia");
    let native =
        CatiaNative::load(namespace.expect("native namespace")).expect("load CATIA native records");
    native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .find(|record| record.entity_id() == Some(entity))
        .expect("object record")
        .id
        .clone()
}

/// A Pad of entity 5 whose `Profile` states sketch 9 with `identity`.
fn pad_stating(identity: &[u8]) -> Vec<ProfileRecord> {
    vec![
        feature(5, PAD, &profile_keys(&[11])),
        owned(11, 5, PROFILE_CLASS, &profile_list_stating(9, identity)),
    ]
}

#[test]
fn a_profile_member_of_another_identity_takes_no_sketch() {
    let other = listed_identity(9) ^ 1;
    let result = profile_part(&[9, 5], PAD, &[0xfe], pad_stating(&escaped(other)));
    let record = object_record(&result, 11);
    let pick = selections::picked_record(PickTarget::Native { within: None }, &record).unwrap();
    assert_eq!(
        extrudes(&result)[0].1.profile,
        selections::named(Anchor::Input, vec![pick]).unwrap()
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignProfileIdentityMismatch,
        &format!("member {other}, body {}", listed_identity(9))
    ));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignProfileContoursAssumed,
        ""
    ));
    assert!(!has_loss(&result, CatiaLossCode::DesignProfileUnread, ""));
    assert_design_survives_cadir(result.ir());
}

/// An identity of zero, or a sketch that the body does not list, states
/// nothing to compare.
#[test]
fn a_profile_identity_that_one_side_does_not_state_is_not_compared() {
    let stated = escaped(listed_identity(9) ^ 1);
    for (case, result) in [
        (
            "zero in the profile",
            profile_part(&[9, 5], PAD, &[0xfe], pad_stating(&[0x81])),
        ),
        (
            "zero in the body",
            listed_profile_part(&[9, 5], |_| vec![0x81], PAD, &[0xfe], pad_stating(&stated)),
        ),
        (
            "a sketch that the body does not list",
            profile_part(&[5], PAD, &[0xfe], pad_stating(&stated)),
        ),
    ] {
        assert_takes_whole_sketch(&result);
        assert!(
            !has_loss(&result, CatiaLossCode::DesignProfileIdentityMismatch, ""),
            "{case}"
        );
    }
}

/// A `Pad` whose `Profile` names sketch 17 with the identity of sketch 9, and
/// a `Pocket` that states sketch 17 with its own identity.
#[test]
fn a_member_that_names_another_listed_sketch_withholds_only_its_own_feature() {
    let renamed = profile_list_stating(17, &escaped(listed_identity(9)));
    let records = vec![
        feature(5, PAD, &profile_keys(&[11])),
        owned(11, 5, PROFILE_CLASS, &renamed),
        feature(13, POCKET_TAG, &profile_keys(&[14])),
        owned(14, 13, PROFILE_CLASS, &profile_list(&[17])),
        owned_named(17, 3, SKETCH_CLASS, SKETCH_NAME, &[0xfe]),
        owned(18, 17, SKETCH_CLASS, &[0xfe]),
    ];
    let listed = |member| escaped(listed_identity(member));
    let result = sketches_part(&[9, 17, 5, 13], listed, PAD, &[0xfe], records);
    assert_eq!(result.ir().design.sketches.len(), 2);

    let profile_of = |feature: u32| {
        let record = object_record(&result, feature);
        extrudes(&result)
            .into_iter()
            .find(|(object_ref, _)| *object_ref == record)
            .map(|(_, extrude)| extrude.profile.clone())
            .expect("extrude")
    };
    let record = object_record(&result, 11);
    let native = selections::picked_record(PickTarget::Native { within: None }, &record).unwrap();
    assert_eq!(
        profile_of(5),
        selections::named(Anchor::Input, vec![native]).unwrap()
    );
    let sketch = result
        .ir()
        .design
        .sketches
        .iter()
        .find(|sketch| entity(sketch.owner.as_str()) == 17)
        .expect("sketch 17");
    assert_eq!(
        profile_of(13),
        selections::named(
            Anchor::Input,
            vec![selections::picked(PickTarget::Sketch(sketch.id.clone()))]
        )
        .unwrap()
    );
    assert!(has_loss(
        &result,
        CatiaLossCode::DesignProfileIdentityMismatch,
        &format!(
            "member {}, body {}",
            listed_identity(9),
            listed_identity(17)
        )
    ));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignProfileIdentityMismatch,
        &object_record(&result, 13)
    ));
    assert_design_survives_cadir(result.ir());
}

/// The member and the body are the only two copies that are compared.
#[test]
fn a_member_and_a_body_that_agree_on_another_identity_keep_the_sketch() {
    let other = escaped(70_000);
    let listed = |member| {
        if member == 9 {
            other.clone()
        } else {
            escaped(listed_identity(member))
        }
    };
    let result = listed_profile_part(&[9, 5], listed, PAD, &[0xfe], pad_stating(&other));
    assert_takes_whole_sketch(&result);
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignProfileIdentityMismatch,
        ""
    ));
}
