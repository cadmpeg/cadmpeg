// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};

use crate::test_support::container::{make_block, sldprt_with_body};
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;

#[test]
fn classless_tree_record_keeps_following_extrusions_and_profiles() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
            <Feature Name="Unresolved" Type="SyntheticNode" id="40"/>
            <Sketch Name="ProfileA" Type="Sketch" id="41"/>
            <Extrusion Name="BossA" Type="Extrusion" id="42" DissectableChildren="41"><Dimension Name="D1">12</Dimension></Extrusion>
            <Sketch Name="ProfileB" Type="Sketch" id="43"/>
            <Extrusion Name="BossB" Type="Extrusion" id="44" DissectableChildren="43"><Dimension Name="D1">3</Dimension></Extrusion>
        </Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let features = &decoded.ir().design.features;
    let unresolved = features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Unresolved"))
        .unwrap();
    assert!(matches!(
        unresolved.definition.operation,
        FeatureOperation::Native { .. }
    ));
    for (boss, profile) in [("BossA", "ProfileA"), ("BossB", "ProfileB")] {
        let boss = features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(boss))
            .unwrap();
        let profile = features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(profile))
            .unwrap();
        let FeatureOperation::Extrude(extrude) = &boss.definition.operation else {
            panic!("extrusion");
        };
        let Picks::Named(picks) = &extrude.profile.picks else {
            panic!("profile");
        };
        assert!(matches!(picks.as_slice(), [pick] if matches!(
            &pick.target,
            PickTarget::Native { within: Some(NativeOwner::Feature(id)) } if id == &profile.id
        )));
    }
}
