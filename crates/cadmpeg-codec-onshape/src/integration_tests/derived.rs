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
    let root = model
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(
        root.bodies.len(),
        1,
        "intermediate bodies must not enter the root definition's final geometry"
    );
    assert_eq!(
        model.ir.geometry.bodies.len(),
        2,
        "host and retained referenced Part Studio bodies must both be present"
    );
    assert!(!has_unsupported(&report), "{:?}", report.losses());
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
    let root = model
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    let body = &root.bodies[0];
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

#[test]
fn derived_feature_retains_referenced_part_studio_for_both_spellings() {
    use crate::test_support::review::{cadir_round_trip, decode, design_operation, validate};
    use cadmpeg_core::text::NonBlankString;
    use cadmpeg_ir::design::feature::{FeatureOperation, Link, StoredOrigin};
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picks};
    use cadmpeg_ir::products::Storage;

    let expected_def_id =
        "onshape:model:definition#111111111111111111111111/222222222222222222222222/444444444444444444444444";
    let expected_step_path =
        "references/111111111111111111111111/222222222222222222222222/444444444444444444444444/partstudios/444444444444444444444444/export.step";
    let ref_qualifier =
        "111111111111111111111111/222222222222222222222222/444444444444444444444444@";

    for feature_type in ["importDerived", "derived"] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == HOST {
                value["features"][2]["featureType"] = json!(feature_type);
            }
        });
        let result = decode(&bytes);
        let ir = result.ir();

        // Both the root definition and the retained File definition exist with expected storages.
        let ref_def = ir
            .model
            .product_definitions
            .iter()
            .find(|def| def.id.as_str() == expected_def_id)
            .expect("retained referenced Part Studio definition");
        let Storage::File { document, source } = &ref_def.storage else {
            panic!("expected retained Storage::File, got {:?}", ref_def.storage);
        };
        assert_eq!(
            document.path.as_ref().map(NonBlankString::as_str),
            Some(expected_step_path)
        );
        assert_eq!(
            document.document_id.as_ref().map(NonBlankString::as_str),
            Some("111111111111111111111111")
        );
        assert_eq!(
            document.version.as_ref().map(NonBlankString::as_str),
            Some("222222222222222222222222")
        );
        assert_eq!(
            document.object.as_ref().map(NonBlankString::as_str),
            Some("444444444444444444444444")
        );
        assert!(source.is_some());
        assert_eq!(ref_def.bodies.len(), 1);
        let ref_body_id = &ref_def.bodies[0];
        assert!(
            ref_body_id.as_str().contains(ref_qualifier),
            "unexpected ref body id: {ref_body_id}"
        );
        assert!(
            ir.model
                .assets
                .iter()
                .any(|asset| asset.name.as_ref().map(NonBlankString::as_str)
                    == Some(expected_step_path)),
            "referenced STEP export asset must survive"
        );

        // Referenced design scope, timeline, sketch, extrude, and parameters are retained.
        let ref_scope = ir
            .design
            .scopes
            .iter()
            .find(|scope| scope.definition == ref_def.id)
            .expect("retained referenced design scope");
        assert_eq!(ref_scope.roots.len(), 1);
        let ref_feature_ids: Vec<_> = ir
            .design
            .features
            .iter()
            .filter(|f| f.id.as_str().contains(ref_qualifier))
            .map(|f| f.id.as_str())
            .collect();
        assert_eq!(ref_feature_ids.len(), 2);
        assert!(ir
            .design
            .sketches
            .iter()
            .any(|s| s.id.as_str().contains(ref_qualifier)));
        assert!(ir
            .design
            .parameters
            .iter()
            .any(|p| p.id.as_str().contains(ref_qualifier)));

        // Check Link.document, Link.source, and source_settings["onshape:body_bindings"].
        let derived_feature = ir
            .design
            .features
            .iter()
            .find(|f| f.id.as_str() == crate::reader::id("feature", "Derived"))
            .unwrap();
        let FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(link),
            source_settings,
            ..
        } = &derived_feature.definition.operation
        else {
            panic!("expected Stored::Linked on Derived feature");
        };
        assert!(bodies.is_none());
        let Link {
            source: Some(source_selection),
            document: Some(doc_ref),
            ..
        } = link.as_ref()
        else {
            panic!("expected Link.source and Link.document: {link:?}");
        };
        assert_eq!(doc_ref.definition, ref_def.id);
        let Picks::Named(picks) = &source_selection.picks else {
            panic!("expected named picks in Link.source");
        };
        assert_eq!(picks.as_slice().len(), 1);
        let pick = &picks.as_slice()[0];
        assert_eq!(pick.context, Some(PickContext::Definition(doc_ref.clone())));
        assert_eq!(
            pick.resolved,
            Some(vec![EntityRef::Body(ref_body_id.clone())])
        );
        assert!(
            matches!(
                &pick.target,
                PickTarget::Entity(topo)
                    if format!("{topo:?}").contains(ref_qualifier)
            ),
            "expected rescoped TopoName target, got {:?}",
            pick.target
        );

        let bindings_key = cadmpeg_ir::design::names::CodecName::new(
            &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
            "body_bindings",
        )
        .unwrap();
        let Some(NativeOption::List(bindings)) = source_settings.get(&bindings_key) else {
            panic!("missing onshape:body_bindings in {source_settings:?}");
        };
        assert_eq!(bindings.len(), 1);
        let NativeOption::List(pair) = &bindings[0] else {
            panic!("expected [host_native, selection] pair");
        };
        assert!(matches!(
            &pair[0],
            NativeOption::Text(cadmpeg_ir::design::dimension::Dimension::Literal(host))
                if host.as_str() == "inserted"
        ));
        let NativeOption::Selection(binding_selection) = &pair[1] else {
            panic!("expected Selection in body binding");
        };
        let Picks::Named(binding_picks) = &binding_selection.picks else {
            panic!("expected named pick in body binding");
        };
        assert_eq!(binding_picks.as_slice(), std::slice::from_ref(pick));

        // Verify wire round-trip and CADIR v11 validation pass.
        assert_eq!(design_operation(ir, "Derived")["kind"], "stored");
        let _ = cadir_round_trip(&result);
        validate(result);
    }
}

/// The loss that [`charging_codec`] states for each STEP export.
const STEP_LOSS: &str = "the test decoder left a face out";

/// The codec with a STEP decoder that reports one loss for each export.
fn charging_codec() -> crate::OnshapeCodec {
    use cadmpeg_ir::codec::{Codec, CodecBackend};
    crate::OnshapeCodec::new(|ctx, view| {
        let step = cadmpeg_codec_step::StepCodec::default();
        let token = step.native_token();
        let mut decoded = step.decode_impl(ctx, token, view)?;
        let code = crate::loss::OnshapeLossCode::StepUnreadable;
        decoded.body.losses.push(code.note(STEP_LOSS));
        Ok(decoded)
    })
}

#[test]
fn the_document_states_the_losses_and_the_digest_of_a_captured_step_export() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let step_path = format!("{SOURCE_STUDIO}partstudios/444444444444444444444444/export.step");
    let bytes = fixture("derived");
    let result = charging_codec()
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let mut messages: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.message.as_str())
        .filter(|message| message.ends_with(STEP_LOSS))
        .collect();
    messages.sort_unstable();
    let captured = format!("{step_path}: {STEP_LOSS}");
    assert_eq!(messages, [captured.as_str(), STEP_LOSS]);

    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut step = Vec::new();
    archive
        .by_name(&step_path)
        .unwrap()
        .read_to_end(&mut step)
        .unwrap();
    let digests = &result.source_fidelity().file_digests;
    let stated: Vec<_> = digests
        .iter()
        .map(|(file, digest)| (file.as_str(), digest.clone()))
        .collect();
    let definition = "onshape:model:definition#111111111111111111111111/222222222222222222222222/444444444444444444444444";
    assert_eq!(
        stated,
        [(
            definition,
            cadmpeg_ir::hash::digest::Sha256Digest::digest(&step)
        )]
    );
}

#[test]
fn retained_derived_studios_deduplicate_diamond_and_nested_references() {
    use crate::test_support::review::{decode, validate};
    use cadmpeg_ir::products::Storage;

    let base_bytes = fixture("derived");
    let mut archive = zip::ZipArchive::new(Cursor::new(&base_bytes)).unwrap();
    let mut entries = std::collections::BTreeMap::new();
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        member.read_to_end(&mut data).unwrap();
        entries.insert(member.name().unwrap().into_owned(), data);
    }

    let doc = "111111111111111111111111";
    let ver = "222222222222222222222222";
    let mid_elem = "333333333333333333333333";
    let leaf_elem = "444444444444444444444444";
    let mid_prefix = format!("references/{doc}/{ver}/{mid_elem}/");
    let leaf_prefix = format!("references/{doc}/{ver}/{leaf_elem}/");

    // Copy Host into Mid (`3333...`) and copy Leaf (`4444...`) inside Mid's nested `references/`,
    // editing Mid's manifest/derived feature to use the legacy `"derived"` spelling.
    let mut nested = std::collections::BTreeMap::new();
    for (name, data) in &entries {
        if let Some(rest) = name.strip_prefix("partstudios/studio/") {
            nested.insert(
                format!("{mid_prefix}partstudios/{mid_elem}/{rest}"),
                data.clone(),
            );
        } else if name == "manifest.json" {
            let mut m: Value = json::from_slice(data).unwrap();
            m["elements"] = json!([{"id": mid_elem, "type": "PARTSTUDIO"}]);
            m["root_element"] = json!(mid_elem);
            nested.insert(
                format!("{mid_prefix}manifest.json"),
                json::to_vec(&m).unwrap(),
            );
        } else if let Some(rest) = name.strip_prefix(&leaf_prefix) {
            nested.insert(format!("{mid_prefix}{leaf_prefix}{rest}"), data.clone());
        }
    }
    let mid_features_path = format!("{mid_prefix}partstudios/{mid_elem}/features.json");
    let mut mid_features: Value = json::from_slice(&nested[&mid_features_path]).unwrap();
    mid_features["features"][2]["featureType"] = json!("derived");
    nested.insert(mid_features_path, json::to_vec(&mid_features).unwrap());
    entries.extend(nested);

    // Update Host to derive Mid (`importDerived`) -> Cut -> derive Leaf (`derived`) -> CutLeaf.
    let mut host_features: Value = json::from_slice(&entries[HOST]).unwrap();
    let base_sketch = host_features["features"][0].clone();
    let plate = host_features["features"][1].clone();
    let mut derived_mid = host_features["features"][2].clone();
    derived_mid["featureId"] = json!("DerivedMid");
    derived_mid["name"] = json!("DerivedMid");
    derived_mid["parameters"][1]["elementId"] = json!(mid_elem);
    let mut cut_mid = host_features["features"][3].clone();
    cut_mid["featureId"] = json!("CutMid");
    cut_mid["name"] = json!("CutMid");
    cut_mid["parameters"][2]["queries"][0]["deterministicIds"] = json!(["from_mid"]);
    let mut derived_leaf = host_features["features"][2].clone();
    derived_leaf["featureId"] = json!("DerivedLeaf");
    derived_leaf["name"] = json!("DerivedLeaf");
    derived_leaf["featureType"] = json!("derived");
    let mut cut_leaf = host_features["features"][3].clone();
    cut_leaf["featureId"] = json!("CutLeaf");
    cut_leaf["name"] = json!("CutLeaf");
    cut_leaf["parameters"][2]["queries"][0]["deterministicIds"] = json!(["from_leaf"]);
    host_features["features"] = json!([
        base_sketch,
        plate,
        derived_mid,
        cut_mid,
        derived_leaf,
        cut_leaf,
    ]);
    entries.insert(HOST.to_owned(), json::to_vec(&host_features).unwrap());

    let bd = |bodies: Value| {
        json::to_vec(&json!({
            "bodies": bodies,
            "microversionId": "synthetic-microversion"
        }))
        .unwrap()
    };
    entries.insert(
        "partstudios/studio/bodydetails/0.json".into(),
        bd(json!([])),
    );
    entries.insert(
        "partstudios/studio/bodydetails/1.json".into(),
        bd(json!([])),
    );
    entries.insert(
        "partstudios/studio/bodydetails/2.json".into(),
        bd(json!([{"id":"base","properties":{"name":"Plate"},"type":"SOLID","edges":[],"faces":[],"vertices":[]}])),
    );
    entries.insert(
        "partstudios/studio/bodydetails/3.json".into(),
        bd(json!([
            {"id":"base","properties":{"name":"Plate"},"type":"SOLID","edges":[],"faces":[],"vertices":[]},
            {"id":"from_mid","properties":{"name":"Plate"},"type":"SOLID","edges":[],"faces":[],"vertices":[]}
        ])),
    );
    entries.insert(
        "partstudios/studio/bodydetails/4.json".into(),
        bd(json!([{"id":"base","properties":{"name":"Plate"},"type":"SOLID","edges":[],"faces":[],"vertices":[]}])),
    );
    entries.insert(
        "partstudios/studio/bodydetails/5.json".into(),
        bd(json!([
            {"id":"base","properties":{"name":"Plate"},"type":"SOLID","edges":[],"faces":[],"vertices":[]},
            {"id":"from_leaf","properties":{"name":"Tool"},"type":"SOLID","edges":[],"faces":[],"vertices":[]}
        ])),
    );
    entries.insert(
        "partstudios/studio/bodydetails/6.json".into(),
        bd(json!([{"id":"base","properties":{"name":"Plate"},"type":"SOLID","edges":[],"faces":[],"vertices":[]}])),
    );
    entries.insert(
        "partstudios/studio/bodydetails/index.json".into(),
        json::to_vec(&json!([0, 1, 2, 3, 4, 5, 6])).unwrap(),
    );

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        zip.start_file(&name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&data).unwrap();
    }
    let diamond_bytes = zip.finish().unwrap().into_inner();

    let result = decode(&diamond_bytes);
    let ir = result.ir();

    // Expect exactly 3 definitions: root, Mid, and Leaf (Leaf is deduplicated).
    assert_eq!(ir.model.product_definitions.len(), 3);
    let file_defs: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter(|def| {
            matches!(
                def.storage,
                Storage::File {
                    source: Some(_),
                    ..
                }
            )
        })
        .collect();
    assert_eq!(file_defs.len(), 2, "{:?}", result.report().losses);
    assert_eq!(ir.design.scopes.len(), 3);
    validate(result);
}

#[test]
fn refused_derived_reference_keeps_external_storage_without_retaining_studio() {
    use crate::test_support::review::{decode, validate};
    use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
    use cadmpeg_ir::products::Storage;

    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            value["features"][2]["parameters"][1]["versionId"] = json!("666666666666666666666666");
        }
    });
    let result = decode(&bytes);
    let ir = result.ir();
    assert_eq!(ir.design.scopes.len(), 1);
    let ext = ir
        .model
        .product_definitions
        .iter()
        .find(|def| matches!(def.storage, Storage::External(_)))
        .expect("refused derived feature keeps Storage::External");
    let derived = ir
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == crate::reader::id("feature", "Derived"))
        .unwrap();
    let FeatureOperation::Stored {
        origin: StoredOrigin::Linked(link),
        source_settings,
        ..
    } = &derived.definition.operation
    else {
        panic!("expected Stored::Linked");
    };
    assert!(link.source.is_none());
    assert_eq!(link.document.as_ref().map(|d| &d.definition), Some(&ext.id));
    assert!(source_settings.is_empty());
    validate(result);
}

#[test]
fn namespace_derived_without_a_source_retains_an_imported_rollback() {
    for placement in ["AT_ORIGIN", "AT_MATE_CONNECTOR"] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == HOST {
                let parameter = &mut value["features"][2]["parameters"][1];
                parameter.as_object_mut().unwrap().remove("documentId");
                parameter.as_object_mut().unwrap().remove("versionId");
                parameter.as_object_mut().unwrap().remove("elementId");
                parameter["namespace"] =
                    json!("e444444444444444444444444::m555555555555555555555555");
                value["features"][2]["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({
                        "parameterId": "placement", "value": placement,
                        "btType": "BTMParameterEnum-145"
                    }));
            }
        });
        let (model, report) = read(&bytes).unwrap();
        let operation = crate::test_support::review::design_operation(&model.ir, "Derived");
        assert_eq!(operation["kind"], "stored");
        assert_eq!(operation["value"]["origin"]["kind"], "imported");
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("onshape/history.derived-link-severed")));
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "stored", "combine"]
        );
    }
}

#[test]
fn captured_namespace_checks_element_and_microversion() {
    for matching in [true, false] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == HOST {
                value["features"][2]["parameters"][1]["namespace"] =
                    json!("e444444444444444444444444::m555555555555555555555555");
                if matching {
                    for key in ["documentId", "versionId", "elementId"] {
                        value["features"][2]["parameters"][1]
                            .as_object_mut()
                            .unwrap()
                            .remove(key);
                    }
                }
            }
            if matching && path.starts_with(SOURCE_STUDIO) {
                if value.get("document").is_some() {
                    value["document"]["microversion"] = json!("555555555555555555555555");
                }
                for key in ["microversionId", "sourceMicroversion"] {
                    if value.get(key).is_some() {
                        value[key] = json!("555555555555555555555555");
                    }
                }
            }
        });
        let (model, report) = read(&bytes).unwrap();
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("onshape/history.derived-link-severed")));
        if matching {
            assert_eq!(
                design_kinds(&model),
                ["sketch", "extrude", "stored", "combine"]
            );
            assert!(!has_unsupported(&report), "{:?}", report.losses());
        } else {
            assert!(has_unsupported(&report), "{:?}", report.losses());
        }
    }
}

#[test]
fn a_later_shell_names_the_frozen_derived_face_producer() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            let parameter = &mut value["features"][2]["parameters"][1];
            for key in ["documentId", "versionId", "elementId"] {
                parameter.as_object_mut().unwrap().remove(key);
            }
            parameter["namespace"] = json!("e444444444444444444444444::m555555555555555555555555");
            value["features"][3]["featureType"] = json!("shell");
            value["features"][3]["parameters"] = json!([
                {"parameterId":"entities","queries":[{"deterministicIds":["opening"]}]},
                {"parameterId":"thickness","expression":"0.5 mm"},
                {"parameterId":"oppositeDirection","value":false}
            ]);
        }
        if path == "partstudios/studio/bodydetails/3.json" {
            value["bodies"][1]["faces"] = json!([{
                "id":"opening", "type":"PLANE",
                "surface":{"type":"PLANE", "origin":{"x":0.0,"y":0.0,"z":0.002},
                    "normal":{"x":0.0,"y":0.0,"z":1.0}}
            }]);
        }
    });
    let (model, _) = read(&bytes).unwrap();
    let operation = crate::test_support::review::design_operation(&model.ir, "Cut");
    assert_eq!(operation["kind"], "shell");
    let pick = &operation["value"]["removed"]["picks"]["value"][0];
    assert_eq!(pick["native"]["value"]["value"], "opening");
    assert_eq!(
        pick["target"]["value"]["within"]["value"],
        crate::reader::id("feature", "Derived")
    );
}

#[test]
fn incomplete_namespace_does_not_enable_a_frozen_import() {
    for namespace in [
        "",
        "e444444444444444444444444",
        "e444444444444444444444444::mshort",
    ] {
        let bytes = changed(&fixture("derived"), |path, value| {
            if path == HOST {
                let parameter = &mut value["features"][2]["parameters"][1];
                for key in ["documentId", "versionId", "elementId"] {
                    parameter.as_object_mut().unwrap().remove(key);
                }
                parameter["namespace"] = json!(namespace);
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(!report
            .losses()
            .iter()
            .any(|loss| loss.code.as_deref() == Some("onshape/history.derived-link-severed")));
        assert!(has_unsupported(&report));
    }
}

#[test]
fn a_missing_source_whose_insert_changes_a_body_names_both_facts() {
    let bytes = changed(&fixture("derived"), |path, value| {
        if path == HOST {
            let parameter = &mut value["features"][2]["parameters"][1];
            for key in ["documentId", "versionId", "elementId"] {
                parameter.as_object_mut().unwrap().remove(key);
            }
            parameter["namespace"] = json!("e444444444444444444444444::m555555555555555555555555");
        }
        if path == "partstudios/studio/bodydetails/3.json" {
            let bodies = value["bodies"].as_array_mut().unwrap();
            bodies.remove(0);
        }
    });
    let (_, report) = read(&bytes).unwrap();
    assert!(
        report.losses().iter().any(|loss| loss
            .detail
            .contains("the referenced Part Studio is missing")
            && loss.detail.contains("its inserted bodies are not retained")),
        "{:?}",
        report.losses()
    );
}
