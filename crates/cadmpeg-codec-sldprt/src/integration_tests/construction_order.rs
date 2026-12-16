// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn resolved_roster_reorders_siblings_and_retains_absorbed_sketch() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Configuration Name="Default" id="0"/>
        <Feature Name="Later" Type="Custom" id="9"/>
        <Extrusion Name="Boss" Type="BossExtrude" id="7"><Sketch Name="Sketch1" Type="ProfileFeature" id="8"/></Extrusion>
        </Keywords>"#));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moExtrusion_c", "Boss", 7),
            ("moFeature_c", "Later", 9),
            ("moProfileFeature_c", "Sketch1", 8),
        ]),
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = decoded.ir();
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let features = &native.feature_histories[0].features;
    let source_ordered = crate::history::project::source_ordered(&native.feature_histories[0]);
    assert_eq!(
        features
            .iter()
            .map(|feature| feature.name.as_str())
            .collect::<Vec<_>>(),
        ["Boss", "Sketch1", "Later"]
    );
    assert_eq!(features[1].ordinal, features[0].ordinal + 1);
    assert_eq!(
        crate::history::project::feature_ordinal(&features[1], source_ordered),
        crate::history::project::feature_ordinal(&features[0], source_ordered) + 1
    );
    assert!(
        crate::history::project::feature_ordinal(&features[1], source_ordered)
            < crate::history::project::feature_ordinal(&features[2], source_ordered)
    );
    let names = ir
        .design
        .containers
        .iter()
        .flat_map(|container| match container {
            cadmpeg_ir::design::container::Container::Ordered { members, .. } => members.as_slice(),
            _ => &[],
        })
        .filter_map(|member| match member {
            cadmpeg_ir::design::refs::Member::Feature(id) => ir
                .design
                .features
                .iter()
                .find(|feature| feature.id == *id)?
                .name
                .as_deref(),
            cadmpeg_ir::design::refs::Member::Container(_) => None,
        })
        .collect::<Vec<_>>();
    let position = |name| {
        names
            .iter()
            .position(|candidate| *candidate == name)
            .unwrap()
    };
    assert!(position("Sketch1") < position("Boss"));
    assert!(position("Boss") < position("Later"));
}

#[test]
fn construction_roster_round_trip_keeps_native_history_digest() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Configuration Name="Default" id="0"/><Feature Name="Later" Type="Custom" id="9"/><Feature Name="Earlier" Type="Custom" id="8"/></Keywords>"#));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moFeature_c", "Earlier", 8),
            ("moFeature_c", "Later", 9),
        ]),
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let history_digest = |ir: &cadmpeg_ir::CadIr| {
        let native = crate::test_support::native::load_under(
            ir.native.namespace("sldprt").unwrap(),
            cadmpeg_core::decode::ResourceLimits::default(),
            ir.tolerances.linear,
        )
        .unwrap();
        cadmpeg_ir::hash::sha256_hex(&serde_json::to_vec(&native.feature_histories).unwrap())
    };
    let digest = history_digest(decoded.ir());
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let reread = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    assert_eq!(history_digest(reread.ir()), digest);
}

#[test]
fn written_parts_have_known_construction_order() {
    let ir = crate::test_support::ir::source_less_cube();
    let plan = SldprtCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "history.construction-order-assumed"));
}

fn names_and_order_losses(source: &[u8]) -> (Vec<String>, usize) {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let native = crate::test_support::native::load_under(
        decoded.ir().native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        decoded.ir().tolerances.linear,
    )
    .unwrap();
    let names = native.feature_histories[0]
        .features
        .iter()
        .map(|feature| feature.name.clone())
        .collect();
    let losses = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "history.construction-order-assumed")
        .count();
    (names, losses)
}

#[test]
fn sole_configuration_roster_orders_a_history_without_an_active_index() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Feature Name="Later" Type="Custom" id="9"/><Feature Name="Earlier" Type="Custom" id="8"/></Keywords>"#));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moFeature_c", "Earlier", 8),
            ("moFeature_c", "Later", 9),
        ]),
    ));
    assert_eq!(
        names_and_order_losses(&source),
        (vec!["Earlier".to_owned(), "Later".to_owned()], 0)
    );
}

#[test]
fn scene_light_outside_the_roster_keeps_its_slot_without_loss() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords><Configuration Name="Default" id="0"/><Feature Name="Light A" Type="Light" id="40"/><Feature Name="Later" Type="Custom" id="9"/><Feature Name="Earlier" Type="Custom" id="8"/></Keywords>"#));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[
            ("moFeature_c", "Earlier", 8),
            ("moFeature_c", "Later", 9),
        ]),
    ));
    let mut scene = vec![0xff, 0xff, 0x01, 0x00];
    scene.extend_from_slice(&18u16.to_le_bytes());
    scene.extend_from_slice(b"moDirectionLight_c");
    scene.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0x30, 0x40, 0, 0, 0, 0]);
    scene.extend_from_slice(&40u32.to_le_bytes());
    source.extend(make_block(0x42, "Contents/DisplayLists", &scene));
    let (names, losses) = names_and_order_losses(&source);
    assert_eq!(names, ["Light A", "Earlier", "Later"]);
    assert_eq!(losses, 0);
}
