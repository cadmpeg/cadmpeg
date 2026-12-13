// SPDX-License-Identifier: Apache-2.0
//! Derived Part Studio references and the Booleans that consume their bodies.
#![allow(clippy::indexing_slicing)]

use super::bundle::{changed, design_kinds, read};
use crate::test_support::{fixture, Charge};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::unknown::part::Cause;
use serde_json::Value;
use std::io::{Cursor, Read, Write};

const HOST: &str = "partstudios/studio/features.json";
const SOURCE_STUDIO: &str =
    "references/111111111111111111111111/222222222222222222222222/444444444444444444444444/";

fn has_unsupported(report: &crate::test_support::Report) -> bool {
    report
        .losses()
        .iter()
        .any(|loss| loss.code.as_deref() == Some("onshape/history.not-supported"))
}

#[test]
fn derived_studio_states_stored_geometry_and_generated_boolean_operands() {
    let (model, report) = read(&fixture("derived")).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "stored", "combine"],
        "{:?}",
        report.losses()
    );
    assert_eq!(
        model.ir.geometry.bodies.len(),
        1,
        "intermediate bodies must not enter final geometry"
    );
    assert!(!has_unsupported(&report), "{:?}", report.losses());
    let root = model
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(
        root.storage,
        cadmpeg_ir::products::Storage::File {
            document: cadmpeg_ir::products::ExternalDocument {
                version: cadmpeg_core::text::NonBlankString::new("222222222222222222222222"),
                ..cadmpeg_ir::products::ExternalDocument::document_id("111111111111111111111111")
                    .with_object("studio")
            },
            source: None,
        }
    );
    let combine = crate::test_support::review::design_operation(&model.ir, "Cut");
    assert_eq!(combine["kind"], "combine");
    assert_eq!(combine["value"]["op"]["kind"], "cut");
    for (role, source_id, owner) in [
        ("target", "base", "Plate"),
        ("tools", "inserted", "Derived"),
    ] {
        let picks = combine["value"][role]["picks"]["value"].as_array().unwrap();
        assert!(!picks.is_empty());
        for pick in picks {
            assert_eq!(pick["target"]["kind"], "native");
            assert_eq!(pick["native"]["value"]["value"], source_id);
            let within = &pick["target"]["value"]["within"];
            assert_eq!(within["kind"], "feature");
            assert_eq!(
                within["value"],
                crate::reader::id("feature", owner),
                "{pick}"
            );
        }
    }
}

#[test]
fn a_consumed_intermediate_part_name_is_reported() {
    for unread in [false, true] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == "partstudios/studio/bodydetails/4.json" {
                if unread {
                    value["microversionId"] = json!("different");
                } else {
                    value["bodies"][0]["id"] = json!("finished");
                }
            }
        });
        let result = crate::test_support::review::decode(&bytes);
        assert!(
            result.report().losses.iter().any(|loss| {
                crate::loss::OnshapeLossCode::HistoricalPartName.matches(loss)
                    && loss.message.contains("base")
                    && loss.message.contains("Plate")
            }),
            "{:?}",
            result.report().losses
        );
    }
}

#[test]
fn an_intermediate_part_name_without_a_current_body_is_charged_to_its_feature() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == "partstudios/studio/bodydetails/4.json" {
            value["bodies"][0]["id"] = json!("finished");
        }
    });
    let result = crate::test_support::review::decode(&bytes);
    let charged: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| crate::loss::OnshapeLossCode::HistoricalPartName.matches(loss))
        .collect();
    assert_eq!(charged.len(), 1, "{:?}", result.report().losses);
    assert!(
        charged[0].message.ends_with("; subject: Plate"),
        "{}",
        charged[0].message
    );
}

#[test]
fn an_intermediate_part_name_that_matches_a_current_body_is_not_charged() {
    let result = crate::test_support::review::decode(&fixture("derived"));
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| !crate::loss::OnshapeLossCode::HistoricalPartName.matches(loss)),
        "{:?}",
        result.report().losses
    );
}

#[test]
fn derived_resolved_parts_can_select_the_entire_referenced_studio() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][2]["parameters"][1]["partQuery"]["queries"] =
                json!([{"deterministicIds":["tool"]}]);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "stored", "combine"],
        "{:?}",
        report.losses()
    );
}

#[test]
fn derived_reference_mismatches_and_unresolved_boolean_bodies_stop_history() {
    for failure in [
        "missing",
        "version",
        "microversion",
        "source-final-parts",
        "configuration",
        "placement",
        "location",
        "mate-connectors-off",
        "sheet-metal",
        "old-ui",
        "part-identity",
        "unspecified-parameter",
        "old-derived-type",
        "old-boolean-type",
        "subset",
        "source-query",
        "tools",
        "duplicate",
        "body-name",
        "replaced-body",
        "custom",
        "boolean-option",
        "changed-producer",
        "boolean-query-namespace",
        "unknown-source-body",
        "inconsistent",
    ] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == HOST {
                match failure {
                    "custom" => value["features"][2]["namespace"] = json!("custom"),
                    "boolean-query-namespace" => {
                        value["features"][3]["parameters"][2]["queries"][0]["namespace"] =
                            json!("custom");
                    }
                    "old-boolean-type" => value["features"][3]["featureType"] = json!("boolean"),
                    "boolean-option" => value["features"][3]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"parameterId":"offset","value":true})),
                    "missing" => {
                        value["features"][2]["parameters"][1]["elementId"] =
                            json!("555555555555555555555555");
                    }
                    "version" => {
                        value["features"][2]["parameters"][1]["versionId"] =
                            json!("666666666666666666666666");
                    }
                    "configuration" => {
                        value["features"][2]["parameters"][1]["configuration"] =
                            json!([{"parameterId":"size","value":"large"}]);
                    }
                    "placement" => value["features"][2]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"btType":"BTMParameterEnum-145","parameterId":"placement","value":"AT_MATE_CONNECTOR"})),
                    "location" => value["features"][2]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"parameterId":"location","queries":[{"deterministicIds":["connector"]}]})),
                    "mate-connectors-off" => value["features"][2]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"parameterId":"includeMateConnectors","value":false})),
                    "sheet-metal" => value["features"][2]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"parameterId":"preserveActiveSheetMetal","value":true})),
                    "old-ui" => value["features"][2]["parameters"][0]["value"] = json!(false),
                    "part-identity" => {
                        value["features"][2]["parameters"][1]["partIdentity"] =
                            json!({"id":"part"});
                    }
                    "unspecified-parameter" => value["features"][2]["parameters"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"parameterId":"mateConnector","value":true})),
                    "old-derived-type" => value["features"][2]["featureType"] = json!("derived"),
                    "subset" => {
                        value["features"][2]["parameters"][1]["partQuery"]["queries"] =
                            json!([{"deterministicIds":["another-source-part"]}]);
                    }
                    "source-query" => {
                        value["features"][2]["parameters"][1]["partQuery"]["queries"] = json!([{"deterministicIds":["tool"],"queryString":"opaque source selection"}]);
                    }
                    "tools" => {
                        value["features"][3]["parameters"][2]["queries"][0]["deterministicIds"] =
                            json!(["absent"]);
                    }
                    "duplicate" => {
                        value["features"][3]["parameters"][2]["queries"][0]["deterministicIds"] =
                            json!(["inserted", "inserted"]);
                    }
                    _ => {}
                }
            }
            if path == "partstudios/studio/bodydetails/3.json" {
                if failure == "changed-producer" {
                    value["bodies"][0]["properties"]["changed"] = json!(true);
                }
                if failure == "body-name" {
                    value["bodies"][1]["properties"]["name"] = json!("Unmatched");
                }
                if failure == "replaced-body" {
                    value["bodies"].as_array_mut().unwrap().remove(0);
                }
            }
            if failure == "unknown-source-body"
                && path.starts_with("references/")
                && path.ends_with("bodydetails/2.json")
            {
                value["bodies"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"id":"unknown"}));
            }
            if failure == "microversion"
                && path.starts_with("references/")
                && path.ends_with("features.json")
            {
                value["sourceMicroversion"] = json!("other");
            }
            if failure == "source-final-parts"
                && path.starts_with("references/")
                && path.ends_with("bodydetails/index.json")
            {
                *value = json!([0, 1]);
            }
            if failure == "inconsistent" && path == format!("{SOURCE_STUDIO}manifest.json") {
                value["consistent"] = json!(false);
            }
        });
        let (model, report) = read(&bytes).unwrap();
        assert!(has_unsupported(&report), "{failure}: {:?}", report.losses());
        assert!(model.source_step.is_some());
    }
}

#[test]
fn derived_subtraction_keeps_the_tools_choice_and_reads_the_targets() {
    for keep in [false, true] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == HOST {
                value["features"][3]["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|p| p["parameterId"] == "keepTools")
                    .unwrap()["value"] = json!(keep);
            }
        });
        let (model, report) = read(&bytes).unwrap();
        let operation = crate::test_support::review::design_operation(&model.ir, "Cut");
        assert_eq!(
            operation["value"]["op"]["kind"],
            "cut",
            "{:?}",
            report.losses()
        );
        assert_eq!(
            operation["value"]["tools_after"],
            if keep { "kept" } else { "consumed" }
        );
    }
}

#[test]
fn derived_union_and_intersection_use_peer_tools_and_ignore_stale_targets() {
    for source in ["UNION", "INTERSECTION"] {
        for stale_targets in [false, true] {
            let bytes = changed(&fixture("derived"), |path, value| {
                if path == HOST {
                    let parameters = value["features"][3]["parameters"].as_array_mut().unwrap();
                    parameters[0]["value"] = json!(source);
                    if stale_targets {
                        // `targets` is hidden unless the operation is SUBTRACTION.
                        parameters[1]["queries"] = json!([{"deterministicIds":["absent"]}]);
                    } else {
                        parameters.remove(1);
                    }
                }
            });
            let (model, report) = read(&bytes).unwrap();
            let op = crate::test_support::review::design_operation(&model.ir, "Cut");
            assert_eq!(op["kind"], "combine");
            assert!(op["value"].get("target").is_none());
            assert!(!report
                .losses()
                .iter()
                .any(|loss| loss.detail.contains("as peers")));
        }
    }
}

#[test]
fn derived_boolean_operation_is_exactly_union_subtraction_or_intersection() {
    for source in ["ADD", "REMOVE", "INTERSECT"] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == HOST {
                value["features"][3]["parameters"][0]["value"] = json!(source);
            }
        });
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            crate::test_support::review::design_operation(&model.ir, "Cut")["kind"],
            "unresolved",
            "{source}"
        );
        assert!(
            report.losses().iter().any(|loss| loss
                .detail
                .contains("this Boolean operation is not supported yet")),
            "{source}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn derived_insert_accepts_the_import_derived_parameter_set_at_its_defaults() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            let parameters = value["features"][2]["parameters"].as_array_mut().unwrap();
            parameters.extend([
                json!({"btType":"BTMParameterBoolean-144","parameterId":"preserveActiveSheetMetal","value":false}),
                json!({"btType":"BTMParameterQueryList-148","parameterId":"location","queries":[]}),
                json!({"btType":"BTMParameterEnum-145","enumName":"DerivedPlacementType","parameterId":"placement","value":"AT_ORIGIN"}),
                json!({"btType":"BTMParameterQuantity-147","isInteger":false,"parameterId":"mateConnectorIndex","units":"","expression":"-1","value":-1.0}),
                json!({"btType":"BTMParameterQuantity-147","isInteger":false,"parameterId":"mateConnectorId","units":"","expression":"0","value":0.0}),
                json!({"btType":"BTMParameterQuantity-147","isInteger":false,"parameterId":"mateConnectorIndexInFeature","units":"","expression":"-1","value":-1.0}),
                json!({"btType":"BTMParameterBoolean-144","parameterId":"includeMateConnectors","value":true}),
                json!({"btType":"BTMParameterBoolean-144","parameterId":"includeProperties","value":true}),
                json!({"btType":"BTMParameterQueryList-148","parameterId":"parts","queries":[]}),
                json!({"btType":"BTMParameterDerived-864","configuration":[],"imports":[],"namespace":"","parameterId":"buildFunction"}),
            ]);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "stored", "combine"],
        "{:?}",
        report.losses()
    );
    assert!(!report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("parameter buildFunction")));
}

#[test]
fn derived_studios_validate_their_own_pin_and_continue_after_a_bad_reference_record() {
    for bad_record in [false, true] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if !path.starts_with("references/") {
                return;
            }
            if path.ends_with("manifest.json") {
                value["document"]["microversion"] = json!("referenced-microversion");
            }
            for key in ["sourceMicroversion", "microversionId"] {
                if value.get(key).is_some() {
                    value[key] = json!("referenced-microversion");
                }
            }
            if bad_record && path.ends_with("features.json") {
                value["features"][1]
                    .as_object_mut()
                    .unwrap()
                    .remove("featureId");
            }
        });
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "stored", "combine"],
            "{:?}",
            report.losses()
        );
        assert!(!has_unsupported(&report), "{:?}", report.losses());
        assert_eq!(
            report.losses().iter().any(|loss| loss.states(
                "onshape/record.malformed",
                Charge::GivenUp(Cause::Unreadable)
            ) && loss.detail.contains("featureId is missing")),
            bad_record,
            "{:?}",
            report.losses()
        );
    }
}

#[test]
fn derived_boolean_without_keep_tools_defaults_to_false() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][3]["parameters"]
                .as_array_mut()
                .unwrap()
                .retain(|p| p["parameterId"] != "keepTools");
        }
    });
    let (model, report) = read(&bytes).unwrap();
    let operation = crate::test_support::review::design_operation(&model.ir, "Cut");
    assert_eq!(
        operation["value"]["op"]["kind"],
        "cut",
        "{:?}",
        report.losses()
    );
    assert_eq!(operation["value"]["tools_after"], "consumed");
}

#[test]
fn derived_boolean_with_a_non_boolean_keep_tools_stays_native_and_keeps_later_records() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][3]["parameters"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|p| p["parameterId"] == "keepTools")
                .unwrap()["value"] = json!("false");
            let mut later = value["features"][0].clone();
            later["featureId"] = json!("later-sketch");
            value["features"].as_array_mut().unwrap().push(later);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        crate::test_support::review::design_operation(&model.ir, "later-sketch")["kind"],
        "sketch"
    );
    assert!(
        report.losses().iter().any(|loss| loss.code.as_deref()
            == Some("onshape/history.not-supported")
            && loss.detail.contains("keepTools")),
        "{:?}",
        report.losses()
    );
    assert!(model.source_step.is_some());
}

#[test]
fn refused_host_creator_cannot_prove_a_derived_boolean_operand() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][1]["parameters"]
                .as_array_mut()
                .unwrap()
                .retain(|p| p["parameterId"] != "depth");
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert!(has_unsupported(&report), "{:?}", report.losses());
    assert!(model.source_step.is_some());
}

#[test]
fn derived_bundle_admits_the_selected_root_when_it_is_not_the_first_element() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == "manifest.json" {
            value["elements"]
                .as_array_mut()
                .unwrap()
                .insert(0, json!({"id":"unrelated","type":"PARTSTUDIO"}));
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "stored", "combine"],
        "{:?}",
        report.losses()
    );
}

#[test]
fn derived_boolean_dependencies_follow_stored_operand_order() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][3]["parameters"]
                .as_array_mut()
                .unwrap()
                .swap(1, 2);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "stored", "combine"],
        "{:?}",
        report.losses()
    );
    let operation = crate::test_support::review::design_operation(&model.ir, "Cut");
    assert_eq!(
        operation["value"]["target"]["picks"]["value"][0]["native"]["value"]["value"],
        "base"
    );
    assert_eq!(
        operation["value"]["tools"]["picks"]["value"][0]["native"]["value"]["value"],
        "inserted"
    );
}

/// The fixture with its host studio renamed, folder and manifest included.
fn renamed_host(id: &str) -> Vec<u8> {
    let bytes = fixture("derived");
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        member.read_to_end(&mut data).unwrap();
        let name = member.name().unwrap().to_string();
        let name = match name.strip_prefix("partstudios/studio/") {
            Some(rest) => format!("partstudios/{id}/{rest}"),
            None => name,
        };
        if name == "manifest.json" {
            let mut value: Value = json::from_slice(&data).unwrap();
            value["elements"][0]["id"] = json!(id);
            value["root_element"] = json!(id);
            data = serde_json::to_vec(&value).unwrap();
        }
        zip.start_file(&name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[test]
fn unmatched_root_element_leaves_the_studio_to_the_assembly_selection() {
    for root in [
        json!("missing"),
        json!(""),
        json!({"id": "studio"}),
        json!(7),
    ] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == "manifest.json" {
                value["root_element"] = root.clone();
            }
        });
        let (model, report) = read(&bytes).unwrap();
        assert!(
            !model.ir.geometry.bodies.is_empty(),
            "{root}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn creator_of_the_only_final_body_records_it_beside_a_derived_feature() {
    let (model, report) = read(&fixture("derived")).unwrap();
    let body = &model.ir.geometry.bodies[0].id;
    let names = model.ir.design.names.entries();
    let entry = names
        .iter()
        .find_map(|(entity, entry)| match entity {
            cadmpeg_ir::design::refs::EntityRef::Body(id) if id == body => Some(entry),
            _ => None,
        })
        .unwrap_or_else(|| panic!("final body has no design name: {:?}", report.losses()));
    let name = json::to_value(&entry.name).unwrap();
    assert_eq!(
        name["value"]["feature"],
        crate::reader::id("feature", "Plate")
    );
}

#[test]
fn derived_insert_beside_an_untouched_sheet_body_is_read() {
    for (states, stored) in [(&[2, 3][..], true), (&[3][..], false)] {
        let bytes = changed(&fixture("derived"), |path, value| {
            for state in states {
                if path == format!("partstudios/studio/bodydetails/{state}.json") {
                    value["bodies"].as_array_mut().unwrap().push(json!({
                        "edges": [], "faces": [], "id": "sheet", "type": "SHEET", "vertices": []
                    }));
                }
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert_eq!(
            !report.losses().iter().any(|loss| loss.code.as_deref()
                == Some("onshape/history.not-supported")
                && loss.detail.ends_with("; subject: Derived")),
            stored,
            "{states:?}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn captured_manifest_microversion_declarations_must_match_its_document() {
    for key in ["sourceMicroversion", "microversionId"] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path.starts_with("references/") && path.ends_with("manifest.json") {
                value[key] = json!("other-microversion");
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report.losses().iter().any(|loss| loss.code.as_deref()
                == Some("onshape/history.not-supported")
                && loss.detail.contains(key)),
            "{key}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn derived_bundle_owns_members_of_a_host_studio_whose_id_ends_in_partstudios() {
    let renamed = renamed_host("hostpartstudios");
    // Each studio has its own pin, so a member checked against the wrong pin is omitted.
    let bytes = changed(&renamed, |path, value| {
        if path.starts_with("references/") {
            if path.ends_with("manifest.json") {
                value["document"]["microversion"] = json!("referenced-microversion");
            }
            for key in ["sourceMicroversion", "microversionId"] {
                if value.get(key).is_some() {
                    value[key] = json!("referenced-microversion");
                }
            }
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "stored", "combine"],
        "{:?}",
        report.losses()
    );
    assert!(
        report
            .losses()
            .iter()
            .all(|loss| loss.code.as_deref() != Some("onshape/member.unreadable")),
        "{:?}",
        report.losses()
    );
}

#[test]
fn derived_reference_uses_nested_bundle_with_external_entry_present() {
    let bytes = changed(&fixture("derived"), |name, value| {
        if name == "manifest.json" {
            value["external_format"] = json!(1);
            value["external"] = json!([{"documentId":"111111111111111111111111","elementId":"444444444444444444444444","versionId":"222222222222222222222222","fetched":"external/0"}]);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "stored", "combine"]
    );
    assert!(!has_unsupported(&report));
}
