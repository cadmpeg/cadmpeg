// SPDX-License-Identifier: Apache-2.0
//! Mesh Tessellate of one and of two B-rep bodies.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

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
