// SPDX-License-Identifier: Apache-2.0
use std::io::Cursor;

use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::ids::{ColliderId, ProductDefinitionId, RigidBodyId, TessellationId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::{Collider, ColliderShape, PhysicsTarget, RigidBody};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::{CadIr, ExternalDocument};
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

fn single_mesh_ir(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> CadIr {
    let mut ir = CadIr::empty();
    let def_id = ProductDefinitionId::mint("test:product:def#root").unwrap();
    let mut def = ProductDefinition::root(def_id.clone(), ExternalDocument::default());
    def.source_name = Some("ball".to_owned());
    ir.model.product_definitions.push(def);

    let mesh_id = TessellationId::mint("test:model:mesh#0").unwrap();
    let rows = TessellationMesh::List {
        vertices,
        triangles,
    };
    let mut mesh = Tessellation::new(mesh_id, rows, Vec::new()).unwrap();
    mesh.of = Meshed::definition(def_id.clone());
    ir.model.tessellations.push(mesh);

    let rb_id = RigidBodyId::mint("test:model:rb#0").unwrap();
    ir.model.rigid_bodies.push(RigidBody::new(
        rb_id,
        PhysicsTarget::Definition {
            definition: def_id.clone(),
        }
        .into(),
        false,
        true,
        false,
    ));

    let col_id = ColliderId::mint("test:model:col#0").unwrap();
    ir.model.colliders.push(Collider::new(
        col_id,
        PhysicsTarget::Definition { definition: def_id }.into(),
        ColliderShape::ConvexHull,
        true,
    ));

    ir.finalize();
    ir
}

#[test]
fn encoder_plan_splits_visual_and_hulls_or_reports_oversized_collision_mesh() {
    // 1. Subdivided 130x130 cube (202,800 triangles): visual splits in two,
    //    collision shrinks to a 12-triangle convex hull with no size loss.
    let divs = 130_usize;
    let step = 100.0 / cadmpeg_core::convert::f64_from_index(divs).unwrap();
    let faces = [
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
    ];
    let mut box_verts = Vec::new();
    let mut box_tris = Vec::new();
    for (normal, u_axis, v_axis) in faces {
        let base = u32::try_from(box_verts.len()).unwrap();
        let stride = u32::try_from(divs + 1).unwrap();
        for iy in 0..=divs {
            let v = -50.0 + cadmpeg_core::convert::f64_from_index(iy).unwrap() * step;
            for ix in 0..=divs {
                let u = -50.0 + cadmpeg_core::convert::f64_from_index(ix).unwrap() * step;
                box_verts.push(Point3::new(
                    50.0 * normal[0] + u * u_axis[0] + v * v_axis[0],
                    50.0 * normal[1] + u * u_axis[1] + v * v_axis[1],
                    50.0 * normal[2] + u * u_axis[2] + v * v_axis[2],
                ));
            }
        }
        for iy in 0..divs {
            for ix in 0..divs {
                let iy = u32::try_from(iy).unwrap();
                let ix = u32::try_from(ix).unwrap();
                let a = base + iy * stride + ix;
                let b = a + 1;
                let c = a + stride;
                let d = c + 1;
                box_tris.push([a, b, d]);
                box_tris.push([a, d, c]);
            }
        }
    }
    let box_ir = single_mesh_ir(box_verts, box_tris);
    let mut box_input = EncodeInput::new(&box_ir, None);
    box_input.stem = Some("box");
    let box_plan = Encoder::plan(&UrdfCodec, box_input).expect("plan");
    assert!(box_plan
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "mesh.too-many-triangles"));
    let mut box_written = Vec::new();
    box_plan
        .write_each(|output, bytes| {
            box_written.push((output.name.clone(), bytes.to_vec()));
            Ok(())
        })
        .expect("write");
    let ((None, box_model), box_meshes) = box_written.split_last().unwrap() else {
        panic!("expected URDF root last");
    };
    assert_eq!(box_meshes.len(), 3);
    for (_, bytes) in box_meshes {
        let count = u32::from_le_bytes(bytes[80..84].try_into().unwrap());
        assert!((1..=200_000).contains(&count), "unexpected count {count}");
    }
    let decoded_box = decode(box_model).unwrap();
    assert_eq!(attribute(&decoded_box, "urdf.visual_elements"), Some("2"));
    assert_eq!(
        attribute(&decoded_box, "urdf.collision_elements"),
        Some("1")
    );

    // 2. Smooth 330x330 sphere (217,140 triangles): visual splits in two,
    //    exact hull still exceeds 200,000 so urdf/mesh.too-many-triangles fires.
    let n = 330_usize;
    let nf = cadmpeg_core::convert::f64_from_index(n).unwrap();
    let mut sphere_verts = Vec::with_capacity((n + 1) * n);
    for i in 0..=n {
        let a = std::f64::consts::PI * cadmpeg_core::convert::f64_from_index(i).unwrap() / nf;
        let (sa, ca) = a.sin_cos();
        for j in 0..n {
            let b =
                2.0 * std::f64::consts::PI * cadmpeg_core::convert::f64_from_index(j).unwrap() / nf;
            let (sb, cb) = b.sin_cos();
            sphere_verts.push(Point3::new(1000.0 * sa * cb, 1000.0 * sa * sb, 1000.0 * ca));
        }
    }
    let nu = u32::try_from(n).unwrap();
    let mut sphere_tris = Vec::with_capacity(2 * n * (n - 1));
    for i in 0..n {
        let iu = u32::try_from(i).unwrap();
        for j in 0..n {
            let ju = u32::try_from(j).unwrap();
            let p = iu * nu + ju;
            let q = iu * nu + (ju + 1) % nu;
            if i > 0 {
                sphere_tris.push([p, p + nu, q]);
            }
            if i + 1 < n {
                sphere_tris.push([q, p + nu, q + nu]);
            }
        }
    }
    let sphere_ir = single_mesh_ir(sphere_verts, sphere_tris);
    let mut sphere_input = EncodeInput::new(&sphere_ir, None);
    sphere_input.stem = Some("sphere");
    let sphere_plan = Encoder::plan(&UrdfCodec, sphere_input).expect("plan");
    let loss = sphere_plan
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "mesh.too-many-triangles")
        .expect("expected urdf/mesh.too-many-triangles");
    assert_eq!(loss.code.namespace(), "urdf");
    assert!(loss.message.contains("217140"));
    assert!(loss.message.contains("200000"));
}
