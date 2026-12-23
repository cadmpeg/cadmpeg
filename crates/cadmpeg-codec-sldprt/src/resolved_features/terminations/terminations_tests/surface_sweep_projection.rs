//! Surface sweep profile projection.

use crate::test_support::container::{make_block, sldprt_with_body};
use crate::test_support::history::resolved_feature_classes_with_ids;
use crate::test_support::parasolid::triangle_body;
use crate::SldprtCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};
use std::io::Cursor;

#[test]
fn component_reference_curve_is_a_native_sweep_path() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords>
        <Feature Name="Helix1" Type="Helix/Spiral" id="119"/>
        <Feature Name="Surface-Sweep1" Type="Surface-Sweep" id="137"/>
    </Keywords>"#,
    ));
    let mut resolved = resolved_feature_classes_with_ids(&[
        ("moHelix_c", "Helix1", 119),
        ("moSweepRefSurface_c", "Surface-Sweep1", 137),
    ]);
    resolved.extend_from_slice(&[0xdd, 0x94, 0xff, 0xff, 1, 0]);
    let class = b"moCompReferenceCurve_c";
    resolved.extend_from_slice(
        &u16::try_from(class.len())
            .expect("class name length fits u16")
            .to_le_bytes(),
    );
    resolved.extend_from_slice(class);
    let prefix = resolved.len();
    resolved.resize(prefix + 133, 0);
    resolved[prefix..prefix + 10].copy_from_slice(&[0x2b, 0x80, 0x02, 0, 0, 0, 0, 0, 0, 0]);
    resolved[prefix + 45..prefix + 61].fill(0xff);
    let reference = prefix + 81;
    resolved[reference..reference + 4].copy_from_slice(&119u32.to_le_bytes());
    resolved[reference + 4..reference + 8].copy_from_slice(&0x5edf_5674u32.to_le_bytes());
    resolved[reference + 16..reference + 20].copy_from_slice(&0x65u32.to_le_bytes());
    resolved[reference + 24..reference + 28].fill(0xff);
    for offset in [reference + 32, reference + 36, reference + 40] {
        resolved[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    resolved[reference + 48..reference + 52].copy_from_slice(&[0xf8, 0x2a, 0, 0]);
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let native = crate::test_support::native::load_under(
        decoded.ir().native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        decoded.ir().tolerances.linear,
    )
    .unwrap();
    let (lane, class) = native
        .feature_input_lanes
        .iter()
        .find_map(|lane| {
            lane.classes
                .iter()
                .find(|class| class.name == "moCompReferenceCurve_c")
                .map(|class| (lane, class))
        })
        .unwrap();
    let key = lane
        .id
        .rsplit_once('#')
        .map_or(lane.id.as_str(), |(_, key)| key);
    let expected_path = format!(
        "sldprt:feature-input:component-reference-curve:{key}:{}",
        class.offset
    );
    let helix = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| {
            feature
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Helix1")
        })
        .unwrap();
    let sweep = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| {
            feature
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Surface-Sweep1")
        })
        .unwrap();
    let FeatureOperation::Sweep(sweep) = &sweep.definition.operation else {
        panic!("a sweep")
    };
    let Picks::Named(picks) = &sweep.path.picks else {
        panic!("the named reference path")
    };
    let [path] = picks.as_slice() else {
        panic!("one path")
    };
    assert!(
        matches!(&path.target, PickTarget::Native { within: Some(NativeOwner::Feature(id)) } if id == &helix.id)
    );
    assert!(
        matches!(&path.native.as_ref().unwrap().value, NativeNameValue::Text(value) if value.as_str() == expected_path)
    );
}
