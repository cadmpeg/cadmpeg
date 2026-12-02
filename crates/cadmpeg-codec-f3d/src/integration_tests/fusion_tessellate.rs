// SPDX-License-Identifier: Apache-2.0
//! Mesh Tessellate of one and of two B-rep bodies.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{operation, rows, wire};
use crate::F3dCodec;

/// The stored role and the expression of each parameter of the one
/// `MeshTessellate`.
fn tessellate_parameters(bytes: &[u8]) -> Vec<(String, String)> {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = wire(result.ir());
    let mut features = rows(&ir["design"]["features"]).iter().filter(|feature| {
        feature["definition"]["operation"]["value"]["kind"] == "f3d:MeshTessellate"
    });
    let feature = features.next().expect("one MeshTessellate feature");
    assert!(features.next().is_none());
    let options = operation(feature, "native")["native_options"]
        .as_object()
        .expect("native options");
    let mut parameters = rows(&ir["design"]["parameters"])
        .iter()
        .filter(|parameter| parameter["owner"]["value"] == feature["id"])
        .collect::<Vec<_>>();
    parameters.sort_by_key(|parameter| parameter["position"].as_u64());
    assert_eq!(options.len(), parameters.len());
    for parameter in &parameters {
        let name = parameter["name"].as_str().expect("name");
        let option = &options[&format!("f3d:{name}")];
        assert_eq!(option["value"]["value"], parameter["id"], "{option}");
    }
    parameters
        .into_iter()
        .map(|parameter| {
            let role = &parameter["source_settings"]["f3d:role"]["value"]["value"];
            let expression = &parameter["definition"]["value"]["value"]["text"];
            [role, expression].map(|text| text.as_str().expect("text").to_owned())
        })
        .map(|[role, expression]| (role, expression))
        .collect()
}

const ROLES: [&str; 4] = [
    "Surface Deviation",
    "Normal Deviation",
    "Maximum Edge Length",
    "Aspect Ratio",
];

/// The Fusion readback states the model parameter of each owner role, in
/// `ROLES` order.
#[test]
fn a_tessellate_scope_states_the_parameter_of_each_role() {
    let default = ["0.005[mm]", "15", "34.641[mm]", "21.5"];
    for (bytes, expressions) in [
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d")[..],
            default,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_two_bodies.f3d")[..],
            default,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..],
            default,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d")[..],
            ["0.05[mm]", "15", "2[mm]", "21.5"],
        ),
    ] {
        let expected = ROLES
            .into_iter()
            .zip(expressions)
            .map(|(role, expression)| (role.to_owned(), expression.to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(tessellate_parameters(bytes), expected);
    }
}

/// A Convert Mesh of the one produced body leaves the collection listing no
/// body, an empty `ParaMesh` registry.
#[test]
fn a_converted_produced_body_leaves_an_empty_collection() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(&include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..]),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect::<Vec<_>>();
    assert!(
        !codes.contains(&"mesh.container-undecoded".to_owned()),
        "{codes:?}"
    );
    assert!(
        codes.contains(&"mesh.container-unjoined".to_owned()),
        "{codes:?}"
    );
}

fn tessellate_feature(bytes: &[u8]) -> Value {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = cadmpeg_test_support::wire::in_memory_json(result.ir());
    let mut features = ir["model"]["features"]
        .as_array()
        .expect("feature list")
        .iter()
        .filter(|feature| feature["source_tag"] == "MeshTessellate");
    let feature = features.next().expect("one MeshTessellate feature").clone();
    assert!(features.next().is_none());
    feature
}

fn tessellation(
    bytes: &[u8],
) -> crate::records::feature::mesh_tessellation::DesignMeshTessellation {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let mut scopes = native
        .design_parameter_scopes
        .into_iter()
        .filter_map(|scope| scope.mesh_tessellation);
    let held = scopes.next().expect("tessellation record");
    assert!(scopes.next().is_none());
    held
}

/// The Fusion readback states one input body per produced mesh body, the
/// refinement selector, and the model parameter of each owner role, in
/// `WIRE_ROLES` order.
#[test]
fn a_tessellate_scope_counts_one_operand_per_source_body() {
    for (bytes, bodies, refinement) in [
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d")[..],
            1usize,
            1,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_two_bodies.f3d")[..],
            2,
            1,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..],
            1,
            1,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d")[..],
            1,
            3,
        ),
    ] {
        let held = tessellation(bytes);
        assert_eq!(held.operand_count, Some(u32::try_from(bodies).unwrap()));
        assert_eq!(held.refinement, Some(refinement));
        let produced = held
            .operands
            .iter()
            .map(|operand| {
                operand
                    .as_ref()
                    .and_then(|operand| operand.body)
                    .expect("produced mesh body")
            })
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(produced.len(), bodies);
        assert_eq!(held.operands.len(), bodies);
    }
}

fn features_by_tag(bytes: &[u8], tag: &str) -> Vec<Value> {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let ir = cadmpeg_test_support::wire::in_memory_json(result.ir());
    ir["model"]["features"]
        .as_array()
        .expect("feature list")
        .iter()
        .filter(|feature| feature["source_tag"] == tag)
        .cloned()
        .collect()
}

/// The later Mesh Reduce and Convert Mesh take the mesh body that the
/// Tessellate produces as their source.
#[test]
fn a_later_mesh_operation_takes_the_produced_body() {
    for (bytes, tag, key) in [
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d")[..],
            "MeshReduce",
            "mesh-body-reference:0",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..],
            "Convert Mesh",
            "mesh-conversion-body:0:0",
        ),
    ] {
        let produced =
            tessellate_feature(bytes)["source_properties"]["mesh-tessellate-body:0"].clone();
        let later = features_by_tag(bytes, tag);
        assert_eq!(later.len(), 1, "{tag}");
        assert_eq!(later[0]["source_properties"][key], produced, "{tag}");
    }
}

#[test]
fn a_tessellation_record_survives_an_archive_member() {
    use crate::test_support::assembly_fixture::{f3d_with_identity_xrefs, f3z_archive, XREF_ROLE};
    let part = &include_bytes!("../../../../corpus/f3d/tessellate_two_bodies.f3d")[..];
    let root = f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("part.f3d", XREF_ROLE)]);
    let archive = f3z_archive("root.f3d", &[("root.f3d", &root), ("part.f3d", part)]);
    assert_eq!(tessellation(&archive), tessellation(part));
}
