// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::json;

use crate::reader::id;
use crate::test_support::projection::changed;

#[test]
fn an_unread_constraint_is_native_with_its_curves_and_parameters() {
    let bytes = changed(|response| {
        response["features"][0]["constraints"] = json!([
            {"constraintType":"PIERCE","entityId":"pierce","parameters":[
                {"parameterId":"localFirst","value":"line0.end"},
                {"parameterId":"localSecond","value":"outline.side1"},
                {"parameterId":"externalFirst","queries":[{"deterministicIds":["JHD"]}]}]},
            {"constraintType":"LENGTH","entityId":"driven","drivenDimension":true,"parameters":[
                {"parameterId":"localFirst","value":"outline.side0"},
                {"parameterId":"length","expression":"20 mm"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let wire = crate::test_support::review::wire(&result);
    let native = wire["design"]["features"][0]["id"].as_str().unwrap();
    let native = native.rsplit_once('#').unwrap().1;
    let constraint = |name: &str| {
        wire["design"]["sketch_constraints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id("constraint", &format!("{native}/{name}")))
            .unwrap_or_else(|| panic!("{}", wire["design"]["sketch_constraints"]))
            .clone()
    };
    let curve =
        |name: &str| json!({"kind":"entity","value":id("entity", &format!("{native}/{name}"))});
    let pierce = constraint("pierce");
    assert_eq!(pierce["relation"]["kind"], "native");
    assert_eq!(pierce["relation"]["value"]["kind"], "onshape:PIERCE");
    assert_eq!(
        pierce["relation"]["value"]["operands"],
        json!([curve("outline.side0.end"), curve("outline.side1")])
    );
    assert_eq!(
        pierce["native_options"]["onshape:externalFirst"]["value"]["picks"]["value"][0]["native"]
            ["value"],
        json!({"kind":"text","value":"JHD"})
    );
    let driven = constraint("driven");
    assert_eq!(driven["relation"]["value"]["kind"], "onshape:LENGTH");
    assert_eq!(
        driven["relation"]["value"]["operands"],
        json!([curve("outline.side0")])
    );
    assert_eq!(
        driven["native_options"]["onshape:length"]["value"]["value"],
        "20 mm"
    );
    assert!(wire["design"]["features"][0].get("unstated").is_none());
    assert!(wire["model"]["sketch_constraints"]
        .as_array()
        .is_none_or(Vec::is_empty));
    crate::test_support::review::validate(result);
}

#[test]
fn a_constraint_no_relation_holds_leaves_its_sketch_unstated_in_part() {
    let bytes = changed(|response| {
        response["features"][0]["constraints"] = json!([
            {"constraintType":"PIERCE","parameters":[
                {"parameterId":"localFirst","value":"outline.side0"}]}
        ]);
    });
    let result = crate::test_support::review::decode(&bytes);
    let wire = crate::test_support::review::wire(&result);
    assert_eq!(wire["design"]["features"][0]["unstated"], "members");
    crate::test_support::review::validate(result);
}
