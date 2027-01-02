// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_test_support::assembly::two_cubes;
use cadmpeg_test_support::detection::confidence;

use crate::MjcfCodec;

mod product_state;

const MODEL: &[u8] =
    b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- a <robot> -->\n<mujoco model=\"arm\">\
    <worldbody><body><joint/><geom/><geom/></body></worldbody></mujoco>";

fn decode(bytes: &[u8]) -> Result<DecodeResult, DecodeFailure> {
    MjcfCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default())
}

fn attribute<'a>(decoded: &'a DecodeResult, key: &str) -> Option<&'a str> {
    let mut attributes = decoded.ir().source.as_ref()?.attributes.iter();
    let (_, value) = attributes.find(|(held, _)| held.as_str() == key)?;
    Some(value.as_str())
}

#[test]
fn the_root_element_identifies_a_model() {
    for model in [MODEL, b"<mujoco/>", b"<mujoco>", b"\n <mujoco\tmodel=''>"] {
        assert_eq!(confidence(&MjcfCodec, model), Confidence::High);
    }
    for other in [
        &b"<mujocoinclude>"[..],
        b"<robot name=\"mujoco\"/>",
        b"<!-- <mujoco> -->",
        b"<?xml",
        b"mujoco",
        b"",
    ] {
        assert_eq!(confidence(&MjcfCodec, other), Confidence::No);
        let Err(DecodeFailure::Codec(CodecError::WrongFormat(_))) = decode(other) else {
            panic!("{other:?} is no model");
        };
    }
}

#[test]
fn a_decode_states_the_name_and_the_element_counts() {
    let decoded = decode(MODEL).unwrap();
    for (key, value) in [
        ("mjcf.model", "arm"),
        ("mjcf.body_elements", "1"),
        ("mjcf.joint_elements", "1"),
        ("mjcf.geom_elements", "2"),
        ("mjcf.mesh_elements", "0"),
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
fn a_document_without_physics_becomes_a_model_that_falls() {
    let ir = two_cubes();
    let plan = Encoder::plan(&MjcfCodec, EncodeInput::new(&ir, None)).expect("plan");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    let decoded = decode(&bytes).unwrap();
    // The bodies of a document without components are one part.
    for (key, value) in [
        ("mjcf.body_elements", "1"),
        ("mjcf.joint_elements", "0"),
        ("mjcf.geom_elements", "2"),
        ("mjcf.mesh_elements", "2"),
    ] {
        assert_eq!(attribute(&decoded, key), Some(value), "{key}");
    }
}

#[test]
fn a_value_that_the_document_units_do_not_hold_is_charged() {
    let decoded = decode(
        br#"<mujoco><option gravity="0 0 -1e306"/><worldbody><body name="a">
        <inertial pos="1e306 0 0" mass="1" diaginertia="1e303 1e303 1e303"/>
        </body></worldbody></mujoco>"#,
    )
    .expect("decode");
    let charged = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "attribute.invalid")
        .count();
    assert_eq!(charged, 3);
}

#[test]
fn survives_truncation_invalid_attrs_and_propagates_session_limit() {
    use cadmpeg_core::decode::{InspectOptions, LimitScope};

    let sample = br#"<mujoco model="bound"><compiler inertiagrouprange="5 1"/><worldbody><body name="b"><geom type="sphere" size="0.1"/></body></worldbody></mujoco>"#;
    let decoded = decode(sample).expect("invalid compiler attr must still decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code.local_code() == "attribute.invalid"));

    let len = sample.len();
    for cut in [0, 1, 16, len / 2, len - 1] {
        drop(MjcfCodec.inspect(
            &mut std::io::Cursor::new(&sample[..cut]),
            &InspectOptions::default(),
        ));
        drop(MjcfCodec.decode(
            &mut std::io::Cursor::new(&sample[..cut]),
            &DecodeOptions::default(),
        ));
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = MjcfCodec
        .decode(&mut std::io::Cursor::new(&sample[..]), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}

#[test]
fn a_negative_gain_is_charged() {
    let decoded = decode(
        br#"<mujoco><worldbody><body name="a"><body name="b"><joint name="j" type="hinge"/>
        <geom size="1"/></body></body></worldbody>
        <actuator><position joint="j" kp="-1"/></actuator></mujoco>"#,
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
