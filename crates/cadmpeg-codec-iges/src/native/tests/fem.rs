// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;

use crate::test_support::decode;
use crate::test_support::test_owned::{
    owned_test_file_with_global, parse_owned_entities, OwnedTestEntity,
};

const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

fn fem_entities() -> Vec<OwnedTestEntity> {
    parse_owned_entities(
        "\
NODE 134,1.0,2.0,3.0,0;
ELEMENT 136,1,1,1,4HBEAM;
CASE 212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;
LOAD/11 406,7,5,1,1,3,10,20;
DISP 138,1,5,1,1,1,0.1,0.2,0.3,0.01,0.02,0.03;
NRESULT/3 146,5,0,0.0,3,1,1,1,1.0,2.0,3.0;
ERESULT/3 148,5,0,0.0,3,0,1,1,3,1,1,0,1,0,3,4.0,5.0,6.0;
CONSTRNT 418,1,1,1,7;",
    )
}

fn decode_fem(global: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let bytes = owned_test_file_with_global(&fem_entities(), global);
    decode(bytes)
}

fn finite_element_parameters(topology_type: i64, node_count: usize, element_type: &str) -> String {
    let nodes = (0..node_count).map(|_| "1").collect::<Vec<_>>().join(",");
    format!(
        "136,{topology_type},{node_count},{nodes},{name_length}H{element_type};",
        name_length = element_type.len()
    )
}

fn fem_topology_entities(topologies: &[(i64, usize, &str)]) -> Vec<OwnedTestEntity> {
    let mut entities = vec![OwnedTestEntity::new(
        134,
        0,
        "NODE",
        "00000000",
        "134,1.0,2.0,3.0,0;",
    )];
    entities.extend(
        topologies
            .iter()
            .map(|&(topology_type, node_count, element_type)| {
                OwnedTestEntity::new(
                    136,
                    0,
                    format!("E{topology_type}"),
                    "00000000",
                    finite_element_parameters(topology_type, node_count, element_type),
                )
            }),
    );
    entities
}

fn assert_fem_topologies(global: &[u8], topologies: &[(i64, usize, &str)]) {
    let bytes = owned_test_file_with_global(&fem_topology_entities(topologies), global);
    let result = decode(bytes);
    let fem = &result.ir().native.namespace_any("iges").unwrap().arenas()["fem_entities"];
    assert_eq!(fem.len(), topologies.len() + 1);

    for &(topology_type, node_count, element_type) in topologies {
        let element = fem
            .iter()
            .find(|record| {
                record.fields().unwrap()["kind"] == "finite_element"
                    && record.fields().unwrap()["topology_type"] == topology_type
            })
            .unwrap();
        assert_eq!(element.fields().unwrap()["declared_node_count"], node_count);
        assert_eq!(
            element.fields().unwrap()["nodes"].as_array().unwrap().len(),
            node_count
        );
        assert_eq!(
            crate::test_support::native_bytes(&element.fields().unwrap()["element_type"]),
            element_type.as_bytes()
        );
    }
}

fn assert_fem_namespace(global: &[u8]) {
    let result = decode_fem(global);
    let native = result.ir().native.namespace_any("iges").unwrap();
    let fem = &native.arenas()["fem_entities"];
    assert_eq!(fem.len(), 6);

    let node = fem
        .iter()
        .find(|record| record.fields().unwrap()["kind"] == "node")
        .unwrap();
    assert_eq!(
        node.fields().unwrap()["source_entity"],
        "iges:entity:directory#1"
    );
    assert_eq!(
        node.fields().unwrap()["coordinates"],
        json!([1.0, 2.0, 3.0])
    );

    let element = fem
        .iter()
        .find(|record| record.fields().unwrap()["kind"] == "finite_element")
        .unwrap();
    assert_eq!(element.fields().unwrap()["topology_type"], 1);
    assert_eq!(element.fields().unwrap()["declared_node_count"], 1);
    assert_eq!(
        element.fields().unwrap()["nodes"],
        json!(["iges:entity:directory#1"])
    );
    assert_eq!(
        crate::test_support::native_bytes(&element.fields().unwrap()["element_type"]),
        [66, 69, 65, 77]
    );

    let displacement = fem
        .iter()
        .find(|record| record.fields().unwrap()["kind"] == "nodal_displacement_rotation")
        .unwrap();
    assert_eq!(
        displacement.fields().unwrap()["case_descriptions"],
        json!(["iges:entity:directory#5"])
    );
    assert_eq!(
        displacement.fields().unwrap()["nodes"][0]["translations"],
        json!([[0.1, 0.2, 0.3]])
    );
    assert_eq!(
        displacement.fields().unwrap()["nodes"][0]["rotations"],
        json!([[0.01, 0.02, 0.03]])
    );

    let nodal_results = fem
        .iter()
        .find(|record| record.fields().unwrap()["kind"] == "nodal_results")
        .unwrap();
    assert_eq!(nodal_results.fields().unwrap()["expected_value_count"], 3);
    assert_eq!(
        nodal_results.fields().unwrap()["nodes"][0]["values"],
        json!([1.0, 2.0, 3.0])
    );

    let element_results = fem
        .iter()
        .find(|record| record.fields().unwrap()["kind"] == "element_results")
        .unwrap();
    assert_eq!(element_results.fields().unwrap()["expected_value_count"], 3);
    assert_eq!(
        element_results.fields().unwrap()["elements"][0]["element"],
        "iges:entity:directory#3"
    );
    assert_eq!(
        element_results.fields().unwrap()["elements"][0]["report_locations"],
        json!([0])
    );
    assert_eq!(
        element_results.fields().unwrap()["elements"][0]["values"],
        json!([4.0, 5.0, 6.0])
    );

    let load = fem
        .iter()
        .find(|record| record.fields().unwrap()["kind"] == "nodal_load_constraint")
        .unwrap();
    assert_eq!(load.fields().unwrap()["node"], "iges:entity:directory#1");
    assert_eq!(
        load.fields().unwrap()["case_references"],
        json!(["iges:entity:directory#7"])
    );
    assert!(!result.report().losses.iter().any(|loss| {
        loss.message
            .contains("is outside the Fixed ASCII mechanical/document envelope")
    }));
}

#[test]
fn standard_fem_entities_decode_in_iges_4_and_5_0() {
    assert_fem_namespace(GLOBAL_V4);
    assert_fem_namespace(GLOBAL_V5_0);
}

#[test]
fn v5_fem_topology_additions_preserve_their_declared_connectivity() {
    const TOPOLOGIES: &[(i64, usize, &str)] = &[
        (34, 2, "OMASS"),
        (35, 4, "OFBEAM"),
        (36, 3, "PBEAM"),
        (37, 3, "CBEAM"),
        (38, 21, "CPSOW"),
    ];
    assert_fem_topologies(GLOBAL_V5_0, TOPOLOGIES);
}

#[test]
fn implementor_defined_fem_topology_is_retained_in_iges_4_and_5_0() {
    const TOPOLOGIES: &[(i64, usize, &str)] = &[(5001, 1, "USER")];
    assert_fem_topologies(GLOBAL_V4, TOPOLOGIES);
    assert_fem_topologies(GLOBAL_V5_0, TOPOLOGIES);
}

#[test]
fn finite_element_missing_node_keeps_its_declared_slot() {
    let bytes = owned_test_file_with_global(
        &[
            OwnedTestEntity::new(134, 0, "NODE", "00000000", "134,1.0,2.0,3.0,0;"),
            OwnedTestEntity::new(136, 0, "OMASS", "00000000", "136,34,2,1,0,5HOMASS;"),
        ],
        GLOBAL_V5_0,
    );
    let result = decode(bytes);
    let element = result.ir().native.namespace_any("iges").unwrap().arenas()["fem_entities"]
        .iter()
        .find(|record| record.fields().unwrap()["kind"] == "finite_element")
        .unwrap();
    assert_eq!(
        element.fields().unwrap()["nodes"],
        json!(["iges:entity:directory#1", null])
    );
}

#[test]
fn finite_element_additional_property_group_is_retained_on_generic_entity() {
    let bytes = owned_test_file_with_global(
        &[
            OwnedTestEntity::new(134, 0, "NODE", "00000000", "134,1.0,2.0,3.0,0;"),
            OwnedTestEntity::new(406, 1, "PROPERTY", "00000000", "406,1,1;"),
            OwnedTestEntity::new(136, 0, "ELEMENT", "00000000", "136,5001,1,1,4HUSER,0,1,3;"),
        ],
        GLOBAL_V5_0,
    );
    let result = decode(bytes);
    let entity = result.ir().native.namespace_any("iges").unwrap().arenas()["entities"]
        .iter()
        .find(|record| record.fields().unwrap()["directory_sequence"] == 5)
        .unwrap();
    assert_eq!(
        entity.fields().unwrap()["property_links"],
        json!(["iges:entity:directory#3"])
    );
}

#[test]
fn incomplete_element_result_items_do_not_allocate_or_project_values() {
    let bytes = owned_test_file_with_global(
        &[OwnedTestEntity::new(
            148,
            3,
            "ERESULT",
            "00000000",
            "148,0,0,0.0,3,0,1,1,3,1,1,0,1,0,3,4.0,5.0;",
        )],
        GLOBAL_V5_0,
    );
    let result = decode(bytes);
    let record = &result.ir().native.namespace_any("iges").unwrap().arenas()["fem_entities"][0];
    assert_eq!(record.fields().unwrap()["kind"], "element_results");
    assert!(record.fields().unwrap()["elements"]
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn overdeclared_fem_counts_charge_parameter_count_overdeclared() {
    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use std::io::Cursor;

    let cases = [
        (
            "136-with-etyp",
            "nodes",
            Some("holds 1 in whole or in part"),
            vec![OwnedTestEntity::new(
                136,
                0,
                "ELEMENT",
                "00000000",
                "136,1,5,1,4HBEAM;",
            )],
        ),
        (
            "136-after-count",
            "nodes",
            Some("holds 0 in whole or in part"),
            vec![OwnedTestEntity::new(
                136, 0, "ELEMENT", "00000000", "136,1,2;",
            )],
        ),
        (
            "136-no-etyp",
            "nodes",
            Some("holds 1 in whole or in part"),
            vec![OwnedTestEntity::new(
                136,
                0,
                "ELEMENT",
                "00000000",
                "136,1,5,1;",
            )],
        ),
        (
            "138",
            "nodes",
            None,
            vec![OwnedTestEntity::new(138, 0, "DISP", "00000000", "138,2,1;")],
        ),
        (
            "146",
            "nodes",
            None,
            vec![OwnedTestEntity::new(
                146,
                3,
                "NRESULT",
                "00000000",
                "146,0,0,0.0,3,2,1,1,1.0;",
            )],
        ),
        (
            "148",
            "elements",
            None,
            vec![OwnedTestEntity::new(
                148,
                3,
                "ERESULT",
                "00000000",
                "148,0,0,0.0,3,0,2,1,1,3,1,1,0,1,0,3,4.0,5.0,6.0;",
            )],
        ),
        (
            "418",
            "case_references",
            None,
            vec![
                OwnedTestEntity::new(418, 0, "CONSTRNT", "00000000", "418,3,1,3,5;"),
                OwnedTestEntity::new(134, 0, "NODE", "00000000", "134,1.0,2.0,3.0,0;"),
                OwnedTestEntity::new(
                    212,
                    0,
                    "CASE",
                    "00000100",
                    "212,1,1,1,1,1,1.5707963267948966,0,0,0,0,0,0,1HA;",
                ),
            ],
        ),
    ];
    let overdeclared = crate::loss::IgesLossCode::ParameterCountOverdeclared.kind();
    for (label, list_field, expected_present, entities) in cases {
        let bytes = owned_test_file_with_global(&entities, GLOBAL_V5_0);
        for depth in [DecodeDepth::Design, DecodeDepth::Container] {
            let result = crate::IgesCodec
                .decode(
                    &mut Cursor::new(bytes.clone()),
                    &DecodeOptions {
                        demand: depth.into(),
                        ..DecodeOptions::default()
                    },
                )
                .unwrap();
            let report = result.report();
            let losses: Vec<_> = report
                .losses
                .iter()
                .filter(|loss| loss.code == overdeclared)
                .collect();
            assert_eq!(
                losses.len(),
                1,
                "type {label} depth {depth:?}: {:?}",
                report.losses
            );
            if let Some(needle) = expected_present {
                assert!(
                    losses[0].message.contains(needle),
                    "type {label}: expected {needle:?} in {:?}",
                    losses[0].message
                );
            }
            let charged = super::codes_charged_to(report, 1);
            assert_eq!(
                charged
                    .iter()
                    .filter(|code| **code == overdeclared.local_code())
                    .count(),
                1,
                "type {label} depth {depth:?}: {charged:?}"
            );
            if depth == DecodeDepth::Design {
                let record =
                    &result.ir().native.namespace_any("iges").unwrap().arenas()["fem_entities"][0];
                assert!(
                    record.fields().unwrap()[list_field]
                        .as_array()
                        .unwrap()
                        .is_empty(),
                    "type {label} field {list_field} should be empty"
                );
            }
        }
        let mut strict = DecodeOptions::default();
        strict.strictness.pinned = true;
        let rejection = super::strict_rejection(bytes, &strict);
        assert_eq!(
            rejection.loss().code,
            overdeclared,
            "type {label}: {:#?}",
            rejection.loss()
        );
    }
}

#[test]
fn element_results_unreadable_nested_count_does_not_charge_overdeclared() {
    let bytes = owned_test_file_with_global(
        &[OwnedTestEntity::new(
            148,
            3,
            "ERESULT",
            "00000000",
            "148,0,0,0.0,3,0,1,1,3,1,1,0,-1,0,3,4.0,5.0,6.0;",
        )],
        GLOBAL_V5_0,
    );
    let result = decode(bytes);
    let overdeclared = crate::loss::IgesLossCode::ParameterCountOverdeclared.kind();
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == overdeclared),
        "unexpected overdeclared loss: {:?}",
        result.report().losses
    );
    let record = &result.ir().native.namespace_any("iges").unwrap().arenas()["fem_entities"][0];
    assert!(record.fields().unwrap()["elements"]
        .as_array()
        .unwrap()
        .is_empty());
}
