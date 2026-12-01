// SPDX-License-Identifier: Apache-2.0
//! A sketch the design cannot state falls back to its family alone.
use cadmpeg_core::json;

use super::projection::stored_thin;
use crate::reader::id;
use crate::test_support::review::{decode, design_operation, edit, validate, wire};

#[test]
fn a_sketch_with_an_unread_plane_falls_back_alone() {
    let bytes = edit(&stored_thin(true, false, false), |path, response| {
        if !path.ends_with("features.json") {
            return;
        }
        let mut bad = response["features"][0].clone();
        bad["featureId"] = json!("bad-sketch");
        bad["name"] = json!("bad-sketch");
        bad["parameters"] = json!([{"parameterId":"sketchPlane","queries":[
            {"btType":"BTMIndividualQuery-138","queryString":"query=qEverything(EntityType.FACE);"}]}]);
        response["features"].as_array_mut().unwrap().push(bad);
        response["rollbackIndex"] = json!(3);
    });
    let result = decode(&bytes);
    let wire = wire(&result);
    assert_eq!(
        wire["model"]["features"][1]["definition"]["value"]["kind"],
        "native"
    );
    let bad = design_operation(result.ir(), "bad-sketch");
    assert_eq!(bad["kind"], "unresolved");
    assert_eq!(bad["value"]["family"], "sketch");
    assert_eq!(
        design_operation(result.ir(), "Base sketch")["kind"],
        "sketch"
    );
    assert_eq!(design_operation(result.ir(), "Plate")["kind"], "extrude");
    assert!(!result
        .ir()
        .design
        .sketches
        .iter()
        .any(|sketch| sketch.id.as_str() == id("sketch", "bad-sketch")));
    let raised = |code: crate::loss::OnshapeLossCode| {
        result.report().losses.iter().any(|note| code.matches(note))
    };
    assert!(raised(crate::loss::OnshapeLossCode::ThinModelNotSupported));
    assert!(!raised(crate::loss::OnshapeLossCode::ThinNotSupported));
    validate(result);
}
