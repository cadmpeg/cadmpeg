// SPDX-License-Identifier: Apache-2.0
//! A STEP loss counts design records, which a CADIR JSON rewrite keeps.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::features::parameters::DesignConfiguration;
use cadmpeg_ir::features::ConfigurationId;
use cadmpeg_ir::products::{AssemblyJoint, JointConnector, JointOperand};
use cadmpeg_ir::CadIr;

fn write(ir: &CadIr) -> (String, Vec<String>) {
    let mut bytes = Vec::new();
    let report = super::write_step(
        ir,
        &mut bytes,
        crate::StepSchema::Ap214,
        &crate::StepWriteOptions::default(),
    )
    .unwrap();
    let messages = report
        .losses
        .iter()
        .map(|loss| loss.message.clone())
        .collect();
    (String::from_utf8(bytes).unwrap(), messages)
}

fn frame() -> String {
    r#"{
        "after": [{
            "kind": "fixed",
            "value": [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0]]
        }],
        "inputs": [],
        "kind": "frame",
        "resolved": {
            "origin": {"x": 0.0, "y": 0.0, "z": 0.0},
            "x_axis": {"x": 1.0, "y": 0.0, "z": 0.0},
            "y_axis": {"x": 0.0, "y": 1.0, "z": 0.0},
            "z_axis": {"x": 0.0, "y": 0.0, "z": 1.0}
        },
        "resolved_in": {}
    }"#
    .to_string()
}

fn joint_feature() -> cadmpeg_ir::design::feature::Feature {
    let frame = frame();
    serde_json::from_str(&format!(
        r#"{{
            "id": "test:model:feature#hinge",
            "definition": {{
                "operation": {{
                    "kind": "joint",
                    "value": {{
                        "connectors": [{frame}, {frame}],
                        "kind": {{"kind": "concentric"}},
                        "native_options": {{}},
                        "source_settings": {{}}
                    }}
                }}
            }}
        }}"#
    ))
    .expect("design joint")
}

fn old_joint(name: &str) -> AssemblyJoint {
    AssemblyJoint::grounded(
        cadmpeg_ir::products::JointId::mint(format!("test:model:joint#{name}")).unwrap(),
        JointConnector {
            operand: JointOperand::root("/", Vec::new()),
            frame: cadmpeg_ir::transform::Transform::identity(),
            detached: false,
        },
        None,
    )
}

fn old_configuration(name: &str, ordinal: u32) -> DesignConfiguration {
    DesignConfiguration {
        id: ConfigurationId::mint(format!("test:model:configuration#{name}")).unwrap(),
        ordinal,
        active: false,
        source_index: None,
        name: None,
        material: None,
        properties: BTreeMap::new(),
        parameter_overrides: BTreeMap::new(),
        bodies: None,
        parameter_values: BTreeMap::new(),
        feature_states: BTreeMap::new(),
        native_ref: None,
    }
}

#[test]
fn design_counts_match_through_cadir_json() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let definition = ir.model.product_definitions[0].id.clone();
    ir.design.scopes.push(DesignScope {
        definition,
        roots: Vec::new(),
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.features.push(joint_feature());
    ir.model.assembly_joints.push(old_joint("one"));
    ir.model.assembly_joints.push(old_joint("two"));
    ir.model.configurations.push(old_configuration("one", 0));
    ir.model.configurations.push(old_configuration("two", 1));

    let (direct, losses) = write(&ir);
    let joint = losses
        .iter()
        .find(|loss| loss.contains("joint(s) were not represented"))
        .cloned();
    let records = losses
        .iter()
        .find(|loss| loss.contains("parametric/design record(s)"))
        .cloned();
    assert_eq!(
        joint.as_deref(),
        Some("1 joint(s) were not represented in STEP")
    );
    assert_eq!(
        records.as_deref(),
        Some("1 parametric/design record(s) were not represented in STEP: scope=1")
    );
    assert!(
        losses
            .iter()
            .all(|loss| !loss.contains("assembly_joints") && !loss.contains("design.")),
        "{losses:?}"
    );

    let saved = CadIr::from_json(&ir.to_canonical_json().unwrap()).unwrap();
    assert!(saved.model.assembly_joints.is_empty());
    assert!(saved.model.configurations.is_empty());
    let (through_json, json_losses) = write(&saved);
    assert_eq!(direct, through_json);
    assert_eq!(losses, json_losses);
}
