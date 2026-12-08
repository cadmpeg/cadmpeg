// SPDX-License-Identifier: Apache-2.0
//! Custom `FeatureScript` features keep a named loss at their stop.
#![allow(clippy::indexing_slicing)]

use super::bundle::{changed, read};
use crate::test_support::*;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

#[test]
fn custom_features_keep_the_named_loss_with_or_without_a_snapshot() {
    let source = fixture("plate-fillet");
    let (original, _) = read(&source).unwrap();
    for ordinal in [1, 2] {
        let bytes = changed(&source, |path, value| {
            if path.ends_with("features.json") {
                // A custom studio can use the same feature type as a built-in.
                value["features"][ordinal]["namespace"] = json!("synthetic");
            }
        });
        let (model, report) = read(&bytes).unwrap();
        let names = ["Base sketch", "Plate", "Corner round"];
        let name = names[ordinal];
        let operation = crate::test_support::review::design_operation(&model.ir, name);
        assert_eq!(operation["kind"], "unresolved");
        if ordinal == 1 {
            assert_eq!(operation["value"]["family"], "extrude");
            assert_eq!(
                operation["value"]["native_options"]["onshape:bodydetails"]["kind"],
                "text"
            );
        } else {
            assert_eq!(operation["value"]["family"], "fillet");
            assert!(operation["value"]["native_options"]["onshape:bodydetails"].is_null());
        }
        let suffix = format!("; subject: {name}");
        let unsupported: Vec<_> = report
            .losses()
            .iter()
            .filter(|l| l.code.as_deref() == Some("onshape/history.not-supported"))
            .collect();
        // Later consumers may each report their own unsupported history.
        let later = &names[ordinal + 1..];
        let losses: Vec<_> = unsupported
            .iter()
            .filter(|l| l.detail.ends_with(&suffix))
            .collect();
        assert_eq!(losses.len(), 1, "{unsupported:?}");
        for other in unsupported.iter().filter(|l| !l.detail.ends_with(&suffix)) {
            assert!(
                later
                    .iter()
                    .any(|name| other.detail.ends_with(&format!("; subject: {name}"))),
                "{other:?}"
            );
        }
        let reason = format!(
            "custom FeatureScript feature {name} is not supported yet: a namespaced \
             feature's stored parameters do not say which operation it performs"
        );
        assert_eq!(
            losses[0].detail,
            format!("{reason}; kept the final STEP geometry{suffix}")
        );
        assert_eq!(model.source_step, original.source_step);
        assert_eq!(model.ir.geometry, original.ir.geometry);
    }
}

#[test]
fn custom_feature_stop_uses_its_id_when_the_name_is_absent_or_blank() {
    for name in [None, Some(""), Some(" \t ")] {
        let bytes = changed(&fixture("unsupported"), |path, value| {
            if path.ends_with("features.json") {
                let feature = value["features"][2].as_object_mut().unwrap();
                match name {
                    Some(name) => feature.insert("name".into(), json!(name)),
                    None => feature.remove("name"),
                };
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report.losses().iter().any(|l| l
                .detail
                .contains("custom FeatureScript feature Custom feature")
                && l.detail.ends_with("; subject: Custom feature")),
            "{name:?}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn a_suppressed_custom_feature_charges_the_loss_an_active_one_charges() {
    for key in ["suppressed", "parentSuppressed"] {
        let bytes = changed(&fixture("unsupported"), |path, value| {
            if path.ends_with("features.json") {
                value["features"][2][key] = json!(true);
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report.losses().iter().any(|l| l
                .detail
                .contains("custom FeatureScript feature Custom feature")
                && l.detail.ends_with("; subject: Custom feature")),
            "{key}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn a_custom_feature_with_malformed_controls_still_names_its_stop() {
    let repeated = json!({"parameterId": "repeated", "value": true});
    for malformed in [
        vec![json!({"parameterId": "midplane", "value": "yes"})],
        vec![repeated.clone(), repeated],
    ] {
        let bytes = changed(&fixture("plate-fillet"), |path, value| {
            if path.ends_with("features.json") {
                let feature = &mut value["features"][1];
                feature["namespace"] = json!("synthetic");
                feature["parameters"]
                    .as_array_mut()
                    .unwrap()
                    .extend(malformed.clone());
            }
        });
        let (_, report) = read(&bytes).unwrap();
        assert!(
            report
                .losses()
                .iter()
                .any(|l| l.detail.contains("custom FeatureScript feature")
                    && l.detail.contains("do not say which operation it performs")),
            "{malformed:?}: {:?}",
            report.losses()
        );
    }
}

#[test]
fn custom_first_keeps_the_face_sketch_and_extrude() {
    use std::io::{Cursor, Read, Write};
    let source = changed(&fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            let sketch = &mut value["features"][0];
            sketch["parameters"][0]["queries"] = json!([{"deterministicIds":["support"]}]);
            sketch["plane"] = json!({"origin":{"x":0,"y":0,"z":0},
                "normal":{"x":0,"y":0,"z":1},"x":{"x":1,"y":0,"z":0}});
            let sketch = sketch.clone();
            let extrude = value["features"][1].clone();
            value["features"] = json!([
                {"featureId":"custom-base","name":"Custom base","featureType":"customSolid",
                 "namespace":"synthetic","parameters":[]}, sketch, extrude]);
        }
        if path.ends_with("bodydetails/index.json") {
            *value = json!([1, 2]);
        }
        if path.ends_with("bodydetails/2.json") {
            value["bodies"][0]["faces"] = json!([{"id":"support","loops":[],
                "surface":{"type":"PLANE","origin":{"x":0,"y":0,"z":0},
                "normal":{"x":0,"y":0,"z":1}}}]);
        }
    });
    let mut archive = zip::ZipArchive::new(Cursor::new(source)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut snapshot = Vec::new();
    for i in 0..archive.len() {
        let mut member = archive.by_index(i).unwrap();
        let name = member.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        member.read_to_end(&mut bytes).unwrap();
        if name.ends_with("bodydetails/2.json") {
            snapshot = bytes.clone();
        }
        output
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        output.write_all(&bytes).unwrap();
    }
    output
        .start_file(
            "partstudios/studio/bodydetails/1.json",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
    output.write_all(&snapshot).unwrap();
    let (model, report) = read(&output.finish().unwrap().into_inner()).unwrap();
    assert_eq!(
        super::bundle::design_kinds(&model),
        ["native", "sketch", "extrude"]
    );
    let operation = crate::test_support::review::design_operation(&model.ir, "custom-base");
    assert_eq!(operation["kind"], "native");
    assert_eq!(operation["value"]["kind"], "onshape:customSolid");
    let stored = &operation["value"]["native_options"]["onshape:bodydetails"];
    assert_eq!(stored["kind"], "text");
    assert_eq!(stored["value"]["kind"], "literal");
    let retained: serde_json::Value =
        json::from_slice(stored["value"]["value"].as_str().unwrap().as_bytes()).unwrap();
    let expected: serde_json::Value = json::from_slice(&snapshot).unwrap();
    assert_eq!(retained, expected);
    assert_eq!(retained["bodies"][0]["faces"][0]["id"], "support");
    assert_eq!(retained["bodies"][0]["faces"][0]["loops"], json!([]));
    assert!(report.losses().iter().any(|loss| loss.code.as_deref()
        == Some("onshape/history.not-supported")
        && loss
            .detail
            .contains("custom FeatureScript feature Custom base")));
    let validation = cadmpeg_ir::validate::validate_neutral(&model.ir).unwrap();
    assert!(validation.is_ok());
}
