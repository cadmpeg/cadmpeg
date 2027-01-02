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
fn a_doctype_with_declarations_identifies_and_decodes_a_model() {
    let with_entity =
        b"<!DOCTYPE robot [ <!ENTITY m \"1\"> ]>\n<robot name=\"r\"><link name=\"a\"/></robot>\n";
    let with_quoted_and_commented_delimiters =
        b"<?xml version=\"1.0\"?>\n<!DOCTYPE robot [\n  <!ENTITY a \"] >\">\n  <!ENTITY b '] >'>\n  <!-- comment ]> -->\n  <?pi ]> ?>\n]>\n<robot name=\"r\"><link name=\"a\"/></robot>\n";
    for sample in [&with_entity[..], &with_quoted_and_commented_delimiters[..]] {
        assert_eq!(confidence(&UrdfCodec, sample), Confidence::High);
        let decoded = decode(sample).unwrap();
        assert_eq!(attribute(&decoded, "urdf.name"), Some("r"));
        assert_eq!(attribute(&decoded, "urdf.link_elements"), Some("1"));
    }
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
fn stem_with_disallowed_xml_character_reports_replacement() {
    let ir = two_cubes();
    let mut input = EncodeInput::new(&ir, None);
    input.stem = Some("arm\u{0001}one");
    let plan = Encoder::plan(&UrdfCodec, input).expect("plan");
    let losses = plan.report().losses.clone();
    let mut written = Vec::new();
    plan.write_each(|output, bytes| {
        written.push((output.name.clone(), bytes.to_vec()));
        Ok(())
    })
    .expect("write");
    let ((None, model), _) = written.split_last().unwrap() else {
        panic!("the destination names the model");
    };
    let text = std::str::from_utf8(model).unwrap();
    assert!(
        text.contains(r#"<mesh filename="arm_one_meshes/"#),
        "{text}"
    );
    assert!(
        losses
            .iter()
            .any(|loss| loss.code.namespace() == "urdf"
                && loss.code.local_code() == "text.characters-omitted"),
        "expected text.characters-omitted loss when replacing disallowed XML characters in mesh folder name: {losses:?}"
    );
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
