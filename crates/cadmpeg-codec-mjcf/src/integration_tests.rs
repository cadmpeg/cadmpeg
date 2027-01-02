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
fn a_doctype_with_declarations_identifies_and_decodes_a_model() {
    let with_entity = b"<!DOCTYPE mujoco [ <!ENTITY m \"1\"> ]>\n<mujoco model=\"arm\"><worldbody><body name=\"a\"/></worldbody></mujoco>\n";
    let with_quoted_and_commented_delimiters = b"<?xml version=\"1.0\"?>\n<!DOCTYPE mujoco [\n  <!ENTITY a \"] >\">\n  <!ENTITY b '] >'>\n  <!-- comment ]> -->\n  <?pi ]> ?>\n]>\n<mujoco model=\"arm\"><worldbody><body name=\"a\"/></worldbody></mujoco>\n";
    for sample in [&with_entity[..], &with_quoted_and_commented_delimiters[..]] {
        assert_eq!(confidence(&MjcfCodec, sample), Confidence::High);
        let decoded = decode(sample).unwrap();
        assert_eq!(attribute(&decoded, "mjcf.model"), Some("arm"));
        assert_eq!(attribute(&decoded, "mjcf.body_elements"), Some("1"));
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

fn build_chain_ir(link_count: usize) -> cadmpeg_ir::CadIr {
    use cadmpeg_ir::design::construction::FrameAxis;
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
    use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
    use cadmpeg_ir::design::ops::shared::{
        AxisLimits, Bounds, Joint, JointConnector, JointKind, JointMotion, JointOffset,
    };
    use cadmpeg_ir::design::selection::{Anchor, OccurrencePath};
    use cadmpeg_ir::ids::{
        Identity, IdentityKey, MassPropertiesId, OccurrenceId, ProductDefinitionId, RigidBodyId,
    };
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::physics::{MassProperties, PhysicsTarget, PrincipalInertia, RigidBody};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::scalar::{Angle, FinitePoint3, NonNegativeReal, PositiveReal};
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::{CadIr, ExternalDocument};

    let mut ir = CadIr::empty();
    let root_id = ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("test", "chain", "root"),
        cadmpeg_ir::identity_key!("root"),
    );
    let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);
    root_def.source_name = Some("chain".to_owned());

    let mut occ_ids = Vec::with_capacity(link_count);
    for i in 0..link_count {
        let name = format!("l{i}");
        let def_id = ProductDefinitionId::compose(
            &cadmpeg_ir::identity_namespace!("test", "chain", "def"),
            IdentityKey::encode_segment(&name),
        );
        let occ_id = OccurrenceId::compose(
            &cadmpeg_ir::identity_namespace!("test", "chain", "occ"),
            IdentityKey::encode_segment(&name),
        );
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(ProductDefinitionKind::Part);
        def.source_name = Some(name.clone());
        ir.model.product_definitions.push(def);

        // 0.1 m = 100.0 mm step along +Z per link.
        let z_mm = f64::from(u32::try_from(i).expect("index fits u32")) * 100.0;
        let xform = Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z_mm],
        ])
        .expect("valid transform");
        let mut occ = Occurrence::new(occ_id.clone(), def_id, Some(xform));
        occ.name = Some(name.clone());
        ir.model.occurrences.push(occ);
        root_def.occurrences.push(occ_id.clone());

        let mut mp = MassProperties::new(
            MassPropertiesId::compose(
                &cadmpeg_ir::identity_namespace!("test", "chain", "mass"),
                IdentityKey::encode_segment(&name),
            ),
            PhysicsTarget::Occurrence {
                occurrence: occ_id.clone(),
            }
            .into(),
        );
        mp.mass = PositiveReal::new(1.0);
        mp.center_of_mass = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0));
        let moment = NonNegativeReal::new(1_000_000.0).expect("positive moment");
        mp.inertia = Some(PrincipalInertia::new([moment; 3]));
        ir.model.mass_properties.push(mp);

        ir.model.rigid_bodies.push(RigidBody::new(
            RigidBodyId::compose(
                &cadmpeg_ir::identity_namespace!("test", "chain", "rb"),
                IdentityKey::encode_segment(&name),
            ),
            PhysicsTarget::Occurrence {
                occurrence: occ_id.clone(),
            }
            .into(),
            false,
            true,
            false,
        ));
        occ_ids.push(occ_id);
    }
    ir.model.product_definitions.insert(0, root_def);

    let step_mm = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 100.0],
    ])
    .expect("step transform");
    let bounds = Bounds::literal(Angle::new(-1.0), Angle::new(1.0))
        .expect("valid bounds")
        .expect("non-empty bounds");
    assert!(link_count >= 1, "chain needs at least one link");
    let joint_count = link_count - 1;
    let mut features = Vec::with_capacity(joint_count);
    for i in 0..joint_count {
        let jname = format!("j{i}");
        let p_path: OccurrencePath = [occ_ids[i].clone()].into_iter().collect();
        let c_path: OccurrencePath = [occ_ids[i + 1].clone()].into_iter().collect();
        let joint = Joint::new(
            [
                JointConnector::on_component(Some(p_path), Anchor::Current, step_mm),
                JointConnector::on_component(Some(c_path), Anchor::Current, Transform::identity()),
            ],
            JointKind::Motion {
                motion: JointMotion::Revolute { axis: FrameAxis::Y },
                axes: None,
                offset: JointOffset::new(),
                limits: vec![AxisLimits::Rotation {
                    axis: FrameAxis::Y,
                    limits: Some(bounds.clone()),
                    rest: None,
                }],
                drives: Vec::new(),
            },
        );
        let fid = FeatureId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("test", "chain", "joint"),
            IdentityKey::encode_segment(&jname),
        ));
        let mut feature = Feature::new(
            fid,
            FeatureDefinition::new(FeatureOperation::Joint(Box::new(joint))),
        );
        feature.name = Some(jname);
        features.push(feature);
    }
    let container = ContainerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("test", "chain", "container"),
        cadmpeg_ir::identity_key!("joints"),
    ));
    ir.add_scope_group(&root_id, container, features);
    ir.finalize();
    ir
}

fn xml_max_body_depth(xml: &str) -> usize {
    let doc = roxmltree::Document::parse(xml).expect("valid XML");
    let worldbody = doc
        .descendants()
        .find(|n| n.has_tag_name("worldbody"))
        .expect("worldbody");
    let mut stack: Vec<_> = worldbody
        .children()
        .filter(|n| n.has_tag_name("body"))
        .map(|n| (n, 1usize))
        .collect();
    let mut max_depth = 0;
    while let Some((node, depth)) = stack.pop() {
        max_depth = max_depth.max(depth);
        for child in node.children().filter(|n| n.has_tag_name("body")) {
            stack.push((child, depth + 1));
        }
    }
    max_depth
}

#[test]
fn deep_chain_of_520_links_cuts_within_limit_and_round_trips_cleanly() {
    use cadmpeg_check::validate::validate_neutral;
    use cadmpeg_ir::report::Severity;

    // 496-link boundary: uncut, zero model.too-deep.
    let ir_496 = build_chain_ir(496);
    let plan_496 = Encoder::plan(&MjcfCodec, EncodeInput::new(&ir_496, None)).expect("plan 496");
    assert!(
        plan_496
            .report()
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != "model.too-deep"),
        "496-link chain should not emit model.too-deep"
    );
    let mut bytes_496 = Vec::new();
    plan_496.write_to(&mut bytes_496).expect("write 496");
    let xml_496 = std::str::from_utf8(&bytes_496).expect("utf-8");
    assert_eq!(xml_max_body_depth(xml_496), 496);

    // 496 nested <body> elements sit at XML element depth 499, above the
    // default 256 desktop XML recursion ceiling but within parse.rs's 512 cap.
    let mut deep_opts = DecodeOptions::default();
    deep_opts.policy.limits.max_recursion_depth = 512;
    let decoded_496 = MjcfCodec
        .decode(&mut Cursor::new(&bytes_496), &deep_opts)
        .expect("round-trip decode of 496-link MJCF");
    assert!(decoded_496.report().losses.is_empty());

    // 520-link chain: cut to <= 496 depth, honest model.too-deep loss, exact round-trip.
    let ir_520 = build_chain_ir(520);
    let plan_520 = Encoder::plan(&MjcfCodec, EncodeInput::new(&ir_520, None)).expect("plan 520");
    let too_deep = plan_520
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "model.too-deep")
        .expect("520-link chain must report mjcf/model.too-deep");
    assert!(too_deep.message.contains("496"), "{}", too_deep.message);
    assert!(too_deep.message.contains("520"), "{}", too_deep.message);
    assert!(
        too_deep.message.contains("1 stiff weld cut"),
        "{}",
        too_deep.message
    );
    assert!(too_deep.message.contains("URDF"), "{}", too_deep.message);

    let mut bytes_520 = Vec::new();
    plan_520.write_to(&mut bytes_520).expect("write 520");
    let xml_520 = std::str::from_utf8(&bytes_520).expect("utf-8");
    assert!(
        xml_max_body_depth(xml_520) <= 496,
        "emitted 520-link MJCF exceeded 496 nested bodies"
    );

    let decoded = MjcfCodec
        .decode(&mut Cursor::new(&bytes_520), &deep_opts)
        .expect("round-trip decode of cut 520-link MJCF");
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected decode losses: {:#?}",
        decoded.report().losses
    );
    let check = validate_neutral(decoded.ir()).expect("validate_neutral");
    let bad: Vec<_> = check
        .findings
        .iter()
        .filter(|f| matches!(f.severity, Severity::Error | Severity::Warning))
        .collect();
    assert!(bad.is_empty(), "check findings: {bad:#?}");

    let end_occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("l519"))
        .expect("decoded l519 occurrence");
    let end_t = end_occ.transform.expect("l519 transform").translation();
    assert!(end_t.x.abs() < 1e-6, "l519 x={}", end_t.x);
    assert!(end_t.y.abs() < 1e-6, "l519 y={}", end_t.y);
    assert!(
        (end_t.z - 51_900.0).abs() < 1e-6,
        "l519 z={} expected 51900.0 mm (51.9 m)",
        end_t.z
    );
}
