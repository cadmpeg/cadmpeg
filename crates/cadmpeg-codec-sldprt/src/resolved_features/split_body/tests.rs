// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::records::{Feature, FeatureInputName, ObjectId};
use crate::test_support::history::bare_feature;
use crate::test_support::history::bare_lane;
use crate::test_support::records::input_class;
use crate::test_support::records::input_name;
use crate::test_support::recursion_depth_policy;
use crate::word::CLASS_TAG_BIT;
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

fn cstring(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let mut bytes = STRING_MARKER.to_vec();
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

fn declared_document(bytes: &mut Vec<u8>, classes: &mut Vec<FeatureInputClass>, path: &str) {
    for name in [DOCUMENT_CLASS, STRING_HANDLE_CLASS] {
        classes.push(FeatureInputClass {
            ordinal: u32::try_from(classes.len()).unwrap(),
            ..input_class(
                &format!("class-{}", classes.len()),
                "lane",
                u64::try_from(bytes.len()).unwrap(),
                name,
            )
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

fn feature(id: &str) -> Feature {
    Feature {
        name: "Split1".into(),
        kind: "Localized".into(),
        input_class: Some("moSplitBody_c".into()),
        ..bare_feature(id)
    }
}

fn history(id: &str, features: Vec<Feature>) -> FeatureHistory {
    FeatureHistory {
        id: id.into(),
        ..crate::test_support::history::history(features)
    }
}

fn name(ordinal: u32, offset: usize, value: &str) -> FeatureInputName {
    FeatureInputName {
        ordinal,
        object_id: ObjectId::from_value(100 + ordinal),
        ..input_name(
            &format!("name-{ordinal}"),
            "lane",
            u64::try_from(offset).unwrap(),
            value,
        )
    }
}

fn lane(
    payload: Vec<u8>,
    classes: Vec<FeatureInputClass>,
    names: Vec<FeatureInputName>,
) -> FeatureInputLane {
    FeatureInputLane {
        native_payload: payload.into(),
        classes,
        names,
        ..bare_lane("lane")
    }
}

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
        &crate::resolved_features::stream_votes::StreamVotes::default(),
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
fn an_unchanged_enriched_history_writes_its_source_member() {
    let mut histories = vec![history("history", vec![feature("split")])];
    enriched(&mut histories, &[split_lane(Some(record()), Some(PATH))]);
    let source =
        b"\x86<Keywords Name=\"Part\"><Feature Name=\"Split1\" id=\"11\"/></Keywords>".to_vec();
    let retained = [(&histories[0], "Keywords".to_owned(), source.clone())];
    let mut losses = Vec::new();
    let written = crate::writer::history_text::keywords::history_member(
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
    use cadmpeg_core::decode::ResourceDimension;
    let bytes = tagged_document(PATH);
    let policy = recursion_depth_policy(1);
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

#[test]
fn lanes_that_give_different_heads_state_no_head() {
    let mut other_record = record();
    other_record[head::M_VALUE..head::SUFFIX].copy_from_slice(&24u32.to_le_bytes());
    let mut other = split_lane(Some(other_record), None);
    other.id = "other".into();
    let mut histories = vec![history("history", vec![feature("split")])];
    let losses = enriched(&mut histories, &[split_lane(Some(record()), None), other]);
    assert_eq!(property(&histories[0].features[0], "SplitBodyMValue"), None);
    assert_eq!(count(&losses, SldprtLossCode::SplitBodyHeadUnread), 1);
}
