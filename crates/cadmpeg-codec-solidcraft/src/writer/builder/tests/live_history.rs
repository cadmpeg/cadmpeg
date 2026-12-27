// SPDX-License-Identifier: Apache-2.0
//! The history that stays live beside what `SolidCraft` has no record for.

use super::assembly_unlock::{add_cube_features, add_native, add_root_cube, fallback_ir};
use super::*;
use crate::test_support::design_ir;
use crate::writer::import::test_step_exporter;
use cadmpeg_ir::design::container::UnorderedKind;
use cadmpeg_ir::design::feature::Driver;
use cadmpeg_test_support::losses::charged_kind;

fn sketch(id: u64, plane: &str, points: &Value, curves: &Value) -> Value {
    json!({"id": id, "name": format!("Sketch{id}"), "suppressed": false, "type": "sketch",
        "plane": {"type": "origin", "name": plane},
        "sketch": {"points": points, "curves": curves, "constraints": []}})
}

fn source(records: &[Value]) -> CadIr {
    let circle = |id, radius: f64| {
        sketch(
            id,
            "XY",
            &json!([{"id": "o", "pos": [0.0, 0.0], "fixed": true}]),
            &json!([{"id": "c", "type": "circle", "c": 0, "r": radius}]),
        )
    };
    let path = sketch(
        3,
        "XZ",
        &json!([{"id": "a", "pos": [0.0, 0.0]}, {"id": "b", "pos": [0.0, 30.0]}]),
        &json!([{"id": "l1", "type": "line", "a": 0, "b": 1}]),
    );
    let mut features = vec![circle(1, 2.0), circle(2, 5.0), path];
    features.extend_from_slice(records);
    design_ir(
        &json!({"format": "solidcraft/87", "name": "Swept", "units": "mm",
        "params": [{"name": "w", "expr": "40 mm", "unit": "mm", "model": false},
            {"name": "turn", "expr": "30 deg", "unit": "deg", "model": false}],
        "features": features}),
    )
}

/// The document that the design alone gives.
#[track_caller]
fn generated(ir: &CadIr) -> BuiltDocument {
    built_document(ir, Encoding::Json, Some(test_step_exporter)).unwrap()
}

#[test]
fn a_sweep_a_loft_and_a_coil_are_written_as_they_were_read() {
    let all = json!({"type": "all"});
    let records = [
        json!({"id": 4, "name": "Sweep", "suppressed": false, "type": "sweep", "sketch": 1,
            "profiles": all, "path_sketch": 3, "path": ["l1"], "twist": "turn",
            "scale": "0.5", "orientation": "parallel", "operation": "new_body"}),
        json!({"id": 5, "name": "Loft", "suppressed": false, "type": "loft",
            "sections": [{"sketch": 1, "profiles": all}, {"sketch": 2, "profiles": all}],
            "rails": [{"sketch": 3, "curves": ["l1"]}], "ruled": true, "closed": false,
            "operation": "new_body"}),
        json!({"id": 6, "name": "Coil", "suppressed": false, "type": "coil",
            "axis": [0.0, 0.0, 1.0], "base": [1.0, 2.0, 3.0], "diameter": "w",
            "pitch": "5 mm", "turns": "4", "section": "square", "section_size": "2 mm",
            "position": -1, "clockwise": true, "operation": "new_body"}),
    ];
    let first = source(&records);
    let built = generated(&first);
    let output = &built.document;
    assert_eq!(built.frozen_imports, 0);
    let names = ["Sketch1", "Sketch2", "Sketch3", "Sweep", "Loft", "Coil"];
    assert_eq!(names_of(output), names);
    for (name, field, value) in [
        ("Sweep", "sketch", json!(1)),
        ("Sweep", "path_sketch", json!(3)),
        ("Sweep", "twist", json!("turn")),
        ("Sweep", "orientation", json!("parallel")),
        ("Loft", "ruled", json!(true)),
        ("Loft", "closed", json!(false)),
        ("Coil", "axis", json!([0.0, 0.0, 1.0])),
        ("Coil", "base", json!([1.0, 2.0, 3.0])),
        ("Coil", "diameter", json!("w")),
        ("Coil", "section", json!("square")),
        ("Coil", "position", json!(-1)),
        ("Coil", "clockwise", json!(true)),
    ] {
        assert_eq!(feature(output, name)[field], value, "{name}.{field}");
    }
    let again = design_ir(output);
    for (index, (one, two)) in first
        .design
        .features
        .iter()
        .zip(&again.design.features)
        .enumerate()
        .skip(3)
    {
        let kind = |feature: &Feature| std::mem::discriminant(&feature.definition.operation);
        assert_eq!(kind(one), kind(two), "feature {index}");
        assert!(!matches!(
            two.definition.operation,
            FeatureOperation::Native { .. }
        ));
    }
}

#[test]
fn a_component_that_cannot_be_written_leaves_the_history_of_the_others() {
    let (mut ir, trigger) = fallback_ir();
    design::feature(&mut ir, "Unsupported").definition.operation = FeatureOperation::Stored {
        bodies: Some(vec![ir.geometry.bodies[0].id.clone()]),
        tessellations: Vec::new(),
        origin: cadmpeg_ir::design::feature::StoredOrigin::Base {},
        native_options: [(
            cadmpeg_ir::codec_name!("test:kept"),
            cadmpeg_ir::design::options::NativeOption::Bool(Dimension::Literal(true)),
        )]
        .into(),
        source_settings: BTreeMap::new(),
    };
    add_root_cube(&mut ir);
    add_cube_features(&mut ir, None, 2.0);
    let built = generated(&ir);
    let mut kinds: Vec<_> = built.document["features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| feature["type"].as_str().unwrap())
        .collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["extrude", "import", "sketch"]);
    let [cut] = built.lowering.freeze_boundaries.as_slice() else {
        panic!("one component cut");
    };
    assert_eq!(cut.frozen_features, [trigger]);
}

#[test]
fn a_design_that_states_no_result_keeps_its_bodies() {
    let mut unevaluated = design::cube();
    add_native(&mut unevaluated, "Unsupported", None);
    unevaluated.design.scopes[0].current.clear();
    let mut unordered = design::cube();
    add_native(&mut unordered, "Unsupported", None);
    unordered.design.containers[0] = Container::Unstated {
        id: unordered.design.scopes[0].roots[0].clone(),
        members: design::members(&mut unordered).iter().cloned().collect(),
    };
    let mut circular = design::cube();
    add_native(&mut circular, "First", None);
    add_native(&mut circular, "Unsupported", None);
    let members: BTreeSet<_> = design::members(&mut circular).iter().cloned().collect();
    circular.design.containers[0] = Container::Unordered {
        id: circular.design.scopes[0].roots[0].clone(),
        name: None,
        kind: UnorderedKind::Group,
        members,
    };
    let [first, .., last] = circular.design.features.as_mut_slice() else {
        panic!("features that can read each other");
    };
    first.driven_by = Some(Driver::Feature(last.id.clone()));
    last.driven_by = Some(Driver::Feature(first.id.clone()));
    for ir in [unevaluated, unordered, circular] {
        let built = generated(&ir);
        assert_eq!(names_of(&built.document), ["Import1"]);
        let id = design::feature_id("Unsupported");
        assert!(built
            .losses
            .iter()
            .any(|loss| loss.message.contains(id.as_str())));
    }
}

#[test]
fn a_mirror_on_a_plane_without_a_record_keeps_its_stored_plane() {
    use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};
    let mut ir = crate::integration_tests::sketch_writer::body_operation_ir(&json!({
        "id": 2, "name": "Mirror", "type": "mirror", "features": [], "bodies": ["Body1"],
        "plane": {"type": "origin", "name": "YZ"}}));
    design::push_sketch(
        &mut ir,
        "Frame",
        design::frame(UnitVector3::Z_AXIS),
        design::polygon(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]]),
    );
    let member = design::members(&mut ir).pop().unwrap();
    design::members(&mut ir).insert(0, member);
    let position = ir.design.features.len() - 2;
    let FeatureOperation::Pattern(pattern) = &mut ir.design.features[position].definition.operation
    else {
        panic!("a mirror");
    };
    let PatternLayout::Mirror(MirrorLayout { plane, .. }) = &mut pattern.layout else {
        panic!("a mirror plane");
    };
    plane.resolved = Some(plane_value(
        [0.0; 3],
        UnitVector3::Z_AXIS,
        UnitVector3::X_AXIS,
    ));
    plane.inputs = vec![ConstructionInput::coincident(design::picked(
        PickTarget::SketchFrame {
            sketch: design::sketch_id("Frame"),
            entity: PrincipalEntity::XyPlane,
        },
    ))];
    let built = generated(&ir);
    let mirror = feature(&built.document, "Mirror");
    assert_eq!(mirror["type"], "mirror");
    assert_eq!(mirror["plane"]["type"], "custom");
    let baked = SolidcraftLossCode::WriterMirrorPlaneBaked.kind();
    assert_eq!(charged_kind(&built.losses, &baked).len(), 1);
}

#[test]
fn a_construction_axis_does_not_cost_the_design() {
    use cadmpeg_ir::design::construction::{AxisValue, Construction};
    use cadmpeg_ir::units::FinitePoint3;
    let push_axis = |ir: &mut CadIr| {
        let axis = Construction::new(
            Vec::new(),
            Some(AxisValue {
                origin: FinitePoint3::ZERO,
                direction: UnitVector3::Z_AXIS,
            }),
        );
        let datum = Datum {
            element: DatumElement::Axis(axis),
            link: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        };
        design::push_feature(ir, "Axis", FeatureOperation::Datum(Box::new(datum)));
    };
    let mut alone = design::cube();
    push_axis(&mut alone);
    assert_eq!(names_of(&generated(&alone).document), ["Import1"]);

    let mut live = design::cube();
    add_cube_features(&mut live, None, 10.0);
    push_axis(&mut live);
    let built = generated(&live);
    assert_eq!(names_of(&built.document), ["Sketch", "Extrude"]);
    assert_eq!(built.frozen_imports, 0);
    let omitted = SolidcraftLossCode::WriterDatumOmitted.kind();
    assert_eq!(charged_kind(&built.losses, &omitted).len(), 1);
}

#[test]
fn a_coil_without_a_stated_hand_or_section_placement_is_refused() {
    use cadmpeg_ir::design::ops::swept::{HelicalSection, HelicalSweep};
    let coil = json!({"id": 4, "name": "Coil", "type": "coil", "axis": [0.0, 0.0, 1.0],
        "base": [0.0, 0.0, 0.0], "diameter": "20 mm", "pitch": "5 mm", "turns": "4",
        "section": "square", "section_size": "2 mm", "position": 0, "clockwise": false,
        "operation": "new_body"});
    let edits: [fn(&mut HelicalSweep); 2] = [
        |sweep| sweep.helix.hand = None,
        |sweep| {
            let HelicalSection::Generated { placement, .. } = &mut sweep.section else {
                panic!("a generated section");
            };
            *placement = None;
        },
    ];
    let read = source(&[coil]);
    generated(&read);
    for edit in edits {
        let mut ir = read.clone();
        let FeatureOperation::HelicalSweep(sweep) = &mut ir.design.features[3].definition.operation
        else {
            panic!("a coil");
        };
        edit(sweep);
        assert!(matches!(
            document(&ir, Encoding::Json, None),
            Err(CodecError::NotImplemented(_))
        ));
    }
}
