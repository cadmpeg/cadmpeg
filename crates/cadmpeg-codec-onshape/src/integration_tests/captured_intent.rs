// SPDX-License-Identifier: Apache-2.0
//! Regression coverage for issue #3590: captured dependency queries and face
//! picks, fillet overflow controls, directed trimmed line/circle/arc regions,
//! and captured variable tables with Variable Studio references.
#![allow(clippy::indexing_slicing, clippy::panic)]

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::parameter::ParameterDefinition;
use serde_json::Value;

use super::bundle::read;
use super::projection::replace_query;
use crate::loss::OnshapeLossCode;
use crate::reader::id;
use crate::test_support::{fixture, review};

fn edit_members(
    bytes: &[u8],
    edit: impl FnMut(&mut std::collections::BTreeMap<String, Vec<u8>>),
) -> Vec<u8> {
    review::members_with(bytes, zip::write::SimpleFileOptions::default(), edit)
}

#[test]
fn nested_union_retains_dependencies_and_earlier_face_pick_survives_later_topology_change() {
    let union_query = json!({
        "queryType": "UNION",
        "entityType": "FACE",
        "subqueries": [
            {
                "queryType": "UNION",
                "subqueries": [
                    {
                        "entityType": "FACE",
                        "featureId": "Plate",
                        "operationId": ["Plate.extrude"]
                    }
                ]
            }
        ]
    });
    let mut bytes = review::edit(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("/bodydetails/2.json") {
            value["bodies"][0]["faces"] = json!([{
                "id": "top_opening", "type": "PLANE",
                "surface": {"type": "PLANE", "origin": {"x": 0, "y": 0, "z": 0.002},
                    "normal": {"x": 0.0, "y": 0.0, "z": 1.0}},
                "loops": [{"coedges": [{"edgeId": "upright"}]}]
            }]);
        }
        if path.ends_with("/features.json") {
            value["features"][2] = json!({
                "btType": "BTMFeature-134",
                "featureType": "shell",
                "featureId": "ShellConsumer",
                "name": "Shell consumer",
                "parameters": [
                    {"parameterId": "entities", "queries": [{
                        "btType": "BTMIndividualQuery-138",
                        "deterministicIds": ["top_opening"],
                        "queryString": "placeholder"
                    }]},
                    {"parameterId": "thickness", "expression": "0.5 mm"},
                    {"parameterId": "oppositeDirection", "value": false}
                ]
            });
            replace_query(
                &mut value["features"][2]["parameters"][0]["queries"][0],
                &union_query,
            );
            value["features"].as_array_mut().unwrap().push(json!({
                "btType": "BTMFeature-134",
                "featureType": "chamfer",
                "featureId": "LateModifier",
                "name": "Late modifier",
                "parameters": [
                    {"parameterId": "entities", "queries": [{"btType": "BTMIndividualQuery-138", "deterministicIds": ["upright"]}]},
                    {"parameterId": "chamferType", "value": "EQUAL_OFFSETS"},
                    {"parameterId": "width", "expression": "0.2 mm"}
                ]
            }));
        }
    });
    bytes = edit_members(&bytes, |members| {
        let mut bd3: Value = json::from_slice(
            members
                .get("partstudios/studio/bodydetails/2.json")
                .unwrap(),
        )
        .unwrap();
        bd3["bodies"][0]["faces"] = json!([{
            "id": "post_shell_face", "type": "PLANE",
            "surface": {"type": "PLANE", "origin": {"x": 0, "y": 0, "z": 0.002},
                "normal": {"x": 0.0, "y": 0.0, "z": 1.0}},
            "loops": [{"coedges": [{"edgeId": "upright"}]}]
        }]);
        members.insert(
            "partstudios/studio/bodydetails/3.json".into(),
            json::to_vec(&bd3).unwrap(),
        );
        members.insert(
            "partstudios/studio/bodydetails/index.json".into(),
            b"[2,3]".to_vec(),
        );
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        super::bundle::design_kinds(&model),
        ["sketch", "extrude", "shell", "chamfer"],
        "{:?}",
        report.losses()
    );
    let result = review::decode(&bytes);
    let shell_op = review::design_operation(result.ir(), "ShellConsumer");
    assert_eq!(shell_op["kind"], "shell");
    assert_eq!(
        shell_op["value"]["source_settings"]["onshape:dependency_feature_ids"],
        json!({"kind": "list", "value": [{"kind": "text", "value": {"kind": "literal", "value": "Plate"}}]})
    );
    assert_eq!(
        shell_op["value"]["source_settings"]["onshape:dependency_operation_ids"],
        json!({"kind": "list", "value": [{"kind": "text", "value": {"kind": "literal", "value": "Plate.extrude"}}]})
    );
    assert_eq!(shell_op["value"]["removed"]["at"], json!({"kind": "input"}));
    assert_eq!(
        shell_op["value"]["removed"]["picks"]["value"],
        json!([{
            "target": {"kind": "native", "value": {"within": {"kind": "feature", "value": id("feature", "Plate")}}},
            "native": {"codec": "onshape", "value": {"kind": "text", "value": "top_opening"}},
            "resolved": [{"kind": "face", "value": id("face", "top_opening")}],
            "witness": {"curves": [], "point": {"x":0.0,"y":0.0,"z":2.0}, "direction": {"x":0.0,"y":0.0,"z":1.0}}
        }])
    );
    review::validate(result);

    let bad_union = json!({
        "queryType": "UNION",
        "entityType": "FACE",
        "subqueries": [{
            "queryType": "UNION",
            "subqueries": [{"entityType": "EDGE", "featureId": "Plate"}]
        }]
    });
    let bad_bytes = review::edit(&bytes, |path, value| {
        if path.ends_with("/features.json") {
            replace_query(
                &mut value["features"][2]["parameters"][0]["queries"][0],
                &bad_union,
            );
        }
    });
    let bad = review::decode(&bad_bytes);
    assert!(
        bad.report()
            .losses
            .iter()
            .any(|l| l.message.contains("contradict each other")),
        "{:?}",
        bad.report().losses
    );
}

#[test]
fn circular_fillet_allow_edge_overflow_maps_default_true_and_false() {
    for (setting, expected_kind) in [
        (None, "default"),
        (Some(true), "default"),
        (Some(false), "keep_edge"),
    ] {
        let bytes = review::edit(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("/features.json") {
                if let Some(flag) = setting {
                    value["features"][2]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"parameterId": "allowEdgeOverflow", "value": flag}));
                }
            }
        });
        let result = review::decode(&bytes);
        let op = review::design_operation(result.ir(), "Corner round");
        assert_eq!(op["kind"], "fillet", "setting={setting:?}");
        assert_eq!(
            op["value"]["controls"]["overflow"],
            json!({"kind": expected_kind}),
            "setting={setting:?}"
        );
        assert!(
            !result.report().losses.iter().any(|l| {
                OnshapeLossCode::DesignParameterUnprojected.matches(l)
                    && l.message.contains("allowEdgeOverflow")
            }),
            "setting={setting:?}: {:?}",
            result.report().losses
        );
        review::validate(result);
    }
}

fn circle_seam_region_bundle(
    clockwise: bool,
    with_construction_witness: bool,
    repeat_pick: Option<&str>,
) -> Vec<u8> {
    let base = fixture("default-plane-regions");
    review::edit(&base, |path, response| {
        if !path.ends_with("features.json") {
            return;
        }
        let half_y = (0.01_f64 * 0.01 - 0.005 * 0.005).sqrt();
        let mut entities = vec![
            json!({
                "btType": "BTMSketchCurve-4",
                "entityId": "ring",
                "geometry": {
                    "btType": "BTCurveGeometryCircle-115",
                    "xCenter": 0.0, "yCenter": 0.0, "radius": 0.01,
                    "xDir": 1.0, "yDir": 0.0, "clockwise": clockwise
                }
            }),
            json!({
                "btType": "BTMSketchCurveSegment-155",
                "entityId": "chord",
                "startParam": -half_y,
                "endParam": half_y,
                "geometry": {
                    "btType": "BTCurveGeometryLine-117",
                    "pntX": 0.005, "pntY": 0.0, "dirX": 0.0, "dirY": 1.0
                }
            }),
        ];
        if with_construction_witness {
            entities.push(json!({
                "btType": "BTMSketchCurveSegment-155",
                "entityId": "witness_axis",
                "isConstruction": true,
                "startParam": -0.015,
                "endParam": 0.015,
                "geometry": {
                    "btType": "BTCurveGeometryLine-117",
                    "pntX": 0.0, "pntY": 0.0, "dirX": 1.0, "dirY": 0.0
                }
            }));
        }
        response["features"][0]["entities"] = Value::Array(entities);
        response["features"][0]["constraints"] = json!([]);

        let query = &mut response["features"][1]["parameters"][2]["queries"][0];
        let op = "sketch_default";
        let resolved_tpl = crate::reader::query::resolved(query).unwrap();
        let sketch_op = resolved_tpl["operationId"][0]
            .as_str()
            .unwrap()
            .strip_suffix(".imprint")
            .unwrap()
            .to_owned();
        let _ = op;
        let src = |name: &str| {
            json!({
                "entityType": "EDGE", "historyType": "CREATION", "queryType": "SKETCH_ENTITY",
                "operationId": [format!("{sketch_op}.wireOp")], "sketchEntityId": name
            })
        };
        let vtx = |order: u64, side: i64| {
            json!([
                {
                    "entityType": "VERTEX", "historyType": "CREATION", "queryType": "INTERSECT",
                    "operationId": [format!("{sketch_op}.imprint")],
                    "derivedFrom": [src("ring"), src("chord")],
                    "disambiguationData": [{"disambiguationType": "ORDER", "order": order}]
                },
                side
            ])
        };
        let (v_start, v_end) = (1, 0);
        let face = json!({
            "entityType": "FACE", "historyType": "CREATION", "queryType": "IMPRINT",
            "operationId": [format!("{sketch_op}.imprint")],
            "disambiguationData": [{
                "disambiguationType": "TOPOLOGY",
                "entities": [
                    [
                        {
                            "entityType": "EDGE", "historyType": "CREATION", "queryType": "IMPRINT",
                            "operationId": [format!("{sketch_op}.imprint")],
                            "derivedFrom": src("ring"),
                            "disambiguationData": [{"disambiguationType": "TOPOLOGY", "entities": [vtx(v_start, 1), vtx(v_end, -1)]}]
                        },
                        if clockwise { -1 } else { 1 }
                    ],
                    [
                        {
                            "entityType": "EDGE", "historyType": "CREATION", "queryType": "IMPRINT",
                            "operationId": [format!("{sketch_op}.imprint")],
                            "derivedFrom": src("chord")
                        },
                        -1
                    ]
                ]
            }]
        });
        match repeat_pick {
            None => {
                query["deterministicIds"] = json!(["cap"]);
                replace_query(query, &face);
            }
            Some("agree") => {
                query["deterministicIds"] = json!(["cap", "cap"]);
                replace_query(
                    query,
                    &json!({"queryType": "UNION", "subqueries": [face, face]}),
                );
            }
            Some("conflict") => {
                let mut left_face = face.clone();
                left_face["disambiguationData"][0]["entities"][0][0]["disambiguationData"][0]
                    ["entities"] = json!([vtx(0, 1), vtx(1, -1)]);
                left_face["disambiguationData"][0]["entities"][1][1] = json!(1);
                query["deterministicIds"] = json!(["cap", "cap"]);
                replace_query(
                    query,
                    &json!({"queryType": "UNION", "subqueries": [face, left_face]}),
                );
            }
            _ => panic!("unexpected branch"),
        }
    })
}

#[test]
fn trimmed_circle_seam_crossing_and_deduplication_and_construction_protection() {
    for clockwise in [false, true] {
        let bytes = circle_seam_region_bundle(clockwise, true, None);
        let result = review::decode(&bytes);
        let pad = review::design_operation(result.ir(), "raised-plate");
        assert_eq!(pad["kind"], "extrude", "{:?}", result.report().losses);
        let region = &pad["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"];
        let outer = region["outer"].as_array().unwrap();
        assert_eq!(outer.len(), 2, "{outer:?}");
        let ring_use = outer
            .iter()
            .find(|u| u["entity"].as_str().unwrap().ends_with("/ring"))
            .unwrap();
        assert!(ring_use["reversed"].as_bool().is_some());
        assert!(ring_use["fragment"]["ends"].is_array());
        assert!(result
            .ir()
            .design
            .sketch_entities
            .iter()
            .any(|e| { e.id.as_str().ends_with("/witness_axis") && e.construction == Some(true) }));
        assert!(outer
            .iter()
            .all(|u| !u["entity"].as_str().unwrap().ends_with("/witness_axis")));
        assert!(
            result
                .report()
                .losses
                .iter()
                .any(|l| OnshapeLossCode::RegionCrossingOrderAssumed.matches(l)),
            "{:?}",
            result.report().losses
        );
        review::validate(result);
    }

    let dedup = review::decode(&circle_seam_region_bundle(false, false, Some("agree")));
    let pad = review::design_operation(dedup.ir(), "raised-plate");
    assert_eq!(pad["kind"], "extrude", "{:?}", dedup.report().losses);
    assert_eq!(
        pad["value"]["profile"]["picks"]["value"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    review::validate(dedup);

    let conflict = review::decode(&circle_seam_region_bundle(false, false, Some("conflict")));
    assert!(conflict
        .report()
        .losses
        .iter()
        .any(|l| l.message.contains("conflicting boundaries")));
}

#[test]
fn local_variable_tables_and_studio_references_and_timeline_barriers() {
    let base = fixture("plate-fillet");
    let ext_doc = "111111111111111111111111";
    let ext_ver = "222222222222222222222222";
    let ext_elem = "333333333333333333333333";

    let bytes = edit_members(&base, |members| {
        let mut manifest: Value = json::from_slice(members.get("manifest.json").unwrap()).unwrap();
        manifest["document"] =
            json!({"id": "localdoc0000000000000000", "microversion": "mv-1", "version": "v-local"});
        let mid = "mv-1";
        let mut features: Value =
            json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
        let bd_2 = members
            .remove("partstudios/studio/bodydetails/2.json")
            .unwrap();
        members.insert("partstudios/studio/bodydetails/4.json".into(), bd_2);
        members.insert(
            "partstudios/studio/bodydetails/index.json".into(),
            b"[4]".to_vec(),
        );
        features["features"][1]["parameters"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["parameterId"] == "depth")
            .unwrap()["expression"] = json!("#local_h + #same_pad");
        features["features"][2]["parameters"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["parameterId"] == "radius")
            .unwrap()["expression"] = json!("#ext.r");
        let rows = features["features"].as_array_mut().unwrap();
        rows.insert(
            0,
            json!({
                "featureId": "same-doc-vs",
                "featureType": "variableStudioReference",
                "name": "Same-doc vars",
                "parameters": [
                    {"parameterId": "variableStudioReference", "documentId": "", "versionId": "", "referenceId": "", "elementId": "same_vs"},
                    {"parameterId": "namespace", "value": ""}
                ]
            }),
        );
        rows.insert(
            1,
            json!({
                "featureId": "ext-vs",
                "featureType": "variableStudioReference",
                "name": "External vars",
                "parameters": [
                    {"parameterId": "variableStudioReference", "documentId": ext_doc, "versionId": ext_ver, "elementId": ext_elem},
                    {"parameterId": "namespace", "value": "ext"}
                ]
            }),
        );
        let fix_mid = |v: &mut Value| {
            if v.get("microversionId").is_some() {
                v["microversionId"] = json!(mid);
            }
            if v.get("sourceMicroversion").is_some() {
                v["sourceMicroversion"] = json!(mid);
            }
        };
        fix_mid(&mut features);
        let mut bd4: Value = json::from_slice(
            members
                .get("partstudios/studio/bodydetails/4.json")
                .unwrap(),
        )
        .unwrap();
        fix_mid(&mut bd4);
        members.insert(
            "partstudios/studio/bodydetails/4.json".into(),
            json::to_vec(&bd4).unwrap(),
        );
        members.insert("manifest.json".into(), json::to_vec(&manifest).unwrap());
        members.insert(
            "partstudios/studio/features.json".into(),
            json::to_vec(&features).unwrap(),
        );
        members.insert(
            "partstudios/studio/variables.json".into(),
            json::to_vec(&json!([{"variables": [
                {"name": "local_h", "type": "LENGTH", "value": 0.003, "expression": "3 mm"}
            ]}]))
            .unwrap(),
        );
        members.insert(
            "variablestudios/same_vs/variables.json".into(),
            json::to_vec(&json!({"microversionId": mid, "variables": [
                {"name": "same_pad", "type": "LENGTH", "value": "5 mm"}
            ]}))
            .unwrap(),
        );
        members.insert(
            format!("references/{ext_doc}/{ext_ver}/{ext_elem}/manifest.json"),
            json::to_vec(&json!({
                "document": {"id": ext_doc, "version": ext_ver, "microversion": "ext-mv"},
                "elements": [{"id": ext_elem, "type": "VARIABLESTUDIO"}]
            }))
            .unwrap(),
        );
        members.insert(
            format!("references/{ext_doc}/{ext_ver}/{ext_elem}/variablestudios/{ext_elem}/variables.json"),
            json::to_vec(&json!({"microversionId": "ext-mv", "variables": [
                {"name": "r", "type": "LENGTH", "value": 0.002, "expression": "2 mm"}
            ]})).unwrap(),
        );
    });

    let result = review::decode(&bytes);
    let ir = result.ir();
    assert!(
        !ir.design.parameters.is_empty(),
        "{:?}",
        result.report().losses
    );
    let local_p = ir
        .design
        .parameters
        .iter()
        .find(|p| {
            p.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("local_h")
        })
        .unwrap();
    assert_eq!(
        local_p.value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(3.0).unwrap()
        ))
    );
    let same_p = ir
        .design
        .parameters
        .iter()
        .find(|p| {
            p.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("same_pad")
        })
        .unwrap();
    assert_eq!(
        json::to_value(&same_p.source_settings["onshape:reference_scope"]).unwrap(),
        json!({"kind": "text", "value": {"kind": "literal", "value": "same_document"}})
    );
    let ext_p = ir
        .design
        .parameters
        .iter()
        .find(|p| {
            p.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("ext.r")
        })
        .unwrap();
    assert!(matches!(
        &ext_p.definition,
        ParameterDefinition::Expression(cadmpeg_ir::design::expr::Expression::Neutral(neutral))
            if matches!(
                &neutral.0,
                cadmpeg_ir::design::expr::Node::Reference(r)
                    if matches!(
                        &r.target,
                        cadmpeg_ir::design::dimension::RefTarget::External { name, .. }
                            if name.as_str() == "r"
                    )
            )
    ));
    review::validate(result);

    let fwd_bytes = edit_members(&base, |members| {
        let mut features: Value =
            json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
        let bd_2 = members
            .remove("partstudios/studio/bodydetails/2.json")
            .unwrap();
        members.insert("partstudios/studio/bodydetails/3.json".into(), bd_2);
        members.insert(
            "partstudios/studio/bodydetails/index.json".into(),
            b"[3]".to_vec(),
        );
        features["features"][1]["parameters"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|p| p["parameterId"] == "depth")
            .unwrap()["expression"] = json!("#fwd");
        features["features"].as_array_mut().unwrap().insert(
            2,
            json!({
                "featureId": "late-fwd", "featureType": "assignVariable",
                "parameters": [
                    {"parameterId": "mode", "value": "ASSIGNED"},
                    {"parameterId": "variableType", "value": "LENGTH"},
                    {"parameterId": "name", "value": "fwd"},
                    {"parameterId": "lengthValue", "expression": "9 mm"}
                ]
            }),
        );
        members.insert(
            "partstudios/studio/features.json".into(),
            json::to_vec(&features).unwrap(),
        );
        members.insert(
            "partstudios/studio/variables.json".into(),
            json::to_vec(&json!({"variables": [{"name": "fwd", "type": "LENGTH", "value": 0.009, "expression": "9 mm"}]})).unwrap(),
        );
    });
    let fwd = review::decode(&fwd_bytes);
    let depth_p = fwd
        .ir()
        .design
        .parameters
        .iter()
        .find(|p| p.id.as_str() == id("parameter", "Plate/depth"))
        .unwrap();
    assert!(matches!(
        depth_p.definition,
        ParameterDefinition::Expression(cadmpeg_ir::design::expr::Expression::Source { .. })
    ));

    let err_bytes = edit_members(&bytes, |members| {
        let mut features: Value =
            json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
        features["features"][1]["parameters"][0]["versionId"] = json!("");
        members.insert(
            "variablestudios/same_vs/variables.json".into(),
            json::to_vec(&json!({"microversionId": "mv-1", "variables": [
                {"name": "same_pad", "type": "LENGTH", "value": "5 mm"},
                {"name": "same_pad", "type": "LENGTH", "value": "8 mm"}
            ]}))
            .unwrap(),
        );
        members.insert(
            "partstudios/studio/features.json".into(),
            json::to_vec(&features).unwrap(),
        );
    });
    let err = review::decode(&err_bytes);
    assert!(
        err.report()
            .losses
            .iter()
            .any(|l| OnshapeLossCode::VariableAmbiguous.matches(l)),
        "{:?}",
        err.report().losses
    );
    assert!(
        err.report()
            .losses
            .iter()
            .any(|l| OnshapeLossCode::ExternalReferenceMismatch.matches(l)),
        "{:?}",
        err.report().losses
    );
}

fn table_bundle(local: &Value, studio: &Value, names: Option<&[&str]>) -> Vec<u8> {
    edit_members(&fixture("plate-fillet"), |members| {
        let mut features: Value =
            json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
        let mut reference = json!({
            "featureId": "vs", "featureType": "variableStudioReference", "name": "Vars",
            "parameters": [
                {"parameterId": "variableStudioReference", "elementId": "studio_vars"},
                {"parameterId": "entireVariableStudio", "value": names.is_none()}
            ]
        });
        if let Some(names) = names {
            reference["variableNames"] = json!(names);
        }
        features["features"] = json!([reference]);
        for (path, value) in [
            ("partstudios/studio/features.json", &features),
            ("partstudios/studio/variables.json", local),
            ("variablestudios/studio_vars/variables.json", studio),
        ] {
            members.insert(path.into(), json::to_vec(value).unwrap());
        }
    })
}

fn variables(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<(String, Option<u32>)> {
    let mut variables: Vec<_> = result
        .ir()
        .design
        .parameters
        .iter()
        .filter_map(|parameter| {
            Some((
                parameter.name.as_ref()?.as_str().to_owned(),
                parameter.position,
            ))
        })
        .collect();
    variables.sort();
    variables
}

fn losses(result: &cadmpeg_ir::codec::DecodeResult, code: OnshapeLossCode) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| code.matches(loss))
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_table_row_that_does_not_read_costs_only_that_variable() {
    let table = |prefix: &str| {
        json!({"variables": [
            {"name": format!("{prefix}_a"), "type": "LENGTH", "value": 0.003},
            {"name": format!("{prefix}_text"), "type": "ANY", "value": "steel"},
            {"name": format!("{prefix}_flag"), "type": "ANY", "value": true},
            {"name": format!("{prefix}_list"), "type": "ANY", "value": [1, 2]},
            {"name": format!("{prefix}_other"), "type": "MASS", "value": 1.0},
            {"type": "LENGTH", "value": 0.001},
            {"name": format!("{prefix}_b"), "type": "NUMBER", "value": 4.0}
        ]})
    };
    let result = review::decode(&table_bundle(&table("local"), &table("studio"), None));
    let names: Vec<_> = variables(&result)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(names, ["local_a", "local_b", "studio_a", "studio_b"]);
    assert_eq!(variables(&result)[1].1, Some(6));
    let malformed = losses(&result, OnshapeLossCode::RecordMalformed);
    for prefix in ["local", "studio"] {
        for row in ["text", "flag", "list", "other"] {
            let subject = format!("subject: {prefix}_{row}");
            assert_eq!(
                malformed
                    .iter()
                    .filter(|loss| loss.ends_with(&subject))
                    .count(),
                1,
                "{malformed:?}"
            );
        }
    }
    assert_eq!(
        malformed
            .iter()
            .filter(|loss| loss.contains("row 5 has no name"))
            .count(),
        2,
        "{malformed:?}"
    );
    assert!(
        !malformed.iter().any(|loss| loss.contains("binds none")),
        "{malformed:?}"
    );
    review::validate(result);
}

#[test]
fn a_named_studio_variable_that_the_table_does_not_list_is_reported() {
    let studio = json!({"variables": [
        {"name": "a", "type": "LENGTH", "value": 0.003},
        {"name": "b", "type": "LENGTH", "value": 0.004}
    ]});
    let decode = |names: &[&str]| {
        review::decode(&table_bundle(
            &json!({"variables": []}),
            &studio,
            Some(names),
        ))
    };
    let listed = decode(&["a"]);
    assert!(losses(&listed, OnshapeLossCode::ExternalMemberMissing).is_empty());

    let partial = decode(&["a", "gone"]);
    assert_eq!(variables(&partial)[0].0, "a");
    assert_eq!(variables(&partial).len(), 1);
    let missing = losses(&partial, OnshapeLossCode::ExternalMemberMissing);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].ends_with("subject: gone"), "{missing:?}");
    review::validate(partial);

    let none = decode(&["gone"]);
    assert!(variables(&none).is_empty());
    let missing = losses(&none, OnshapeLossCode::ExternalMemberMissing);
    assert_eq!(missing.len(), 2, "{missing:?}");
    assert!(
        missing[1].contains("binds none of its variables: gone"),
        "{missing:?}"
    );
    review::validate(none);
}

#[test]
fn a_later_reference_binds_a_name_that_an_earlier_one_refuses() {
    let row =
        |name: &str, kind: &str, value: f64| json!({"name": name, "type": kind, "value": value});
    let kept = row("kept", "LENGTH", 0.001);
    for (earlier, code) in [
        (json!([kept]), OnshapeLossCode::ExternalMemberMissing),
        (
            json!([kept, row("gone", "MASS", 1.0)]),
            OnshapeLossCode::RecordMalformed,
        ),
        (
            json!([
                kept,
                row("gone", "LENGTH", 0.003),
                row("gone", "LENGTH", 0.004)
            ]),
            OnshapeLossCode::VariableAmbiguous,
        ),
    ] {
        let bytes = edit_members(&fixture("plate-fillet"), |members| {
            let mut features: Value =
                json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
            let reference = |native: &str, element: &str, names: &[&str]| {
                json!({
                    "featureId": native, "featureType": "variableStudioReference", "name": native,
                    "variableNames": names,
                    "parameters": [
                        {"parameterId": "variableStudioReference", "elementId": element},
                        {"parameterId": "entireVariableStudio", "value": false}
                    ]
                })
            };
            let mut plate = features["features"][1].clone();
            plate["parameters"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|parameter| parameter["parameterId"] == "depth")
                .unwrap()["expression"] = json!("#gone");
            features["features"] = json!([
                reference("first", "first_vars", &["kept", "gone"]),
                reference("second", "second_vars", &["gone"]),
                features["features"][0],
                plate
            ]);
            features["rollbackIndex"] = json!(4);
            for (path, value) in [
                ("partstudios/studio/features.json", features),
                (
                    "variablestudios/first_vars/variables.json",
                    json!({"variables": earlier}),
                ),
                (
                    "variablestudios/second_vars/variables.json",
                    json!({"variables": [row("gone", "LENGTH", 0.005)]}),
                ),
            ] {
                members.insert(path.into(), json::to_vec(&value).unwrap());
            }
        });
        let result = review::decode(&bytes);
        let refused = losses(&result, code);
        assert_eq!(refused.len(), 1, "{refused:?}");
        assert!(refused[0].ends_with("subject: gone"), "{refused:?}");
        let depth = result
            .ir()
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str() == id("parameter", "Plate/depth"))
            .unwrap();
        assert!(matches!(
            depth.definition,
            ParameterDefinition::Expression(cadmpeg_ir::design::expr::Expression::Neutral(_))
        ));
        let unread: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.message.contains("#gone"))
            .collect();
        assert!(unread.is_empty(), "{unread:?}");
        assert_eq!(
            review::design_operation(result.ir(), "Plate")["kind"],
            "extrude"
        );
        review::validate(result);
    }
}

#[test]
fn an_assigned_variable_keeps_the_table_row_that_does_not_read() {
    let bytes = edit_members(&fixture("plate-fillet"), |members| {
        let mut features: Value =
            json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
        features["features"] = json!([{
            "featureId": "assign-width", "featureType": "assignVariable", "name": "Width",
            "parameters": [
                {"parameterId": "mode", "value": "ASSIGNED"},
                {"parameterId": "variableType", "value": "LENGTH"},
                {"parameterId": "name", "value": "width"},
                {"parameterId": "lengthValue", "expression": "9 mm"}
            ]
        }]);
        let table = json!({"variables": [
            {"name": "a", "type": "LENGTH", "value": 0.003},
            {"name": "width", "type": "LENGTH", "value": null}
        ]});
        for (path, value) in [
            ("partstudios/studio/features.json", &features),
            ("partstudios/studio/variables.json", &table),
        ] {
            members.insert(path.into(), json::to_vec(value).unwrap());
        }
    });
    let result = review::decode(&bytes);
    let malformed = losses(&result, OnshapeLossCode::RecordMalformed);
    assert_eq!(malformed.len(), 1, "{malformed:?}");
    assert_eq!(
        variables(&result),
        [("a".to_owned(), Some(0)), ("width".to_owned(), Some(1))]
    );
    review::validate(result);
}

#[test]
fn assigned_variables_take_their_row_of_the_captured_variable_table() {
    let decode = |rows: &[&str]| {
        let bytes = edit_members(&fixture("plate-fillet"), |members| {
            let mut features: Value =
                json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
            features["features"].as_array_mut().unwrap().push(json!({
                "featureId": "assign-width", "featureType": "assignVariable", "name": "Width",
                "parameters": [
                    {"parameterId": "mode", "value": "ASSIGNED"},
                    {"parameterId": "variableType", "value": "LENGTH"},
                    {"parameterId": "name", "value": "width"},
                    {"parameterId": "lengthValue", "expression": "9 mm"}
                ]
            }));
            members.insert(
                "partstudios/studio/features.json".into(),
                json::to_vec(&features).unwrap(),
            );
            if !rows.is_empty() {
                let rows: Vec<Value> = rows
                    .iter()
                    .map(|name| json!({"name": name, "type": "LENGTH", "value": 0.009, "expression": "9 mm"}))
                    .collect();
                members.insert(
                    "partstudios/studio/variables.json".into(),
                    json::to_vec(&json!({"variables": rows})).unwrap(),
                );
            }
        });
        let result = review::decode(&bytes);
        let mut positions: Vec<_> = result
            .ir()
            .design
            .parameters
            .iter()
            .filter(|parameter| parameter.owner.is_none())
            .map(|parameter| {
                (
                    parameter.name.as_ref().unwrap().as_str().to_owned(),
                    parameter.position,
                )
            })
            .collect();
        positions.sort();
        review::validate(result);
        positions
    };
    let own = |name: &str, position| (name.to_owned(), position);
    assert_eq!(
        decode(&["a", "b", "c", "d", "width"]),
        [
            own("a", Some(0)),
            own("b", Some(1)),
            own("c", Some(2)),
            own("d", Some(3)),
            own("width", Some(4)),
        ]
    );
    assert_eq!(
        decode(&["a", "b", "c", "d"]),
        [
            own("a", Some(0)),
            own("b", Some(1)),
            own("c", Some(2)),
            own("d", Some(3)),
            own("width", None),
        ]
    );
    assert!(matches!(decode(&[]).as_slice(), [(name, Some(_))] if name == "width"));
}

#[test]
fn repeated_assignments_have_no_captured_variable_table_position() {
    let bytes = edit_members(&fixture("plate-fillet"), |members| {
        let mut features: Value =
            json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
        let assignment = |id: &str| {
            json!({
                "featureId": id, "featureType": "assignVariable", "suppressed": false,
                "parameters": [
                    {"parameterId": "mode", "value": "ASSIGNED"},
                    {"parameterId": "variableType", "value": "LENGTH"},
                    {"parameterId": "name", "value": "x"},
                    {"parameterId": "lengthValue", "expression": "9 mm"}
                ]
            })
        };
        features["features"] = json!([
            {"featureId": "extrude1", "featureType": "extrude", "parameters": []},
            {"featureId": "extrude2", "featureType": "extrude", "parameters": []},
            assignment("id1"),
            assignment("id2")
        ]);
        members.insert(
            "partstudios/studio/features.json".into(),
            json::to_vec(&features).unwrap(),
        );
        members.insert(
            "partstudios/studio/variables.json".into(),
            json::to_vec(&json!({"variables": [
                {"name": "a", "type": "LENGTH", "value": 0.009, "expression": "9 mm"},
                {"name": "x", "type": "LENGTH", "value": 0.009, "expression": "9 mm"}
            ]}))
            .unwrap(),
        );
    });
    let result = review::decode(&bytes);
    let mut variables: Vec<_> = result
        .ir()
        .design
        .parameters
        .iter()
        .filter(|parameter| parameter.owner.is_none())
        .map(|parameter| {
            (
                parameter.name.as_ref().unwrap().as_str(),
                parameter.position,
            )
        })
        .collect();
    variables.sort();
    assert_eq!(variables, [("a", Some(0)), ("x", None)]);
    review::validate(result);
}

#[test]
fn region_refuses_construction_boundary_tangent_ambiguity_and_overlapping_interiors() {
    let constr = review::edit(
        &circle_seam_region_bundle(false, false, None),
        |path, response| {
            if path.ends_with("features.json") {
                response["features"][0]["entities"][1]["isConstruction"] = json!(true);
            }
        },
    );
    let r = review::decode(&constr);
    assert!(r
        .report()
        .losses
        .iter()
        .any(|l| l.message.contains("construction geometry")));

    let zero_span = review::edit(&fixture("default-plane-regions"), |path, response| {
        if !path.ends_with("features.json") {
            return;
        }
        response["features"][0]["entities"] = json!([
            {
                "btType": "BTMSketchCurve-4",
                "entityId": "ring",
                "geometry": {
                    "btType": "BTCurveGeometryCircle-115",
                    "xCenter": 0.0, "yCenter": 0.0, "radius": 0.01,
                    "xDir": 1.0, "yDir": 0.0, "clockwise": false
                }
            },
            {
                "btType": "BTMSketchCurveSegment-155",
                "entityId": "tangent",
                "startParam": -0.01, "endParam": 0.01,
                "geometry": {
                    "btType": "BTCurveGeometryLine-117",
                    "pntX": 0.01, "pntY": 0.0, "dirX": 0.0, "dirY": 1.0
                }
            }
        ]);
        response["features"][0]["constraints"] = json!([]);
        let query = &mut response["features"][1]["parameters"][2]["queries"][0];
        let tpl = crate::reader::query::resolved(query).unwrap();
        let op = tpl["operationId"][0]
            .as_str()
            .unwrap()
            .strip_suffix(".imprint")
            .unwrap()
            .to_owned();
        let src = |name: &str| json!({"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY","operationId":[format!("{op}.wireOp")],"sketchEntityId":name});
        let vtx = |side: i64| json!([{"entityType":"VERTEX","historyType":"CREATION","queryType":"INTERSECT","operationId":[format!("{op}.imprint")],"derivedFrom":[src("ring"),src("tangent")]}, side]);
        let face = json!({
            "entityType": "FACE", "historyType": "CREATION", "queryType": "IMPRINT",
            "operationId": [format!("{op}.imprint")],
            "disambiguationData": [{"disambiguationType": "TOPOLOGY", "entities": [[
                {"entityType": "EDGE", "historyType": "CREATION", "queryType": "IMPRINT",
                 "operationId": [format!("{op}.imprint")], "derivedFrom": src("ring"),
                 "disambiguationData": [{"disambiguationType": "TOPOLOGY", "entities": [vtx(1), vtx(-1)]}]},
                1
            ]]}]
        });
        query["deterministicIds"] = json!(["deg"]);
        replace_query(query, &face);
    });
    let rz = review::decode(&zero_span);
    assert!(rz
        .report()
        .losses
        .iter()
        .any(|l| l.message.contains("ambiguous")));

    let overlap_arcs = review::edit(&fixture("default-plane-regions"), |path, response| {
        if !path.ends_with("features.json") {
            return;
        }
        response["features"][0]["entities"] = json!([
            {
                "btType": "BTMSketchCurveSegment-155",
                "entityId": "arc_a",
                "startParam": 0.0, "endParam": std::f64::consts::PI,
                "geometry": {
                    "btType": "BTCurveGeometryCircle-115",
                    "xCenter": 0.0, "yCenter": 0.0, "radius": 0.01,
                    "xDir": 1.0, "yDir": 0.0, "clockwise": false
                }
            },
            {
                "btType": "BTMSketchCurveSegment-155",
                "entityId": "arc_b",
                "startParam": 0.0, "endParam": std::f64::consts::PI,
                "geometry": {
                    "btType": "BTCurveGeometryCircle-115",
                    "xCenter": 0.0, "yCenter": 0.0, "radius": 0.01,
                    "xDir": 0.0, "yDir": 1.0, "clockwise": false
                }
            }
        ]);
        response["features"][0]["constraints"] = json!([]);
        let query = &mut response["features"][1]["parameters"][2]["queries"][0];
        let tpl = crate::reader::query::resolved(query).unwrap();
        let op = tpl["operationId"][0]
            .as_str()
            .unwrap()
            .strip_suffix(".imprint")
            .unwrap()
            .to_owned();
        let edge = |name: &str| json!([{"entityType":"EDGE","historyType":"CREATION","queryType":"IMPRINT","operationId":[format!("{op}.imprint")],"derivedFrom":{"entityType":"EDGE","historyType":"CREATION","queryType":"SKETCH_ENTITY","operationId":[format!("{op}.wireOp")],"sketchEntityId":name}}, 1]);
        let mut face = tpl.clone();
        face["disambiguationData"][0]["entities"] = json!([edge("arc_a"), edge("arc_b")]);
        replace_query(query, &face);
    });
    let ro = review::decode(&overlap_arcs);
    assert!(
        ro.report()
            .losses
            .iter()
            .any(|l| l.message.contains("open or ambiguous") || l.message.contains("intersects")),
        "{:?}",
        ro.report().losses
    );
}

fn assigned_values(variables: &[(&str, &str, &str, &str)], rows: &Value) -> Vec<(String, Value)> {
    edited_values(variables, rows, |_| {})
}

fn edited_values(
    variables: &[(&str, &str, &str, &str)],
    rows: &Value,
    edit: impl Fn(&mut Value),
) -> Vec<(String, Value)> {
    let bytes = edit_members(&fixture("plate-fillet"), |members| {
        let mut features: Value =
            json::from_slice(members.get("partstudios/studio/features.json").unwrap()).unwrap();
        for (index, (name, kind, key, expression)) in variables.iter().enumerate() {
            features["features"].as_array_mut().unwrap().push(json!({
                "featureId": format!("assign-{index}"), "featureType": "assignVariable",
                "name": format!("Assign {index}"),
                "parameters": [
                    {"parameterId": "mode", "value": "ASSIGNED"},
                    {"parameterId": "variableType", "value": kind},
                    {"parameterId": "name", "value": name},
                    {"parameterId": key, "expression": expression, "value": 0.0, "units": ""}
                ]
            }));
        }
        edit(&mut features["features"]);
        members.insert(
            "partstudios/studio/features.json".into(),
            json::to_vec(&features).unwrap(),
        );
        members.insert(
            "partstudios/studio/variables.json".into(),
            json::to_vec(&json!({"variables": rows})).unwrap(),
        );
    });
    let result = review::decode(&bytes);
    let values = json::to_value(&result.ir().design.parameters)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter(|parameter| {
            variables
                .iter()
                .any(|(name, ..)| parameter["name"] == *name)
        })
        .map(|parameter| {
            (
                parameter["name"].as_str().unwrap().to_owned(),
                parameter.get("value").cloned().unwrap_or(Value::Null),
            )
        })
        .collect();
    review::validate(result);
    values
}

#[test]
fn a_stored_zero_beside_an_expression_is_not_the_variable_value() {
    let count = ("count", "NUMBER", "numberValue", "3");
    let values = assigned_values(&[count], &json!([]));
    assert_eq!(values, [("count".to_owned(), Value::Null)]);
}

#[test]
fn the_variable_table_gives_the_value_of_a_length_without_a_unit() {
    let values = assigned_values(
        &[
            ("count", "NUMBER", "numberValue", "3"),
            ("gap", "LENGTH", "lengthValue", "2"),
        ],
        &json!([
            {"name": "count", "type": "NUMBER", "value": "3", "expression": "3"},
            {"name": "gap", "type": "LENGTH", "value": "0.0508 meter", "expression": "2"}
        ]),
    );
    let number = |name: &str| {
        values
            .iter()
            .find(|(found, _)| found == name)
            .and_then(|(_, value)| value["value"].as_f64())
            .unwrap_or_else(|| panic!("{name}: {values:?}"))
    };
    assert!((number("count") - 3.0).abs() < 1e-12);
    assert!((number("gap") - 50.8).abs() < 1e-9);
}

#[test]
fn the_variable_table_gives_no_value_to_a_name_that_two_features_assign() {
    let values = assigned_values(
        &[
            ("gap", "LENGTH", "lengthValue", "2"),
            ("gap", "LENGTH", "lengthValue", "3"),
        ],
        &json!([{"name": "gap", "type": "LENGTH", "value": "0.0762 meter", "expression": "3"}]),
    );
    assert!(!values.is_empty());
    assert!(
        values.iter().all(|(_, value)| value.is_null()),
        "{values:?}"
    );
}

fn assignment<'a>(features: &'a mut Value, id: &str) -> &'a mut Value {
    features
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|feature| feature["featureId"] == *id)
        .unwrap()
}

#[test]
fn a_suppressed_assignment_leaves_the_table_value_to_the_active_one() {
    for suppressed in ["assign-0", "assign-1"] {
        for key in ["suppressed", "parentSuppressed"] {
            let values = edited_values(
                &[
                    ("gap", "LENGTH", "lengthValue", "2"),
                    ("gap", "LENGTH", "lengthValue", "2"),
                ],
                &json!([
                    {"name": "gap", "type": "LENGTH", "value": "0.0508 meter", "expression": "2"}
                ]),
                |features| assignment(features, suppressed)[key] = json!(true),
            );
            let stated: Vec<_> = values
                .iter()
                .filter_map(|(_, value)| value["value"].as_f64())
                .collect();
            assert_eq!(stated.len(), 1, "{suppressed} {key}: {values:?}");
            assert!((stated[0] - 50.8).abs() < 1e-9, "{values:?}");
        }
    }
}

#[test]
fn a_measured_assignment_of_the_same_name_owns_the_table_value() {
    let values = edited_values(
        &[
            ("gap", "LENGTH", "lengthValue", "2"),
            ("gap", "LENGTH", "lengthValue", "2"),
        ],
        &json!([{"name": "gap", "type": "LENGTH", "value": "0.0762 meter", "expression": "3 in"}]),
        |features| {
            assignment(features, "assign-1")["parameters"][0]["value"] = json!("MEASURED");
        },
    );
    assert!(!values.is_empty());
    assert!(
        values.iter().all(|(_, value)| value.is_null()),
        "{values:?}"
    );
}

#[test]
fn a_table_variable_keeps_a_true_zero() {
    let bytes = edit_members(&fixture("plate-fillet"), |members| {
        members.insert(
            "partstudios/studio/variables.json".into(),
            json::to_vec(&json!({"variables": [
                {"name": "gap", "type": "LENGTH", "value": "0.0 meter", "expression": "0 mm"}
            ]}))
            .unwrap(),
        );
    });
    let result = review::decode(&bytes);
    let gap = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "gap")
        })
        .unwrap();
    assert_eq!(
        json::to_value(gap).unwrap()["value"]["value"].as_f64(),
        Some(0.0)
    );
}

fn studio_reference(id: &str) -> Value {
    json!({"featureId":id, "featureType":"variableStudioReference", "name":id,
    "variableNames":["gap"],
    "parameters":[
        {"parameterId":"variableStudioReference","elementId":"studio_vars"},
        {"parameterId":"entireVariableStudio","value":false}
    ]})
}

#[test]
fn a_later_refusal_of_a_name_ends_the_assignment_before_it() {
    use crate::test_support::review::variable;
    let studio = json!({"variables":[{"name":"gap","type":"ANY","value":"steel"}]});
    for refused_again in [false, true] {
        let bytes = edit_members(
            &table_bundle(&json!({"variables":[]}), &studio, None),
            |members| {
                let path = "partstudios/studio/features.json";
                let mut features: Value = json::from_slice(members.get(path).unwrap()).unwrap();
                let mut steps = vec![
                    studio_reference("first"),
                    variable("gap", "assigned", "LENGTH", "3 mm"),
                ];
                if refused_again {
                    steps.push(studio_reference("second"));
                }
                steps.push(variable("used", "user", "LENGTH", "#gap * 2"));
                features["features"] = json!(steps);
                members.insert(path.into(), json::to_vec(&features).unwrap());
            },
        );
        let result = review::decode(&bytes);
        let wire = json::to_value(&result.ir().design.parameters).unwrap();
        let of = |name: &str| {
            wire.as_array()
                .unwrap()
                .iter()
                .find(|parameter| parameter["name"] == name)
                .unwrap_or_else(|| panic!("{name}: {wire}"))
        };
        let assigned = of("gap")["id"].as_str().unwrap();
        let bound = of("used")["definition"].to_string().contains(assigned);
        assert_eq!(bound, !refused_again, "{wire}");
        review::validate(result);
    }
}

#[test]
fn a_part_of_a_studio_without_names_selects_no_variable() {
    let studio = json!({"variables":[{"name":"a","type":"LENGTH","value":0.003}]});
    let bytes = edit_members(
        &table_bundle(&json!({"variables":[]}), &studio, Some(&[])),
        |members| {
            let path = "partstudios/studio/features.json";
            let mut features: Value = json::from_slice(members.get(path).unwrap()).unwrap();
            features["features"][0]
                .as_object_mut()
                .unwrap()
                .remove("variableNames");
            members.insert(path.into(), json::to_vec(&features).unwrap());
        },
    );
    let result = review::decode(&bytes);
    assert_eq!(variables(&result), []);
    let malformed = losses(&result, OnshapeLossCode::RecordMalformed);
    assert_eq!(malformed.len(), 1, "{malformed:?}");
    assert!(malformed[0].contains("variableNames"), "{malformed:?}");
    review::validate(result);
}

#[test]
fn an_unreadable_studio_variable_name_is_reported_beside_the_named_ones() {
    let studio = json!({"variables":[
        {"name":"a","type":"LENGTH","value":0.003},
        {"name":"b","type":"LENGTH","value":0.004}
    ]});
    for unread in [json!(7), json!(" ")] {
        let bytes = edit_members(
            &table_bundle(&json!({"variables":[]}), &studio, Some(&["a"])),
            |members| {
                let path = "partstudios/studio/features.json";
                let mut features: Value = json::from_slice(members.get(path).unwrap()).unwrap();
                features["features"][0]["variableNames"] = json!(["a", unread]);
                members.insert(path.into(), json::to_vec(&features).unwrap());
            },
        );
        let result = review::decode(&bytes);
        assert_eq!(variables(&result).len(), 1);
        let malformed = losses(&result, OnshapeLossCode::RecordMalformed);
        assert_eq!(malformed.len(), 1, "{malformed:?}");
        assert!(malformed[0].contains("entry 1"), "{malformed:?}");
        review::validate(result);
    }
}

#[test]
fn a_reference_that_binds_nothing_names_a_few_variables_and_counts_the_rest() {
    let rows: Vec<_> = (0..100)
        .map(|index| json!({"name":format!("lost_{index:03}"),"type":"ANY","value":"steel"}))
        .collect();
    let result = review::decode(&table_bundle(
        &json!({"variables":[]}),
        &json!({"variables":rows}),
        None,
    ));
    let malformed = losses(&result, OnshapeLossCode::RecordMalformed);
    let whole: Vec<_> = malformed
        .iter()
        .filter(|loss| loss.contains("binds none"))
        .collect();
    assert_eq!(whole.len(), 1, "{malformed:?}");
    assert!(whole[0].matches("lost_").count() <= 8, "{whole:?}");
    assert!(whole[0].contains("lost_000"), "{whole:?}");
}
