// SPDX-License-Identifier: Apache-2.0
//! Design writer unit tests.

use super::*;

mod lowering;

#[test]
fn an_object_name_is_an_identifier_from_the_label() {
    assert_eq!(object_name("Boss-Extrude1"), "Boss_Extrude1");
    assert_eq!(object_name("CBORE for 3/8 Screw"), "CBORE_for_3_8_Screw");
    assert_eq!(object_name("#97 Hole"), "Feature_97_Hole");
}

fn line(id: &str, start: [f64; 2], end: [f64; 2]) -> serde_json::Value {
    cadmpeg_core::json!({
        "id": id, "sketch": "test:model:sketch#profile", "roles": [], "construction": false,
        "native_options": {}, "source_settings": {},
        "definition": {"kind": "free", "value": {"kind": "line", "value": {
            "start": {"u": start[0], "v": start[1]}, "end": {"u": end[0], "v": end[1]}}}}
    })
}

fn corner(id: &str, at: [f64; 2], roles: &[(&str, &str)]) -> serde_json::Value {
    let roles = roles
        .iter()
        .map(|(of, role)| cadmpeg_core::json!({"of": of, "role": {"kind": role}}))
        .collect::<Vec<_>>();
    cadmpeg_core::json!({
        "id": id, "sketch": "test:model:sketch#profile", "roles": roles,
        "native_options": {}, "source_settings": {},
        "definition": {"kind": "free", "value": {"kind": "point", "value": {"u": at[0], "v": at[1]}}}
    })
}

fn parameter(id: &str, owner: &str, text: &str, value: f64, driven: bool) -> serde_json::Value {
    let definition = if driven {
        cadmpeg_core::json!({"kind": "driven"})
    } else {
        cadmpeg_core::json!({"kind": "expression", "value": {"kind": "neutral", "value": {"text": text, "refs": [], "measures": []}}})
    };
    cadmpeg_core::json!({
        "id": id, "scope": "test:model:product-definition#root", "owner": {"kind": "feature", "value": owner},
        "name": "D1", "kind": {"kind": "quantity", "value": {"length": 1, "mass": 0, "angle": 0, "time": 0}},
        "definition": definition, "value": {"kind": "number", "value": value},
        "native_options": {}, "source_settings": {}
    })
}

/// The design of `corpus/sldprt/Pair1/plane_front_blind.SLDPRT`: a 20 x 10
/// rectangle on the front plane, extruded 10 mm.
fn rectangle_extrusion() -> CadIr {
    let counter = std::cell::Cell::new(0);
    let entity = |relation: serde_json::Value| {
        counter.set(counter.get() + 1);
        cadmpeg_core::json!({"id": format!("test:model:sketch-constraint#{}", counter.get()),
            "sketch": "test:model:sketch#profile",
            "relation": relation, "native_options": {}, "source_settings": {}})
    };
    let design = cadmpeg_core::json!({
        "scopes": [],
        "containers": [{"kind": "ordered", "value": {"id": "test:model:container#timeline", "kind": "timeline",
            "members": [{"kind": "feature", "value": "test:model:feature#sketch"}, {"kind": "feature", "value": "test:model:feature#extrude"}],
            "folders": [], "rollback": {"kind": "end"}}}],
        "features": [
            {"id": "test:model:feature#sketch", "name": "Sketch1", "definition": {"operation": {"kind": "sketch", "value": "test:model:sketch#profile"}}},
            {"id": "test:model:feature#extrude", "name": "Boss-Extrude1", "definition": {"operation": {"kind": "extrude", "value": {
                "profile": {"at": {"kind": "input"}, "picks": {"kind": "named", "value": [{"target": {"kind": "sketch", "value": "test:model:sketch#profile"}}]}},
                "direction": {"kind": "profile_normal"}, "origin": {"kind": "profile_plane"},
                "span": {"kind": "between", "start": {"kind": "at_origin"},
                    "end": {"kind": "amount", "value": {"kind": "parameter", "value": "test:model:parameter#depth"}}},
                "output": {"body": {"kind": "solid"}, "boolean": {"kind": "new_body"}},
                "native_options": {}, "source_settings": {}}}}}
        ],
        "sketches": [{"id": "test:model:sketch#profile", "owner": "test:model:feature#sketch",
            "plane": {"kind": "placed", "inputs": [], "after": [], "resolved": {
                "origin": {"x": 0.0, "y": 0.0, "z": 0.0}, "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
                "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0}, "z_axis": {"x": 0.0, "y": 0.0, "z": 1.0}}, "resolved_in": {}},
            "solve": {"status": "current"}, "loops": [], "native_options": {}, "source_settings": {}}],
        "sketch_entities": [
            line("test:model:sketch-entity#bottom", [0.0, 0.0], [20.0, 0.0]),
            line("test:model:sketch-entity#right", [20.0, 0.0], [20.0, 10.0]),
            line("test:model:sketch-entity#top", [20.0, 10.0], [0.0, 10.0]),
            line("test:model:sketch-entity#left", [0.0, 10.0], [0.0, 0.0]),
            corner("test:model:sketch-entity#p0", [0.0, 0.0], &[("test:model:sketch-entity#bottom", "start"), ("test:model:sketch-entity#left", "end")]),
            corner("test:model:sketch-entity#p1", [20.0, 0.0], &[("test:model:sketch-entity#bottom", "end"), ("test:model:sketch-entity#right", "start")]),
            corner("test:model:sketch-entity#p2", [20.0, 10.0], &[("test:model:sketch-entity#right", "end"), ("test:model:sketch-entity#top", "start")]),
            corner("test:model:sketch-entity#p3", [0.0, 10.0], &[("test:model:sketch-entity#top", "end"), ("test:model:sketch-entity#left", "start")]),
        ],
        "sketch_constraints": [
            entity(cadmpeg_core::json!({"kind": "horizontal", "value": {"a": {"kind": "entity", "value": "test:model:sketch-entity#bottom"}}})),
            entity(cadmpeg_core::json!({"kind": "horizontal", "value": {"a": {"kind": "entity", "value": "test:model:sketch-entity#top"}}})),
            entity(cadmpeg_core::json!({"kind": "vertical", "value": {"a": {"kind": "entity", "value": "test:model:sketch-entity#left"}}})),
            entity(cadmpeg_core::json!({"kind": "vertical", "value": {"a": {"kind": "entity", "value": "test:model:sketch-entity#right"}}})),
            entity(cadmpeg_core::json!({"kind": "distance", "value": {"a": {"kind": "entity", "value": "test:model:sketch-entity#p0"},
                "b": {"kind": "entity", "value": "test:model:sketch-entity#p1"}, "along": {"kind": "horizontal"},
                "value": {"kind": "parameter", "value": "test:model:parameter#width"}}})),
            entity(cadmpeg_core::json!({"kind": "distance", "value": {"a": {"kind": "entity", "value": "test:model:sketch-entity#p0"},
                "b": {"kind": "entity", "value": "test:model:sketch-entity#p3"}, "along": {"kind": "aligned"},
                "value": {"kind": "parameter", "value": "test:model:parameter#height"}}})),
            entity(cadmpeg_core::json!({"kind": "vertical", "value": {"a": {"kind": "entity", "value": "test:model:sketch-entity#right"}}})),
        ],
        "spatial_sketches": [], "spatial_sketch_entities": [], "spatial_sketch_constraints": [],
        "parameters": [
            parameter("test:model:parameter#depth", "test:model:feature#extrude", "10[mm]", 10.0, false),
            parameter("test:model:parameter#width", "test:model:feature#sketch", "0.7874[in]", 20.0, false),
            parameter("test:model:parameter#height", "test:model:feature#sketch", "", 10.0, true),
        ],
        "spreadsheets": [], "sheet_metal_rules": [], "programs": [], "configurations": [],
        "arrangements": [], "publications": [], "evaluations": [],
        "names": []
    });
    let mut ir = CadIr::empty();
    ir.design = cadmpeg_core::serde_erase::json::from_value(design).expect("design wire reads");
    ir
}

fn document(ir: &CadIr) -> (String, Vec<LossNote>) {
    let mut builder = FcstdDocumentBuilder::new("Model");
    let mut losses = Vec::new();
    let written = write(ir, &mut builder, &mut losses, BTreeSet::new())
        .expect("design writes")
        .expect("the design has a solid feature");
    assert_eq!(written.bodies.len(), 1);
    assert_eq!(written.sheet.as_deref(), Some("Parameters"));
    let archive = builder.archive_bytes().expect("archive writes");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(archive)).expect("zip reads");
    let mut text = String::new();
    std::io::Read::read_to_string(
        &mut zip.by_name("Document.xml").expect("document"),
        &mut text,
    )
    .expect("utf-8");
    (text, losses)
}

#[test]
fn an_extruded_sketch_becomes_a_pad_bound_to_parameter_cells() {
    let (text, losses) = document(&rectangle_extrusion());
    for needle in [
        r#"type="PartDesign::Body""#,
        r#"type="Sketcher::SketchObject""#,
        r#"type="PartDesign::Pad""#,
        r#"type="Spreadsheet::Sheet""#,
    ] {
        assert!(text.contains(needle), "{needle} is absent");
    }
    let xml = roxmltree::Document::parse(&text).expect("Document.xml parses");
    let pad = xml
        .descendants()
        .find(|node| {
            node.tag_name().name() == "Object" && node.attribute("type") == Some("PartDesign::Pad")
        })
        .and_then(|node| node.attribute("name"))
        .expect("the Pad has an object name");
    assert!(xml
        .descendants()
        .any(|node| { node.tag_name().name() == "Link" && node.attribute("value") == Some(pad) }));
    for (alias, content) in [("D1_Boss_Extrude1", "=10 mm"), ("D1_Sketch1", "=0.7874 in")] {
        let cell = xml
            .descendants()
            .find(|node| node.tag_name().name() == "Cell" && node.attribute("alias") == Some(alias))
            .unwrap_or_else(|| panic!("cell {alias} is absent"));
        assert_eq!(cell.attribute("content"), Some(content));
    }
    assert!(xml.descendants().any(|node| {
        node.tag_name().name() == "Expression"
            && node.attribute("path") == Some("Length")
            && node.attribute("expression") == Some("Parameters.D1_Boss_Extrude1")
    }));
    assert!(xml.descendants().any(|node| {
        node.tag_name().name() == "Expression"
            && node.attribute("expression") == Some("Parameters.D1_Sketch1")
    }));
    assert_eq!(text.matches("<Constrain ").count(), 4 + 4 + 2);
    assert_eq!(text.matches(r#"IsDriving="0""#).count(), 1);
    assert!(
        losses.iter().any(|loss| loss
            .message
            .contains("the written constraints already imply it")),
        "the repeated vertical relation is reported"
    );
}

#[test]
fn only_an_operation_without_a_parametric_form_takes_the_design_writer() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::{BlendControls, Fillet, FilletSet, RoundSide};
    use cadmpeg_ir::design::selection::PickTarget;

    let mut ir = rectangle_extrusion();
    assert!(super::applies(&ir));
    assert!(!super::exceeds_parametric(&ir));
    let sketch = ir.design.sketches[0].id.clone();
    let center = cadmpeg_test_support::design::picked(PickTarget::Sketch(sketch));
    let mut fillet = ir.design.features[1].clone();
    fillet.id = "test:model:feature#fillet"
        .try_into()
        .expect("a feature id");
    fillet.definition.operation = FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![FilletSet::FullRound {
            first: RoundSide::Automatic {},
            center,
            second: RoundSide::Automatic {},
        }],
        controls: BlendControls::default(),
        native_options: std::collections::BTreeMap::new(),
        source_settings: std::collections::BTreeMap::new(),
    }));
    ir.design.features.push(fillet);
    assert!(super::exceeds_parametric(&ir));
    ir.design
        .features
        .retain(|feature| !super::features::is_solid(&feature.definition.operation));
    assert!(!super::exceeds_parametric(&ir));
}

fn reports(losses: &[LossNote], code: FreecadLossCode) -> bool {
    losses.iter().any(|loss| loss.code == code.note("").code)
}

/// The document of the extruded rectangle whose last feature is a fillet
/// of `set`.
fn with_fillet(set: cadmpeg_ir::design::ops::dressup::FilletSet) -> CadIr {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::dressup::{BlendControls, Fillet};

    let mut ir = rectangle_extrusion();
    let fillet = FeatureOperation::Fillet(Box::new(Fillet {
        sets: vec![set],
        controls: BlendControls::default(),
        native_options: std::collections::BTreeMap::new(),
        source_settings: std::collections::BTreeMap::new(),
    }));
    let id = cadmpeg_test_support::design::feature_id("fillet");
    cadmpeg_test_support::design::members(&mut ir)
        .push(cadmpeg_ir::design::refs::Member::Feature(id.clone()));
    ir.design
        .features
        .push(cadmpeg_test_support::design::bare_feature(id, fillet));
    ir
}

#[test]
fn a_fillet_is_reported_whether_it_is_suppressed_or_left_out() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::{FilletSection, FilletSet, FilletSize, RoundSide};
    use cadmpeg_ir::design::selection::PickTarget;
    use cadmpeg_ir::scalar::PositiveLength;

    let sketch = rectangle_extrusion().design.sketches[0].id.clone();
    let radius = PositiveLength::new(1.0).expect("a radius");
    let (text, losses) = document(&with_fillet(FilletSet::Edges {
        edges: cadmpeg_test_support::design::picked(PickTarget::Sketch(sketch.clone())),
        section: FilletSection {
            size: Some(FilletSize::Radius(Dimension::Literal(radius))),
            profile: None,
            weight: None,
        },
        spine: None,
        hold: [None, None],
    }));
    assert!(text.contains(r#"type="PartDesign::Fillet""#));
    assert!(reports(
        &losses,
        FreecadLossCode::WriterEdgeReferencesUnresolved
    ));
    assert!(!reports(
        &losses,
        FreecadLossCode::WriterFeatureNotTransferred
    ));

    let (text, losses) = document(&with_fillet(FilletSet::FullRound {
        first: RoundSide::Automatic {},
        center: cadmpeg_test_support::design::picked(PickTarget::Sketch(sketch)),
        second: RoundSide::Automatic {},
    }));
    assert!(!text.contains(r#"type="PartDesign::Fillet""#));
    assert!(reports(
        &losses,
        FreecadLossCode::WriterFeatureNotTransferred
    ));
}

#[test]
fn a_sketch_and_its_parameters_report_what_sketcher_does_not_hold() {
    use cadmpeg_ir::design::feature::FeatureOperation;

    let (_, losses) = document(&rectangle_extrusion());
    assert!(reports(
        &losses,
        FreecadLossCode::WriterSketchConstraintNotTransferred
    ));
    for code in [
        FreecadLossCode::WriterSketchEntityNotTransferred,
        FreecadLossCode::WriterParameterExpressionNotTransferred,
        FreecadLossCode::WriterDesignReadingAssumed,
    ] {
        assert!(!reports(&losses, code), "{losses:#?}");
    }

    let mut ir = rectangle_extrusion();
    let endless = cadmpeg_core::json!({
        "id": "test:model:sketch-entity#endless", "sketch": "test:model:sketch#profile", "roles": [],
        "construction": true, "native_options": {}, "source_settings": {},
        "definition": {"kind": "free", "value": {"kind": "infinite_line", "value": {
            "through": {"u": 0.0, "v": 5.0}, "direction": [1.0, 0.0]}}}
    });
    let formula = parameter(
        "test:model:parameter#formula",
        "test:model:feature#extrude",
        "1[mm] + 1[mm]",
        2.0,
        false,
    );
    let read = cadmpeg_core::serde_erase::json::from_value;
    ir.design
        .sketch_entities
        .push(read(endless).expect("an entity"));
    ir.design.parameters.push(
        cadmpeg_core::serde_erase::json::from_value(formula).expect("a parameter of the extrusion"),
    );
    let FeatureOperation::Extrude(extrude) = &mut ir.design.features[1].definition.operation else {
        panic!("the second feature is the extrusion");
    };
    extrude.origin = None;
    let (_, losses) = document(&ir);
    for code in [
        FreecadLossCode::WriterSketchEntityNotTransferred,
        FreecadLossCode::WriterParameterExpressionNotTransferred,
        FreecadLossCode::WriterDesignReadingAssumed,
    ] {
        assert!(reports(&losses, code), "{losses:#?}");
    }
}
