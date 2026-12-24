// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use std::io::{Cursor, Write};

use crate::loss::F3dLossCode;
use crate::test_support::lp_utf16;
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::F3dCodec;

fn decode_parameters(records: &[(u32, &str, &str)]) -> DecodeResult {
    let mut bulk = Vec::new();
    for (ordinal, name, expression) in records {
        let start = bulk.len();
        // Discriminated document parameter, as specified in F3D section 3.1.
        bulk.extend_from_slice(&3_u32.to_le_bytes());
        bulk.extend_from_slice(b"305");
        bulk.extend_from_slice(&(100 + ordinal).to_le_bytes());
        bulk.extend_from_slice(&[0; 11]);
        bulk.extend_from_slice(&6_u64.to_le_bytes());
        bulk.push(0);
        bulk.extend_from_slice(&ordinal.to_le_bytes());
        bulk.push(0);
        lp_utf16(&mut bulk, expression);
        bulk.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0, 1]);
        lp_utf16(&mut bulk, "User Parameter");
        bulk.extend_from_slice(&0_u32.to_le_bytes());
        lp_utf16(&mut bulk, "mm");
        lp_utf16(&mut bulk, name);
        bulk.extend_from_slice(&1.0_f64.to_le_bytes());
        bulk.extend_from_slice(&[0, 1, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(
            crate::design::decode::parameters::parse_design_parameter_record(&bulk[start..])
                .is_some()
        );
    }
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let decoded = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        crate::test_support::native_fixture::f3d_native(decoded.ir())
            .design_parameters
            .len(),
        records.len()
    );
    decoded
}

fn parameters(decoded: &DecodeResult) -> Vec<crate::design::parameters::Parameter> {
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    crate::design::parameters::read(
        &crate::design::parameters::Inputs {
            parameters: &native.design_parameters,
            owners: &native.design_parameter_owners,
            companions: &native.design_parameter_companions,
            scopes: &native.design_parameter_scopes,
            ordinals: crate::design::features::ordinals(
                &native.design_parameter_scopes,
                &native.design_feature_timelines,
            ),
            annotation_frames: &native.design_dimension_annotation_frames,
            presentation_frames: &native.design_dimension_presentation_frames,
        },
        &mut Vec::new(),
    )
}

fn dependencies(
    parameters: &[crate::design::parameters::Parameter],
) -> std::collections::BTreeMap<&str, Vec<&str>> {
    parameters
        .iter()
        .map(|parameter| {
            (
                parameter.name.as_str(),
                parameter
                    .dependencies
                    .iter()
                    .map(|id| {
                        parameters
                            .iter()
                            .find(|candidate| candidate.id == *id)
                            .unwrap()
                            .name
                            .as_str()
                    })
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn parameter_cycle_preserves_an_acyclic_dependency_into_the_cycle() {
    let records = [(0, "C", "A"), (1, "A", "B"), (2, "B", "A")];
    for order in [[0, 1, 2], [2, 1, 0], [1, 2, 0]] {
        let decoded = decode_parameters(&order.map(|index| records[index]));
        let parameters = parameters(&decoded);
        assert_eq!(
            dependencies(&parameters),
            std::collections::BTreeMap::from([("A", vec![]), ("B", vec!["A"]), ("C", vec!["A"])])
        );
        assert_eq!(decoded.ir().design.parameters.len(), 3);
        assert!(decoded
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::ParameterUnprojected.kind()));
        let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
        assert_eq!(native.design_parameters.len(), 3);
        assert!(native
            .design_parameters
            .iter()
            .any(|parameter| parameter.name() == "C" && parameter.expression() == "A"));
    }
}

#[test]
fn parameter_cycle_preserves_dependencies_between_distinct_cycles() {
    let decoded = decode_parameters(&[
        (0, "A", "B + D"),
        (1, "B", "A"),
        (2, "C", "D"),
        (3, "D", "C"),
    ]);
    let parameters = parameters(&decoded);
    assert_eq!(
        dependencies(&parameters),
        std::collections::BTreeMap::from([
            ("A", vec!["D"]),
            ("B", vec!["A"]),
            ("C", vec![]),
            ("D", vec!["C"]),
        ])
    );
}

#[test]
fn each_of_two_cycles_loses_the_dependency_of_its_first_parameter() {
    let decoded = decode_parameters(&[(0, "A", "D"), (1, "B", "C"), (2, "C", "B"), (3, "D", "A")]);
    assert_eq!(
        dependencies(&parameters(&decoded)),
        std::collections::BTreeMap::from([
            ("A", vec![]),
            ("B", vec![]),
            ("C", vec!["B"]),
            ("D", vec!["A"]),
        ])
    );
}

#[test]
fn a_long_chain_in_reverse_source_order_keeps_each_dependency() {
    let chain = (0..3000)
        .map(|index| {
            let expression = match index {
                0 => "1".to_owned(),
                _ => format!("P{}", index - 1),
            };
            (2999 - index, format!("P{index}"), expression)
        })
        .collect::<Vec<_>>();
    let records = chain
        .iter()
        .map(|(ordinal, name, expression)| (*ordinal, name.as_str(), expression.as_str()))
        .collect::<Vec<_>>();
    let decoded = decode_parameters(&records);
    let parameters = parameters(&decoded);
    let ids = parameters
        .iter()
        .map(|parameter| (parameter.name.as_str(), &parameter.id))
        .collect::<std::collections::BTreeMap<_, _>>();
    for index in 1..3000 {
        let id = ids[format!("P{index}").as_str()];
        let parameter = parameters.iter().find(|found| found.id == *id).unwrap();
        assert_eq!(
            parameter.dependencies.as_slice(),
            std::slice::from_ref(ids[format!("P{}", index - 1).as_str()])
        );
    }
    assert_eq!(decoded.ir().design.parameters.len(), 3000);
}
