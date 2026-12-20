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
    let bound = options
        .values()
        .filter(|option| option["value"]["kind"] == "parameter")
        .count();
    assert_eq!(bound, parameters.len());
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

/// The later Mesh Reduce and Convert Mesh take the mesh body that the
/// Tessellate produces as their source.
#[test]
fn a_later_mesh_operation_takes_the_produced_body() {
    for (bytes, tag) in [
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d")[..],
            "MeshReduce",
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..],
            "Convert Mesh",
        ),
    ] {
        let root = crate::test_support::assembly_fixture::f3d_with_identity_xrefs(
            "assembly-design",
            "root.f3d",
            &[("part.f3d", crate::test_support::assembly_fixture::XREF_ROLE)],
        );
        let archive = crate::test_support::assembly_fixture::f3z_archive(
            "root.f3d",
            &[("root.f3d", &root), ("part.f3d", bytes)],
        );
        for document in [bytes.to_vec(), archive] {
            let result = F3dCodec
                .decode(&mut Cursor::new(document), &DecodeOptions::default())
                .expect("decode");
            let native = crate::test_support::native_fixture::f3d_native(result.ir());
            let producer = native
                .design_parameter_scopes
                .iter()
                .find(|scope| scope.mesh_tessellation.is_some())
                .expect("tessellation scope");
            let produced = producer
                .mesh_tessellation
                .as_ref()
                .and_then(|tessellation| tessellation.operands.first())
                .and_then(Option::as_ref)
                .and_then(|operand| operand.body)
                .expect("produced mesh body");
            let mut candidates = native
                .design_parameter_scopes
                .iter()
                .filter(|scope| scope.kind_name() == tag);
            let later = candidates.next().expect("later mesh operation");
            assert!(candidates.next().is_none());
            assert_eq!(
                crate::ids::native_stream(&producer.id),
                crate::ids::native_stream(&later.id)
            );
            let [source] = later.mesh_sources.as_slice() else {
                panic!("one mesh source: {tag}");
            };
            assert!(source.complete, "{tag}");
            assert_eq!(source.bodies, [produced], "{tag}");
        }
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

#[test]
fn conversion_controls_omitted_from_design_and_native_are_reported() {
    for (bytes, expected) in [
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..],
            true,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d")[..],
            false,
        ),
    ] {
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode");
        let note = result.report().losses.iter().find(|loss| {
            loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind()
                && loss.message.contains("conversion method selector")
        });
        assert_eq!(note.is_some(), expected);
    }
}

#[test]
fn reduction_selectors_are_reported_when_only_the_sources_are_retained() {
    let bytes = &include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d")[..];
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind()
            && loss
                .message
                .contains("reduction distribution and target selectors")
    }));
}

/// The native operation states the refinement selector, the operand count and
/// each operand of the tessellation.
#[test]
fn a_tessellate_operation_states_its_selector_and_operands() {
    for (bytes, bodies, refinement) in [
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d")[..],
            1u64,
            1u64,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_two_bodies.f3d")[..],
            2,
            1,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d")[..],
            1,
            3,
        ),
    ] {
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the corpus file");
        let ir = wire(result.ir());
        let feature = rows(&ir["design"]["features"])
            .iter()
            .find(|feature| {
                feature["definition"]["operation"]["value"]["kind"] == "f3d:MeshTessellate"
            })
            .expect("one MeshTessellate feature");
        let options = operation(feature, "native")["native_options"]
            .as_object()
            .expect("native options");
        let integer = |name: &str| {
            options[&format!("f3d:{name}")]["value"]["value"]
                .as_u64()
                .expect("integer option")
        };
        assert_eq!(integer("refinement"), refinement);
        assert_eq!(integer("operand_count"), bodies);
        for ordinal in 0..bodies {
            let members = options[&format!("f3d:operand:{ordinal}")]["value"]
                .as_array()
                .expect("operand list");
            assert_eq!(members.len(), 3, "{members:?}");
        }
        assert!(!options.contains_key(&format!("f3d:operand:{bodies}")));
    }
}
