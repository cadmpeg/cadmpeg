// SPDX-License-Identifier: Apache-2.0
//! Light nodes that only the `DisplayLists` scene binding identifies.

use super::*;
use crate::test_support::history::with_history;

const SCENE_MARKER: [u8; 12] = [0, 0, 0, 0, 0, 0, 0x30, 0x40, 0, 0, 0, 0];

/// A `DisplayLists` payload that declares `class` and binds `sources` to it.
fn scene_payload(class: &str, sources: &[u32]) -> Vec<u8> {
    let mut payload = vec![0xff, 0xff, 0x01, 0x00];
    payload.extend(u16::try_from(class.len()).unwrap().to_le_bytes());
    payload.extend(class.as_bytes());
    for source in sources {
        payload.extend(SCENE_MARKER);
        payload.extend(source.to_le_bytes());
    }
    payload
}

fn decoded(scene: Option<Vec<u8>>) -> CadIr {
    let mut source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part">
            <Feature Name="Odd" Type="CustomOperation" id="11" Mode="custom"/>
            <Feature Name="Lamp" Type="LocalizedLight" id="116"/>
        </Keywords>"#,
        &[],
    );
    if let Some(scene) = scene {
        source.extend(make_block(0x41, "Contents/DisplayLists", &scene));
    }
    SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap()
        .ir()
        .clone()
}

fn names(ir: &CadIr) -> Vec<&str> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| feature.name.as_deref())
        .collect()
}

#[test]
fn a_node_bound_to_a_light_class_by_the_scene_is_no_feature() {
    let ir = decoded(Some(scene_payload("moDirectionLight_c", &[116])));
    let names = names(&ir);
    assert!(names.contains(&"Odd"), "{names:?}");
    assert!(!names.contains(&"Lamp"), "{names:?}");
}

#[test]
fn a_node_without_a_scene_binding_stays_a_feature() {
    let ir = decoded(None);
    assert!(names(&ir).contains(&"Lamp"));
    let ir = decoded(Some(scene_payload("moDirectionLight_c", &[117])));
    assert!(names(&ir).contains(&"Lamp"));
}
