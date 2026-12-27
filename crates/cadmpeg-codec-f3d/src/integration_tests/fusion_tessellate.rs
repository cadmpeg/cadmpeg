// SPDX-License-Identifier: Apache-2.0
//! Mesh Tessellate of one and of two B-rep bodies.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{
    bodies_after, feature, operation, pick_records, rows, scalar, wire,
};
use crate::F3dCodec;

fn tessellate_parameters(bytes: &'static [u8]) -> Vec<(String, String)> {
    let result = super::corpus_decode(bytes);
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

#[test]
fn a_tessellated_solid_is_a_body_before_the_tessellate_only() {
    for (bytes, sources, current) in [
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d")[..],
            &["Extrude1"][..],
            0,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_two_bodies.f3d")[..],
            &["Extrude1", "Extrude2"][..],
            0,
        ),
        (
            &include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..],
            &["Extrude1"][..],
            1,
        ),
    ] {
        let result = super::corpus_decode(bytes);
        let ir = wire(result.ir());
        assert_eq!(rows(&ir["geometry"]["bodies"]).len(), current);
        let codes = result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>();
        for inferred in [
            "assembly.component-body-owner-fallback",
            "history.state-owner-assumed",
            "history.state-body-omitted",
        ] {
            assert!(!codes.contains(&inferred), "{codes:?}");
        }
        for untransferred in ["geometry.not-transferred", "topology.not-transferred"] {
            assert!(!codes.contains(&untransferred), "{codes:?}");
        }
        assert_eq!(
            codes.contains(&"mesh.vertex-precision-reduced"),
            current == 0,
            "{codes:?}"
        );
        assert!(!codes.contains(&"history.states-unread"), "{codes:?}");
        for evaluation in rows(&ir["design"]["evaluations"]) {
            let owners = &evaluation["content"]["delta"]["owners"];
            assert!(
                owners
                    .as_object()
                    .is_none_or(|owners| owners.values().all(serde_json::Value::is_null)),
                "{owners}"
            );
        }
        for (ordinal, source) in sources.iter().enumerate() {
            let held = bodies_after(&ir, feature(&ir, source));
            assert_eq!(held.len(), ordinal + 1, "{source}: {held:?}");
        }
        assert!(bodies_after(&ir, feature(&ir, "MeshTessellate1")).is_empty());
    }
}

#[test]
fn a_converted_produced_body_leaves_an_empty_collection() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/tessellate_convert.f3d"
    ));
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
    bytes: &'static [u8],
) -> cadmpeg_f3d_native::records::feature::mesh_tessellation::DesignMeshTessellation {
    let result = super::corpus_decode(bytes);
    tessellation_record(result.ir())
}

fn tessellation_record(
    ir: &cadmpeg_ir::CadIr,
) -> cadmpeg_f3d_native::records::feature::mesh_tessellation::DesignMeshTessellation {
    let native = crate::test_support::native_fixture::f3d_native(ir);
    let mut scopes = native
        .design_parameter_scopes
        .into_iter()
        .filter_map(|scope| scope.mesh_tessellation);
    let held = scopes.next().expect("tessellation record");
    assert!(scopes.next().is_none());
    held
}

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
        let archived = F3dCodec
            .decode(&mut Cursor::new(archive), &DecodeOptions::default())
            .expect("decode");
        let standalone = super::corpus_decode(bytes);
        for result in [standalone.as_ref(), &archived] {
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
                cadmpeg_f3d_native::ids::native_stream(&producer.id),
                cadmpeg_f3d_native::ids::native_stream(&later.id)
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
    let result = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .expect("decode assembly");
    assert_eq!(tessellation_record(result.ir()), tessellation(part));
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
        let result = super::corpus_decode(bytes);
        let note = result.report().losses.iter().find(|loss| {
            loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind()
                && loss.message.contains("the output wrapper references")
        });
        assert_eq!(note.is_some(), expected);
    }
}

#[test]
fn a_conversion_states_its_method_and_the_body_that_the_tessellate_makes() {
    let bytes = &include_bytes!("../../../../corpus/f3d/tessellate_convert.f3d")[..];
    let ir = wire(super::corpus_decode(bytes).ir());
    let mut conversions = rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["definition"]["operation"]["kind"] == "mesh");
    let mesh = operation(conversions.next().expect("one mesh operation"), "mesh");
    assert!(conversions.next().is_none());
    assert_eq!(mesh["kind"]["kind"], "convert");
    assert_eq!(mesh["kind"]["value"]["method"]["kind"], "faceted");
    let produced = tessellation(bytes).operands[0]
        .as_ref()
        .and_then(|operand| operand.body)
        .expect("produced mesh body");
    assert_eq!(pick_records(&mesh["source"]), [[u64::from(produced)]]);
}

#[test]
fn a_reduce_states_its_target_and_the_body_that_the_tessellate_makes() {
    let bytes = &include_bytes!("../../../../corpus/f3d/tessellate_reduce.f3d")[..];
    let ir = wire(super::corpus_decode(bytes).ir());
    let mut reduces = rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["definition"]["operation"]["kind"] == "mesh");
    let mesh = operation(reduces.next().expect("one mesh operation"), "mesh");
    assert!(reduces.next().is_none());
    assert_eq!(mesh["kind"]["kind"], "reduce");
    let target = &mesh["kind"]["value"]["target"];
    assert_eq!(target["kind"], "proportion");
    assert!((scalar(&ir, &target["value"]) - 0.5).abs() < 1e-12);
    let produced = tessellation(bytes).operands[0]
        .as_ref()
        .and_then(|operand| operand.body)
        .expect("produced mesh body");
    assert_eq!(pick_records(&mesh["source"]), [[u64::from(produced)]]);
}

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
        let result = super::corpus_decode(bytes);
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

#[test]
fn a_mesh_with_quads_states_its_triangles_and_quad_numbers() {
    let bytes = &include_bytes!("../../../../corpus/f3d/tessellate_quads.f3d")[..];
    let result = super::corpus_decode(bytes);
    let [mesh] = result.ir().model.tessellations.as_slice() else {
        panic!("one mesh");
    };
    let triangles = mesh.triangles();
    assert_eq!(triangles.len(), 596);
    let channel = mesh
        .channels()
        .iter()
        .find(|channel| channel.kind() == "f3d:role-3-element-7")
        .expect("quad channel");
    let words = channel
        .data()
        .chunks_exact(4)
        .map(|word| i32::from_le_bytes(word.try_into().expect("four bytes")))
        .collect::<Vec<_>>();
    let (last, steps) = words.split_last().expect("quad numbers");
    let mut number = last - steps.iter().sum::<i32>();
    let mut numbers = vec![number];
    for step in steps {
        number += step;
        numbers.push(number);
    }
    assert_eq!(numbers.len(), triangles.len());
    let mut quads = std::collections::BTreeMap::<i32, Vec<usize>>::new();
    for (triangle, number) in numbers.into_iter().enumerate() {
        quads.entry(number).or_default().push(triangle);
    }
    let outside = quads.remove(&-1).expect("triangles outside every quad");
    assert_eq!(outside.len(), 76);
    assert!(quads.keys().copied().eq(1..=260));
    assert!(quads
        .values()
        .all(|halves| matches!(halves.as_slice(), [first, second] if *second == first + 1)));

    assert_eq!(tessellation(bytes).quads, Some(true));
    let without = &include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d")[..];
    assert_eq!(tessellation(without).quads, Some(false));
}

#[test]
fn a_tessellate_field_of_another_form_is_named_in_a_loss() {
    const DESIGN: &str = "FusionAssetName[Active]/FusionDesignSegmentType1/BulkStream.dat";
    let archive = &include_bytes!("../../../../corpus/f3d/tessellate_one_body.f3d")[..];
    let design = crate::test_support::zip_fixture::with_scan(archive, |scan| {
        scan.entry_bytes(DESIGN).unwrap().to_vec()
    });
    let run = |count: u8, quads: u8| {
        let mut bytes = vec![count, 0, 0, 0];
        bytes.extend(crate::test_support::mesh_feature::reference(315));
        bytes.extend([quads, 1, 0, 0, 0, 0]);
        bytes
    };
    for (count, quads, field) in [
        (1, 1, None),
        (1, 7, Some("tessellate-tail-byte:0")),
        (2, 1, Some("tessellate operand reference")),
    ] {
        let design = super::fusion_feature_owners::edited(&design, &run(1, 1), &run(count, quads));
        let archive = super::configuration_wire::replaced(archive, DESIGN, &design);
        let result = F3dCodec
            .decode(&mut Cursor::new(archive), &DecodeOptions::default())
            .expect("decode");
        let named = |field: &str| {
            result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::F3dLossCode::FeatureNativeValueOmitted.kind()
                    && loss.message.contains(field)
            })
        };
        assert_eq!(
            named("tessellate-tail-byte:0"),
            field == Some("tessellate-tail-byte:0")
        );
        assert_eq!(
            named("tessellate operand reference"),
            field == Some("tessellate operand reference")
        );
    }
}
