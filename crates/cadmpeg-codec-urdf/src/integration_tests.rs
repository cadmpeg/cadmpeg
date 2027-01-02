// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_test_support::assembly::two_cubes;
use cadmpeg_test_support::detection::confidence;

use crate::UrdfCodec;

mod product_state;

const MODEL: &[u8] = b"<?xml version=\"1.0\"?>\n<robot name=\"arm\"><link name=\"a\"/>\
    <link name=\"b\"/><joint name=\"c\" type=\"fixed\"/></robot>";

fn decode(bytes: &[u8]) -> Result<DecodeResult, DecodeFailure> {
    UrdfCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default())
}

fn attribute<'a>(decoded: &'a DecodeResult, key: &str) -> Option<&'a str> {
    let mut attributes = decoded.ir().source.as_ref()?.attributes.iter();
    let (_, value) = attributes.find(|(held, _)| held.as_str() == key)?;
    Some(value.as_str())
}

#[test]
fn the_root_element_identifies_a_model() {
    assert_eq!(confidence(&UrdfCodec, MODEL), Confidence::High);
    let other = b"<mujoco model=\"robot\"/>";
    assert_eq!(confidence(&UrdfCodec, other), Confidence::No);
    let Err(DecodeFailure::Codec(CodecError::WrongFormat(_))) = decode(other) else {
        panic!("an MJCF model is no URDF model");
    };
}

#[test]
fn a_decode_states_the_name_and_the_element_counts() {
    let decoded = decode(MODEL).unwrap();
    for (key, value) in [
        ("urdf.name", "arm"),
        ("urdf.link_elements", "2"),
        ("urdf.joint_elements", "1"),
        ("urdf.mesh_elements", "0"),
    ] {
        assert_eq!(attribute(&decoded, key), Some(value), "{key}");
    }
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "model.decode-pending"));
}

#[test]
fn a_model_names_the_mesh_files_that_the_plan_writes() {
    let ir = two_cubes();
    let plan = Encoder::plan(&UrdfCodec, EncodeInput::new(&ir, None)).expect("plan");
    let mut written = Vec::new();
    plan.write_each(|output, bytes| {
        written.push((output.name.clone(), bytes.to_vec()));
        Ok(())
    })
    .expect("write");
    let ((None, model), meshes) = written.split_last().unwrap() else {
        panic!("the destination names the model");
    };
    assert_eq!(meshes.len(), 2);
    let text = std::str::from_utf8(model).unwrap();
    for (name, bytes) in meshes {
        let name = name.as_ref().unwrap();
        assert!(text.contains(&format!("<mesh filename=\"{name}\"/>")));
        // A cube has at least twelve triangles.
        assert!(bytes.len() >= 84 + 12 * 50);
    }
    // The bodies of a document without components are one part.
    let decoded = decode(model).unwrap();
    assert_eq!(attribute(&decoded, "urdf.link_elements"), Some("1"));
    assert_eq!(attribute(&decoded, "urdf.visual_elements"), Some("2"));
}

#[test]
fn a_value_that_the_document_units_do_not_hold_is_charged() {
    let decoded = decode(
        br#"<robot name="r"><link name="a"><inertial><origin xyz="1e306 0 0"/><mass value="1"/>
        <inertia ixx="1e303" ixy="0" ixz="0" iyy="1" iyz="0" izz="1"/></inertial></link></robot>"#,
    )
    .expect("decode");
    let charged = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "attribute.invalid")
        .count();
    assert_eq!(charged, 2);
    let properties = &decoded.ir().model.mass_properties[0];
    assert!(properties.center_of_mass.is_none() && properties.inertia.is_none());
}

#[test]
fn truncations_and_session_limits_never_panic() {
    use cadmpeg_core::decode::LimitScope;

    for cut in [
        0_usize,
        1,
        8,
        32,
        MODEL.len() / 2,
        MODEL.len().saturating_sub(1),
    ] {
        let slice = MODEL.get(..cut).unwrap_or(MODEL);
        drop(decode(slice));
    }

    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = UrdfCodec
        .decode(&mut Cursor::new(MODEL), &strict)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}

#[test]
fn a_negative_gain_is_charged() {
    let decoded = decode(
        br#"<robot name="r"><link name="a"/><link name="b"/>
        <joint name="j" type="continuous"><parent link="a"/><child link="b"/><dynamics damping="-1"/></joint></robot>"#,
    )
    .expect("decode");
    let charged = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "attribute.invalid")
        .collect::<Vec<_>>();
    assert!(
        matches!(charged[..], [loss] if loss.message.contains("is negative")),
        "{charged:?}"
    );
}
