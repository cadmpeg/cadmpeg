// SPDX-License-Identifier: Apache-2.0
//! Synthetic REST bundles only; fixture provenance and generator live in fixtures/.
#![allow(clippy::indexing_slicing)]

use cadmpeg_core::serde_erase::json;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use super::up_to_next::up_to_next;
use crate::reader::Model;
use crate::test_support::review;
use crate::test_support::*;
use cadmpeg_core::json;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, EntityForm, PlanarCurve, RadialMeasure, SketchRelation,
};
use serde_json::Value;

pub(super) fn read(bytes: &[u8]) -> Result<(Model, Report), cadmpeg_core::CodecError> {
    let mut report = Report::default();
    let model = read_bytes(Path::new("test.onshape-bundle"), bytes, &mut report)?;
    Ok((model, report))
}

pub(super) fn changed(bytes: &[u8], mut edit: impl FnMut(&str, &mut Value)) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).unwrap();
        let mut data = Vec::new();
        member.read_to_end(&mut data).unwrap();
        if member.name().unwrap().ends_with(".json") {
            let mut value = json::from_slice(&data).unwrap();
            edit(&member.name().unwrap(), &mut value);
            data = json::to_vec(&value).unwrap();
        }
        zip.start_file(
            member.name().unwrap().as_ref(),
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zip.write_all(&data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// The design operation kind of each member of the root timeline, in order.
pub(super) fn design_kinds(model: &Model) -> Vec<String> {
    use cadmpeg_ir::schema::ArenaRecord;
    let root = model
        .ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("one root definition");
    let root_scope = model
        .ir
        .design
        .scopes
        .iter()
        .find(|scope| scope.definition == root.id)
        .expect("one root scope");
    let [root_container_id] = root_scope.roots.as_slice() else {
        panic!("one root timeline");
    };
    let Some(cadmpeg_ir::design::container::Container::Ordered { members, .. }) = model
        .ir
        .design
        .containers
        .iter()
        .find(|container| container.record_identity() == root_container_id.as_str())
    else {
        panic!("one root timeline");
    };
    members
        .iter()
        .map(|member| {
            let cadmpeg_ir::design::refs::Member::Feature(id) = member else {
                panic!("a feature member");
            };
            let feature = model
                .ir
                .design
                .features
                .iter()
                .find(|f| &f.id == id)
                .unwrap();
            let operation = json::to_value(&feature.definition.operation).unwrap();
            match operation["kind"].as_str().unwrap() {
                "unresolved" => format!(
                    "unresolved:{}",
                    operation["value"]["family"].as_str().unwrap()
                ),
                kind => kind.to_owned(),
            }
        })
        .collect()
}

#[test]
fn synthetic_bundles_retain_the_expected_cadir_rows_and_final_step() {
    for (name, designed) in [
        ("plate-fillet", vec!["sketch", "extrude", "fillet"]),
        ("revolve", vec!["sketch", "revolve"]),
        ("hole", vec!["sketch", "extrude", "sketch", "hole"]),
        ("unsupported", vec!["sketch", "extrude", "native"]),
    ] {
        let (model, report) = read(&fixture(name)).unwrap();
        assert_eq!(
            design_kinds(&model),
            designed,
            "{name}: {:?}",
            report.losses()
        );
        assert_eq!(model.ir.geometry.bodies.len(), 1);
        let written = json::to_value(&model.ir).unwrap();
        let wire = &written;
        let roundtrip: cadmpeg_ir::CadIr = json::from_value(written.clone()).unwrap();
        assert_eq!(json::to_value(&roundtrip).unwrap(), written);
        assert!(wire["model"].get("bodies").is_none());
        assert!(!wire["geometry"]["edges"].as_array().unwrap().is_empty());
        for edge in wire["geometry"]["edges"].as_array().unwrap() {
            assert!(edge.get("start").is_none());
            assert!(edge["ends"].is_object());
        }
        for arena in ["curves", "surfaces"] {
            for carrier in wire["geometry"][arena].as_array().unwrap() {
                assert_eq!(carrier["geometry"]["kind"], "solved");
                assert!(carrier["geometry"]["value"]["kind"].is_string());
            }
        }
        assert_eq!(
            wire["design"]["scopes"][0]["current"][0]["bodies"],
            json!([model.ir.geometry.bodies[0].id])
        );
        assert!(model
            .source_step
            .as_ref()
            .unwrap()
            .starts_with("ISO-10303-21;"));
        let unresolved = designed
            .iter()
            .filter(|kind| kind.starts_with("unresolved:"))
            .count();
        let (design, losses): (Vec<_>, Vec<_>) = report
            .losses()
            .iter()
            .filter(|loss| {
                loss.code.as_deref().is_some_and(|s| {
                    s.starts_with("onshape/") && !s.starts_with("onshape/history.evaluation-")
                })
            })
            .partition(|loss| {
                loss.code.as_deref() == Some("onshape/history.design-operation-unresolved")
            });
        assert_eq!(design.len(), unresolved, "{name}: {design:?}");
        if name == "unsupported" {
            assert_eq!(losses.len(), 1);
            assert_eq!(
                losses[0].code.as_deref(),
                Some("onshape/history.not-supported")
            );
            assert!(losses[0].detail.contains("custom FeatureScript"));
        } else {
            assert!(losses.is_empty(), "{name}: {losses:?}");
        }
    }
}

#[test]
fn built_in_plane_queries_preserve_quoted_identity() {
    for plane in ["Top", "T op"] {
        let bytes = changed(&fixture("revolve"), |path, value| {
            if path.ends_with("features.json") {
                let query = &mut value["features"][0]["parameters"][0]["queries"][0];
                *query = json!({
                    "btType": "BTMIndividualQuery-138",
                    "queryString": format!("qCreatedBy ( makeId ( \"{plane}\" ), EntityType.FACE ) ;")
                });
            }
        });
        let (model, report) = read(&bytes).unwrap();
        if plane == "Top" {
            assert_eq!(
                design_kinds(&model),
                ["sketch", "revolve"],
                "{:?}",
                report.losses()
            );
        } else {
            assert!(report
                .losses()
                .iter()
                .any(|loss| loss.detail.contains("sketch plane query")));
        }
    }
}

#[test]
fn exact_input_edges_are_converted_from_metres_at_the_feature_rollback() {
    let (model, _) = read(&fixture("plate-fillet")).unwrap();
    let operation = review::design_operation(&model.ir, "Corner round");
    let pick = &operation["value"]["sets"][0]["edges"]["picks"]["value"][0];
    assert_eq!(pick["native"]["value"]["value"], "upright");
    assert_eq!(pick["witness"]["point"], json!({"x":0.0,"y":0.0,"z":1.0}));
    assert_eq!(pick["witness"]["endpoints"][1]["z"], 2.0);
    assert_eq!(model.ir.design.sketch_constraints.len(), 2);
}

#[test]
fn rollback_edge_sampling_retains_ids_and_reports_each_failure() {
    for failure in ["BSPLINE", "midPoint", "direction"] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("bodydetails/2.json") {
                let line = value["bodies"][0]["edges"][0].clone();
                let mut circle = line.clone();
                circle["id"] = json!("circle-edge");
                circle["curve"] = json!({"type":"CIRCLE",
                    "origin":{"x":0.001,"y":0.0,"z":0.001},
                    "normal":{"x":0.0,"y":0.0,"z":1.0}});
                let mut unsampled = line.clone();
                unsampled["id"] = json!("unsampled-edge");
                match failure {
                    "BSPLINE" => unsampled["curve"]["type"] = json!("BSPLINE"),
                    "midPoint" => {
                        unsampled["geometry"]
                            .as_object_mut()
                            .unwrap()
                            .remove("midPoint");
                    }
                    _ => {
                        unsampled["curve"]
                            .as_object_mut()
                            .unwrap()
                            .remove("direction");
                    }
                }
                value["bodies"][0]["edges"] = json!([line, circle, unsampled]);
            }
        });
        let (model, report) = read(&bytes).unwrap();
        let operation = review::design_operation(&model.ir, "Corner round");
        let pick = &operation["value"]["sets"][0]["edges"]["picks"]["value"][0];
        assert_eq!(pick["native"]["value"]["value"], "upright");
        assert_eq!(pick["witness"]["point"]["z"], 1.0);
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "fillet"],
            "{failure}"
        );
        let losses: Vec<_> = report
            .losses()
            .iter()
            .filter(|loss| {
                loss.code.as_deref().is_some_and(|code| {
                    code.starts_with("onshape/")
                        && code != "onshape/history.design-operation-unresolved"
                        && !code.starts_with("onshape/history.evaluation-")
                })
            })
            .collect();
        assert_eq!(losses.len(), 1, "{failure}: {losses:?}");
        assert_eq!(
            losses[0].code.as_deref(),
            Some("onshape/topology.edge-geometry-unsampled")
        );
        assert!(losses[0].detail.contains("unsampled-edge"));
        let reason = match failure {
            "BSPLINE" => "BSPLINE input edges have no tangent rule",
            "midPoint" => "edge midpoint is missing",
            _ => "line direction is missing",
        };
        assert!(losses[0].detail.contains(reason));
        assert_eq!(design_kinds(&model), ["sketch", "extrude", "fillet"]);
    }
}

#[test]
fn unresolved_edges_never_fall_back_to_final_topology_or_another_rollback() {
    for failure in ["id", "index", "microversion", "curve", "duplicate"] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("bodydetails/2.json") {
                match failure {
                    "id" => value["bodies"][0]["edges"][0]["id"] = json!("other"),
                    "microversion" => value["microversionId"]["theId"] = json!("other"),
                    "curve" => value["bodies"][0]["edges"][0]["curve"]["type"] = json!("BCURVE"),
                    "duplicate" => {
                        let row = value["bodies"][0]["edges"][0].clone();
                        value["bodies"][0]["edges"]
                            .as_array_mut()
                            .unwrap()
                            .push(row);
                    }
                    _ => {}
                }
            }
            if path.ends_with("bodydetails/index.json") && failure == "index" {
                *value = json!([1]);
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report
                .losses()
                .iter()
                .any(|loss| loss.code.as_deref() == Some("onshape/history.not-supported")),
            "{failure}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn wrong_magic_schema_and_manifest_identity_are_refused() {
    assert!(read(b"not a zip").is_err());
    for failure in ["schema", "path"] {
        let bytes = changed(&fixture("revolve"), |path, value| {
            if path == "manifest.json" {
                match failure {
                    "schema" => value["schema"] = json!("dutchman.onshape-bundle/2"),
                    "path" => value["elements"][0]["id"] = json!("../studio"),
                    _ => {}
                }
            }
        });
        assert!(read(&bytes).is_err(), "{failure}");
    }
}

#[test]
fn consistency_flag_keeps_mixed_snapshots_and_legacy_v1() {
    // The checked-in v1 fixtures predate the optional consistency/provenance fields.
    let legacy = fixture("revolve");
    let (original, _) = read(&legacy).unwrap();
    let consistent = changed(&legacy, |path, value| {
        if path == "manifest.json" {
            value["consistent"] = json!(true);
        }
    });
    let (current, _) = read(&consistent).unwrap();
    assert_eq!(current.ir, original.ir);
    assert_eq!(current.source_step, original.source_step);

    let inconsistent = changed(&legacy, |path, value| {
        if path == "manifest.json" {
            value["consistent"] = json!(false);
        }
    });
    let (inconsistent, _) = read(&inconsistent).unwrap();
    assert_eq!(inconsistent.ir, original.ir);
    for flag in [Value::Null, json!("false"), json!(0)] {
        let malformed = changed(&legacy, |path, value| {
            if path == "manifest.json" {
                value["consistent"] = flag.clone();
            }
        });
        assert!(read(&malformed)
            .unwrap_err()
            .to_string()
            .contains("consistency flag must be true or false"));
    }
}

#[test]
fn unsupported_sketch_constraints_keep_exact_curves_with_a_named_loss() {
    let bytes = changed(&fixture("revolve"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][0]["constraints"][0]["constraintType"] = json!("FREEZE");
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(design_kinds(&model), ["sketch", "revolve"]);
    // Five source curves plus two point entities for the length constraint.
    assert_eq!(model.ir.design.sketch_entities.len(), 7);
    assert_eq!(model.ir.design.sketch_constraints.len(), 2);
    assert!(report.losses().iter().any(|loss| loss.code.as_deref()
        == Some("onshape/sketch.constraint-not-supported")
        && loss.detail.contains("FREEZE")));
}

#[test]
fn extrude_operations_through_all_and_equal_chamfers_map() {
    for operation in ["NEW", "ADD", "REMOVE", "INTERSECT"] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("features.json") {
                value["features"][1]["parameters"][1]["value"] = json!(operation);
                value["features"][1]["parameters"][3]["value"] = json!("THROUGH_ALL");
                value["features"][2]["featureType"] = json!("chamfer");
                value["features"][2]["parameters"][1]["parameterId"] = json!("width");
                value["features"][2]["parameters"].as_array_mut().unwrap().push(json!({"btType": "BTMParameterEnum-145", "parameterId": "chamferType", "value": "EQUAL_OFFSETS"}));
            }
        });
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "chamfer"],
            "{:?}",
            report.losses()
        );
        let extrude = review::design_operation(&model.ir, "Plate");
        assert_eq!(extrude["value"]["span"]["end"]["kind"], "through_all");
        let chamfer = review::design_operation(&model.ir, "Corner round");
        assert_eq!(chamfer["value"]["sets"][0]["size"]["kind"], "distance");
    }
}

#[test]
fn up_to_face_uses_analytic_boundaries_of_that_feature_input() {
    let bytes = changed(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][2] = json!({"btType": "BTMFeature-134", "featureType": "extrude", "featureId": "toFace", "name": "To face", "parameters": [
                {"parameterId": "bodyType", "value": "SOLID"}, {"parameterId": "operationType", "value": "NEW"},
                {"parameterId": "entities", "queries": [{"btType": "BTMIndividualSketchRegionQuery-140", "featureId": "Base sketch"}]},
                {"parameterId": "endBound", "value": "UP_TO_SURFACE"},
                {"parameterId": "endBoundEntityFace", "queries": [{"btType": "BTMIndividualQuery-138", "deterministicIds": ["top"]}]}
            ]});
        }
        if path.ends_with("bodydetails/2.json") {
            let points = [
                [0.0, 0.0, 0.002],
                [0.02, 0.0, 0.002],
                [0.02, 0.01, 0.002],
                [0.0, 0.01, 0.002],
            ];
            let point = |p: [f64; 3]| json!({"x": p[0], "y": p[1], "z": p[2]});
            let edges: Vec<_> = (0..4).map(|i| {
                let a = points[i];
                let b = points[(i+1)%4];
                let delta = std::array::from_fn::<_,3,_>(|j| b[j]-a[j]);
                let length = delta.iter().map(|v| v*v).sum::<f64>().sqrt();
                json!({"id": format!("edge{i}"), "curve": {"type": "LINE", "origin": point(a), "direction": point(delta.map(|v| v/length))},
                    "geometry": {"startPoint": point(a), "endPoint": point(b), "midPoint": point(std::array::from_fn(|j| f64::midpoint(a[j], b[j])))}})
            }).collect();
            value["bodies"][0]["edges"] = json!(edges);
            value["bodies"][0]["faces"] = json!([{"id": "top", "surface": {"type": "PLANE", "origin": point(points[0]), "normal": point([0.0,0.0,1.0])},
                "loops": [{"isOuter": true, "coedges": (0..4).map(|i| json!({"edgeId": format!("edge{i}"), "orientation": true})).collect::<Vec<_>>()}]}]);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "extrude"],
        "{:?}",
        report.losses()
    );
    let design = review::design_operation(&model.ir, "toFace");
    assert_eq!(
        design["value"]["span"]["end"],
        json!({"kind":"to_geometry","value":{"extend":{"kind":"literal","value":true},"target":{"at":{"kind":"input"},"picks":{"kind":"named","value":[
            {"target":{"kind":"native","value":{"within":{"kind":"feature","value":"onshape:model:feature#Plate"}}},"native":{"codec":"onshape","value":{"kind":"text","value":"top"}},"witness":{"curves":[],"point":{"x":0.0,"y":0.0,"z":2.0},"direction":{"x":0.0,"y":0.0,"z":1.0}}}]}}}})
    );

    let curved = changed(&bytes, |path, value| {
        if path.ends_with("bodydetails/2.json") {
            value["bodies"][0]["faces"][0]["surface"]["type"] = json!("CYLINDER");
        }
    });
    let (_, report) = read(&curved).unwrap();
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.detail.contains("non-planar terminating")));
}

#[test]
fn symmetric_non_blind_extrudes_keep_a_specific_loss() {
    for bound in ["UP_TO_NEXT", "UP_TO_SURFACE", "THROUGH_ALL"] {
        let bytes = changed(&up_to_next("REMOVE", None), |path, value| {
            if path.ends_with("features.json") {
                let parameters = value["features"][2]["parameters"].as_array_mut().unwrap();
                parameters
                    .iter_mut()
                    .find(|p| p["parameterId"] == "endBound")
                    .unwrap()["value"] = json!(bound);
                parameters.push(json!({"parameterId": "symmetric", "value": true}));
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report.losses().iter().any(|loss| loss
                .detail
                .contains("symmetric extrudes with this bound are not supported yet")),
            "{:?}",
            report.losses()
        );
    }
}

#[test]
fn circles_arcs_and_simple_splines_remain_exact_sketch_entities() {
    let bytes = changed(&fixture("revolve"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][0]["constraints"] = json!([]);
            value["features"][0]["entities"] = json!([
                {"btType": "BTMSketchCurve-4", "entityId": "circle", "geometry": {"btType": "BTCurveGeometryCircle-115", "xCenter": 0.0, "yCenter": 0.0, "radius": 0.005}},
                {"btType": "BTMSketchCurveSegment-155", "entityId": "arc", "startParam": 0.0, "endParam": std::f64::consts::FRAC_PI_2,
                 "geometry": {"btType": "BTCurveGeometryCircle-115", "xCenter": 0.01, "yCenter": 0.0, "radius": 0.002, "xDir": 1.0, "yDir": 0.0}},
                {"btType": "BTMSketchCurve-4", "entityId": "spline", "isConstruction": true,
                 "geometry": {"btType": "BTCurveGeometrySpline-118", "degree": 3, "dimension": 2, "controlPointCount": 4,
                 "controlPoints": [0.0,0.0, 0.001,0.002, 0.003,0.002, 0.004,0.0], "knots": [0.0,0.0,0.0,0.0,1.0,1.0,1.0,1.0]}}
            ]);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert!(report.losses().iter().any(|loss| loss.code.as_deref()
        == Some("onshape/history.not-supported")
        && loss
            .detail
            .contains("selected sketch entity has no solved geometry")));

    let entities = &model.ir.design.sketch_entities;
    assert!(entities.iter().any(|entity| matches!(
        &entity.definition,
        EntityDefinition::Free(PlanarCurve::Arc { .. })
    )));
    assert!(entities.iter().any(|entity| matches!(&entity.definition, EntityDefinition::Free(PlanarCurve::Circle { radius, .. }) if radius.get() == 5.0)));
    let spline = entities
        .iter()
        .find_map(|entity| match &entity.definition {
            EntityDefinition::Free(PlanarCurve::Nurbs(spline)) => Some(spline),
            _ => None,
        })
        .expect("spline");
    assert_eq!(
        json::to_value(spline.control_points()[1]).unwrap(),
        json!({"u":1.0,"v":2.0})
    );
}

#[test]
fn archive_allocation_and_expansion_are_bounded_before_decode() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "manifest.json",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(&vec![b' '; (32 << 20) + 1]).unwrap();
    let bytes = zip.finish().unwrap().into_inner();
    assert!(read(&bytes)
        .unwrap_err()
        .to_string()
        .contains("expanded data"));

    let mut bytes = fixture("revolve");
    let end = bytes.windows(4).rposition(|w| w == b"PK\x05\x06").unwrap();
    bytes[end + 8..end + 12].copy_from_slice(&[0xff; 4]);
    assert!(read(&bytes)
        .unwrap_err()
        .to_string()
        .contains("ZIP directory"));

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("../manifest.json", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"{}").unwrap();
    assert!(read(&zip.finish().unwrap().into_inner()).is_err());
}

#[test]
fn rest_zero_defaults_and_empty_constraints_can_be_omitted() {
    let bytes = changed(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][0]
                .as_object_mut()
                .unwrap()
                .remove("constraints");
            for entity in value["features"][0]["entities"].as_array_mut().unwrap() {
                if let Some(geometry) = entity.get_mut("geometry").and_then(Value::as_object_mut) {
                    geometry.retain(|_, value| value.as_f64() != Some(0.0));
                }
                entity.as_object_mut().unwrap().remove("startParam");
            }
        }
        if path.ends_with("bodydetails/2.json") {
            let edge = &mut value["bodies"][0]["edges"][0];
            for key in ["origin", "direction"] {
                edge["curve"][key]
                    .as_object_mut()
                    .unwrap()
                    .retain(|_, v| v.as_f64() != Some(0.0));
            }
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "fillet"],
        "{:?}",
        report.losses()
    );
    assert!(model.ir.design.sketch_constraints.is_empty());
}

#[test]
fn unsupported_variants_and_unresolved_quantities_get_named_losses() {
    for (field, expected) in [
        ("radius", "radius"),
        (
            "tangentPropagation",
            "tangent propagation needs complete input vertices and endpoint tangents",
        ),
        ("isVariable", "isVariable"),
        ("deterministicIds", "deterministic"),
        ("crossSection", "circular constant-radius"),
    ] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("features.json") {
                let parameters = value["features"][2]["parameters"].as_array_mut().unwrap();
                match field {
                    "radius" => {
                        parameters[1] = json!({"parameterId": "radius", "expression": "#unknown"});
                    }
                    "deterministicIds" => {
                        parameters[0]["queries"][0]["deterministicIds"] = json!([]);
                    }
                    "crossSection" => parameters[2]["value"] = json!("CONIC"),
                    _ => parameters.push(json!({"parameterId": field, "value": true})),
                }
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report.losses().iter().any(|loss| loss.code.as_deref()
                == Some("onshape/history.not-supported")
                && loss.detail.contains(expected)),
            "{field}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn boolean_scopes_must_resolve_to_the_sole_rollback_body() {
    for operation in ["ADD", "REMOVE", "INTERSECT"] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("features.json") {
                value["features"][2] = json!({"btType": "BTMFeature-134", "featureType": "extrude", "featureId": "scoped", "name": "Scoped extrude", "parameters": [
                    {"parameterId": "bodyType", "value": "SOLID"}, {"parameterId": "operationType", "value": operation},
                    {"parameterId": "entities", "queries": [{"btType": "BTMIndividualSketchRegionQuery-140", "featureId": "Base sketch"}]},
                    {"parameterId": "endBound", "value": "THROUGH_ALL"},
                    {"parameterId": "booleanScope", "queries": [{"btType": "BTMIndividualQuery-138", "deterministicIds": ["body"]}]}
                ]});
            }
        });
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "extrude"],
            "{:?}",
            report.losses()
        );
        let operation = review::design_operation(&model.ir, "scoped");
        assert_eq!(operation["value"]["output"]["boolean"]["kind"], "apply");
        let bad_scope = changed(&bytes, |path, value| {
            if path.ends_with("features.json") {
                value["features"][2]["parameters"][4]["queries"][0]["deterministicIds"] =
                    json!(["other"]);
            }
        });
        let (_, report) = read(&bad_scope).unwrap();
        assert!(report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("Boolean scope does not select")));
    }
}

/// A plate-fillet bundle whose feature 2 is an extrude with a nonempty scope,
/// and whose rollback state holds a second body.
fn two_body_scope(operation: &str, scope: &[&str]) -> Vec<u8> {
    changed(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][2] = json!({"btType": "BTMFeature-134", "featureType": "extrude", "featureId": "scoped", "name": "Scoped extrude", "parameters": [
                {"parameterId": "bodyType", "value": "SOLID"}, {"parameterId": "operationType", "value": operation},
                {"parameterId": "entities", "queries": [{"btType": "BTMIndividualSketchRegionQuery-140", "featureId": "Base sketch"}]},
                {"parameterId": "endBound", "value": "THROUGH_ALL"},
                {"parameterId": "defaultScope", "value": false},
                {"parameterId": "booleanScope", "queries": [{"btType": "BTMIndividualQuery-138", "deterministicIds": scope}]}
            ]});
        }
        if path.ends_with("bodydetails/2.json") {
            let mut second = value["bodies"][0].clone();
            second["id"] = json!("second");
            second["edges"][0]["id"] = json!("second-upright");
            value["bodies"].as_array_mut().unwrap().push(second);
        }
    })
}

#[test]
fn boolean_scopes_keep_every_selected_body_when_the_rollback_state_has_several() {
    for (operation, scope) in [
        ("REMOVE", ["body", "second"]),
        ("ADD", ["second", "body"]),
        ("REMOVE", ["second", "second-absent"]),
    ] {
        let proved = scope.iter().all(|id| ["body", "second"].contains(id));
        let bytes = two_body_scope(operation, &scope);
        let (model, report) = read(&bytes).unwrap();
        let refused = report
            .losses()
            .iter()
            .any(|loss| loss.detail.contains("Boolean scope does not select"));
        assert_eq!(
            refused,
            !proved,
            "{operation} {scope:?}: {:?}",
            report.losses()
        );
        if !proved {
            continue;
        }
        let feature = review::design_operation(&model.ir, "scoped");
        let boolean = &feature["value"]["output"]["boolean"];
        assert_eq!(boolean["kind"], "apply");
        let picks = boolean["targets"]["picks"]["value"].as_array().unwrap();
        assert_eq!(picks.len(), 2, "{boolean}");
    }
}

#[test]
fn a_boolean_scope_that_repeats_or_misses_a_body_stays_refused() {
    for scope in [vec!["body", "body"], vec!["body", "elsewhere"]] {
        let bytes = two_body_scope("REMOVE", &scope);
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report.losses().iter().any(|loss| {
                loss.code.as_deref() == Some("onshape/history.not-supported")
                    && (loss.detail.contains("Boolean scope"))
            }),
            "{scope:?}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn diameter_dimensions_use_the_length_parameter() {
    let bytes = changed(&fixture("hole"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][2]["entities"] = json!([{"btType":"BTMSketchCurve-4","entityId":"circle",
                "geometry":{"btType":"BTCurveGeometryCircle-115","radius":0.003}}]);
            value["features"][2]["constraints"] = json!([{"constraintType":"DIAMETER","entityId":"diameter-dimension",
                "parameters":[{"parameterId":"localFirst","value":"circle"},{"parameterId":"length","expression":"6 mm"}]}]);
        }
    });
    let (model, report) = read(&bytes).unwrap();

    assert!(
        model
            .ir
            .design
            .sketch_constraints
            .iter()
            .any(|constraint| matches!(
                constraint.relation,
                SketchRelation::Radial {
                    measure: RadialMeasure::Diameter,
                    ..
                }
            )),
        "{:?}",
        report.losses()
    );
    let wire = json::to_value(&model.ir).unwrap();
    assert!(wire["design"]["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |parameter| parameter["source_settings"]["onshape:source_expression"]["value"]["value"]
                == "6 mm"
        ));
}

#[test]
fn holes_use_locations_and_retain_entry_forms() {
    for (style, form, extra) in [
        ("SIMPLE", "simple", json!([])),
        (
            "C_BORE",
            "counterbore",
            json!([{"parameterId":"cBoreDiameter","expression":"4 mm"},{"parameterId":"cBoreDepth","expression":"1 mm"}]),
        ),
        (
            "C_SINK",
            "countersink",
            json!([{"parameterId":"cSinkDiameter","expression":"4 mm"},{"parameterId":"cSinkAngle","expression":"90 deg"}]),
        ),
    ] {
        let bytes = changed(&fixture("hole"), |path, value| {
            if path.ends_with("features.json") {
                let params = value["features"][3]["parameters"].as_array_mut().unwrap();
                params[0]["parameterId"] = json!("locations");
                params
                    .iter_mut()
                    .find(|p| p["parameterId"] == "style")
                    .unwrap()["value"] = json!(style);
                params.extend(extra.as_array().unwrap().clone());
            }
        });
        let (model, report) = read(&bytes).unwrap();
        let hole = review::design_operation(&model.ir, "Bore");
        assert_eq!(hole["kind"], "hole", "{:?}", report.losses());
        assert_eq!(
            hole["value"]["shape"]["head"]["kind"],
            if form == "simple" { "plain" } else { form }
        );
    }
}

#[test]
fn counterbored_countersunk_and_tapped_holes_keep_their_forms_threads_and_drill_points() {
    let (model, report) = read(&fixture("hole-forms")).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude", "sketch", "hole", "hole", "hole"],
        "{:?}",
        report.losses()
    );
    let counterbore = review::design_operation(&model.ir, "Counterbore");
    assert_eq!(counterbore["value"]["positions"]["kind"], "points");
    assert_eq!(counterbore["value"]["shape"]["head"]["kind"], "counterbore");
    assert_eq!(
        counterbore["value"]["shape"]["head"]["value"]["diameter"]["value"],
        6.0
    );
    assert_eq!(
        counterbore["value"]["shape"]["head"]["value"]["depth"]["value"],
        2.0
    );
    assert_eq!(counterbore["value"]["extent"]["kind"], "through_all");
    let countersink = review::design_operation(&model.ir, "Countersink");
    assert_eq!(countersink["value"]["shape"]["head"]["kind"], "countersink");
    let tapped = review::design_operation(&model.ir, "Tapped");
    assert_eq!(tapped["value"]["shape"]["diameter"]["value"], 3.3);
    assert_eq!(tapped["value"]["extent"]["value"]["value"], 6.0);
    assert_eq!(tapped["value"]["shape"]["bottom"]["kind"], "drill_point");
    assert_eq!(
        tapped["value"]["shape"]["bottom"]["value"]["depth_to"],
        "shoulder"
    );
    let thread = &tapped["value"]["thread"];
    assert_eq!(thread["standard"]["standard"], "ISO");
    assert_eq!(thread["standard"]["size"]["value"], "M4");
    assert_eq!(thread["major_diameter"]["value"], 4.0);
    assert!((thread["pitch"]["value"].as_f64().unwrap() - 0.7).abs() < 1e-12);
    assert_eq!(thread["length"]["value"]["value"], 5.0);
}

#[test]
fn hole_standards_and_drill_points_outside_the_mapping_name_their_loss() {
    for (edit, reason) in [
        (
            json!({"parameterId": "standardTappedOrClearance", "value": {"standard": "ISO", "size": "M4", "type": "Pipe"}}),
            "hole standard type is not supported yet",
        ),
        (
            json!({"parameterId": "tipAngle", "expression": "200 deg"}),
            "drill point angle is not supported yet",
        ),
    ] {
        let bytes = changed(&fixture("hole-forms"), |path, value| {
            if path.ends_with("features.json") {
                let params = value["features"][5]["parameters"].as_array_mut().unwrap();
                params.retain(|p| p["parameterId"] != edit["parameterId"]);
                params.push(edit.clone());
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report.losses().iter().any(|l| l.detail.contains(reason)),
            "{reason}: {:?}",
            report.losses()
        );
    }
    // A flat-bottomed blind hole states a 180 degree tip.
    let bytes = changed(&fixture("hole-forms"), |path, value| {
        if path.ends_with("features.json") {
            let parameters = value["features"][5]["parameters"].as_array_mut().unwrap();
            parameters.retain(|p| p["parameterId"] != "tipAngle");
            parameters.push(json!({"parameterId": "tipAngle", "expression": "180 deg"}));
        }
    });
    let (model, report) = read(&bytes).unwrap();
    let hole = review::design_operation(&model.ir, "Tapped");
    assert_eq!(hole["kind"], "hole", "{:?}", report.losses());
    assert_eq!(hole["value"]["shape"]["bottom"]["kind"], "flat");
}

/// Replace the parameters of feature `index` in the `hole-forms` fixture.
fn hole_with(index: usize, drop: &[&str], add: &[Value]) -> Vec<u8> {
    changed(&fixture("hole-forms"), |path, value| {
        if path.ends_with("features.json") {
            let params = value["features"][index]["parameters"]
                .as_array_mut()
                .unwrap();
            params.retain(|p| !drop.iter().any(|d| p["parameterId"] == *d));
            params.extend(add.iter().cloned());
        }
    })
}

fn standard_row(id: &str, size: &str, kind: &str) -> Value {
    json!({"parameterId": id, "value": {"standard": "ISO", "size": size, "type": kind,
        "pitch": "0.7 mm", "engagement": "75%", "hand": "right", "modeled": false, "cosmetic": true}})
}

fn hole_kinds(model: &Model) -> usize {
    design_kinds(model)
        .iter()
        .filter(|k| k.as_str() == "hole")
        .count()
}

#[test]
fn a_tapped_hole_from_a_second_standard_row_decodes_from_the_stated_values() {
    let bytes = hole_with(
        5,
        &["standardTappedOrClearance"],
        &[standard_row("standardBlindInLast", "M4", "Tapped")],
    );
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(hole_kinds(&model), 3, "{:?}", report.losses());
    let tapped = review::design_operation(&model.ir, "Tapped");
    assert_eq!(tapped["value"]["shape"]["diameter"]["value"], 3.3);
    assert_eq!(tapped["value"]["thread"]["standard"]["standard"], "ISO");
    assert_eq!(tapped["value"]["thread"]["standard"]["size"]["value"], "M4");
    assert!(report.losses().is_empty(), "{:?}", report.losses());
}

#[test]
fn a_second_standard_row_that_differs_from_the_one_in_use_names_a_loss() {
    let bytes = hole_with(
        5,
        &[],
        &[standard_row("standardBlindInLast", "M5", "Tapped")],
    );
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(hole_kinds(&model), 3);
    let tapped = review::design_operation(&model.ir, "Tapped");
    assert_eq!(tapped["value"]["thread"]["standard"]["size"]["value"], "M4");
    assert!(
        report.losses().iter().any(|l| l
            .detail
            .contains("standardBlindInLast names another table entry")),
        "{:?}",
        report.losses()
    );
}

#[test]
fn a_clearance_hole_from_a_standard_decodes_without_a_thread() {
    let bytes = hole_with(
        5,
        &["standardTappedOrClearance"],
        &[
            standard_row("standardTappedOrClearance", "M4", "Clearance"),
            standard_row("standardBlindInLast", "M4", "Clearance"),
        ],
    );
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(hole_kinds(&model), 3, "{:?}", report.losses());
    let hole = review::design_operation(&model.ir, "Tapped");
    assert_eq!(hole["value"]["shape"]["diameter"]["value"], 3.3);
    assert!(hole["value"]["thread"].is_null());
}

fn bare_row(kind: &str) -> Value {
    json!({"parameterId": "standardTappedOrClearance", "value": {"standard": "ISO", "size": "M4",
        "type": kind, "pitch": "0.7 mm", "engagement": "75%"}})
}

#[test]
fn a_tapped_hole_row_without_hand_or_thread_flags_reads_the_usual_defaults() {
    let bytes = hole_with(5, &["standardTappedOrClearance"], &[bare_row("Tapped")]);
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(hole_kinds(&model), 3, "{:?}", report.losses());
    let hole = review::design_operation(&model.ir, "Tapped");
    assert_eq!(hole["value"]["thread"]["hand"], "right");
    assert_eq!(
        hole["value"]["thread"]["modeled"],
        json!({"kind":"literal","value":false})
    );
    assert!(report
        .losses()
        .iter()
        .any(|l| l.detail.contains("the hole record omits a thread hand")));
}

#[test]
fn a_clearance_row_without_a_hand_decodes_without_charging_one() {
    let bytes = hole_with(
        5,
        &["standardTappedOrClearance"],
        &[
            json!({"parameterId": "standardTappedOrClearance", "value": {"standard": "ISO",
            "size": "M4", "type": "Clearance", "modeled": false, "cosmetic": false}}),
        ],
    );
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(hole_kinds(&model), 3, "{:?}", report.losses());
    let hole = review::design_operation(&model.ir, "Tapped");
    assert!(hole["value"]["thread"].is_null());
    assert!(hole["value"]["native_options"]
        .get("onshape:hole_hand")
        .is_none());
    assert!(!report
        .losses()
        .iter()
        .any(|l| l.detail.contains("the hole record omits")));
}

#[test]
fn a_blind_tapped_hole_without_a_tapped_depth_threads_the_whole_depth() {
    let bytes = hole_with(5, &["tappedDepth", "isTappedThrough"], &[]);
    let (model, report) = read(&bytes).unwrap();
    let hole = review::design_operation(&model.ir, "Tapped");
    assert_eq!(hole["kind"], "hole", "{:?}", report.losses());
    assert_eq!(hole["value"]["thread"]["length"]["kind"], "full");
    assert!(report
        .losses()
        .iter()
        .any(|l| l.detail.contains("the hole record omits")));
}

#[test]
fn a_blind_hole_without_drill_point_rows_has_the_default_drill_point() {
    let bytes = hole_with(5, &["tipAngle", "depthToTip"], &[]);
    let (model, report) = read(&bytes).unwrap();
    let hole = review::design_operation(&model.ir, "Tapped");
    assert_eq!(hole["kind"], "hole", "{:?}", report.losses());
    let bottom = &hole["value"]["shape"]["bottom"];
    assert_eq!(bottom["kind"], "drill_point");
    assert_eq!(bottom["value"]["depth_to"], "shoulder");
    let angle = bottom["value"]["angle"]["value"].as_f64().unwrap();
    assert!((angle - 118.0_f64.to_radians()).abs() < 1e-9, "{angle}");
    assert!(report
        .losses()
        .iter()
        .any(|l| l.detail.contains("118 degree drill point")));
}

#[test]
fn a_blind_clearance_hole_without_drill_point_rows_has_the_default_drill_point() {
    let bytes = hole_with(
        5,
        &["standardTappedOrClearance", "tipAngle", "depthToTip"],
        &[bare_row("Clearance")],
    );
    let (model, report) = read(&bytes).unwrap();
    let hole = review::design_operation(&model.ir, "Tapped");
    assert_eq!(hole["kind"], "hole", "{:?}", report.losses());
    assert_eq!(hole["value"]["shape"]["bottom"]["kind"], "drill_point");
    assert_eq!(
        hole["value"]["shape"]["bottom"]["value"]["depth_to"],
        "shoulder"
    );
}

#[test]
fn a_counterbored_hole_from_a_standard_keeps_its_stated_sizes() {
    let bytes = hole_with(
        3,
        &[],
        &[
            standard_row("standardTappedOrClearance", "M3", "Clearance"),
            standard_row("standardBlindInLast", "M3", "Clearance"),
        ],
    );
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(hole_kinds(&model), 3, "{:?}", report.losses());
    let hole = review::design_operation(&model.ir, "Counterbore");
    assert_eq!(hole["value"]["shape"]["head"]["kind"], "counterbore");
    assert_eq!(
        hole["value"]["shape"]["head"]["value"]["diameter"]["value"],
        6.0
    );
    assert_eq!(hole["value"]["shape"]["diameter"]["value"], 3.0);
}

#[test]
fn a_hole_standard_without_a_stated_diameter_names_a_loss() {
    let bytes = hole_with(
        5,
        &[
            "standardTappedOrClearance",
            "tapDrillDiameter",
            "holeDiameter",
        ],
        &[standard_row("standardBlindInLast", "M4", "Tapped")],
    );
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(hole_kinds(&model), 2);
    assert!(
        report.losses().iter().any(|l| l.detail.contains("Tapped")),
        "{:?}",
        report.losses()
    );
}

#[test]
fn a_resolvable_default_tangent_fillet_maps_and_missing_tangents_name_the_loss() {
    for complete in [true, false] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("features.json") {
                value["features"][2]["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"parameterId":"tangentPropagation","value":true}));
            }
            if path.ends_with("bodydetails/2.json") && complete {
                value["bodies"][0]["vertices"] =
                    json!([{"id":"bottom-vertex"},{"id":"top-vertex"}]);
                let edge = &mut value["bodies"][0]["edges"][0];
                edge["vertices"] = json!(["bottom-vertex", "top-vertex"]);
                edge["geometry"]["startVector"] = json!({"z":1.0});
                edge["geometry"]["endVector"] = json!({"z":1.0});
            }
        });
        let (model, report) = read(&bytes).unwrap();
        if complete {
            let fillet = review::design_operation(&model.ir, "Corner round");
            assert_eq!(fillet["kind"], "fillet", "{:?}", report.losses());
            let term = &fillet["value"]["sets"][0]["edges"]["picks"]["value"]["terms"][0];
            assert_eq!(
                term["propagation"],
                json!({"kind":"connected","value":{"continuity":{"kind":"g1"}}})
            );
        } else {
            assert!(report.losses().iter().any(|l| l
                .detail
                .contains("tangent propagation needs complete input vertices")));
        }
    }
}

#[test]
fn missing_step_retains_body_history_with_a_geometry_loss() {
    let source = fixture("plate-fillet");
    let mut input = zip::ZipArchive::new(Cursor::new(source)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut entry = input.by_index(i).unwrap();
        if entry.name().unwrap().ends_with("export.step") {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        output
            .start_file(
                entry.name().unwrap().as_ref(),
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
        output.write_all(&data).unwrap();
    }
    let bytes = output.finish().unwrap().into_inner();
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(design_kinds(&model), ["sketch", "extrude", "fillet"]);
    assert!(model.ir.geometry.bodies.is_empty());
    assert!(report
        .losses()
        .iter()
        .any(|loss| loss.code.as_deref() == Some("onshape/step.unreadable")));
}

#[test]
fn ellipses_and_elliptical_arcs_keep_axes_units_bounds_and_endpoint_loci() {
    for clockwise in [false, true] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("features.json") {
                return;
            }
            let entities = value["features"][0]["entities"].as_array_mut().unwrap();
            let ellipse = json!({"btType":"BTMSketchCurve-4", "entityId":"oval", "isConstruction":true,
                "geometry":{"btType":"BTCurveGeometryEllipse-1189", "xCenter":0.03,"yCenter":0.04,
                    "xDir":0.0,"yDir":1.0,"radius":0.006,"minorRadius":0.002,"clockwise":clockwise}});
            entities.push(ellipse.clone());
            let mut arc = ellipse;
            arc["entityId"] = json!("oval-arc");
            arc["btType"] = json!("BTMSketchCurveSegment-155");
            arc["startParam"] = json!(0.2);
            arc["endParam"] = json!(2.4);
            arc["startPointId"] = json!("oval-arc.start");
            arc["endPointId"] = json!("oval-arc.end");
            entities.push(arc);
            value["features"][0]["constraints"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                "entityId":"oval-joint","constraintType":"COINCIDENT","parameters":[
                    {"parameterId":"localFirst","value":"oval-arc.start"},
                    {"parameterId":"localSecond","value":"line0.start"}]}));
        });
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "fillet"],
            "{:?}",
            report.losses()
        );

        let ellipses: Vec<_> = model
            .ir
            .design
            .sketch_entities
            .iter()
            .filter_map(|entity| match &entity.definition {
                EntityDefinition::Free(PlanarCurve::Ellipse {
                    center,
                    major,
                    radii,
                    range,
                }) => Some((center, major, radii, range)),
                _ => None,
            })
            .collect();
        assert_eq!(ellipses.len(), 2);
        for (center, major, radii, _) in &ellipses {
            assert_eq!(json::to_value(center).unwrap(), json!({"u":30.0,"v":40.0}));
            assert!(major.get()[0].abs() < 1e-12);
            assert!((major.get()[1] - 1.0).abs() < 1e-12);
            assert_eq!(
                radii.map(cadmpeg_ir::scalar::PositiveLength::get),
                [6.0, 2.0]
            );
        }
        assert_eq!(
            ellipses
                .iter()
                .filter(|(_, _, _, range)| range.is_none())
                .count(),
            1
        );
        let range = ellipses
            .iter()
            .find_map(|(_, _, _, range)| range.as_ref())
            .unwrap();
        assert_eq!(
            [range[0].get(), range[1].get()],
            if clockwise { [-2.4, -0.2] } else { [0.2, 2.4] }
        );
    }
}

#[test]
fn an_ellipse_stored_smaller_radius_first_keeps_its_curve() {
    for clockwise in [false, true] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("features.json") {
                return;
            }
            value["features"][0]["entities"].as_array_mut().unwrap().push(json!({
                "btType":"BTMSketchCurveSegment-155", "entityId":"oval-arc", "isConstruction":true,
                "startParam":0.2, "endParam":2.4,
                "geometry":{"btType":"BTCurveGeometryEllipse-1189", "xCenter":0.03,"yCenter":0.04,
                    "xDir":1.0,"yDir":0.0,"radius":0.002,"minorRadius":0.006,"clockwise":clockwise}}));
        });
        let result = review::decode(&bytes);
        assert_eq!(result.ir().design.features.len(), 3);
        let curves: Vec<_> = result
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter_map(|entity| match &entity.definition {
                EntityDefinition::Free(PlanarCurve::Ellipse {
                    major,
                    radii,
                    range,
                    ..
                }) => Some((
                    major.get(),
                    radii.map(cadmpeg_ir::scalar::PositiveLength::get),
                    range,
                )),
                _ => None,
            })
            .collect();
        let [(major, radii, Some([start, end]))] = curves.as_slice() else {
            panic!("one elliptical arc: {curves:?}");
        };
        assert_eq!(*radii, [6.0, 2.0]);
        assert!(major[0].abs() < 1e-15 && (major[1] - 1.0).abs() < 1e-15);
        let quarter = std::f64::consts::FRAC_PI_2;
        let stored = if clockwise { [-2.4, -0.2] } else { [0.2, 2.4] };
        assert_eq!([start.get(), end.get()], stored.map(|end| end - quarter));
        review::validate(result);
    }
}

#[test]
fn thin_extrusions_refuse_unscoped_design_construction() {
    for midplane in [false, true] {
        for flip in [false, true] {
            for second in [0.0, 0.2] {
                let bytes = changed(&fixture("plate-fillet"), |path, value| {
                    if !path.ends_with("features.json") {
                        return;
                    }
                    let params = value["features"][1]["parameters"].as_array_mut().unwrap();
                    params[0]["value"] = json!("THIN");
                    params
                        .iter_mut()
                        .find(|p| p["parameterId"] == "entities")
                        .unwrap()["parameterId"] = json!("wallShape");
                    params.push(json!({"parameterId":"entities","queries":[]}));
                    params.push(json!({"parameterId":"domain","value":"MODEL"}));
                    params.extend([
                        json!({"parameterId":"midplane","value":midplane}),
                        json!({"parameterId":"flipWall","value":flip}),
                        json!({"parameterId":"thickness","expression":"0.3 mm"}),
                        json!({"parameterId":"thickness1","expression":"0.1 mm"}),
                        json!({"parameterId":"thickness2","expression":format!("{second} mm")}),
                    ]);
                });
                let result = codec()
                    .decode(
                        &mut Cursor::new(bytes),
                        &cadmpeg_ir::codec::DecodeOptions::default(),
                    )
                    .unwrap();
                let (ir, report, fidelity) = result.into_parts();
                assert_eq!(
                    crate::test_support::review::family(
                        &crate::test_support::review::design_operation(&ir, "Plate")
                    ),
                    Some("extrude")
                );
                assert!(ir.design.sketches.iter().all(|sketch| ir
                    .design
                    .features
                    .iter()
                    .any(|feature| feature.id == sketch.owner)));
                assert!(report
                    .losses
                    .iter()
                    .any(|l| l.code.to_string() == "onshape/extrude.thin-not-supported"));
                assert!(
                    cadmpeg_ir::validate_neutral_with_source_fidelity(&ir, &fidelity)
                        .unwrap()
                        .is_ok()
                );
            }
        }
    }
}

#[test]
fn chamfer_forms_keep_both_dimensions_and_direction() {
    for form in ["TWO_OFFSETS", "DISTANCE_ANGLE"] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("features.json") {
                return;
            }
            let feature = &mut value["features"][2];
            feature["featureType"] = json!("chamfer");
            feature["parameters"].as_array_mut().unwrap().extend([
                json!({"parameterId":"chamferType","value":form}),
                json!({"parameterId":"width","expression":"0.4 mm"}),
                json!({"parameterId":"width1","expression":"0.4 mm"}),
                json!({"parameterId":"width2","expression":"0.8 mm"}),
                json!({"parameterId":"angle","expression":"30 deg"}),
                json!({"parameterId":"oppositeDirection","value":true}),
            ]);
        });
        let (model, report) = read(&bytes).unwrap();
        assert_eq!(
            design_kinds(&model),
            ["sketch", "extrude", "chamfer"],
            "{:?}",
            report.losses()
        );
        let chamfer = review::design_operation(&model.ir, "Corner round");
        let set = &chamfer["value"]["sets"][0];
        let size = &set["size"];
        if form == "TWO_OFFSETS" {
            assert_eq!(size["kind"], "distances");
            assert_eq!(size["value"]["first"]["value"], 0.4);
            assert_eq!(size["value"]["second"]["value"], 0.8);
        } else {
            assert_eq!(size["kind"], "distance_angle");
            assert_eq!(size["value"]["distance"]["value"], 0.4);
            assert!(
                (size["value"]["angle"]["value"].as_f64().unwrap() - std::f64::consts::FRAC_PI_6)
                    .abs()
                    <= f64::EPSILON
            );
        }
        assert_eq!(set["flip"]["value"], true);
    }
}

#[test]
fn an_unused_ellipse_does_not_block_an_explicit_line_region() {
    let bytes = changed(&fixture("default-plane-regions"), |path, value| {
        if !path.ends_with("features.json") {
            return;
        }
        value["features"][0]["entities"]
            .as_array_mut()
            .unwrap()
            .push(json!({
            "btType":"BTMSketchCurve-4","entityId":"separate-oval","isConstruction":false,
            "geometry":{"btType":"BTCurveGeometryEllipse-1189","xCenter":0.04,"yCenter":0.04,
                "xDir":1.0,"yDir":0.0,"radius":0.003,"minorRadius":0.001}}));
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["sketch", "extrude"],
        "{:?}",
        report.losses()
    );

    assert!(model
        .ir
        .design
        .sketch_entities
        .iter()
        .any(|entity| matches!(
            entity.definition,
            EntityDefinition::Free(PlanarCurve::Ellipse { .. })
        ) && entity.construction == Some(false)));
}

#[test]
fn inch_variable_arithmetic_keeps_source_expressions_and_references() {
    let bytes = changed(&fixture("plate-fillet"), |path, value| {
        if !path.ends_with("features.json") {
            return;
        }
        let rows = value["features"].as_array_mut().unwrap();
        rows.truncate(2);
        for (at, name, expression) in [(0, "stock", "0.5 inch"), (1, "reach", "#stock + 1 cm")] {
            rows.insert(
                at,
                json!({"featureId":name,"featureType":"assignVariable","parameters":[
                {"parameterId":"name","value":name},{"parameterId":"variableType","value":"LENGTH"},
                {"parameterId":"lengthValue","expression":expression}]}),
            );
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        design_kinds(&model),
        ["native", "native", "sketch", "extrude"],
        "{:?}",
        report.losses()
    );
    let wire = json::to_value(&model.ir).unwrap();
    let parameters = wire["design"]["parameters"].as_array().unwrap();
    let stock = parameters.iter().find(|p| p["name"] == "stock").unwrap();
    assert_eq!(
        stock["source_settings"]["onshape:source_expression"]["value"]["value"],
        "0.5 inch"
    );
    let reach = parameters.iter().find(|p| p["name"] == "reach").unwrap();
    assert_eq!(
        reach["definition"]["value"]["value"]["refs"][0]["target"]["value"],
        stock["id"]
    );
    assert_eq!(
        reach["source_settings"]["onshape:source_expression"]["value"]["value"],
        "#stock + 1 cm"
    );
}

#[test]
fn elliptical_curves_with_unresolved_axes_or_bounds_leave_a_named_loss() {
    for bad in ["axis", "radius", "backward", "multi-turn"] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("features.json") {
                return;
            }
            let mut curve = json!({"btType":"BTMSketchCurveSegment-155","entityId":"bad-oval",
                "startParam":0.0,"endParam":1.0,
                "geometry":{"btType":"BTCurveGeometryEllipse-1189","xDir":1.0,"radius":0.004,"minorRadius":0.002}});
            match bad {
                "axis" => curve["geometry"]["xDir"] = json!(0.0),
                "radius" => curve["geometry"]["minorRadius"] = json!(-0.002),
                "backward" => curve["endParam"] = json!(-1.0),
                _ => curve["endParam"] = json!(7.0),
            }
            value["features"][0]["entities"]
                .as_array_mut()
                .unwrap()
                .push(curve);
        });
        let (model, report) = read(&bytes).unwrap();
        assert!(report
            .losses()
            .iter()
            .any(|l| l.code.as_deref() == Some("onshape/sketch.geometry-not-supported")));

        let entities = &model.ir.design.sketch_entities;
        assert_eq!(
            entities
                .iter()
                .filter(|entity| matches!(
                    entity.definition,
                    EntityDefinition::Free(PlanarCurve::Line { .. })
                ))
                .count(),
            4
        );
        assert!(entities.iter().any(|entity| matches!(&entity.definition, EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), EntityForm::Native(_)))));
        assert!(model.source_step.is_some());
    }
}

use crate::test_support::regions as region_fixture;

#[test]
fn an_open_divider_cannot_expand_the_selected_frame_face() {
    for divider in [false, true] {
        let bytes = changed(&fixture("default-plane-regions"), |path, value| {
            if path.ends_with("features.json") {
                region_fixture::frame(value, divider);
            }
        });
        let (model, report) = read(&bytes).unwrap();
        if !divider {
            assert_eq!(design_kinds(&model), ["sketch", "extrude"]);
        }
        assert_eq!(
            report.losses().iter().any(|l| l.code.as_deref()
                == Some("onshape/history.not-supported")
                && l.detail.contains("open divider")),
            divider,
            "{:?}",
            report.losses()
        );
    }
}

#[test]
fn repeated_exterior_consumers_exhaust_the_bundle_budget_early() {
    let bytes = changed(&fixture("default-plane-regions"), |path, value| {
        if !path.ends_with("features.json") {
            return;
        }
        region_fixture::frame(value, false);
        let entities = value["features"][0]["entities"].as_array_mut().unwrap();
        for i in 0..128 {
            entities.push(json!({"btType":"BTMSketchCurve-4","entityId":format!("small-hole-{i}"),"geometry":{
                "btType":"BTCurveGeometryCircle-115","radius":0.00005,
                "xCenter":0.011 + f64::from(i % 16)*0.0004,"yCenter":0.001 + f64::from(i / 16)*0.0004,"xDir":1.0}}));
        }
        let template = value["features"][1].clone();
        let features = value["features"].as_array_mut().unwrap();
        for i in 0..128 {
            let mut feature = template.clone();
            feature["featureId"] = json!(format!("repeat-{i}"));
            feature["name"] = json!(format!("repeat-{i}"));
            if i == 127 {
                feature["parameters"][0]["value"] = json!("THIN");
            }
            features.push(feature);
        }
    });
    let (model, report) = read(&bytes).unwrap();
    assert_eq!(
        review::design_operation(&model.ir, "raised-plate")["kind"],
        "extrude"
    );
    let refused: Vec<_> = report
        .losses()
        .iter()
        .filter(|loss| {
            loss.code.as_deref() == Some("onshape/history.not-supported")
                && loss.detail.contains("budget is exhausted")
        })
        .filter_map(|loss| {
            loss.detail
                .rsplit_once("; subject: repeat-")?
                .1
                .parse::<usize>()
                .ok()
        })
        .collect();
    let first = *refused
        .iter()
        .min()
        .expect("a named consumer reaches the budget");
    assert!(
        first < 100,
        "refuse well before expanding every consumer: {first}"
    );
    for index in first..127 {
        assert!(refused.contains(&index), "consumer {index} was not refused");
    }
}

fn isolated_arcs(response: &mut Value) {
    region_fixture::frame(response, false);
    let entities = response["features"][0]["entities"].as_array_mut().unwrap();
    for (name, radius, from, to) in [
        ("free-main", 0.003, 0.0, 1.5 * std::f64::consts::PI),
        (
            "free-gap",
            0.003,
            5.0 * std::f64::consts::PI / 3.0,
            11.0 * std::f64::consts::PI / 6.0,
        ),
        (
            "free-inner",
            0.001,
            std::f64::consts::PI / 4.0,
            3.0 * std::f64::consts::PI / 4.0,
        ),
    ] {
        entities.push(json!({"btType":"BTMSketchCurveSegment-155","entityId":name,
            "startParam":from,"endParam":to,"geometry":{"btType":"BTCurveGeometryCircle-115",
            "xCenter":0.014,"yCenter":0.010,"radius":radius,"xDir":1.0}}));
    }
}

#[test]
fn isolated_arcs_do_not_partition_a_face_but_an_attached_arc_does() {
    for attached in [false, true] {
        let bytes = changed(&fixture("default-plane-regions"), |path, value| {
            if path.ends_with("features.json") {
                if attached {
                    region_fixture::arc_divider(value);
                } else {
                    isolated_arcs(value);
                }
            }
        });
        let (model, report) = read(&bytes).unwrap();
        if attached {
            assert!(report
                .losses()
                .iter()
                .any(|l| l.detail.contains("open divider")));
        } else {
            let operation = review::design_operation(&model.ir, "raised-plate");
            assert_eq!(operation["kind"], "extrude", "{:?}", report.losses());
            let region =
                &operation["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"];
            assert_eq!(region["outer"].as_array().unwrap().len(), 4);
            assert_eq!(region["holes"].as_array().unwrap().len(), 1);
            let free: Vec<_> = model
                .ir
                .design
                .sketch_entities
                .iter()
                .filter(|entity| entity.id.as_str().contains("/free-"))
                .collect();
            assert_eq!(free.len(), 3);
            assert!(free.iter().all(|entity| entity.construction == Some(false)));
        }
    }
}

#[test]
fn overlapping_dividers_are_not_lost_as_a_zero_area_ring() {
    let bytes = changed(&fixture("default-plane-regions"), |path, value| {
        if path.ends_with("features.json") {
            region_fixture::coincident_dividers(value);
        }
    });
    let (_, report) = read(&bytes).unwrap();
    assert!(report
        .losses()
        .iter()
        .any(|l| l.detail.contains("open divider")));
}

#[test]
fn a_whole_sketch_region_query_maps_despite_its_resolved_region_ids() {
    for (query_string, mapped) in [
        ("query = qSketchRegion(id + \"Base sketch\", false);", true),
        ("query = qSketchRegion(id + \"Other sketch\", false);", true),
        ("query = qSketchRegion(id + \"Base sketch\", true);", true),
        (
            "query = qUnion([qSketchRegion(id + \"Base sketch\", false)]);",
            true,
        ),
    ] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("features.json") {
                let query = &mut value["features"][1]["parameters"][2]["queries"][0];
                query["deterministicIds"] = json!(["JGC"]);
                query["queryString"] = json!(query_string);
                query["filterInnerLoops"] = json!(false);
            }
        });
        let (model, report) = read(&bytes).unwrap();
        let deterministic = report.losses().iter().any(|loss| {
            loss.code.as_deref() == Some("onshape/history.not-supported")
                && loss.detail.contains("deterministic sketch-region subsets")
        });
        if mapped {
            assert_eq!(
                review::design_operation(&model.ir, "Plate")["kind"],
                "extrude",
                "{query_string}"
            );
            assert!(!deterministic, "{query_string}: {:?}", report.losses());
        } else {
            assert!(deterministic, "{query_string}: {:?}", report.losses());
        }
    }
}

#[test]
fn a_deterministic_subset_maps_only_a_single_resolved_region() {
    let whole = changed(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            let query = &mut value["features"][1]["parameters"][2]["queries"][0];
            query["deterministicIds"] = json!(["JGC"]);
            query["queryString"] = json!("query = qSketchRegion(id + \"Base sketch\", false);");
        }
    });
    let (whole_model, _) = read(&whole).unwrap();
    let expected = review::design_operation(&whole_model.ir, "Plate")["value"]["profile"].clone();
    for (two_regions, query_type, filter, mapped) in [
        (false, "BTMIndividualSketchRegionQuery-140", None, true),
        (
            false,
            "BTMIndividualSketchRegionQuery-140",
            Some(false),
            true,
        ),
        (
            true,
            "BTMIndividualSketchRegionQuery-140",
            Some(false),
            false,
        ),
        (false, "BTMIndividualCreatedByQuery-137", Some(false), false),
        (
            false,
            "BTMIndividualSketchRegionQuery-140",
            Some(true),
            false,
        ),
    ] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if !path.ends_with("features.json") {
                return;
            }
            if two_regions {
                let mut second = value["features"][0]["entities"].as_array().unwrap().clone();
                for entity in &mut second {
                    for key in ["entityId", "startPointId", "endPointId"] {
                        entity[key] = json!(format!("second-{}", entity[key].as_str().unwrap()));
                    }
                    let x = entity["geometry"]["pntX"].as_f64().unwrap();
                    entity["geometry"]["pntX"] = json!(x + 0.04);
                }
                value["features"][0]["entities"]
                    .as_array_mut()
                    .unwrap()
                    .extend(second);
            }
            let query = &mut value["features"][1]["parameters"][2]["queries"][0];
            query["btType"] = json!(query_type);
            query["deterministicIds"] = json!(["JGC"]);
            query["queryString"] =
                json!("query = qUnion([qSketchRegion(id + \"Base sketch\", false)]);");
            if let Some(filter) = filter {
                query["filterInnerLoops"] = json!(filter);
            }
        });
        let (model, report) = read(&bytes).unwrap();
        let operation = review::design_operation(&model.ir, "Plate");
        if mapped {
            assert_eq!(operation["kind"], "extrude", "{:?}", report.losses());
            assert_eq!(operation["value"]["profile"], expected);
            assert!(
                !report.losses().iter().any(|loss| loss
                    .code
                    .as_deref()
                    .is_some_and(|c| c.starts_with("onshape/")
                        && !c.starts_with("onshape/history.evaluation-"))),
                "{:?}",
                report.losses()
            );
        } else {
            assert!(
                report.losses().iter().any(|loss| {
                    loss.detail
                        .contains("deterministic sketch-region subsets are not supported yet")
                }),
                "{:?}",
                report.losses()
            );
        }
    }
}

#[test]
fn whole_sketch_inner_loop_filter_selects_the_ring_and_preserves_unfiltered_queries() {
    for (nested, filter, clockwise) in [
        (false, false, false),
        (false, true, false),
        (true, false, false),
        (true, true, false),
        (true, true, true),
    ] {
        {
            let bytes = changed(&fixture("default-plane-regions"), |path, value| {
                if !path.ends_with("features.json") {
                    return;
                }
                region_fixture::frame(value, false);
                if clockwise {
                    let lines = [
                        (0.0, 0.0, 0.0, 1.0),
                        (0.0, 0.02, 1.0, 0.0),
                        (0.02, 0.02, 0.0, -1.0),
                        (0.02, 0.0, -1.0, 0.0),
                    ];
                    for (i, (x, y, dx, dy)) in lines.into_iter().enumerate() {
                        let geometry = &mut value["features"][0]["entities"][i]["geometry"];
                        geometry["pntX"] = json!(x);
                        geometry["pntY"] = json!(y);
                        geometry["dirX"] = json!(dx);
                        geometry["dirY"] = json!(dy);
                    }
                }
                if !nested {
                    value["features"][0]["entities"]
                        .as_array_mut()
                        .unwrap()
                        .pop();
                }
                let query = &mut value["features"][1]["parameters"][2]["queries"][0];
                *query = json!({"btType":"BTMIndividualSketchRegionQuery-140",
                    "featureId":"drawn-profile", "deterministicIds":["outer-region", "inner-region"],
                    "filterInnerLoops":filter,
                    "queryString":format!("query = qSketchRegion(id + \"drawn-profile\", {filter});")});
            });
            let (model, report) = read(&bytes).unwrap();
            let operation = review::design_operation(&model.ir, "raised-plate");
            assert_eq!(operation["kind"], "extrude", "{:?}", report.losses());
            let picks = operation["value"]["profile"]["picks"]["value"]
                .as_array()
                .unwrap();
            assert_eq!(picks.len(), 1);
            let target = &picks[0]["target"];
            if nested && filter {
                assert_eq!(target["kind"], "sketch_region");
                let region = &target["value"]["region"];
                assert_eq!(region["outer"].as_array().unwrap().len(), 4);
                let holes = region["holes"].as_array().unwrap();
                assert_eq!(holes.len(), 1);
                assert_eq!(holes[0].as_array().unwrap().len(), 1);
                assert!(holes[0][0]["entity"].as_str().unwrap().ends_with("/hole"));
            } else {
                assert_eq!(target["kind"], "sketch");
            }
        }
    }
}

#[test]
fn overlapping_source_loops_keep_all_sketch_regions() {
    for filter in [false, true] {
        let bytes = changed(&fixture("default-plane-regions"), |path, value| {
            if !path.ends_with("features.json") {
                return;
            }
            region_fixture::frame(value, false);
            let entities = value["features"][0]["entities"].as_array_mut().unwrap();
            entities.pop();
            let mut shifted = entities.clone();
            for (i, entity) in shifted.iter_mut().enumerate() {
                entity["entityId"] = json!(format!("shifted{i}"));
                for coordinate in ["pntX", "pntY"] {
                    let origin = entity["geometry"][coordinate].as_f64().unwrap();
                    entity["geometry"][coordinate] = json!(origin + 0.01);
                }
            }
            entities.extend(shifted);
            value["features"][1]["parameters"][2]["queries"][0] = json!({
                "btType":"BTMIndividualSketchRegionQuery-140", "featureId":"drawn-profile",
                "deterministicIds":["left-region", "overlap-region", "right-region"],
                "filterInnerLoops":filter,
                "queryString":format!("query = qSketchRegion(id + \"drawn-profile\", {filter});")});
        });
        let (model, report) = read(&bytes).unwrap();
        let operation = review::design_operation(&model.ir, "raised-plate");
        assert_eq!(operation["kind"], "extrude", "{:?}", report.losses());
        assert_eq!(
            operation["value"]["profile"]["picks"]["value"][0]["target"]["kind"],
            "sketch"
        );
    }
}

fn filtered_region_bytes(edit: impl Fn(&mut Value)) -> Vec<u8> {
    changed(&fixture("default-plane-regions"), |path, value| {
        if !path.ends_with("features.json") {
            return;
        }
        region_fixture::frame(value, false);
        value["features"][1]["parameters"][2]["queries"][0] = json!({
            "btType":"BTMIndividualSketchRegionQuery-140", "featureId":"drawn-profile",
            "deterministicIds":["outer-region"], "filterInnerLoops":true,
            "queryString":"query = qSketchRegion(id + \"drawn-profile\", true);"});
        edit(value);
    })
}

fn filtered_refusal(report: &Report, detail: &str) -> bool {
    report.losses().iter().any(|loss| {
        loss.code.as_deref() == Some("onshape/history.not-supported")
            && loss.detail.contains(detail)
    })
}

#[test]
fn an_island_inside_a_filtered_hole_keeps_the_extrude_native() {
    // The island lies inside the hole circle, so it has two containing loops.
    let bytes = filtered_region_bytes(|value| {
        value["features"][0]["entities"]
            .as_array_mut()
            .unwrap()
            .push(json!({
            "btType":"BTMSketchCurve-4","entityId":"island","geometry":{
            "btType":"BTCurveGeometryCircle-115","radius":0.001,"xCenter":0.005,
            "yCenter":0.01,"xDir":1.0}}));
    });
    let (_, report) = read(&bytes).unwrap();
    assert!(
        filtered_refusal(&report, "nested more than one level"),
        "{:?}",
        report.losses()
    );
}

#[test]
fn a_filtered_query_that_is_not_a_region_query_keeps_the_extrude_native() {
    let bytes = filtered_region_bytes(|value| {
        let query = &mut value["features"][1]["parameters"][2]["queries"][0];
        query["btType"] = json!("BTMIndividualCreatedByQuery-137");
        query["deterministicIds"] = json!([]);
    });
    let (_, report) = read(&bytes).unwrap();
    assert!(
        filtered_refusal(&report, "filtered inner sketch regions"),
        "{:?}",
        report.losses()
    );
}

mod planes;
mod tied_regions;

#[test]
fn schema_version_1_spellings_decode_to_the_same_document() {
    let original = fixture("revolve");
    let neutral = changed(&original, |path, value| {
        if path == "manifest.json" {
            value["schema"] = "onshape-bundle/1".into();
        }
    });
    let decoded = |bytes: &[u8], schema: &str| {
        let (model, _) = read(bytes).unwrap();
        let mut ir =
            cadmpeg_core::serde_erase::json::to_value(&model.ir).expect("serialize the document");
        let primary = ir
            .pointer_mut("/source/identity/dialects/primary")
            .and_then(Value::as_object_mut)
            .expect("source identity primary layer");
        let declared = primary.remove("declared").expect("declared entries");
        assert_eq!(declared["schema"], schema, "declared schema is verbatim");
        ir
    };
    assert_eq!(
        decoded(&original, "dutchman.onshape-bundle/1"),
        decoded(&neutral, "onshape-bundle/1"),
    );
}

#[test]
fn trimmed_listed_line_keeps_its_interval_when_an_unlisted_line_closes_the_boundary() {
    let bytes = changed(&fixture("default-plane-regions"), |path, value| {
        if !path.ends_with("features.json") {
            return;
        }
        region_fixture::frame(value, false);
        let entities = value["features"][0]["entities"].as_array_mut().unwrap();
        entities.pop();
        entities[0]["geometry"]["pntX"] = json!(-0.01);
        entities[0]["endParam"] = json!(0.04);
        entities[3]["geometry"]["pntY"] = json!(0.03);
        entities[3]["endParam"] = json!(0.04);
        entities.push(
            json!({"btType":"BTMSketchCurveSegment-155","entityId":"stem",
            "startParam":0.0,"endParam":0.005,"geometry":{"btType":"BTCurveGeometryLine-117",
            "pntX":0.02,"pntY":0.01,"dirX":-1.0,"dirY":0.0}}),
        );
        let native = value["features"][0]["featureId"].as_str().unwrap();
        let source = |name: &str| {
            json!({"entityType":"EDGE","historyType":"CREATION",
            "queryType":"SKETCH_ENTITY","operationId":[format!("{native}.wireOp")],
            "sketchEntityId":name})
        };
        let boundary = |name: &str| {
            json!({"entityType":"EDGE","historyType":"CREATION",
            "queryType":"IMPRINT","operationId":[format!("{native}.imprint")],
            "derivedFrom":source(name)})
        };
        let vertex = |name: &str| {
            json!({"entityType":"VERTEX","historyType":"CREATION",
            "queryType":"INTERSECT","operationId":[format!("{native}.imprint")],
            "derivedFrom":[source("frame0"),source(name)]})
        };
        let mut bottom = boundary("frame0");
        bottom["disambiguationData"] = json!([{"disambiguationType":"TOPOLOGY",
            "entities":[[vertex("frame3"),-1],[vertex("frame1"),1]]}]);
        let query = json!({"entityType":"FACE","historyType":"CREATION","queryType":"IMPRINT",
            "operationId":[format!("{native}.imprint")],"disambiguationData":[{
                "disambiguationType":"TOPOLOGY","entities":[[bottom,1],
                    [boundary("frame1"),1],[boundary("frame2"),1]]}]});
        value["features"][1]["parameters"][2]["queries"][0]["queryString"] =
            json!(region_fixture::query_string(&query));
    });
    let (model, report) = read(&bytes).unwrap();
    let operation = review::design_operation(&model.ir, "raised-plate");
    assert_eq!(operation["kind"], "extrude", "{:?}", report.losses());
    assert!(report
        .losses()
        .iter()
        .any(|l| l.code.as_deref() == Some("onshape/sketch.region-boundary-inferred")));
    assert!(report
        .losses()
        .iter()
        .any(|l| l.code.as_deref() == Some("onshape/sketch.region-arrangement-assumed")));
    let outer = operation["value"]["profile"]["picks"]["value"][0]["target"]["value"]["region"]
        ["outer"]
        .as_array()
        .unwrap();
    assert_eq!(outer.len(), 5);
    assert!(outer
        .iter()
        .any(|edge| edge.get("fragment").is_some_and(|f| !f.is_null())));
}
