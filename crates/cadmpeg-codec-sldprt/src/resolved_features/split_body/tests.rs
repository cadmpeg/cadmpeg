// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::{Feature, FeatureInputName, ObjectId};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

const PATH: &str = "corpus/sldprt/extrude_up_to_vertex_low.SLDPRT";
const OTHER_PATH: &str = "corpus/sldprt/extrude_up_to_vertex_high.SLDPRT";
const DOCUMENT_INDEX: u16 = 5;

fn record() -> Vec<u8> {
    let mut bytes = vec![0; head::LEN];
    bytes[head::PREFIX..head::INPUT_OBJECT].copy_from_slice(&head::PREFIX_VALUE);
    bytes[head::INPUT_OBJECT..head::MIDDLE].copy_from_slice(&7u16.to_le_bytes());
    bytes[head::MIDDLE..head::M_VALUE].copy_from_slice(&head::MIDDLE_VALUE);
    bytes[head::M_VALUE..head::SUFFIX].copy_from_slice(&23u32.to_le_bytes());
    bytes[head::SUFFIX..head::STATE].copy_from_slice(&head::SUFFIX_VALUE);
    bytes[head::STATE] = 4;
    bytes[head::END_WORD..].copy_from_slice(&1u32.to_le_bytes());
    bytes
}

#[test]
fn native_head_keeps_reference_m_value_and_state() {
    let mut state = [0; 18];
    state[0] = 4;
    assert_eq!(values(&record()), Some((7, 23, state)));
}

#[test]
fn truncated_or_different_heads_have_no_single_input_reading() {
    let bytes = record();
    for end in 0..bytes.len() {
        assert!(values(&bytes[..end]).is_none());
    }
    for offset in [head::PREFIX, head::MIDDLE, head::SUFFIX, head::END_WORD] {
        let mut bytes = bytes.clone();
        bytes[offset] ^= 2;
        assert!(values(&bytes).is_none());
    }
    for tag in [0x7fff_u16, 0x8001] {
        let mut bytes = record();
        bytes[head::INPUT_OBJECT..head::MIDDLE].copy_from_slice(&tag.to_le_bytes());
        assert!(values(&bytes).is_none());
    }
    let mut bytes = record();
    bytes[head::INPUT_OBJECT..head::MIDDLE].copy_from_slice(&0u16.to_le_bytes());
    let (_, m, state) = values(&record()).unwrap();
    assert_eq!(values(&bytes), Some((0, m, state)));
}

#[test]
fn the_first_matching_head_is_read_in_source_order() {
    let mut bytes = record();
    let mut second = record();
    second[head::M_VALUE..head::SUFFIX].copy_from_slice(&31u32.to_le_bytes());
    bytes.extend_from_slice(&second);
    assert_eq!(first_values(&bytes), values(&record()));
    assert_eq!(first_values(&record()), values(&record()));
}

fn cstring(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let mut bytes = CSTRING_MARKER.to_vec();
    if units.len() < 255 {
        bytes.push(u8::try_from(units.len()).unwrap());
    } else {
        bytes.push(255);
        bytes.extend_from_slice(&u16::try_from(units.len()).unwrap().to_le_bytes());
    }
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// A `moExtObject_c` declaration, the adjacent `moCStringHandle_c`
/// declaration and the path, written at `base`.
fn declared_document(bytes: &mut Vec<u8>, classes: &mut Vec<FeatureInputClass>, path: &str) {
    for name in [DOCUMENT_CLASS, STRING_HANDLE_CLASS] {
        classes.push(FeatureInputClass {
            id: format!("class-{}", classes.len()),
            parent: "lane".into(),
            ordinal: u32::try_from(classes.len()).unwrap(),
            offset: u64::try_from(bytes.len()).unwrap(),
            name: name.into(),
        });
        bytes.extend_from_slice(&[0xff, 0xff, 1, 0]);
        bytes.extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(name.as_bytes());
    }
    bytes.extend(cstring(path));
}

fn document_record(path: &str) -> (Vec<u8>, Vec<FeatureInputClass>) {
    let mut bytes = Vec::new();
    let mut classes = Vec::new();
    declared_document(&mut bytes, &mut classes, path);
    (bytes, classes)
}

fn tag(index: u16) -> [u8; 2] {
    (CLASS_TAG_BIT | index).to_le_bytes()
}

/// A complete `moExtObject_c` object written with class tags.
fn tagged_document(path: &str) -> Vec<u8> {
    let mut bytes = tag(DOCUMENT_INDEX).to_vec();
    bytes.extend(tag(DOCUMENT_INDEX + DECLARATION_INDICES));
    bytes.extend(cstring(path));
    bytes.extend(tag(DOCUMENT_INDEX + DECLARATION_INDICES));
    bytes.extend(cstring("part"));
    bytes.extend(2u16.to_le_bytes());
    bytes.push(0);
    bytes.extend(0u32.to_le_bytes());
    for _ in 0..3 {
        bytes.extend(cstring(""));
    }
    bytes.extend([0; 17]);
    bytes.extend(cstring("Default"));
    bytes.extend([0; 12]);
    bytes
}

fn with_context<T>(
    bytes: &[u8],
    policy: &DecodePolicy,
    read: impl FnOnce(&DecodeContext<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, policy).unwrap();
    read(&ctx)
}

fn paths(
    bytes: &[u8],
    classes: &[FeatureInputClass],
    start: usize,
    end: usize,
) -> (Vec<String>, usize) {
    with_context(bytes, &DecodePolicy::desktop(), |ctx| {
        let tag = document_tag(ctx, bytes, classes).unwrap();
        document_paths(ctx, bytes, classes, tag, start, end).unwrap()
    })
}

#[test]
fn referenced_documents_keep_empty_short_and_extended_cstrings() {
    for path in [String::new(), PATH.into(), "p".repeat(300)] {
        let (bytes, classes) = document_record(&path);
        assert_eq!(paths(&bytes, &classes, 0, bytes.len()), (vec![path], 0));
    }
}

#[test]
fn referenced_document_reads_stay_inside_the_feature() {
    let (bytes, classes) = document_record(PATH);
    assert_eq!(paths(&bytes, &classes, 1, bytes.len()), (vec![], 0));
    assert_eq!(paths(&bytes, &classes, 0, bytes.len() - 1), (vec![], 1));
    assert_eq!(paths(&bytes, &classes[..1], 0, bytes.len()), (vec![], 1));
}

#[test]
fn a_handle_body_that_is_no_cstring_is_unread() {
    let (mut bytes, classes) = document_record(PATH);
    let body = adjacent_handle(0).unwrap() + class_head::LEN + STRING_HANDLE_CLASS.len();
    bytes[body] = 0;
    assert_eq!(paths(&bytes, &classes, 0, bytes.len()), (vec![], 1));
}

#[test]
fn a_path_longer_than_its_bytes_is_unread() {
    let (mut bytes, classes) = document_record("ab");
    let length = adjacent_handle(0).unwrap()
        + class_head::LEN
        + STRING_HANDLE_CLASS.len()
        + CSTRING_MARKER.len();
    bytes[length] = 10;
    assert_eq!(paths(&bytes, &classes, 0, bytes.len()), (vec![], 1));
}

#[test]
fn a_refused_path_retention_refuses_the_decode() {
    let (bytes, classes) = document_record(PATH);
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = 0;
    let refused = with_context(&bytes, &policy, |ctx| {
        document_paths(ctx, &bytes, &classes, DocumentTag::Absent, 0, bytes.len())
    });
    assert!(matches!(refused, Err(CodecError::ResourceLimit(_))));
}

#[test]
fn two_declared_documents_in_one_span_are_both_read() {
    let mut bytes = Vec::new();
    let mut classes = Vec::new();
    declared_document(&mut bytes, &mut classes, PATH);
    declared_document(&mut bytes, &mut classes, OTHER_PATH);
    assert_eq!(
        paths(&bytes, &classes, 0, bytes.len()),
        (vec![PATH.to_owned(), OTHER_PATH.to_owned()], 0)
    );
}

#[test]
fn a_document_written_with_class_tags_is_read_after_the_declared_one() {
    let (mut bytes, classes) = document_record(PATH);
    let tagged = bytes.len();
    bytes.extend(tagged_document(OTHER_PATH));
    with_context(&bytes, &DecodePolicy::desktop(), |ctx| {
        assert_eq!(
            document_tag(ctx, &bytes, &classes).unwrap(),
            DocumentTag::Known(CLASS_TAG_BIT | DOCUMENT_INDEX)
        );
    });
    assert_eq!(
        paths(&bytes, &classes, 0, bytes.len()),
        (vec![PATH.to_owned(), OTHER_PATH.to_owned()], 0)
    );
    assert_eq!(
        paths(&bytes, &classes, tagged, bytes.len()),
        (vec![OTHER_PATH.to_owned()], 0)
    );
}

#[test]
fn a_tag_pair_that_opens_no_complete_document_is_unread() {
    let (mut bytes, classes) = document_record(PATH);
    bytes.extend(tag(DOCUMENT_INDEX));
    bytes.extend(tag(DOCUMENT_INDEX + DECLARATION_INDICES));
    bytes.extend(cstring(OTHER_PATH));
    with_context(&bytes, &DecodePolicy::desktop(), |ctx| {
        assert_eq!(
            document_tag(ctx, &bytes, &classes).unwrap(),
            DocumentTag::Unproven
        );
    });
    assert_eq!(
        paths(&bytes, &classes, 0, bytes.len()),
        (vec![PATH.to_owned()], 1)
    );
}

#[test]
fn a_lane_whose_other_stream_declares_the_document_reads_the_pair_form() {
    // The configuration's other stream declared `moExtObject_c`; this lane
    // writes its documents with class tags only.
    let mut bytes = tagged_document(OTHER_PATH);
    bytes.extend(record());
    with_context(&bytes, &DecodePolicy::desktop(), |ctx| {
        assert_eq!(
            document_tag(ctx, &bytes, &[]).unwrap(),
            DocumentTag::Known(CLASS_TAG_BIT | DOCUMENT_INDEX)
        );
    });
    assert_eq!(
        paths(&bytes, &[], 0, bytes.len()),
        (vec![OTHER_PATH.to_owned()], 0)
    );
}

#[test]
fn a_lane_with_no_pair_form_has_no_document_tag() {
    let bytes = record();
    with_context(&bytes, &DecodePolicy::desktop(), |ctx| {
        assert_eq!(document_tag(ctx, &bytes, &[]).unwrap(), DocumentTag::Absent);
    });
    assert_eq!(paths(&bytes, &[], 0, bytes.len()), (vec![], 0));
}

#[test]
fn a_complete_document_under_another_tag_is_counted_unread() {
    let mut bytes = tagged_document(OTHER_PATH);
    let start = bytes.len();
    bytes.extend(tagged_document(PATH));
    with_context(&bytes, &DecodePolicy::desktop(), |ctx| {
        let known = DocumentTag::Known(CLASS_TAG_BIT | (DOCUMENT_INDEX + 7));
        assert_eq!(
            document_paths(ctx, &bytes, &[], known, start, bytes.len()).unwrap(),
            (vec![], 1)
        );
    });
}

fn feature(id: &str) -> Feature {
    Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: None,
        ordinal: 0,
        name: "Split1".into(),
        kind: "Localized".into(),
        input_class: Some("moSplitBody_c".into()),
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    }
}

fn history(id: &str, features: Vec<Feature>) -> FeatureHistory {
    FeatureHistory {
        id: id.into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features,
    }
}

fn name(ordinal: u32, offset: usize, value: &str) -> FeatureInputName {
    FeatureInputName {
        id: format!("name-{ordinal}"),
        parent: "lane".into(),
        ordinal,
        offset: u64::try_from(offset).unwrap(),
        object_id: ObjectId::from_value(100 + ordinal),
        value: value.into(),
    }
}

fn lane(
    payload: Vec<u8>,
    classes: Vec<FeatureInputClass>,
    names: Vec<FeatureInputName>,
) -> FeatureInputLane {
    FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes,
        names,
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }
}

/// A lane that names the split body at 0, holds `head` and a declared
/// document after it, and names a later object.
fn split_lane(head: Option<Vec<u8>>, path: Option<&str>) -> FeatureInputLane {
    let mut bytes = vec![0; 8];
    if let Some(head) = head {
        bytes.extend(head);
    }
    let mut classes = Vec::new();
    if let Some(path) = path {
        let base = bytes.len();
        let (document, mut declared) = document_record(path);
        for class in &mut declared {
            class.offset += u64::try_from(base).unwrap();
        }
        bytes.extend(document);
        classes = declared;
    }
    bytes.extend([0; 8]);
    let end = bytes.len();
    bytes.extend([0; 8]);
    lane(
        bytes,
        classes,
        vec![name(0, 0, "Split1"), name(1, end, "Body")],
    )
}

fn enriched(histories: &mut [FeatureHistory], lanes: &[FeatureInputLane]) -> Vec<LossNote> {
    let mut losses = Vec::new();
    enrich(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        histories,
        lanes,
        &mut losses,
    )
    .unwrap();
    losses
}

fn count(losses: &[LossNote], code: SldprtLossCode) -> usize {
    losses
        .iter()
        .filter(|note| note.code == code.kind())
        .count()
}

fn property<'a>(feature: &'a Feature, key: &str) -> Option<&'a str> {
    feature.properties.get(key).map(String::as_str)
}

#[test]
fn the_head_and_paths_are_written_onto_the_feature() {
    let mut histories = vec![history("history", vec![feature("split")])];
    let losses = enriched(&mut histories, &[split_lane(Some(record()), Some(PATH))]);
    let feature = &histories[0].features[0];
    assert_eq!(property(feature, "SplitBodyInputObject"), Some("7"));
    assert_eq!(property(feature, "SplitBodyMValue"), Some("23"));
    let mut state = [0; 18];
    state[0] = 4;
    assert_eq!(
        property(feature, "SplitBodyHeadState"),
        Some(cadmpeg_core::text::lower_hex(&state).as_str())
    );
    assert_eq!(
        property(feature, "SplitBodyReferencedDocumentPath0"),
        Some(PATH)
    );
    assert_eq!(property(feature, "SplitBodyReferencedDocumentPath1"), None);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadInferred), 1);
    assert_eq!(
        count(&losses, SldprtLossCode::SplitBodyDocumentsInferred),
        1
    );
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadUnread), 0);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyOperandsUnread), 0);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodySourceValueKept), 0);
}

#[test]
fn a_source_property_is_kept_over_a_different_decoded_value() {
    let mut split = feature("split");
    for (key, value) in [
        (cadmpeg_core::nonblank_literal!("SplitBodyMValue"), "5"),
        (cadmpeg_core::nonblank_literal!("SplitBodyInputObject"), "7"),
        (
            cadmpeg_core::nonblank_literal!("SplitBodyReferencedDocumentPath0"),
            OTHER_PATH,
        ),
    ] {
        split.properties.insert(key, value.into());
    }
    let mut histories = vec![history("history", vec![split])];
    let losses = enriched(&mut histories, &[split_lane(Some(record()), Some(PATH))]);
    let feature = &histories[0].features[0];
    assert_eq!(property(feature, "SplitBodyMValue"), Some("5"));
    assert_eq!(property(feature, "SplitBodyInputObject"), Some("7"));
    assert_eq!(
        property(feature, "SplitBodyReferencedDocumentPath0"),
        Some(OTHER_PATH)
    );
    let kept = losses
        .iter()
        .filter(|note| note.code == SldprtLossCode::SplitBodySourceValueKept.kind())
        .map(|note| note.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(kept
        .iter()
        .any(|message| message.contains("SplitBodyMValue")));
    assert!(kept
        .iter()
        .any(|message| message.contains("SplitBodyReferencedDocumentPath0")));
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadInferred), 1);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadUnread), 0);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyOperandsUnread), 0);
}

#[test]
fn an_unread_head_still_writes_the_paths() {
    let mut histories = vec![history("history", vec![feature("split")])];
    let losses = enriched(&mut histories, &[split_lane(None, Some(PATH))]);
    let feature = &histories[0].features[0];
    assert_eq!(property(feature, "SplitBodyMValue"), None);
    assert_eq!(
        property(feature, "SplitBodyReferencedDocumentPath0"),
        Some(PATH)
    );
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadUnread), 1);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadInferred), 0);
}

#[test]
fn the_first_lane_with_a_head_supplies_it() {
    let mut second = record();
    second[head::M_VALUE..head::SUFFIX].copy_from_slice(&31u32.to_le_bytes());
    let mut histories = vec![history("history", vec![feature("split")])];
    let losses = enriched(
        &mut histories,
        &[
            split_lane(None, None),
            split_lane(Some(record()), None),
            split_lane(Some(second), None),
        ],
    );
    assert_eq!(
        property(&histories[0].features[0], "SplitBodyMValue"),
        Some("23")
    );
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadInferred), 1);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadUnread), 0);
}

#[test]
fn lanes_that_repeat_a_feature_add_each_path_once() {
    let mut histories = vec![history("history", vec![feature("split")])];
    let losses = enriched(
        &mut histories,
        &[
            split_lane(Some(record()), Some(PATH)),
            split_lane(Some(record()), Some(PATH)),
            split_lane(None, Some(OTHER_PATH)),
        ],
    );
    let feature = &histories[0].features[0];
    assert_eq!(
        property(feature, "SplitBodyReferencedDocumentPath0"),
        Some(PATH)
    );
    assert_eq!(
        property(feature, "SplitBodyReferencedDocumentPath1"),
        Some(OTHER_PATH)
    );
    assert_eq!(property(feature, "SplitBodyReferencedDocumentPath2"), None);
    let inferred = losses
        .iter()
        .filter(|note| note.code == SldprtLossCode::SplitBodyDocumentsInferred.kind())
        .collect::<Vec<_>>();
    assert_eq!(inferred.len(), 1);
    assert!(inferred[0].message.contains("2 document paths"));
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadInferred), 1);
}

#[test]
fn a_feature_id_in_two_histories_gets_the_same_values_in_each() {
    let mut histories = vec![
        history("first", vec![feature("split")]),
        history("second", vec![feature("split")]),
    ];
    let losses = enriched(&mut histories, &[split_lane(Some(record()), Some(PATH))]);
    for history in &histories {
        let feature = &history.features[0];
        assert_eq!(
            property(feature, "SplitBodyReferencedDocumentPath0"),
            Some(PATH)
        );
        assert_eq!(property(feature, "SplitBodyReferencedDocumentPath1"), None);
        assert_eq!(property(feature, "SplitBodyMValue"), Some("23"));
    }
    assert_eq!(
        count(&losses, SldprtLossCode::SplitBodyDocumentsInferred),
        1
    );
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadInferred), 1);
}

#[test]
fn a_span_with_no_later_object_start_is_unread() {
    let mut bounded = split_lane(Some(record()), Some(PATH));
    bounded.names.truncate(1);
    let mut histories = vec![history("history", vec![feature("split")])];
    let losses = enriched(&mut histories, &[bounded]);
    let feature = &histories[0].features[0];
    assert_eq!(property(feature, "SplitBodyMValue"), None);
    assert_eq!(property(feature, "SplitBodyReferencedDocumentPath0"), None);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyOperandsUnread), 1);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadUnread), 1);
}

#[test]
fn an_unchanged_enriched_history_writes_its_source_member() {
    let mut histories = vec![history("history", vec![feature("split")])];
    enriched(&mut histories, &[split_lane(Some(record()), Some(PATH))]);
    let source =
        b"\x86<Keywords Name=\"Part\"><Feature Name=\"Split1\" id=\"11\"/></Keywords>".to_vec();
    let retained = [(&histories[0], "Keywords".to_owned(), source.clone())];
    let mut losses = Vec::new();
    let written = crate::history::write::keywords::history_member(
        &histories[0],
        "Keywords",
        &retained,
        &[],
        &mut losses,
        &cadmpeg_core::decode::test_support::service_decode_context(),
    )
    .unwrap();
    assert_eq!(written, Some(source));
    assert!(losses.is_empty());
}

#[test]
fn document_confirmation_propagates_a_depth_stop() {
    use cadmpeg_core::decode::{ResourceDimension, ResourceLimits};
    let bytes = tagged_document(PATH);
    let policy = DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth: 1,
            ..ResourceLimits::desktop()
        },
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let Err(CodecError::ResourceLimit(limit)) =
        complete_document(&ctx, &bytes, 0, DOCUMENT_INDEX | CLASS_TAG_BIT)
    else {
        panic!("document confirmation must propagate the nesting stop");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert!(ctx.resource_refusal().is_none());
}
