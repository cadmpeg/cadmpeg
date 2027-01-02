//! Imported base bodies: depth-stop loss accounting and preservation of existing fields.

use super::stream;
use crate::test_support::cstring;
use crate::test_support::history::history;
use crate::test_support::records::history_feature;
use crate::test_support::recursion_depth_policy;
use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_test_support::bytes::push_fields;

fn feature_head(name: &str) -> Vec<u8> {
    let mut bytes = vec![0x01, 0x80];
    bytes.extend(cstring(name));
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&42_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend(cstring(""));
    bytes.extend_from_slice(&[0; 8 + 12 + 35]);
    bytes.extend(cstring(""));
    bytes.extend_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    bytes.extend_from_slice(&[0; 49]);
    bytes.extend_from_slice(&[0x02, 0x00]);
    bytes.extend_from_slice(&[0; 8 + 4]);
    bytes
}

fn base_body_stream_with_parts(trailer: bool, values: &[u32], mark: bool) -> Vec<u8> {
    let class = "moBaseBody_c";
    let mut rest = vec![0xff, 0xff, 0x01, 0x00];
    rest.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    rest.extend_from_slice(class.as_bytes());
    rest.extend(feature_head("Base"));
    rest.extend(base_body_head_bytes(values));
    if !mark {
        return stream(3, &rest);
    }
    rest.extend(base_body_tail_bytes(trailer));
    stream(3, &rest)
}

fn base_body_head_bytes(values: &[u32]) -> Vec<u8> {
    let mut head = Vec::new();
    head.extend_from_slice(&[0; 6]);
    head.extend_from_slice(&1_u16.to_le_bytes());
    head.extend_from_slice(&0_u16.to_le_bytes());
    head.extend_from_slice(&0_u16.to_le_bytes());
    head.extend_from_slice(&0_u32.to_le_bytes());
    head.extend_from_slice(&0_u16.to_le_bytes());
    head.extend_from_slice(&u32::try_from(values.len()).unwrap().to_le_bytes());
    for value in values {
        head.extend_from_slice(&value.to_le_bytes());
    }
    head.extend_from_slice(&[0; 12]);
    head.extend_from_slice(&0_u16.to_le_bytes());
    head.extend_from_slice(&1_u16.to_le_bytes());
    head.extend(std::iter::repeat_n(0, 18));
    head.extend_from_slice(&1_u32.to_le_bytes());
    head
}

fn base_body_tail_bytes(trailer: bool) -> Vec<u8> {
    let mut tail = Vec::new();
    tail.extend_from_slice(&[2, 0x80]);
    for word in [31_u32, 1, 0, 0, 0, 20, 0, 20, 0, 0, 0, 0] {
        tail.extend_from_slice(&word.to_le_bytes());
    }
    if trailer {
        tail.extend(cstring(""));
        tail.extend_from_slice(&7_u32.to_le_bytes());
        tail.extend(cstring("Body"));
    }
    tail
}

fn imported_name_offset() -> usize {
    stream(0, &[]).len() + crate::layout::mfc_new_class_header::LEN + "moBaseBody_c".len()
}

fn imported_history() -> Vec<crate::records::FeatureHistory> {
    vec![history(vec![history_feature(
        "base",
        "Base",
        "Imported",
        Some("moBaseBody_c"),
    )])]
}

#[test]
fn standalone_imported_depth_stops_charge_a_loss_and_keep_existing_fields() {
    use crate::loss::SldprtLossCode;
    use crate::records::{FeatureInputClass, FeatureInputLane, FeatureInputName};
    use crate::resolved_features::imported;
    for limit in [1, 2] {
        let mut bytes = base_body_stream_with_parts(true, &[], true);
        if limit == 2 {
            bytes = base_body_stream_with_parts(false, &[], false);
            push_fields(&mut bytes, "02 80 u32:31 u32:0");
            bytes.extend_from_slice(&[0; 12 + 16 + 8]);
            bytes.extend_from_slice(&[1, 0x80]);
            bytes.extend(cstring("Tail"));
        }
        let policy = recursion_depth_policy(limit);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let reading = super::super::recover_base_body(
            &ctx,
            &bytes,
            imported_name_offset(),
            "Base",
            Some(17000),
        )
        .unwrap();
        assert!(reading.depth_stopped);
        if limit == 1 {
            assert!(reading.body.is_none());
        } else {
            assert_eq!(reading.body.unwrap().properties["BaseBodyHead_h"], "1");
        }
        let lane = FeatureInputLane {
            id: "lane".into(),
            native_payload: bytes.clone().into(),
            classes: vec![FeatureInputClass {
                id: "class".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 6,
                name: "moBaseBody_c".into(),
            }],
            names: vec![FeatureInputName {
                id: "name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: u64::try_from(imported_name_offset()).unwrap(),
                value: "Base".into(),
                object_id: None,
            }],
            configuration: None,
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        };
        let mut histories = imported_history();
        histories[0].features[0].properties.insert(
            cadmpeg_core::text::NonBlankString::new("Kept").unwrap(),
            "value".into(),
        );
        let mut bodies = Vec::new();
        let mut losses = Vec::new();
        imported::recover(
            &ctx,
            &histories,
            &[lane],
            &mut bodies,
            |_| Some(17000),
            &crate::resolved_features::stream_votes::StreamVotes::default(),
            &mut losses,
        )
        .unwrap();
        imported::enrich(&mut histories, &bodies, &mut losses);
        assert_eq!(histories[0].features[0].properties["Kept"], "value");
        assert!(losses.iter().any(|loss| loss.code
            == SldprtLossCode::FeatureInputArchiveWalkStopped.kind()
            && loss.message.contains("Base")
            && loss.message.contains(&format!("nesting limit {limit}"))));
        if limit == 2 {
            assert_eq!(histories[0].features[0].properties["BaseBodyHead_h"], "1");
        }
        assert!(ctx.resource_refusal().is_none());
    }
}

#[test]
fn imported_recovery_reads_with_the_version_of_its_configuration_stream() {
    use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
    use crate::test_support::parasolid::triangle_body;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let mut config = vec![0; 26];
    config[22..].copy_from_slice(&12_000_u32.to_le_bytes());
    let mut source = sldprt_with_body(&triangle_body());
    for (name, payload) in [
        (
            "swXmlContents/KeyWords",
            &br#"<Keywords Name="Part"><Feature Name="Base" id="42"/></Keywords>"#[..],
        ),
        (
            "Contents/Config-0-ResolvedFeatures",
            &base_body_stream_with_parts(true, &[], true),
        ),
        ("Contents/Config-0", &config),
        ("_MO_VERSION_5300/History", &[0; 4]),
    ] {
        source.extend(make_block(0x42, name, payload));
    }
    let decoded = crate::SldprtCodec
        .decode(
            &mut std::io::Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let native = crate::test_support::native::sldprt_native(decoded.ir());
    let base = &native.feature_histories[0].features[0];
    assert_eq!(base.properties["BaseBodyHead_h"], "1");
    assert!(
        !base.properties.contains_key("BaseBodyBlockTailData"),
        "the header of version 12000 reads without a search for its tail: {:?}",
        base.properties
    );
}
